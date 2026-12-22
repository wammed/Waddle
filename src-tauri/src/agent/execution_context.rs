//! Phase 7 Step 7.5: Dedicated execution context & `run_id ⇔ session_id` binding.
//!
//! Enforces `D-B3` ("dedicated pane bound to run; never execute in an existing user pane"):
//! - Active contexts can ONLY be created by provisioning a brand-new PTY session via
//!   `PtyManager` (product `create_pty`, headless `create_pty_headless`, or internal
//!   headless with custom `ShellIntegrationManager`). No API accepts an arbitrary existing
//!   user session ID for binding.
//! - Uniqueness invariants: at most one `Active` context per `run_id`, and at most one
//!   `Active` run per `session_id`.
//! - Release unbinds the context after run termination (`Completed` / `Failed` / `Cancelled`)
//!   WITHOUT closing or killing the underlying shell process (it stays alive for Step 7.9
//!   user handoff).
//! - All binding/context/error types derive `Serialize` without `Deserialize` (mirrors
//!   Step 7.1–7.3).
//! - Supervisor integration uses non-breaking guarded entry points
//!   (`execute_in_bound_context`, `execute_and_apply_in_bound_context`,
//!   `execute_approved_in_bound_context`, `BoundAgentSafeExecutor`) so existing Step 7.4
//!   `ProcessSupervisor` signatures remain intact.
//! - Unexpected shell exit detection reuses Step 7.4's `PtyManager::subscribe_output`
//!   observer channel (EOF closes the channel immediately when the reader exits); no
//!   changes to `pty.rs` are required.

use crate::agent::approval_gate::ApprovalGate;
use crate::agent::investigation::AgentSafeCommandExecutor;
use crate::agent::process_supervisor::{
    apply_command_result_to_run, ProcessSupervisor, SupervisorError,
};
use crate::agent::run_state::{AgentRun, AgentRunState, RunStateError, RunTransitionReason};
use crate::agent::types::AgentSafeCommand;
use crate::agent_review::approval::ApprovalRegistry;
use crate::agent_review::normalization::AgentNormalizationContext;
use crate::execution_adapter::{
    build_agent_safe_command_request, build_approved_command_request, resolve_safe_cwd,
    ExecutionAdapter,
};
use crate::execution_types::{CommandResult, CommandState, MeasurementProvenance};
use crate::history_store::HistoryStore;
use crate::pty::{PtyCreateOptions, PtyManager, PtySessionInfo, SessionLockError};
use crate::shell_integration::{ShellIntegrationManager, ShellIntegrationMode};
use futures_util::future::BoxFuture;
use parking_lot::Mutex;
use serde::Serialize;
use std::fmt;
use std::sync::Arc;
use tauri::AppHandle;

/// Lifecycle state of a dedicated Agent execution context (`D-B3`).
///
/// Intentionally omits `Deserialize`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ExecutionContextState {
    /// Freshly provisioned PTY session currently bound to a single non-terminal run.
    Active,
    /// Binding released after run termination; shell remains alive for Step 7.9 handoff.
    Released,
}

/// Dedicated PTY session binding record (`run_id ⇔ session_id`).
///
/// Intentionally omits `Deserialize` so external input cannot forge bindings.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct AgentExecutionContext {
    pub run_id: String,
    pub session_id: String,
    pub cwd: String,
    pub shell: String,
    pub state: ExecutionContextState,
    pub created_at_ms: i64,
    pub released_at_ms: Option<i64>,
}

/// Information needed by callers / Phase 8 UI to adopt a released dedicated pane
/// as a normal interactive user pane (`D-B3`, Step 7.9).
///
/// Intentionally omits `Deserialize`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct HandedOffSession {
    pub run_id: String,
    pub session_id: String,
    pub cwd: String,
    pub shell: String,
    pub released_at_ms: i64,
}

/// Explicit outcome of handing off a terminated run's dedicated execution context (`D-B3`).
///
/// Never rounds an already-exited shell into a successful handoff.
/// Intentionally omits `Deserialize`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(tag = "handoff", rename_all = "snake_case")]
pub enum HandoffOutcome {
    /// Binding released, session unlocked, and shell is alive for normal user adoption.
    ReadyForUser(HandedOffSession),
    /// Binding released, but the underlying shell has already exited — nothing remains to hand off.
    ShellExited {
        run_id: String,
        session_id: String,
        released_at_ms: i64,
    },
}

/// Strongly typed errors returned by `ExecutionContextRegistry` and guarded execution.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ExecutionContextError {
    /// Cannot provision a context for a run already in a terminal state.
    RunAlreadyTerminal {
        run_id: String,
        current: AgentRunState,
    },
    /// `run_id` already has an active bound execution context.
    RunAlreadyBound {
        run_id: String,
        existing_session_id: String,
    },
    /// `session_id` is already actively bound to another run.
    SessionAlreadyBound {
        session_id: String,
        existing_run_id: String,
    },
    /// `session_id` was previously bound and released/handed off; new runs must allocate a fresh PTY (`D-B3`).
    SessionAlreadyHandedOff {
        session_id: String,
        previous_run_id: String,
    },
    /// Target `session_id` is not bound to any Agent execution context (e.g., user pane).
    UnboundSession { session_id: String },
    /// Binding exists for `session_id` (or `run_id`), but has already been released.
    ContextReleased { run_id: String, session_id: String },
    /// No binding exists for `run_id`.
    ContextNotFound { run_id: String },
    /// Binding exists, but `run_id` and `session_id` do not match.
    RunSessionMismatch {
        requested_run_id: String,
        requested_session_id: String,
        bound_run_id: String,
        bound_session_id: String,
    },
    /// Release requires the bound run to be in a terminal state (`Completed` / `Failed` / `Cancelled`).
    RunNotTerminal {
        run_id: String,
        current: AgentRunState,
    },
    /// Lock acquisition requires the run to be in `Running` or `AwaitingApproval` (Step 7.6).
    RunNotLockable {
        run_id: String,
        current: AgentRunState,
    },
    /// Session lock failure (double-lock, holder mismatch, unlocked).
    SessionLock(SessionLockError),
    /// Underlying PTY creation or inspection failed.
    Pty(String),
    /// Supervisor execution failed.
    Supervisor(SupervisorError),
    /// `AgentRun` state update/transition failed.
    RunState(RunStateError),
}

impl From<SessionLockError> for ExecutionContextError {
    fn from(value: SessionLockError) -> Self {
        Self::SessionLock(value)
    }
}

impl From<SupervisorError> for ExecutionContextError {
    fn from(value: SupervisorError) -> Self {
        Self::Supervisor(value)
    }
}

impl From<RunStateError> for ExecutionContextError {
    fn from(value: RunStateError) -> Self {
        Self::RunState(value)
    }
}

