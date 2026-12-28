use crate::agent::analysis::{
    serialize_untrusted_json_escaped, AnalysisEvidenceItem, AnalysisResult,
    CompressedArtifactReport,
};
use crate::agent::context::{AgentStepLogContext, AgentStepSummaryContext};
use crate::agent::delegation::{DelegatedStepRecord, DelegationResult};
use crate::agent::investigation::{
    CollectedReadOnlyArtifact, InvestigationEvidenceItem, InvestigationResult,
};
use crate::agent::review::{ReviewDiscrepancy, ReviewEvidenceItem, ReviewResult, ReviewVerdict};
use crate::agent::task_planner::{
    PlanLoopDecision, PlanStatus, PlanStepStatus, PlanStopReason, PlannedStep, TaskPlan,
};
use crate::agent::types::{
    EvaluatedAgentCommand, SubagentRole, SubagentStatus, UntrustedDataEnvelope,
    UntrustedDataSource, AGENT_SLIDING_WINDOW_RAW_STEPS,
};
use crate::secret_masker::mask_all;
use serde::{Deserialize, Serialize};
use std::collections::HashSet;

/// Trust tag attached to all aggregated data derived from terminal outputs, workspace files,
/// or Subagent summaries (D-C10, §7.4). Aggregation never elevates trust level.
pub const UNTRUSTED_TRUST_LEVEL: &str = "untrusted";

/// Canonical terminal outcome of a Phase 4 Autopilot run (Step 4.7).
///
/// Never rounds incomplete, timed-out, stopped, approval-waiting, policy-blocked, or
/// execution-deferred runs into `Completed`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "outcome", rename_all = "snake_case")]
pub enum AggregatedOutcomeStatus {
    /// Every step completed cleanly and no verified `AgentSafeCommand` execution was deferred.
    Completed,
    /// Plan steps finished without error, but at least one `Execution` step had verified
    /// `AgentSafeCommand`s that were NOT executed (`execution_deferred = true`).
    IncompleteExecutionDeferred {
        deferred_step_indices: Vec<u32>,
        deferred_command_count: usize,
    },
    /// Stopped awaiting user approval on an `AgentReview` step (never executed before Phase 6).
    IncompleteAwaitingApproval { step_index: u32 },
    /// Stopped because a planned step violated `AgentBlock` safety policy.
    StoppedBlockedByPolicy { step_index: u32, reason: String },
    /// Stopped because per-run cumulative step budget was exhausted (§7.3).
    StoppedStepLimitExceeded { actual_steps: usize, max_steps: u32 },
    /// Stopped because per-step timeout elapsed (§7.3: no automatic continuation).
    StoppedStepTimeout {
        step_index: u32,
        timeout_secs: u64,
        started_at_ms: i64,
        via: String,
    },
    /// Stopped because Option B replanning budget was exhausted.
    StoppedReplanLimitExceeded { replans: u32, max_replans: u32 },
    /// Stopped by explicit user cancellation.
    StoppedUserCancelled,
    /// Delegation had not reached a terminal plan status (`Pending` or `Running`).
    IncompleteInProgress { plan_status: PlanStatus },
    /// Failed due to Subagent/Backend error, `MalformedModelOutput`, or missing stop metadata.
    Failed { reason: String },
}

impl AggregatedOutcomeStatus {
    /// Returns `true` ONLY when all steps finished cleanly and no execution was deferred.
    pub const fn is_completed(&self) -> bool {
        matches!(self, Self::Completed)
    }

    /// Returns `true` for any incomplete, deferred, awaiting-approval, stopped, or failed state.
    pub const fn is_incomplete_or_stopped(&self) -> bool {
        !self.is_completed()
    }

    pub const fn is_execution_deferred(&self) -> bool {
        matches!(self, Self::IncompleteExecutionDeferred { .. })
    }

    pub const fn is_awaiting_approval(&self) -> bool {
        matches!(self, Self::IncompleteAwaitingApproval { .. })
    }
}

/// Separate execution accounting status ensuring runs with `execution_deferred` or early stops
/// can never be displayed as "executed".
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "execution_state", rename_all = "snake_case")]
pub enum AggregatedExecutionStatus {
    /// Plan reached `Completed` and all planned `AgentSafe` commands actually executed.
    AllPlannedCommandsExecuted { executed_count: usize },
    /// Plan reached `Completed` with zero OS commands planned or deferred.
    NoCommandsExecuted,
    /// At least one `Execution` step had `execution_deferred = true`; cannot be shown as executed.
    DeferredNotExecuted {
        deferred_step_indices: Vec<u32>,
        deferred_command_count: usize,
        executed_agent_safe_count: usize,
    },
    /// Run stopped or failed before completing the plan.
    HaltedBeforeCompletion {
        executed_agent_safe_count: usize,
        uncompleted_step_count: usize,
    },
}

