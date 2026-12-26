//! Phase 7 Step 7.3: Approval Gate wiring.
//!
//! Thin connector between:
//! - Phase 6 source of truth: `agent_review::approval::ApprovalRegistry` (lifecycle,
//!   single-use tickets, policy/normalization re-evaluation, transactional audit logging).
//! - Phase 7 Step 7.1/7.2 sources of truth: `AgentRun` (`AwaitingApproval`,
//!   `check_approvals_ready`, `resume_from_approval_registry`, `RunTransitionReason`) and
//!   `ManagedTaskPlan` (`approval_required_step_indices`).
//!
//! Boundaries & explicit invariants:
//! - Does NOT implement a new approval model or duplicate `ApprovalState`.
//! - Does NOT re-implement policy evaluation or path normalization (delegates to
//!   `ApprovalRegistry::submit_step_command_with_audit`).
//! - Does NOT consume Phase 7 tickets (`consume_issued_ticket_for_phase7*` belongs to Step 7.4).
//! - All mapping/gate/error types derive `Serialize` without `Deserialize` (mirrors Step 7.1/7.2).
//! - **Orphaned `Pending` requests**: when a run transitions to a terminal state
//!   (`Cancelled` / `Failed`) while other submitted `Pending` requests remain in
//!   `ApprovalRegistry`, Step 7.3 does NOT actively cancel them (Phase 6 has no cancel API;
//!   `deny` is strictly a user action). They expire naturally past `expires_at_ms` via
//!   `ApprovalRegistry::sweep_timeouts_with_audit`.

use crate::agent::plan_manager::{approval_required_step_indices, ManagedTaskPlan};
use crate::agent::run_state::{
    check_approvals_ready, AgentRun, AgentRunState, RunStateError, RunTimeoutKind,
    RunTransitionReason, RunTransitionRecord,
};
use crate::agent_review::approval::{
    AgentApprovalSubmitResult, ApprovalModelError, ApprovalRegistry, ApprovalRequestParams,
    ApprovalState,
};
use crate::agent_review::normalization::AgentNormalizationContext;
use crate::history_store::HistoryStore;
use serde::Serialize;
use std::collections::HashSet;
use std::fmt;

/// Recorded link between a submitted `(run_id, plan_revision, step_index)` and its Phase 6
/// `approval_id`.
///
/// Created strictly after `ApprovalRegistry::submit_step_command_with_audit` succeeds with
/// `AgentApprovalSubmitResult::Pending`. Intentionally omits `Deserialize`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ApprovalStepBinding {
    pub run_id: String,
    pub plan_revision: u32,
    pub step_index: u32,
    pub approval_id: String,
}

/// Caller-supplied parameters for submitting one approval-required step to Phase 6.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ApprovalSubmissionSpec {
    pub step_index: u32,
    pub approval_id: String,
    pub pane_id: Option<String>,
    pub workspace_root: Option<String>,
    pub cwd: String,
    pub raw_command: String,
    pub timeout_ms: Option<i64>,
}

/// Readiness outcome computed strictly from `approval.rs` states and Step 7.1 `check_approvals_ready`.
///
/// Intentionally omits `Deserialize`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(tag = "readiness", rename_all = "snake_case")]
pub enum ApprovalGateReadiness {
    /// Every approval-required step has been submitted and is `ApprovedNotExecuted`.
    Ready { approval_ids: Vec<String> },
    /// One or more approval-required steps in the active plan have not been submitted yet.
    Incomplete { missing_step_indices: Vec<u32> },
    /// At least one submitted approval was explicitly denied by the user (`Cancelled` / `ApprovalDenied`).
    Denied {
        approval_id: String,
        step_index: u32,
    },
    /// At least one submitted approval is `TimedOut`, or `Pending` and past `expires_at_ms` (`Failed` / `ApprovalExpired`).
    TimedOut {
        approval_id: String,
        step_index: u32,
    },
    /// All approvals are submitted and neither denied nor timed out, but not all are ready
    /// (e.g., still `Pending`, `Consumed`, missing in registry, or scope mismatch).
    NotReady { error: RunStateError },
}

