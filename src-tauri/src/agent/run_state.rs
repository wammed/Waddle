//! Phase 7 Step 7.1: Agent Run State Machine.
//!
//! Defines the canonical 8-state Run lifecycle (§22 Step 7.1), strongly typed
//! transition rules and errors, transition reasons, read-only boundaries against
//! `approval.rs` (`ApprovalState` / `ApprovalRegistry`) and `execution_types::CommandState`,
//! and explicit mappings from Phase 4 stop/outcome types (`PlanStopReason`,
//! `AggregatedOutcomeStatus`, `DelegationResult`).
//!
//! Security / boundary invariants:
//! - None of the state-machine types derive `Deserialize` (mirrors Phase 6 approval
//!   forging protection: external JSON cannot construct or inject Run state/transitions).
//! - Approval state is NOT duplicated inside `AgentRun`; `approval.rs` remains the
//!   single source of truth (`ApprovedNotExecuted` etc.).
//! - Step execution state is NOT redefined here; `execution_types::CommandState` is
//!   reused as the single source of truth.
//! - Terminal states (`Completed`, `Failed`, `Cancelled`) are strictly irreversible.

use crate::agent::delegation::{
    DelegationResult, DEFAULT_MAX_REPLANS_PER_RUN, MAX_CONFIGURABLE_REPLANS_PER_RUN,
};
use crate::agent::result_aggregation::AggregatedOutcomeStatus;
use crate::agent::task_planner::{PlanStatus, PlanStopReason, MAX_CONFIGURABLE_STEPS_PER_RUN};
use crate::agent::types::DEFAULT_MAX_STEPS_PER_RUN;
use crate::agent_review::approval::{ApprovalRegistry, ApprovalState};
use crate::execution_types::CommandState;
use serde::Serialize;
use std::collections::BTreeMap;
use std::fmt;

/// Canonical 8-state Agent Run lifecycle (§22 Step 7.1).
///
/// Intentionally derives `Serialize` without `Deserialize` so external input
/// cannot inject or forge Run states.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum AgentRunState {
    Created,
    Planning,
    AwaitingApproval,
    Running,
    Reviewing,
    Completed,
    Failed,
    Cancelled,
}

impl AgentRunState {
    /// All 8 states in canonical §22 order (used for exhaustive transition-table verification).
    pub const ALL: [Self; 8] = [
        Self::Created,
        Self::Planning,
        Self::AwaitingApproval,
        Self::Running,
        Self::Reviewing,
        Self::Completed,
        Self::Failed,
        Self::Cancelled,
    ];

    /// Returns `true` for irreversible terminal states (`Completed`, `Failed`, `Cancelled`).
    pub const fn is_terminal(self) -> bool {
        matches!(self, Self::Completed | Self::Failed | Self::Cancelled)
    }

    /// Single source of truth for legal `(self -> next)` state transitions.
    pub const fn can_transition_to(self, next: Self) -> bool {
        matches!(
            (self, next),
            (Self::Created, Self::Planning)
                | (
                    Self::Planning,
                    Self::AwaitingApproval | Self::Running | Self::Failed | Self::Cancelled
                )
                | (
                    Self::AwaitingApproval,
                    Self::Running | Self::Failed | Self::Cancelled
                )
                | (
                    Self::Running,
                    Self::Reviewing | Self::Planning | Self::Failed | Self::Cancelled
                )
                | (
                    Self::Reviewing,
                    Self::Completed | Self::Planning | Self::Failed | Self::Cancelled
                )
        )
    }
}

/// Limit-exhaustion categories (§7.3, `D-P4-04`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(tag = "limit", rename_all = "snake_case")]
pub enum RunLimitKind {
    StepLimitExceeded { actual_steps: usize, max_steps: u32 },
    ReplanLimitExceeded { replans: u32, max_replans: u32 },
}

/// Timeout categories distinguishing execution timeout (§7.3, `D-P7-04`) from approval expiry.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(tag = "timeout_kind", rename_all = "snake_case")]
pub enum RunTimeoutKind {
    /// Per-step execution timeout (default 120s, no automatic continuation).
    StepExecution {
        step_index: u32,
        timeout_secs: u64,
        started_at_ms: i64,
        via: String,
    },
    /// Approval request expired before user decision (`ApprovalState::TimedOut`).
    ApprovalExpired {
        approval_id: String,
        step_index: u32,
    },
}

/// Internal inconsistency / invariant violation categories.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(tag = "inconsistency", rename_all = "snake_case")]
pub enum RunInconsistencyKind {
    /// Phase 4 `execution_deferred = true`: no `AgentSafeCommandExecutor` was injected.
    ExecutorNotInjected {
        step_indices: Vec<u32>,
        deferred_command_count: usize,
    },
    /// Run/Session binding mismatch detected before or during execution.
    SessionMismatch {
        expected_session_id: String,
        actual_session_id: String,
    },
    /// Delegation/plan ended in an unexpected state or lacked required stop metadata.
    UnexpectedPlanState {
        plan_status: PlanStatus,
        detail: String,
    },
    /// Other internal invariant violation.
    Other { detail: String },
}

/// Reason accompanying every `AgentRunState` transition.
///
/// Intentionally derives `Serialize` without `Deserialize`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(tag = "reason", rename_all = "snake_case")]
pub enum RunTransitionReason {
    // --- Non-terminal progression ---
    /// `Created -> Planning`.
    PlanningStarted,
    /// `Running | Reviewing -> Planning` (bounded replan, `D-P4-04`).
    ReplanRequested { new_revision: u32, detail: String },
    /// `Planning -> AwaitingApproval` (plan contains at least one `AgentReview` step).
    AwaitingApproval { step_indices: Vec<u32> },
    /// `Planning -> Running` (all planned steps are `AgentSafe`).
    AgentSafePlanReady,
    /// `AwaitingApproval -> Running` (all required approvals in `approval.rs` are ready).
    ApprovalsSatisfied { approval_ids: Vec<String> },
    /// `Running -> Reviewing` (all steps in the current plan revision reached a terminal `CommandState`).
    AllStepsFinished,

    // --- Terminal success ---
    /// `Reviewing -> Completed`.
    NormalCompletion,

    // --- Terminal cancellation (`Cancelled`) ---
    /// `Planning | AwaitingApproval | Running | Reviewing -> Cancelled` (`D-P7-04`).
    UserCancelled,
    /// `AwaitingApproval -> Cancelled` (explicit user denial of an approval request).
    ApprovalDenied {
        approval_id: Option<String>,
        step_index: u32,
    },

    // --- Terminal failure (`Failed`) ---
    /// `Running | Reviewing -> Failed` (step ended in `Failed`, `Interrupted`, or `Unknown`).
    StepFailed {
        step_index: u32,
        command_state: CommandState,
        detail: String,
    },
    /// `Planning | AwaitingApproval | Running | Reviewing -> Failed` (`AgentBlock` violation).
    BlockedByPolicy { step_index: u32, detail: String },
    /// `AwaitingApproval -> Failed` (approval expired) or `Running -> Failed` (120s step timeout).
    Timeout { kind: RunTimeoutKind },
    /// `AwaitingApproval | Running | Reviewing -> Failed` (unexpected shell process exit, §22 Step 7.4).
    ///
    /// Distinct from `Cancelled`; any active step must be recorded as `CommandState::Interrupted`.
    ShellExitedUnexpectedly {
        active_step_index: Option<u32>,
        step_state: Option<CommandState>,
        exit_status: Option<i32>,
    },
    /// `Planning | Running | Reviewing -> Failed` (cumulative step limit or replan limit reached).
    LimitReached { kind: RunLimitKind },
    /// `Planning | AwaitingApproval | Running | Reviewing -> Failed` (internal invariant failure).
    InternalInconsistency { kind: RunInconsistencyKind },
    /// `Planning | AwaitingApproval | Running | Reviewing -> Failed` (planner/review/subagent error).
    ExecutionError { detail: String },
}