impl AggregatedExecutionStatus {
    /// Returns `true` strictly when planned commands executed AND none were deferred or halted.
    pub const fn can_display_as_executed(&self) -> bool {
        matches!(self, Self::AllPlannedCommandsExecuted { .. })
    }
}

/// Authoritative provenance rule fixed on `AggregatedSlidingWindowHistory` (§7.4).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SlidingWindowAuthorityRule {
    /// `recent_raw_logs` (up to `AGENT_SLIDING_WINDOW_RAW_STEPS = 2`) is the canonical source for
    /// recent step command outputs; `older_step_summaries` contains compressed non-authoritative summaries.
    RecentRawLogsCanonicalOlderSummariesNonAuthoritative,
}

/// Distinguishes where a `SlidingWindowCompressedSummaryEntry` originated.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SlidingWindowSummaryOrigin {
    /// Compressed from a raw step command log evicted when the 2-step raw window filled.
    EvictedRawStepLog,
    /// Passed through from earlier `older_step_summaries` (initial summaries or step summaries).
    PriorStepSummary,
}

/// Recent step raw log entry kept within the 2-step sliding window (§7.4).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SlidingWindowRawLogEntry {
    pub step_index: u32,
    pub command_masked: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub exit_code: Option<i32>,
    pub raw_output_masked: String,
    pub trust_level: String,
    /// Always `true`: marks this entry as the authoritative raw log for the recent window.
    pub is_authoritative_raw_log: bool,
}

/// Compressed 1–2 line summary for an older/evicted step (§7.4).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SlidingWindowCompressedSummaryEntry {
    pub step_index: u32,
    pub command_masked: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub exit_code: Option<i32>,
    pub summary_1_2_lines_masked: String,
    pub origin: SlidingWindowSummaryOrigin,
    /// `true` when `recent_raw_logs` currently retains an authoritative raw log for this `step_index`.
    pub canonical_raw_log_retained_in_window: bool,
    pub trust_level: String,
    /// Always `false`: summaries are compressed, untrusted, non-authoritative views.
    pub is_authoritative_raw_log: bool,
}

/// Lookup result when querying a step's canonical history representation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SlidingWindowStepView<'a> {
    CanonicalRawLog(&'a SlidingWindowRawLogEntry),
    NonAuthoritativeSummaries(Vec<&'a SlidingWindowCompressedSummaryEntry>),
    NotFound,
}

/// Fixed §7.4 sliding-window history structure attached to `AggregatedRunResult`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AggregatedSlidingWindowHistory {
    pub max_raw_steps: usize,
    pub authority_rule: SlidingWindowAuthorityRule,
    pub overflow_evicted_to_summaries: usize,
    pub recent_raw_logs: Vec<SlidingWindowRawLogEntry>,
    pub older_step_summaries: Vec<SlidingWindowCompressedSummaryEntry>,
}

impl AggregatedSlidingWindowHistory {
    /// Returns the authoritative raw log if `step_index` is retained inside `recent_raw_logs`;
    /// otherwise falls back to non-authoritative older summaries for that step.
    pub fn canonical_view_for_step(&self, step_index: u32) -> SlidingWindowStepView<'_> {
        if let Some(raw) = self
            .recent_raw_logs
            .iter()
            .rev()
            .find(|entry| entry.step_index == step_index)
        {
            return SlidingWindowStepView::CanonicalRawLog(raw);
        }
        let summaries: Vec<&SlidingWindowCompressedSummaryEntry> = self
            .older_step_summaries
            .iter()
            .filter(|entry| entry.step_index == step_index)
            .collect();
        if summaries.is_empty() {
            SlidingWindowStepView::NotFound
        } else {
            SlidingWindowStepView::NonAuthoritativeSummaries(summaries)
        }
    }
}

/// Aggregated plan revision summary plus sanitized `TaskPlan` snapshot.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AggregatedPlanRevision {
    pub revision: u32,
    pub goal_summary_masked: String,
    pub status: PlanStatus,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stop_reason: Option<PlanStopReason>,
    pub step_count: usize,
    pub agent_safe_step_count: usize,
    pub approval_required_step_count: usize,
    pub blocked_step_count: usize,
    pub plan: TaskPlan,
}

/// Sanitized, untrusted-tagged record of a single delegated step.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AggregatedStepRecord {
    pub revision: u32,
    pub step_index: u32,
    pub role: SubagentRole,
    pub step_status: PlanStepStatus,
    pub subagent_status: SubagentStatus,
    pub summary_masked: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub findings_masked: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub evaluated_commands: Vec<EvaluatedAgentCommand>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub blocking_reason_masked: Option<String>,
    pub timed_out: bool,
    pub execution_deferred: bool,
    pub executed_agent_safe_commands: usize,
    pub duration_ms: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub review_verdict: Option<ReviewVerdict>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub loop_decision: Option<PlanLoopDecision>,
    pub trust_level: String,
}

