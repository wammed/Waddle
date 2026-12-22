//! Phase 7 Step 7.8: Subagent / Orchestrator Run Wiring.
//!
//! Assembles all Phase 7 runtime components around Phase 4's `run_delegation`:
//! - Step 7.1 `AgentRun` (state machine, transition reasons, cumulative budgets)
//! - Step 7.2 `ManagedTaskPlan` (adoption, sequential dependency, approval derivation, replan offset)
//! - Step 7.3 `ApprovalGate` (audit-connected submission, readiness, deny/timeout mapping)
//! - Step 7.4 `ProcessSupervisor` (single unified interactive-shell execution path)
//! - Step 7.5 `ExecutionContextRegistry` & `BoundAgentSafeExecutor` (`D-B3` binding guard)
//! - Step 7.6 Run/Session Lock (`PtyManager::lock_session_for_run` / `write_for_agent`)
//! - Step 7.7 `cancel_run` (no custom interrupt logic in wiring layer)
//!
//! Scope note (`D-P7-06`): this module wires delegation → execution → result collection
//! and is verified with scripted/mock `DelegationDriver`s against real `/bin/bash` PTYs.
//! Live LLM end-to-end checks and IPC/UI wiring remain in Phase 8 / post-Phase-7 device testing.

use crate::agent::approval_gate::{
    ApprovalGate, ApprovalGateError, ApprovalStepBinding, ApprovalSubmissionSpec,
};
use crate::agent::cancellation::{cancel_run, CancelRunError, CancelRunOutcome};
use crate::agent::delegation::{
    run_delegation, DelegationConfig, DelegationDriver, DelegationInput, DelegationResult,
};
use crate::agent::execution_context::{
    apply_result_with_shell_exit, is_unexpected_shell_exit, BoundAgentSafeExecutor,
    ExecutionContextError, ExecutionContextRegistry, HandoffOutcome,
};
use crate::agent::investigation::AgentSafeCommandExecutor;
use crate::agent::plan_manager::{ManagedTaskPlan, PlanBindingError};
use crate::agent::process_supervisor::{ProcessSupervisor, SupervisorError};
use crate::agent::run_state::{
    map_delegation_result, map_plan_stop_reason, AgentRun, AgentRunState, RunInconsistencyKind,
    RunStateError, RunTransitionReason,
};
use crate::agent::task_planner::{PlanStatus, PlanStopReason, PlannedStepGate, TaskPlan};
use crate::agent::types::AgentSafeCommand;
use crate::agent_review::approval::ApprovalRegistry;
use crate::agent_review::normalization::AgentNormalizationContext;
use crate::ai_backend::error::AiBackendError;
use crate::execution_adapter::{build_approved_command_request, ExecutionAdapter};
use crate::execution_types::{CommandResult, CommandState};
use crate::history_store::HistoryStore;
use crate::pty::{PtyManager, SessionLockError};
use futures_util::future::BoxFuture;
use parking_lot::Mutex;
use serde::Serialize;
use std::fmt;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

/// Strongly typed error returned by Step 7.8 run wiring operations.
#[derive(Debug)]
pub enum RunWiringError {
    PlanBinding(PlanBindingError),
    ApprovalGate(ApprovalGateError),
    ExecutionContext(ExecutionContextError),
    Supervisor(SupervisorError),
    Cancel(CancelRunError),
    RunState(RunStateError),
    SessionLock(SessionLockError),
    Delegation(AiBackendError),
}

impl From<PlanBindingError> for RunWiringError {
    fn from(value: PlanBindingError) -> Self {
        Self::PlanBinding(value)
    }
}
impl From<ApprovalGateError> for RunWiringError {
    fn from(value: ApprovalGateError) -> Self {
        Self::ApprovalGate(value)
    }
}
impl From<ExecutionContextError> for RunWiringError {
    fn from(value: ExecutionContextError) -> Self {
        Self::ExecutionContext(value)
    }
}
impl From<SupervisorError> for RunWiringError {
    fn from(value: SupervisorError) -> Self {
        Self::Supervisor(value)
    }
}
impl From<CancelRunError> for RunWiringError {
    fn from(value: CancelRunError) -> Self {
        Self::Cancel(value)
    }
}
impl From<RunStateError> for RunWiringError {
    fn from(value: RunStateError) -> Self {
        Self::RunState(value)
    }
}
impl From<SessionLockError> for RunWiringError {
    fn from(value: SessionLockError) -> Self {
        Self::SessionLock(value)
    }
}
impl From<AiBackendError> for RunWiringError {
    fn from(value: AiBackendError) -> Self {
        Self::Delegation(value)
    }
}

impl fmt::Display for RunWiringError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::PlanBinding(e) => write!(f, "{}", e),
            Self::ApprovalGate(e) => write!(f, "{}", e),
            Self::ExecutionContext(e) => write!(f, "{}", e),
            Self::Supervisor(e) => write!(f, "{}", e),
            Self::Cancel(e) => write!(f, "{}", e),
            Self::RunState(e) => write!(f, "{}", e),
            Self::SessionLock(e) => write!(f, "{}", e),
            Self::Delegation(e) => write!(f, "{}", e),
        }
    }
}

impl std::error::Error for RunWiringError {}

/// Outcome returned by `start_wired_run`.
///
/// Intentionally omits `Deserialize`.
#[derive(Debug, Clone, Serialize)]
#[serde(tag = "start_outcome", rename_all = "snake_case")]
pub enum RunStartOutcome {
    /// Plan contained `AgentReview` step(s); approvals were submitted and NO command ran.
    AwaitingApproval {
        run_id: String,
        session_id: String,
        bindings: Vec<ApprovalStepBinding>,
    },
    /// Pure `AgentSafe` / no-command plan ran to completion/failure/cancellation.
    Finished(RunExecutionOutcome),
}

/// Terminal outcome returned after a wired run finishes (or terminates via deny/timeout).
///
/// Intentionally omits `Deserialize`.
#[derive(Debug, Clone, Serialize)]
pub struct RunExecutionOutcome {
    pub run_id: String,
    pub session_id: String,
    pub final_state: AgentRunState,
    pub terminal_reason: Option<RunTransitionReason>,
    pub executed_results: Vec<(u32, CommandResult)>,
    pub lock_released: bool,
    pub had_execution_deferred: bool,
}

/// Bundled runtime handles required to drive a wired run.
pub struct RunRuntimeHandles<'a> {
    pub pty: Arc<PtyManager>,
    pub supervisor: Arc<ProcessSupervisor>,
    pub contexts: Arc<Mutex<ExecutionContextRegistry>>,
    pub plan_manager: &'a mut ManagedTaskPlan,
    pub approval_gate: &'a mut ApprovalGate,
    pub registry: &'a tokio::sync::Mutex<ApprovalRegistry>,
    pub history_store: &'a HistoryStore,
    pub norm_ctx: &'a AgentNormalizationContext<'a>,
}

/// `AgentSafeCommandExecutor` wrapper that enforces Step 7.5 binding via `BoundAgentSafeExecutor`,
/// captures every executed `CommandResult`, and returns `Err` on non-`Completed` command status
/// so Phase 4's `run_delegation` loop stops immediately without modifying `delegation.rs`.
struct RecordingBoundAgentSafeExecutor {
    inner: BoundAgentSafeExecutor,
    recorded: Arc<Mutex<Vec<(u32, CommandResult)>>>,
}

impl RecordingBoundAgentSafeExecutor {
    fn new(
        contexts: Arc<Mutex<ExecutionContextRegistry>>,
        supervisor: Arc<ProcessSupervisor>,
        pty: Arc<PtyManager>,
    ) -> Self {
        Self {
            inner: BoundAgentSafeExecutor::new(contexts, supervisor, pty),
            recorded: Arc::new(Mutex::new(Vec::new())),
        }
    }

    fn take_recorded(&self) -> Vec<(u32, CommandResult)> {
        std::mem::take(&mut *self.recorded.lock())
    }
}

impl AgentSafeCommandExecutor for RecordingBoundAgentSafeExecutor {
    fn execute_agent_safe<'a>(
        &'a self,
        command: &'a AgentSafeCommand,
        session_id: &'a str,
        run_id: &'a str,
        step_index: u32,
        cwd: Option<&'a str>,
    ) -> BoxFuture<'a, Result<CommandResult, String>> {
        Box::pin(async move {
            let cmd_res = self
                .inner
                .execute_agent_safe(command, session_id, run_id, step_index, cwd)
                .await?;
            let status = cmd_res.status;
            let exit_code = cmd_res.exit_code;
            self.recorded.lock().push((step_index, cmd_res.clone()));
            if status != CommandState::Completed {
                return Err(format!(
                    "step {} ended with {:?} (exit_code={:?})",
                    step_index, status, exit_code
                ));
            }
            Ok(cmd_res)
        })
    }
}

/// Offsets a replanned Phase 4 `TaskPlan` (1-based indices from `create_task_plan`) so its
/// `step_index` values continue strictly after `last_terminal_step_index` (Step 7.2 rule).
pub fn offset_replan_step_indices(mut plan: TaskPlan, last_terminal_step_index: u32) -> TaskPlan {
    for (idx, step) in plan.steps.iter_mut().enumerate() {
        step.step_index = last_terminal_step_index
            .saturating_add(1)
            .saturating_add(idx as u32);
    }
    plan
}