impl RunTransitionReason {
    /// Returns `true` when this reason is valid for the `(from -> to)` state pair.
    pub const fn is_valid_for(&self, from: AgentRunState, to: AgentRunState) -> bool {
        match (from, to, self) {
            // Non-terminal transitions
            (AgentRunState::Created, AgentRunState::Planning, Self::PlanningStarted) => true,
            (
                AgentRunState::Planning,
                AgentRunState::AwaitingApproval,
                Self::AwaitingApproval { .. },
            ) => true,
            (AgentRunState::Planning, AgentRunState::Running, Self::AgentSafePlanReady) => true,
            (
                AgentRunState::AwaitingApproval,
                AgentRunState::Running,
                Self::ApprovalsSatisfied { .. },
            ) => true,
            (AgentRunState::Running, AgentRunState::Reviewing, Self::AllStepsFinished) => true,
            (
                AgentRunState::Running | AgentRunState::Reviewing,
                AgentRunState::Planning,
                Self::ReplanRequested { .. },
            ) => true,

            // Terminal success
            (AgentRunState::Reviewing, AgentRunState::Completed, Self::NormalCompletion) => true,

            // Terminal cancellation (approval denial is recorded on Cancelled, never Failed)
            (
                AgentRunState::Planning
                | AgentRunState::AwaitingApproval
                | AgentRunState::Running
                | AgentRunState::Reviewing,
                AgentRunState::Cancelled,
                Self::UserCancelled,
            ) => true,
            (
                AgentRunState::AwaitingApproval,
                AgentRunState::Cancelled,
                Self::ApprovalDenied { .. },
            ) => true,

            // Terminal failure
            (
                AgentRunState::Running | AgentRunState::Reviewing,
                AgentRunState::Failed,
                Self::StepFailed { .. },
            ) => true,
            (
                AgentRunState::Planning
                | AgentRunState::AwaitingApproval
                | AgentRunState::Running
                | AgentRunState::Reviewing,
                AgentRunState::Failed,
                Self::BlockedByPolicy { .. }
                | Self::InternalInconsistency { .. }
                | Self::ExecutionError { .. },
            ) => true,
            (
                AgentRunState::AwaitingApproval,
                AgentRunState::Failed,
                Self::Timeout {
                    kind: RunTimeoutKind::ApprovalExpired { .. },
                },
            ) => true,
            (
                AgentRunState::Running,
                AgentRunState::Failed,
                Self::Timeout {
                    kind: RunTimeoutKind::StepExecution { .. },
                },
            ) => true,
            (
                AgentRunState::AwaitingApproval | AgentRunState::Running | AgentRunState::Reviewing,
                AgentRunState::Failed,
                Self::ShellExitedUnexpectedly { .. },
            ) => true,
            (
                AgentRunState::Planning | AgentRunState::Running | AgentRunState::Reviewing,
                AgentRunState::Failed,
                Self::LimitReached { .. },
            ) => true,

            _ => false,
        }
    }
}

/// Immutable record of a single validated Run state transition.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct RunTransitionRecord {
    pub from: AgentRunState,
    pub to: AgentRunState,
    pub reason: RunTransitionReason,
    pub plan_revision: u32,
    pub at_ms: i64,
}

/// Strongly typed error returned by `AgentRun` construction and transitions.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(tag = "error", rename_all = "snake_case")]
pub enum RunStateError {
    /// Transition or mutation attempted on a terminal run (`Completed`, `Failed`, `Cancelled`).
    AlreadyTerminal {
        current: AgentRunState,
        attempted: Option<AgentRunState>,
    },
    /// Transition pair `(from -> to)` is not permitted by the state machine table.
    IllegalTransition {
        from: AgentRunState,
        to: AgentRunState,
    },
    /// Supplied reason is incompatible with `(from -> to)`.
    ReasonMismatch {
        from: AgentRunState,
        to: AgentRunState,
        reason: RunTransitionReason,
    },
    /// Required approvals in `approval.rs` are missing, unapproved, expired, denied, or mismatched.
    ApprovalsNotReady {
        empty_input: bool,
        pending_or_invalid_count: usize,
        denied_count: usize,
        timed_out_count: usize,
        scope_mismatch_count: usize,
    },
    /// Attempted `Running -> Reviewing` while one or more recorded steps are still non-terminal.
    StepsNotTerminal { non_terminal_step_indices: Vec<u32> },
    /// Attempted `Reviewing -> Completed` while one or more recorded steps are not `Completed`.
    CannotCompleteWithNonCompletedSteps { step_indices: Vec<u32> },
    /// `ShellExitedUnexpectedly` must record an active step (when present) as `CommandState::Interrupted`.
    InvalidInterruptedStepState {
        step_index: u32,
        actual_state: Option<CommandState>,
    },
    /// Replan requested with non-monotonic revision or exhausted replan budget (`D-P4-04`).
    InvalidPlanRevision {
        current_revision: u32,
        requested_revision: u32,
        replans_used: u32,
        max_replans: u32,
    },
    /// Required identifier (`run_id` / `session_id`) was empty or whitespace.
    InvalidIdentifier { field: &'static str },
    /// Session identifier did not match the Run's bound `session_id`.
    SessionMismatch {
        expected_session_id: String,
        actual_session_id: String,
    },
    /// Step or replan budget was outside the allowed bounded range (§7.3, `D-P4-04`).
    InvalidBudget {
        field: &'static str,
        value: u32,
        max: u32,
    },
}

impl fmt::Display for RunStateError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::AlreadyTerminal { current, attempted } => match attempted {
                Some(next) => write!(
                    f,
                    "run is already in terminal state {:?}; cannot transition to {:?}",
                    current, next
                ),
                None => write!(f, "run is already in terminal state {:?}", current),
            },
            Self::IllegalTransition { from, to } => {
                write!(f, "illegal run transition from {:?} to {:?}", from, to)
            }
            Self::ReasonMismatch { from, to, reason } => write!(
                f,
                "transition reason {:?} is not valid for {:?} -> {:?}",
                reason, from, to
            ),
            Self::ApprovalsNotReady {
                empty_input,
                pending_or_invalid_count,
                denied_count,
                timed_out_count,
                scope_mismatch_count,
            } => write!(
                f,
                "approvals not ready (empty={}, pending_or_invalid={}, denied={}, timed_out={}, scope_mismatch={})",
                empty_input,
                pending_or_invalid_count,
                denied_count,
                timed_out_count,
                scope_mismatch_count
            ),
            Self::StepsNotTerminal {
                non_terminal_step_indices,
            } => write!(
                f,
                "cannot enter Reviewing while steps are non-terminal: {:?}",
                non_terminal_step_indices
            ),
            Self::CannotCompleteWithNonCompletedSteps { step_indices } => write!(
                f,
                "cannot complete run with non-Completed steps: {:?}",
                step_indices
            ),
            Self::InvalidInterruptedStepState {
                step_index,
                actual_state,
            } => write!(
                f,
                "unexpected shell exit on step {} must record CommandState::Interrupted, got {:?}",
                step_index, actual_state
            ),
            Self::InvalidPlanRevision {
                current_revision,
                requested_revision,
                replans_used,
                max_replans,
            } => write!(
                f,
                "invalid replan transition (current_rev={}, requested_rev={}, replans_used={}/{})",
                current_revision, requested_revision, replans_used, max_replans
            ),
            Self::InvalidIdentifier { field } => {
                write!(f, "identifier field '{}' must not be empty", field)
            }
            Self::SessionMismatch {
                expected_session_id,
                actual_session_id,
            } => write!(
                f,
                "run session mismatch: expected '{}', got '{}'",
                expected_session_id, actual_session_id
            ),
            Self::InvalidBudget { field, value, max } => {
                write!(f, "budget '{}' value {} exceeds allowed bound (max {})", field, value, max)
            }
        }
    }
}