/// Strongly typed error returned by `ApprovalGate` operations.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(tag = "error", rename_all = "snake_case")]
pub enum ApprovalGateError {
    /// Submission or outcome application requires `AgentRunState::AwaitingApproval`.
    RunNotAwaitingApproval { current: AgentRunState },
    /// No active `TaskPlan` is bound in `ManagedTaskPlan`.
    NoActivePlan,
    /// Active plan revision does not match `AgentRun.plan_revision`.
    RevisionMismatch {
        run_revision: u32,
        plan_revision: u32,
    },
    /// Attempted to submit an approval for a step not marked `RequiresApprovalNotExecuted`.
    StepNotRequiringApproval { step_index: u32 },
    /// Duplicate submission for the same `(run_id, plan_revision, step_index)`.
    DuplicateSubmission {
        run_id: String,
        plan_revision: u32,
        step_index: u32,
        existing_approval_id: String,
    },
    /// Multiple approval specs targeted the same `step_index` (bypassed multi-command
    /// step expansion; fail-closed instead of reporting `DuplicateSubmission`).
    MultipleCommandsPerApprovalStep {
        step_index: u32,
        command_count: usize,
    },
    /// One or more approval-required steps have not yet been submitted.
    MissingSubmissions { step_indices: Vec<u32> },
    /// Phase 6 live re-evaluation blocked the command; NOT recorded as an approval request.
    BlockedByPolicy {
        step_index: u32,
        reason: String,
        blocked_notice_id: String,
    },
    /// Phase 6 live re-evaluation returned `AgentSafe` for a step marked `RequiresApprovalNotExecuted`.
    UnexpectedSafeResult { step_index: u32 },
    /// Phase 6 `ApprovalRegistry` / audit-log error.
    Registry(ApprovalModelError),
    /// Step 7.1 `AgentRun` validation or transition error.
    RunState(RunStateError),
}

impl ApprovalGateError {
    /// Converts a `BlockedByPolicy` submission error into the matching Step 7.1 transition reason.
    pub fn into_blocked_run_reason(self) -> Option<RunTransitionReason> {
        match self {
            Self::BlockedByPolicy {
                step_index, reason, ..
            } => Some(RunTransitionReason::BlockedByPolicy {
                step_index,
                detail: reason,
            }),
            _ => None,
        }
    }
}

impl From<ApprovalModelError> for ApprovalGateError {
    fn from(value: ApprovalModelError) -> Self {
        Self::Registry(value)
    }
}

impl From<RunStateError> for ApprovalGateError {
    fn from(value: RunStateError) -> Self {
        Self::RunState(value)
    }
}

impl fmt::Display for ApprovalGateError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::RunNotAwaitingApproval { current } => write!(
                f,
                "approval gate operation requires AwaitingApproval state, got {:?}",
                current
            ),
            Self::NoActivePlan => write!(f, "no active TaskPlan is bound to the run"),
            Self::RevisionMismatch {
                run_revision,
                plan_revision,
            } => write!(
                f,
                "plan revision {} does not match run plan_revision {}",
                plan_revision, run_revision
            ),
            Self::StepNotRequiringApproval { step_index } => write!(
                f,
                "step {} is not marked RequiresApprovalNotExecuted in the active plan",
                step_index
            ),
            Self::DuplicateSubmission {
                run_id,
                plan_revision,
                step_index,
                existing_approval_id,
            } => write!(
                f,
                "approval already submitted for ({}, rev={}, step={}) as '{}'",
                run_id, plan_revision, step_index, existing_approval_id
            ),
            Self::MultipleCommandsPerApprovalStep {
                step_index,
                command_count,
            } => write!(
                f,
                "invalid plan shape: approval-required step {} contains {} commands (expected 1 command per step)",
                step_index, command_count
            ),
            Self::MissingSubmissions { step_indices } => write!(
                f,
                "missing approval submissions for steps: {:?}",
                step_indices
            ),
            Self::BlockedByPolicy {
                step_index,
                reason,
                blocked_notice_id,
            } => write!(
                f,
                "step {} blocked by Phase 6 policy (notice '{}'): {}",
                step_index, blocked_notice_id, reason
            ),
            Self::UnexpectedSafeResult { step_index } => write!(
                f,
                "step {} requires approval in plan, but live Phase 6 evaluation returned AgentSafe",
                step_index
            ),
            Self::Registry(err) => write!(f, "approval registry error: {:?}", err),
            Self::RunState(err) => write!(f, "{}", err),
        }
    }
}

impl std::error::Error for ApprovalGateError {}

/// In-memory step-to-`approval_id` mapping and readiness connector for Step 7.3.
///
/// Intentionally omits `Deserialize` so external input cannot inject forged mappings.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize)]
pub struct ApprovalGate {
    bindings: Vec<ApprovalStepBinding>,
}

impl ApprovalGate {
    pub const fn new() -> Self {
        Self {
            bindings: Vec::new(),
        }
    }

    pub fn bindings(&self) -> &[ApprovalStepBinding] {
        &self.bindings
    }

    /// Looks up the recorded binding for `(run_id, plan_revision, step_index)`.
    pub fn find_binding(
        &self,
        run_id: &str,
        plan_revision: u32,
        step_index: u32,
    ) -> Option<&ApprovalStepBinding> {
        self.bindings.iter().find(|b| {
            b.run_id == run_id && b.plan_revision == plan_revision && b.step_index == step_index
        })
    }

    /// Returns all bindings recorded for `(run.run_id(), run.plan_revision())`.
    pub fn bindings_for_run(&self, run: &AgentRun) -> Vec<&ApprovalStepBinding> {
        self.bindings
            .iter()
            .filter(|b| b.run_id == run.run_id() && b.plan_revision == run.plan_revision())
            .collect()
    }

