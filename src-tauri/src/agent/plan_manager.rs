//! Phase 7 Step 7.2: Task Plan Management (linear sequential dependency & Run binding).
//!
//! Connects Phase 4 `TaskPlan` (immutable per-revision plan content and pre-evaluated
//! `PlannedStepGate`s) with Phase 7 Step 7.1 `AgentRun` (canonical execution progress in
//! `AgentRun.step_states: BTreeMap<u32, CommandState>` and cumulative budgets).
//!
//! Conventions fixed by Step 7.2:
//! - Dependency semantics (v1): strictly sequential — step `i` is executable only when
//!   all preceding steps have reached `CommandState::Completed`. No explicit DAG is built.
//! - Replan replacement rule: new revision plans are **tail-only** (do not include
//!   already-executed steps, matching Phase 4 `delegation.rs`). Already-terminal step
//!   records in `AgentRun.step_states` are immutable and never overwritten; the new plan's
//!   `step_index` values must be strictly greater than the highest terminal `step_index`,
//!   and `new_plan.steps.len() <= max_steps - total_steps_executed`.
//! - Source of truth:
//!   - Plan content & gates: `TaskPlan` / `PlannedStep` (immutable per revision).
//!   - Execution progress: `AgentRun.step_states` (`CommandState`). `PlanStepStatus` is
//!     never mutated as execution progress on the Phase 7 runtime path.
//! - None of the manager/result/error types derive `Deserialize` (mirrors Step 7.1).

use crate::agent::run_state::{
    AgentRun, AgentRunState, RunStateError, RunStopMapping, RunTransitionReason,
    RunTransitionRecord,
};
use crate::agent::task_planner::{
    classify_step_gate, PlanStatus, PlanStepStatus, PlannedStep, PlannedStepGate, TaskPlan,
    MAX_CONFIGURABLE_STEPS_PER_RUN,
};
use crate::execution_types::CommandState;
use serde::Serialize;
use std::fmt;

/// Result of resolving the next executable step under strict sequential dependency.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(tag = "resolution", rename_all = "snake_case")]
pub enum NextStepResolution {
    /// Preceding steps are all `Completed` and this step may proceed (no approval required).
    Ready {
        step_index: u32,
        gate: PlannedStepGate,
    },
    /// Preceding steps are all `Completed`, but this step requires Step 7.3 approval first.
    RequiresApproval { step_index: u32 },
    /// Reached a step whose pre-evaluated gate is `BlockedByPolicy` (`D-B4`).
    BlockedByPolicy { step_index: u32, reason: String },
    /// Execution cannot proceed because an earlier step ended in `Failed`, `Interrupted`, or `Unknown`.
    /// Subsequent steps remain `Pending` and are never treated as executed.
    BlockedByPriorFailure {
        blocking_step_index: u32,
        blocking_state: CommandState,
        next_pending_step_index: Option<u32>,
    },
    /// The earliest non-completed step is currently `CommandState::Running`.
    StepAlreadyRunning { step_index: u32 },
    /// Every step in the bound plan has reached `CommandState::Completed`.
    AllStepsCompleted,
}

impl NextStepResolution {
    /// Converts a policy-blocked resolution into its corresponding Step 7.1 `RunTransitionReason`.
    pub fn into_blocked_run_reason(self) -> Option<RunTransitionReason> {
        match self {
            Self::BlockedByPolicy { step_index, reason } => {
                Some(RunTransitionReason::BlockedByPolicy {
                    step_index,
                    detail: reason,
                })
            }
            _ => None,
        }
    }
}

/// Summary of approval/block gates in a bound `TaskPlan` for Step 7.3 handoff.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct PlanApprovalRequirement {
    /// Step indices (ascending) with `gate == PlannedStepGate::RequiresApprovalNotExecuted`.
    pub approval_step_indices: Vec<u32>,
    /// Step indices (ascending) with `gate == PlannedStepGate::BlockedByPolicy`.
    pub blocked_step_indices: Vec<u32>,
    /// Target Run state and reason to leave `AgentRunState::Planning`.
    pub next_transition: RunStopMapping,
}

/// Strongly typed errors returned when binding or resolving a `TaskPlan`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(tag = "error", rename_all = "snake_case")]
pub enum PlanBindingError {
    /// Plan adoption is permitted only when `AgentRun` is in `AgentRunState::Planning`.
    RunNotPlanning { current: AgentRunState },
    /// `TaskPlan.revision` did not match `AgentRun.plan_revision`.
    RevisionMismatch {
        run_revision: u32,
        plan_revision: u32,
    },
    /// Attempted to overwrite an already-adopted immutable revision.
    RevisionAlreadyBound { revision: u32 },
    /// `TaskPlan.status` must be `PlanStatus::Pending` when adopted.
    InvalidPlanStatus { status: PlanStatus },
    /// Empty plans cannot be adopted.
    EmptyPlan,
    /// Plan exceeded its own `step_limit` or the Run's bounded `max_steps` (§7.3).
    StepLimitExceeded {
        actual_steps: usize,
        max_steps: u32,
        plan_limit_exceeded: bool,
    },
    /// `TaskPlan.step_limit.actual_steps` did not match `TaskPlan.steps.len()`.
    StepLimitMetadataMismatch {
        reported_actual_steps: usize,
        actual_steps: usize,
    },
    /// Replan tail length exceeded `max_steps - total_steps_executed` (`D-P4-04`).
    RemainingBudgetExceeded {
        new_steps: usize,
        total_steps_executed: u32,
        max_steps: u32,
        remaining_budget: u32,
    },
    /// Two steps in the same plan shared a `step_index`.
    DuplicateStepIndex { step_index: u32 },
    /// Step indices were not strictly ascending.
    NonMonotonicStepIndices { previous: u32, current: u32 },
    /// Replan attempted to reuse a `step_index` already in a terminal `CommandState`.
    OverwritesTerminalStep { step_indices: Vec<u32> },
    /// Replan included a `step_index` at or before the executed terminal prefix.
    StepIndexNotAfterTerminalPrefix {
        step_index: u32,
        last_terminal_step_index: u32,
    },
    /// Operation required an active bound plan, but none has been adopted yet.
    NoActivePlan,
    /// Underlying Step 7.1 `AgentRun` transition error.
    RunState(RunStateError),
}

impl From<RunStateError> for PlanBindingError {
    fn from(value: RunStateError) -> Self {
        Self::RunState(value)
    }
}