impl std::error::Error for RunStateError {}

/// Mapping from a Phase 4 stop/outcome value to a Run target state and reason.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct RunStopMapping {
    pub target_state: AgentRunState,
    pub reason: RunTransitionReason,
}

/// Maps Phase 4 `PlanStopReason` into a Run state and transition reason.
pub fn map_plan_stop_reason(stop_reason: &PlanStopReason) -> RunStopMapping {
    match stop_reason {
        PlanStopReason::StepLimitExceeded {
            actual_steps,
            max_steps,
        } => RunStopMapping {
            target_state: AgentRunState::Failed,
            reason: RunTransitionReason::LimitReached {
                kind: RunLimitKind::StepLimitExceeded {
                    actual_steps: *actual_steps,
                    max_steps: *max_steps,
                },
            },
        },
        PlanStopReason::StepTimeout {
            step_index,
            timeout_secs,
            started_at_ms,
            via,
        } => RunStopMapping {
            target_state: AgentRunState::Failed,
            reason: RunTransitionReason::Timeout {
                kind: RunTimeoutKind::StepExecution {
                    step_index: *step_index,
                    timeout_secs: *timeout_secs,
                    started_at_ms: *started_at_ms,
                    via: via.clone(),
                },
            },
        },
        PlanStopReason::ApprovalRequired { step_index } => RunStopMapping {
            target_state: AgentRunState::AwaitingApproval,
            reason: RunTransitionReason::AwaitingApproval {
                step_indices: vec![*step_index],
            },
        },
        PlanStopReason::BlockedByPolicy { step_index, reason } => RunStopMapping {
            target_state: AgentRunState::Failed,
            reason: RunTransitionReason::BlockedByPolicy {
                step_index: *step_index,
                detail: reason.clone(),
            },
        },
        PlanStopReason::ReplanLimitExceeded {
            replans,
            max_replans,
        } => RunStopMapping {
            target_state: AgentRunState::Failed,
            reason: RunTransitionReason::LimitReached {
                kind: RunLimitKind::ReplanLimitExceeded {
                    replans: *replans,
                    max_replans: *max_replans,
                },
            },
        },
        PlanStopReason::Failed { reason } => RunStopMapping {
            target_state: AgentRunState::Failed,
            reason: RunTransitionReason::ExecutionError {
                detail: reason.clone(),
            },
        },
        PlanStopReason::UserCancelled => RunStopMapping {
            target_state: AgentRunState::Cancelled,
            reason: RunTransitionReason::UserCancelled,
        },
    }
}

/// Maps Phase 4 `AggregatedOutcomeStatus` into a Run state and transition reason.
///
/// Returns `None` only when `outcome` is `IncompleteInProgress`. Never rounds
/// `IncompleteExecutionDeferred` into `Completed`.
pub fn map_aggregated_outcome(outcome: &AggregatedOutcomeStatus) -> Option<RunStopMapping> {
    match outcome {
        AggregatedOutcomeStatus::Completed => Some(RunStopMapping {
            target_state: AgentRunState::Completed,
            reason: RunTransitionReason::NormalCompletion,
        }),
        AggregatedOutcomeStatus::IncompleteExecutionDeferred {
            deferred_step_indices,
            deferred_command_count,
        } => Some(RunStopMapping {
            target_state: AgentRunState::Failed,
            reason: RunTransitionReason::InternalInconsistency {
                kind: RunInconsistencyKind::ExecutorNotInjected {
                    step_indices: deferred_step_indices.clone(),
                    deferred_command_count: *deferred_command_count,
                },
            },
        }),
        AggregatedOutcomeStatus::IncompleteAwaitingApproval { step_index } => {
            Some(RunStopMapping {
                target_state: AgentRunState::AwaitingApproval,
                reason: RunTransitionReason::AwaitingApproval {
                    step_indices: vec![*step_index],
                },
            })
        }
        AggregatedOutcomeStatus::StoppedBlockedByPolicy { step_index, reason } => {
            Some(RunStopMapping {
                target_state: AgentRunState::Failed,
                reason: RunTransitionReason::BlockedByPolicy {
                    step_index: *step_index,
                    detail: reason.clone(),
                },
            })
        }
        AggregatedOutcomeStatus::StoppedStepLimitExceeded {
            actual_steps,
            max_steps,
        } => Some(RunStopMapping {
            target_state: AgentRunState::Failed,
            reason: RunTransitionReason::LimitReached {
                kind: RunLimitKind::StepLimitExceeded {
                    actual_steps: *actual_steps,
                    max_steps: *max_steps,
                },
            },
        }),
        AggregatedOutcomeStatus::StoppedStepTimeout {
            step_index,
            timeout_secs,
            started_at_ms,
            via,
        } => Some(RunStopMapping {
            target_state: AgentRunState::Failed,
            reason: RunTransitionReason::Timeout {
                kind: RunTimeoutKind::StepExecution {
                    step_index: *step_index,
                    timeout_secs: *timeout_secs,
                    started_at_ms: *started_at_ms,
                    via: via.clone(),
                },
            },
        }),
        AggregatedOutcomeStatus::StoppedReplanLimitExceeded {
            replans,
            max_replans,
        } => Some(RunStopMapping {
            target_state: AgentRunState::Failed,
            reason: RunTransitionReason::LimitReached {
                kind: RunLimitKind::ReplanLimitExceeded {
                    replans: *replans,
                    max_replans: *max_replans,
                },
            },
        }),
        AggregatedOutcomeStatus::StoppedUserCancelled => Some(RunStopMapping {
            target_state: AgentRunState::Cancelled,
            reason: RunTransitionReason::UserCancelled,
        }),
        AggregatedOutcomeStatus::IncompleteInProgress { .. } => None,
        AggregatedOutcomeStatus::Failed { reason } => Some(RunStopMapping {
            target_state: AgentRunState::Failed,
            reason: RunTransitionReason::ExecutionError {
                detail: reason.clone(),
            },
        }),
    }
}

/// Maps Phase 4 `DelegationResult` into a Run state and transition reason.
///
/// Returns `None` while the delegation is still `Pending` or `Running` without a `stop_reason`.
/// Never rounds a `Completed` plan with `execution_deferred == true` into `AgentRunState::Completed`.
pub fn map_delegation_result(result: &DelegationResult) -> Option<RunStopMapping> {
    if let Some(stop_reason) = &result.stop_reason {
        return Some(map_plan_stop_reason(stop_reason));
    }

    match result.final_status {
        PlanStatus::Completed => {
            let deferred_step_indices: Vec<u32> = result
                .step_records
                .iter()
                .filter(|record| record.execution_deferred)
                .map(|record| record.step_index)
                .collect();
            if !deferred_step_indices.is_empty() {
                let deferred_command_count = deferred_step_indices.len();
                Some(RunStopMapping {
                    target_state: AgentRunState::Failed,
                    reason: RunTransitionReason::InternalInconsistency {
                        kind: RunInconsistencyKind::ExecutorNotInjected {
                            step_indices: deferred_step_indices,
                            deferred_command_count,
                        },
                    },
                })
            } else {
                Some(RunStopMapping {
                    target_state: AgentRunState::Completed,
                    reason: RunTransitionReason::NormalCompletion,
                })
            }
        }
        PlanStatus::Failed => Some(RunStopMapping {
            target_state: AgentRunState::Failed,
            reason: RunTransitionReason::ExecutionError {
                detail: "delegation failed without stop_reason".to_string(),
            },
        }),
        PlanStatus::Stopped => Some(RunStopMapping {
            target_state: AgentRunState::Failed,
            reason: RunTransitionReason::InternalInconsistency {
                kind: RunInconsistencyKind::UnexpectedPlanState {
                    plan_status: PlanStatus::Stopped,
                    detail: "delegation stopped without stop_reason".to_string(),
                },
            },
        }),
        PlanStatus::Pending | PlanStatus::Running => None,
    }
}