    /// Submits a single approval-required step through Phase 6's audit-connected path
    /// (`submit_step_command_with_audit`) and records the binding only when `Pending` succeeds.
    ///
    /// - Enforces `run.state() == AgentRunState::AwaitingApproval`.
    /// - Enforces idempotency per `(run_id, plan_revision, step_index)`.
    /// - Never records failed or `Blocked` submissions.
    #[allow(clippy::too_many_arguments)]
    pub fn submit_step_approval(
        &mut self,
        run: &AgentRun,
        plan_manager: &ManagedTaskPlan,
        registry: &mut ApprovalRegistry,
        history_store: &HistoryStore,
        ctx: &AgentNormalizationContext<'_>,
        spec: ApprovalSubmissionSpec,
        now_ms: i64,
    ) -> Result<ApprovalStepBinding, ApprovalGateError> {
        if run.state() != AgentRunState::AwaitingApproval {
            return Err(ApprovalGateError::RunNotAwaitingApproval {
                current: run.state(),
            });
        }
        let plan = plan_manager
            .active_plan()
            .ok_or(ApprovalGateError::NoActivePlan)?;
        if plan.revision != run.plan_revision() {
            return Err(ApprovalGateError::RevisionMismatch {
                run_revision: run.plan_revision(),
                plan_revision: plan.revision,
            });
        }

        let required = approval_required_step_indices(plan);
        if !required.contains(&spec.step_index) {
            return Err(ApprovalGateError::StepNotRequiringApproval {
                step_index: spec.step_index,
            });
        }

        if let Some(existing) =
            self.find_binding(run.run_id(), run.plan_revision(), spec.step_index)
        {
            return Err(ApprovalGateError::DuplicateSubmission {
                run_id: run.run_id().to_string(),
                plan_revision: run.plan_revision(),
                step_index: spec.step_index,
                existing_approval_id: existing.approval_id.clone(),
            });
        }

        let params = ApprovalRequestParams {
            approval_id: spec.approval_id,
            run_id: run.run_id().to_string(),
            step_index: spec.step_index,
            session_id: run.session_id().to_string(),
            pane_id: spec.pane_id,
            workspace_root: spec.workspace_root,
            cwd: spec.cwd,
            raw_command: spec.raw_command,
            created_at_ms: now_ms,
            timeout_ms: spec.timeout_ms,
        };

        match registry.submit_step_command_with_audit(params, ctx, Some(history_store))? {
            AgentApprovalSubmitResult::Pending { display } => {
                let binding = ApprovalStepBinding {
                    run_id: run.run_id().to_string(),
                    plan_revision: run.plan_revision(),
                    step_index: spec.step_index,
                    approval_id: display.approval_id,
                };
                self.bindings.push(binding.clone());
                Ok(binding)
            }
            AgentApprovalSubmitResult::Blocked { blocked } => {
                Err(ApprovalGateError::BlockedByPolicy {
                    step_index: spec.step_index,
                    reason: blocked.reason,
                    blocked_notice_id: blocked.notice_id,
                })
            }
            AgentApprovalSubmitResult::Safe { .. } => {
                Err(ApprovalGateError::UnexpectedSafeResult {
                    step_index: spec.step_index,
                })
            }
        }
    }

    /// Submits all approval-required steps in the active plan via `submit_step_approval`.
    ///
    /// Fails early if any required step has no spec or any submission fails (failed steps
    /// are never recorded in `bindings`).
    #[allow(clippy::too_many_arguments)]
    pub fn submit_required_approvals(
        &mut self,
        run: &AgentRun,
        plan_manager: &ManagedTaskPlan,
        registry: &mut ApprovalRegistry,
        history_store: &HistoryStore,
        ctx: &AgentNormalizationContext<'_>,
        specs: Vec<ApprovalSubmissionSpec>,
        now_ms: i64,
    ) -> Result<Vec<ApprovalStepBinding>, ApprovalGateError> {
        if run.state() != AgentRunState::AwaitingApproval {
            return Err(ApprovalGateError::RunNotAwaitingApproval {
                current: run.state(),
            });
        }
        let plan = plan_manager
            .active_plan()
            .ok_or(ApprovalGateError::NoActivePlan)?;
        if plan.revision != run.plan_revision() {
            return Err(ApprovalGateError::RevisionMismatch {
                run_revision: run.plan_revision(),
                plan_revision: plan.revision,
            });
        }

        let mut counts_by_step: std::collections::BTreeMap<u32, usize> =
            std::collections::BTreeMap::new();
        for spec in &specs {
            *counts_by_step.entry(spec.step_index).or_insert(0) += 1;
        }
        if let Some((step_index, command_count)) =
            counts_by_step.into_iter().find(|(_, count)| *count > 1)
        {
            return Err(ApprovalGateError::MultipleCommandsPerApprovalStep {
                step_index,
                command_count,
            });
        }

        let required = approval_required_step_indices(plan);
        let provided: HashSet<u32> = specs.iter().map(|s| s.step_index).collect();
        let missing: Vec<u32> = required
            .iter()
            .copied()
            .filter(|idx| {
                !provided.contains(idx)
                    && self
                        .find_binding(run.run_id(), run.plan_revision(), *idx)
                        .is_none()
            })
            .collect();
        if !missing.is_empty() {
            return Err(ApprovalGateError::MissingSubmissions {
                step_indices: missing,
            });
        }

        let mut recorded = Vec::with_capacity(specs.len());
        for spec in specs {
            let binding = self.submit_step_approval(
                run,
                plan_manager,
                registry,
                history_store,
                ctx,
                spec,
                now_ms,
            )?;
            recorded.push(binding);
        }
        Ok(recorded)
    }