impl fmt::Display for PlanBindingError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::RunNotPlanning { current } => {
                write!(
                    f,
                    "plan can only be adopted in Planning state, got {:?}",
                    current
                )
            }
            Self::RevisionMismatch {
                run_revision,
                plan_revision,
            } => write!(
                f,
                "plan revision {} does not match run plan_revision {}",
                plan_revision, run_revision
            ),
            Self::RevisionAlreadyBound { revision } => {
                write!(
                    f,
                    "plan revision {} is already bound and immutable",
                    revision
                )
            }
            Self::InvalidPlanStatus { status } => {
                write!(f, "plan must be Pending when adopted, got {:?}", status)
            }
            Self::EmptyPlan => write!(f, "cannot adopt an empty TaskPlan"),
            Self::StepLimitExceeded {
                actual_steps,
                max_steps,
                plan_limit_exceeded,
            } => write!(
                f,
                "plan step count {} exceeds max_steps {} (plan_limit_exceeded={})",
                actual_steps, max_steps, plan_limit_exceeded
            ),
            Self::StepLimitMetadataMismatch {
                reported_actual_steps,
                actual_steps,
            } => write!(
                f,
                "plan step_limit.actual_steps ({}) does not match steps.len() ({})",
                reported_actual_steps, actual_steps
            ),
            Self::RemainingBudgetExceeded {
                new_steps,
                total_steps_executed,
                max_steps,
                remaining_budget,
            } => write!(
                f,
                "replan tail ({} steps) exceeds remaining step budget {} ({}/{} executed)",
                new_steps, remaining_budget, total_steps_executed, max_steps
            ),
            Self::DuplicateStepIndex { step_index } => {
                write!(f, "duplicate step_index {} in TaskPlan", step_index)
            }
            Self::NonMonotonicStepIndices { previous, current } => write!(
                f,
                "step indices must be strictly ascending: {} followed by {}",
                previous, current
            ),
            Self::OverwritesTerminalStep { step_indices } => write!(
                f,
                "replan cannot overwrite already-terminal steps: {:?}",
                step_indices
            ),
            Self::StepIndexNotAfterTerminalPrefix {
                step_index,
                last_terminal_step_index,
            } => write!(
                f,
                "replan step_index {} must be greater than last terminal step_index {}",
                step_index, last_terminal_step_index
            ),
            Self::NoActivePlan => write!(f, "no TaskPlan is currently bound to this run"),
            Self::RunState(err) => write!(f, "{}", err),
        }
    }
}

impl std::error::Error for PlanBindingError {}

/// Maps Phase 4 `PlanStepStatus` to canonical Phase 7 `CommandState`.
///
/// Returns `None` for `PlanStepStatus::Stopped` because Phase 4 collapses budget,
/// timeout, approval-wait, policy-block, and cancel stops into `Stopped`, whereas
/// Phase 7 tracks those distinctly on `AgentRun.terminal_reason` / `CommandState`.
pub const fn map_plan_step_status_to_command_state(status: PlanStepStatus) -> Option<CommandState> {
    match status {
        PlanStepStatus::Pending => Some(CommandState::Pending),
        PlanStepStatus::Running => Some(CommandState::Running),
        PlanStepStatus::Completed => Some(CommandState::Completed),
        PlanStepStatus::Failed => Some(CommandState::Failed),
        PlanStepStatus::Stopped => None,
    }
}

/// Maps canonical Phase 7 `CommandState` back to Phase 4 `PlanStepStatus` (informational only).
///
/// Returns `None` for `Interrupted` and `Unknown` so they are never rounded into
/// `Completed` or `Failed`.
pub const fn map_command_state_to_plan_step_status(state: CommandState) -> Option<PlanStepStatus> {
    match state {
        CommandState::Pending => Some(PlanStepStatus::Pending),
        CommandState::Running => Some(PlanStepStatus::Running),
        CommandState::Completed => Some(PlanStepStatus::Completed),
        CommandState::Failed => Some(PlanStepStatus::Failed),
        CommandState::Interrupted | CommandState::Unknown => None,
    }
}

/// Returns ascending step indices whose gate requires `AgentReview` approval (Step 7.3 input).
pub fn approval_required_step_indices(plan: &TaskPlan) -> Vec<u32> {
    let mut indices: Vec<u32> = plan
        .steps
        .iter()
        .filter(|s| s.gate == PlannedStepGate::RequiresApprovalNotExecuted)
        .map(|s| s.step_index)
        .collect();
    indices.sort_unstable();
    indices
}

/// Returns ascending step indices whose gate is `BlockedByPolicy` (`D-B4`).
pub fn blocked_step_indices(plan: &TaskPlan) -> Vec<u32> {
    let mut indices: Vec<u32> = plan
        .steps
        .iter()
        .filter(|s| s.gate == PlannedStepGate::BlockedByPolicy)
        .map(|s| s.step_index)
        .collect();
    indices.sort_unstable();
    indices
}

/// Derives the `Planning -> (Running | AwaitingApproval)` condition from `TaskPlan` gates.
///
/// Matches Phase 4 delegation semantics: `BlockedByPolicy` steps do NOT fail the plan
/// during `Planning`. Instead, preceding safe steps proceed and execution stops with
/// `RunTransitionReason::BlockedByPolicy` when `next_executable_step` reaches the blocked step.
///
/// `approval_step_indices` covers the entire plan (including any approval steps after a
/// blocked step), and `blocked_step_indices` is kept for inspection.
pub fn derive_planning_transition(plan: &TaskPlan) -> PlanApprovalRequirement {
    let approval_step_indices = approval_required_step_indices(plan);
    let blocked_indices = blocked_step_indices(plan);

    let next_transition = if !approval_step_indices.is_empty() {
        RunStopMapping {
            target_state: AgentRunState::AwaitingApproval,
            reason: RunTransitionReason::AwaitingApproval {
                step_indices: approval_step_indices.clone(),
            },
        }
    } else {
        RunStopMapping {
            target_state: AgentRunState::Running,
            reason: RunTransitionReason::AgentSafePlanReady,
        }
    };

    PlanApprovalRequirement {
        approval_step_indices,
        blocked_step_indices: blocked_indices,
        next_transition,
    }
}