/// Starts a wired Agent run on an already-provisioned dedicated PTY session (`D-B3`).
///
/// - Adopts and validates the initial plan via Step 7.2 `ManagedTaskPlan`.
/// - Acquires the Step 7.6 session lock before execution OR approval wait.
/// - If the plan requires approval: submits requests via Step 7.3 `ApprovalGate` and returns
///   `RunStartOutcome::AwaitingApproval` without executing any command.
/// - Otherwise: injects `BoundAgentSafeExecutor` (wrapped to stop on non-`Completed` results)
///   into Phase 4's `run_delegation`, maps results through Step 7.1, and releases the lock
///   while keeping the shell alive for Step 7.9 handoff.
#[allow(clippy::too_many_arguments)]
pub async fn start_wired_run(
    run: &mut AgentRun,
    session_id: &str,
    driver: &dyn DelegationDriver,
    config: &DelegationConfig,
    delegation_input: DelegationInput,
    approval_specs: Vec<ApprovalSubmissionSpec>,
    handles: &mut RunRuntimeHandles<'_>,
    now_ms: i64,
) -> Result<RunStartOutcome, RunWiringError> {
    start_wired_run_with_cancel(
        run,
        session_id,
        driver,
        config,
        delegation_input,
        approval_specs,
        handles,
        now_ms,
        None,
    )
    .await
}

/// Formats a Phase 4 `PlanStopReason` into a concise, user-facing terminal message
/// without leaking internal invariant errors (such as `adopt_plan` status checks).
pub(crate) fn format_plan_stop_reason(stop_reason: Option<&PlanStopReason>) -> String {
    match stop_reason {
        Some(PlanStopReason::StepLimitExceeded {
            actual_steps,
            max_steps,
        }) => {
            format!("Plan stopped: step limit exceeded ({actual_steps} steps > max {max_steps}).")
        }
        Some(PlanStopReason::StepTimeout {
            step_index,
            timeout_secs,
        }) => format!("Plan stopped: step #{step_index} timed out after {timeout_secs}s."),
        Some(PlanStopReason::ApprovalRequired { step_index }) => {
            format!("Plan stopped: step #{step_index} requires approval.")
        }
        Some(PlanStopReason::BlockedByPolicy { step_index, reason }) => {
            format!("Plan stopped: step #{step_index} blocked by policy ({reason}).")
        }
        Some(PlanStopReason::ReplanLimitExceeded {
            replans,
            max_replans,
        }) => {
            format!("Plan stopped: replan limit exceeded ({replans} > max {max_replans}).")
        }
        Some(PlanStopReason::Failed { reason }) => format!("Plan stopped: {reason}"),
        Some(PlanStopReason::UserCancelled) => "Plan stopped: cancelled by user.".to_string(),
        None => "Run stopped without explicit stop reason".to_string(),
    }
}

fn map_stopped_plan(
    from: AgentRunState,
    stop_reason: Option<&PlanStopReason>,
) -> (AgentRunState, RunTransitionReason) {
    match stop_reason {
        Some(reason) => {
            let mapped = map_plan_stop_reason(reason);
            // Only emit transitions that are valid terminal transitions from `from`;
            // otherwise fall back to Failed(ExecutionError) matching result_aggregation's Stopped -> Failed.
            if mapped.target_state.is_terminal()
                && mapped.reason.is_valid_for(from, mapped.target_state)
            {
                (mapped.target_state, mapped.reason)
            } else {
                (
                    AgentRunState::Failed,
                    RunTransitionReason::ExecutionError {
                        detail: format_plan_stop_reason(Some(reason)),
                    },
                )
            }
        }
        None => (
            AgentRunState::Failed,
            RunTransitionReason::ExecutionError {
                detail: format_plan_stop_reason(None),
            },
        ),
    }
}

/// Variant of `start_wired_run` accepting an optional monotonic cancel token (`D-P8-02`).
///
/// When `cancel_requested` is `None`, behavior is identical to `start_wired_run`.
/// When `Some(flag)` is set by `agent_cancel_run`, an interrupted step (excluding §9.3
/// `OsExit`) converges to `Cancelled(UserCancelled)` instead of `Failed(StepFailed)`,
/// and execution skips any remaining steps while keeping the shell alive.
#[allow(clippy::too_many_arguments)]
pub async fn start_wired_run_with_cancel(
    run: &mut AgentRun,
    session_id: &str,
    driver: &dyn DelegationDriver,
    config: &DelegationConfig,
    delegation_input: DelegationInput,
    approval_specs: Vec<ApprovalSubmissionSpec>,
    handles: &mut RunRuntimeHandles<'_>,
    now_ms: i64,
    cancel_requested: Option<&AtomicBool>,
) -> Result<RunStartOutcome, RunWiringError> {
    // 1. Verify Run <-> dedicated execution context binding (Step 7.5).
    run.verify_session(session_id)?;
    handles
        .contexts
        .lock()
        .verify_execution_target(run.run_id(), session_id)?;

    // 2. Move Created -> Planning, terminate cleanly if planner returned a Stopped plan
    // (e.g. StepLimitExceeded without truncation), otherwise adopt and derive transition (Step 7.2).
    if run.state() == AgentRunState::Created {
        run.transition(
            AgentRunState::Planning,
            RunTransitionReason::PlanningStarted,
            now_ms,
        )?;
    }
    if delegation_input.initial_plan.status == PlanStatus::Stopped {
        let (target_state, reason) = map_stopped_plan(
            AgentRunState::Planning,
            delegation_input.initial_plan.stop_reason.as_ref(),
        );
        run.transition(target_state, reason, now_ms)?;
        return Ok(RunStartOutcome::Finished(RunExecutionOutcome {
            run_id: run.run_id().to_string(),
            session_id: session_id.to_string(),
            final_state: run.state(),
            terminal_reason: run.terminal_reason().cloned(),
            executed_results: Vec::new(),
            lock_released: true,
            had_execution_deferred: false,
        }));
    }
    handles
        .plan_manager
        .adopt_plan(run, delegation_input.initial_plan.clone())?;
    handles
        .plan_manager
        .apply_planning_transition(run, now_ms)?;

    // 3. Acquire exclusive Run/Session lock (Step 7.6) for both AwaitingApproval and Running.
    // Release the synchronous registry mutex before awaiting PTY lock acquisition.
    if !matches!(
        run.state(),
        AgentRunState::Running | AgentRunState::AwaitingApproval
    ) {
        return Err(RunWiringError::ExecutionContext(
            ExecutionContextError::RunNotLockable {
                run_id: run.run_id().to_string(),
                current: run.state(),
            },
        ));
    }
    handles
        .contexts
        .lock()
        .verify_execution_target(run.run_id(), session_id)?;
    handles
        .pty
        .lock_session_for_run(session_id, run.run_id())
        .await?;

    // 4. Branch on derived state.
    if run.state() == AgentRunState::AwaitingApproval {
        let submit_res = {
            let mut reg_guard = handles.registry.lock().await;
            handles.approval_gate.submit_required_approvals(
                run,
                handles.plan_manager,
                &mut reg_guard,
                handles.history_store,
                handles.norm_ctx,
                approval_specs,
                now_ms,
            )
        };
        match submit_res {
            Ok(bindings) => {
                return Ok(RunStartOutcome::AwaitingApproval {
                    run_id: run.run_id().to_string(),
                    session_id: session_id.to_string(),
                    bindings,
                });
            }
            Err(err) => {
                if let Some(blocked_reason) = err.clone().into_blocked_run_reason() {
                    if !run.state().is_terminal() {
                        let _ = run.transition(AgentRunState::Failed, blocked_reason, now_ms);
                    }
                    let _ = unlock_if_held(&handles.pty, session_id, run.run_id()).await;
                }
                return Err(RunWiringError::ApprovalGate(err));
            }
        }
    }

    // 5. Pure AgentSafe / no-command path: drive Phase 4 `run_delegation` with BoundAgentSafeExecutor.
    if cancel_requested.is_some_and(|flag| flag.load(Ordering::SeqCst)) {
        if !run.state().is_terminal() {
            run.transition(
                AgentRunState::Cancelled,
                RunTransitionReason::UserCancelled,
                now_ms,
            )?;
        }
        let lock_released = unlock_if_held(&handles.pty, session_id, run.run_id()).await?;
        return Ok(RunStartOutcome::Finished(RunExecutionOutcome {
            run_id: run.run_id().to_string(),
            session_id: session_id.to_string(),
            final_state: run.state(),
            terminal_reason: run.terminal_reason().cloned(),
            executed_results: Vec::new(),
            lock_released,
            had_execution_deferred: false,
        }));
    }

    let recorder = RecordingBoundAgentSafeExecutor::new(
        Arc::clone(&handles.contexts),
        Arc::clone(&handles.supervisor),
        Arc::clone(&handles.pty),
    );
    let mut input = delegation_input;
    input.run_id = run.run_id().to_string();
    input.session_id = session_id.to_string();

    let delegation_res = run_delegation(driver, Some(&recorder), config, input).await;
    let recorded = recorder.take_recorded();

    let outcome = match delegation_res {
        Ok(result) => {
            finalize_delegation_outcome(
                run,
                session_id,
                handles.plan_manager,
                &handles.pty,
                &result,
                recorded,
                now_ms,
                cancel_requested,
            )
            .await?
        }
        Err(ai_err) => {
            apply_recorded_results(run, &recorded, now_ms)?;
            if !run.state().is_terminal() {
                run.transition(
                    AgentRunState::Failed,
                    RunTransitionReason::ExecutionError {
                        detail: ai_err.to_string(),
                    },
                    now_ms,
                )?;
            }
            let lock_released = unlock_if_held(&handles.pty, session_id, run.run_id()).await?;
            RunExecutionOutcome {
                run_id: run.run_id().to_string(),
                session_id: session_id.to_string(),
                final_state: run.state(),
                terminal_reason: run.terminal_reason().cloned(),
                executed_results: recorded,
                lock_released,
                had_execution_deferred: false,
            }
        }
    };

    Ok(RunStartOutcome::Finished(outcome))
}

