use crate::agent::analysis::{run_analysis, AnalysisInput, AnalysisResult, TerminalOutputEntry};
use crate::agent::context::{AgentStepLogContext, AgentStepSummaryContext};
use crate::agent::investigation::{
    run_investigation, AgentSafeCommandExecutor, InvestigationInput, InvestigationResult,
};
use crate::agent::request_analysis::RequestAnalysisResult;
use crate::agent::review::{run_review, ReviewInput, ReviewResult, ReviewVerdict};
use crate::agent::task_planner::{
    create_task_plan, PlanLoopDecision, PlanStatus, PlanStepStatus, PlanStopReason, PlannedStep,
    PlannedStepGate, TaskPlan, TaskPlannerInput, MAX_CONFIGURABLE_STEPS_PER_RUN,
};
use crate::agent::types::{
    AgentModelRouting, AgentSafeCommand, Phase4ExecutionGate, SubagentInput, SubagentOutput,
    SubagentRole, SubagentStatus, UntrustedDataEnvelope, UntrustedDataSource,
    AGENT_SLIDING_WINDOW_RAW_STEPS, DEFAULT_MAX_STEPS_PER_RUN, DEFAULT_STEP_TIMEOUT_SECS,
};
use crate::ai_backend::error::{AiBackendError, AiResult};
use crate::ai_backend::{AiBackend, CapabilityRegistry};
use crate::command_policy::AgentPolicyAction;
use crate::history_store::{AiHistoryContext, HistoryStore};
use crate::secret_masker::mask_all;
use futures_util::future::BoxFuture;
use serde::{Deserialize, Serialize};
use std::path::Path;
use std::time::{Duration, Instant};

/// Default maximum replanning cycles per Autopilot run (Option B decision: max_replans = 2).
pub const DEFAULT_MAX_REPLANS_PER_RUN: u32 = 2;

/// Hard upper bound for configurable replans per run (unlimited replanning is forbidden).
pub const MAX_CONFIGURABLE_REPLANS_PER_RUN: u32 = 5;

/// Hard upper bound for configurable per-step timeout in seconds (unlimited timeout is forbidden).
pub const MAX_CONFIGURABLE_STEP_TIMEOUT_SECS: u64 = 600;

/// Bounded loop configuration for Step 4.6 Subagent Delegation (§7.3).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DelegationConfig {
    /// Maximum total steps executed in a single run across all replans (default: 20).
    pub max_steps_per_run: u32,
    /// Per-step execution timeout (default: 120s). Cannot be zero or exceed hard cap.
    pub step_timeout: Duration,
    /// Maximum replanning cycles on `PlanLoopDecision::Replan` (default: 2, Option B).
    pub max_replans: u32,
}

impl Default for DelegationConfig {
    fn default() -> Self {
        Self {
            max_steps_per_run: DEFAULT_MAX_STEPS_PER_RUN,
            step_timeout: Duration::from_secs(DEFAULT_STEP_TIMEOUT_SECS),
            max_replans: DEFAULT_MAX_REPLANS_PER_RUN,
        }
    }
}

impl DelegationConfig {
    /// Validates bounded limits so neither steps, timeout, nor replans can ever be unlimited.
    pub fn validate(&self) -> AiResult<()> {
        if self.max_steps_per_run == 0 || self.max_steps_per_run > MAX_CONFIGURABLE_STEPS_PER_RUN {
            return Err(AiBackendError::InvalidRequest {
                reason: format!(
                    "max_steps_per_run must be within 1..={MAX_CONFIGURABLE_STEPS_PER_RUN}"
                ),
            });
        }
        if self.step_timeout.is_zero()
            || self.step_timeout > Duration::from_secs(MAX_CONFIGURABLE_STEP_TIMEOUT_SECS)
        {
            return Err(AiBackendError::InvalidRequest {
                reason: format!(
                    "step_timeout must be > 0 and <= {MAX_CONFIGURABLE_STEP_TIMEOUT_SECS}s"
                ),
            });
        }
        if self.max_replans > MAX_CONFIGURABLE_REPLANS_PER_RUN {
            return Err(AiBackendError::InvalidRequest {
                reason: format!(
                    "max_replans must be within 0..={MAX_CONFIGURABLE_REPLANS_PER_RUN}"
                ),
            });
        }
        Ok(())
    }
}

/// Context passed to `DelegationDriver` when invoking a step or triggering Option B replanning.
#[derive(Debug, Clone)]
pub struct DelegationRunContext {
    pub run_id: String,
    pub session_id: String,
    pub pane_id: Option<String>,
    pub workspace_root: Option<String>,
    pub cwd: Option<String>,
    pub shell: Option<String>,
    pub user_request: String,
    pub request_analysis: RequestAnalysisResult,
    pub history_context: Option<AiHistoryContext>,
    pub recent_step_logs: Vec<AgentStepLogContext>,
    pub older_step_summaries: Vec<AgentStepSummaryContext>,
    pub latest_investigation: Option<InvestigationResult>,
    pub latest_analysis: Option<AnalysisResult>,
    pub latest_review: Option<ReviewResult>,
    pub allow_file_creation: bool,
    pub allow_tee: bool,
    pub home_dir: Option<std::path::PathBuf>,
    pub locale: crate::messages::Locale,
}

/// Output produced by a `DelegationDriver` for a single Investigation / Analysis / Review step.
#[derive(Debug, Clone)]
pub enum DelegatedSubagentOutcome {
    Investigation(Box<InvestigationResult>),
    Analysis(Box<AnalysisResult>),
    Review(Box<ReviewResult>),
}

impl DelegatedSubagentOutcome {
    pub fn subagent_output(&self) -> &SubagentOutput {
        match self {
            Self::Investigation(r) => &r.subagent_output,
            Self::Analysis(r) => &r.subagent_output,
            Self::Review(r) => &r.subagent_output,
        }
    }
}