/// Re-validates a `TaskPlan` before binding it to `run` (never trusts planner checks alone).
pub fn validate_plan_for_run(run: &AgentRun, plan: &TaskPlan) -> Result<(), PlanBindingError> {
    if run.state() != AgentRunState::Planning {
        return Err(PlanBindingError::RunNotPlanning {
            current: run.state(),
        });
    }
    if plan.revision != run.plan_revision() {
        return Err(PlanBindingError::RevisionMismatch {
            run_revision: run.plan_revision(),
            plan_revision: plan.revision,
        });
    }
    if plan.status != PlanStatus::Pending {
        return Err(PlanBindingError::InvalidPlanStatus {
            status: plan.status,
        });
    }
    if plan.steps.is_empty() {
        return Err(PlanBindingError::EmptyPlan);
    }

    let actual_steps = plan.steps.len();
    if plan.step_limit.actual_steps != actual_steps {
        return Err(PlanBindingError::StepLimitMetadataMismatch {
            reported_actual_steps: plan.step_limit.actual_steps,
            actual_steps,
        });
    }
    if plan.step_limit.exceeded
        || plan.step_limit.max_steps == 0
        || plan.step_limit.max_steps > MAX_CONFIGURABLE_STEPS_PER_RUN
        || actual_steps > plan.step_limit.max_steps as usize
        || actual_steps > run.max_steps() as usize
    {
        let max_steps = plan.step_limit.max_steps.min(run.max_steps());
        return Err(PlanBindingError::StepLimitExceeded {
            actual_steps,
            max_steps,
            plan_limit_exceeded: plan.step_limit.exceeded,
        });
    }

    // Strict ascending & unique step indices
    let mut prev: Option<u32> = None;
    for step in &plan.steps {
        if let Some(p) = prev {
            if step.step_index == p {
                return Err(PlanBindingError::DuplicateStepIndex {
                    step_index: step.step_index,
                });
            }
            if step.step_index < p {
                return Err(PlanBindingError::NonMonotonicStepIndices {
                    previous: p,
                    current: step.step_index,
                });
            }
        }
        prev = Some(step.step_index);
    }

    // Cumulative remaining step budget (Step 7.1 `total_steps_executed` is canonical, never double-counted)
    let remaining_budget = run.max_steps().saturating_sub(run.total_steps_executed());
    if run.replans_used() > 0 && actual_steps > remaining_budget as usize {
        return Err(PlanBindingError::RemainingBudgetExceeded {
            new_steps: actual_steps,
            total_steps_executed: run.total_steps_executed(),
            max_steps: run.max_steps(),
            remaining_budget,
        });
    }

    // Terminal step immutability: replans may only supply a fresh tail after executed terminal steps.
    let overwritten_terminal: Vec<u32> = plan
        .steps
        .iter()
        .filter(|step| {
            run.step_states()
                .get(&step.step_index)
                .is_some_and(|s| s.is_terminal())
        })
        .map(|step| step.step_index)
        .collect();
    if !overwritten_terminal.is_empty() {
        return Err(PlanBindingError::OverwritesTerminalStep {
            step_indices: overwritten_terminal,
        });
    }

    if let Some(&last_terminal_step_index) = run
        .step_states()
        .iter()
        .filter(|(_, s)| s.is_terminal())
        .map(|(idx, _)| idx)
        .max()
    {
        if let Some(first_invalid) = plan
            .steps
            .iter()
            .find(|step| step.step_index <= last_terminal_step_index)
        {
            return Err(PlanBindingError::StepIndexNotAfterTerminalPrefix {
                step_index: first_invalid.step_index,
                last_terminal_step_index,
            });
        }
    }

    Ok(())
}

/// Expands `RequiresApprovalNotExecuted` steps containing multiple commands into sequential
/// single-command steps (preserving order and inheriting step metadata).
///
/// - Idempotent: plans with no multi-command approval-required step are returned unchanged.
/// - Non-target steps (`AllowedAgentSafe`, `NoCommandExecution`, `BlockedByPolicy`) are never split.
/// - Each expanded step derives its `gate` / `gate_note` from its single command via
///   `classify_step_gate` (so mixed Safe + Review steps emit an `AllowedAgentSafe` step
///   followed by a `RequiresApprovalNotExecuted` step).
/// - `step_index` is renumbered sequentially starting from the original first step's index
///   (keeping replan tails strictly after executed terminal steps).
/// - `step_limit.actual_steps` is updated to the expanded length while preserving
///   `step_limit.exceeded` / `step_limit.max_steps` (limit checks run on the pre-split plan).
pub fn expand_multi_command_approval_steps(mut plan: TaskPlan) -> TaskPlan {
    let needs_expansion = plan.steps.iter().any(|s| {
        s.gate == PlannedStepGate::RequiresApprovalNotExecuted && s.evaluated_commands.len() > 1
    });
    if !needs_expansion {
        return plan;
    }

    let start_index = plan.steps.first().map(|s| s.step_index).unwrap_or(1);
    let mut expanded = Vec::with_capacity(plan.steps.len());

    for step in plan.steps {
        if step.gate == PlannedStepGate::RequiresApprovalNotExecuted
            && step.evaluated_commands.len() > 1
        {
            for eval_cmd in step.evaluated_commands {
                let single_cmds = vec![eval_cmd];
                let (gate, gate_note) = classify_step_gate(&single_cmds);
                expanded.push(PlannedStep {
                    step_index: 0,
                    role: step.role,
                    objective: step.objective.clone(),
                    inputs: step.inputs.clone(),
                    expected_output: step.expected_output.clone(),
                    evaluated_commands: single_cmds,
                    gate,
                    status: step.status,
                    gate_note,
                });
            }
        } else {
            expanded.push(step);
        }
    }

    for (offset, step) in expanded.iter_mut().enumerate() {
        step.step_index = start_index.saturating_add(offset as u32);
    }
    plan.step_limit.actual_steps = expanded.len();
    plan.steps = expanded;
    plan
}

/// Manages immutable per-revision `TaskPlan`s bound to an `AgentRun`.
///
/// Intentionally derives `Serialize` without `Deserialize` (mirrors Step 7.1).
/// Never mutates `TaskPlan` or `PlanStepStatus`; reads execution progress strictly
/// from `AgentRun.step_states()`.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize)]
pub struct ManagedTaskPlan {
    active_plan: Option<TaskPlan>,
    archived_revisions: Vec<TaskPlan>,
}

impl ManagedTaskPlan {
    pub const fn new() -> Self {
        Self {
            active_plan: None,
            archived_revisions: Vec::new(),
        }
    }

    pub fn active_plan(&self) -> Option<&TaskPlan> {
        self.active_plan.as_ref()
    }

