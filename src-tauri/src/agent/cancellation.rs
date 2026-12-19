//! Phase 7 Step 7.7: Run Cancellation (`D-P7-04`).
//!
//! Cancellation semantics fixed by `D-P7-04`:
//! - Interrupt sends ETX (`"\x03"`) to the bound interactive PTY pane (never kills the shell
//!   and never performs forced process-group / `SIGKILL` termination in v1).
//! - An interrupted active step is recorded as `CommandState::Interrupted`.
//! - Subsequent steps are NOT executed; the run transitions to `Cancelled(UserCancelled)`.
//! - Any session lock held by the run is released so the context can be released cleanly
//!   and the user inherits the live shell (Step 7.9).
//! - During `AwaitingApproval`, pending/approved-unexecuted approval requests in
//!   `ApprovalRegistry` are intentionally left untouched (no consume, no deny; natural expiry
//!   per Step 7.3).
//! - Cancelling an already-terminal run returns a typed error (`CancelRunError::AlreadyTerminal`).

use crate::agent::execution_context::ExecutionContextRegistry;
use crate::agent::process_supervisor::{ProcessSupervisor, SupervisorError};
use crate::agent::run_state::{AgentRun, AgentRunState, RunStateError, RunTransitionReason};
use crate::execution_types::{CommandResult, CommandState, MeasurementProvenance};
use crate::pty::{PtyManager, SessionLockError};
use serde::Serialize;
use std::fmt;

/// Outcome of a completed cancellation operation (Step 7.7).
///
/// Intentionally omits `Deserialize`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct CancelRunOutcome {
    pub run_id: String,
    pub previous_state: AgentRunState,
    /// Step index recorded as `CommandState::Interrupted`, if any.
    pub interrupted_step_index: Option<u32>,
    /// True when ETX (`"\x03"`) was sent to the bound PTY session via `request_interrupt`.
    pub interrupt_sent: bool,
    /// True when a session lock held by this run was released.
    pub lock_released: bool,
}

/// Strongly typed error returned by `cancel_run` and `finalize_user_interrupt_cancel`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CancelRunError {
    /// Run has already reached a terminal state (`Completed`, `Failed`, or `Cancelled`).
    AlreadyTerminal {
        run_id: String,
        current: AgentRunState,
    },
    /// `finalize_user_interrupt_cancel` received a result that is not an OSC-confirmed interrupt.
    NotAnInterruptResult {
        status: CommandState,
        provenance: MeasurementProvenance,
    },
    Supervisor(SupervisorError),
    RunState(RunStateError),
    SessionLock(SessionLockError),
}

impl From<SupervisorError> for CancelRunError {
    fn from(value: SupervisorError) -> Self {
        Self::Supervisor(value)
    }
}

impl From<RunStateError> for CancelRunError {
    fn from(value: RunStateError) -> Self {
        Self::RunState(value)
    }
}

impl From<SessionLockError> for CancelRunError {
    fn from(value: SessionLockError) -> Self {
        Self::SessionLock(value)
    }
}

impl fmt::Display for CancelRunError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::AlreadyTerminal { run_id, current } => write!(
                f,
                "cannot cancel run '{}' because it is already terminal ({:?})",
                run_id, current
            ),
            Self::NotAnInterruptResult { status, provenance } => write!(
                f,
                "expected OSC Interrupted result for user cancel, got {:?} ({:?})",
                status, provenance
            ),
            Self::Supervisor(err) => write!(f, "{}", err),
            Self::RunState(err) => write!(f, "{}", err),
            Self::SessionLock(err) => write!(f, "{}", err),
        }
    }
}

impl std::error::Error for CancelRunError {}