/// Abstraction over Subagent execution and Option B replanning so `run_delegation` can run
/// both against real `AiBackend` Steps 4.2–4.5 (`AiBackendDelegationDriver`) and deterministic mocks.
pub trait DelegationDriver: Send + Sync {
    fn run_investigation_step<'a>(
        &'a self,
        step: &'a PlannedStep,
        subagent_input: SubagentInput,
        ctx: &'a DelegationRunContext,
        safe_executor: Option<&'a dyn AgentSafeCommandExecutor>,
    ) -> BoxFuture<'a, AiResult<InvestigationResult>>;

    fn run_analysis_step<'a>(
        &'a self,
        step: &'a PlannedStep,
        subagent_input: SubagentInput,
        ctx: &'a DelegationRunContext,
    ) -> BoxFuture<'a, AiResult<AnalysisResult>>;

    fn run_review_step<'a>(
        &'a self,
        step: &'a PlannedStep,
        subagent_input: SubagentInput,
        current_plan: &'a TaskPlan,
        ctx: &'a DelegationRunContext,
    ) -> BoxFuture<'a, AiResult<ReviewResult>>;

    fn replan_task<'a>(
        &'a self,
        replan_reason: &'a str,
        next_revision: u32,
        remaining_step_budget: u32,
        ctx: &'a DelegationRunContext,
    ) -> BoxFuture<'a, AiResult<TaskPlan>>;
}

/// Production `DelegationDriver` wiring Steps 4.2–4.5 on top of `AiBackend` + `CapabilityRegistry`.
pub struct AiBackendDelegationDriver<'a> {
    pub backend: &'a dyn AiBackend,
    pub registry: &'a CapabilityRegistry,
    pub routing: &'a AgentModelRouting,
    pub history_store: Option<&'a HistoryStore>,
}

impl<'a> DelegationDriver for AiBackendDelegationDriver<'a> {
    fn run_investigation_step<'b>(
        &'b self,
        step: &'b PlannedStep,
        subagent_input: SubagentInput,
        ctx: &'b DelegationRunContext,
        safe_executor: Option<&'b dyn AgentSafeCommandExecutor>,
    ) -> BoxFuture<'b, AiResult<InvestigationResult>> {
        Box::pin(async move {
            let mut inv_input = InvestigationInput::from_subagent_input(subagent_input);
            inv_input.evaluated_commands = step.evaluated_commands.clone();
            inv_input.planned_gate = Some(step.gate);
            inv_input.cwd = ctx.cwd.clone();
            inv_input.shell = ctx.shell.clone();
            inv_input.history_context = ctx.history_context.clone();
            inv_input.recent_step_logs = ctx.recent_step_logs.clone();
            inv_input.older_step_summaries = ctx.older_step_summaries.clone();
            inv_input.allow_file_creation = ctx.allow_file_creation;
            inv_input.allow_tee = ctx.allow_tee;
            inv_input.home_dir = ctx.home_dir.clone();
            inv_input.locale = ctx.locale;

            run_investigation(
                self.backend,
                self.registry,
                self.routing,
                &inv_input,
                self.history_store,
                safe_executor,
            )
            .await
        })
    }

    fn run_analysis_step<'b>(
        &'b self,
        step: &'b PlannedStep,
        subagent_input: SubagentInput,
        ctx: &'b DelegationRunContext,
    ) -> BoxFuture<'b, AiResult<AnalysisResult>> {
        Box::pin(async move {
            let mut ana_input = if let Some(inv) = &ctx.latest_investigation {
                let mut built = AnalysisInput::from_investigation(
                    Some(step),
                    inv,
                    subagent_input.delegation_id.clone(),
                    subagent_input.run_id.clone(),
                    subagent_input.session_id.clone(),
                    subagent_input.pane_id.clone(),
                    subagent_input.workspace_root.clone(),
                );
                built.subagent_input = subagent_input;
                built
            } else {
                AnalysisInput::from_subagent_input(subagent_input)
            };

            ana_input.cwd = ctx.cwd.clone();
            ana_input.shell = ctx.shell.clone();
            ana_input.history_context = ctx.history_context.clone();
            ana_input.recent_step_logs = ctx.recent_step_logs.clone();
            ana_input.older_step_summaries = ctx.older_step_summaries.clone();

            for log in &ctx.recent_step_logs {
                ana_input.terminal_outputs.push(TerminalOutputEntry {
                    source_label: format!("step_{}", log.step_index),
                    command: Some(log.command.clone()),
                    exit_code: log.exit_code,
                    raw_output: log.raw_output.clone(),
                });
            }

            run_analysis(self.backend, self.registry, self.routing, &ana_input).await
        })
    }

    fn run_review_step<'b>(
        &'b self,
        step: &'b PlannedStep,
        subagent_input: SubagentInput,
        current_plan: &'b TaskPlan,
        ctx: &'b DelegationRunContext,
    ) -> BoxFuture<'b, AiResult<ReviewResult>> {
        Box::pin(async move {
            let mut rev_input = ReviewInput::from_pipeline(
                Some(step),
                Some(current_plan),
                ctx.latest_investigation.as_ref(),
                ctx.latest_analysis.as_ref(),
                subagent_input.delegation_id.clone(),
                subagent_input.run_id.clone(),
                subagent_input.session_id.clone(),
                subagent_input.pane_id.clone(),
                subagent_input.workspace_root.clone(),
            );
            rev_input.subagent_input = subagent_input;
            rev_input.cwd = ctx.cwd.clone();
            rev_input.shell = ctx.shell.clone();
            rev_input.history_context = ctx.history_context.clone();
            rev_input.recent_step_logs = ctx.recent_step_logs.clone();
            rev_input.older_step_summaries = ctx.older_step_summaries.clone();

            run_review(self.backend, self.registry, self.routing, &rev_input).await
        })
    }

    fn replan_task<'b>(
        &'b self,
        replan_reason: &'b str,
        next_revision: u32,
        remaining_step_budget: u32,
        ctx: &'b DelegationRunContext,
    ) -> BoxFuture<'b, AiResult<TaskPlan>> {
        Box::pin(async move {
            let mut planner_input = TaskPlannerInput::from_analysis(
                format!(
                    "{}\n\n[Replan Trigger (untrusted context)]: {}",
                    ctx.user_request,
                    mask_all(replan_reason).masked_text
                ),
                ctx.request_analysis.clone(),
                ctx.session_id.clone(),
            );
            planner_input.pane_id = ctx.pane_id.clone();
            planner_input.workspace_root = ctx.workspace_root.clone();
            planner_input.cwd = ctx.cwd.clone();
            planner_input.shell = ctx.shell.clone();
            planner_input.history_context = ctx.history_context.clone();
            planner_input.recent_step_logs = ctx.recent_step_logs.clone();
            planner_input.older_step_summaries = ctx.older_step_summaries.clone();
            planner_input.max_steps_per_run = remaining_step_budget;
            planner_input.revision = next_revision;
            planner_input.allow_file_creation = ctx.allow_file_creation;
            planner_input.allow_tee = ctx.allow_tee;
            planner_input.locale = ctx.locale;

            let res =
                create_task_plan(self.backend, self.registry, self.routing, &planner_input).await?;
            Ok(res.plan)
        })
    }
}