/// Validates that a non-empty slice of `ApprovalState`s from `approval.rs` are all
/// strictly `ApprovalState::ApprovedNotExecuted` (ready for single-use handoff).
pub fn check_approvals_ready(states: &[ApprovalState]) -> Result<(), RunStateError> {
    if states.is_empty() {
        return Err(RunStateError::ApprovalsNotReady {
            empty_input: true,
            pending_or_invalid_count: 0,
            denied_count: 0,
            timed_out_count: 0,
            scope_mismatch_count: 0,
        });
    }

    let mut pending_or_invalid_count = 0;
    let mut denied_count = 0;
    let mut timed_out_count = 0;

    for state in states {
        match state {
            ApprovalState::ApprovedNotExecuted => {}
            ApprovalState::Denied => denied_count += 1,
            ApprovalState::TimedOut => timed_out_count += 1,
            ApprovalState::Pending | ApprovalState::Consumed => pending_or_invalid_count += 1,
        }
    }

    if pending_or_invalid_count > 0 || denied_count > 0 || timed_out_count > 0 {
        return Err(RunStateError::ApprovalsNotReady {
            empty_input: false,
            pending_or_invalid_count,
            denied_count,
            timed_out_count,
            scope_mismatch_count: 0,
        });
    }

    Ok(())
}

/// Stateful Agent Run container enforcing the Step 7.1 state machine invariants.
///
/// Intentionally derives `Serialize` without `Deserialize`. Holds NO approval-state
/// copy (queries `approval.rs` directly) and reuses `execution_types::CommandState`
/// as the step-state source of truth.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct AgentRun {
    run_id: String,
    session_id: String,
    state: AgentRunState,
    plan_revision: u32,
    total_steps_executed: u32,
    max_steps: u32,
    replans_used: u32,
    max_replans: u32,
    /// Per-step execution states for the current `plan_revision` (`CommandState` is the canonical type).
    step_states: BTreeMap<u32, CommandState>,
    terminal_reason: Option<RunTransitionReason>,
    history: Vec<RunTransitionRecord>,
}

impl AgentRun {
    /// Creates a new Run in `AgentRunState::Created` with explicit bounded limits.
    pub fn try_new(
        run_id: impl Into<String>,
        session_id: impl Into<String>,
        max_steps: u32,
        max_replans: u32,
    ) -> Result<Self, RunStateError> {
        let run_id = run_id.into();
        if run_id.trim().is_empty() {
            return Err(RunStateError::InvalidIdentifier { field: "run_id" });
        }
        let session_id = session_id.into();
        if session_id.trim().is_empty() {
            return Err(RunStateError::InvalidIdentifier {
                field: "session_id",
            });
        }
        if max_steps == 0 || max_steps > MAX_CONFIGURABLE_STEPS_PER_RUN {
            return Err(RunStateError::InvalidBudget {
                field: "max_steps",
                value: max_steps,
                max: MAX_CONFIGURABLE_STEPS_PER_RUN,
            });
        }
        if max_replans > MAX_CONFIGURABLE_REPLANS_PER_RUN {
            return Err(RunStateError::InvalidBudget {
                field: "max_replans",
                value: max_replans,
                max: MAX_CONFIGURABLE_REPLANS_PER_RUN,
            });
        }

        Ok(Self {
            run_id,
            session_id,
            state: AgentRunState::Created,
            plan_revision: 1,
            total_steps_executed: 0,
            max_steps,
            replans_used: 0,
            max_replans,
            step_states: BTreeMap::new(),
            terminal_reason: None,
            history: Vec::new(),
        })
    }

    /// Creates a new Run using Phase 4 / §7.3 default limits (20 steps, 2 replans).
    pub fn new_default(
        run_id: impl Into<String>,
        session_id: impl Into<String>,
    ) -> Result<Self, RunStateError> {
        Self::try_new(
            run_id,
            session_id,
            DEFAULT_MAX_STEPS_PER_RUN,
            DEFAULT_MAX_REPLANS_PER_RUN,
        )
    }

    pub fn run_id(&self) -> &str {
        &self.run_id
    }

    pub fn session_id(&self) -> &str {
        &self.session_id
    }

    pub const fn state(&self) -> AgentRunState {
        self.state
    }

    pub const fn plan_revision(&self) -> u32 {
        self.plan_revision
    }

    pub const fn total_steps_executed(&self) -> u32 {
        self.total_steps_executed
    }

    pub const fn max_steps(&self) -> u32 {
        self.max_steps
    }

    pub const fn replans_used(&self) -> u32 {
        self.replans_used
    }

    pub const fn max_replans(&self) -> u32 {
        self.max_replans
    }

    pub fn step_states(&self) -> &BTreeMap<u32, CommandState> {
        &self.step_states
    }

    pub fn terminal_reason(&self) -> Option<&RunTransitionReason> {
        self.terminal_reason.as_ref()
    }

    pub fn history(&self) -> &[RunTransitionRecord] {
        &self.history
    }

    /// Verifies that an operation targets the session bound to this Run.
    pub fn verify_session(&self, session_id: &str) -> Result<(), RunStateError> {
        if self.session_id != session_id {
            return Err(RunStateError::SessionMismatch {
                expected_session_id: self.session_id.clone(),
                actual_session_id: session_id.to_string(),
            });
        }
        Ok(())
    }

    /// Records the canonical `CommandState` for a step in the current plan revision.
    pub fn record_step_state(
        &mut self,
        step_index: u32,
        step_state: CommandState,
    ) -> Result<(), RunStateError> {
        if self.state.is_terminal() {
            return Err(RunStateError::AlreadyTerminal {
                current: self.state,
                attempted: None,
            });
        }
        self.step_states.insert(step_index, step_state);
        Ok(())
    }

    /// Increments the cumulative executed-step count across plan revisions (never reset on replan).
    pub fn record_step_executed(&mut self) -> Result<u32, RunStateError> {
        if self.state.is_terminal() {
            return Err(RunStateError::AlreadyTerminal {
                current: self.state,
                attempted: None,
            });
        }
        self.total_steps_executed = self.total_steps_executed.saturating_add(1);
        Ok(self.total_steps_executed)
    }

    /// Derives the `Reviewing` completion/failure reason from recorded `CommandState`s.
    ///
    /// Returns `None` if no steps are recorded or if any step is still non-terminal.
    pub fn derive_review_outcome(&self) -> Option<RunTransitionReason> {
        if self.step_states.is_empty() {
            return None;
        }
        if self.step_states.values().any(|s| !s.is_terminal()) {
            return None;
        }
        if let Some((&step_index, &command_state)) = self
            .step_states
            .iter()
            .find(|(_, &s)| s != CommandState::Completed)
        {
            return Some(RunTransitionReason::StepFailed {
                step_index,
                command_state,
                detail: format!("step {} ended with {:?}", step_index, command_state),
            });
        }
        Some(RunTransitionReason::NormalCompletion)
    }