    pub fn archived_revisions(&self) -> &[TaskPlan] {
        &self.archived_revisions
    }

    /// Archives a non-adopted revision (such as a `Stopped` replan revision or a
    /// post-execution revision snapshot) immutably without modifying `active_plan`
    /// or making any of its steps executable.
    pub fn archive_revision(&mut self, plan: TaskPlan) {
        if !self
            .archived_revisions
            .iter()
            .any(|rev| rev.revision == plan.revision)
        {
            self.archived_revisions.push(plan);
        }
    }

    /// Looks up an immutable `PlannedStep` in the currently active plan.
    pub fn step(&self, step_index: u32) -> Option<&PlannedStep> {
        self.active_plan
            .as_ref()
            .and_then(|plan| plan.steps.iter().find(|s| s.step_index == step_index))
    }

    /// Adopts and binds an immutable `TaskPlan` for `run.plan_revision()`.
    ///
    /// - Initial adoption requires `run.state() == Planning`.
    /// - Subsequent revision adoption additionally requires having passed through
    ///   Step 7.1's `ReplanRequested` transition (strictly advancing `run.plan_revision()`),
    ///   archives the previous revision immutably, and never overwrites terminal step records.
    pub fn adopt_plan(&mut self, run: &AgentRun, plan: TaskPlan) -> Result<(), PlanBindingError> {
        validate_plan_for_run(run, &plan)?;
        let plan = expand_multi_command_approval_steps(plan);

        if let Some(current) = &self.active_plan {
            if plan.revision <= current.revision {
                return Err(PlanBindingError::RevisionAlreadyBound {
                    revision: plan.revision,
                });
            }
        }
        if self
            .archived_revisions
            .iter()
            .any(|rev| rev.revision == plan.revision)
        {
            return Err(PlanBindingError::RevisionAlreadyBound {
                revision: plan.revision,
            });
        }

        if let Some(previous) = self.active_plan.replace(plan) {
            self.archived_revisions.push(previous);
        }
        Ok(())
    }

    /// Derives the approval/block requirement and transition target for the active plan.
    pub fn approval_requirement(&self) -> Result<PlanApprovalRequirement, PlanBindingError> {
        let plan = self
            .active_plan
            .as_ref()
            .ok_or(PlanBindingError::NoActivePlan)?;
        Ok(derive_planning_transition(plan))
    }

    /// Applies the derived `Planning -> (Running | AwaitingApproval)` transition
    /// to `run` via Step 7.1's state machine.
    pub fn apply_planning_transition(
        &self,
        run: &mut AgentRun,
        at_ms: i64,
    ) -> Result<RunTransitionRecord, PlanBindingError> {
        let requirement = self.approval_requirement()?;
        let mapping = requirement.next_transition;
        Ok(run.transition(mapping.target_state, mapping.reason, at_ms)?)
    }

    /// Resolves the next executable step under strict linear sequential dependency.
    ///
    /// Preceding steps (including terminal steps from prior revisions) must all be
    /// `CommandState::Completed`. On any `Failed`, `Interrupted`, or `Unknown` step,
    /// execution halts and trailing steps remain `Pending`.
    pub fn next_executable_step(
        &self,
        run: &AgentRun,
    ) -> Result<NextStepResolution, PlanBindingError> {
        let plan = self
            .active_plan
            .as_ref()
            .ok_or(PlanBindingError::NoActivePlan)?;

        // Check prior/archived terminal steps first so failure from an earlier prefix also blocks.
        if let Some((&blocking_step_index, &blocking_state)) = run
            .step_states()
            .iter()
            .find(|(_, &s)| s.is_terminal() && s != CommandState::Completed)
        {
            let next_pending_step_index = plan.steps.iter().map(|s| s.step_index).find(|&idx| {
                idx > blocking_step_index
                    && matches!(
                        run.step_states().get(&idx),
                        None | Some(CommandState::Pending)
                    )
            });
            return Ok(NextStepResolution::BlockedByPriorFailure {
                blocking_step_index,
                blocking_state,
                next_pending_step_index,
            });
        }

        for (pos, step) in plan.steps.iter().enumerate() {
            match run.step_states().get(&step.step_index).copied() {
                Some(CommandState::Completed) => continue,
                Some(CommandState::Running) => {
                    return Ok(NextStepResolution::StepAlreadyRunning {
                        step_index: step.step_index,
                    });
                }
                Some(
                    blocking_state @ (CommandState::Failed
                    | CommandState::Interrupted
                    | CommandState::Unknown),
                ) => {
                    let next_pending_step_index =
                        plan.steps.get(pos + 1).map(|next| next.step_index);
                    return Ok(NextStepResolution::BlockedByPriorFailure {
                        blocking_step_index: step.step_index,
                        blocking_state,
                        next_pending_step_index,
                    });
                }
                None | Some(CommandState::Pending) => {
                    return Ok(match step.gate {
                        PlannedStepGate::BlockedByPolicy => NextStepResolution::BlockedByPolicy {
                            step_index: step.step_index,
                            reason: step.gate_note.clone().unwrap_or_else(|| {
                                format!("step {} is blocked by AgentBlock policy", step.step_index)
                            }),
                        },
                        PlannedStepGate::RequiresApprovalNotExecuted => {
                            NextStepResolution::RequiresApproval {
                                step_index: step.step_index,
                            }
                        }
                        PlannedStepGate::AllowedAgentSafe | PlannedStepGate::NoCommandExecution => {
                            NextStepResolution::Ready {
                                step_index: step.step_index,
                                gate: step.gate,
                            }
                        }
                    });
                }
            }
        }

        Ok(NextStepResolution::AllStepsCompleted)
    }