/// Execution record emitted per delegated step for auditability and Step 4.7 Result Aggregation.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DelegatedStepRecord {
    pub revision: u32,
    pub step_index: u32,
    pub role: SubagentRole,
    pub subagent_input: SubagentInput,
    pub subagent_output: SubagentOutput,
    pub step_status: PlanStepStatus,
    pub timed_out: bool,
    /// True when an `Execution` step contained verified `AgentSafeCommand`s but no Phase 7 executor was provided.
    pub execution_deferred: bool,
    pub executed_agent_safe_commands: usize,
    pub duration_ms: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub review_verdict: Option<ReviewVerdict>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub loop_decision: Option<PlanLoopDecision>,
}

/// Final outcome of Step 4.6 Subagent Delegation across one or more plan revisions.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DelegationResult {
    pub run_id: String,
    pub final_status: PlanStatus,
    pub stop_reason: Option<PlanStopReason>,
    pub final_plan: TaskPlan,
    pub plan_revisions: Vec<TaskPlan>,
    pub step_records: Vec<DelegatedStepRecord>,
    pub total_steps_executed: u32,
    pub replans_used: u32,
    pub latest_investigation: Option<InvestigationResult>,
    pub latest_analysis: Option<AnalysisResult>,
    pub latest_review: Option<ReviewResult>,
    pub step_logs_for_sliding_window: Vec<AgentStepLogContext>,
    pub older_step_summaries: Vec<AgentStepSummaryContext>,
}

/// Input bundle for `run_delegation`.
#[derive(Debug, Clone)]
pub struct DelegationInput {
    pub run_id: String,
    pub session_id: String,
    pub pane_id: Option<String>,
    pub workspace_root: Option<String>,
    pub cwd: Option<String>,
    pub shell: Option<String>,
    pub user_request: String,
    pub request_analysis: RequestAnalysisResult,
    pub initial_plan: TaskPlan,
    pub history_context: Option<AiHistoryContext>,
    pub initial_step_logs: Vec<AgentStepLogContext>,
    pub initial_step_summaries: Vec<AgentStepSummaryContext>,
    pub allow_file_creation: bool,
    pub allow_tee: bool,
    pub home_dir: Option<std::path::PathBuf>,
    pub locale: crate::messages::Locale,
}