/// Aggregated Investigation snapshot preserving evidence, uncertainties, and truncated artifact flags.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AggregatedInvestigationSnapshot {
    pub summary_masked: String,
    pub sufficient: bool,
    pub executed_agent_safe_count: usize,
    pub evidence: Vec<InvestigationEvidenceItem>,
    pub uncertainties_masked: Vec<String>,
    pub collected_artifacts: Vec<CollectedReadOnlyArtifact>,
    pub trust_level: String,
}

/// Aggregated Analysis snapshot preserving conclusion, evidence, uncertainties, and Head/Tail compression metadata.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AggregatedAnalysisSnapshot {
    pub root_cause_analysis_masked: String,
    pub conclusion_masked: String,
    pub confidence_sufficient: bool,
    pub any_truncated: bool,
    pub evidence: Vec<AnalysisEvidenceItem>,
    pub uncertainties_masked: Vec<String>,
    pub compression_reports: Vec<CompressedArtifactReport>,
    pub trust_level: String,
}

/// Aggregated Review snapshot preserving verdict, discrepancies, and Phase 4 authorization boundary.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AggregatedReviewSnapshot {
    pub verdict: ReviewVerdict,
    pub rationale_masked: String,
    pub supports_conclusion: bool,
    pub truncation_dependency_detected: bool,
    pub discrepancies: Vec<ReviewDiscrepancy>,
    pub verified_evidence: Vec<ReviewEvidenceItem>,
    pub remaining_uncertainties_masked: Vec<String>,
    pub suggested_loop_decision: PlanLoopDecision,
    /// Always preserved from ReviewResult (`false` in Phase 4; Review never authorizes execution).
    pub execution_authorized_by_review: bool,
    pub trust_level: String,
}

/// Consolidated evidence citation with provenance stage and untrusted tag.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AggregatedEvidenceItem {
    pub stage: SubagentRole,
    pub source_masked: String,
    pub detail_masked: String,
    pub trust_level: String,
}

/// Explicit uncertainty or discrepancy notice retained in the aggregated result.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AggregatedUncertaintyItem {
    pub source: String,
    pub detail_masked: String,
    pub trust_level: String,
}

/// Notice for an investigation artifact whose excerpt was truncated.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TruncatedArtifactNotice {
    pub source_kind_masked: String,
    pub source_label_masked: String,
    pub trust_level: String,
}

/// Consolidated summary of all truncation / Head-Tail compression facts (§7.4).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AggregatedTruncationSummary {
    pub any_truncated: bool,
    pub truncation_dependency_detected: bool,
    pub truncated_investigation_artifacts: Vec<TruncatedArtifactNotice>,
    pub compressed_analysis_reports: Vec<CompressedArtifactReport>,
}

/// Authoritative, deterministically structured result of Phase 4 Step 4.7 Result Aggregation.
///
/// Constructed purely in Rust without calling an AI model or spawning OS processes.
/// Natural-language summary rendering is deferred to Phase 8 (Copilot panel UI).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AggregatedRunResult {
    pub run_id: String,
    pub outcome: AggregatedOutcomeStatus,
    pub is_complete: bool,
    pub raw_plan_status: PlanStatus,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stop_reason: Option<PlanStopReason>,
    pub execution_status: AggregatedExecutionStatus,
    pub has_deferred_execution: bool,
    pub total_steps_executed: u32,
    pub replans_used: u32,
    pub final_plan: TaskPlan,
    pub plan_revisions: Vec<AggregatedPlanRevision>,
    pub step_records: Vec<AggregatedStepRecord>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub latest_investigation: Option<AggregatedInvestigationSnapshot>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub latest_analysis: Option<AggregatedAnalysisSnapshot>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub latest_review: Option<AggregatedReviewSnapshot>,
    pub consolidated_evidence: Vec<AggregatedEvidenceItem>,
    pub uncertainties: Vec<AggregatedUncertaintyItem>,
    pub truncation_summary: AggregatedTruncationSummary,
    pub sliding_window: AggregatedSlidingWindowHistory,
    /// Top-level trust tag (`"untrusted"`): aggregated evidence/logs remain untrusted (D-C10, §7.4).
    pub untrusted_content_trust_level: String,
}

impl AggregatedRunResult {
    /// Wraps this aggregated result in an explicit `UntrustedDataEnvelope` for downstream consumers.
    pub fn to_untrusted_envelope(&self) -> UntrustedDataEnvelope<serde_json::Value> {
        let value = serde_json::to_value(self).unwrap_or_else(|_| serde_json::json!({}));
        UntrustedDataEnvelope::new(UntrustedDataSource::AgentStepSummary, value)
    }

    /// Serializes this aggregated result as untrusted JSON with HTML/tag delimiters (`<`, `>`, `&`)
    /// escaped so embedded terminal/file content cannot inject or spoof prompt boundaries.
    pub fn to_untrusted_json_escaped(&self) -> String {
        serialize_untrusted_json_escaped(&self.to_untrusted_envelope())
    }
}