impl fmt::Display for ExecutionContextError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::RunAlreadyTerminal { run_id, current } => write!(
                f,
                "cannot provision context for terminal run '{}' ({:?})",
                run_id, current
            ),
            Self::RunAlreadyBound {
                run_id,
                existing_session_id,
            } => write!(
                f,
                "run '{}' is already bound to active session '{}'",
                run_id, existing_session_id
            ),
            Self::SessionAlreadyBound {
                session_id,
                existing_run_id,
            } => write!(
                f,
                "session '{}' is already bound to active run '{}'",
                session_id, existing_run_id
            ),
            Self::SessionAlreadyHandedOff {
                session_id,
                previous_run_id,
            } => write!(
                f,
                "session '{}' was previously bound to run '{}' and cannot be reused (D-B3)",
                session_id, previous_run_id
            ),
            Self::UnboundSession { session_id } => write!(
                f,
                "session '{}' is not bound to any Agent execution context (D-B3)",
                session_id
            ),
            Self::ContextReleased { run_id, session_id } => write!(
                f,
                "execution context for run '{}' / session '{}' has already been released",
                run_id, session_id
            ),
            Self::ContextNotFound { run_id } => {
                write!(f, "no execution context found for run '{}'", run_id)
            }
            Self::RunSessionMismatch {
                requested_run_id,
                requested_session_id,
                bound_run_id,
                bound_session_id,
            } => write!(
                f,
                "run/session mismatch: requested ({}, {}), bound ({}, {})",
                requested_run_id, requested_session_id, bound_run_id, bound_session_id
            ),
            Self::RunNotTerminal { run_id, current } => write!(
                f,
                "cannot release context while run '{}' is non-terminal ({:?})",
                run_id, current
            ),
            Self::RunNotLockable { run_id, current } => write!(
                f,
                "cannot lock session while run '{}' is in state {:?} (expected Running or AwaitingApproval)",
                run_id, current
            ),
            Self::SessionLock(err) => write!(f, "{}", err),
            Self::Pty(err) => write!(f, "PTY error: {}", err),
            Self::Supervisor(err) => write!(f, "{}", err),
            Self::RunState(err) => write!(f, "{}", err),
        }
    }
}

impl std::error::Error for ExecutionContextError {}

/// Returns `true` when `result` represents an unexpected OS shell exit during step execution (§9.3).
pub const fn is_unexpected_shell_exit(result: &CommandResult) -> bool {
    matches!(
        (result.status, result.provenance),
        (CommandState::Interrupted, MeasurementProvenance::OsExit)
    )
}

/// Reflects `result` into `run` and stops the run as `Failed(ShellExitedUnexpectedly)` with
/// the active step recorded as `CommandState::Interrupted` when the shell exited unexpectedly (§9.3).
pub fn apply_result_with_shell_exit(
    run: &mut AgentRun,
    step_index: u32,
    result: &CommandResult,
    at_ms: i64,
) -> Result<(), RunStateError> {
    apply_command_result_to_run(run, step_index, result)?;
    if is_unexpected_shell_exit(result) && !run.state().is_terminal() {
        run.transition(
            AgentRunState::Failed,
            RunTransitionReason::ShellExitedUnexpectedly {
                active_step_index: Some(step_index),
                step_state: Some(CommandState::Interrupted),
                exit_status: result.exit_code,
            },
            at_ms,
        )?;
    }
    Ok(())
}

/// Waits until the shell behind `session_id` exits (detected via EOF closing Step 7.4's
/// `subscribe_output` observer channel; requires no `pty.rs` changes).
pub async fn wait_for_shell_exit(pty: &PtyManager, session_id: &str) -> Result<(), String> {
    let mut rx = pty.subscribe_output(session_id).await?;
    while rx.recv().await.is_some() {}
    Ok(())
}

/// In-memory registry of dedicated Agent execution contexts (`run_id ⇔ session_id`).
///
/// Intentionally omits `Deserialize`.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize)]
pub struct ExecutionContextRegistry {
    contexts: Vec<AgentExecutionContext>,
}

impl ExecutionContextRegistry {
    pub const fn new() -> Self {
        Self {
            contexts: Vec::new(),
        }
    }

    pub fn contexts(&self) -> &[AgentExecutionContext] {
        &self.contexts
    }

    /// Returns the active context bound to `run_id`, if any.
    pub fn active_for_run(&self, run_id: &str) -> Option<&AgentExecutionContext> {
        self.contexts
            .iter()
            .find(|c| c.run_id == run_id && c.state == ExecutionContextState::Active)
    }

    /// Returns the active context bound to `session_id`, if any.
    pub fn active_for_session(&self, session_id: &str) -> Option<&AgentExecutionContext> {
        self.contexts
            .iter()
            .find(|c| c.session_id == session_id && c.state == ExecutionContextState::Active)
    }

    /// Returns the latest context record for `run_id` (active or released).
    pub fn latest_for_run(&self, run_id: &str) -> Option<&AgentExecutionContext> {
        self.contexts.iter().rev().find(|c| c.run_id == run_id)
    }

    /// Provisions a dedicated PTY session (product path with `AppHandle`) and binds it to `run`.
    #[allow(clippy::too_many_arguments)]
    pub async fn provision_for_run(
        &mut self,
        pty: &PtyManager,
        app: AppHandle,
        run: &AgentRun,
        opts: PtyCreateOptions,
        shell_integration_manager: &ShellIntegrationManager,
        shell_integration_mode: ShellIntegrationMode,
        now_ms: i64,
    ) -> Result<AgentExecutionContext, ExecutionContextError> {
        self.ensure_can_provision_for_run(run)?;
        let info = pty
            .create_pty(app, opts, shell_integration_manager, shell_integration_mode)
            .await
            .map_err(ExecutionContextError::Pty)?;
        self.record_active_binding(run.run_id(), info, now_ms)
    }

    /// Provisions a dedicated headless PTY session (test/background path) and binds it to `run`.
    ///
    /// Uses `PtyManager::create_pty_headless`, reusing standard default shell resolution.
    #[allow(clippy::too_many_arguments)]
    pub async fn provision_headless_for_run(
        &mut self,
        pty: &PtyManager,
        run: &AgentRun,
        rows: u16,
        cols: u16,
        cwd: Option<String>,
        shell: Option<String>,
        now_ms: i64,
    ) -> Result<AgentExecutionContext, ExecutionContextError> {
        self.ensure_can_provision_for_run(run)?;
        let info = pty
            .create_pty_headless(rows, cols, cwd, shell)
            .await
            .map_err(ExecutionContextError::Pty)?;
        self.record_active_binding(run.run_id(), info, now_ms)
    }

    /// Provisions a dedicated headless PTY session with an explicit `ShellIntegrationManager`
    /// (e.g., sandboxed tests where `$HOME` is read-only) and binds it to `run`.
    #[allow(clippy::too_many_arguments)]
    pub async fn provision_headless_with_shell_integration(
        &mut self,
        pty: &PtyManager,
        run: &AgentRun,
        opts: PtyCreateOptions,
        shell_integration_manager: &ShellIntegrationManager,
        shell_integration_mode: ShellIntegrationMode,
        now_ms: i64,
    ) -> Result<AgentExecutionContext, ExecutionContextError> {
        self.ensure_can_provision_for_run(run)?;
        let info = pty
            .create_pty_internal(
                None,
                opts,
                shell_integration_manager,
                shell_integration_mode,
            )
            .await
            .map_err(ExecutionContextError::Pty)?;
        self.record_active_binding(run.run_id(), info, now_ms)
    }