/// Resumes a run paused in `AwaitingApproval` after Phase 6 approval decisions.
///
/// - Checks readiness via Step 7.3 `apply_approval_outcome`:
///   - `Denied` → `Cancelled(ApprovalDenied)` (no command runs)
///   - `TimedOut` → `Failed(ApprovalExpired)` (no command runs)
///   - `Incomplete` / `NotReady` → returns error without mutating run or consuming tickets
/// - When all approvals are `ApprovedNotExecuted`: walks the active plan in strict
///   sequential order, executing `AgentSafe` steps through `run_delegation` +
///   `BoundAgentSafeExecutor` and `RequiresApprovalNotExecuted` steps through Step 7.4's
///   single-use ticket consumption path.
#[allow(clippy::too_many_arguments)]
pub async fn resume_wired_run_after_approvals(
    run: &mut AgentRun,
    session_id: &str,
    driver: &dyn DelegationDriver,
    config: &DelegationConfig,
    base_input: DelegationInput,
    handles: &mut RunRuntimeHandles<'_>,
    now_ms: i64,
) -> Result<RunExecutionOutcome, RunWiringError> {
    resume_wired_run_after_approvals_with_cancel(
        run, session_id, driver, config, base_input, handles, now_ms, None,
    )
    .await
}

/// Variant of `resume_wired_run_after_approvals` accepting an optional monotonic cancel token
/// (`D-P8-02`). Behavior is identical when `cancel_requested` is `None`.
#[allow(clippy::too_many_arguments)]
pub async fn resume_wired_run_after_approvals_with_cancel(
    run: &mut AgentRun,
    session_id: &str,
    driver: &dyn DelegationDriver,
    config: &DelegationConfig,
    base_input: DelegationInput,
    handles: &mut RunRuntimeHandles<'_>,
    now_ms: i64,
    cancel_requested: Option<&AtomicBool>,
) -> Result<RunExecutionOutcome, RunWiringError> {
    run.verify_session(session_id)?;
    handles
        .contexts
        .lock()
        .verify_execution_target(run.run_id(), session_id)?;

    // Sweep expired requests with timeout audit rows before evaluating Step 7.3 outcome
    // (never holds the registry lock across async execution or drives delegation on Denied/TimedOut/NotReady).
    let outcome_transition = {
        let mut reg_guard = handles.registry.lock().await;
        reg_guard
            .sweep_timeouts_with_audit(now_ms, Some(handles.history_store))
            .map_err(ApprovalGateError::from)?;
        handles.approval_gate.apply_approval_outcome(
            run,
            handles.plan_manager,
            &reg_guard,
            now_ms,
        )?
    };

    if run.state().is_terminal() {
        let lock_released = unlock_if_held(&handles.pty, session_id, run.run_id()).await?;
        return Ok(RunExecutionOutcome {
            run_id: run.run_id().to_string(),
            session_id: session_id.to_string(),
            final_state: outcome_transition.to,
            terminal_reason: run.terminal_reason().cloned(),
            executed_results: Vec::new(),
            lock_released,
            had_execution_deferred: false,
        });
    }

    let steps = handles
        .plan_manager
        .active_plan()
        .ok_or(PlanBindingError::NoActivePlan)?
        .steps
        .clone();
    let plan_revision = run.plan_revision();
    let mut executed_results: Vec<(u32, CommandResult)> = Vec::new();
    let mut had_deferred = false;

    for step in steps {
        if run.state().is_terminal() {
            break;
        }
        if cancel_requested.is_some_and(|flag| flag.load(Ordering::SeqCst)) {
            run.transition(
                AgentRunState::Cancelled,
                RunTransitionReason::UserCancelled,
                now_ms,
            )?;
            break;
        }
        match step.gate {
            PlannedStepGate::BlockedByPolicy => {
                let detail = step.gate_note.clone().unwrap_or_else(|| {
                    format!("step {} is blocked by AgentBlock policy", step.step_index)
                });
                run.transition(
                    AgentRunState::Failed,
                    RunTransitionReason::BlockedByPolicy {
                        step_index: step.step_index,
                        detail,
                    },
                    now_ms,
                )?;
                break;
            }
            PlannedStepGate::RequiresApprovalNotExecuted => {
                // Verify dedicated binding before awaiting (never hold parking_lot guard across .await).
                let binding_check = handles
                    .contexts
                    .lock()
                    .verify_execution_target(run.run_id(), run.session_id())
                    .map(|_| ());
                let cmd_res = match binding_check {
                    Ok(()) => match build_approved_command_request(
                        run,
                        handles.approval_gate,
                        handles.registry,
                        step.step_index,
                    )
                    .await
                    {
                        Ok(request) => handles
                            .supervisor
                            .execute_approved_step_request(
                                &handles.pty,
                                run,
                                handles.approval_gate,
                                handles.registry,
                                handles.history_store,
                                handles.norm_ctx,
                                step.step_index,
                                &request,
                                now_ms,
                            )
                            .await
                            .map_err(ExecutionContextError::from),
                        Err(err) => Err(ExecutionContextError::from(err)),
                    },
                    Err(err) => Err(err),
                };
                match cmd_res {
                    Ok(res) => {
                        let status = res.status;
                        executed_results.push((step.step_index, res.clone()));
                        if status != CommandState::Completed {
                            if !run.state().is_terminal() {
                                if cancel_requested.is_some_and(|flag| flag.load(Ordering::SeqCst))
                                    && status == CommandState::Interrupted
                                    && !is_unexpected_shell_exit(&res)
                                {
                                    run.transition(
                                        AgentRunState::Cancelled,
                                        RunTransitionReason::UserCancelled,
                                        now_ms,
                                    )?;
                                } else {
                                    run.transition(
                                        AgentRunState::Failed,
                                        RunTransitionReason::StepFailed {
                                            step_index: step.step_index,
                                            command_state: status,
                                            detail: format!(
                                                "approved step {} ended with {:?} (exit_code={:?})",
                                                step.step_index, status, res.exit_code
                                            ),
                                        },
                                        now_ms,
                                    )?;
                                }
                            }
                            break;
                        }
                    }
                    Err(err) => {
                        if !run.state().is_terminal() {
                            run.transition(
                                AgentRunState::Failed,
                                RunTransitionReason::ExecutionError {
                                    detail: err.to_string(),
                                },
                                now_ms,
                            )?;
                        }
                        break;
                    }
                }
            }
            PlannedStepGate::AllowedAgentSafe | PlannedStepGate::NoCommandExecution => {
                let recorder = RecordingBoundAgentSafeExecutor::new(
                    Arc::clone(&handles.contexts),
                    Arc::clone(&handles.supervisor),
                    Arc::clone(&handles.pty),
                );
                let mut single_plan = base_input.initial_plan.clone();
                single_plan.revision = plan_revision;
                single_plan.status = PlanStatus::Pending;
                single_plan.stop_reason = None;
                single_plan.step_limit.actual_steps = 1;
                single_plan.step_limit.exceeded = false;
                single_plan.steps = vec![step.clone()];

                let mut step_input = base_input.clone();
                step_input.run_id = run.run_id().to_string();
                step_input.session_id = session_id.to_string();
                step_input.initial_plan = single_plan;

                let del_res = run_delegation(driver, Some(&recorder), config, step_input).await;
                let step_recorded = recorder.take_recorded();
                apply_recorded_results(run, &step_recorded, now_ms)?;
                executed_results.extend(step_recorded.iter().cloned());

                if run.state().is_terminal() {
                    break;
                }
                match del_res {
                    Ok(res) => {
                        let deferred = res.step_records.iter().any(|r| r.execution_deferred);
                        if deferred {
                            had_deferred = true;
                            run.transition(
                                AgentRunState::Failed,
                                RunTransitionReason::InternalInconsistency {
                                    kind: RunInconsistencyKind::ExecutorNotInjected {
                                        step_indices: vec![step.step_index],
                                        deferred_command_count: 1,
                                    },
                                },
                                now_ms,
                            )?;
                            break;
                        }
                        if res.final_status != PlanStatus::Completed {
                            transition_from_failed_delegation(
                                run,
                                &res,
                                &step_recorded,
                                now_ms,
                                cancel_requested,
                            )?;
                            break;
                        }
                        // If no command was executed inside the step (e.g., NoCommandExecution),
                        // record step completion explicitly so Reviewing -> Completed invariants hold.
                        if !run.step_states().contains_key(&step.step_index) {
                            run.record_step_state(step.step_index, CommandState::Completed)?;
                            run.record_step_executed()?;
                        }
                    }
                    Err(err) => {
                        run.transition(
                            AgentRunState::Failed,
                            RunTransitionReason::ExecutionError {
                                detail: err.to_string(),
                            },
                            now_ms,
                        )?;
                        break;
                    }
                }
            }
        }
    }

    if !run.state().is_terminal() {
        run.transition(
            AgentRunState::Reviewing,
            RunTransitionReason::AllStepsFinished,
            now_ms,
        )?;
        let final_reason = run
            .derive_review_outcome()
            .unwrap_or(RunTransitionReason::NormalCompletion);
        let target = if matches!(final_reason, RunTransitionReason::NormalCompletion) {
            AgentRunState::Completed
        } else {
            AgentRunState::Failed
        };
        run.transition(target, final_reason, now_ms)?;
    }

    let lock_released = unlock_if_held(&handles.pty, session_id, run.run_id()).await?;
    Ok(RunExecutionOutcome {
        run_id: run.run_id().to_string(),
        session_id: session_id.to_string(),
        final_state: run.state(),
        terminal_reason: run.terminal_reason().cloned(),
        executed_results,
        lock_released,
        had_execution_deferred: had_deferred,
    })
}