/// Executes Step 4.6 Subagent Delegation and §7.3 bounded Autopilot loop:
/// - Refuses to start plans where `can_start_delegation() == false` (oversized, empty, or non-Pending)
/// - Enforces Step 1.8 / Step 4.2 gates: `AgentBlock` and `AgentReview` steps NEVER execute and stop the run
/// - Enforces §7.3 per-run step limit (default 20, cumulative across replans) and per-step timeout (default 120s, never auto-continues)
/// - Implements Option B replanning (`max_replans = 2` default) when Review returns `PlanLoopDecision::Replan`
/// - Restricts `Execution` steps strictly to `AgentSafeCommand` via `AgentSafeCommandExecutor` (deferring explicitly if `None`).
pub async fn run_delegation(
    driver: &dyn DelegationDriver,
    safe_executor: Option<&dyn AgentSafeCommandExecutor>,
    config: &DelegationConfig,
    input: DelegationInput,
) -> AiResult<DelegationResult> {
    config.validate()?;
    if !input.initial_plan.can_start_delegation() {
        return Err(AiBackendError::InvalidRequest {
            reason:
                "cannot start delegation: task plan is not Pending, is empty, or exceeds step limit"
                    .to_string(),
        });
    }

    let mut current_plan = input.initial_plan;
    if let Some(review_step_index) = find_review_step_missing_input(&current_plan, false) {
        let stop_reason = PlanStopReason::Failed {
            reason: missing_review_input_reason(review_step_index),
        };
        current_plan.mark_stopped(stop_reason.clone());
        return Ok(DelegationResult {
            run_id: input.run_id,
            final_status: current_plan.status,
            stop_reason: Some(stop_reason),
            final_plan: current_plan.clone(),
            plan_revisions: vec![current_plan],
            step_records: Vec::new(),
            total_steps_executed: 0,
            replans_used: 0,
            latest_investigation: None,
            latest_analysis: None,
            latest_review: None,
            step_logs_for_sliding_window: input
                .initial_step_logs
                .into_iter()
                .rev()
                .take(AGENT_SLIDING_WINDOW_RAW_STEPS)
                .collect::<Vec<_>>()
                .into_iter()
                .rev()
                .collect(),
            older_step_summaries: input.initial_step_summaries,
        });
    }
    current_plan
        .mark_running()
        .map_err(|reason| AiBackendError::InvalidRequest { reason })?;

    let mut ctx = DelegationRunContext {
        run_id: input.run_id.clone(),
        session_id: input.session_id.clone(),
        pane_id: input.pane_id.clone(),
        workspace_root: input.workspace_root.clone(),
        cwd: input.cwd.clone(),
        shell: input.shell.clone(),
        user_request: input.user_request,
        request_analysis: input.request_analysis,
        history_context: input.history_context,
        recent_step_logs: input
            .initial_step_logs
            .into_iter()
            .rev()
            .take(AGENT_SLIDING_WINDOW_RAW_STEPS)
            .collect::<Vec<_>>()
            .into_iter()
            .rev()
            .collect(),
        older_step_summaries: input.initial_step_summaries,
        latest_investigation: None,
        latest_analysis: None,
        latest_review: None,
        allow_file_creation: input.allow_file_creation,
        allow_tee: input.allow_tee,
        home_dir: input.home_dir,
        locale: input.locale,
    };

    let mut plan_revisions: Vec<TaskPlan> = Vec::new();
    let mut step_records: Vec<DelegatedStepRecord> = Vec::new();
    let mut total_steps_executed: u32 = 0;
    let mut replans_used: u32 = 0;

    'plan_loop: loop {
        let step_count = current_plan.steps.len();
        let mut replan_requested: Option<String> = None;

        for idx in 0..step_count {
            // §7.3 cumulative step limit check BEFORE starting a new step.
            if total_steps_executed >= config.max_steps_per_run {
                let next_step_num = current_plan.steps[idx].step_index;
                current_plan.steps[idx].status = PlanStepStatus::Stopped;
                current_plan.mark_stopped(PlanStopReason::StepLimitExceeded {
                    actual_steps: total_steps_executed as usize + 1,
                    max_steps: config.max_steps_per_run,
                });
                let _ = next_step_num;
                break 'plan_loop;
            }

            let step_snapshot = current_plan.steps[idx].clone();
            let delegation_id = format!(
                "{}-rev{}-step{}",
                ctx.run_id, current_plan.revision, step_snapshot.step_index
            );
            let subagent_input = build_step_subagent_input(&step_snapshot, &delegation_id, &ctx);

            // Step 1.8 / Step 4.2 safety gate enforcement BEFORE dispatching any step.
            let workspace_path = ctx
                .workspace_root
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(Path::new);
            let cwd_path = ctx
                .cwd
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(Path::new);
            let gate_ctx =
                crate::agent_review::normalization::AgentNormalizationContext::with_workspace_and_cwd_paths(
                    workspace_path,
                    cwd_path.or(workspace_path),
                    false,
                )
                .with_file_write_policy(ctx.allow_file_creation, ctx.allow_tee)
                .with_home_dir(ctx.home_dir.clone())
                .with_locale(ctx.locale);
            if let Some((gate_status, stop_reason, blocking_msg)) =
                check_step_policy_gate(&step_snapshot, &gate_ctx)
            {
                current_plan.steps[idx].status = PlanStepStatus::Stopped;
                current_plan.mark_stopped(stop_reason.clone());
                step_records.push(DelegatedStepRecord {
                    revision: current_plan.revision,
                    step_index: step_snapshot.step_index,
                    role: step_snapshot.role,
                    subagent_input,
                    subagent_output: SubagentOutput {
                        delegation_id,
                        role: step_snapshot.role,
                        status: gate_status,
                        summary: blocking_msg.clone(),
                        findings: Vec::new(),
                        evaluated_commands: step_snapshot.evaluated_commands.clone(),
                        blocking_reason: Some(blocking_msg),
                    },
                    step_status: PlanStepStatus::Stopped,
                    timed_out: false,
                    execution_deferred: false,
                    executed_agent_safe_commands: 0,
                    duration_ms: 0,
                    review_verdict: None,
                    loop_decision: Some(PlanLoopDecision::Stop {
                        reason: stop_reason,
                    }),
                });
                break 'plan_loop;
            }

            current_plan.steps[idx].status = PlanStepStatus::Running;
            total_steps_executed += 1;
            let started_at_ms = current_epoch_ms();
            let started = Instant::now();

            let step_exec = tokio::time::timeout(
                config.step_timeout,
                execute_single_step(
                    driver,
                    safe_executor,
                    &step_snapshot,
                    subagent_input.clone(),
                    &current_plan,
                    &ctx,
                ),
            )
            .await;

            let duration_ms = u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX);

            match step_exec {
                Err(_elapsed) => {
                    // §7.3: Per-step timeout -> mark Stopped, NEVER auto-continue or replan.
                    let timeout_secs = config.step_timeout.as_secs().max(1);
                    let stop_reason = PlanStopReason::StepTimeout {
                        step_index: step_snapshot.step_index,
                        timeout_secs,
                        started_at_ms,
                        via: "delegation".to_string(),
                    };
                    current_plan.steps[idx].status = PlanStepStatus::Stopped;
                    current_plan.mark_stopped(stop_reason.clone());
                    step_records.push(DelegatedStepRecord {
                        revision: current_plan.revision,
                        step_index: step_snapshot.step_index,
                        role: step_snapshot.role,
                        subagent_input,
                        subagent_output: SubagentOutput {
                            delegation_id,
                            role: step_snapshot.role,
                            status: SubagentStatus::Failed,
                            summary: format!(
                                "Step {} timed out after {:?}; auto-continuation is disabled (§7.3).",
                                step_snapshot.step_index, config.step_timeout
                            ),
                            findings: Vec::new(),
                            evaluated_commands: step_snapshot.evaluated_commands.clone(),
                            blocking_reason: Some("step_timeout".to_string()),
                        },
                        step_status: PlanStepStatus::Stopped,
                        timed_out: true,
                        execution_deferred: false,
                        executed_agent_safe_commands: 0,
                        duration_ms,
                        review_verdict: None,
                        loop_decision: Some(PlanLoopDecision::Stop {
                            reason: stop_reason,
                        }),
                    });
                    break 'plan_loop;
                }
                Ok(Err(ai_err)) => {
                    let sub_status =
                        if matches!(ai_err, AiBackendError::MalformedModelOutput { .. }) {
                            SubagentStatus::MalformedOutput
                        } else {
                            SubagentStatus::Failed
                        };
                    let err_msg = ai_err.to_string();
                    current_plan.steps[idx].status = PlanStepStatus::Failed;
                    current_plan.mark_failed(err_msg.clone());
                    step_records.push(DelegatedStepRecord {
                        revision: current_plan.revision,
                        step_index: step_snapshot.step_index,
                        role: step_snapshot.role,
                        subagent_input,
                        subagent_output: SubagentOutput {
                            delegation_id,
                            role: step_snapshot.role,
                            status: sub_status,
                            summary: err_msg.clone(),
                            findings: Vec::new(),
                            evaluated_commands: step_snapshot.evaluated_commands.clone(),
                            blocking_reason: Some(err_msg),
                        },
                        step_status: PlanStepStatus::Failed,
                        timed_out: false,
                        execution_deferred: false,
                        executed_agent_safe_commands: 0,
                        duration_ms,
                        review_verdict: None,
                        loop_decision: None,
                    });
                    break 'plan_loop;
                }
                Ok(Ok(step_out)) => {
                    let sub_out = step_out.subagent_output.clone();
                    if matches!(
                        sub_out.status,
                        SubagentStatus::BlockedByPolicy
                            | SubagentStatus::RequiresApprovalNotExecuted
                    ) {
                        let stop_reason = if sub_out.status == SubagentStatus::BlockedByPolicy {
                            PlanStopReason::BlockedByPolicy {
                                step_index: step_snapshot.step_index,
                                reason: sub_out
                                    .blocking_reason
                                    .clone()
                                    .unwrap_or_else(|| sub_out.summary.clone()),
                            }
                        } else {
                            PlanStopReason::ApprovalRequired {
                                step_index: step_snapshot.step_index,
                            }
                        };
                        current_plan.steps[idx].status = PlanStepStatus::Stopped;
                        current_plan.mark_stopped(stop_reason.clone());
                        step_records.push(DelegatedStepRecord {
                            revision: current_plan.revision,
                            step_index: step_snapshot.step_index,
                            role: step_snapshot.role,
                            subagent_input,
                            subagent_output: sub_out,
                            step_status: PlanStepStatus::Stopped,
                            timed_out: false,
                            execution_deferred: false,
                            executed_agent_safe_commands: 0,
                            duration_ms,
                            review_verdict: None,
                            loop_decision: Some(PlanLoopDecision::Stop {
                                reason: stop_reason,
                            }),
                        });
                        break 'plan_loop;
                    }

                    if matches!(
                        sub_out.status,
                        SubagentStatus::Failed | SubagentStatus::MalformedOutput
                    ) {
                        let reason = sub_out
                            .blocking_reason
                            .clone()
                            .unwrap_or_else(|| sub_out.summary.clone());
                        current_plan.steps[idx].status = PlanStepStatus::Failed;
                        current_plan.mark_failed(reason);
                        step_records.push(DelegatedStepRecord {
                            revision: current_plan.revision,
                            step_index: step_snapshot.step_index,
                            role: step_snapshot.role,
                            subagent_input,
                            subagent_output: sub_out,
                            step_status: PlanStepStatus::Failed,
                            timed_out: false,
                            execution_deferred: step_out.execution_deferred,
                            executed_agent_safe_commands: step_out.executed_agent_safe_commands,
                            duration_ms,
                            review_verdict: step_out.review_verdict,
                            loop_decision: step_out.loop_decision,
                        });
                        break 'plan_loop;
                    }

                    // Step succeeded
                    current_plan.steps[idx].status = PlanStepStatus::Completed;
                    record_step_history_updates(&mut ctx, &step_snapshot, &step_out);

                    let loop_decision = step_out.loop_decision.clone();
                    step_records.push(DelegatedStepRecord {
                        revision: current_plan.revision,
                        step_index: step_snapshot.step_index,
                        role: step_snapshot.role,
                        subagent_input,
                        subagent_output: sub_out,
                        step_status: PlanStepStatus::Completed,
                        timed_out: false,
                        execution_deferred: step_out.execution_deferred,
                        executed_agent_safe_commands: step_out.executed_agent_safe_commands,
                        duration_ms,
                        review_verdict: step_out.review_verdict,
                        loop_decision: loop_decision.clone(),
                    });

                    if let Some(decision) = loop_decision {
                        match decision {
                            PlanLoopDecision::Continue => {}
                            PlanLoopDecision::Stop { reason } => {
                                current_plan.mark_stopped(reason);
                                break 'plan_loop;
                            }
                            PlanLoopDecision::Replan { reason } => {
                                replan_requested = Some(reason);
                                break;
                            }
                        }
                    }
                }
            }
        }

        if let Some(reason) = replan_requested {
            if replans_used >= config.max_replans {
                current_plan.mark_stopped(PlanStopReason::ReplanLimitExceeded {
                    replans: replans_used,
                    max_replans: config.max_replans,
                });
                break 'plan_loop;
            }
            let remaining_budget = config
                .max_steps_per_run
                .saturating_sub(total_steps_executed);
            if remaining_budget == 0 {
                current_plan.mark_stopped(PlanStopReason::StepLimitExceeded {
                    actual_steps: total_steps_executed as usize + 1,
                    max_steps: config.max_steps_per_run,
                });
                break 'plan_loop;
            }

            replans_used += 1;
            let next_revision = current_plan.revision.saturating_add(1);
            let replan_started_at_ms = current_epoch_ms();
            let replan_res = tokio::time::timeout(
                config.step_timeout,
                driver.replan_task(&reason, next_revision, remaining_budget, &ctx),
            )
            .await;

            match replan_res {
                Err(_elapsed) => {
                    current_plan.mark_stopped(PlanStopReason::StepTimeout {
                        step_index: 0,
                        timeout_secs: config.step_timeout.as_secs().max(1),
                        started_at_ms: replan_started_at_ms,
                        via: "replan".to_string(),
                    });
                    break 'plan_loop;
                }
                Ok(Err(err)) => {
                    current_plan.mark_failed(err.to_string());
                    break 'plan_loop;
                }
                Ok(Ok(mut next_plan)) => {
                    plan_revisions.push(current_plan.clone());
                    if next_plan.step_limit.exceeded
                        || next_plan.steps.len() > remaining_budget as usize
                        || next_plan.step_limit.max_steps > remaining_budget
                    {
                        next_plan.step_limit.exceeded = true;
                        next_plan.mark_stopped(PlanStopReason::StepLimitExceeded {
                            actual_steps: total_steps_executed as usize + next_plan.steps.len(),
                            max_steps: config.max_steps_per_run,
                        });
                        current_plan = next_plan;
                        break 'plan_loop;
                    }
                    if !next_plan.can_start_delegation() {
                        next_plan.mark_failed("replanned task plan cannot start delegation");
                        current_plan = next_plan;
                        break 'plan_loop;
                    }
                    let has_prior_review_input =
                        ctx.latest_investigation.is_some() || ctx.latest_analysis.is_some();
                    if let Some(review_step_index) =
                        find_review_step_missing_input(&next_plan, has_prior_review_input)
                    {
                        next_plan.mark_stopped(PlanStopReason::Failed {
                            reason: missing_review_input_reason(review_step_index),
                        });
                        current_plan = next_plan;
                        break 'plan_loop;
                    }
                    next_plan
                        .mark_running()
                        .map_err(|e| AiBackendError::InvalidRequest { reason: e })?;
                    current_plan = next_plan;
                    continue 'plan_loop;
                }
            }
        }

        // Completed all steps in current_plan cleanly.
        current_plan.mark_completed();
        break 'plan_loop;
    }

    plan_revisions.push(current_plan.clone());

    Ok(DelegationResult {
        run_id: ctx.run_id,
        final_status: current_plan.status,
        stop_reason: current_plan.stop_reason.clone(),
        final_plan: current_plan,
        plan_revisions,
        step_records,
        total_steps_executed,
        replans_used,
        latest_investigation: ctx.latest_investigation,
        latest_analysis: ctx.latest_analysis,
        latest_review: ctx.latest_review,
        step_logs_for_sliding_window: ctx.recent_step_logs,
        older_step_summaries: ctx.older_step_summaries,
    })
}