    /// Lists step indices in the active plan that have not started yet (`None` or `Pending`).
    pub fn remaining_pending_steps(&self, run: &AgentRun) -> Result<Vec<u32>, PlanBindingError> {
        let plan = self
            .active_plan
            .as_ref()
            .ok_or(PlanBindingError::NoActivePlan)?;
        Ok(plan
            .steps
            .iter()
            .filter(|s| {
                matches!(
                    run.step_states().get(&s.step_index),
                    None | Some(CommandState::Pending)
                )
            })
            .map(|s| s.step_index)
            .collect())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::agent::task_planner::StepLimitCheck;
    use crate::agent::types::SubagentRole;

    fn make_step(step_index: u32, gate: PlannedStepGate, gate_note: Option<&str>) -> PlannedStep {
        PlannedStep {
            step_index,
            role: SubagentRole::Investigation,
            objective: format!("step {}", step_index),
            inputs: Vec::new(),
            expected_output: "ok".to_string(),
            evaluated_commands: Vec::new(),
            gate,
            status: PlanStepStatus::Pending,
            gate_note: gate_note.map(str::to_string),
        }
    }

    fn make_plan(revision: u32, steps: Vec<PlannedStep>, max_steps: u32) -> TaskPlan {
        let actual_steps = steps.len();
        TaskPlan {
            revision,
            goal_summary: format!("plan rev {}", revision),
            status: PlanStatus::Pending,
            stop_reason: None,
            step_limit: StepLimitCheck {
                max_steps,
                actual_steps,
                exceeded: actual_steps > max_steps as usize,
            },
            steps,
        }
    }

    fn planning_run(run_id: &str) -> AgentRun {
        let mut run = AgentRun::new_default(run_id, "sess-1").unwrap();
        run.transition(
            AgentRunState::Planning,
            RunTransitionReason::PlanningStarted,
            1,
        )
        .unwrap();
        run
    }

    #[test]
    fn adoption_rejects_non_planning_revision_mismatch_empty_and_over_limit() {
        // Non-Planning state rejected
        let created = AgentRun::new_default("run-1", "sess-1").unwrap();
        let plan = make_plan(
            1,
            vec![make_step(1, PlannedStepGate::AllowedAgentSafe, None)],
            20,
        );
        let mut mgr = ManagedTaskPlan::new();
        assert_eq!(
            mgr.adopt_plan(&created, plan.clone()).unwrap_err(),
            PlanBindingError::RunNotPlanning {
                current: AgentRunState::Created,
            }
        );

        let run = planning_run("run-1");

        // Revision mismatch rejected
        let wrong_rev = make_plan(
            2,
            vec![make_step(1, PlannedStepGate::AllowedAgentSafe, None)],
            20,
        );
        assert_eq!(
            mgr.adopt_plan(&run, wrong_rev).unwrap_err(),
            PlanBindingError::RevisionMismatch {
                run_revision: 1,
                plan_revision: 2,
            }
        );

        // Non-Pending status rejected
        let mut running_plan = plan.clone();
        running_plan.status = PlanStatus::Running;
        assert_eq!(
            mgr.adopt_plan(&run, running_plan).unwrap_err(),
            PlanBindingError::InvalidPlanStatus {
                status: PlanStatus::Running,
            }
        );

        // Empty plan rejected
        let empty = make_plan(1, Vec::new(), 20);
        assert_eq!(
            mgr.adopt_plan(&run, empty).unwrap_err(),
            PlanBindingError::EmptyPlan
        );

        // Step limit exceeded (21 > 20) rejected even if planner didn't set exceeded
        let mut too_many = make_plan(
            1,
            (1..=21)
                .map(|i| make_step(i, PlannedStepGate::AllowedAgentSafe, None))
                .collect(),
            20,
        );
        too_many.step_limit.exceeded = false;
        assert!(matches!(
            mgr.adopt_plan(&run, too_many),
            Err(PlanBindingError::StepLimitExceeded {
                actual_steps: 21,
                max_steps: 20,
                ..
            })
        ));

        // Tampered actual_steps metadata rejected
        let mut bad_meta = plan.clone();
        bad_meta.step_limit.actual_steps = 99;
        assert_eq!(
            mgr.adopt_plan(&run, bad_meta).unwrap_err(),
            PlanBindingError::StepLimitMetadataMismatch {
                reported_actual_steps: 99,
                actual_steps: 1,
            }
        );

        // Duplicate and non-monotonic step indices rejected
        let dup = make_plan(
            1,
            vec![
                make_step(1, PlannedStepGate::AllowedAgentSafe, None),
                make_step(1, PlannedStepGate::AllowedAgentSafe, None),
            ],
            20,
        );
        assert_eq!(
            mgr.adopt_plan(&run, dup).unwrap_err(),
            PlanBindingError::DuplicateStepIndex { step_index: 1 }
        );
        let unordered = make_plan(
            1,
            vec![
                make_step(2, PlannedStepGate::AllowedAgentSafe, None),
                make_step(1, PlannedStepGate::AllowedAgentSafe, None),
            ],
            20,
        );
        assert_eq!(
            mgr.adopt_plan(&run, unordered).unwrap_err(),
            PlanBindingError::NonMonotonicStepIndices {
                previous: 2,
                current: 1,
            }
        );

        // Same revision cannot be rebound once adopted
        mgr.adopt_plan(&run, plan.clone()).unwrap();
        assert_eq!(
            mgr.adopt_plan(&run, plan).unwrap_err(),
            PlanBindingError::RevisionAlreadyBound { revision: 1 }
        );
    }

    #[test]
    fn sequential_dependency_failure_propagation_and_blocked_policy() {
        let mut run = planning_run("run-seq");
        let plan = make_plan(
            1,
            vec![
                make_step(1, PlannedStepGate::AllowedAgentSafe, None),
                make_step(2, PlannedStepGate::NoCommandExecution, None),
                make_step(3, PlannedStepGate::AllowedAgentSafe, None),
            ],
            20,
        );
        let mut mgr = ManagedTaskPlan::new();
        mgr.adopt_plan(&run, plan).unwrap();
        mgr.apply_planning_transition(&mut run, 2).unwrap();
        assert_eq!(run.state(), AgentRunState::Running);

        // Step 1 must run before step 2 or 3
        assert_eq!(
            mgr.next_executable_step(&run).unwrap(),
            NextStepResolution::Ready {
                step_index: 1,
                gate: PlannedStepGate::AllowedAgentSafe,
            }
        );

        run.record_step_state(1, CommandState::Running).unwrap();
        assert_eq!(
            mgr.next_executable_step(&run).unwrap(),
            NextStepResolution::StepAlreadyRunning { step_index: 1 }
        );

        // Step 1 completes -> step 2 unlocks
        run.record_step_state(1, CommandState::Completed).unwrap();
        assert_eq!(
            mgr.next_executable_step(&run).unwrap(),
            NextStepResolution::Ready {
                step_index: 2,
                gate: PlannedStepGate::NoCommandExecution,
            }
        );

        // Step 2 fails -> step 3 stays Pending and is never runnable
        run.record_step_state(2, CommandState::Failed).unwrap();
        assert_eq!(
            mgr.next_executable_step(&run).unwrap(),
            NextStepResolution::BlockedByPriorFailure {
                blocking_step_index: 2,
                blocking_state: CommandState::Failed,
                next_pending_step_index: Some(3),
            }
        );
        assert_eq!(mgr.remaining_pending_steps(&run).unwrap(), vec![3]);
        // PlanStepStatus was never mutated by Phase 7 runtime
        assert_eq!(mgr.step(1).unwrap().status, PlanStepStatus::Pending);
        assert_eq!(mgr.step(2).unwrap().status, PlanStepStatus::Pending);
        assert_eq!(mgr.step(3).unwrap().status, PlanStepStatus::Pending);

        // BlockedByPolicy stops on arrival (not fail-fast during Planning, matching Phase 4 semantics)
        let mut run_blk = planning_run("run-blk");
        let blk_plan = make_plan(
            1,
            vec![
                make_step(1, PlannedStepGate::AllowedAgentSafe, None),
                make_step(2, PlannedStepGate::BlockedByPolicy, Some("rm -rf /")),
                make_step(3, PlannedStepGate::AllowedAgentSafe, None),
            ],
            20,
        );
        let mut mgr_blk = ManagedTaskPlan::new();
        mgr_blk.adopt_plan(&run_blk, blk_plan).unwrap();

        // Planning transition proceeds to Running when no approval steps exist
        let req = mgr_blk.approval_requirement().unwrap();
        assert!(req.approval_step_indices.is_empty());
        assert_eq!(req.blocked_step_indices, vec![2]);
        assert_eq!(req.next_transition.target_state, AgentRunState::Running);
        assert_eq!(
            req.next_transition.reason,
            RunTransitionReason::AgentSafePlanReady
        );
        mgr_blk.apply_planning_transition(&mut run_blk, 2).unwrap();
        assert_eq!(run_blk.state(), AgentRunState::Running);

        // Preceding safe step 1 is executable
        assert_eq!(
            mgr_blk.next_executable_step(&run_blk).unwrap(),
            NextStepResolution::Ready {
                step_index: 1,
                gate: PlannedStepGate::AllowedAgentSafe,
            }
        );

        // Completing step 1 reaches step 2 -> BlockedByPolicy stops execution and transitions Run to Failed
        run_blk
            .record_step_state(1, CommandState::Completed)
            .unwrap();
        let res = mgr_blk.next_executable_step(&run_blk).unwrap();
        assert_eq!(
            res,
            NextStepResolution::BlockedByPolicy {
                step_index: 2,
                reason: "rm -rf /".to_string(),
            }
        );
        let fail_reason = res.into_blocked_run_reason().unwrap();
        assert_eq!(
            fail_reason,
            RunTransitionReason::BlockedByPolicy {
                step_index: 2,
                detail: "rm -rf /".to_string(),
            }
        );
        run_blk
            .transition(AgentRunState::Failed, fail_reason, 3)
            .unwrap();
        assert_eq!(run_blk.state(), AgentRunState::Failed);
        assert_eq!(
            mgr_blk.remaining_pending_steps(&run_blk).unwrap(),
            vec![2, 3]
        );
    }

    #[test]
    fn blocked_by_policy_with_trailing_approval_still_derives_awaiting_approval() {
        let mut run = planning_run("run-blk-approval");
        let plan = make_plan(
            1,
            vec![
                make_step(1, PlannedStepGate::AllowedAgentSafe, None),
                make_step(
                    2,
                    PlannedStepGate::BlockedByPolicy,
                    Some("mkfs.ext4 /dev/sda1"),
                ),
                make_step(3, PlannedStepGate::RequiresApprovalNotExecuted, None),
            ],
            20,
        );
        let mut mgr = ManagedTaskPlan::new();
        mgr.adopt_plan(&run, plan).unwrap();

        // Approval derivation covers the whole plan (including steps after BlockedByPolicy)
        let req = mgr.approval_requirement().unwrap();
        assert_eq!(req.approval_step_indices, vec![3]);
        assert_eq!(req.blocked_step_indices, vec![2]);
        assert_eq!(
            req.next_transition,
            RunStopMapping {
                target_state: AgentRunState::AwaitingApproval,
                reason: RunTransitionReason::AwaitingApproval {
                    step_indices: vec![3],
                },
            }
        );
        mgr.apply_planning_transition(&mut run, 2).unwrap();
        assert_eq!(run.state(), AgentRunState::AwaitingApproval);

        // Preceding safe step 1 is executable; reaching step 2 blocks with BlockedByPolicy reason
        assert_eq!(
            mgr.next_executable_step(&run).unwrap(),
            NextStepResolution::Ready {
                step_index: 1,
                gate: PlannedStepGate::AllowedAgentSafe,
            }
        );
        run.record_step_state(1, CommandState::Completed).unwrap();
        let res = mgr.next_executable_step(&run).unwrap();
        assert_eq!(
            res,
            NextStepResolution::BlockedByPolicy {
                step_index: 2,
                reason: "mkfs.ext4 /dev/sda1".to_string(),
            }
        );
        let fail_reason = res.into_blocked_run_reason().unwrap();
        run.transition(AgentRunState::Failed, fail_reason, 3)
            .unwrap();
        assert_eq!(run.state(), AgentRunState::Failed);
    }

    #[test]
    fn approval_step_derivation_drives_planning_transition() {
        // Safe-only -> Running
        let mut safe_run = planning_run("run-safe");
        let safe_plan = make_plan(
            1,
            vec![make_step(1, PlannedStepGate::AllowedAgentSafe, None)],
            20,
        );
        let mut safe_mgr = ManagedTaskPlan::new();
        safe_mgr.adopt_plan(&safe_run, safe_plan).unwrap();
        let safe_req = safe_mgr.approval_requirement().unwrap();
        assert!(safe_req.approval_step_indices.is_empty());
        assert_eq!(
            safe_req.next_transition.target_state,
            AgentRunState::Running
        );
        safe_mgr
            .apply_planning_transition(&mut safe_run, 2)
            .unwrap();
        assert_eq!(safe_run.state(), AgentRunState::Running);

        // With AgentReview steps -> AwaitingApproval { step_indices: [2, 4] }
        let mut rev_run = planning_run("run-rev");
        let rev_plan = make_plan(
            1,
            vec![
                make_step(1, PlannedStepGate::AllowedAgentSafe, None),
                make_step(2, PlannedStepGate::RequiresApprovalNotExecuted, None),
                make_step(3, PlannedStepGate::NoCommandExecution, None),
                make_step(4, PlannedStepGate::RequiresApprovalNotExecuted, None),
            ],
            20,
        );
        let mut rev_mgr = ManagedTaskPlan::new();
        rev_mgr.adopt_plan(&rev_run, rev_plan).unwrap();
        let rev_req = rev_mgr.approval_requirement().unwrap();
        assert_eq!(rev_req.approval_step_indices, vec![2, 4]);
        assert_eq!(
            rev_req.next_transition,
            RunStopMapping {
                target_state: AgentRunState::AwaitingApproval,
                reason: RunTransitionReason::AwaitingApproval {
                    step_indices: vec![2, 4],
                },
            }
        );
        rev_mgr.apply_planning_transition(&mut rev_run, 2).unwrap();
        assert_eq!(rev_run.state(), AgentRunState::AwaitingApproval);

        // Step 1 executes before step 2 yields RequiresApproval
        assert_eq!(
            rev_mgr.next_executable_step(&rev_run).unwrap(),
            NextStepResolution::Ready {
                step_index: 1,
                gate: PlannedStepGate::AllowedAgentSafe,
            }
        );
        rev_run
            .record_step_state(1, CommandState::Completed)
            .unwrap();
        assert_eq!(
            rev_mgr.next_executable_step(&rev_run).unwrap(),
            NextStepResolution::RequiresApproval { step_index: 2 }
        );
    }

    #[test]
    fn replan_replaces_unexecuted_tail_preserves_terminal_steps_and_budget() {
        let mut run = AgentRun::try_new("run-rp", "sess-1", 4, 2).unwrap();
        run.transition(
            AgentRunState::Planning,
            RunTransitionReason::PlanningStarted,
            1,
        )
        .unwrap();

        let rev1 = make_plan(
            1,
            vec![
                make_step(1, PlannedStepGate::AllowedAgentSafe, None),
                make_step(2, PlannedStepGate::AllowedAgentSafe, None),
                make_step(3, PlannedStepGate::AllowedAgentSafe, None),
            ],
            4,
        );
        let mut mgr = ManagedTaskPlan::new();
        mgr.adopt_plan(&run, rev1.clone()).unwrap();
        mgr.apply_planning_transition(&mut run, 2).unwrap();

        // Execute step 1 and 2; step 3 remains Pending
        run.record_step_state(1, CommandState::Completed).unwrap();
        run.record_step_executed().unwrap();
        run.record_step_state(2, CommandState::Completed).unwrap();
        run.record_step_executed().unwrap();
        run.record_step_state(3, CommandState::Pending).unwrap();

        // Replan transition (Running -> Planning): cumulative budget preserved, terminal steps preserved
        run.transition(
            AgentRunState::Planning,
            RunTransitionReason::ReplanRequested {
                new_revision: 2,
                detail: "replace tail".to_string(),
            },
            3,
        )
        .unwrap();
        assert_eq!(run.total_steps_executed(), 2);
        assert_eq!(run.step_states().get(&1), Some(&CommandState::Completed));
        assert_eq!(run.step_states().get(&2), Some(&CommandState::Completed));
        // Old unexecuted Pending step 3 was cleared for replacement
        assert_eq!(run.step_states().get(&3), None);

        // Overwriting terminal step 2 is rejected
        let overwrite = make_plan(
            2,
            vec![make_step(2, PlannedStepGate::AllowedAgentSafe, None)],
            2,
        );
        assert_eq!(
            mgr.adopt_plan(&run, overwrite).unwrap_err(),
            PlanBindingError::OverwritesTerminalStep {
                step_indices: vec![2],
            }
        );

        // Exceeding remaining budget (2 executed of max 4 -> max 2 new steps) is rejected
        let too_long_tail = make_plan(
            2,
            vec![
                make_step(3, PlannedStepGate::AllowedAgentSafe, None),
                make_step(4, PlannedStepGate::AllowedAgentSafe, None),
                make_step(5, PlannedStepGate::AllowedAgentSafe, None),
            ],
            4,
        );
        assert_eq!(
            mgr.adopt_plan(&run, too_long_tail).unwrap_err(),
            PlanBindingError::RemainingBudgetExceeded {
                new_steps: 3,
                total_steps_executed: 2,
                max_steps: 4,
                remaining_budget: 2,
            }
        );

        // Valid tail-only replan succeeds; rev1 archived immutably
        let rev2 = make_plan(
            2,
            vec![
                make_step(3, PlannedStepGate::AllowedAgentSafe, None),
                make_step(4, PlannedStepGate::AllowedAgentSafe, None),
            ],
            2,
        );
        mgr.adopt_plan(&run, rev2).unwrap();
        assert_eq!(mgr.archived_revisions(), &[rev1]);
        assert_eq!(mgr.active_plan().unwrap().revision, 2);
        assert_eq!(run.step_states().get(&1), Some(&CommandState::Completed));
        assert_eq!(run.step_states().get(&2), Some(&CommandState::Completed));

        // Next executable step starts cleanly at tail step 3
        mgr.apply_planning_transition(&mut run, 4).unwrap();
        assert_eq!(
            mgr.next_executable_step(&run).unwrap(),
            NextStepResolution::Ready {
                step_index: 3,
                gate: PlannedStepGate::AllowedAgentSafe,
            }
        );
        run.record_step_state(3, CommandState::Completed).unwrap();
        run.record_step_executed().unwrap();
        run.record_step_state(4, CommandState::Completed).unwrap();
        run.record_step_executed().unwrap();
        assert_eq!(
            mgr.next_executable_step(&run).unwrap(),
            NextStepResolution::AllStepsCompleted
        );
        assert_eq!(run.total_steps_executed(), 4);
    }

    #[test]
    fn plan_step_status_and_command_state_mapping_preserves_unmapped_values() {
        assert_eq!(
            map_plan_step_status_to_command_state(PlanStepStatus::Pending),
            Some(CommandState::Pending)
        );
        assert_eq!(
            map_plan_step_status_to_command_state(PlanStepStatus::Running),
            Some(CommandState::Running)
        );
        assert_eq!(
            map_plan_step_status_to_command_state(PlanStepStatus::Completed),
            Some(CommandState::Completed)
        );
        assert_eq!(
            map_plan_step_status_to_command_state(PlanStepStatus::Failed),
            Some(CommandState::Failed)
        );
        assert_eq!(
            map_plan_step_status_to_command_state(PlanStepStatus::Stopped),
            None
        );

        assert_eq!(
            map_command_state_to_plan_step_status(CommandState::Interrupted),
            None
        );
        assert_eq!(
            map_command_state_to_plan_step_status(CommandState::Unknown),
            None
        );
    }

    #[test]
    fn expand_multi_command_approval_steps_is_idempotent_and_preserves_non_targets_and_pre_split_limit(
    ) {
        use crate::agent::types::evaluate_phase4_command_gate;

        let safe_a = evaluate_phase4_command_gate("pwd", None);
        let safe_b = evaluate_phase4_command_gate("ls", None);
        let review_a = evaluate_phase4_command_gate("printf FIRST", None);
        let review_b = evaluate_phase4_command_gate("printf SECOND", None);

        // 1. Non-target multi-command step (AllowedAgentSafe) is NOT split
        let mut safe_multi = make_step(1, PlannedStepGate::AllowedAgentSafe, None);
        safe_multi.evaluated_commands = vec![safe_a.clone(), safe_b.clone()];
        let no_cmd = make_step(2, PlannedStepGate::NoCommandExecution, None);
        let mut blocked = make_step(3, PlannedStepGate::BlockedByPolicy, Some("blocked"));
        blocked.evaluated_commands = vec![
            evaluate_phase4_command_gate("rm -rf /", None),
            safe_a.clone(),
        ];

        // 2. Target multi-command approval step (mixed Safe + Review) IS split
        let mut mixed = make_step(
            4,
            PlannedStepGate::RequiresApprovalNotExecuted,
            Some("orig"),
        );
        mixed.evaluated_commands = vec![safe_a.clone(), review_a.clone(), review_b.clone()];
        let trailing = make_step(5, PlannedStepGate::NoCommandExecution, None);

        let plan = make_plan(1, vec![safe_multi, no_cmd, blocked, mixed, trailing], 20);
        let once = expand_multi_command_approval_steps(plan);
        assert_eq!(once.steps.len(), 7);
        assert_eq!(once.step_limit.actual_steps, 7);
        assert!(!once.step_limit.exceeded);
        let indices: Vec<u32> = once.steps.iter().map(|s| s.step_index).collect();
        assert_eq!(indices, vec![1, 2, 3, 4, 5, 6, 7]);
        // Non-targets untouched
        assert_eq!(once.steps[0].evaluated_commands.len(), 2);
        assert_eq!(once.steps[0].gate, PlannedStepGate::AllowedAgentSafe);
        assert_eq!(once.steps[2].evaluated_commands.len(), 2);
        assert_eq!(once.steps[2].gate, PlannedStepGate::BlockedByPolicy);
        // Mixed split in order with per-command gate derivation
        assert_eq!(once.steps[3].gate, PlannedStepGate::AllowedAgentSafe);
        assert_eq!(once.steps[3].evaluated_commands[0].raw_command, "pwd");
        assert_eq!(
            once.steps[4].gate,
            PlannedStepGate::RequiresApprovalNotExecuted
        );
        assert_eq!(
            once.steps[4].evaluated_commands[0].raw_command,
            "printf FIRST"
        );
        assert_eq!(
            once.steps[5].gate,
            PlannedStepGate::RequiresApprovalNotExecuted
        );
        assert_eq!(
            once.steps[5].evaluated_commands[0].raw_command,
            "printf SECOND"
        );
        // Idempotent
        let twice = expand_multi_command_approval_steps(once.clone());
        assert_eq!(twice, once);

        // 3. Pre-split step_limit = 20 with 1 expanded step (21 after split) adopts cleanly
        let mut steps_20: Vec<PlannedStep> = (1..=19)
            .map(|i| make_step(i, PlannedStepGate::NoCommandExecution, None))
            .collect();
        let mut step_20 = make_step(20, PlannedStepGate::RequiresApprovalNotExecuted, None);
        step_20.evaluated_commands = vec![review_a, review_b];
        steps_20.push(step_20);
        let plan_20 = make_plan(1, steps_20, 20);

        let mut run = AgentRun::new_default("run-expand-limit", "sess-1").unwrap();
        run.transition(
            AgentRunState::Planning,
            RunTransitionReason::PlanningStarted,
            1,
        )
        .unwrap();
        let mut mgr = ManagedTaskPlan::new();
        mgr.adopt_plan(&run, plan_20).unwrap();
        let active = mgr.active_plan().unwrap();
        assert_eq!(active.steps.len(), 21);
        assert_eq!(active.step_limit.actual_steps, 21);
        assert!(!active.step_limit.exceeded);
        assert_eq!(active.step_limit.max_steps, 20);
    }

    #[test]
    fn replan_adoption_expands_multi_command_approval_step_after_terminal_prefix() {
        use crate::agent::types::evaluate_phase4_command_gate;

        let mut run = AgentRun::new_default("run-expand-replan", "sess-1").unwrap();
        run.transition(
            AgentRunState::Planning,
            RunTransitionReason::PlanningStarted,
            1,
        )
        .unwrap();
        let mut mgr = ManagedTaskPlan::new();
        let rev1 = make_plan(
            1,
            vec![make_step(1, PlannedStepGate::AllowedAgentSafe, None)],
            20,
        );
        mgr.adopt_plan(&run, rev1).unwrap();
        mgr.apply_planning_transition(&mut run, 2).unwrap();
        run.record_step_state(1, CommandState::Completed).unwrap();
        run.record_step_executed().unwrap();
        run.transition(
            AgentRunState::Planning,
            RunTransitionReason::ReplanRequested {
                new_revision: 2,
                detail: "replan".to_string(),
            },
            3,
        )
        .unwrap();

        let mut tail_step = make_step(2, PlannedStepGate::RequiresApprovalNotExecuted, None);
        tail_step.evaluated_commands = vec![
            evaluate_phase4_command_gate("printf R1", None),
            evaluate_phase4_command_gate("printf R2", None),
        ];
        let rev2 = make_plan(2, vec![tail_step], 19);
        mgr.adopt_plan(&run, rev2).unwrap();

        let active = mgr.active_plan().unwrap();
        let indices: Vec<u32> = active.steps.iter().map(|s| s.step_index).collect();
        assert_eq!(indices, vec![2, 3]);
        assert_eq!(
            active.steps[0].evaluated_commands[0].raw_command,
            "printf R1"
        );
        assert_eq!(
            active.steps[1].evaluated_commands[0].raw_command,
            "printf R2"
        );
    }
}