/// Deterministically aggregates Step 4.6 `DelegationResult` into Step 4.7 `AggregatedRunResult`.
///
/// Guarantees:
/// - Never calls an AI backend or executes OS commands.
/// - Never elevates incomplete/stopped/deferred states to `Completed`.
/// - Masks all surfaced strings with `SecretMasker::mask_all`.
/// - Preserves evidence, uncertainties, Review discrepancies, and Head/Tail truncation facts.
/// - Enforces §7.4 sliding window invariants (`<= 2` canonical raw logs + older non-authoritative summaries).
pub fn aggregate_delegation_result(result: &DelegationResult) -> AggregatedRunResult {
    let masked_stop_reason = result
        .stop_reason
        .clone()
        .or_else(|| result.final_plan.stop_reason.clone())
        .map(mask_stop_reason);

    let step_records: Vec<AggregatedStepRecord> =
        result.step_records.iter().map(mask_step_record).collect();

    let deferred_step_indices: Vec<u32> = step_records
        .iter()
        .filter(|r| r.execution_deferred)
        .map(|r| r.step_index)
        .collect();
    let deferred_command_count: usize = step_records
        .iter()
        .filter(|r| r.execution_deferred)
        .map(|r| {
            r.evaluated_commands
                .iter()
                .filter(|c| c.is_agent_safe())
                .count()
                .max(1)
        })
        .sum();
    let total_executed_commands: usize = step_records
        .iter()
        .map(|r| r.executed_agent_safe_commands)
        .sum();

    let outcome = resolve_outcome_status(
        result.final_status,
        masked_stop_reason.as_ref(),
        &step_records,
        &deferred_step_indices,
        deferred_command_count,
    );

    let has_deferred_execution = !deferred_step_indices.is_empty();
    let uncompleted_step_count = result
        .final_plan
        .steps
        .iter()
        .filter(|s| s.status != PlanStepStatus::Completed)
        .count();

    let execution_status = if has_deferred_execution {
        AggregatedExecutionStatus::DeferredNotExecuted {
            deferred_step_indices: deferred_step_indices.clone(),
            deferred_command_count,
            executed_agent_safe_count: total_executed_commands,
        }
    } else if !outcome.is_completed() {
        AggregatedExecutionStatus::HaltedBeforeCompletion {
            executed_agent_safe_count: total_executed_commands,
            uncompleted_step_count,
        }
    } else if total_executed_commands > 0 {
        AggregatedExecutionStatus::AllPlannedCommandsExecuted {
            executed_count: total_executed_commands,
        }
    } else {
        AggregatedExecutionStatus::NoCommandsExecuted
    };

    let final_plan = mask_task_plan(&result.final_plan);
    let plan_revisions = build_plan_revisions(&result.plan_revisions, &final_plan);

    let latest_investigation = result
        .latest_investigation
        .as_ref()
        .map(build_investigation_snapshot);
    let latest_analysis = result.latest_analysis.as_ref().map(build_analysis_snapshot);
    let latest_review = result.latest_review.as_ref().map(build_review_snapshot);

    let consolidated_evidence = build_consolidated_evidence(
        latest_investigation.as_ref(),
        latest_analysis.as_ref(),
        latest_review.as_ref(),
    );
    let truncation_summary = build_truncation_summary(
        latest_investigation.as_ref(),
        latest_analysis.as_ref(),
        latest_review.as_ref(),
    );
    let uncertainties = build_uncertainties(
        &outcome,
        latest_investigation.as_ref(),
        latest_analysis.as_ref(),
        latest_review.as_ref(),
        &truncation_summary,
    );

    let sliding_window = build_sliding_window_history(
        &result.step_logs_for_sliding_window,
        &result.older_step_summaries,
    );

    AggregatedRunResult {
        run_id: mask_text(&result.run_id),
        is_complete: outcome.is_completed(),
        outcome,
        raw_plan_status: result.final_status,
        stop_reason: masked_stop_reason,
        execution_status,
        has_deferred_execution,
        total_steps_executed: result.total_steps_executed,
        replans_used: result.replans_used,
        final_plan,
        plan_revisions,
        step_records,
        latest_investigation,
        latest_analysis,
        latest_review,
        consolidated_evidence,
        uncertainties,
        truncation_summary,
        sliding_window,
        untrusted_content_trust_level: UNTRUSTED_TRUST_LEVEL.to_string(),
    }
}

fn mask_text(input: &str) -> String {
    mask_all(input).masked_text
}

fn mask_stop_reason(reason: PlanStopReason) -> PlanStopReason {
    match reason {
        PlanStopReason::BlockedByPolicy { step_index, reason } => PlanStopReason::BlockedByPolicy {
            step_index,
            reason: mask_text(&reason),
        },
        PlanStopReason::Failed { reason } => PlanStopReason::Failed {
            reason: mask_text(&reason),
        },
        other => other,
    }
}