fn current_epoch_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| i64::try_from(d.as_millis()).unwrap_or(i64::MAX))
        .unwrap_or(0)
}

/// Returns the step index of the first `Review` step in `plan` that has no preceding
/// `Investigation` or `Analysis` step (taking prior-revision outputs into account when
/// `has_prior_input` is true).
pub(crate) fn find_review_step_missing_input(
    plan: &TaskPlan,
    has_prior_input: bool,
) -> Option<u32> {
    let mut has_input = has_prior_input;
    for step in &plan.steps {
        match step.role {
            SubagentRole::Investigation | SubagentRole::Analysis => {
                has_input = true;
            }
            SubagentRole::Review if !has_input => {
                return Some(step.step_index);
            }
            _ => {}
        }
    }
    None
}

pub(crate) fn missing_review_input_reason(step_index: u32) -> String {
    format!(
        "Review step #{step_index} requires a preceding Investigation or Analysis step in the plan (or from an earlier revision), but none is present."
    )
}

fn check_step_policy_gate(
    step: &PlannedStep,
    gate_ctx: &crate::agent_review::normalization::AgentNormalizationContext<'_>,
) -> Option<(SubagentStatus, PlanStopReason, String)> {
    let mut review_reason: Option<String> = None;

    for c in &step.evaluated_commands {
        let live = crate::agent::types::evaluate_phase4_command_gate_with_context(
            &c.raw_command,
            gate_ctx,
        );
        if c.gate == Phase4ExecutionGate::Blocked
            || c.evaluation.action == AgentPolicyAction::AgentBlock
            || live.gate == Phase4ExecutionGate::Blocked
        {
            let detail = if live.gate == Phase4ExecutionGate::Blocked {
                &live.evaluation.reason
            } else {
                &c.evaluation.reason
            };
            let reason = format!("AgentBlock command '{}': {}", c.raw_command, detail);
            return Some((
                SubagentStatus::BlockedByPolicy,
                PlanStopReason::BlockedByPolicy {
                    step_index: step.step_index,
                    reason: reason.clone(),
                },
                reason,
            ));
        }

        if review_reason.is_none()
            && (c.gate == Phase4ExecutionGate::RequiresApprovalNotExecuted
                || c.evaluation.action == AgentPolicyAction::AgentReview
                || live.gate != Phase4ExecutionGate::AllowedAgentSafe)
        {
            let detail = if live.gate != Phase4ExecutionGate::AllowedAgentSafe {
                &live.evaluation.reason
            } else {
                &c.evaluation.reason
            };
            review_reason = Some(format!(
                "Step {} awaits user approval (AgentReview; not executed before Phase 6): {} ({})",
                step.step_index, c.raw_command, detail
            ));
        }
    }

    if step.gate == PlannedStepGate::BlockedByPolicy {
        let reason = "Step blocked by AgentBlock safety policy".to_string();
        return Some((
            SubagentStatus::BlockedByPolicy,
            PlanStopReason::BlockedByPolicy {
                step_index: step.step_index,
                reason: reason.clone(),
            },
            reason,
        ));
    }

    if step.gate == PlannedStepGate::RequiresApprovalNotExecuted || review_reason.is_some() {
        let reason = review_reason.unwrap_or_else(|| {
            format!(
                "Step {} requires AgentReview user approval and cannot execute before Phase 6",
                step.step_index
            )
        });
        return Some((
            SubagentStatus::RequiresApprovalNotExecuted,
            PlanStopReason::ApprovalRequired {
                step_index: step.step_index,
            },
            reason,
        ));
    }

    None
}