    /// Executes a validated state transition, recording reason, revision, and timestamp.
    pub fn transition(
        &mut self,
        to: AgentRunState,
        reason: RunTransitionReason,
        at_ms: i64,
    ) -> Result<RunTransitionRecord, RunStateError> {
        let from = self.state;
        if from.is_terminal() {
            return Err(RunStateError::AlreadyTerminal {
                current: from,
                attempted: Some(to),
            });
        }
        if !from.can_transition_to(to) {
            return Err(RunStateError::IllegalTransition { from, to });
        }
        if !reason.is_valid_for(from, to) {
            return Err(RunStateError::ReasonMismatch { from, to, reason });
        }

        // State-specific invariants
        match (&from, &to, &reason) {
            (
                AgentRunState::Running,
                AgentRunState::Reviewing,
                RunTransitionReason::AllStepsFinished,
            ) => {
                let non_terminal_step_indices: Vec<u32> = self
                    .step_states
                    .iter()
                    .filter(|(_, s)| !s.is_terminal())
                    .map(|(&idx, _)| idx)
                    .collect();
                if !non_terminal_step_indices.is_empty() {
                    return Err(RunStateError::StepsNotTerminal {
                        non_terminal_step_indices,
                    });
                }
            }
            (
                AgentRunState::Reviewing,
                AgentRunState::Completed,
                RunTransitionReason::NormalCompletion,
            ) => {
                let non_completed: Vec<u32> = self
                    .step_states
                    .iter()
                    .filter(|(_, &s)| s != CommandState::Completed)
                    .map(|(&idx, _)| idx)
                    .collect();
                if !non_completed.is_empty() {
                    return Err(RunStateError::CannotCompleteWithNonCompletedSteps {
                        step_indices: non_completed,
                    });
                }
            }
            (
                AgentRunState::Running | AgentRunState::Reviewing,
                AgentRunState::Planning,
                RunTransitionReason::ReplanRequested { new_revision, .. },
            ) => {
                if *new_revision <= self.plan_revision || self.replans_used >= self.max_replans {
                    return Err(RunStateError::InvalidPlanRevision {
                        current_revision: self.plan_revision,
                        requested_revision: *new_revision,
                        replans_used: self.replans_used,
                        max_replans: self.max_replans,
                    });
                }
            }
            (
                _,
                AgentRunState::Failed,
                RunTransitionReason::ShellExitedUnexpectedly {
                    active_step_index: Some(idx),
                    step_state,
                    ..
                },
            ) if *step_state != Some(CommandState::Interrupted) => {
                return Err(RunStateError::InvalidInterruptedStepState {
                    step_index: *idx,
                    actual_state: *step_state,
                });
            }
            _ => {}
        }

        // Apply mutations only after all checks succeed
        if let RunTransitionReason::ReplanRequested { new_revision, .. } = &reason {
            self.plan_revision = *new_revision;
            self.replans_used = self.replans_used.saturating_add(1);
            // Preserve already-terminal step records across replans (Step 7.2); drop only non-terminal
            // tail entries. Cumulative total_steps_executed is preserved (D-P4-04).
            self.step_states.retain(|_, s| s.is_terminal());
        }
        if let RunTransitionReason::ShellExitedUnexpectedly {
            active_step_index: Some(idx),
            step_state: Some(CommandState::Interrupted),
            ..
        } = &reason
        {
            self.step_states.insert(*idx, CommandState::Interrupted);
        }

        self.state = to;
        if to.is_terminal() {
            self.terminal_reason = Some(reason.clone());
        }

        let record = RunTransitionRecord {
            from,
            to,
            reason,
            plan_revision: self.plan_revision,
            at_ms,
        };
        self.history.push(record.clone());
        Ok(record)
    }

    /// Transitions `AwaitingApproval -> Running` after read-only verification against `ApprovalState`s.
    pub fn resume_from_approvals(
        &mut self,
        approval_ids: Vec<String>,
        states: &[ApprovalState],
        at_ms: i64,
    ) -> Result<RunTransitionRecord, RunStateError> {
        check_approvals_ready(states)?;
        if approval_ids.len() != states.len() {
            return Err(RunStateError::ApprovalsNotReady {
                empty_input: approval_ids.is_empty(),
                pending_or_invalid_count: approval_ids.len().abs_diff(states.len()),
                denied_count: 0,
                timed_out_count: 0,
                scope_mismatch_count: 0,
            });
        }
        self.transition(
            AgentRunState::Running,
            RunTransitionReason::ApprovalsSatisfied { approval_ids },
            at_ms,
        )
    }