fn resolve_outcome_status(
    final_status: PlanStatus,
    stop_reason: Option<&PlanStopReason>,
    step_records: &[AggregatedStepRecord],
    deferred_step_indices: &[u32],
    deferred_command_count: usize,
) -> AggregatedOutcomeStatus {
    if let Some(reason) = stop_reason {
        return match reason {
            PlanStopReason::StepLimitExceeded {
                actual_steps,
                max_steps,
            } => AggregatedOutcomeStatus::StoppedStepLimitExceeded {
                actual_steps: *actual_steps,
                max_steps: *max_steps,
            },
            PlanStopReason::StepTimeout {
                step_index,
                timeout_secs,
                started_at_ms,
                via,
            } => AggregatedOutcomeStatus::StoppedStepTimeout {
                step_index: *step_index,
                timeout_secs: *timeout_secs,
                started_at_ms: *started_at_ms,
                via: via.clone(),
            },
            PlanStopReason::ApprovalRequired { step_index } => {
                AggregatedOutcomeStatus::IncompleteAwaitingApproval {
                    step_index: *step_index,
                }
            }
            PlanStopReason::BlockedByPolicy { step_index, reason } => {
                AggregatedOutcomeStatus::StoppedBlockedByPolicy {
                    step_index: *step_index,
                    reason: mask_text(reason),
                }
            }
            PlanStopReason::ReplanLimitExceeded {
                replans,
                max_replans,
            } => AggregatedOutcomeStatus::StoppedReplanLimitExceeded {
                replans: *replans,
                max_replans: *max_replans,
            },
            PlanStopReason::Failed { reason } => AggregatedOutcomeStatus::Failed {
                reason: mask_text(reason),
            },
            PlanStopReason::UserCancelled => AggregatedOutcomeStatus::StoppedUserCancelled,
        };
    }

    if let Some(failed_step) = step_records.iter().find(|r| {
        matches!(
            r.subagent_status,
            SubagentStatus::Failed | SubagentStatus::MalformedOutput
        ) || r.step_status == PlanStepStatus::Failed
    }) {
        let reason = failed_step
            .blocking_reason_masked
            .clone()
            .unwrap_or_else(|| failed_step.summary_masked.clone());
        return AggregatedOutcomeStatus::Failed {
            reason: mask_text(&reason),
        };
    }

    if let Some(approval_step) = step_records
        .iter()
        .find(|r| r.subagent_status == SubagentStatus::RequiresApprovalNotExecuted)
    {
        return AggregatedOutcomeStatus::IncompleteAwaitingApproval {
            step_index: approval_step.step_index,
        };
    }

    if let Some(blocked_step) = step_records
        .iter()
        .find(|r| r.subagent_status == SubagentStatus::BlockedByPolicy)
    {
        return AggregatedOutcomeStatus::StoppedBlockedByPolicy {
            step_index: blocked_step.step_index,
            reason: blocked_step
                .blocking_reason_masked
                .clone()
                .unwrap_or_else(|| blocked_step.summary_masked.clone()),
        };
    }

    match final_status {
        PlanStatus::Failed => AggregatedOutcomeStatus::Failed {
            reason: "Run failed without explicit stop reason".to_string(),
        },
        PlanStatus::Stopped => AggregatedOutcomeStatus::Failed {
            reason: "Run stopped without explicit stop reason".to_string(),
        },
        PlanStatus::Pending | PlanStatus::Running => {
            AggregatedOutcomeStatus::IncompleteInProgress {
                plan_status: final_status,
            }
        }
        PlanStatus::Completed => {
            if !deferred_step_indices.is_empty() {
                AggregatedOutcomeStatus::IncompleteExecutionDeferred {
                    deferred_step_indices: deferred_step_indices.to_vec(),
                    deferred_command_count,
                }
            } else {
                AggregatedOutcomeStatus::Completed
            }
        }
    }
}

fn mask_evaluated_command(cmd: &EvaluatedAgentCommand) -> EvaluatedAgentCommand {
    let mut cloned = cmd.clone();
    cloned.raw_command = mask_text(&cloned.raw_command);
    cloned.evaluation.reason = mask_text(&cloned.evaluation.reason);
    cloned
}

fn mask_planned_step(step: &PlannedStep) -> PlannedStep {
    let mut cloned = step.clone();
    cloned.objective = mask_text(&cloned.objective);
    cloned.inputs = cloned.inputs.iter().map(|i| mask_text(i)).collect();
    cloned.expected_output = mask_text(&cloned.expected_output);
    cloned.evaluated_commands = cloned
        .evaluated_commands
        .iter()
        .map(mask_evaluated_command)
        .collect();
    cloned.gate_note = cloned.gate_note.as_deref().map(mask_text);
    cloned
}

fn mask_task_plan(plan: &TaskPlan) -> TaskPlan {
    let mut cloned = plan.clone();
    cloned.goal_summary = mask_text(&cloned.goal_summary);
    cloned.stop_reason = cloned.stop_reason.clone().map(mask_stop_reason);
    cloned.steps = cloned.steps.iter().map(mask_planned_step).collect();
    cloned
}