fn build_step_subagent_input(
    step: &PlannedStep,
    delegation_id: &str,
    ctx: &DelegationRunContext,
) -> SubagentInput {
    let untrusted_ctx = if let Some(ana) = &ctx.latest_analysis {
        Some(UntrustedDataEnvelope::new(
            UntrustedDataSource::AgentStepSummary,
            serde_json::json!({
                "latest_analysis_conclusion": mask_all(&ana.conclusion).masked_text,
            }),
        ))
    } else {
        ctx.latest_investigation.as_ref().map(|inv| {
            UntrustedDataEnvelope::new(
                UntrustedDataSource::SubagentEvidence,
                serde_json::json!({
                    "latest_investigation_summary": mask_all(&inv.subagent_output.summary).masked_text,
                }),
            )
        })
    };

    step.to_subagent_input(
        delegation_id,
        ctx.run_id.clone(),
        ctx.session_id.clone(),
        ctx.pane_id.clone(),
        ctx.workspace_root.clone(),
        untrusted_ctx,
    )
}

struct SingleStepExecutionOutput {
    subagent_output: SubagentOutput,
    execution_deferred: bool,
    executed_agent_safe_commands: usize,
    captured_logs: Vec<AgentStepLogContext>,
    investigation: Option<InvestigationResult>,
    analysis: Option<AnalysisResult>,
    review: Option<ReviewResult>,
    review_verdict: Option<ReviewVerdict>,
    loop_decision: Option<PlanLoopDecision>,
}