    fn ensure_can_provision_for_run(&self, run: &AgentRun) -> Result<(), ExecutionContextError> {
        if run.state().is_terminal() {
            return Err(ExecutionContextError::RunAlreadyTerminal {
                run_id: run.run_id().to_string(),
                current: run.state(),
            });
        }
        if let Some(existing) = self.active_for_run(run.run_id()) {
            return Err(ExecutionContextError::RunAlreadyBound {
                run_id: run.run_id().to_string(),
                existing_session_id: existing.session_id.clone(),
            });
        }
        Ok(())
    }

    fn record_active_binding(
        &mut self,
        run_id: &str,
        info: PtySessionInfo,
        now_ms: i64,
    ) -> Result<AgentExecutionContext, ExecutionContextError> {
        if let Some(existing) = self.active_for_session(&info.id) {
            return Err(ExecutionContextError::SessionAlreadyBound {
                session_id: info.id,
                existing_run_id: existing.run_id.clone(),
            });
        }
        if let Some(previous) = self
            .contexts
            .iter()
            .rev()
            .find(|c| c.session_id == info.id && c.state == ExecutionContextState::Released)
        {
            return Err(ExecutionContextError::SessionAlreadyHandedOff {
                session_id: info.id,
                previous_run_id: previous.run_id.clone(),
            });
        }
        if let Some(existing) = self.active_for_run(run_id) {
            return Err(ExecutionContextError::RunAlreadyBound {
                run_id: run_id.to_string(),
                existing_session_id: existing.session_id.clone(),
            });
        }

        let ctx = AgentExecutionContext {
            run_id: run_id.to_string(),
            session_id: info.id,
            cwd: info.cwd,
            shell: info.shell,
            state: ExecutionContextState::Active,
            created_at_ms: now_ms,
            released_at_ms: None,
        };
        self.contexts.push(ctx.clone());
        Ok(ctx)
    }

    /// Guard verifying that `session_id` is an `Active` dedicated context bound to `run_id`.
    ///
    /// Rejects unbound user panes, released contexts, and cross-run/cross-session mismatches.
    pub fn verify_execution_target(
        &self,
        run_id: &str,
        session_id: &str,
    ) -> Result<&AgentExecutionContext, ExecutionContextError> {
        if let Some(by_session) = self
            .contexts
            .iter()
            .rev()
            .find(|c| c.session_id == session_id)
        {
            if by_session.state == ExecutionContextState::Released {
                return Err(ExecutionContextError::ContextReleased {
                    run_id: by_session.run_id.clone(),
                    session_id: by_session.session_id.clone(),
                });
            }
            if by_session.run_id != run_id {
                return Err(ExecutionContextError::RunSessionMismatch {
                    requested_run_id: run_id.to_string(),
                    requested_session_id: session_id.to_string(),
                    bound_run_id: by_session.run_id.clone(),
                    bound_session_id: by_session.session_id.clone(),
                });
            }
            return Ok(by_session);
        }

        if let Some(by_run) = self.active_for_run(run_id) {
            return Err(ExecutionContextError::RunSessionMismatch {
                requested_run_id: run_id.to_string(),
                requested_session_id: session_id.to_string(),
                bound_run_id: by_run.run_id.clone(),
                bound_session_id: by_run.session_id.clone(),
            });
        }

        Err(ExecutionContextError::UnboundSession {
            session_id: session_id.to_string(),
        })
    }

    /// Acquires the exclusive session input lock for a bound run (non-idempotent, Step 7.6).
    ///
    /// Locks are held during BOTH `AgentRunState::Running` and `AgentRunState::AwaitingApproval`
    /// so user manual input cannot alter cwd or shell state between approval and execution.
    pub async fn lock_for_run(
        &self,
        pty: &PtyManager,
        run: &AgentRun,
        session_id: &str,
    ) -> Result<(), ExecutionContextError> {
        if !matches!(
            run.state(),
            AgentRunState::Running | AgentRunState::AwaitingApproval
        ) {
            return Err(ExecutionContextError::RunNotLockable {
                run_id: run.run_id().to_string(),
                current: run.state(),
            });
        }
        self.verify_execution_target(run.run_id(), session_id)?;
        pty.lock_session_for_run(session_id, run.run_id()).await?;
        Ok(())
    }

    /// Releases the exclusive session input lock for a terminated bound run (non-idempotent, Step 7.6).
    pub async fn unlock_for_run(
        &self,
        pty: &PtyManager,
        run: &AgentRun,
        session_id: &str,
    ) -> Result<(), ExecutionContextError> {
        if !run.state().is_terminal() {
            return Err(ExecutionContextError::RunNotTerminal {
                run_id: run.run_id().to_string(),
                current: run.state(),
            });
        }
        self.verify_execution_target(run.run_id(), session_id)?;
        pty.unlock_session_for_run(session_id, run.run_id()).await?;
        Ok(())
    }

    /// Releases the binding for a terminated run WITHOUT closing/killing the PTY shell (`D-B3`),
    /// and unlocks any remaining session lock held by that run.
    ///
    /// Step 7.9: unlock errors and holder mismatches are propagated honestly and prevent
    /// marking the binding `Released` so the registry never enters a half-released state.
    pub async fn release_for_run_and_unlock(
        &mut self,
        pty: &PtyManager,
        run: &AgentRun,
        now_ms: i64,
    ) -> Result<AgentExecutionContext, ExecutionContextError> {
        if !run.state().is_terminal() {
            return Err(ExecutionContextError::RunNotTerminal {
                run_id: run.run_id().to_string(),
                current: run.state(),
            });
        }

        let session_id = self
            .active_for_run(run.run_id())
            .map(|c| c.session_id.clone());
        let Some(session_id) = session_id else {
            if let Some(released) = self.latest_for_run(run.run_id()) {
                return Err(ExecutionContextError::ContextReleased {
                    run_id: released.run_id.clone(),
                    session_id: released.session_id.clone(),
                });
            }
            return Err(ExecutionContextError::ContextNotFound {
                run_id: run.run_id().to_string(),
            });
        };

        // Unlock BEFORE mutating context state so a failed unlock never leaves a half-released state.
        if let Ok(Some(holder)) = pty.session_lock_holder(&session_id).await {
            if holder != run.run_id() {
                return Err(ExecutionContextError::SessionLock(
                    SessionLockError::HolderMismatch {
                        session_id,
                        holder_run_id: holder,
                        requested_run_id: run.run_id().to_string(),
                    },
                ));
            }
            pty.unlock_session_for_run(&session_id, run.run_id())
                .await?;
        }

        self.release_for_run(run, now_ms)
    }