fn build_plan_revisions(
    revisions: &[TaskPlan],
    fallback_final_plan: &TaskPlan,
) -> Vec<AggregatedPlanRevision> {
    let plans: Vec<TaskPlan> = if revisions.is_empty() {
        vec![fallback_final_plan.clone()]
    } else {
        revisions.iter().map(mask_task_plan).collect()
    };

    plans
        .into_iter()
        .map(|plan| {
            let agent_safe_step_count = plan
                .steps
                .iter()
                .filter(|s| s.gate == crate::agent::task_planner::PlannedStepGate::AllowedAgentSafe)
                .count();
            let approval_required_step_count =
                plan.steps.iter().filter(|s| s.requires_approval()).count();
            let blocked_step_count = plan.steps.iter().filter(|s| s.is_blocked()).count();
            AggregatedPlanRevision {
                revision: plan.revision,
                goal_summary_masked: plan.goal_summary.clone(),
                status: plan.status,
                stop_reason: plan.stop_reason.clone(),
                step_count: plan.steps.len(),
                agent_safe_step_count,
                approval_required_step_count,
                blocked_step_count,
                plan,
            }
        })
        .collect()
}

fn mask_step_record(record: &DelegatedStepRecord) -> AggregatedStepRecord {
    AggregatedStepRecord {
        revision: record.revision,
        step_index: record.step_index,
        role: record.role,
        step_status: record.step_status,
        subagent_status: record.subagent_output.status,
        summary_masked: mask_text(&record.subagent_output.summary),
        findings_masked: record
            .subagent_output
            .findings
            .iter()
            .map(|f| mask_text(f))
            .collect(),
        evaluated_commands: record
            .subagent_output
            .evaluated_commands
            .iter()
            .map(mask_evaluated_command)
            .collect(),
        blocking_reason_masked: record
            .subagent_output
            .blocking_reason
            .as_deref()
            .map(mask_text),
        timed_out: record.timed_out,
        execution_deferred: record.execution_deferred,
        executed_agent_safe_commands: record.executed_agent_safe_commands,
        duration_ms: record.duration_ms,
        review_verdict: record.review_verdict,
        loop_decision: record.loop_decision.clone().map(|d| match d {
            PlanLoopDecision::Replan { reason } => PlanLoopDecision::Replan {
                reason: mask_text(&reason),
            },
            PlanLoopDecision::Stop { reason } => PlanLoopDecision::Stop {
                reason: mask_stop_reason(reason),
            },
            PlanLoopDecision::Continue => PlanLoopDecision::Continue,
        }),
        trust_level: UNTRUSTED_TRUST_LEVEL.to_string(),
    }
}

fn build_investigation_snapshot(inv: &InvestigationResult) -> AggregatedInvestigationSnapshot {
    AggregatedInvestigationSnapshot {
        summary_masked: mask_text(&inv.subagent_output.summary),
        sufficient: inv.sufficient,
        executed_agent_safe_count: inv.executed_agent_safe_count,
        evidence: inv
            .evidence
            .iter()
            .map(|e| InvestigationEvidenceItem {
                source: mask_text(&e.source),
                fact: mask_text(&e.fact),
            })
            .collect(),
        uncertainties_masked: inv.uncertainties.iter().map(|u| mask_text(u)).collect(),
        collected_artifacts: inv
            .collected_artifacts
            .iter()
            .map(|a| CollectedReadOnlyArtifact {
                source_kind: mask_text(&a.source_kind),
                source_label: mask_text(&a.source_label),
                masked_excerpt: mask_text(&a.masked_excerpt),
                truncated: a.truncated,
            })
            .collect(),
        trust_level: UNTRUSTED_TRUST_LEVEL.to_string(),
    }
}

fn build_analysis_snapshot(ana: &AnalysisResult) -> AggregatedAnalysisSnapshot {
    AggregatedAnalysisSnapshot {
        root_cause_analysis_masked: mask_text(&ana.root_cause_analysis),
        conclusion_masked: mask_text(&ana.conclusion),
        confidence_sufficient: ana.confidence_sufficient,
        any_truncated: ana.any_truncated,
        evidence: ana
            .evidence
            .iter()
            .map(|e| AnalysisEvidenceItem {
                source: mask_text(&e.source),
                fact: mask_text(&e.fact),
            })
            .collect(),
        uncertainties_masked: ana.uncertainties.iter().map(|u| mask_text(u)).collect(),
        compression_reports: ana
            .compression_reports
            .iter()
            .map(|r| CompressedArtifactReport {
                source_label: mask_text(&r.source_label),
                trust_level: UNTRUSTED_TRUST_LEVEL.to_string(),
                redaction_count: r.redaction_count,
                was_binary: r.was_binary,
                compression: r.compression.clone(),
            })
            .collect(),
        trust_level: UNTRUSTED_TRUST_LEVEL.to_string(),
    }
}