    /// Read-only verification against `ApprovalRegistry` (`approval.rs` stays the source of truth),
    /// then transitions `AwaitingApproval -> Running` if every approval matches `(run_id, session_id)`,
    /// is unexpired at `at_ms`, and is strictly `ApprovalState::ApprovedNotExecuted`.
    pub fn resume_from_approval_registry(
        &mut self,
        registry: &ApprovalRegistry,
        approval_ids: &[String],
        at_ms: i64,
    ) -> Result<RunTransitionRecord, RunStateError> {
        if approval_ids.is_empty() {
            return Err(RunStateError::ApprovalsNotReady {
                empty_input: true,
                pending_or_invalid_count: 0,
                denied_count: 0,
                timed_out_count: 0,
                scope_mismatch_count: 0,
            });
        }

        let mut pending_or_invalid_count = 0;
        let mut denied_count = 0;
        let mut timed_out_count = 0;
        let mut scope_mismatch_count = 0;

        for id in approval_ids {
            let Some(req) = registry.get(id) else {
                pending_or_invalid_count += 1;
                continue;
            };
            if req.run_id != self.run_id || req.session_id != self.session_id {
                scope_mismatch_count += 1;
                continue;
            }
            if req.state == ApprovalState::Pending && req.expires_at_ms <= at_ms {
                timed_out_count += 1;
                continue;
            }
            match req.state {
                ApprovalState::ApprovedNotExecuted => {}
                ApprovalState::Denied => denied_count += 1,
                ApprovalState::TimedOut => timed_out_count += 1,
                ApprovalState::Pending | ApprovalState::Consumed => pending_or_invalid_count += 1,
            }
        }

        if pending_or_invalid_count > 0
            || denied_count > 0
            || timed_out_count > 0
            || scope_mismatch_count > 0
        {
            return Err(RunStateError::ApprovalsNotReady {
                empty_input: false,
                pending_or_invalid_count,
                denied_count,
                timed_out_count,
                scope_mismatch_count,
            });
        }

        self.transition(
            AgentRunState::Running,
            RunTransitionReason::ApprovalsSatisfied {
                approval_ids: approval_ids.to_vec(),
            },
            at_ms,
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::agent::delegation::DelegationResult;
    use crate::agent::task_planner::{StepLimitCheck, TaskPlan};
    use crate::agent_review::approval::{ApprovalRequest, ApprovalRequestParams};

    fn sample_plan(status: PlanStatus, stop_reason: Option<PlanStopReason>) -> TaskPlan {
        TaskPlan {
            revision: 1,
            goal_summary: "test".to_string(),
            status,
            stop_reason,
            step_limit: StepLimitCheck {
                max_steps: DEFAULT_MAX_STEPS_PER_RUN,
                actual_steps: 1,
                exceeded: false,
            },
            steps: Vec::new(),
        }
    }

    fn sample_delegation_result(
        final_status: PlanStatus,
        stop_reason: Option<PlanStopReason>,
    ) -> DelegationResult {
        DelegationResult {
            run_id: "run-1".to_string(),
            final_status,
            stop_reason: stop_reason.clone(),
            final_plan: sample_plan(final_status, stop_reason),
            plan_revisions: Vec::new(),
            step_records: Vec::new(),
            total_steps_executed: 0,
            replans_used: 0,
            latest_investigation: None,
            latest_analysis: None,
            latest_review: None,
            step_logs_for_sliding_window: Vec::new(),
            older_step_summaries: Vec::new(),
        }
    }

    #[test]
    fn exhaustive_transition_table_matches_specification() {
        let allowed = |from: AgentRunState, to: AgentRunState| {
            matches!(
                (from, to),
                (AgentRunState::Created, AgentRunState::Planning)
                    | (
                        AgentRunState::Planning,
                        AgentRunState::AwaitingApproval
                            | AgentRunState::Running
                            | AgentRunState::Failed
                            | AgentRunState::Cancelled
                    )
                    | (
                        AgentRunState::AwaitingApproval,
                        AgentRunState::Running | AgentRunState::Failed | AgentRunState::Cancelled
                    )
                    | (
                        AgentRunState::Running,
                        AgentRunState::Reviewing
                            | AgentRunState::Planning
                            | AgentRunState::Failed
                            | AgentRunState::Cancelled
                    )
                    | (
                        AgentRunState::Reviewing,
                        AgentRunState::Completed
                            | AgentRunState::Planning
                            | AgentRunState::Failed
                            | AgentRunState::Cancelled
                    )
            )
        };

        for from in AgentRunState::ALL {
            for to in AgentRunState::ALL {
                assert_eq!(
                    from.can_transition_to(to),
                    allowed(from, to),
                    "mismatch for {:?} -> {:?}",
                    from,
                    to
                );
                if from.is_terminal() {
                    assert!(
                        !from.can_transition_to(to),
                        "terminal state {:?} must reject transition to {:?}",
                        from,
                        to
                    );
                }
            }
        }
    }

    #[test]
    fn terminal_states_reject_all_further_transitions_and_mutations() {
        // Completed
        let mut completed = AgentRun::new_default("run-c", "sess-1").unwrap();
        completed
            .transition(
                AgentRunState::Planning,
                RunTransitionReason::PlanningStarted,
                1,
            )
            .unwrap();
        completed
            .transition(
                AgentRunState::Running,
                RunTransitionReason::AgentSafePlanReady,
                2,
            )
            .unwrap();
        completed
            .record_step_state(0, CommandState::Completed)
            .unwrap();
        completed
            .transition(
                AgentRunState::Reviewing,
                RunTransitionReason::AllStepsFinished,
                3,
            )
            .unwrap();
        completed
            .transition(
                AgentRunState::Completed,
                RunTransitionReason::NormalCompletion,
                4,
            )
            .unwrap();

        for to in AgentRunState::ALL {
            let err = completed
                .transition(to, RunTransitionReason::UserCancelled, 5)
                .unwrap_err();
            assert_eq!(
                err,
                RunStateError::AlreadyTerminal {
                    current: AgentRunState::Completed,
                    attempted: Some(to),
                }
            );
        }
        assert_eq!(
            completed
                .record_step_state(1, CommandState::Running)
                .unwrap_err(),
            RunStateError::AlreadyTerminal {
                current: AgentRunState::Completed,
                attempted: None,
            }
        );

        // Failed
        let mut failed = AgentRun::new_default("run-f", "sess-1").unwrap();
        failed
            .transition(
                AgentRunState::Planning,
                RunTransitionReason::PlanningStarted,
                1,
            )
            .unwrap();
        failed
            .transition(
                AgentRunState::Failed,
                RunTransitionReason::ExecutionError {
                    detail: "planner error".to_string(),
                },
                2,
            )
            .unwrap();
        for to in AgentRunState::ALL {
            assert!(matches!(
                failed.transition(to, RunTransitionReason::PlanningStarted, 3),
                Err(RunStateError::AlreadyTerminal {
                    current: AgentRunState::Failed,
                    ..
                })
            ));
        }

        // Cancelled
        let mut cancelled = AgentRun::new_default("run-x", "sess-1").unwrap();
        cancelled
            .transition(
                AgentRunState::Planning,
                RunTransitionReason::PlanningStarted,
                1,
            )
            .unwrap();
        cancelled
            .transition(
                AgentRunState::Cancelled,
                RunTransitionReason::UserCancelled,
                2,
            )
            .unwrap();
        for to in AgentRunState::ALL {
            assert!(matches!(
                cancelled.transition(to, RunTransitionReason::PlanningStarted, 3),
                Err(RunStateError::AlreadyTerminal {
                    current: AgentRunState::Cancelled,
                    ..
                })
            ));
        }
    }

    #[test]
    fn scenario_agent_safe_only_plan_completes() {
        let mut run = AgentRun::new_default("run-safe", "sess-1").unwrap();
        assert_eq!(run.state(), AgentRunState::Created);
        assert_eq!(run.max_steps(), 20);
        assert_eq!(run.max_replans(), 2);

        run.transition(
            AgentRunState::Planning,
            RunTransitionReason::PlanningStarted,
            10,
        )
        .unwrap();
        run.transition(
            AgentRunState::Running,
            RunTransitionReason::AgentSafePlanReady,
            20,
        )
        .unwrap();
        run.record_step_state(0, CommandState::Running).unwrap();
        run.record_step_executed().unwrap();
        // Cannot enter Reviewing while step 0 is Running
        assert!(matches!(
            run.transition(
                AgentRunState::Reviewing,
                RunTransitionReason::AllStepsFinished,
                25
            ),
            Err(RunStateError::StepsNotTerminal { .. })
        ));
        run.record_step_state(0, CommandState::Completed).unwrap();
        run.transition(
            AgentRunState::Reviewing,
            RunTransitionReason::AllStepsFinished,
            30,
        )
        .unwrap();
        assert_eq!(
            run.derive_review_outcome(),
            Some(RunTransitionReason::NormalCompletion)
        );
        run.transition(
            AgentRunState::Completed,
            RunTransitionReason::NormalCompletion,
            40,
        )
        .unwrap();

        assert_eq!(run.state(), AgentRunState::Completed);
        assert_eq!(
            run.terminal_reason(),
            Some(&RunTransitionReason::NormalCompletion)
        );
        assert_eq!(run.history().len(), 4);
    }

    #[test]
    fn scenario_agent_review_plan_waits_for_approval_registry() {
        let mut run = AgentRun::new_default("run-review", "sess-1").unwrap();
        run.transition(
            AgentRunState::Planning,
            RunTransitionReason::PlanningStarted,
            100,
        )
        .unwrap();
        run.transition(
            AgentRunState::AwaitingApproval,
            RunTransitionReason::AwaitingApproval {
                step_indices: vec![0],
            },
            200,
        )
        .unwrap();

        // Pure state check rejects Pending / Denied / TimedOut / Consumed / empty
        assert!(check_approvals_ready(&[]).is_err());
        assert!(check_approvals_ready(&[ApprovalState::Pending]).is_err());
        assert!(check_approvals_ready(&[ApprovalState::Denied]).is_err());
        assert!(check_approvals_ready(&[ApprovalState::TimedOut]).is_err());
        assert!(check_approvals_ready(&[ApprovalState::Consumed]).is_err());
        assert!(check_approvals_ready(&[ApprovalState::ApprovedNotExecuted]).is_ok());

        // Real ApprovalRegistry integration (read-only against approval.rs source of truth)
        // Use a dedicated temp directory so parallel tests mutating /tmp cannot trigger TOCTOU
        struct TempCwdGuard(std::path::PathBuf);
        impl Drop for TempCwdGuard {
            fn drop(&mut self) {
                let _ = std::fs::remove_dir_all(&self.0);
            }
        }
        let temp_cwd = TempCwdGuard(std::env::temp_dir().join(format!(
            "waddle_run_state_review_{}_{}",
            std::process::id(),
            uuid::Uuid::new_v4().simple()
        )));
        std::fs::create_dir_all(&temp_cwd.0).unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&temp_cwd.0, std::fs::Permissions::from_mode(0o755)).unwrap();
        }
        let mut registry = ApprovalRegistry::new();
        let req = ApprovalRequest::create(ApprovalRequestParams {
            approval_id: "apr-1".to_string(),
            run_id: "run-review".to_string(),
            step_index: 0,
            session_id: "sess-1".to_string(),
            pane_id: None,
            workspace_root: None,
            cwd: temp_cwd.0.to_string_lossy().into_owned(),
            raw_command: "cargo test".to_string(),
            created_at_ms: 200,
            timeout_ms: Some(60_000),
        })
        .unwrap();
        registry.register(req).unwrap();

        // Pending approval must fail
        assert!(matches!(
            run.resume_from_approval_registry(&registry, &["apr-1".to_string()], 300),
            Err(RunStateError::ApprovalsNotReady {
                pending_or_invalid_count: 1,
                ..
            })
        ));
        // Expired Pending approval must fail with timed_out_count
        assert!(matches!(
            run.resume_from_approval_registry(&registry, &["apr-1".to_string()], 70_000),
            Err(RunStateError::ApprovalsNotReady {
                timed_out_count: 1,
                ..
            })
        ));
        assert_eq!(run.state(), AgentRunState::AwaitingApproval);

        // Wrong session must fail with scope_mismatch_count
        let mut wrong_session_run = AgentRun::new_default("run-review", "sess-other").unwrap();
        wrong_session_run
            .transition(
                AgentRunState::Planning,
                RunTransitionReason::PlanningStarted,
                100,
            )
            .unwrap();
        wrong_session_run
            .transition(
                AgentRunState::AwaitingApproval,
                RunTransitionReason::AwaitingApproval {
                    step_indices: vec![0],
                },
                200,
            )
            .unwrap();
        registry.approve_single_step("apr-1", 300, None).unwrap();
        assert!(matches!(
            wrong_session_run.resume_from_approval_registry(&registry, &["apr-1".to_string()], 400),
            Err(RunStateError::ApprovalsNotReady {
                scope_mismatch_count: 1,
                ..
            })
        ));

        // ApprovedNotExecuted + matching scope resumes Running even past Pending's expires_at_ms (Plan C)
        run.resume_from_approval_registry(&registry, &["apr-1".to_string()], 70_000)
            .unwrap();
        assert_eq!(run.state(), AgentRunState::Running);
    }