    /// Evaluates approval readiness for the current `(run_id, plan_revision)` by reading
    /// Phase 6 `ApprovalRegistry` states and delegating readiness checks to Step 7.1's
    /// `check_approvals_ready`.
    pub fn check_readiness(
        &self,
        run: &AgentRun,
        plan_manager: &ManagedTaskPlan,
        registry: &ApprovalRegistry,
        now_ms: i64,
    ) -> Result<ApprovalGateReadiness, ApprovalGateError> {
        let plan = plan_manager
            .active_plan()
            .ok_or(ApprovalGateError::NoActivePlan)?;
        if plan.revision != run.plan_revision() {
            return Err(ApprovalGateError::RevisionMismatch {
                run_revision: run.plan_revision(),
                plan_revision: plan.revision,
            });
        }

        let required = approval_required_step_indices(plan);
        let mut approval_ids = Vec::with_capacity(required.len());
        let mut states = Vec::with_capacity(required.len());
        let mut missing_step_indices = Vec::new();
        let mut pending_or_invalid_count = 0usize;
        let mut scope_mismatch_count = 0usize;

        for step_index in required {
            let Some(binding) = self.find_binding(run.run_id(), run.plan_revision(), step_index)
            else {
                missing_step_indices.push(step_index);
                continue;
            };
            let Some(req) = registry.get(&binding.approval_id) else {
                pending_or_invalid_count += 1;
                continue;
            };
            if req.run_id != run.run_id()
                || req.session_id != run.session_id()
                || req.step_index != step_index
            {
                scope_mismatch_count += 1;
                continue;
            }
            if req.state == ApprovalState::Denied {
                return Ok(ApprovalGateReadiness::Denied {
                    approval_id: binding.approval_id.clone(),
                    step_index,
                });
            }
            if req.state == ApprovalState::TimedOut
                || (req.state == ApprovalState::Pending && req.expires_at_ms <= now_ms)
            {
                return Ok(ApprovalGateReadiness::TimedOut {
                    approval_id: binding.approval_id.clone(),
                    step_index,
                });
            }
            approval_ids.push(binding.approval_id.clone());
            states.push(req.state);
        }

        if !missing_step_indices.is_empty() {
            return Ok(ApprovalGateReadiness::Incomplete {
                missing_step_indices,
            });
        }
        if pending_or_invalid_count > 0 || scope_mismatch_count > 0 {
            return Ok(ApprovalGateReadiness::NotReady {
                error: RunStateError::ApprovalsNotReady {
                    empty_input: false,
                    pending_or_invalid_count,
                    denied_count: 0,
                    timed_out_count: 0,
                    scope_mismatch_count,
                },
            });
        }

        match check_approvals_ready(&states) {
            Ok(()) => Ok(ApprovalGateReadiness::Ready { approval_ids }),
            Err(error) => Ok(ApprovalGateReadiness::NotReady { error }),
        }
    }