fn build_review_snapshot(rev: &ReviewResult) -> AggregatedReviewSnapshot {
    AggregatedReviewSnapshot {
        verdict: rev.verdict,
        rationale_masked: mask_text(&rev.rationale),
        supports_conclusion: rev.supports_conclusion,
        truncation_dependency_detected: rev.truncation_dependency_detected,
        discrepancies: rev
            .discrepancies
            .iter()
            .map(|d| ReviewDiscrepancy {
                category: d.category,
                location: mask_text(&d.location),
                description: mask_text(&d.description),
            })
            .collect(),
        verified_evidence: rev
            .verified_evidence
            .iter()
            .map(|e| ReviewEvidenceItem {
                source: mask_text(&e.source),
                verification: mask_text(&e.verification),
            })
            .collect(),
        remaining_uncertainties_masked: rev
            .remaining_uncertainties
            .iter()
            .map(|u| mask_text(u))
            .collect(),
        suggested_loop_decision: rev.suggested_loop_decision.clone(),
        // Phase 4 invariant: Review never authorizes execution regardless of upstream flag/verdict.
        execution_authorized_by_review: false,
        trust_level: UNTRUSTED_TRUST_LEVEL.to_string(),
    }
}

fn build_consolidated_evidence(
    inv: Option<&AggregatedInvestigationSnapshot>,
    ana: Option<&AggregatedAnalysisSnapshot>,
    rev: Option<&AggregatedReviewSnapshot>,
) -> Vec<AggregatedEvidenceItem> {
    let mut items = Vec::new();
    if let Some(i) = inv {
        for ev in &i.evidence {
            items.push(AggregatedEvidenceItem {
                stage: SubagentRole::Investigation,
                source_masked: ev.source.clone(),
                detail_masked: ev.fact.clone(),
                trust_level: UNTRUSTED_TRUST_LEVEL.to_string(),
            });
        }
    }
    if let Some(a) = ana {
        for ev in &a.evidence {
            items.push(AggregatedEvidenceItem {
                stage: SubagentRole::Analysis,
                source_masked: ev.source.clone(),
                detail_masked: ev.fact.clone(),
                trust_level: UNTRUSTED_TRUST_LEVEL.to_string(),
            });
        }
    }
    if let Some(r) = rev {
        for ev in &r.verified_evidence {
            items.push(AggregatedEvidenceItem {
                stage: SubagentRole::Review,
                source_masked: ev.source.clone(),
                detail_masked: ev.verification.clone(),
                trust_level: UNTRUSTED_TRUST_LEVEL.to_string(),
            });
        }
    }
    items
}

fn build_truncation_summary(
    inv: Option<&AggregatedInvestigationSnapshot>,
    ana: Option<&AggregatedAnalysisSnapshot>,
    rev: Option<&AggregatedReviewSnapshot>,
) -> AggregatedTruncationSummary {
    let truncated_investigation_artifacts: Vec<TruncatedArtifactNotice> = inv
        .map(|i| {
            i.collected_artifacts
                .iter()
                .filter(|a| a.truncated)
                .map(|a| TruncatedArtifactNotice {
                    source_kind_masked: a.source_kind.clone(),
                    source_label_masked: a.source_label.clone(),
                    trust_level: UNTRUSTED_TRUST_LEVEL.to_string(),
                })
                .collect()
        })
        .unwrap_or_default();

    let compressed_analysis_reports = ana
        .map(|a| a.compression_reports.clone())
        .unwrap_or_default();

    let any_truncated = !truncated_investigation_artifacts.is_empty()
        || ana.is_some_and(|a| {
            a.any_truncated
                || a.compression_reports
                    .iter()
                    .any(|r| r.compression.truncated)
        });
    let truncation_dependency_detected = rev.is_some_and(|r| r.truncation_dependency_detected);

    AggregatedTruncationSummary {
        any_truncated,
        truncation_dependency_detected,
        truncated_investigation_artifacts,
        compressed_analysis_reports,
    }
}