    #[test]
    fn scenario_approval_denial_ends_as_cancelled_not_failed() {
        let mut run = AgentRun::new_default("run-deny", "sess-1").unwrap();
        run.transition(
            AgentRunState::Planning,
            RunTransitionReason::PlanningStarted,
            1,
        )
        .unwrap();
        run.transition(
            AgentRunState::AwaitingApproval,
            RunTransitionReason::AwaitingApproval {
                step_indices: vec![1],
            },
            2,
        )
        .unwrap();

        // ApprovalDenied must be rejected on Failed transition
        assert!(matches!(
            run.transition(
                AgentRunState::Failed,
                RunTransitionReason::ApprovalDenied {
                    approval_id: Some("apr-9".to_string()),
                    step_index: 1,
                },
                3,
            ),
            Err(RunStateError::ReasonMismatch { .. })
        ));

        // ApprovalDenied succeeds on Cancelled transition
        run.transition(
            AgentRunState::Cancelled,
            RunTransitionReason::ApprovalDenied {
                approval_id: Some("apr-9".to_string()),
                step_index: 1,
            },
            4,
        )
        .unwrap();
        assert_eq!(run.state(), AgentRunState::Cancelled);
        assert!(matches!(
            run.terminal_reason(),
            Some(RunTransitionReason::ApprovalDenied { step_index: 1, .. })
        ));
    }

    #[test]
    fn scenario_user_cancel_during_running_and_all_active_states() {
        for target_active in [
            AgentRunState::Planning,
            AgentRunState::AwaitingApproval,
            AgentRunState::Running,
            AgentRunState::Reviewing,
        ] {
            let mut run = AgentRun::new_default("run-cancel", "sess-1").unwrap();
            run.transition(
                AgentRunState::Planning,
                RunTransitionReason::PlanningStarted,
                1,
            )
            .unwrap();
            match target_active {
                AgentRunState::Planning => {}
                AgentRunState::AwaitingApproval => {
                    run.transition(
                        AgentRunState::AwaitingApproval,
                        RunTransitionReason::AwaitingApproval {
                            step_indices: vec![0],
                        },
                        2,
                    )
                    .unwrap();
                }
                AgentRunState::Running => {
                    run.transition(
                        AgentRunState::Running,
                        RunTransitionReason::AgentSafePlanReady,
                        2,
                    )
                    .unwrap();
                }
                AgentRunState::Reviewing => {
                    run.transition(
                        AgentRunState::Running,
                        RunTransitionReason::AgentSafePlanReady,
                        2,
                    )
                    .unwrap();
                    run.record_step_state(0, CommandState::Completed).unwrap();
                    run.transition(
                        AgentRunState::Reviewing,
                        RunTransitionReason::AllStepsFinished,
                        3,
                    )
                    .unwrap();
                }
                _ => unreachable!(),
            }
            // D-P7-04: active step interrupted record can coexist with Cancelled run state
            if target_active == AgentRunState::Running {
                run.record_step_state(0, CommandState::Interrupted).unwrap();
            }
            run.transition(
                AgentRunState::Cancelled,
                RunTransitionReason::UserCancelled,
                10,
            )
            .unwrap();
            assert_eq!(run.state(), AgentRunState::Cancelled);
            assert_eq!(
                run.terminal_reason(),
                Some(&RunTransitionReason::UserCancelled)
            );
        }

        // Created -> Cancelled is not allowed
        let mut created = AgentRun::new_default("run-created", "sess-1").unwrap();
        assert!(matches!(
            created.transition(
                AgentRunState::Cancelled,
                RunTransitionReason::UserCancelled,
                1
            ),
            Err(RunStateError::IllegalTransition { .. })
        ));
    }

    #[test]
    fn scenario_unexpected_shell_exit_fails_run_and_marks_step_interrupted() {
        let mut run = AgentRun::new_default("run-shell-exit", "sess-1").unwrap();
        run.transition(
            AgentRunState::Planning,
            RunTransitionReason::PlanningStarted,
            1,
        )
        .unwrap();
        run.transition(
            AgentRunState::Running,
            RunTransitionReason::AgentSafePlanReady,
            2,
        )
        .unwrap();
        run.record_step_state(0, CommandState::Running).unwrap();

        // Must reject non-Interrupted step_state when active_step_index is Some
        assert!(matches!(
            run.transition(
                AgentRunState::Failed,
                RunTransitionReason::ShellExitedUnexpectedly {
                    active_step_index: Some(0),
                    step_state: Some(CommandState::Failed),
                    exit_status: Some(1),
                },
                3,
            ),
            Err(RunStateError::InvalidInterruptedStepState {
                step_index: 0,
                actual_state: Some(CommandState::Failed),
            })
        ));

        // Shell exit must be Failed (never Cancelled)
        assert!(matches!(
            run.transition(
                AgentRunState::Cancelled,
                RunTransitionReason::ShellExitedUnexpectedly {
                    active_step_index: Some(0),
                    step_state: Some(CommandState::Interrupted),
                    exit_status: Some(1),
                },
                3,
            ),
            Err(RunStateError::ReasonMismatch { .. })
        ));

        run.transition(
            AgentRunState::Failed,
            RunTransitionReason::ShellExitedUnexpectedly {
                active_step_index: Some(0),
                step_state: Some(CommandState::Interrupted),
                exit_status: Some(1),
            },
            4,
        )
        .unwrap();
        assert_eq!(run.state(), AgentRunState::Failed);
        assert_eq!(run.step_states().get(&0), Some(&CommandState::Interrupted));
        assert!(matches!(
            run.terminal_reason(),
            Some(RunTransitionReason::ShellExitedUnexpectedly { .. })
        ));
    }