async fn execute_single_step(
    driver: &dyn DelegationDriver,
    safe_executor: Option<&dyn AgentSafeCommandExecutor>,
    step: &PlannedStep,
    subagent_input: SubagentInput,
    current_plan: &TaskPlan,
    ctx: &DelegationRunContext,
) -> AiResult<SingleStepExecutionOutput> {
    match step.role {
        SubagentRole::Investigation => {
            let inv = driver
                .run_investigation_step(step, subagent_input, ctx, safe_executor)
                .await?;
            let logs = inv
                .collected_artifacts
                .iter()
                .filter(|a| a.source_kind == "agent_safe_command_output")
                .map(|a| AgentStepLogContext {
                    step_index: step.step_index,
                    command: a.source_label.clone(),
                    exit_code: Some(0),
                    raw_output: a.masked_excerpt.clone(),
                })
                .collect();
            let executed = inv.executed_agent_safe_count;
            let out = inv.subagent_output.clone();
            Ok(SingleStepExecutionOutput {
                subagent_output: out,
                execution_deferred: false,
                executed_agent_safe_commands: executed,
                captured_logs: logs,
                investigation: Some(inv),
                analysis: None,
                review: None,
                review_verdict: None,
                loop_decision: None,
            })
        }
        SubagentRole::Analysis => {
            let ana = driver.run_analysis_step(step, subagent_input, ctx).await?;
            let out = ana.subagent_output.clone();
            Ok(SingleStepExecutionOutput {
                subagent_output: out,
                execution_deferred: false,
                executed_agent_safe_commands: 0,
                captured_logs: Vec::new(),
                investigation: None,
                analysis: Some(ana),
                review: None,
                review_verdict: None,
                loop_decision: None,
            })
        }
        SubagentRole::Review => {
            let rev = driver
                .run_review_step(step, subagent_input, current_plan, ctx)
                .await?;
            let out = rev.subagent_output.clone();
            let verdict = rev.verdict;
            let decision = rev.suggested_loop_decision.clone();
            Ok(SingleStepExecutionOutput {
                subagent_output: out,
                execution_deferred: false,
                executed_agent_safe_commands: 0,
                captured_logs: Vec::new(),
                investigation: None,
                analysis: None,
                review: Some(rev),
                review_verdict: Some(verdict),
                loop_decision: Some(decision),
            })
        }
        SubagentRole::Execution => {
            execute_agent_safe_execution_step(step, subagent_input, safe_executor, ctx).await
        }
    }
}

async fn execute_agent_safe_execution_step(
    step: &PlannedStep,
    subagent_input: SubagentInput,
    safe_executor: Option<&dyn AgentSafeCommandExecutor>,
    ctx: &DelegationRunContext,
) -> AiResult<SingleStepExecutionOutput> {
    let workspace_path = ctx
        .workspace_root
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(Path::new);
    let safe_cmds: Vec<AgentSafeCommand> = step.agent_safe_commands_for_workspace(workspace_path);
    if safe_cmds.is_empty() {
        return Ok(SingleStepExecutionOutput {
            subagent_output: SubagentOutput {
                delegation_id: subagent_input.delegation_id,
                role: SubagentRole::Execution,
                status: SubagentStatus::Completed,
                summary: "No commands to execute in Execution step.".to_string(),
                findings: Vec::new(),
                evaluated_commands: step.evaluated_commands.clone(),
                blocking_reason: None,
            },
            execution_deferred: false,
            executed_agent_safe_commands: 0,
            captured_logs: Vec::new(),
            investigation: None,
            analysis: None,
            review: None,
            review_verdict: None,
            loop_decision: None,
        });
    }

    let Some(executor) = safe_executor else {
        // Phase 7 executor not injected: do NOT run OS commands; explicitly report deferred status.
        let cmd_list: Vec<&str> = safe_cmds.iter().map(AgentSafeCommand::as_str).collect();
        return Ok(SingleStepExecutionOutput {
            subagent_output: SubagentOutput {
                delegation_id: subagent_input.delegation_id,
                role: SubagentRole::Execution,
                status: SubagentStatus::Completed,
                summary: format!(
                    "Execution deferred (no Phase 7 executor injected): verified AgentSafe command(s) [{}] were not executed.",
                    cmd_list.join(", ")
                ),
                findings: vec!["agent_safe_execution_deferred_no_executor".to_string()],
                evaluated_commands: step.evaluated_commands.clone(),
                blocking_reason: None,
            },
            execution_deferred: true,
            executed_agent_safe_commands: 0,
            captured_logs: Vec::new(),
            investigation: None,
            analysis: None,
            review: None,
            review_verdict: None,
            loop_decision: None,
        });
    };

    let effective_cwd = ctx.cwd.as_deref().or(ctx.workspace_root.as_deref());
    let mut findings = Vec::new();
    let mut captured_logs = Vec::new();
    let mut executed = 0usize;

    for safe_cmd in &safe_cmds {
        match executor
            .execute_agent_safe(
                safe_cmd,
                &ctx.session_id,
                &ctx.run_id,
                step.step_index,
                effective_cwd,
            )
            .await
        {
            Ok(cmd_res) => {
                executed += 1;
                let masked_out = mask_all(&cmd_res.output_masked).masked_text;
                findings.push(format!(
                    "Executed AgentSafe '{}' (status={:?}, exit_code={:?})",
                    safe_cmd.as_str(),
                    cmd_res.status,
                    cmd_res.exit_code
                ));
                captured_logs.push(AgentStepLogContext {
                    step_index: step.step_index,
                    command: safe_cmd.as_str().to_string(),
                    exit_code: cmd_res.exit_code,
                    raw_output: masked_out,
                });
            }
            Err(err) => {
                return Ok(SingleStepExecutionOutput {
                    subagent_output: SubagentOutput {
                        delegation_id: subagent_input.delegation_id,
                        role: SubagentRole::Execution,
                        status: SubagentStatus::Failed,
                        summary: format!(
                            "AgentSafe execution failed for '{}': {}",
                            safe_cmd.as_str(),
                            mask_all(&err).masked_text
                        ),
                        findings,
                        evaluated_commands: step.evaluated_commands.clone(),
                        blocking_reason: Some(mask_all(&err).masked_text),
                    },
                    execution_deferred: false,
                    executed_agent_safe_commands: executed,
                    captured_logs,
                    investigation: None,
                    analysis: None,
                    review: None,
                    review_verdict: None,
                    loop_decision: None,
                });
            }
        }
    }

    Ok(SingleStepExecutionOutput {
        subagent_output: SubagentOutput {
            delegation_id: subagent_input.delegation_id,
            role: SubagentRole::Execution,
            status: SubagentStatus::Completed,
            summary: format!("Executed {executed} verified AgentSafe command(s)."),
            findings,
            evaluated_commands: step.evaluated_commands.clone(),
            blocking_reason: None,
        },
        execution_deferred: false,
        executed_agent_safe_commands: executed,
        captured_logs,
        investigation: None,
        analysis: None,
        review: None,
        review_verdict: None,
        loop_decision: None,
    })
}