/// Cancels a wired run by delegating strictly to Step 7.7 `cancel_run` (no custom interrupt logic).
pub async fn cancel_wired_run(
    run: &mut AgentRun,
    active_step_index: Option<u32>,
    supervisor: &ProcessSupervisor,
    contexts: &ExecutionContextRegistry,
    pty: &PtyManager,
    now_ms: i64,
) -> Result<CancelRunOutcome, RunWiringError> {
    Ok(cancel_run(run, active_step_index, supervisor, contexts, pty, now_ms).await?)
}

/// Explicit Step 7.9 handoff entry point (`D-B3`).
///
/// Kept separate from automatic run completion so Phase 8 UI can decide when to adopt the
/// released dedicated pane as a normal user pane.
pub async fn handoff_wired_run(
    run: &AgentRun,
    contexts: &mut ExecutionContextRegistry,
    pty: &PtyManager,
    now_ms: i64,
) -> Result<HandoffOutcome, RunWiringError> {
    Ok(contexts.handoff_for_run(pty, run, now_ms).await?)
}

#[allow(clippy::too_many_arguments)]
async fn finalize_delegation_outcome(
    run: &mut AgentRun,
    session_id: &str,
    plan_manager: &mut ManagedTaskPlan,
    pty: &PtyManager,
    result: &DelegationResult,
    recorded: Vec<(u32, CommandResult)>,
    now_ms: i64,
    cancel_requested: Option<&AtomicBool>,
) -> Result<RunExecutionOutcome, RunWiringError> {
    // Apply real CommandResult states first (including §9.3 shell exit -> Failed(ShellExitedUnexpectedly))
    // so rev-1 terminal results are recorded and last_terminal is accurate before syncing replan revisions.
    apply_recorded_results(run, &recorded, now_ms)?;

    // Sync any replan revisions returned by Phase 4 into ManagedTaskPlan with index offsetting.
    sync_replan_revisions(run, plan_manager, result, now_ms);

    let had_execution_deferred = result.step_records.iter().any(|r| r.execution_deferred);

    if !run.state().is_terminal() {
        if had_execution_deferred {
            let indices: Vec<u32> = result
                .step_records
                .iter()
                .filter(|r| r.execution_deferred)
                .map(|r| r.step_index)
                .collect();
            let count = indices.len();
            run.transition(
                AgentRunState::Failed,
                RunTransitionReason::InternalInconsistency {
                    kind: RunInconsistencyKind::ExecutorNotInjected {
                        step_indices: indices,
                        deferred_command_count: count,
                    },
                },
                now_ms,
            )?;
        } else if result.final_status == PlanStatus::Completed {
            // Ensure non-command steps completed cleanly in run.step_states.
            for rec in &result.step_records {
                if !run.step_states().contains_key(&rec.step_index)
                    && rec.step_status == crate::agent::task_planner::PlanStepStatus::Completed
                {
                    let _ = run.record_step_state(rec.step_index, CommandState::Completed);
                }
            }
            run.transition(
                AgentRunState::Reviewing,
                RunTransitionReason::AllStepsFinished,
                now_ms,
            )?;
            let review_reason = run
                .derive_review_outcome()
                .unwrap_or(RunTransitionReason::NormalCompletion);
            let target = if matches!(review_reason, RunTransitionReason::NormalCompletion) {
                AgentRunState::Completed
            } else {
                AgentRunState::Failed
            };
            run.transition(target, review_reason, now_ms)?;
        } else {
            transition_from_failed_delegation(run, result, &recorded, now_ms, cancel_requested)?;
        }
    }

    let lock_released = unlock_if_held(pty, session_id, run.run_id()).await?;
    Ok(RunExecutionOutcome {
        run_id: run.run_id().to_string(),
        session_id: session_id.to_string(),
        final_state: run.state(),
        terminal_reason: run.terminal_reason().cloned(),
        executed_results: recorded,
        lock_released,
        had_execution_deferred,
    })
}

fn sync_replan_revisions(
    run: &mut AgentRun,
    plan_manager: &mut ManagedTaskPlan,
    result: &DelegationResult,
    now_ms: i64,
) {
    if result.plan_revisions.len() <= 1 || run.state().is_terminal() {
        return;
    }
    for next_plan in result.plan_revisions.iter().skip(1) {
        if next_plan.revision <= run.plan_revision() {
            continue;
        }
        let last_terminal = run
            .step_states()
            .iter()
            .filter(|(_, s)| s.is_terminal())
            .map(|(&idx, _)| idx)
            .max()
            .unwrap_or(0);
        let offset_plan = offset_replan_step_indices(next_plan.clone(), last_terminal);
        let rev = offset_plan.revision;

        // Never overwrite a replan revision's status or stop_reason.
        if offset_plan.status == PlanStatus::Stopped {
            let stop_reason = offset_plan.stop_reason.clone();
            plan_manager.archive_revision(offset_plan);
            if !run.state().is_terminal() {
                let (target_state, reason) = map_stopped_plan(run.state(), stop_reason.as_ref());
                let _ = run.transition(target_state, reason, now_ms);
            }
            break;
        }

        if offset_plan.status != PlanStatus::Pending {
            // Preserve post-execution revision snapshots (e.g., Completed / Failed) immutably
            // without forcing them back to Pending or calling adopt_plan.
            plan_manager.archive_revision(offset_plan);
            continue;
        }

        if run
            .transition(
                AgentRunState::Planning,
                RunTransitionReason::ReplanRequested {
                    new_revision: rev,
                    detail: "phase 4 delegation replan".to_string(),
                },
                now_ms,
            )
            .is_ok()
        {
            match plan_manager.adopt_plan(run, offset_plan) {
                Ok(()) => {
                    if let Err(err) = plan_manager.apply_planning_transition(run, now_ms) {
                        let _ = run.transition(
                            AgentRunState::Failed,
                            RunTransitionReason::ExecutionError {
                                detail: format!(
                                    "replan revision {rev} planning transition failed: {err}"
                                ),
                            },
                            now_ms,
                        );
                        break;
                    }
                }
                Err(err) => {
                    let _ = run.transition(
                        AgentRunState::Failed,
                        RunTransitionReason::ExecutionError {
                            detail: format!("replan revision {rev} adoption failed: {err}"),
                        },
                        now_ms,
                    );
                    break;
                }
            }
        }
    }
}

fn apply_recorded_results(
    run: &mut AgentRun,
    recorded: &[(u32, CommandResult)],
    now_ms: i64,
) -> Result<(), RunStateError> {
    for (step_index, cmd_res) in recorded {
        if run.state().is_terminal() {
            break;
        }
        apply_result_with_shell_exit(run, *step_index, cmd_res, now_ms)?;
    }
    Ok(())
}

fn transition_from_failed_delegation(
    run: &mut AgentRun,
    result: &DelegationResult,
    recorded: &[(u32, CommandResult)],
    now_ms: i64,
    cancel_requested: Option<&AtomicBool>,
) -> Result<(), RunStateError> {
    if run.state().is_terminal() {
        return Ok(());
    }
    // Prefer exact captured CommandResult failure (e.g., Failed(1), Interrupted) over generic error.
    if let Some((step_index, cmd_res)) = recorded
        .iter()
        .find(|(_, r)| r.status != CommandState::Completed)
    {
        if is_unexpected_shell_exit(cmd_res) {
            return Ok(());
        }
        if cancel_requested.is_some_and(|flag| flag.load(Ordering::SeqCst))
            && cmd_res.status == CommandState::Interrupted
        {
            run.transition(
                AgentRunState::Cancelled,
                RunTransitionReason::UserCancelled,
                now_ms,
            )?;
            return Ok(());
        }
        run.transition(
            AgentRunState::Failed,
            RunTransitionReason::StepFailed {
                step_index: *step_index,
                command_state: cmd_res.status,
                detail: format!(
                    "step {} ended with {:?} (exit_code={:?})",
                    step_index, cmd_res.status, cmd_res.exit_code
                ),
            },
            now_ms,
        )?;
        return Ok(());
    }

    match map_delegation_result(result) {
        Some(mapped) if run.state().can_transition_to(mapped.target_state) => {
            if mapped.reason.is_valid_for(run.state(), mapped.target_state) {
                run.transition(mapped.target_state, mapped.reason, now_ms)?;
            } else {
                run.transition(
                    AgentRunState::Failed,
                    RunTransitionReason::ExecutionError {
                        detail: format!("unmappable delegation outcome: {:?}", result.final_status),
                    },
                    now_ms,
                )?;
            }
        }
        _ => {
            run.transition(
                AgentRunState::Failed,
                RunTransitionReason::ExecutionError {
                    detail: format!(
                        "delegation did not complete cleanly: status={:?}",
                        result.final_status
                    ),
                },
                now_ms,
            )?;
        }
    }
    Ok(())
}