    /// Applies the current approval readiness outcome to `run` via Step 7.1 transitions:
    /// - `Ready` → `AwaitingApproval -> Running` (`resume_from_approval_registry`)
    /// - `Denied` → `AwaitingApproval -> Cancelled` (`RunTransitionReason::ApprovalDenied`)
    /// - `TimedOut` → `AwaitingApproval -> Failed` (`RunTimeoutKind::ApprovalExpired`)
    /// - `Incomplete` / `NotReady` → returns error without changing `run`.
    pub fn apply_approval_outcome(
        &self,
        run: &mut AgentRun,
        plan_manager: &ManagedTaskPlan,
        registry: &ApprovalRegistry,
        now_ms: i64,
    ) -> Result<RunTransitionRecord, ApprovalGateError> {
        if run.state() != AgentRunState::AwaitingApproval {
            return Err(ApprovalGateError::RunNotAwaitingApproval {
                current: run.state(),
            });
        }

        match self.check_readiness(run, plan_manager, registry, now_ms)? {
            ApprovalGateReadiness::Ready { approval_ids } => {
                Ok(run.resume_from_approval_registry(registry, &approval_ids, now_ms)?)
            }
            ApprovalGateReadiness::Denied {
                approval_id,
                step_index,
            } => Ok(run.transition(
                AgentRunState::Cancelled,
                RunTransitionReason::ApprovalDenied {
                    approval_id: Some(approval_id),
                    step_index,
                },
                now_ms,
            )?),
            ApprovalGateReadiness::TimedOut {
                approval_id,
                step_index,
            } => Ok(run.transition(
                AgentRunState::Failed,
                RunTransitionReason::Timeout {
                    kind: RunTimeoutKind::ApprovalExpired {
                        approval_id,
                        step_index,
                    },
                },
                now_ms,
            )?),
            ApprovalGateReadiness::Incomplete {
                missing_step_indices,
            } => Err(ApprovalGateError::MissingSubmissions {
                step_indices: missing_step_indices,
            }),
            ApprovalGateReadiness::NotReady { error } => Err(ApprovalGateError::RunState(error)),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::agent::task_planner::{
        PlanStatus, PlanStepStatus, PlannedStep, PlannedStepGate, StepLimitCheck, TaskPlan,
    };
    use crate::agent::types::SubagentRole;
    use crate::execution_types::CommandState;
    use std::path::PathBuf;
    use std::sync::atomic::{AtomicU64, Ordering};

    struct TempWorkspace(PathBuf);

    impl TempWorkspace {
        fn new(label: &str) -> Self {
            static COUNTER: AtomicU64 = AtomicU64::new(0);
            let id = COUNTER.fetch_add(1, Ordering::Relaxed);
            let dir = std::env::temp_dir().join(format!(
                "waddle_step7_3_{}_{}_{}",
                label,
                std::process::id(),
                id
            ));
            let _ = std::fs::remove_dir_all(&dir);
            std::fs::create_dir_all(&dir).unwrap();
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o755)).unwrap();
            }
            Self(dir)
        }

        fn path(&self) -> &PathBuf {
            &self.0
        }