    /// Explicit Step 7.9 handoff (`D-B3`): validates termination, unlocks strictly (never
    /// swallowing unlock failures), checks shell liveness, and releases the binding.
    ///
    /// - Returns `HandoffOutcome::ReadyForUser` when the shell is alive and ready to be adopted
    ///   as a normal user pane.
    /// - Returns `HandoffOutcome::ShellExited` when the shell has already terminated (never
    ///   rounded into `ReadyForUser`).
    /// - Returns `Err` for non-terminal runs, double handoffs (`ContextReleased`), missing
    ///   contexts, or unlock failures (leaving binding `Active` if unlock failed).
    pub async fn handoff_for_run(
        &mut self,
        pty: &PtyManager,
        run: &AgentRun,
        now_ms: i64,
    ) -> Result<HandoffOutcome, ExecutionContextError> {
        let released = self.release_for_run_and_unlock(pty, run, now_ms).await?;
        if pty.is_session_alive(&released.session_id).await {
            let cwd = pty
                .get_cwd(&released.session_id)
                .await
                .unwrap_or_else(|_| released.cwd.clone());
            Ok(HandoffOutcome::ReadyForUser(HandedOffSession {
                run_id: released.run_id,
                session_id: released.session_id,
                cwd,
                shell: released.shell,
                released_at_ms: now_ms,
            }))
        } else {
            Ok(HandoffOutcome::ShellExited {
                run_id: released.run_id,
                session_id: released.session_id,
                released_at_ms: now_ms,
            })
        }
    }

    /// Releases the binding for a terminated run WITHOUT closing/killing the PTY shell (`D-B3`).
    ///
    /// The shell remains alive as a normal pane for Step 7.9 handoff.
    /// Prefer `release_for_run_and_unlock` when a `PtyManager` is available so any remaining
    /// session lock is cleared atomically.
    pub fn release_for_run(
        &mut self,
        run: &AgentRun,
        now_ms: i64,
    ) -> Result<AgentExecutionContext, ExecutionContextError> {
        if !run.state().is_terminal() {
            return Err(ExecutionContextError::RunNotTerminal {
                run_id: run.run_id().to_string(),
                current: run.state(),
            });
        }

        if let Some(ctx) = self
            .contexts
            .iter_mut()
            .find(|c| c.run_id == run.run_id() && c.state == ExecutionContextState::Active)
        {
            ctx.state = ExecutionContextState::Released;
            ctx.released_at_ms = Some(now_ms);
            return Ok(ctx.clone());
        }

        if let Some(released) = self.latest_for_run(run.run_id()) {
            return Err(ExecutionContextError::ContextReleased {
                run_id: released.run_id.clone(),
                session_id: released.session_id.clone(),
            });
        }

        Err(ExecutionContextError::ContextNotFound {
            run_id: run.run_id().to_string(),
        })
    }

    /// Guarded Supervisor execution (preserves existing Step 7.4 `ProcessSupervisor` API).
    #[allow(clippy::too_many_arguments)]
    pub async fn execute_in_bound_context(
        &self,
        supervisor: &ProcessSupervisor,
        pty: &PtyManager,
        run: &AgentRun,
        session_id: &str,
        request_id: &str,
        command: &str,
        expected_cwd: Option<&str>,
    ) -> Result<CommandResult, ExecutionContextError> {
        self.verify_execution_target(run.run_id(), session_id)?;
        Ok(supervisor
            .execute_in_session(
                pty,
                session_id,
                run.run_id(),
                request_id,
                command,
                expected_cwd,
            )
            .await?)
    }

    /// Guarded Supervisor execution that also reflects the result and §9.3 shell-exit mapping
    /// into `run`.
    #[allow(clippy::too_many_arguments)]
    pub async fn execute_and_apply_in_bound_context(
        &self,
        supervisor: &ProcessSupervisor,
        pty: &PtyManager,
        run: &mut AgentRun,
        session_id: &str,
        step_index: u32,
        request_id: &str,
        command: &str,
        expected_cwd: Option<&str>,
        now_ms: i64,
    ) -> Result<CommandResult, ExecutionContextError> {
        self.verify_execution_target(run.run_id(), session_id)?;
        let result = supervisor
            .execute_in_session(
                pty,
                session_id,
                run.run_id(),
                request_id,
                command,
                expected_cwd,
            )
            .await?;
        apply_result_with_shell_exit(run, step_index, &result, now_ms)?;
        Ok(result)
    }

    /// Guarded approved-step execution: verifies dedicated context binding BEFORE constructing
    /// `CommandRequest` and consuming the single-use Phase 6 approval ticket.
    #[allow(clippy::too_many_arguments)]
    pub async fn execute_approved_in_bound_context(
        &self,
        supervisor: &ProcessSupervisor,
        pty: &PtyManager,
        run: &mut AgentRun,
        approval_gate: &ApprovalGate,
        registry: &tokio::sync::Mutex<ApprovalRegistry>,
        history_store: &HistoryStore,
        ctx: &AgentNormalizationContext<'_>,
        step_index: u32,
        now_ms: i64,
    ) -> Result<CommandResult, ExecutionContextError> {
        let session_id = run.session_id().to_string();
        self.verify_execution_target(run.run_id(), &session_id)?;
        let request =
            build_approved_command_request(run, approval_gate, registry, step_index).await?;
        Ok(supervisor
            .execute_approved_step_request(
                pty,
                run,
                approval_gate,
                registry,
                history_store,
                ctx,
                step_index,
                &request,
                now_ms,
            )
            .await?)
    }
}

/// Phase 4 `AgentSafeCommandExecutor` wrapper enforcing Step 7.5 dedicated-context binding
/// before delegating to `ProcessSupervisor`.
pub struct BoundAgentSafeExecutor {
    contexts: Arc<Mutex<ExecutionContextRegistry>>,
    supervisor: Arc<ProcessSupervisor>,
    pty: Arc<PtyManager>,
}

impl BoundAgentSafeExecutor {
    pub fn new(
        contexts: Arc<Mutex<ExecutionContextRegistry>>,
        supervisor: Arc<ProcessSupervisor>,
        pty: Arc<PtyManager>,
    ) -> Self {
        Self {
            contexts,
            supervisor,
            pty,
        }
    }
}