    #[test]
    fn scenario_timeout_and_limits_and_replan_budget() {
        // Step execution timeout (120s)
        let mut timed_out = AgentRun::new_default("run-to", "sess-1").unwrap();
        timed_out
            .transition(
                AgentRunState::Planning,
                RunTransitionReason::PlanningStarted,
                1,
            )
            .unwrap();
        timed_out
            .transition(
                AgentRunState::Running,
                RunTransitionReason::AgentSafePlanReady,
                2,
            )
            .unwrap();
        timed_out
            .transition(
                AgentRunState::Failed,
                RunTransitionReason::Timeout {
                    kind: RunTimeoutKind::StepExecution {
                        step_index: 2,
                        timeout_secs: 120,
                        started_at_ms: 2_000,
                        via: "delegation".to_string(),
                    },
                },
                122_000,
            )
            .unwrap();
        assert_eq!(timed_out.state(), AgentRunState::Failed);

        // Step limit exceeded during Planning
        let mut limited = AgentRun::new_default("run-lim", "sess-1").unwrap();
        limited
            .transition(
                AgentRunState::Planning,
                RunTransitionReason::PlanningStarted,
                1,
            )
            .unwrap();
        limited
            .transition(
                AgentRunState::Failed,
                RunTransitionReason::LimitReached {
                    kind: RunLimitKind::StepLimitExceeded {
                        actual_steps: 21,
                        max_steps: 20,
                    },
                },
                2,
            )
            .unwrap();
        assert_eq!(limited.state(), AgentRunState::Failed);

        // Replan preserves cumulative total_steps_executed and enforces max_replans
        let mut replan = AgentRun::try_new("run-replan", "sess-1", 20, 1).unwrap();
        replan
            .transition(
                AgentRunState::Planning,
                RunTransitionReason::PlanningStarted,
                1,
            )
            .unwrap();
        replan
            .transition(
                AgentRunState::Running,
                RunTransitionReason::AgentSafePlanReady,
                2,
            )
            .unwrap();
        replan.record_step_executed().unwrap();
        replan
            .record_step_state(0, CommandState::Completed)
            .unwrap();
        replan
            .transition(
                AgentRunState::Planning,
                RunTransitionReason::ReplanRequested {
                    new_revision: 2,
                    detail: "need more context".to_string(),
                },
                3,
            )
            .unwrap();
        assert_eq!(replan.plan_revision(), 2);
        assert_eq!(replan.replans_used(), 1);
        assert_eq!(replan.total_steps_executed(), 1);

        replan
            .transition(
                AgentRunState::Running,
                RunTransitionReason::AgentSafePlanReady,
                4,
            )
            .unwrap();
        // Second replan exceeds max_replans=1
        assert!(matches!(
            replan.transition(
                AgentRunState::Planning,
                RunTransitionReason::ReplanRequested {
                    new_revision: 3,
                    detail: "over budget".to_string(),
                },
                5,
            ),
            Err(RunStateError::InvalidPlanRevision {
                replans_used: 1,
                max_replans: 1,
                ..
            })
        ));
    }

    #[test]
    fn reviewing_cannot_complete_when_any_step_is_not_completed() {
        let mut run = AgentRun::new_default("run-no-round", "sess-1").unwrap();
        run.transition(
            AgentRunState::Planning,
            RunTransitionReason::PlanningStarted,
            1,
        )
        .unwrap();
        run.transition(
            AgentRunState::Running,
            RunTransitionReason::AgentSafePlanReady,
            2,
        )
        .unwrap();
        run.record_step_state(0, CommandState::Unknown).unwrap();
        run.transition(
            AgentRunState::Reviewing,
            RunTransitionReason::AllStepsFinished,
            3,
        )
        .unwrap();

        assert!(matches!(
            run.transition(AgentRunState::Completed, RunTransitionReason::NormalCompletion, 4),
            Err(RunStateError::CannotCompleteWithNonCompletedSteps { step_indices })
            if step_indices == vec![0]
        ));
        let derived = run.derive_review_outcome().unwrap();
        assert!(matches!(
            derived,
            RunTransitionReason::StepFailed {
                step_index: 0,
                command_state: CommandState::Unknown,
                ..
            }
        ));
        run.transition(AgentRunState::Failed, derived, 5).unwrap();
        assert_eq!(run.state(), AgentRunState::Failed);
    }

    #[test]
    fn phase4_stop_reasons_and_outcomes_map_losslessly() {
        let cases = [
            (
                PlanStopReason::StepLimitExceeded {
                    actual_steps: 21,
                    max_steps: 20,
                },
                AgentRunState::Failed,
            ),
            (
                PlanStopReason::StepTimeout {
                    step_index: 1,
                    timeout_secs: 120,
                    started_at_ms: 1_000,
                    via: "delegation".to_string(),
                },
                AgentRunState::Failed,
            ),
            (
                PlanStopReason::ApprovalRequired { step_index: 2 },
                AgentRunState::AwaitingApproval,
            ),
            (
                PlanStopReason::BlockedByPolicy {
                    step_index: 0,
                    reason: "rm -rf /".to_string(),
                },
                AgentRunState::Failed,
            ),
            (
                PlanStopReason::ReplanLimitExceeded {
                    replans: 2,
                    max_replans: 2,
                },
                AgentRunState::Failed,
            ),
            (
                PlanStopReason::Failed {
                    reason: "boom".to_string(),
                },
                AgentRunState::Failed,
            ),
            (PlanStopReason::UserCancelled, AgentRunState::Cancelled),
        ];

        for (stop, expected_state) in cases {
            let mapped = map_plan_stop_reason(&stop);
            assert_eq!(mapped.target_state, expected_state);
        }

        // Deferred execution never maps to Completed
        let deferred =
            map_aggregated_outcome(&AggregatedOutcomeStatus::IncompleteExecutionDeferred {
                deferred_step_indices: vec![1, 3],
                deferred_command_count: 2,
            })
            .unwrap();
        assert_eq!(deferred.target_state, AgentRunState::Failed);
        assert!(matches!(
            deferred.reason,
            RunTransitionReason::InternalInconsistency {
                kind: RunInconsistencyKind::ExecutorNotInjected {
                    deferred_command_count: 2,
                    ..
                },
            }
        ));
        assert!(
            map_aggregated_outcome(&AggregatedOutcomeStatus::IncompleteInProgress {
                plan_status: PlanStatus::Running,
            })
            .is_none()
        );

        let del_completed = sample_delegation_result(PlanStatus::Completed, None);
        assert_eq!(
            map_delegation_result(&del_completed).unwrap().target_state,
            AgentRunState::Completed
        );
        let del_pending = sample_delegation_result(PlanStatus::Pending, None);
        assert!(map_delegation_result(&del_pending).is_none());
    }

    #[test]
    fn verify_session_detects_mismatch_and_validation_rejects_empty_ids() {
        assert_eq!(
            AgentRun::new_default(" ", "sess-1").unwrap_err(),
            RunStateError::InvalidIdentifier { field: "run_id" }
        );
        assert_eq!(
            AgentRun::new_default("run-1", "").unwrap_err(),
            RunStateError::InvalidIdentifier {
                field: "session_id"
            }
        );
        assert!(matches!(
            AgentRun::try_new("run-1", "sess-1", 0, 0),
            Err(RunStateError::InvalidBudget {
                field: "max_steps",
                ..
            })
        ));
        let run = AgentRun::new_default("run-1", "sess-A").unwrap();
        assert!(run.verify_session("sess-A").is_ok());
        assert_eq!(
            run.verify_session("sess-B").unwrap_err(),
            RunStateError::SessionMismatch {
                expected_session_id: "sess-A".to_string(),
                actual_session_id: "sess-B".to_string(),
            }
        );
    }
}