/// Programmatic cancellation API (Step 7.7, `D-P7-04`).
///
/// - `Running`: sends `\x03` via `ProcessSupervisor::request_interrupt` if a step is active
///   on the bound session, records `active_step_index` (when provided) as
///   `CommandState::Interrupted`, and transitions `run` to `Cancelled(UserCancelled)`.
/// - `Planning | AwaitingApproval | Reviewing`: transitions directly to
///   `Cancelled(UserCancelled)` without sending an interrupt. Pending/approved-unexecuted
///   approval requests in `ApprovalRegistry` are never consumed or denied.
/// - Terminal states: returns `CancelRunError::AlreadyTerminal`.
/// - Releases any session lock held by `run.run_id()` while keeping the shell alive.
pub async fn cancel_run(
    run: &mut AgentRun,
    active_step_index: Option<u32>,
    supervisor: &ProcessSupervisor,
    contexts: &ExecutionContextRegistry,
    pty: &PtyManager,
    now_ms: i64,
) -> Result<CancelRunOutcome, CancelRunError> {
    if run.state().is_terminal() {
        return Err(CancelRunError::AlreadyTerminal {
            run_id: run.run_id().to_string(),
            current: run.state(),
        });
    }

    let previous_state = run.state();
    // Validate state-table legality first (e.g., Created -> Cancelled is rejected without side effects).
    if !previous_state.can_transition_to(AgentRunState::Cancelled) {
        return Err(CancelRunError::RunState(RunStateError::IllegalTransition {
            from: previous_state,
            to: AgentRunState::Cancelled,
        }));
    }

    let bound_session_id = contexts
        .active_for_run(run.run_id())
        .map(|ctx| ctx.session_id.clone());

    let mut interrupt_sent = false;
    let mut interrupted_step_index = None;

    if previous_state == AgentRunState::Running {
        if let Some(sid) = bound_session_id.as_deref() {
            interrupt_sent = supervisor.request_interrupt(pty, sid, run.run_id()).await?;
        }
        if let Some(step_idx) = active_step_index {
            run.record_step_state(step_idx, CommandState::Interrupted)?;
            interrupted_step_index = Some(step_idx);
        }
    }

    run.transition(
        AgentRunState::Cancelled,
        RunTransitionReason::UserCancelled,
        now_ms,
    )?;

    let lock_released = unlock_if_held(pty, bound_session_id.as_deref(), run.run_id()).await?;

    Ok(CancelRunOutcome {
        run_id: run.run_id().to_string(),
        previous_state,
        interrupted_step_index,
        interrupt_sent,
        lock_released,
    })
}

/// Converges a step interrupted by a user `"\x03"` keypress onto the exact same terminal
/// records as `cancel_run`: step `CommandState::Interrupted`, run `Cancelled(UserCancelled)`,
/// and lock release (shell stays alive).
///
/// Rejects unexpected OS shell exits (`MeasurementProvenance::OsExit`), which must follow
/// §9.3 (`Failed(ShellExitedUnexpectedly)`).
pub async fn finalize_user_interrupt_cancel(
    run: &mut AgentRun,
    step_index: u32,
    result: &CommandResult,
    contexts: &ExecutionContextRegistry,
    pty: &PtyManager,
    now_ms: i64,
) -> Result<CancelRunOutcome, CancelRunError> {
    if run.state().is_terminal() {
        return Err(CancelRunError::AlreadyTerminal {
            run_id: run.run_id().to_string(),
            current: run.state(),
        });
    }
    if result.status != CommandState::Interrupted || result.provenance != MeasurementProvenance::Osc
    {
        return Err(CancelRunError::NotAnInterruptResult {
            status: result.status,
            provenance: result.provenance,
        });
    }

    let previous_state = run.state();
    run.record_step_state(step_index, CommandState::Interrupted)?;
    run.record_step_executed()?;
    run.transition(
        AgentRunState::Cancelled,
        RunTransitionReason::UserCancelled,
        now_ms,
    )?;

    let bound_session_id = contexts
        .active_for_run(run.run_id())
        .map(|ctx| ctx.session_id.clone());
    let lock_released = unlock_if_held(pty, bound_session_id.as_deref(), run.run_id()).await?;

    Ok(CancelRunOutcome {
        run_id: run.run_id().to_string(),
        previous_state,
        interrupted_step_index: Some(step_index),
        interrupt_sent: false,
        lock_released,
    })
}