fn record_step_history_updates(
    ctx: &mut DelegationRunContext,
    step: &PlannedStep,
    out: &SingleStepExecutionOutput,
) {
    if let Some(inv) = &out.investigation {
        ctx.latest_investigation = Some(inv.clone());
    }
    if let Some(ana) = &out.analysis {
        ctx.latest_analysis = Some(ana.clone());
    }
    if let Some(rev) = &out.review {
        ctx.latest_review = Some(rev.clone());
    }

    for log in &out.captured_logs {
        ctx.recent_step_logs.push(log.clone());
        if ctx.recent_step_logs.len() > AGENT_SLIDING_WINDOW_RAW_STEPS {
            let overflow = ctx.recent_step_logs.remove(0);
            ctx.older_step_summaries.push(AgentStepSummaryContext {
                step_index: overflow.step_index,
                command: overflow.command,
                exit_code: overflow.exit_code,
                summary_1_2_lines: mask_all(&overflow.raw_output)
                    .masked_text
                    .lines()
                    .take(2)
                    .collect::<Vec<_>>()
                    .join(" | "),
            });
        }
    }

    ctx.older_step_summaries.push(AgentStepSummaryContext {
        step_index: step.step_index,
        command: format!("{:?}", step.role),
        exit_code: None,
        summary_1_2_lines: mask_all(&out.subagent_output.summary).masked_text,
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::agent::types::evaluate_phase4_command_gate_with_context;
    use crate::agent_review::normalization::AgentNormalizationContext;

    #[test]
    fn check_step_policy_gate_respects_file_write_policy_and_home_dir() {
        let root = std::env::temp_dir().join(format!(
            "waddle_del_gate_{}_{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let fake_home = root.join("home");
        let ws = root.join("ws");
        std::fs::create_dir_all(&fake_home).unwrap();
        std::fs::create_dir_all(&ws).unwrap();

        let ctx_on =
            AgentNormalizationContext::with_workspace_and_cwd_paths(Some(&ws), Some(&ws), false)
                .with_file_write_policy(true, false)
                .with_home_dir(Some(fake_home.clone()));
        let ctx_off =
            AgentNormalizationContext::with_workspace_and_cwd_paths(Some(&ws), Some(&ws), false)
                .with_home_dir(Some(fake_home));

        let eval_cmd = evaluate_phase4_command_gate_with_context("touch ~/new.txt", &ctx_on);
        assert_eq!(
            eval_cmd.gate,
            Phase4ExecutionGate::RequiresApprovalNotExecuted
        );
        let step = PlannedStep {
            step_index: 1,
            role: SubagentRole::Execution,
            objective: "Create file".to_string(),
            inputs: vec![],
            expected_output: "File created".to_string(),
            evaluated_commands: vec![eval_cmd],
            gate: PlannedStepGate::RequiresApprovalNotExecuted,
            status: PlanStepStatus::Pending,
            gate_note: None,
        };

        // Flags ON + home_dir: MUST NOT be BlockedByPolicy (stays RequiresApprovalNotExecuted / Review)
        let on_res = check_step_policy_gate(&step, &ctx_on)
            .expect("review command must still require approval");
        assert_eq!(on_res.0, SubagentStatus::RequiresApprovalNotExecuted);
        assert!(matches!(on_res.1, PlanStopReason::ApprovalRequired { .. }));

        // Flags OFF: MUST be BlockedByPolicy
        let off_res = check_step_policy_gate(&step, &ctx_off)
            .expect("flags OFF must stop with BlockedByPolicy");
        assert_eq!(off_res.0, SubagentStatus::BlockedByPolicy);
        assert!(matches!(off_res.1, PlanStopReason::BlockedByPolicy { .. }));

        let _ = std::fs::remove_dir_all(&root);
    }
}