        fn path_str(&self) -> String {
            self.0.to_string_lossy().into_owned()
        }
    }

    impl Drop for TempWorkspace {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn make_step(step_index: u32, gate: PlannedStepGate) -> PlannedStep {
        PlannedStep {
            step_index,
            role: SubagentRole::Execution,
            objective: format!("step {}", step_index),
            inputs: Vec::new(),
            expected_output: "ok".to_string(),
            evaluated_commands: Vec::new(),
            gate,
            status: PlanStepStatus::Pending,
            gate_note: None,
        }
    }

    fn make_plan(revision: u32, steps: Vec<PlannedStep>) -> TaskPlan {
        let actual_steps = steps.len();
        TaskPlan {
            revision,
            goal_summary: format!("plan rev {}", revision),
            status: PlanStatus::Pending,
            stop_reason: None,
            step_limit: StepLimitCheck {
                max_steps: 20,
                actual_steps,
                exceeded: false,
            },
            steps,
        }
    }

    fn setup_awaiting_approval(
        run_id: &str,
        steps: Vec<PlannedStep>,
    ) -> (AgentRun, ManagedTaskPlan) {
        let mut run = AgentRun::new_default(run_id, "sess-1").unwrap();
        run.transition(
            AgentRunState::Planning,
            RunTransitionReason::PlanningStarted,
            10,
        )
        .unwrap();
        let mut mgr = ManagedTaskPlan::new();
        mgr.adopt_plan(&run, make_plan(1, steps)).unwrap();
        mgr.apply_planning_transition(&mut run, 20).unwrap();
        assert_eq!(run.state(), AgentRunState::AwaitingApproval);
        (run, mgr)
    }

    fn spec(
        ws: &TempWorkspace,
        step_index: u32,
        approval_id: &str,
        cmd: &str,
    ) -> ApprovalSubmissionSpec {
        ApprovalSubmissionSpec {
            step_index,
            approval_id: approval_id.to_string(),
            pane_id: Some("pane-1".to_string()),
            workspace_root: Some(ws.path_str()),
            cwd: ws.path_str(),
            raw_command: cmd.to_string(),
            timeout_ms: Some(60_000),
        }
    }

    #[test]
    fn submit_records_binding_creates_pending_and_writes_awaiting_approval_audit() {
        let ws = TempWorkspace::new("submit_audit");
        let ctx = AgentNormalizationContext::from_workspace_path_opt(Some(ws.path()), true);
        let (run, mgr) = setup_awaiting_approval(
            "run-73-submit",
            vec![
                make_step(1, PlannedStepGate::AllowedAgentSafe),
                make_step(2, PlannedStepGate::RequiresApprovalNotExecuted),
            ],
        );
        let mut registry = ApprovalRegistry::new();
        let store = HistoryStore::open_in_memory().unwrap();
        let mut gate = ApprovalGate::new();

        let binding = gate
            .submit_step_approval(
                &run,
                &mgr,
                &mut registry,
                &store,
                &ctx,
                spec(&ws, 2, "apr-73-1", "cargo test"),
                1_000,
            )
            .unwrap();

        assert_eq!(
            binding,
            ApprovalStepBinding {
                run_id: "run-73-submit".to_string(),
                plan_revision: 1,
                step_index: 2,
                approval_id: "apr-73-1".to_string(),
            }
        );
        assert_eq!(
            registry.get("apr-73-1").unwrap().state,
            ApprovalState::Pending
        );

        let entries = store
            .query_audit_entries(Some("run-73-submit"), None)
            .unwrap();
        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0].step_index, 2);
        assert_eq!(entries[0].approval_status, "awaiting_approval");
    }

    #[test]
    fn duplicate_submission_is_rejected_while_new_revision_is_allowed() {
        let ws = TempWorkspace::new("dup_rev");
        let ctx = AgentNormalizationContext::from_workspace_path_opt(Some(ws.path()), true);
        let (mut run, mut mgr) = setup_awaiting_approval(
            "run-73-dup",
            vec![
                make_step(1, PlannedStepGate::AllowedAgentSafe),
                make_step(2, PlannedStepGate::RequiresApprovalNotExecuted),
            ],
        );
        let mut registry = ApprovalRegistry::new();
        let store = HistoryStore::open_in_memory().unwrap();
        let mut gate = ApprovalGate::new();

        gate.submit_step_approval(
            &run,
            &mgr,
            &mut registry,
            &store,
            &ctx,
            spec(&ws, 2, "apr-rev1-s2", "cargo test"),
            1_000,
        )
        .unwrap();

        // Duplicate for same (run, revision, step_index) rejected without registering
        let err = gate
            .submit_step_approval(
                &run,
                &mgr,
                &mut registry,
                &store,
                &ctx,
                spec(&ws, 2, "apr-rev1-s2-dup", "cargo test"),
                1_100,
            )
            .unwrap_err();
        assert_eq!(
            err,
            ApprovalGateError::DuplicateSubmission {
                run_id: "run-73-dup".to_string(),
                plan_revision: 1,
                step_index: 2,
                existing_approval_id: "apr-rev1-s2".to_string(),
            }
        );
        assert!(registry.get("apr-rev1-s2-dup").is_none());

        // Approve and resume, complete step 1, replan to rev 2 -> fresh submission for step 2 is allowed
        registry
            .approve_single_step("apr-rev1-s2", 1_200, None)
            .unwrap();
        gate.apply_approval_outcome(&mut run, &mgr, &registry, 1_300)
            .unwrap();
        run.record_step_state(1, CommandState::Completed).unwrap();
        run.record_step_executed().unwrap();
        run.transition(
            AgentRunState::Planning,
            RunTransitionReason::ReplanRequested {
                new_revision: 2,
                detail: "replan".to_string(),
            },
            1_400,
        )
        .unwrap();
        mgr.adopt_plan(
            &run,
            make_plan(
                2,
                vec![make_step(2, PlannedStepGate::RequiresApprovalNotExecuted)],
            ),
        )
        .unwrap();
        mgr.apply_planning_transition(&mut run, 1_500).unwrap();

        let rev2_binding = gate
            .submit_step_approval(
                &run,
                &mgr,
                &mut registry,
                &store,
                &ctx,
                spec(&ws, 2, "apr-rev2-s2", "cargo check"),
                1_600,
            )
            .unwrap();
        assert_eq!(rev2_binding.plan_revision, 2);
        assert_eq!(gate.bindings().len(), 2);
    }

    #[test]
    fn readiness_waits_for_all_approvals_then_resumes_running() {
        let ws = TempWorkspace::new("ready_resume");
        let ctx = AgentNormalizationContext::from_workspace_path_opt(Some(ws.path()), true);
        let (mut run, mgr) = setup_awaiting_approval(
            "run-73-ready",
            vec![
                make_step(1, PlannedStepGate::RequiresApprovalNotExecuted),
                make_step(2, PlannedStepGate::RequiresApprovalNotExecuted),
            ],
        );
        let mut registry = ApprovalRegistry::new();
        let store = HistoryStore::open_in_memory().unwrap();
        let mut gate = ApprovalGate::new();

        // Missing submissions -> Incomplete
        assert_eq!(
            gate.check_readiness(&run, &mgr, &registry, 1_000).unwrap(),
            ApprovalGateReadiness::Incomplete {
                missing_step_indices: vec![1, 2],
            }
        );

        gate.submit_required_approvals(
            &run,
            &mgr,
            &mut registry,
            &store,
            &ctx,
            vec![
                spec(&ws, 1, "apr-r1", "cargo check"),
                spec(&ws, 2, "apr-r2", "cargo test"),
            ],
            1_000,
        )
        .unwrap();

        // Both Pending -> NotReady
        assert!(matches!(
            gate.check_readiness(&run, &mgr, &registry, 1_100).unwrap(),
            ApprovalGateReadiness::NotReady { .. }
        ));
        assert!(gate
            .apply_approval_outcome(&mut run, &mgr, &registry, 1_100)
            .is_err());
        assert_eq!(run.state(), AgentRunState::AwaitingApproval);

        // Only 1 approved -> still NotReady
        registry.approve_single_step("apr-r1", 1_200, None).unwrap();
        assert!(matches!(
            gate.check_readiness(&run, &mgr, &registry, 1_250).unwrap(),
            ApprovalGateReadiness::NotReady { .. }
        ));

        // Both approved -> Ready -> Running
        registry.approve_single_step("apr-r2", 1_300, None).unwrap();
        assert_eq!(
            gate.check_readiness(&run, &mgr, &registry, 1_400).unwrap(),
            ApprovalGateReadiness::Ready {
                approval_ids: vec!["apr-r1".to_string(), "apr-r2".to_string()],
            }
        );
        gate.apply_approval_outcome(&mut run, &mgr, &registry, 1_400)
            .unwrap();
        assert_eq!(run.state(), AgentRunState::Running);
    }

    #[test]
    fn denial_transitions_run_to_cancelled_with_approval_denied_reason() {
        let ws = TempWorkspace::new("deny");
        let ctx = AgentNormalizationContext::from_workspace_path_opt(Some(ws.path()), true);
        let (mut run, mgr) = setup_awaiting_approval(
            "run-73-deny",
            vec![
                make_step(1, PlannedStepGate::RequiresApprovalNotExecuted),
                make_step(2, PlannedStepGate::RequiresApprovalNotExecuted),
            ],
        );
        let mut registry = ApprovalRegistry::new();
        let store = HistoryStore::open_in_memory().unwrap();
        let mut gate = ApprovalGate::new();

        gate.submit_required_approvals(
            &run,
            &mgr,
            &mut registry,
            &store,
            &ctx,
            vec![
                spec(&ws, 1, "apr-d1", "cargo check"),
                spec(&ws, 2, "apr-d2", "cargo test"),
            ],
            1_000,
        )
        .unwrap();

        registry
            .deny_single_step("apr-d2", 1_100, Some("no".to_string()))
            .unwrap();
        // apr-d1 remains Pending intentionally (Phase 6 has no active cancel API)
        assert_eq!(
            registry.get("apr-d1").unwrap().state,
            ApprovalState::Pending
        );

        gate.apply_approval_outcome(&mut run, &mgr, &registry, 1_200)
            .unwrap();
        assert_eq!(run.state(), AgentRunState::Cancelled);
        assert_eq!(
            run.terminal_reason(),
            Some(&RunTransitionReason::ApprovalDenied {
                approval_id: Some("apr-d2".to_string()),
                step_index: 2,
            })
        );
        // Orphaned Pending remains Pending until expiry
        assert_eq!(
            registry.get("apr-d1").unwrap().state,
            ApprovalState::Pending
        );
    }

    #[test]
    fn timeout_transitions_run_to_failed_with_approval_expired_reason() {
        let ws = TempWorkspace::new("timeout");
        let ctx = AgentNormalizationContext::from_workspace_path_opt(Some(ws.path()), true);
        let (mut run, mgr) = setup_awaiting_approval(
            "run-73-to",
            vec![make_step(1, PlannedStepGate::RequiresApprovalNotExecuted)],
        );
        let mut registry = ApprovalRegistry::new();
        let store = HistoryStore::open_in_memory().unwrap();
        let mut gate = ApprovalGate::new();

        gate.submit_step_approval(
            &run,
            &mgr,
            &mut registry,
            &store,
            &ctx,
            spec(&ws, 1, "apr-to1", "cargo test"),
            1_000,
        )
        .unwrap();

        // Past expires_at_ms (61_000) triggers Failed / ApprovalExpired
        gate.apply_approval_outcome(&mut run, &mgr, &registry, 70_000)
            .unwrap();
        assert_eq!(run.state(), AgentRunState::Failed);
        assert_eq!(
            run.terminal_reason(),
            Some(&RunTransitionReason::Timeout {
                kind: RunTimeoutKind::ApprovalExpired {
                    approval_id: "apr-to1".to_string(),
                    step_index: 1,
                },
            })
        );
    }

    #[test]
    fn submission_rejected_outside_awaiting_approval_and_for_blocked_policy_commands() {
        let ws = TempWorkspace::new("guards");
        let ctx = AgentNormalizationContext::from_workspace_path_opt(Some(ws.path()), true);
        let mut registry = ApprovalRegistry::new();
        let store = HistoryStore::open_in_memory().unwrap();
        let mut gate = ApprovalGate::new();

        // Running (not AwaitingApproval) must reject submission
        let mut running = AgentRun::new_default("run-73-running", "sess-1").unwrap();
        running
            .transition(
                AgentRunState::Planning,
                RunTransitionReason::PlanningStarted,
                1,
            )
            .unwrap();
        let mut safe_mgr = ManagedTaskPlan::new();
        safe_mgr
            .adopt_plan(
                &running,
                make_plan(1, vec![make_step(1, PlannedStepGate::AllowedAgentSafe)]),
            )
            .unwrap();
        safe_mgr.apply_planning_transition(&mut running, 2).unwrap();
        assert_eq!(
            gate.submit_step_approval(
                &running,
                &safe_mgr,
                &mut registry,
                &store,
                &ctx,
                spec(&ws, 1, "apr-bad-state", "cargo test"),
                10,
            )
            .unwrap_err(),
            ApprovalGateError::RunNotAwaitingApproval {
                current: AgentRunState::Running,
            }
        );

        // Phase 6 Blocked result returns typed error and records NO binding / NO Pending request
        let (run, mgr) = setup_awaiting_approval(
            "run-73-blk",
            vec![make_step(1, PlannedStepGate::RequiresApprovalNotExecuted)],
        );
        let err = gate
            .submit_step_approval(
                &run,
                &mgr,
                &mut registry,
                &store,
                &ctx,
                spec(&ws, 1, "apr-blk", "rm -rf /"),
                1_000,
            )
            .unwrap_err();
        assert!(matches!(
            err,
            ApprovalGateError::BlockedByPolicy { step_index: 1, .. }
        ));
        assert!(matches!(
            err.into_blocked_run_reason(),
            Some(RunTransitionReason::BlockedByPolicy { step_index: 1, .. })
        ));
        assert!(registry.get("apr-blk").is_none());
        assert!(gate.bindings().is_empty());

        let entries = store.query_audit_entries(Some("run-73-blk"), None).unwrap();
        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0].approval_status, "blocked");
    }

    #[test]
    fn multi_spec_same_step_index_fails_closed_with_dedicated_error_not_duplicate() {
        let ws = TempWorkspace::new("multi_spec_guard");
        let ctx = AgentNormalizationContext::from_workspace_path_opt(Some(ws.path()), true);
        let mut registry = ApprovalRegistry::new();
        let store = HistoryStore::open_in_memory().unwrap();
        let mut gate = ApprovalGate::new();

        let (run, mgr) = setup_awaiting_approval(
            "run-multi-guard",
            vec![make_step(1, PlannedStepGate::RequiresApprovalNotExecuted)],
        );

        let err = gate
            .submit_required_approvals(
                &run,
                &mgr,
                &mut registry,
                &store,
                &ctx,
                vec![
                    spec(&ws, 1, "apr-m-0", "cargo test"),
                    spec(&ws, 1, "apr-m-1", "cargo check"),
                ],
                1_000,
            )
            .unwrap_err();
        match &err {
            ApprovalGateError::MultipleCommandsPerApprovalStep {
                step_index,
                command_count,
            } => {
                assert_eq!(*step_index, 1);
                assert_eq!(*command_count, 2);
            }
            other => panic!("expected MultipleCommandsPerApprovalStep, got {other:?}"),
        }
        assert!(err.to_string().contains("step 1"));
        assert!(err.to_string().contains("2 commands"));
        assert!(gate.bindings().is_empty());
        assert!(registry.get("apr-m-0").is_none());
        assert!(registry.get("apr-m-1").is_none());

        // Genuine re-submission of an already-bound step still returns DuplicateSubmission
        gate.submit_step_approval(
            &run,
            &mgr,
            &mut registry,
            &store,
            &ctx,
            spec(&ws, 1, "apr-dup-1", "cargo test"),
            1_010,
        )
        .unwrap();
        let dup_err = gate
            .submit_step_approval(
                &run,
                &mgr,
                &mut registry,
                &store,
                &ctx,
                spec(&ws, 1, "apr-dup-2", "cargo test"),
                1_020,
            )
            .unwrap_err();
        assert!(matches!(
            dup_err,
            ApprovalGateError::DuplicateSubmission { .. }
        ));
    }

    #[test]
    fn approved_past_pending_deadline_is_ready_and_resumes_run() {
        let ws = TempWorkspace::new("approved_ready_late");
        let ctx = AgentNormalizationContext::from_workspace_path_opt(Some(ws.path()), true);
        let (mut run, mgr) = setup_awaiting_approval(
            "run-late-ok",
            vec![make_step(1, PlannedStepGate::RequiresApprovalNotExecuted)],
        );
        let mut registry = ApprovalRegistry::new();
        let store = HistoryStore::open_in_memory().unwrap();
        let mut gate = ApprovalGate::new();

        gate.submit_step_approval(
            &run,
            &mgr,
            &mut registry,
            &store,
            &ctx,
            spec(&ws, 1, "apr-late-ok", "cargo test"),
            1_000,
        )
        .unwrap();
        registry
            .approve_single_step_display_with_audit("apr-late-ok", 1_500, None, &ctx, Some(&store))
            .unwrap();

        // Past expires_at_ms (61_000) must still be Ready and resume to Running
        let readiness = gate.check_readiness(&run, &mgr, &registry, 70_000).unwrap();
        assert!(matches!(readiness, ApprovalGateReadiness::Ready { .. }));

        gate.apply_approval_outcome(&mut run, &mgr, &registry, 70_000)
            .unwrap();
        assert_eq!(run.state(), AgentRunState::Running);
    }
}