async fn unlock_if_held(
    pty: &PtyManager,
    session_id: &str,
    run_id: &str,
) -> Result<bool, SessionLockError> {
    if let Ok(Some(holder)) = pty.session_lock_holder(session_id).await {
        if holder == run_id {
            pty.unlock_session_for_run(session_id, run_id).await?;
            return Ok(true);
        }
    }
    Ok(false)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::agent::analysis::AnalysisResult;
    use crate::agent::delegation::DelegationRunContext;
    use crate::agent::investigation::InvestigationResult;
    use crate::agent::request_analysis::{
        ExtractedRequestInfo, RequestAnalysisOutput, RequestAnalysisResult, RequestIntent,
        TaskComplexity,
    };
    use crate::agent::review::ReviewResult;
    use crate::agent::task_planner::{PlanStepStatus, PlannedStep, StepLimitCheck};
    use crate::agent::types::{
        evaluate_phase4_command_gate, ModelTarget, OrchestratorStage, SubagentInput,
        SubagentOutput, SubagentRole, SubagentStatus,
    };
    use crate::agent_review::approval::ApprovalState;
    use crate::ai_backend::budget::{allocate_token_budget, TokenBudget};
    use crate::ai_backend::capabilities::PipelineExecutionMode;
    use crate::ai_backend::types::{BackendCapabilities, ContextInfoSource, ModelContextInfo};
    use crate::ai_backend::{AiResult, BackendKind};
    use crate::pty::PtyCreateOptions;
    use crate::shell_integration::{ShellIntegrationManager, ShellIntegrationMode};
    use std::path::{Path, PathBuf};
    use std::sync::atomic::{AtomicU64, Ordering};
    use std::time::Duration;

    struct TempWorkspace(PathBuf);

    impl TempWorkspace {
        fn new(label: &str) -> Self {
            static COUNTER: AtomicU64 = AtomicU64::new(0);
            let id = COUNTER.fetch_add(1, Ordering::Relaxed);
            let dir = std::env::temp_dir().join(format!(
                "waddle_step7_8_{}_{}_{}",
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

        fn path(&self) -> &Path {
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

    struct ScriptedDriver {
        step_delay: Duration,
    }

    impl DelegationDriver for ScriptedDriver {
        fn run_investigation_step<'a>(
            &'a self,
            step: &'a PlannedStep,
            subagent_input: SubagentInput,
            ctx: &'a DelegationRunContext,
            safe_executor: Option<&'a dyn AgentSafeCommandExecutor>,
        ) -> BoxFuture<'a, AiResult<InvestigationResult>> {
            Box::pin(async move {
                if !self.step_delay.is_zero() {
                    tokio::time::sleep(self.step_delay).await;
                }
                let mut count = 0usize;
                if let Some(exec) = safe_executor {
                    let ws_path = ctx.workspace_root.as_deref().map(Path::new);
                    for cmd in step.agent_safe_commands_for_workspace(ws_path) {
                        exec.execute_agent_safe(
                            &cmd,
                            &ctx.session_id,
                            &ctx.run_id,
                            step.step_index,
                            ctx.cwd.as_deref(),
                        )
                        .await
                        .map_err(|e| AiBackendError::InvalidBackendResponse { reason: e })?;
                        count += 1;
                    }
                }
                Ok(InvestigationResult {
                    subagent_output: SubagentOutput {
                        delegation_id: subagent_input.delegation_id,
                        role: SubagentRole::Investigation,
                        status: SubagentStatus::Completed,
                        summary: format!("ran {} command(s)", count),
                        findings: Vec::new(),
                        evaluated_commands: step.evaluated_commands.clone(),
                        blocking_reason: None,
                    },
                    evidence: Vec::new(),
                    uncertainties: Vec::new(),
                    sufficient: true,
                    collected_artifacts: Vec::new(),
                    executed_agent_safe_count: count,
                    model_used: None,
                    execution_mode: None,
                    effective_capabilities: None,
                    budget_allocation: None,
                })
            })
        }

        fn run_analysis_step<'a>(
            &'a self,
            _step: &'a PlannedStep,
            _subagent_input: SubagentInput,
            _ctx: &'a DelegationRunContext,
        ) -> BoxFuture<'a, AiResult<AnalysisResult>> {
            Box::pin(async { unreachable!("not used in Step 7.8 tests") })
        }

        fn run_review_step<'a>(
            &'a self,
            _step: &'a PlannedStep,
            _subagent_input: SubagentInput,
            _current_plan: &'a TaskPlan,
            _ctx: &'a DelegationRunContext,
        ) -> BoxFuture<'a, AiResult<ReviewResult>> {
            Box::pin(async { unreachable!("not used in Step 7.8 tests") })
        }

        fn replan_task<'a>(
            &'a self,
            _replan_reason: &'a str,
            _next_revision: u32,
            _remaining_step_budget: u32,
            _ctx: &'a DelegationRunContext,
        ) -> BoxFuture<'a, AiResult<TaskPlan>> {
            Box::pin(async { unreachable!("not used in Step 7.8 tests") })
        }
    }

    fn sample_request_analysis() -> RequestAnalysisResult {
        let budget = TokenBudget::from_context_info(&ModelContextInfo {
            model: "qwen2.5-coder:7b".to_string(),
            context_length: Some(8192),
            max_output_tokens: Some(1024),
            source: ContextInfoSource::BackendApi,
        });
        RequestAnalysisResult {
            stage: OrchestratorStage::RequestAnalysis,
            model_used: ModelTarget::new(BackendKind::Ollama, "qwen2.5-coder:7b"),
            analysis: RequestAnalysisOutput {
                intent: RequestIntent::Investigate,
                complexity: TaskComplexity::MultiStep,
                summary: "step 7.8 mock".to_string(),
                extracted_entities: ExtractedRequestInfo {
                    target_paths: Vec::new(),
                    target_commands: Vec::new(),
                    search_queries: Vec::new(),
                    constraints: Vec::new(),
                    missing_information: Vec::new(),
                },
                recommended_subagents: vec![SubagentRole::Execution],
                requires_command_execution: true,
                can_proceed_to_planning: true,
            },
            evaluated_commands: Vec::new(),
            execution_mode: PipelineExecutionMode::Native,
            effective_capabilities: BackendCapabilities::default(),
            budget_allocation: allocate_token_budget(&budget, &[]),
        }
    }

    fn safe_exec_step(step_index: u32, cmd: &str, ws: &Path) -> PlannedStep {
        let eval = evaluate_phase4_command_gate(cmd, Some(ws));
        assert_eq!(
            eval.gate,
            crate::agent::types::Phase4ExecutionGate::AllowedAgentSafe,
            "expected '{}' to be AgentSafe, got {:?}",
            cmd,
            eval
        );
        PlannedStep {
            step_index,
            role: SubagentRole::Execution,
            objective: format!("exec {}", cmd),
            inputs: Vec::new(),
            expected_output: "ok".to_string(),
            evaluated_commands: vec![eval],
            gate: PlannedStepGate::AllowedAgentSafe,
            status: PlanStepStatus::Pending,
            gate_note: None,
        }
    }

    fn review_exec_step(step_index: u32, cmd: &str, ws: &Path) -> PlannedStep {
        let eval = evaluate_phase4_command_gate(cmd, Some(ws));
        PlannedStep {
            step_index,
            role: SubagentRole::Execution,
            objective: format!("approved exec {}", cmd),
            inputs: Vec::new(),
            expected_output: "ok".to_string(),
            evaluated_commands: vec![eval],
            gate: PlannedStepGate::RequiresApprovalNotExecuted,
            status: PlanStepStatus::Pending,
            gate_note: None,
        }
    }

    fn make_plan(steps: Vec<PlannedStep>) -> TaskPlan {
        let n = steps.len();
        TaskPlan {
            revision: 1,
            goal_summary: "wired plan".to_string(),
            status: PlanStatus::Pending,
            stop_reason: None,
            step_limit: StepLimitCheck {
                max_steps: 20,
                actual_steps: n,
                exceeded: false,
            },
            steps,
        }
    }

    fn make_delegation_input(
        run: &AgentRun,
        sid: &str,
        ws: &TempWorkspace,
        plan: TaskPlan,
    ) -> DelegationInput {
        DelegationInput {
            run_id: run.run_id().to_string(),
            session_id: sid.to_string(),
            pane_id: None,
            workspace_root: Some(ws.path_str()),
            cwd: Some(ws.path_str()),
            shell: Some("/bin/bash".to_string()),
            user_request: "step 7.8 test".to_string(),
            request_analysis: sample_request_analysis(),
            initial_plan: plan,
            history_context: None,
            initial_step_logs: Vec::new(),
            initial_step_summaries: Vec::new(),
        }
    }

    async fn setup_bash(
        ws: &TempWorkspace,
        run: &AgentRun,
    ) -> (
        Arc<PtyManager>,
        Arc<ProcessSupervisor>,
        Arc<Mutex<ExecutionContextRegistry>>,
        String,
    ) {
        let pty = Arc::new(PtyManager::new());
        let supervisor = Arc::new(ProcessSupervisor::with_timeouts(
            Duration::from_secs(10),
            Duration::from_secs(3),
        ));
        let mut contexts = ExecutionContextRegistry::new();
        let si_mgr = ShellIntegrationManager::with_base_dir(ws.path().join("si"));
        let ctx = contexts
            .provision_headless_with_shell_integration(
                &pty,
                run,
                PtyCreateOptions {
                    rows: 24,
                    cols: 80,
                    cwd: Some(ws.path_str()),
                    shell: Some("/bin/bash".to_string()),
                },
                &si_mgr,
                ShellIntegrationMode::Auto,
                100,
            )
            .await
            .unwrap();
        supervisor
            .wait_for_shell_prompt(&pty, &ctx.session_id, Duration::from_secs(5))
            .await
            .unwrap();
        (
            pty,
            supervisor,
            Arc::new(Mutex::new(contexts)),
            ctx.session_id,
        )
    }

    #[tokio::test]
    async fn wired_agent_safe_only_plan_executes_completes_and_unlocks() {
        let ws = TempWorkspace::new("safe_only");
        let init_run = AgentRun::new_default("run-78-safe", "init").unwrap();
        let (pty, supervisor, contexts, sid) = setup_bash(&ws, &init_run).await;
        let mut run = AgentRun::new_default("run-78-safe", &sid).unwrap();
        let mut plan_manager = ManagedTaskPlan::new();
        let mut approval_gate = ApprovalGate::new();
        let registry = tokio::sync::Mutex::new(ApprovalRegistry::new());
        let store = HistoryStore::open_in_memory().unwrap();
        let norm_ctx = AgentNormalizationContext::from_workspace_path_opt(Some(ws.path()), true);

        let plan = make_plan(vec![safe_exec_step(1, "pwd", ws.path())]);
        let input = make_delegation_input(&run, &sid, &ws, plan);
        let driver = ScriptedDriver {
            step_delay: Duration::ZERO,
        };
        let config = DelegationConfig::default();
        let mut handles = RunRuntimeHandles {
            pty: Arc::clone(&pty),
            supervisor,
            contexts: Arc::clone(&contexts),
            plan_manager: &mut plan_manager,
            approval_gate: &mut approval_gate,
            registry: &registry,
            history_store: &store,
            norm_ctx: &norm_ctx,
        };

        let start = start_wired_run(
            &mut run,
            &sid,
            &driver,
            &config,
            input,
            Vec::new(),
            &mut handles,
            200,
        )
        .await
        .unwrap();

        let RunStartOutcome::Finished(outcome) = start else {
            panic!("expected Finished outcome");
        };
        assert_eq!(outcome.final_state, AgentRunState::Completed);
        assert!(!outcome.had_execution_deferred);
        assert!(outcome.lock_released);
        assert_eq!(outcome.executed_results.len(), 1);
        assert_eq!(
            outcome.executed_results[0].1.status,
            CommandState::Completed
        );
        assert!(outcome.executed_results[0]
            .1
            .output_masked
            .contains(&ws.path_str()));
        assert_eq!(pty.session_lock_holder(&sid).await.unwrap(), None);
        assert!(contexts.lock().release_for_run(&run, 300).is_ok());

        let _ = pty.close(&sid).await;
    }

    #[tokio::test]
    async fn wired_mixed_plan_waits_for_approval_then_runs_in_order_and_consumes_once() {
        let ws = TempWorkspace::new("mixed_approval");
        let init_run = AgentRun::new_default("run-78-mix", "init").unwrap();
        let (pty, supervisor, contexts, sid) = setup_bash(&ws, &init_run).await;
        let mut run = AgentRun::new_default("run-78-mix", &sid).unwrap();
        let mut plan_manager = ManagedTaskPlan::new();
        let mut approval_gate = ApprovalGate::new();
        let registry = tokio::sync::Mutex::new(ApprovalRegistry::new());
        let store = HistoryStore::open_in_memory().unwrap();
        let norm_ctx = AgentNormalizationContext::from_workspace_path_opt(Some(ws.path()), true);

        let plan = make_plan(vec![
            safe_exec_step(1, "pwd", ws.path()),
            review_exec_step(2, "printf STEP2_OK", ws.path()),
        ]);
        let input = make_delegation_input(&run, &sid, &ws, plan);
        let driver = ScriptedDriver {
            step_delay: Duration::ZERO,
        };
        let config = DelegationConfig::default();
        let specs = vec![ApprovalSubmissionSpec {
            step_index: 2,
            approval_id: "apr-78-2".to_string(),
            pane_id: None,
            workspace_root: Some(ws.path_str()),
            cwd: ws.path_str(),
            raw_command: "printf STEP2_OK".to_string(),
            timeout_ms: Some(60_000),
        }];
        let mut handles = RunRuntimeHandles {
            pty: Arc::clone(&pty),
            supervisor,
            contexts: Arc::clone(&contexts),
            plan_manager: &mut plan_manager,
            approval_gate: &mut approval_gate,
            registry: &registry,
            history_store: &store,
            norm_ctx: &norm_ctx,
        };

        let start = start_wired_run(
            &mut run,
            &sid,
            &driver,
            &config,
            input.clone(),
            specs,
            &mut handles,
            200,
        )
        .await
        .unwrap();
        assert!(matches!(start, RunStartOutcome::AwaitingApproval { .. }));
        assert_eq!(run.state(), AgentRunState::AwaitingApproval);
        assert_eq!(
            handles.registry.lock().await.get("apr-78-2").unwrap().state,
            ApprovalState::Pending
        );

        // Approve and resume -> step 1 (AgentSafe) then step 2 (approved, consumed once) run in order.
        handles
            .registry
            .lock()
            .await
            .approve_single_step_display_with_audit("apr-78-2", 250, None, &norm_ctx, Some(&store))
            .unwrap();
        let outcome = resume_wired_run_after_approvals(
            &mut run,
            &sid,
            &driver,
            &config,
            input,
            &mut handles,
            300,
        )
        .await
        .unwrap();
        assert_eq!(outcome.final_state, AgentRunState::Completed);
        assert!(outcome.lock_released);
        assert_eq!(outcome.executed_results.len(), 2);
        assert_eq!(outcome.executed_results[0].0, 1);
        assert_eq!(outcome.executed_results[1].0, 2);
        assert!(outcome.executed_results[1]
            .1
            .output_masked
            .contains("STEP2_OK"));
        assert_eq!(
            registry.lock().await.get("apr-78-2").unwrap().state,
            ApprovalState::Consumed
        );

        let _ = pty.close(&sid).await;
    }

    #[tokio::test]
    async fn wired_denied_approval_cancels_without_executing() {
        let ws = TempWorkspace::new("denied");
        let init_run = AgentRun::new_default("run-78-deny", "init").unwrap();
        let (pty, supervisor, contexts, sid) = setup_bash(&ws, &init_run).await;
        let mut run = AgentRun::new_default("run-78-deny", &sid).unwrap();
        let mut plan_manager = ManagedTaskPlan::new();
        let mut approval_gate = ApprovalGate::new();
        let registry = tokio::sync::Mutex::new(ApprovalRegistry::new());
        let store = HistoryStore::open_in_memory().unwrap();
        let norm_ctx = AgentNormalizationContext::from_workspace_path_opt(Some(ws.path()), true);

        let plan = make_plan(vec![
            safe_exec_step(1, "pwd", ws.path()),
            review_exec_step(2, "printf SHOULD_NOT_RUN", ws.path()),
        ]);
        let input = make_delegation_input(&run, &sid, &ws, plan);
        let driver = ScriptedDriver {
            step_delay: Duration::ZERO,
        };
        let config = DelegationConfig::default();
        let specs = vec![ApprovalSubmissionSpec {
            step_index: 2,
            approval_id: "apr-78-deny".to_string(),
            pane_id: None,
            workspace_root: Some(ws.path_str()),
            cwd: ws.path_str(),
            raw_command: "printf SHOULD_NOT_RUN".to_string(),
            timeout_ms: Some(60_000),
        }];
        let mut handles = RunRuntimeHandles {
            pty: Arc::clone(&pty),
            supervisor,
            contexts: Arc::clone(&contexts),
            plan_manager: &mut plan_manager,
            approval_gate: &mut approval_gate,
            registry: &registry,
            history_store: &store,
            norm_ctx: &norm_ctx,
        };

        start_wired_run(
            &mut run,
            &sid,
            &driver,
            &config,
            input.clone(),
            specs,
            &mut handles,
            200,
        )
        .await
        .unwrap();
        handles
            .registry
            .lock()
            .await
            .deny_single_step("apr-78-deny", 250, Some("no".to_string()))
            .unwrap();

        let outcome = resume_wired_run_after_approvals(
            &mut run,
            &sid,
            &driver,
            &config,
            input,
            &mut handles,
            300,
        )
        .await
        .unwrap();
        assert_eq!(outcome.final_state, AgentRunState::Cancelled);
        assert!(outcome.executed_results.is_empty());
        assert!(outcome.lock_released);
        assert_eq!(
            outcome.terminal_reason,
            Some(RunTransitionReason::ApprovalDenied {
                approval_id: Some("apr-78-deny".to_string()),
                step_index: 2,
            })
        );

        let _ = pty.close(&sid).await;
    }

    #[tokio::test]
    async fn wired_failing_step_stops_run_and_skips_trailing_step() {
        let ws = TempWorkspace::new("fail_step");
        let init_run = AgentRun::new_default("run-78-fail", "init").unwrap();
        let (pty, supervisor, contexts, sid) = setup_bash(&ws, &init_run).await;
        let mut run = AgentRun::new_default("run-78-fail", &sid).unwrap();
        let mut plan_manager = ManagedTaskPlan::new();
        let mut approval_gate = ApprovalGate::new();
        let registry = tokio::sync::Mutex::new(ApprovalRegistry::new());
        let store = HistoryStore::open_in_memory().unwrap();
        let norm_ctx = AgentNormalizationContext::from_workspace_path_opt(Some(ws.path()), true);

        // `cat` on a missing file is AgentSafe and exits 1 -> Failed; trailing `pwd` must NOT run.
        let plan = make_plan(vec![
            safe_exec_step(1, "cat definitely_missing_step78_file", ws.path()),
            safe_exec_step(2, "pwd", ws.path()),
        ]);
        let input = make_delegation_input(&run, &sid, &ws, plan);
        let driver = ScriptedDriver {
            step_delay: Duration::ZERO,
        };
        let config = DelegationConfig::default();
        let mut handles = RunRuntimeHandles {
            pty: Arc::clone(&pty),
            supervisor,
            contexts: Arc::clone(&contexts),
            plan_manager: &mut plan_manager,
            approval_gate: &mut approval_gate,
            registry: &registry,
            history_store: &store,
            norm_ctx: &norm_ctx,
        };

        let start = start_wired_run(
            &mut run,
            &sid,
            &driver,
            &config,
            input,
            Vec::new(),
            &mut handles,
            200,
        )
        .await
        .unwrap();
        let RunStartOutcome::Finished(outcome) = start else {
            panic!("expected Finished outcome");
        };
        assert_eq!(outcome.final_state, AgentRunState::Failed);
        assert!(outcome.lock_released);
        assert_eq!(outcome.executed_results.len(), 1);
        assert_eq!(outcome.executed_results[0].0, 1);
        assert_eq!(outcome.executed_results[0].1.status, CommandState::Failed);
        assert_eq!(run.step_states().get(&1), Some(&CommandState::Failed));
        assert_eq!(run.step_states().get(&2), None);

        let _ = pty.close(&sid).await;
    }

    #[tokio::test]
    async fn wired_cancel_via_step7_7_interrupts_step_and_cancels_run() {
        let ws = TempWorkspace::new("cancel_wired");
        let init_run = AgentRun::new_default("run-78-cancel", "init").unwrap();
        let (pty, supervisor, contexts, sid) = setup_bash(&ws, &init_run).await;
        let mut run = AgentRun::new_default("run-78-cancel", &sid).unwrap();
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
        contexts
            .lock()
            .verify_execution_target(run.run_id(), &sid)
            .unwrap();
        pty.lock_session_for_run(&sid, run.run_id()).await.unwrap();

        let pty_bg = Arc::clone(&pty);
        let sup_bg = Arc::clone(&supervisor);
        let sid_bg = sid.clone();
        let rid_bg = run.run_id().to_string();
        let handle = tokio::spawn(async move {
            sup_bg
                .execute_in_session(&pty_bg, &sid_bg, &rid_bg, "req-slow", "sleep 10", None)
                .await
        });
        tokio::time::sleep(Duration::from_millis(150)).await;

        let cancel_outcome = {
            let ctx_snapshot = contexts.lock().clone();
            cancel_wired_run(&mut run, Some(1), &supervisor, &ctx_snapshot, &pty, 300)
                .await
                .unwrap()
        };
        assert!(cancel_outcome.interrupt_sent);
        assert!(cancel_outcome.lock_released);
        assert_eq!(run.step_states().get(&1), Some(&CommandState::Interrupted));
        assert_eq!(run.state(), AgentRunState::Cancelled);
        assert_eq!(
            run.terminal_reason(),
            Some(&RunTransitionReason::UserCancelled)
        );

        let res = tokio::time::timeout(Duration::from_secs(5), handle)
            .await
            .unwrap()
            .unwrap()
            .unwrap();
        assert_eq!(res.status, CommandState::Interrupted);
        assert_eq!(res.exit_code, Some(130));

        let _ = pty.close(&sid).await;
    }

    #[test]
    fn offset_replan_step_indices_continues_strictly_after_terminal_prefix() {
        let ws = TempWorkspace::new("offset");
        let plan = make_plan(vec![
            safe_exec_step(1, "pwd", ws.path()),
            safe_exec_step(2, "pwd", ws.path()),
        ]);
        let offset = offset_replan_step_indices(plan, 3);
        assert_eq!(offset.steps[0].step_index, 4);
        assert_eq!(offset.steps[1].step_index, 5);
    }

    #[test]
    fn sync_replan_revisions_preserves_stopped_revision_and_never_makes_it_executable() {
        let ws = TempWorkspace::new("replan_stopped");
        let mut run = AgentRun::new_default("run-replan-stop", "sess-replan-stop").unwrap();
        let mut plan_manager = ManagedTaskPlan::new();

        let rev1 = make_plan(vec![safe_exec_step(1, "pwd", ws.path())]);
        run.transition(
            AgentRunState::Planning,
            RunTransitionReason::PlanningStarted,
            100,
        )
        .unwrap();
        plan_manager.adopt_plan(&run, rev1.clone()).unwrap();
        plan_manager
            .apply_planning_transition(&mut run, 101)
            .unwrap();
        run.record_step_state(1, CommandState::Completed).unwrap();
        assert_eq!(run.state(), AgentRunState::Running);

        let rev2_steps: Vec<PlannedStep> = (1..=21)
            .map(|i| safe_exec_step(i, "pwd", ws.path()))
            .collect();
        let mut rev2 = make_plan(rev2_steps);
        rev2.revision = 2;
        rev2.step_limit = StepLimitCheck {
            max_steps: 20,
            actual_steps: 21,
            exceeded: true,
        };
        rev2.mark_stopped(PlanStopReason::StepLimitExceeded {
            actual_steps: 21,
            max_steps: 20,
        });

        let result = DelegationResult {
            run_id: "run-replan-stop".to_string(),
            final_status: PlanStatus::Stopped,
            stop_reason: rev2.stop_reason.clone(),
            final_plan: rev2.clone(),
            plan_revisions: vec![rev1, rev2],
            step_records: Vec::new(),
            total_steps_executed: 1,
            replans_used: 1,
            latest_investigation: None,
            latest_analysis: None,
            latest_review: None,
            step_logs_for_sliding_window: Vec::new(),
            older_step_summaries: Vec::new(),
        };

        sync_replan_revisions(&mut run, &mut plan_manager, &result, 200);

        // Stopped revision must never become active/executable.
        assert_eq!(plan_manager.active_plan().unwrap().revision, 1);
        assert_eq!(plan_manager.archived_revisions().len(), 1);
        let archived = &plan_manager.archived_revisions()[0];
        assert_eq!(archived.revision, 2);
        assert_eq!(archived.status, PlanStatus::Stopped);
        assert_eq!(
            archived.stop_reason,
            Some(PlanStopReason::StepLimitExceeded {
                actual_steps: 21,
                max_steps: 20,
            })
        );
        // Stop reason must propagate to run terminal state.
        assert_eq!(run.state(), AgentRunState::Failed);
        assert_eq!(
            run.terminal_reason(),
            Some(&RunTransitionReason::LimitReached {
                kind: crate::agent::run_state::RunLimitKind::StepLimitExceeded {
                    actual_steps: 21,
                    max_steps: 20,
                }
            })
        );
    }

    #[test]
    fn sync_replan_revisions_records_adopt_plan_failure_instead_of_leaving_run_in_planning() {
        let ws = TempWorkspace::new("replan_adopt_fail");
        let mut run = AgentRun::new_default("run-replan-fail", "sess-replan-fail").unwrap();
        let mut plan_manager = ManagedTaskPlan::new();

        let rev1 = make_plan(vec![safe_exec_step(1, "pwd", ws.path())]);
        run.transition(
            AgentRunState::Planning,
            RunTransitionReason::PlanningStarted,
            100,
        )
        .unwrap();
        plan_manager.adopt_plan(&run, rev1.clone()).unwrap();
        plan_manager
            .apply_planning_transition(&mut run, 101)
            .unwrap();
        run.record_step_state(1, CommandState::Completed).unwrap();
        assert_eq!(run.state(), AgentRunState::Running);

        // Pending revision with 21 steps violates adopt_plan's step limit check.
        let rev2_steps: Vec<PlannedStep> = (1..=21)
            .map(|i| safe_exec_step(i, "pwd", ws.path()))
            .collect();
        let mut rev2 = make_plan(rev2_steps);
        rev2.revision = 2;
        assert_eq!(rev2.status, PlanStatus::Pending);

        let result = DelegationResult {
            run_id: "run-replan-fail".to_string(),
            final_status: PlanStatus::Failed,
            stop_reason: None,
            final_plan: rev2.clone(),
            plan_revisions: vec![rev1, rev2],
            step_records: Vec::new(),
            total_steps_executed: 1,
            replans_used: 1,
            latest_investigation: None,
            latest_analysis: None,
            latest_review: None,
            step_logs_for_sliding_window: Vec::new(),
            older_step_summaries: Vec::new(),
        };

        sync_replan_revisions(&mut run, &mut plan_manager, &result, 200);

        assert_eq!(plan_manager.active_plan().unwrap().revision, 1);
        assert_eq!(run.state(), AgentRunState::Failed);
        match run.terminal_reason() {
            Some(RunTransitionReason::ExecutionError { detail }) => {
                assert!(detail.contains("replan revision 2 adoption failed"));
            }
            other => panic!("expected ExecutionError on adoption failure, got {other:?}"),
        }
    }

    #[tokio::test]
    async fn wired_expired_approved_request_logs_timeout_audit_row() {
        let ws = TempWorkspace::new("expired_approved");
        let init_run = AgentRun::new_default("run-90-exp", "init").unwrap();
        let (pty, supervisor, contexts, sid) = setup_bash(&ws, &init_run).await;
        let mut run = AgentRun::new_default("run-90-exp", &sid).unwrap();
        let mut plan_manager = ManagedTaskPlan::new();
        let mut approval_gate = ApprovalGate::new();
        let registry = tokio::sync::Mutex::new(ApprovalRegistry::new());
        let store = HistoryStore::open_in_memory().unwrap();
        let norm_ctx = AgentNormalizationContext::from_workspace_path_opt(Some(ws.path()), true);

        let plan = make_plan(vec![review_exec_step(
            1,
            "printf SHOULD_NOT_RUN",
            ws.path(),
        )]);
        let input = make_delegation_input(&run, &sid, &ws, plan);
        let driver = ScriptedDriver {
            step_delay: Duration::ZERO,
        };
        let config = DelegationConfig::default();
        let specs = vec![ApprovalSubmissionSpec {
            step_index: 1,
            approval_id: "apr-90-exp".to_string(),
            pane_id: None,
            workspace_root: Some(ws.path_str()),
            cwd: ws.path_str(),
            raw_command: "printf SHOULD_NOT_RUN".to_string(),
            timeout_ms: Some(1_000),
        }];
        let mut handles = RunRuntimeHandles {
            pty: Arc::clone(&pty),
            supervisor,
            contexts: Arc::clone(&contexts),
            plan_manager: &mut plan_manager,
            approval_gate: &mut approval_gate,
            registry: &registry,
            history_store: &store,
            norm_ctx: &norm_ctx,
        };

        start_wired_run(
            &mut run,
            &sid,
            &driver,
            &config,
            input.clone(),
            specs,
            &mut handles,
            200,
        )
        .await
        .unwrap();
        handles
            .registry
            .lock()
            .await
            .approve_single_step_display_with_audit(
                "apr-90-exp",
                250,
                None,
                &norm_ctx,
                Some(&store),
            )
            .unwrap();

        // Resume after expiry (expires_at_ms = 1_200, now_ms = 2_000)
        let outcome = resume_wired_run_after_approvals(
            &mut run,
            &sid,
            &driver,
            &config,
            input,
            &mut handles,
            2_000,
        )
        .await
        .unwrap();
        assert_eq!(outcome.final_state, AgentRunState::Failed);
        assert!(outcome.executed_results.is_empty());
        assert!(outcome.lock_released);
        assert_eq!(
            handles
                .registry
                .lock()
                .await
                .get("apr-90-exp")
                .unwrap()
                .state,
            ApprovalState::TimedOut
        );

        let entries = store
            .query_audit_entries(Some("run-90-exp"), Some(20))
            .unwrap();
        let timeout_row = entries
            .iter()
            .find(|e| e.approval_status == "timeout")
            .expect("expected timeout audit row for expired approved request");
        assert!(timeout_row.policy_reason.contains("expires_at_ms=1200"));
        assert!(timeout_row.policy_reason.contains("observed_at_ms=2000"));
        assert_eq!(timeout_row.created_at, 2_000);

        let _ = pty.close(&sid).await;
    }

    #[tokio::test]
    async fn wired_multi_command_approval_step_splits_approves_and_runs_in_order() {
        let ws = TempWorkspace::new("multi_review_split");
        let init_run = AgentRun::new_default("run-multi-rev", "init").unwrap();
        let (pty, supervisor, contexts, sid) = setup_bash(&ws, &init_run).await;
        let mut run = AgentRun::new_default("run-multi-rev", &sid).unwrap();
        let mut plan_manager = ManagedTaskPlan::new();
        let mut approval_gate = ApprovalGate::new();
        let registry = tokio::sync::Mutex::new(ApprovalRegistry::new());
        let store = HistoryStore::open_in_memory().unwrap();
        let norm_ctx = AgentNormalizationContext::from_workspace_path_opt(Some(ws.path()), true);

        let mut step = review_exec_step(1, "printf FIRST_CMD", ws.path());
        step.evaluated_commands.push(evaluate_phase4_command_gate(
            "printf SECOND_CMD",
            Some(ws.path()),
        ));
        let plan = make_plan(vec![step]);
        let specs = crate::agent::run_registry::AgentRunRegistry::build_approval_specs(
            "run-multi-rev",
            &plan,
            Some(&ws.path_str()),
            &ws.path_str(),
        );
        assert_eq!(specs.len(), 2);
        assert_eq!(specs[0].step_index, 1);
        assert_eq!(specs[1].step_index, 2);

        let input = make_delegation_input(&run, &sid, &ws, plan);
        let driver = ScriptedDriver {
            step_delay: Duration::ZERO,
        };
        let config = DelegationConfig::default();
        let mut handles = RunRuntimeHandles {
            pty: Arc::clone(&pty),
            supervisor,
            contexts: Arc::clone(&contexts),
            plan_manager: &mut plan_manager,
            approval_gate: &mut approval_gate,
            registry: &registry,
            history_store: &store,
            norm_ctx: &norm_ctx,
        };

        let start = start_wired_run(
            &mut run,
            &sid,
            &driver,
            &config,
            input.clone(),
            specs.clone(),
            &mut handles,
            200,
        )
        .await
        .unwrap();
        assert!(matches!(start, RunStartOutcome::AwaitingApproval { .. }));
        assert_eq!(handles.plan_manager.active_plan().unwrap().steps.len(), 2);

        {
            let mut reg = handles.registry.lock().await;
            for sp in &specs {
                reg.approve_single_step_display_with_audit(
                    &sp.approval_id,
                    250,
                    None,
                    &norm_ctx,
                    Some(&store),
                )
                .unwrap();
            }
        }

        let outcome = resume_wired_run_after_approvals(
            &mut run,
            &sid,
            &driver,
            &config,
            input,
            &mut handles,
            300,
        )
        .await
        .unwrap();
        assert_eq!(outcome.final_state, AgentRunState::Completed);
        assert_eq!(outcome.executed_results.len(), 2);
        assert_eq!(outcome.executed_results[0].0, 1);
        assert!(outcome.executed_results[0]
            .1
            .output_masked
            .contains("FIRST_CMD"));
        assert_eq!(outcome.executed_results[1].0, 2);
        assert!(outcome.executed_results[1]
            .1
            .output_masked
            .contains("SECOND_CMD"));

        let _ = pty.close(&sid).await;
    }

    #[tokio::test]
    async fn wired_mixed_safe_and_review_step_splits_and_only_approves_review() {
        let ws = TempWorkspace::new("mixed_safe_review");
        let init_run = AgentRun::new_default("run-mixed-sr", "init").unwrap();
        let (pty, supervisor, contexts, sid) = setup_bash(&ws, &init_run).await;
        let mut run = AgentRun::new_default("run-mixed-sr", &sid).unwrap();
        let mut plan_manager = ManagedTaskPlan::new();
        let mut approval_gate = ApprovalGate::new();
        let registry = tokio::sync::Mutex::new(ApprovalRegistry::new());
        let store = HistoryStore::open_in_memory().unwrap();
        let norm_ctx = AgentNormalizationContext::from_workspace_path_opt(Some(ws.path()), true);

        let safe_cmd = evaluate_phase4_command_gate("pwd", Some(ws.path()));
        let review_cmd = evaluate_phase4_command_gate("printf REVIEW_PART", Some(ws.path()));
        let mut step = review_exec_step(1, "printf REVIEW_PART", ws.path());
        step.evaluated_commands = vec![safe_cmd, review_cmd];
        let plan = make_plan(vec![step]);
        let specs = crate::agent::run_registry::AgentRunRegistry::build_approval_specs(
            "run-mixed-sr",
            &plan,
            Some(&ws.path_str()),
            &ws.path_str(),
        );
        assert_eq!(specs.len(), 1);
        assert_eq!(specs[0].step_index, 2);
        assert_eq!(specs[0].raw_command, "printf REVIEW_PART");

        let input = make_delegation_input(&run, &sid, &ws, plan);
        let driver = ScriptedDriver {
            step_delay: Duration::ZERO,
        };
        let config = DelegationConfig::default();
        let mut handles = RunRuntimeHandles {
            pty: Arc::clone(&pty),
            supervisor,
            contexts: Arc::clone(&contexts),
            plan_manager: &mut plan_manager,
            approval_gate: &mut approval_gate,
            registry: &registry,
            history_store: &store,
            norm_ctx: &norm_ctx,
        };

        let start = start_wired_run(
            &mut run,
            &sid,
            &driver,
            &config,
            input.clone(),
            specs.clone(),
            &mut handles,
            200,
        )
        .await
        .unwrap();
        assert!(matches!(start, RunStartOutcome::AwaitingApproval { .. }));
        let active = handles.plan_manager.active_plan().unwrap();
        assert_eq!(active.steps.len(), 2);
        assert_eq!(active.steps[0].gate, PlannedStepGate::AllowedAgentSafe);
        assert_eq!(
            active.steps[1].gate,
            PlannedStepGate::RequiresApprovalNotExecuted
        );

        handles
            .registry
            .lock()
            .await
            .approve_single_step_display_with_audit(
                &specs[0].approval_id,
                250,
                None,
                &norm_ctx,
                Some(&store),
            )
            .unwrap();

        let outcome = resume_wired_run_after_approvals(
            &mut run,
            &sid,
            &driver,
            &config,
            input,
            &mut handles,
            300,
        )
        .await
        .unwrap();
        assert_eq!(outcome.final_state, AgentRunState::Completed);
        assert_eq!(outcome.executed_results.len(), 2);
        assert_eq!(outcome.executed_results[0].0, 1);
        assert_eq!(outcome.executed_results[1].0, 2);
        assert!(outcome.executed_results[1]
            .1
            .output_masked
            .contains("REVIEW_PART"));

        let _ = pty.close(&sid).await;
    }
}