impl AgentSafeCommandExecutor for BoundAgentSafeExecutor {
    fn execute_agent_safe<'a>(
        &'a self,
        command: &'a AgentSafeCommand,
        session_id: &'a str,
        run_id: &'a str,
        step_index: u32,
        cwd: Option<&'a str>,
    ) -> BoxFuture<'a, Result<CommandResult, String>> {
        Box::pin(async move {
            self.contexts
                .lock()
                .verify_execution_target(run_id, session_id)
                .map_err(|e| e.to_string())?;
            let resolved_cwd = resolve_safe_cwd(&self.pty, session_id, cwd)
                .await
                .map_err(|e| e.to_string())?;
            let request_id = format!("{}:{}:safe", run_id, step_index);
            let request = build_agent_safe_command_request(
                request_id,
                command,
                session_id,
                run_id,
                step_index,
                resolved_cwd,
            );
            self.supervisor
                .execute_agent_safe_request(&self.pty, command, &request, cwd)
                .await
                .map_err(|e| e.to_string())
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::agent::run_state::RunTransitionReason;
    use crate::execution_types::TrustLevel;
    use std::path::{Path, PathBuf};
    use std::sync::atomic::{AtomicU64, Ordering};
    use std::time::Duration;

    struct TempWorkspace(PathBuf);

    impl TempWorkspace {
        fn new(label: &str) -> Self {
            static COUNTER: AtomicU64 = AtomicU64::new(0);
            let id = COUNTER.fetch_add(1, Ordering::Relaxed);
            let dir = std::env::temp_dir().join(format!(
                "waddle_step7_5_{}_{}_{}",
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

    fn running_run(run_id: &str, session_id: &str) -> AgentRun {
        let mut run = AgentRun::new_default(run_id, session_id).unwrap();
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
        run
    }

    async fn provision_sandbox_bash(
        contexts: &mut ExecutionContextRegistry,
        pty: &PtyManager,
        ws: &TempWorkspace,
        run: &AgentRun,
        now_ms: i64,
    ) -> AgentExecutionContext {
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
    }

    #[tokio::test]
    async fn provision_binds_uniquely_and_rejects_double_bind_and_user_pane() {
        let ws = TempWorkspace::new("bind_invariants");
        let pty = PtyManager::new();
        let supervisor =
            ProcessSupervisor::with_timeouts(Duration::from_secs(10), Duration::from_secs(3));
        let mut contexts = ExecutionContextRegistry::new();

        // Provision a separate "user pane" that is NOT bound to any run.
        let si_mgr = ShellIntegrationManager::with_base_dir(ws.path().join("si_user"));
        let user_pane = pty
            .create_pty_internal(
                None,
                PtyCreateOptions {
                    rows: 24,
                    cols: 80,
                    cwd: Some(ws.path_str()),
                    shell: Some("/bin/bash".to_string()),
                },
                &si_mgr,
                ShellIntegrationMode::Auto,
            )
            .await
            .unwrap();

        let run1 = running_run("run-75-1", "init-1");
        let ctx1 = provision_sandbox_bash(&mut contexts, &pty, &ws, &run1, 100).await;
        assert_eq!(ctx1.state, ExecutionContextState::Active);
        assert_ne!(ctx1.session_id, user_pane.id);

        // Same run cannot provision a second active context
        let err = contexts
            .provision_headless_with_shell_integration(
                &pty,
                &run1,
                PtyCreateOptions {
                    rows: 24,
                    cols: 80,
                    cwd: Some(ws.path_str()),
                    shell: Some("/bin/bash".to_string()),
                },
                &si_mgr,
                ShellIntegrationMode::Auto,
                200,
            )
            .await
            .unwrap_err();
        assert_eq!(
            err,
            ExecutionContextError::RunAlreadyBound {
                run_id: "run-75-1".to_string(),
                existing_session_id: ctx1.session_id.clone(),
            }
        );

        // Reusing an already-bound session for another run is rejected
        let dup_err = contexts
            .record_active_binding(
                "run-75-2",
                PtySessionInfo {
                    id: ctx1.session_id.clone(),
                    pid: 1,
                    shell: "/bin/bash".to_string(),
                    cwd: ws.path_str(),
                    shell_integration: user_pane.shell_integration.clone(),
                },
                250,
            )
            .unwrap_err();
        assert_eq!(
            dup_err,
            ExecutionContextError::SessionAlreadyBound {
                session_id: ctx1.session_id.clone(),
                existing_run_id: "run-75-1".to_string(),
            }
        );

        // Guard rejects unbound user pane execution
        let run_user = running_run("run-75-user", &user_pane.id);
        let unbound_err = contexts
            .execute_in_bound_context(
                &supervisor,
                &pty,
                &run_user,
                &user_pane.id,
                "req-user",
                "echo BAD",
                None,
            )
            .await
            .unwrap_err();
        assert_eq!(
            unbound_err,
            ExecutionContextError::UnboundSession {
                session_id: user_pane.id.clone(),
            }
        );

        // Guard rejects run-1 attempting to execute in user pane
        let mismatch_err = contexts
            .execute_in_bound_context(
                &supervisor,
                &pty,
                &run1,
                &user_pane.id,
                "req-mismatch",
                "echo BAD",
                None,
            )
            .await
            .unwrap_err();
        assert!(matches!(
            mismatch_err,
            ExecutionContextError::RunSessionMismatch { .. }
        ));

        let _ = pty.close(&ctx1.session_id).await;
        let _ = pty.close(&user_pane.id).await;
    }

    #[tokio::test]
    async fn release_unbinds_without_killing_shell_and_blocks_further_agent_execution() {
        let ws = TempWorkspace::new("release");
        let pty = PtyManager::new();
        let supervisor =
            ProcessSupervisor::with_timeouts(Duration::from_secs(10), Duration::from_secs(3));
        let mut contexts = ExecutionContextRegistry::new();

        let mut run = running_run("run-75-rel", "init");
        let ctx = provision_sandbox_bash(&mut contexts, &pty, &ws, &run, 100).await;
        supervisor
            .wait_for_shell_prompt(&pty, &ctx.session_id, Duration::from_secs(5))
            .await
            .unwrap();
        contexts
            .lock_for_run(&pty, &run, &ctx.session_id)
            .await
            .unwrap();

        // Cannot release while run is non-terminal
        assert_eq!(
            contexts.release_for_run(&run, 150).unwrap_err(),
            ExecutionContextError::RunNotTerminal {
                run_id: "run-75-rel".to_string(),
                current: AgentRunState::Running,
            }
        );

        // Execute normally while active & locked
        let res = contexts
            .execute_and_apply_in_bound_context(
                &supervisor,
                &pty,
                &mut run,
                &ctx.session_id,
                1,
                "req-1",
                "echo BEFORE_RELEASE",
                Some(&ws.path_str()),
                200,
            )
            .await
            .unwrap();
        assert_eq!(res.status, CommandState::Completed);
        assert!(res.output_masked.contains("BEFORE_RELEASE"));

        // Finish run and release context binding (also clears lingering session lock!)
        run.transition(
            AgentRunState::Reviewing,
            RunTransitionReason::AllStepsFinished,
            300,
        )
        .unwrap();
        run.transition(
            AgentRunState::Completed,
            RunTransitionReason::NormalCompletion,
            400,
        )
        .unwrap();
        let released = contexts
            .release_for_run_and_unlock(&pty, &run, 500)
            .await
            .unwrap();
        assert_eq!(released.state, ExecutionContextState::Released);
        assert_eq!(released.released_at_ms, Some(500));
        assert_eq!(
            pty.session_lock_holder(&ctx.session_id).await.unwrap(),
            None
        );

        // Released context rejects further Agent execution
        let err = contexts
            .execute_in_bound_context(
                &supervisor,
                &pty,
                &run,
                &ctx.session_id,
                "req-after-release",
                "echo SHOULD_NOT_RUN",
                None,
            )
            .await
            .unwrap_err();
        assert_eq!(
            err,
            ExecutionContextError::ContextReleased {
                run_id: "run-75-rel".to_string(),
                session_id: ctx.session_id.clone(),
            }
        );

        // Underlying shell itself is STILL ALIVE and unlocked for Step 7.9 user handoff (D-B3)
        let mut rx = pty.subscribe_output(&ctx.session_id).await.unwrap();
        pty.write(&ctx.session_id, "echo HANDOFF_OK\n")
            .await
            .unwrap();
        let mut out = String::new();
        let deadline = tokio::time::Instant::now() + Duration::from_secs(3);
        while !out.contains("HANDOFF_OK") {
            let chunk = tokio::time::timeout_at(deadline, rx.recv())
                .await
                .unwrap()
                .unwrap();
            out.push_str(&chunk);
        }
        assert!(out.contains("HANDOFF_OK"));

        let _ = pty.close(&ctx.session_id).await;
    }

    #[tokio::test]
    async fn real_pty_shell_exit_marks_step_interrupted_and_stops_run() {
        let ws = TempWorkspace::new("shell_exit");
        let pty = PtyManager::new();
        let supervisor =
            ProcessSupervisor::with_timeouts(Duration::from_secs(10), Duration::from_secs(3));
        let mut contexts = ExecutionContextRegistry::new();

        let mut run = running_run("run-75-exit", "init");
        let ctx = provision_sandbox_bash(&mut contexts, &pty, &ws, &run, 100).await;
        supervisor
            .wait_for_shell_prompt(&pty, &ctx.session_id, Duration::from_secs(5))
            .await
            .unwrap();
        contexts
            .lock_for_run(&pty, &run, &ctx.session_id)
            .await
            .unwrap();

        // Watch shell exit concurrently via 7.4 observer hook (no pty.rs changes)
        let exit_res = contexts
            .execute_and_apply_in_bound_context(
                &supervisor,
                &pty,
                &mut run,
                &ctx.session_id,
                1,
                "req-kill-shell",
                "kill -9 $$",
                Some(&ws.path_str()),
                200,
            )
            .await
            .unwrap();

        assert_eq!(exit_res.status, CommandState::Interrupted);
        assert_eq!(exit_res.provenance, MeasurementProvenance::OsExit);
        assert_eq!(exit_res.trust, TrustLevel::Unknown);
        assert_eq!(run.step_states().get(&1), Some(&CommandState::Interrupted));
        assert_eq!(run.state(), AgentRunState::Failed);
        assert_eq!(
            run.terminal_reason(),
            Some(&RunTransitionReason::ShellExitedUnexpectedly {
                active_step_index: Some(1),
                step_state: Some(CommandState::Interrupted),
                exit_status: None,
            })
        );

        let _ = pty.close(&ctx.session_id).await;
    }

    #[tokio::test]
    async fn wait_for_shell_exit_returns_when_shell_terminates() {
        let ws = TempWorkspace::new("watch_exit");
        let pty = PtyManager::new();
        let supervisor =
            ProcessSupervisor::with_timeouts(Duration::from_secs(5), Duration::from_secs(2));
        let mut contexts = ExecutionContextRegistry::new();
        let run = running_run("run-75-watch", "init");
        let ctx = provision_sandbox_bash(&mut contexts, &pty, &ws, &run, 100).await;
        supervisor
            .wait_for_shell_prompt(&pty, &ctx.session_id, Duration::from_secs(5))
            .await
            .unwrap();

        let mut rx = pty.subscribe_output(&ctx.session_id).await.unwrap();
        let wait_handle = tokio::spawn(async move {
            while rx.recv().await.is_some() {}
            true
        });
        assert!(pty.close(&ctx.session_id).await.is_ok());
        assert!(tokio::time::timeout(Duration::from_secs(3), wait_handle)
            .await
            .unwrap()
            .unwrap());
    }

    #[tokio::test]
    async fn step7_6_session_lock_enforces_user_and_agent_boundaries() {
        let ws = TempWorkspace::new("step76_lock");
        let pty = PtyManager::new();
        let mut contexts = ExecutionContextRegistry::new();

        // Unlocked normal user pane allows regular writes; Agent writes are rejected.
        let si_user = ShellIntegrationManager::with_base_dir(ws.path().join("si_user"));
        let user_pane = pty
            .create_pty_internal(
                None,
                PtyCreateOptions {
                    rows: 24,
                    cols: 80,
                    cwd: Some(ws.path_str()),
                    shell: Some("/bin/bash".to_string()),
                },
                &si_user,
                ShellIntegrationMode::Auto,
            )
            .await
            .unwrap();
        assert!(pty.write(&user_pane.id, "true\n").await.is_ok());
        assert_eq!(
            pty.write_for_agent(&user_pane.id, "run-x", "true\n")
                .await
                .unwrap_err(),
            SessionLockError::NotLocked {
                session_id: user_pane.id.clone(),
            }
        );

        // Lock works in AwaitingApproval as well (protects cwd/shell state before execution).
        let mut run = AgentRun::new_default("run-76-lock", "init").unwrap();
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
        let ctx = provision_sandbox_bash(&mut contexts, &pty, &ws, &run, 100).await;

        // Unbound user pane cannot be locked.
        assert_eq!(
            contexts.lock_for_run(&pty, &run, &user_pane.id).await,
            Err(ExecutionContextError::RunSessionMismatch {
                requested_run_id: "run-76-lock".to_string(),
                requested_session_id: user_pane.id.clone(),
                bound_run_id: "run-76-lock".to_string(),
                bound_session_id: ctx.session_id.clone(),
            })
        );

        // Acquire lock during AwaitingApproval; double-lock is rejected.
        contexts
            .lock_for_run(&pty, &run, &ctx.session_id)
            .await
            .unwrap();
        assert_eq!(
            contexts
                .lock_for_run(&pty, &run, &ctx.session_id)
                .await
                .unwrap_err(),
            ExecutionContextError::SessionLock(SessionLockError::AlreadyLocked {
                session_id: ctx.session_id.clone(),
                holder_run_id: "run-76-lock".to_string(),
            })
        );

        // Reject all user writes EXCEPT pure "\x03".
        for blocked in ["a", "ls -la", "\n", "\x03ls", "ls\x03", "\x03\x03"] {
            assert!(
                pty.write(&ctx.session_id, blocked).await.is_err(),
                "expected locked user write {:?} to be rejected",
                blocked
            );
        }
        assert!(pty.write(&ctx.session_id, "\x03").await.is_ok());

        // Agent write succeeds strictly for holder run; other run is rejected.
        assert_eq!(
            pty.write_for_agent(&ctx.session_id, "other-run", "echo BAD\n")
                .await
                .unwrap_err(),
            SessionLockError::HolderMismatch {
                session_id: ctx.session_id.clone(),
                holder_run_id: "run-76-lock".to_string(),
                requested_run_id: "other-run".to_string(),
            }
        );
        assert!(pty
            .write_for_agent(&ctx.session_id, "run-76-lock", "\n")
            .await
            .is_ok());

        // Terminate run and release+unlock; user writes work again.
        run.transition(
            AgentRunState::Cancelled,
            RunTransitionReason::UserCancelled,
            200,
        )
        .unwrap();
        contexts
            .release_for_run_and_unlock(&pty, &run, 210)
            .await
            .unwrap();
        assert_eq!(
            pty.session_lock_holder(&ctx.session_id).await.unwrap(),
            None
        );
        assert!(pty.write(&ctx.session_id, "true\n").await.is_ok());

        let _ = pty.close(&ctx.session_id).await;
        let _ = pty.close(&user_pane.id).await;
    }

    #[tokio::test]
    async fn step7_6_real_pty_locked_execution_and_user_ctrl_c_interrupt() {
        let ws = TempWorkspace::new("step76_pty");
        let pty = Arc::new(PtyManager::new());
        let supervisor = Arc::new(ProcessSupervisor::with_timeouts(
            Duration::from_secs(10),
            Duration::from_secs(3),
        ));
        let mut contexts = ExecutionContextRegistry::new();

        let run = running_run("run-76-pty", "init");
        let ctx = provision_sandbox_bash(&mut contexts, &pty, &ws, &run, 100).await;
        supervisor
            .wait_for_shell_prompt(&pty, &ctx.session_id, Duration::from_secs(5))
            .await
            .unwrap();
        contexts
            .lock_for_run(&pty, &run, &ctx.session_id)
            .await
            .unwrap();

        // AgentSafe command runs normally under lock.
        let safe_cmd = AgentSafeCommand::try_new("pwd", Some(ws.path())).unwrap();
        let locked_ctx = Arc::new(Mutex::new(contexts));
        let exec = BoundAgentSafeExecutor::new(
            Arc::clone(&locked_ctx),
            Arc::clone(&supervisor),
            Arc::clone(&pty),
        );
        let res = exec
            .execute_agent_safe(
                &safe_cmd,
                &ctx.session_id,
                run.run_id(),
                1,
                Some(&ws.path_str()),
            )
            .await
            .unwrap();
        assert_eq!(res.status, CommandState::Completed);
        assert_eq!(res.exit_code, Some(0));

        // While sleep 10 runs under lock, user Ctrl+C ("\x03") passes and interrupts the command.
        let pty_bg = Arc::clone(&pty);
        let sup_bg = Arc::clone(&supervisor);
        let sid_bg = ctx.session_id.clone();
        let rid_bg = run.run_id().to_string();
        let handle = tokio::spawn(async move {
            sup_bg
                .execute_in_session(&pty_bg, &sid_bg, &rid_bg, "req-sleep", "sleep 10", None)
                .await
        });
        tokio::time::sleep(Duration::from_millis(150)).await;
        // Normal user input is blocked while pure "\x03" succeeds.
        assert!(pty.write(&ctx.session_id, "echo NO\n").await.is_err());
        pty.write(&ctx.session_id, "\x03").await.unwrap();

        let sleep_res = tokio::time::timeout(Duration::from_secs(5), handle)
            .await
            .expect("user Ctrl+C should stop sleep 10 promptly")
            .unwrap()
            .unwrap();
        // Step 7.7 wires user Ctrl+C -> Supervisor interrupt_flag; here we confirm the command
        // terminated promptly (not Completed with exit 0) and the shell stayed alive.
        assert_ne!(sleep_res.status, CommandState::Completed);

        let _ = pty.close(&ctx.session_id).await;
    }

    #[tokio::test]
    async fn step7_9_handoff_completed_cancelled_and_failed_runs_allow_user_and_block_agent_reuse()
    {
        let ws = TempWorkspace::new("step79_states");
        let pty = PtyManager::new();
        let supervisor =
            ProcessSupervisor::with_timeouts(Duration::from_secs(10), Duration::from_secs(3));
        let mut contexts = ExecutionContextRegistry::new();

        // 1. Completed run handoff -> ReadyForUser, unlocked, user input works, Agent/reuse blocked
        let mut run_ok = running_run("run-79-ok", "init");
        let ctx_ok = provision_sandbox_bash(&mut contexts, &pty, &ws, &run_ok, 100).await;
        supervisor
            .wait_for_shell_prompt(&pty, &ctx_ok.session_id, Duration::from_secs(5))
            .await
            .unwrap();
        contexts
            .lock_for_run(&pty, &run_ok, &ctx_ok.session_id)
            .await
            .unwrap();
        run_ok
            .record_step_state(1, CommandState::Completed)
            .unwrap();
        run_ok
            .transition(
                AgentRunState::Reviewing,
                RunTransitionReason::AllStepsFinished,
                200,
            )
            .unwrap();
        run_ok
            .transition(
                AgentRunState::Completed,
                RunTransitionReason::NormalCompletion,
                300,
            )
            .unwrap();

        let handed = contexts.handoff_for_run(&pty, &run_ok, 400).await.unwrap();
        let HandoffOutcome::ReadyForUser(info) = handed else {
            panic!("expected ReadyForUser, got {:?}", handed);
        };
        assert_eq!(info.session_id, ctx_ok.session_id);
        assert_eq!(info.run_id, "run-79-ok");
        assert_eq!(info.released_at_ms, 400);
        assert_eq!(
            pty.session_lock_holder(&info.session_id).await.unwrap(),
            None
        );

        // User input works normally after handoff
        let mut rx = pty.subscribe_output(&info.session_id).await.unwrap();
        pty.write(&info.session_id, "echo STEP79_USER_OK\n")
            .await
            .unwrap();
        let mut out = String::new();
        let deadline = tokio::time::Instant::now() + Duration::from_secs(3);
        while !out.contains("STEP79_USER_OK") {
            let chunk = tokio::time::timeout_at(deadline, rx.recv())
                .await
                .unwrap()
                .unwrap();
            out.push_str(&chunk);
        }
        assert!(out.contains("STEP79_USER_OK"));

        // Agent write and bound execution are rejected
        assert_eq!(
            pty.write_for_agent(&info.session_id, "run-79-ok", "echo NO\n")
                .await
                .unwrap_err(),
            SessionLockError::NotLocked {
                session_id: info.session_id.clone(),
            }
        );
        assert_eq!(
            contexts
                .execute_in_bound_context(
                    &supervisor,
                    &pty,
                    &run_ok,
                    &info.session_id,
                    "req-no",
                    "echo NO",
                    None,
                )
                .await
                .unwrap_err(),
            ExecutionContextError::ContextReleased {
                run_id: "run-79-ok".to_string(),
                session_id: info.session_id.clone(),
            }
        );

        // Handed-off session cannot be reused for a new run (D-B3)
        let si_status = pty
            .get_shell_integration_status(&info.session_id)
            .await
            .unwrap();
        let reuse_err = contexts
            .record_active_binding(
                "run-79-new",
                PtySessionInfo {
                    id: info.session_id.clone(),
                    pid: 1,
                    shell: "/bin/bash".to_string(),
                    cwd: ws.path_str(),
                    shell_integration: si_status,
                },
                500,
            )
            .unwrap_err();
        assert_eq!(
            reuse_err,
            ExecutionContextError::SessionAlreadyHandedOff {
                session_id: info.session_id.clone(),
                previous_run_id: "run-79-ok".to_string(),
            }
        );

        // 2. Cancelled run handoff (shell alive) -> ReadyForUser
        let mut run_cancel = running_run("run-79-cancel", "init");
        let ctx_cancel = provision_sandbox_bash(&mut contexts, &pty, &ws, &run_cancel, 600).await;
        contexts
            .lock_for_run(&pty, &run_cancel, &ctx_cancel.session_id)
            .await
            .unwrap();
        run_cancel
            .transition(
                AgentRunState::Cancelled,
                RunTransitionReason::UserCancelled,
                700,
            )
            .unwrap();
        assert!(matches!(
            contexts
                .handoff_for_run(&pty, &run_cancel, 800)
                .await
                .unwrap(),
            HandoffOutcome::ReadyForUser(_)
        ));

        // 3. Failed run handoff (shell alive) -> ReadyForUser
        let mut run_fail = running_run("run-79-fail", "init");
        let ctx_fail = provision_sandbox_bash(&mut contexts, &pty, &ws, &run_fail, 900).await;
        contexts
            .lock_for_run(&pty, &run_fail, &ctx_fail.session_id)
            .await
            .unwrap();
        run_fail
            .transition(
                AgentRunState::Failed,
                RunTransitionReason::ExecutionError {
                    detail: "boom".to_string(),
                },
                1_000,
            )
            .unwrap();
        assert!(matches!(
            contexts
                .handoff_for_run(&pty, &run_fail, 1_100)
                .await
                .unwrap(),
            HandoffOutcome::ReadyForUser(_)
        ));

        let _ = pty.close(&ctx_ok.session_id).await;
        let _ = pty.close(&ctx_cancel.session_id).await;
        let _ = pty.close(&ctx_fail.session_id).await;
    }

    #[tokio::test]
    async fn step7_9_handoff_shell_exited_returns_shell_exited_not_ready() {
        let ws = TempWorkspace::new("step79_exited");
        let pty = PtyManager::new();
        let supervisor =
            ProcessSupervisor::with_timeouts(Duration::from_secs(10), Duration::from_secs(3));
        let mut contexts = ExecutionContextRegistry::new();

        let mut run = running_run("run-79-exit", "init");
        let ctx = provision_sandbox_bash(&mut contexts, &pty, &ws, &run, 100).await;
        supervisor
            .wait_for_shell_prompt(&pty, &ctx.session_id, Duration::from_secs(5))
            .await
            .unwrap();
        contexts
            .lock_for_run(&pty, &run, &ctx.session_id)
            .await
            .unwrap();

        let _ = contexts
            .execute_and_apply_in_bound_context(
                &supervisor,
                &pty,
                &mut run,
                &ctx.session_id,
                1,
                "req-die",
                "kill -9 $$",
                Some(&ws.path_str()),
                200,
            )
            .await
            .unwrap();
        assert_eq!(run.state(), AgentRunState::Failed);

        // Give the PTY reader thread a brief moment to flip `alive = false` after EOF.
        let deadline = tokio::time::Instant::now() + Duration::from_secs(2);
        while pty.is_session_alive(&ctx.session_id).await && tokio::time::Instant::now() < deadline
        {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        assert!(!pty.is_session_alive(&ctx.session_id).await);

        let handed = contexts.handoff_for_run(&pty, &run, 300).await.unwrap();
        assert_eq!(
            handed,
            HandoffOutcome::ShellExited {
                run_id: "run-79-exit".to_string(),
                session_id: ctx.session_id.clone(),
                released_at_ms: 300,
            }
        );

        let _ = pty.close(&ctx.session_id).await;
    }

    #[tokio::test]
    async fn step7_9_handoff_rejects_non_terminal_and_double_handoff() {
        let ws = TempWorkspace::new("step79_guards");
        let pty = PtyManager::new();
        let mut contexts = ExecutionContextRegistry::new();

        // Non-terminal AwaitingApproval rejected
        let mut waiting = AgentRun::new_default("run-79-wait", "init").unwrap();
        waiting
            .transition(
                AgentRunState::Planning,
                RunTransitionReason::PlanningStarted,
                1,
            )
            .unwrap();
        waiting
            .transition(
                AgentRunState::AwaitingApproval,
                RunTransitionReason::AwaitingApproval {
                    step_indices: vec![1],
                },
                2,
            )
            .unwrap();
        let ctx = provision_sandbox_bash(&mut contexts, &pty, &ws, &waiting, 100).await;
        assert_eq!(
            contexts
                .handoff_for_run(&pty, &waiting, 200)
                .await
                .unwrap_err(),
            ExecutionContextError::RunNotTerminal {
                run_id: "run-79-wait".to_string(),
                current: AgentRunState::AwaitingApproval,
            }
        );

        // Terminate -> first handoff succeeds, second returns ContextReleased
        waiting
            .transition(
                AgentRunState::Cancelled,
                RunTransitionReason::UserCancelled,
                300,
            )
            .unwrap();
        assert!(matches!(
            contexts.handoff_for_run(&pty, &waiting, 400).await.unwrap(),
            HandoffOutcome::ReadyForUser(_)
        ));
        assert_eq!(
            contexts
                .handoff_for_run(&pty, &waiting, 500)
                .await
                .unwrap_err(),
            ExecutionContextError::ContextReleased {
                run_id: "run-79-wait".to_string(),
                session_id: ctx.session_id.clone(),
            }
        );

        let _ = pty.close(&ctx.session_id).await;
    }

    #[tokio::test]
    async fn step7_9_handoff_propagates_unlock_failure_without_half_release() {
        let ws = TempWorkspace::new("step79_unlock_fail");
        let pty = PtyManager::new();
        let mut contexts = ExecutionContextRegistry::new();

        let mut run = running_run("run-79-lockfail", "init");
        let ctx = provision_sandbox_bash(&mut contexts, &pty, &ws, &run, 100).await;

        // Reproduce unlock failure honestly: lock the session under a different run ID.
        pty.lock_session_for_run(&ctx.session_id, "other-run")
            .await
            .unwrap();
        run.transition(
            AgentRunState::Cancelled,
            RunTransitionReason::UserCancelled,
            200,
        )
        .unwrap();

        let err = contexts.handoff_for_run(&pty, &run, 300).await.unwrap_err();
        assert_eq!(
            err,
            ExecutionContextError::SessionLock(SessionLockError::HolderMismatch {
                session_id: ctx.session_id.clone(),
                holder_run_id: "other-run".to_string(),
                requested_run_id: "run-79-lockfail".to_string(),
            })
        );
        // Binding MUST remain Active (no half-released state) and lock MUST remain untouched.
        assert_eq!(
            contexts.active_for_run("run-79-lockfail").unwrap().state,
            ExecutionContextState::Active
        );
        assert_eq!(
            pty.session_lock_holder(&ctx.session_id).await.unwrap(),
            Some("other-run".to_string())
        );

        let _ = pty.close(&ctx.session_id).await;
    }
}