async fn unlock_if_held(
    pty: &PtyManager,
    session_id: Option<&str>,
    run_id: &str,
) -> Result<bool, SessionLockError> {
    let Some(sid) = session_id else {
        return Ok(false);
    };
    if let Ok(Some(holder)) = pty.session_lock_holder(sid).await {
        if holder == run_id {
            pty.unlock_session_for_run(sid, run_id).await?;
            return Ok(true);
        }
    }
    Ok(false)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::agent::approval_gate::{ApprovalGate, ApprovalSubmissionSpec};
    use crate::agent::plan_manager::{ManagedTaskPlan, NextStepResolution};
    use crate::agent::task_planner::{
        PlanStatus, PlanStepStatus, PlannedStep, PlannedStepGate, StepLimitCheck, TaskPlan,
    };
    use crate::agent::types::SubagentRole;
    use crate::agent_review::approval::{ApprovalRegistry, ApprovalState};
    use crate::agent_review::normalization::AgentNormalizationContext;
    use crate::history_store::HistoryStore;
    use crate::pty::PtyCreateOptions;
    use crate::shell_integration::{ShellIntegrationManager, ShellIntegrationMode};
    use std::path::{Path, PathBuf};
    use std::sync::atomic::{AtomicU64, Ordering};
    use std::sync::Arc;
    use std::time::Duration;

    struct TempWorkspace(PathBuf);

    impl TempWorkspace {
        fn new(label: &str) -> Self {
            static COUNTER: AtomicU64 = AtomicU64::new(0);
            let id = COUNTER.fetch_add(1, Ordering::Relaxed);
            let dir = std::env::temp_dir().join(format!(
                "waddle_step7_7_{}_{}_{}",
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

    fn make_plan(steps: Vec<PlannedStep>) -> TaskPlan {
        let actual_steps = steps.len();
        TaskPlan {
            revision: 1,
            goal_summary: "step 7.7 test".to_string(),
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

    async fn provision_bash(
        contexts: &mut ExecutionContextRegistry,
        pty: &PtyManager,
        ws: &TempWorkspace,
        run: &AgentRun,
        now_ms: i64,
    ) -> String {
        let si_mgr = ShellIntegrationManager::with_base_dir(ws.path().join("si"));
        contexts
            .provision_headless_with_shell_integration(
                pty,
                run,
                PtyCreateOptions {
                    rows: 24,
                    cols: 80,
                    cwd: Some(ws.path_str()),
                    shell: Some("/bin/bash".to_string()),
                },
                &si_mgr,
                ShellIntegrationMode::Auto,
                now_ms,
            )
            .await
            .unwrap()
            .session_id
    }

    #[tokio::test]
    async fn programmatic_cancel_interrupts_step_stops_plan_releases_lock_and_keeps_shell_alive() {
        let ws = TempWorkspace::new("prog_cancel");
        let pty = Arc::new(PtyManager::new());
        let supervisor = Arc::new(ProcessSupervisor::with_timeouts(
            Duration::from_secs(10),
            Duration::from_secs(3),
        ));
        let mut contexts = ExecutionContextRegistry::new();

        let mut run = AgentRun::new_default("run-77-prog", "init").unwrap();
        run.transition(
            AgentRunState::Planning,
            RunTransitionReason::PlanningStarted,
            1,
        )
        .unwrap();
        let mut mgr = ManagedTaskPlan::new();
        mgr.adopt_plan(
            &run,
            make_plan(vec![
                make_step(1, PlannedStepGate::AllowedAgentSafe),
                make_step(2, PlannedStepGate::AllowedAgentSafe),
            ]),
        )
        .unwrap();
        mgr.apply_planning_transition(&mut run, 2).unwrap();

        let sid = provision_bash(&mut contexts, &pty, &ws, &run, 100).await;
        supervisor
            .wait_for_shell_prompt(&pty, &sid, Duration::from_secs(5))
            .await
            .unwrap();
        contexts.lock_for_run(&pty, &run, &sid).await.unwrap();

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

        let outcome = cancel_run(&mut run, Some(1), &supervisor, &contexts, &pty, 500)
            .await
            .unwrap();
        assert_eq!(outcome.previous_state, AgentRunState::Running);
        assert!(outcome.interrupt_sent);
        assert!(outcome.lock_released);
        assert_eq!(outcome.interrupted_step_index, Some(1));

        // D;130 must be observed as Interrupted (not Unknown, not Failed).
        let slow_res = tokio::time::timeout(Duration::from_secs(5), handle)
            .await
            .unwrap()
            .unwrap()
            .unwrap();
        assert_eq!(slow_res.status, CommandState::Interrupted);
        assert_eq!(slow_res.exit_code, Some(130));

        // Run & plan state: step 1 Interrupted, step 2 never runs, run Cancelled(UserCancelled).
        assert_eq!(run.step_states().get(&1), Some(&CommandState::Interrupted));
        assert_eq!(run.state(), AgentRunState::Cancelled);
        assert_eq!(
            run.terminal_reason(),
            Some(&RunTransitionReason::UserCancelled)
        );
        assert!(matches!(
            mgr.next_executable_step(&run).unwrap(),
            NextStepResolution::BlockedByPriorFailure {
                blocking_step_index: 1,
                blocking_state: CommandState::Interrupted,
                next_pending_step_index: Some(2),
            }
        ));

        // Lock released & context releasable; shell remains alive for normal user input.
        assert_eq!(pty.session_lock_holder(&sid).await.unwrap(), None);
        let released = contexts.release_for_run(&run, 600).unwrap();
        assert_eq!(released.session_id, sid);

        let mut rx = pty.subscribe_output(&sid).await.unwrap();
        pty.write(&sid, "echo STILL_ALIVE\n").await.unwrap();
        let mut out = String::new();
        let deadline = tokio::time::Instant::now() + Duration::from_secs(3);
        while !out.contains("STILL_ALIVE") {
            let chunk = tokio::time::timeout_at(deadline, rx.recv())
                .await
                .unwrap()
                .unwrap();
            out.push_str(&chunk);
        }
        assert!(out.contains("STILL_ALIVE"));

        let _ = pty.close(&sid).await;
    }

    #[tokio::test]
    async fn user_ctrl_c_resolves_to_interrupted_and_converges_to_cancelled_record() {
        let ws = TempWorkspace::new("user_ctrlc");
        let pty = Arc::new(PtyManager::new());
        let supervisor = Arc::new(ProcessSupervisor::with_timeouts(
            Duration::from_secs(10),
            Duration::from_secs(3),
        ));
        let mut contexts = ExecutionContextRegistry::new();

        let mut run = AgentRun::new_default("run-77-user", "init").unwrap();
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

        let sid = provision_bash(&mut contexts, &pty, &ws, &run, 100).await;
        supervisor
            .wait_for_shell_prompt(&pty, &sid, Duration::from_secs(5))
            .await
            .unwrap();
        contexts.lock_for_run(&pty, &run, &sid).await.unwrap();

        let pty_bg = Arc::clone(&pty);
        let sup_bg = Arc::clone(&supervisor);
        let sid_bg = sid.clone();
        let rid_bg = run.run_id().to_string();
        let handle = tokio::spawn(async move {
            sup_bg
                .execute_in_session(&pty_bg, &sid_bg, &rid_bg, "req-user-stop", "sleep 10", None)
                .await
        });
        tokio::time::sleep(Duration::from_millis(150)).await;

        // User sends pure "\x03" through locked PtyManager::write.
        assert_eq!(pty.user_interrupt_count(&sid).await.unwrap(), 0);
        pty.write(&sid, "\x03").await.unwrap();
        assert_eq!(pty.user_interrupt_count(&sid).await.unwrap(), 1);

        let res = tokio::time::timeout(Duration::from_secs(5), handle)
            .await
            .unwrap()
            .unwrap()
            .unwrap();
        // Regression guard: must be strictly Interrupted (130), NEVER Unknown or Failed(130).
        assert_eq!(res.status, CommandState::Interrupted);
        assert_eq!(res.exit_code, Some(130));
        assert_eq!(res.provenance, MeasurementProvenance::Osc);

        let outcome = finalize_user_interrupt_cancel(&mut run, 1, &res, &contexts, &pty, 500)
            .await
            .unwrap();
        assert_eq!(outcome.interrupted_step_index, Some(1));
        assert!(outcome.lock_released);
        assert_eq!(run.step_states().get(&1), Some(&CommandState::Interrupted));
        assert_eq!(run.state(), AgentRunState::Cancelled);
        assert_eq!(
            run.terminal_reason(),
            Some(&RunTransitionReason::UserCancelled)
        );
        assert_eq!(pty.session_lock_holder(&sid).await.unwrap(), None);

        let _ = pty.close(&sid).await;
    }

    #[tokio::test]
    async fn cancel_during_awaiting_approval_leaves_tickets_untouched_and_terminal_errors() {
        let ws = TempWorkspace::new("awaiting_cancel");
        let ctx_norm = AgentNormalizationContext::from_workspace_path_opt(Some(ws.path()), true);
        let pty = PtyManager::new();
        let supervisor = ProcessSupervisor::new();
        let mut contexts = ExecutionContextRegistry::new();

        let mut run = AgentRun::new_default("run-77-wait", "init").unwrap();
        run.transition(
            AgentRunState::Planning,
            RunTransitionReason::PlanningStarted,
            1,
        )
        .unwrap();
        let mut mgr = ManagedTaskPlan::new();
        mgr.adopt_plan(
            &run,
            make_plan(vec![
                make_step(1, PlannedStepGate::RequiresApprovalNotExecuted),
                make_step(2, PlannedStepGate::RequiresApprovalNotExecuted),
            ]),
        )
        .unwrap();
        mgr.apply_planning_transition(&mut run, 2).unwrap();
        assert_eq!(run.state(), AgentRunState::AwaitingApproval);

        let sid = provision_bash(&mut contexts, &pty, &ws, &run, 100).await;
        contexts.lock_for_run(&pty, &run, &sid).await.unwrap();

        let mut registry = ApprovalRegistry::new();
        let store = HistoryStore::open_in_memory().unwrap();
        let mut gate = ApprovalGate::new();
        gate.submit_required_approvals(
            &run,
            &mgr,
            &mut registry,
            &store,
            &ctx_norm,
            vec![
                ApprovalSubmissionSpec {
                    step_index: 1,
                    approval_id: "apr-77-1".to_string(),
                    pane_id: None,
                    workspace_root: Some(ws.path_str()),
                    cwd: ws.path_str(),
                    raw_command: "cargo check".to_string(),
                    timeout_ms: Some(60_000),
                },
                ApprovalSubmissionSpec {
                    step_index: 2,
                    approval_id: "apr-77-2".to_string(),
                    pane_id: None,
                    workspace_root: Some(ws.path_str()),
                    cwd: ws.path_str(),
                    raw_command: "cargo test".to_string(),
                    timeout_ms: Some(60_000),
                },
            ],
            200,
        )
        .unwrap();
        // Approve step 1 (unexecuted); leave step 2 Pending.
        registry
            .approve_single_step_display_with_audit("apr-77-1", 250, None, &ctx_norm, Some(&store))
            .unwrap();

        let outcome = cancel_run(&mut run, None, &supervisor, &contexts, &pty, 300)
            .await
            .unwrap();
        assert_eq!(outcome.previous_state, AgentRunState::AwaitingApproval);
        assert!(!outcome.interrupt_sent);
        assert!(outcome.lock_released);
        assert_eq!(run.state(), AgentRunState::Cancelled);
        assert_eq!(
            run.terminal_reason(),
            Some(&RunTransitionReason::UserCancelled)
        );
        // Neither consumed nor denied!
        assert_eq!(
            registry.get("apr-77-1").unwrap().state,
            ApprovalState::ApprovedNotExecuted
        );
        assert_eq!(
            registry.get("apr-77-2").unwrap().state,
            ApprovalState::Pending
        );

        // Cancelling an already-terminal run returns AlreadyTerminal (never silent success).
        let err = cancel_run(&mut run, None, &supervisor, &contexts, &pty, 400)
            .await
            .unwrap_err();
        assert_eq!(
            err,
            CancelRunError::AlreadyTerminal {
                run_id: "run-77-wait".to_string(),
                current: AgentRunState::Cancelled,
            }
        );

        let _ = pty.close(&sid).await;
    }
}