fn build_uncertainties(
    outcome: &AggregatedOutcomeStatus,
    inv: Option<&AggregatedInvestigationSnapshot>,
    ana: Option<&AggregatedAnalysisSnapshot>,
    rev: Option<&AggregatedReviewSnapshot>,
    truncation: &AggregatedTruncationSummary,
) -> Vec<AggregatedUncertaintyItem> {
    let mut list = Vec::new();

    if let Some(i) = inv {
        for u in &i.uncertainties_masked {
            list.push(AggregatedUncertaintyItem {
                source: "investigation".to_string(),
                detail_masked: u.clone(),
                trust_level: UNTRUSTED_TRUST_LEVEL.to_string(),
            });
        }
    }
    if let Some(a) = ana {
        for u in &a.uncertainties_masked {
            list.push(AggregatedUncertaintyItem {
                source: "analysis".to_string(),
                detail_masked: u.clone(),
                trust_level: UNTRUSTED_TRUST_LEVEL.to_string(),
            });
        }
    }
    if let Some(r) = rev {
        for u in &r.remaining_uncertainties_masked {
            list.push(AggregatedUncertaintyItem {
                source: "review".to_string(),
                detail_masked: u.clone(),
                trust_level: UNTRUSTED_TRUST_LEVEL.to_string(),
            });
        }
        for d in &r.discrepancies {
            list.push(AggregatedUncertaintyItem {
                source: format!("review_discrepancy:{:?}", d.category),
                detail_masked: format!("[{}] {}", d.location, d.description),
                trust_level: UNTRUSTED_TRUST_LEVEL.to_string(),
            });
        }
    }
    if truncation.any_truncated {
        list.push(AggregatedUncertaintyItem {
            source: "truncation_metadata".to_string(),
            detail_masked:
                "One or more investigation/analysis inputs were truncated or Head/Tail compressed; check truncation_summary for omitted ranges."
                    .to_string(),
            trust_level: UNTRUSTED_TRUST_LEVEL.to_string(),
        });
    }
    if truncation.truncation_dependency_detected {
        list.push(AggregatedUncertaintyItem {
            source: "truncation_dependency".to_string(),
            detail_masked:
                "Review detected that the analysis conclusion may depend on truncated/omitted output ranges."
                    .to_string(),
            trust_level: UNTRUSTED_TRUST_LEVEL.to_string(),
        });
    }
    if outcome.is_execution_deferred() {
        list.push(AggregatedUncertaintyItem {
            source: "execution_deferred".to_string(),
            detail_masked:
                "Execution step(s) with verified AgentSafe commands were deferred and have NOT been executed."
                    .to_string(),
            trust_level: UNTRUSTED_TRUST_LEVEL.to_string(),
        });
    }

    list
}

fn summarize_to_1_2_lines_masked(raw_output: &str) -> String {
    let masked = mask_text(raw_output);
    let summary: String = masked
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .take(2)
        .collect::<Vec<_>>()
        .join(" | ");
    if summary.is_empty() {
        "(empty output)".to_string()
    } else {
        summary
    }
}

fn build_sliding_window_history(
    raw_logs: &[AgentStepLogContext],
    existing_summaries: &[AgentStepSummaryContext],
) -> AggregatedSlidingWindowHistory {
    let overflow_count = raw_logs
        .len()
        .saturating_sub(AGENT_SLIDING_WINDOW_RAW_STEPS);

    let (evicted_logs, retained_logs) = raw_logs.split_at(overflow_count);

    let recent_raw_logs: Vec<SlidingWindowRawLogEntry> = retained_logs
        .iter()
        .map(|entry| SlidingWindowRawLogEntry {
            step_index: entry.step_index,
            command_masked: mask_text(&entry.command),
            exit_code: entry.exit_code,
            raw_output_masked: mask_text(&entry.raw_output),
            trust_level: UNTRUSTED_TRUST_LEVEL.to_string(),
            is_authoritative_raw_log: true,
        })
        .collect();

    let retained_step_indices: HashSet<u32> = recent_raw_logs
        .iter()
        .map(|entry| entry.step_index)
        .collect();

    let mut older_step_summaries: Vec<SlidingWindowCompressedSummaryEntry> =
        Vec::with_capacity(existing_summaries.len() + evicted_logs.len());

    for entry in existing_summaries {
        older_step_summaries.push(SlidingWindowCompressedSummaryEntry {
            step_index: entry.step_index,
            command_masked: mask_text(&entry.command),
            exit_code: entry.exit_code,
            summary_1_2_lines_masked: summarize_to_1_2_lines_masked(&entry.summary_1_2_lines),
            origin: SlidingWindowSummaryOrigin::PriorStepSummary,
            canonical_raw_log_retained_in_window: retained_step_indices.contains(&entry.step_index),
            trust_level: UNTRUSTED_TRUST_LEVEL.to_string(),
            is_authoritative_raw_log: false,
        });
    }

    for entry in evicted_logs {
        older_step_summaries.push(SlidingWindowCompressedSummaryEntry {
            step_index: entry.step_index,
            command_masked: mask_text(&entry.command),
            exit_code: entry.exit_code,
            summary_1_2_lines_masked: summarize_to_1_2_lines_masked(&entry.raw_output),
            origin: SlidingWindowSummaryOrigin::EvictedRawStepLog,
            canonical_raw_log_retained_in_window: retained_step_indices.contains(&entry.step_index),
            trust_level: UNTRUSTED_TRUST_LEVEL.to_string(),
            is_authoritative_raw_log: false,
        });
    }

    AggregatedSlidingWindowHistory {
        max_raw_steps: AGENT_SLIDING_WINDOW_RAW_STEPS,
        authority_rule:
            SlidingWindowAuthorityRule::RecentRawLogsCanonicalOlderSummariesNonAuthoritative,
        overflow_evicted_to_summaries: overflow_count,
        recent_raw_logs,
        older_step_summaries,
    }
}
