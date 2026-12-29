//! Phase 8 Step 8.0: Agent Run IPC Registry & Background Driver (`D-P8-02`).
//!
//! Bridges Phase 7 wired execution (`run_wiring`, `cancellation`, `execution_context`,
//! `process_supervisor`, `approval_gate`) into Tauri `AppState` so UI (Step 8.3) only needs
//! to call 4 IPC commands and pull `AgentRunSnapshot`:
//! - `agent_start_run`
//! - `agent_resume_run`
//! - `agent_cancel_run`
//! - `agent_get_run_snapshot`
//!
//! Design invariants:
//! - **Single source of truth for approvals (`D-A3`)**: reuses `AppState`'s existing
//!   `ApprovalRegistry` (`Arc<tokio::sync::Mutex<ApprovalRegistry>>`); never duplicates
//!   approval state inside `AgentRunRegistry`.
//! - **Shared runtime guards**: `ProcessSupervisor` (`Arc`) and `ExecutionContextRegistry`
//!   (`Arc<parking_lot::Mutex<_>>`) are shared across all runs so per-session serialization
//!   and global 1:1 `run_id <-> session_id` uniqueness (`D-B3`) hold across concurrent runs.
//! - **Pull-first with minimal milestone events**: `agent_get_run_snapshot` reads a cached
//!   `AgentRunSnapshot` without blocking on the background execution mutex. Only 3 milestone
//!   events are emitted with `{ run_id }` payload (`agent-run-awaiting-approval`,
//!   `agent-run-completed`, `agent-run-failed`). Dropping all events never loses state.
//! - **Non-forgeable IPC boundary**: output DTOs derive `Serialize` only (never `Deserialize`).
//!   `AgentStartRunRequest` accepts strictly user prompt + workspace/cwd/shell hints.
//! - **Bounded terminal retention**: terminal runs stay queryable for snapshot retrieval;
//!   oldest terminal entries are evicted only when total retained runs exceed
//!   `MAX_RETAINED_AGENT_RUNS` (64). Active non-terminal runs are never evicted.

use crate::agent::approval_gate::{
    ApprovalGate, ApprovalGateReadiness, ApprovalStepBinding, ApprovalSubmissionSpec,
};
use crate::agent::cancellation::cancel_run;
use crate::agent::delegation::{
    AiBackendDelegationDriver, DelegationConfig, DelegationDriver, DelegationInput,
};
use crate::agent::execution_context::ExecutionContextRegistry;
use crate::agent::plan_manager::{
    approval_required_step_indices, expand_multi_command_approval_steps, ManagedTaskPlan,
};
use crate::agent::process_supervisor::ProcessSupervisor;
use crate::agent::request_analysis::RequestAnalysisResult;
use crate::agent::run_state::{AgentRun, AgentRunState, RunTransitionReason};
use crate::agent::run_wiring::{
    build_non_executed_outcome_from_registry_or_plan, format_plan_stop_reason,
    resume_wired_run_after_approvals_with_cancel, start_wired_run_with_cancel, RunExecutionOutcome,
    RunRuntimeHandles, RunStartOutcome, RunWiringError,
};
use crate::agent::task_planner::{PlanStatus, PlannedStepGate, TaskPlan};
use crate::agent::types::AgentModelRouting;
use crate::agent_review::approval::ApprovalRegistry;
use crate::agent_review::normalization::AgentNormalizationContext;
use crate::ai_backend::{AiBackend, CapabilityRegistry};
use crate::execution_types::{CommandResult, CommandState};
use crate::history_store::HistoryStore;
use crate::pty::PtyManager;
use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::fmt;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

/// Maximum number of runs retained in `AgentRunRegistry` before evicting oldest terminal runs.
pub const MAX_RETAINED_AGENT_RUNS: usize = 64;

/// Milestone Tauri event emitted when a run enters `AwaitingApproval` (payload: `{ run_id }`).
pub const EVENT_AGENT_RUN_AWAITING_APPROVAL: &str = "agent-run-awaiting-approval";
/// Milestone Tauri event emitted when a run reaches `Completed` (payload: `{ run_id }`).
pub const EVENT_AGENT_RUN_COMPLETED: &str = "agent-run-completed";
/// Milestone Tauri event emitted when a run reaches `Failed` (payload: `{ run_id }`).
pub const EVENT_AGENT_RUN_FAILED: &str = "agent-run-failed";

/// Callback invoked for the 3 milestone events (`(event_name, run_id)`).
pub type MilestoneEventSink = Arc<dyn Fn(&str, &str) + Send + Sync>;

/// Strictly scoped input DTO accepted by `agent_start_run` (`Deserialize`).
///
/// Intentionally excludes plans, approval states, tickets, and `AgentRunState` so untrusted
/// callers cannot inject internal execution state.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct AgentStartRunRequest {
    pub user_request: String,
    #[serde(default)]
    pub workspace_root: Option<String>,
    #[serde(default)]
    pub cwd: Option<String>,
    #[serde(default)]
    pub shell: Option<String>,
}

/// Minimal milestone event payload containing only `run_id` (`Serialize` only).
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct AgentRunEventPayload {
    pub run_id: String,
}

/// Per-step snapshot returned inside `AgentRunSnapshot` (`Serialize` only).
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct AgentRunStepSnapshot {
    pub step_index: u32,
    pub objective: String,
    pub gate: PlannedStepGate,
    pub command_state: CommandState,
    pub exit_code: Option<i32>,
    pub output_masked: Option<String>,
    /// Recorded `CommandResult` for executed or non-executed terminal steps (Step 9.5).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub result: Option<CommandResult>,
}

/// Pull-authoritative snapshot of an Agent run (`Serialize` only, never `Deserialize`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct AgentRunSnapshot {
    pub run_id: String,
    pub session_id: String,
    pub state: AgentRunState,
    pub plan_revision: u32,
    pub total_steps_executed: u32,
    pub max_steps: u32,
    pub replans_used: u32,
    pub terminal_reason: Option<RunTransitionReason>,
    pub terminal_error: Option<String>,
    pub cancel_requested: bool,
    pub driving: bool,
    pub session_locked: bool,
    pub had_execution_deferred: bool,
    pub goal_summary: Option<String>,
    pub steps: Vec<AgentRunStepSnapshot>,
    pub approval_bindings: Vec<ApprovalStepBinding>,
    pub created_at_ms: i64,
    pub updated_at_ms: i64,
}

/// Response returned by `agent_start_run` (`Serialize` only).
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct AgentStartRunResponse {
    pub run_id: String,
    pub snapshot: AgentRunSnapshot,
}

/// Response returned by `agent_cancel_run` (`Serialize` only).
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct AgentCancelRunResponse {
    pub run_id: String,
    pub accepted: bool,
    pub state: AgentRunState,
}

/// Strongly typed error returned by `AgentRunRegistry` operations (`Serialize` only).
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum RunRegistryError {
    EmptyUserRequest,
    DuplicateRunId {
        run_id: String,
    },
    UnknownRunId {
        run_id: String,
    },
    RunAlreadyDriving {
        run_id: String,
    },
    RunAlreadyTerminal {
        run_id: String,
        state: AgentRunState,
    },
    RunNotAwaitingApproval {
        run_id: String,
        state: AgentRunState,
    },
    ApprovalNotReady {
        run_id: String,
        detail: String,
    },
    ProvisionFailed {
        detail: String,
    },
    InvalidRequest {
        detail: String,
    },
    WiringFailed {
        detail: String,
    },
    CancelFailed {
        detail: String,
    },
}

impl fmt::Display for RunRegistryError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::EmptyUserRequest => write!(f, "user_request must not be empty"),
            Self::DuplicateRunId { run_id } => {
                write!(f, "run_id '{}' is already registered", run_id)
            }
            Self::UnknownRunId { run_id } => write!(f, "unknown run_id '{}'", run_id),
            Self::RunAlreadyDriving { run_id } => {
                write!(f, "run '{}' is already executing in the background", run_id)
            }
            Self::RunAlreadyTerminal { run_id, state } => {
                write!(f, "run '{}' is already terminal ({:?})", run_id, state)
            }
            Self::RunNotAwaitingApproval { run_id, state } => write!(
                f,
                "run '{}' is not awaiting approval (current state: {:?})",
                run_id, state
            ),
            Self::ApprovalNotReady { run_id, detail } => {
                write!(f, "approvals not ready for run '{}': {}", run_id, detail)
            }
            Self::ProvisionFailed { detail } => {
                write!(f, "failed to provision context: {}", detail)
            }
            Self::InvalidRequest { detail } => write!(f, "invalid run request: {}", detail),
            Self::WiringFailed { detail } => write!(f, "run wiring failed: {}", detail),
            Self::CancelFailed { detail } => write!(f, "run cancellation failed: {}", detail),
        }
    }
}

impl std::error::Error for RunRegistryError {}

/// Driver source used by background execution tasks (swappable between live `AiBackend` and mocks).
pub enum RunDriverSource {
    LiveBackend {
        backend: Arc<dyn AiBackend>,
        capability_registry: Arc<CapabilityRegistry>,
        routing: AgentModelRouting,
        history_store: Arc<HistoryStore>,
    },
    MockDriver(Arc<dyn DelegationDriver>),
}

/// Owned runtime record protected by `AgentRunHandle::state` (`tokio::sync::Mutex`).
struct AgentRunRecord {
    run: AgentRun,
    plan_manager: ManagedTaskPlan,
    approval_gate: ApprovalGate,
    base_input: DelegationInput,
    approval_specs: Vec<ApprovalSubmissionSpec>,
    config: DelegationConfig,
    workspace_root: Option<PathBuf>,
    executed_results: Vec<(u32, CommandResult)>,
    had_execution_deferred: bool,
    session_locked: bool,
    terminal_error: Option<String>,
    driving: bool,
    created_at_ms: i64,
    updated_at_ms: i64,
}

impl AgentRunRecord {
    fn build_snapshot(&self, cancel_requested: bool) -> AgentRunSnapshot {
        let active_plan = self.plan_manager.active_plan();
        let goal_summary = active_plan.map(|p| p.goal_summary.clone());
        let steps = match active_plan {
            Some(plan) => plan
                .steps
                .iter()
                .map(|step| {
                    let recorded = self
                        .executed_results
                        .iter()
                        .rev()
                        .find(|(idx, _)| *idx == step.step_index)
                        .map(|(_, res)| res);
                    let cmd_state = self
                        .run
                        .step_states()
                        .get(&step.step_index)
                        .copied()
                        .or_else(|| recorded.map(|r| r.status))
                        .unwrap_or(CommandState::Pending);
                    AgentRunStepSnapshot {
                        step_index: step.step_index,
                        objective: step.objective.clone(),
                        gate: step.gate,
                        command_state: cmd_state,
                        exit_code: recorded.and_then(|r| r.exit_code),
                        output_masked: recorded.map(|r| r.output_masked.clone()),
                        result: recorded.cloned(),
                    }
                })
                .collect(),
            None => Vec::new(),
        };
        let approval_bindings = self
            .approval_gate
            .bindings_for_run(&self.run)
            .into_iter()
            .cloned()
            .collect();

        AgentRunSnapshot {
            run_id: self.run.run_id().to_string(),
            session_id: self.run.session_id().to_string(),
            state: self.run.state(),
            plan_revision: self.run.plan_revision(),
            total_steps_executed: self.run.total_steps_executed(),
            max_steps: self.config.max_steps_per_run,
            replans_used: self.run.replans_used(),
            terminal_reason: self.run.terminal_reason().cloned(),
            terminal_error: self.terminal_error.clone(),
            cancel_requested,
            driving: self.driving,
            session_locked: self.session_locked,
            had_execution_deferred: self.had_execution_deferred,
            goal_summary,
            steps,
            approval_bindings,
            created_at_ms: self.created_at_ms,
            updated_at_ms: self.updated_at_ms,
        }
    }
}

/// Shared handle referenced by both background driving tasks and IPC commands.
pub struct AgentRunHandle {
    pub run_id: String,
    pub session_id: String,
    cancel_requested: Arc<AtomicBool>,
    state: tokio::sync::Mutex<AgentRunRecord>,
    snapshot_cache: Mutex<AgentRunSnapshot>,
    policy_provider: Option<FileWritePolicyProvider>,
    locale_provider: Option<LocaleProvider>,
}

impl AgentRunHandle {
    fn current_file_write_policy(&self) -> (bool, bool) {
        self.policy_provider
            .as_ref()
            .map(|p| p())
            .unwrap_or((false, false))
    }

    fn current_locale(&self) -> crate::messages::Locale {
        self.locale_provider
            .as_ref()
            .map(|p| p())
            .unwrap_or(crate::messages::Locale::En)
    }

    fn refresh_snapshot(&self, rec: &AgentRunRecord) -> AgentRunSnapshot {
        let snap = rec.build_snapshot(self.cancel_requested.load(Ordering::SeqCst));
        *self.snapshot_cache.lock() = snap.clone();
        snap
    }

    pub fn cached_snapshot(&self) -> AgentRunSnapshot {
        self.snapshot_cache.lock().clone()
    }
}

/// Dynamic provider returning live `(agent_allow_file_creation, agent_allow_tee)` flags.
pub type FileWritePolicyProvider = Arc<dyn Fn() -> (bool, bool) + Send + Sync>;

/// Dynamic provider returning live UI `Locale` for policy evaluation reason strings.
pub type LocaleProvider = Arc<dyn Fn() -> crate::messages::Locale + Send + Sync>;

/// Registry owned by Tauri `AppState` coordinating active & retained terminal Agent runs.
pub struct AgentRunRegistry {
    supervisor: Arc<ProcessSupervisor>,
    contexts: Arc<Mutex<ExecutionContextRegistry>>,
    runs: Mutex<HashMap<String, Arc<AgentRunHandle>>>,
    order: Mutex<Vec<String>>,
    file_write_policy_provider: Option<FileWritePolicyProvider>,
    locale_provider: Option<LocaleProvider>,
}

impl Default for AgentRunRegistry {
    fn default() -> Self {
        Self::new()
    }
}

impl AgentRunRegistry {
    pub fn new() -> Self {
        Self::with_components(
            Arc::new(ProcessSupervisor::new()),
            Arc::new(Mutex::new(ExecutionContextRegistry::new())),
        )
    }

    /// Creates a registry backed by explicit shared `ProcessSupervisor` and
    /// `ExecutionContextRegistry` instances (used in Step 8.0 tests with short timeouts).
    pub fn with_components(
        supervisor: Arc<ProcessSupervisor>,
        contexts: Arc<Mutex<ExecutionContextRegistry>>,
    ) -> Self {
        Self {
            supervisor,
            contexts,
            runs: Mutex::new(HashMap::new()),
            order: Mutex::new(Vec::new()),
            file_write_policy_provider: None,
            locale_provider: None,
        }
    }

    /// Attaches a live provider for Agent D-P10-16 `(agent_allow_file_creation, agent_allow_tee)`.
    pub fn with_file_write_policy_provider(mut self, provider: FileWritePolicyProvider) -> Self {
        self.file_write_policy_provider = Some(provider);
        self
    }

    /// Attaches a live provider for UI `Locale` used in policy evaluation reason strings.
    pub fn with_locale_provider(mut self, provider: LocaleProvider) -> Self {
        self.locale_provider = Some(provider);
        self
    }

    pub fn supervisor(&self) -> Arc<ProcessSupervisor> {
        Arc::clone(&self.supervisor)
    }

    pub fn contexts(&self) -> Arc<Mutex<ExecutionContextRegistry>> {
        Arc::clone(&self.contexts)
    }

    /// Returns the non-blocking pull snapshot for `run_id` (`agent_get_run_snapshot`).
    pub fn get_snapshot(&self, run_id: &str) -> Result<AgentRunSnapshot, RunRegistryError> {
        let handle = self.runs.lock().get(run_id).cloned().ok_or_else(|| {
            RunRegistryError::UnknownRunId {
                run_id: run_id.to_string(),
            }
        })?;
        Ok(handle.cached_snapshot())
    }

    /// Returns a list of all retained run IDs (oldest first).
    pub fn retained_run_ids(&self) -> Vec<String> {
        self.order.lock().clone()
    }

    /// Sweeps overdue Pending approvals with audit logging, then purges terminal tickets
    /// and non-terminal Agent tickets belonging to inactive runs (`agent_reset_approvals_on_run_start`).
    ///
    /// Must run before any ticket for `new_run_id` is submitted. Never removes SQLite audit rows
    /// or non-terminal Pipeline (`pipe_*`) approvals.
    pub async fn reset_inactive_approvals(
        &self,
        new_run_id: &str,
        approval_registry: &Arc<tokio::sync::Mutex<ApprovalRegistry>>,
        history_store: &HistoryStore,
        now_ms: i64,
    ) -> Result<usize, RunRegistryError> {
        let active_run_ids: std::collections::HashSet<String> = self
            .runs
            .lock()
            .iter()
            .filter(|(_, handle)| !handle.cached_snapshot().state.is_terminal())
            .map(|(rid, _)| rid.clone())
            .collect();
        let mut reg = approval_registry.lock().await;
        reg.sweep_timeouts_with_audit(now_ms, Some(history_store))
            .map_err(|e| RunRegistryError::WiringFailed {
                detail: format!("failed to sweep timed-out approvals before reset: {e:?}"),
            })?;
        Ok(reg.purge_requests_for_inactive_runs(new_run_id, &active_run_ids))
    }

    /// Builds default `ApprovalSubmissionSpec` values for every `RequiresApprovalNotExecuted`
    /// step in `plan`, preserving exact command strings for Phase 6 live re-evaluation.
    pub fn build_approval_specs(
        run_id: &str,
        plan: &TaskPlan,
        workspace_root: Option<&str>,
        cwd: &str,
    ) -> Vec<ApprovalSubmissionSpec> {
        // Idempotent pre-expansion keeps pre-adoption spec `step_index` values aligned with `adopt_plan`.
        let expanded = expand_multi_command_approval_steps(plan.clone());
        let mut specs = Vec::new();
        for step in &expanded.steps {
            if step.gate != PlannedStepGate::RequiresApprovalNotExecuted {
                continue;
            }
            for eval_cmd in &step.evaluated_commands {
                specs.push(ApprovalSubmissionSpec {
                    step_index: step.step_index,
                    approval_id: format!("apr_{}_{}", run_id, step.step_index),
                    pane_id: None,
                    workspace_root: workspace_root.map(ToString::to_string),
                    cwd: cwd.to_string(),
                    raw_command: eval_cmd.raw_command.clone(),
                    timeout_ms: None,
                });
            }
        }
        specs
    }

    /// Registers a run bound to a pre-provisioned dedicated `session_id` and starts it.
    ///
    /// - If the initial plan contains `AgentReview` step(s): submits approvals synchronously
    ///   (executing ZERO commands), emits `agent-run-awaiting-approval`, and returns the
    ///   `AwaitingApproval` snapshot.
    /// - Otherwise: spawns a panic-monitored background task to drive `start_wired_run_with_cancel`
    ///   and returns immediately while execution proceeds in the background.
    #[allow(clippy::too_many_arguments)]
    pub async fn start_registered_run(
        &self,
        run_id: String,
        session_id: String,
        request_analysis: RequestAnalysisResult,
        initial_plan: TaskPlan,
        user_request: String,
        workspace_root: Option<String>,
        cwd: Option<String>,
        shell: Option<String>,
        approval_specs: Vec<ApprovalSubmissionSpec>,
        config: DelegationConfig,
        driver_source: RunDriverSource,
        pty: Arc<PtyManager>,
        approval_registry: Arc<tokio::sync::Mutex<ApprovalRegistry>>,
        history_store: Arc<HistoryStore>,
        event_sink: Option<MilestoneEventSink>,
        now_ms: i64,
    ) -> Result<AgentStartRunResponse, RunRegistryError> {
        if user_request.trim().is_empty() {
            return Err(RunRegistryError::EmptyUserRequest);
        }
        let run = AgentRun::new_default(run_id.clone(), session_id.clone()).map_err(|e| {
            RunRegistryError::InvalidRequest {
                detail: e.to_string(),
            }
        })?;
        self.contexts
            .lock()
            .verify_execution_target(&run_id, &session_id)
            .map_err(|e| RunRegistryError::ProvisionFailed {
                detail: e.to_string(),
            })?;

        let initial_stopped = initial_plan.status == PlanStatus::Stopped;
        let requires_approval =
            !initial_stopped && !approval_required_step_indices(&initial_plan).is_empty();
        let ws_path = workspace_root
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(PathBuf::from);
        let base_input = DelegationInput {
            run_id: run_id.clone(),
            session_id: session_id.clone(),
            pane_id: None,
            workspace_root: workspace_root.clone(),
            cwd,
            shell,
            user_request,
            request_analysis,
            initial_plan: initial_plan.clone(),
            history_context: None,
            initial_step_logs: Vec::new(),
            initial_step_summaries: Vec::new(),
            allow_file_creation: false,
            allow_tee: false,
            home_dir: None,
            locale: crate::messages::Locale::En,
        };

        let record = AgentRunRecord {
            run,
            plan_manager: ManagedTaskPlan::new(),
            approval_gate: ApprovalGate::new(),
            base_input,
            approval_specs,
            config,
            workspace_root: ws_path,
            executed_results: Vec::new(),
            had_execution_deferred: false,
            session_locked: false,
            terminal_error: None,
            driving: !initial_stopped && !requires_approval,
            created_at_ms: now_ms,
            updated_at_ms: now_ms,
        };
        let initial_snapshot = record.build_snapshot(false);
        let handle = Arc::new(AgentRunHandle {
            run_id: run_id.clone(),
            session_id: session_id.clone(),
            cancel_requested: Arc::new(AtomicBool::new(false)),
            state: tokio::sync::Mutex::new(record),
            snapshot_cache: Mutex::new(initial_snapshot.clone()),
            policy_provider: self.file_write_policy_provider.clone(),
            locale_provider: self.locale_provider.clone(),
        });

        // Insert uniquely and prune oldest terminal runs if over retention cap.
        {
            let mut runs = self.runs.lock();
            if runs.contains_key(&run_id) {
                return Err(RunRegistryError::DuplicateRunId { run_id });
            }
            runs.insert(run_id.clone(), Arc::clone(&handle));
            let mut order = self.order.lock();
            order.push(run_id.clone());
            evict_oldest_terminal_runs(&mut runs, &mut order);
        }

        if initial_stopped || requires_approval {
            // Handle Stopped initial plans or submit approvals synchronously (zero OS commands executed).
            let start_res = drive_start_once(
                &handle,
                &self.supervisor,
                &self.contexts,
                &pty,
                &approval_registry,
                &history_store,
                &driver_source,
                now_ms,
            )
            .await;
            let snap = handle.cached_snapshot();
            match start_res {
                Ok(RunStartOutcome::AwaitingApproval { .. }) => {
                    emit_milestone(
                        event_sink.as_ref(),
                        EVENT_AGENT_RUN_AWAITING_APPROVAL,
                        &run_id,
                    );
                    Ok(AgentStartRunResponse {
                        run_id,
                        snapshot: snap,
                    })
                }
                Ok(RunStartOutcome::Finished(outcome)) => {
                    emit_terminal_milestone(event_sink.as_ref(), outcome.final_state, &run_id);
                    Ok(AgentStartRunResponse {
                        run_id,
                        snapshot: snap,
                    })
                }
                Err(err) => {
                    emit_milestone(event_sink.as_ref(), EVENT_AGENT_RUN_FAILED, &run_id);
                    Err(RunRegistryError::WiringFailed {
                        detail: err.to_string(),
                    })
                }
            }
        } else {
            // Pure AgentSafe / no-command plan: drive in a panic-monitored background task.
            spawn_monitored_start(
                Arc::clone(&handle),
                Arc::clone(&self.supervisor),
                Arc::clone(&self.contexts),
                pty,
                approval_registry,
                history_store,
                driver_source,
                event_sink,
                now_ms,
            );
            Ok(AgentStartRunResponse {
                run_id,
                snapshot: initial_snapshot,
            })
        }
    }

    /// Resumes an `AwaitingApproval` run after checking Step 7.3 readiness (`agent_resume_run`).
    ///
    /// - Rejects unknown, driving, non-`AwaitingApproval`, incomplete, or not-ready runs
    ///   without executing any command.
    /// - When denied/timed out: transitions synchronously via Step 7.3, unlocks, updates snapshot.
    /// - When all approvals are ready: spawns a panic-monitored background task driving
    ///   `resume_wired_run_after_approvals_with_cancel`.
    #[allow(clippy::too_many_arguments)]
    pub async fn resume_run(
        &self,
        run_id: &str,
        driver_source: RunDriverSource,
        pty: Arc<PtyManager>,
        approval_registry: Arc<tokio::sync::Mutex<ApprovalRegistry>>,
        history_store: Arc<HistoryStore>,
        event_sink: Option<MilestoneEventSink>,
        now_ms: i64,
    ) -> Result<AgentRunSnapshot, RunRegistryError> {
        let handle = self.runs.lock().get(run_id).cloned().ok_or_else(|| {
            RunRegistryError::UnknownRunId {
                run_id: run_id.to_string(),
            }
        })?;

        // Check state and readiness synchronously without spawning if rejected.
        let (should_spawn, snapshot) = {
            let mut rec = handle.state.lock().await;
            if rec.driving {
                return Err(RunRegistryError::RunAlreadyDriving {
                    run_id: run_id.to_string(),
                });
            }
            if rec.run.state().is_terminal() {
                return Err(RunRegistryError::RunAlreadyTerminal {
                    run_id: run_id.to_string(),
                    state: rec.run.state(),
                });
            }
            if rec.run.state() != AgentRunState::AwaitingApproval {
                return Err(RunRegistryError::RunNotAwaitingApproval {
                    run_id: run_id.to_string(),
                    state: rec.run.state(),
                });
            }

            let readiness = {
                let reg = approval_registry.lock().await;
                rec.approval_gate
                    .check_readiness(&rec.run, &rec.plan_manager, &reg, now_ms)
                    .map_err(|e| RunRegistryError::ApprovalNotReady {
                        run_id: run_id.to_string(),
                        detail: e.to_string(),
                    })?
            };

            match readiness {
                ApprovalGateReadiness::Ready { .. } => {
                    rec.driving = true;
                    rec.updated_at_ms = now_ms;
                    (true, handle.refresh_snapshot(&rec))
                }
                ApprovalGateReadiness::Denied { .. } | ApprovalGateReadiness::TimedOut { .. } => {
                    let reg = approval_registry.lock().await;
                    let (outcome_res, non_executed) = {
                        let AgentRunRecord {
                            approval_gate,
                            run,
                            plan_manager,
                            base_input,
                            ..
                        } = &mut *rec;
                        let res =
                            approval_gate.apply_approval_outcome(run, plan_manager, &reg, now_ms);
                        let non_exec = if res.is_ok() {
                            run.terminal_reason().and_then(|reason| {
                                build_non_executed_outcome_from_registry_or_plan(
                                    reason,
                                    run,
                                    Some(&reg),
                                    plan_manager.active_plan(),
                                    base_input.cwd.as_deref(),
                                )
                            })
                        } else {
                            None
                        };
                        (res, non_exec)
                    };
                    let _ = outcome_res.map_err(|e| RunRegistryError::WiringFailed {
                        detail: e.to_string(),
                    })?;
                    if let Some(entry) = non_executed {
                        rec.executed_results.push(entry);
                    }
                    drop(reg);
                    if let Ok(Some(holder)) = pty.session_lock_holder(&handle.session_id).await {
                        if holder == handle.run_id {
                            let _ = pty
                                .unlock_session_for_run(&handle.session_id, &handle.run_id)
                                .await;
                            rec.session_locked = false;
                        }
                    }
                    rec.updated_at_ms = now_ms;
                    let snap = handle.refresh_snapshot(&rec);
                    persist_terminal_outcome_if_terminal(&history_store, &rec);
                    (false, snap)
                }
                ApprovalGateReadiness::Incomplete {
                    missing_step_indices,
                } => {
                    return Err(RunRegistryError::ApprovalNotReady {
                        run_id: run_id.to_string(),
                        detail: format!(
                            "missing approval submissions for steps {:?}",
                            missing_step_indices
                        ),
                    });
                }
                ApprovalGateReadiness::NotReady { error } => {
                    return Err(RunRegistryError::ApprovalNotReady {
                        run_id: run_id.to_string(),
                        detail: error.to_string(),
                    });
                }
            }
        };

        if should_spawn {
            spawn_monitored_resume(
                handle,
                Arc::clone(&self.supervisor),
                Arc::clone(&self.contexts),
                pty,
                approval_registry,
                history_store,
                driver_source,
                event_sink,
                now_ms,
            );
        } else {
            emit_terminal_milestone(event_sink.as_ref(), snapshot.state, run_id);
        }

        Ok(snapshot)
    }

    /// Requests cancellation of an active run via the monotonic cancel token (`agent_cancel_run`).
    ///
    /// - Unknown or already-terminal runs return a typed error.
    /// - Sets `cancel_requested = true` immediately (lock-free).
    /// - If idle in `AwaitingApproval` / `Planning` / `Reviewing`, finalizes `Cancelled`
    ///   immediately via Step 7.7 `cancel_run` (leaving approval tickets untouched).
    /// - If executing in the background, immediately triggers `ProcessSupervisor::request_interrupt`
    ///   (ETX `\x03`, shell kept alive); the driving task observes the token and finalizes
    ///   `Cancelled(UserCancelled)` while unlocking the session.
    pub async fn request_cancel(
        &self,
        run_id: &str,
        pty: &PtyManager,
        history_store: &HistoryStore,
        now_ms: i64,
    ) -> Result<AgentCancelRunResponse, RunRegistryError> {
        let handle = self.runs.lock().get(run_id).cloned().ok_or_else(|| {
            RunRegistryError::UnknownRunId {
                run_id: run_id.to_string(),
            }
        })?;

        let cached = handle.cached_snapshot();
        if cached.state.is_terminal() {
            return Err(RunRegistryError::RunAlreadyTerminal {
                run_id: run_id.to_string(),
                state: cached.state,
            });
        }

        handle.cancel_requested.store(true, Ordering::SeqCst);
        {
            let mut snap = handle.snapshot_cache.lock();
            snap.cancel_requested = true;
            snap.updated_at_ms = now_ms;
        }

        if let Ok(mut rec) = handle.state.try_lock() {
            // Run is idle (e.g., AwaitingApproval): cancel cleanly via Step 7.7 right now.
            if !rec.run.state().is_terminal() {
                let ctx_snapshot = self.contexts.lock().clone();
                let outcome = cancel_run(
                    &mut rec.run,
                    None,
                    &self.supervisor,
                    &ctx_snapshot,
                    pty,
                    now_ms,
                )
                .await
                .map_err(|e| RunRegistryError::CancelFailed {
                    detail: e.to_string(),
                })?;
                if outcome.lock_released {
                    rec.session_locked = false;
                }
                rec.driving = false;
                rec.updated_at_ms = now_ms;
                let snap = handle.refresh_snapshot(&rec);
                persist_terminal_outcome_if_terminal(history_store, &rec);
                return Ok(AgentCancelRunResponse {
                    run_id: run_id.to_string(),
                    accepted: true,
                    state: snap.state,
                });
            }
            return Err(RunRegistryError::RunAlreadyTerminal {
                run_id: run_id.to_string(),
                state: rec.run.state(),
            });
        }

        // Background task holds `handle.state`: signal ProcessSupervisor to send ETX (\x03).
        let _ = self
            .supervisor
            .request_interrupt(pty, &handle.session_id, &handle.run_id)
            .await;

        Ok(AgentCancelRunResponse {
            run_id: run_id.to_string(),
            accepted: true,
            state: handle.cached_snapshot().state,
        })
    }
}

fn evict_oldest_terminal_runs(
    runs: &mut HashMap<String, Arc<AgentRunHandle>>,
    order: &mut Vec<String>,
) {
    while runs.len() > MAX_RETAINED_AGENT_RUNS {
        let Some(pos) = order.iter().position(|id| {
            runs.get(id)
                .is_some_and(|h| h.cached_snapshot().state.is_terminal())
        }) else {
            break;
        };
        let evicted = order.remove(pos);
        runs.remove(&evicted);
    }
}

fn emit_milestone(sink: Option<&MilestoneEventSink>, event_name: &str, run_id: &str) {
    if let Some(cb) = sink {
        cb(event_name, run_id);
    }
}

fn emit_terminal_milestone(
    sink: Option<&MilestoneEventSink>,
    final_state: AgentRunState,
    run_id: &str,
) {
    match final_state {
        AgentRunState::Completed => emit_milestone(sink, EVENT_AGENT_RUN_COMPLETED, run_id),
        AgentRunState::Failed => emit_milestone(sink, EVENT_AGENT_RUN_FAILED, run_id),
        AgentRunState::AwaitingApproval => {
            emit_milestone(sink, EVENT_AGENT_RUN_AWAITING_APPROVAL, run_id)
        }
        _ => {}
    }
}

fn now_epoch_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as i64
}

fn persist_terminal_outcome_if_terminal(history_store: &HistoryStore, rec: &AgentRunRecord) {
    let terminal_state = match rec.run.state() {
        AgentRunState::Completed => "completed",
        AgentRunState::Failed => "failed",
        AgentRunState::Cancelled => "cancelled",
        _ => return,
    };
    let terminal_reason = rec
        .run
        .terminal_reason()
        .map(|r| serde_json::to_string(r).unwrap_or_else(|_| format!("{r:?}")))
        .unwrap_or_else(|| "unknown".to_string());
    let entry = crate::history_store::AgentRunOutcomeRecord {
        run_id: rec.run.run_id().to_string(),
        session_id: rec.run.session_id().to_string(),
        terminal_state: terminal_state.to_string(),
        terminal_reason,
        terminal_error: rec.terminal_error.clone(),
        created_at: now_epoch_ms(),
    };
    if let Err(err) = history_store.record_agent_run_outcome(&entry) {
        eprintln!(
            "[agent_run_outcomes] failed to persist terminal outcome for run_id={}: {}",
            entry.run_id, err
        );
    }
}

async fn fail_and_unlock_on_abort(
    handle: &AgentRunHandle,
    pty: &PtyManager,
    history_store: &HistoryStore,
    detail: String,
    event_sink: Option<&MilestoneEventSink>,
) {
    let now_ms = now_epoch_ms();
    let mut rec = handle.state.lock().await;
    rec.driving = false;
    rec.terminal_error = Some(detail.clone());
    if !rec.run.state().is_terminal() {
        let target = if handle.cancel_requested.load(Ordering::SeqCst)
            && rec.run.state().can_transition_to(AgentRunState::Cancelled)
        {
            (AgentRunState::Cancelled, RunTransitionReason::UserCancelled)
        } else {
            (
                AgentRunState::Failed,
                RunTransitionReason::ExecutionError { detail },
            )
        };
        let _ = rec.run.transition(target.0, target.1, now_ms);
    }
    if let Ok(Some(holder)) = pty.session_lock_holder(&handle.session_id).await {
        if holder == handle.run_id {
            let _ = pty
                .unlock_session_for_run(&handle.session_id, &handle.run_id)
                .await;
            rec.session_locked = false;
        }
    }
    rec.updated_at_ms = now_ms;
    let snap = handle.refresh_snapshot(&rec);
    persist_terminal_outcome_if_terminal(history_store, &rec);
    emit_terminal_milestone(event_sink, snap.state, &handle.run_id);
}

#[allow(clippy::too_many_arguments)]
async fn drive_start_once(
    handle: &Arc<AgentRunHandle>,
    supervisor: &Arc<ProcessSupervisor>,
    contexts: &Arc<Mutex<ExecutionContextRegistry>>,
    pty: &Arc<PtyManager>,
    approval_registry: &Arc<tokio::sync::Mutex<ApprovalRegistry>>,
    history_store: &Arc<HistoryStore>,
    driver_source: &RunDriverSource,
    now_ms: i64,
) -> Result<RunStartOutcome, RunWiringError> {
    let mut rec = handle.state.lock().await;
    let input = rec.base_input.clone();
    let specs = rec.approval_specs.clone();
    let cfg = rec.config.clone();
    let ws_path = rec.workspace_root.clone();
    let (allow_create, allow_tee) = handle.current_file_write_policy();
    let locale = handle.current_locale();
    let norm_ctx = AgentNormalizationContext::from_workspace_path_opt(ws_path.as_deref(), true)
        .with_file_write_policy(allow_create, allow_tee)
        .with_home_dir(dirs::home_dir())
        .with_locale(locale);

    let AgentRunRecord {
        run,
        plan_manager,
        approval_gate,
        ..
    } = &mut *rec;

    let mut handles = RunRuntimeHandles {
        pty: Arc::clone(pty),
        supervisor: Arc::clone(supervisor),
        contexts: Arc::clone(contexts),
        plan_manager,
        approval_gate,
        registry: approval_registry.as_ref(),
        history_store: history_store.as_ref(),
        norm_ctx: &norm_ctx,
    };

    let outcome = match driver_source {
        RunDriverSource::LiveBackend {
            backend,
            capability_registry,
            routing,
            history_store: drv_store,
        } => {
            let driver = AiBackendDelegationDriver {
                backend: backend.as_ref(),
                registry: capability_registry.as_ref(),
                routing,
                history_store: Some(drv_store.as_ref()),
            };
            start_wired_run_with_cancel(
                run,
                &handle.session_id,
                &driver,
                &cfg,
                input,
                specs,
                &mut handles,
                now_ms,
                Some(handle.cancel_requested.as_ref()),
            )
            .await
        }
        RunDriverSource::MockDriver(driver) => {
            start_wired_run_with_cancel(
                run,
                &handle.session_id,
                driver.as_ref(),
                &cfg,
                input,
                specs,
                &mut handles,
                now_ms,
                Some(handle.cancel_requested.as_ref()),
            )
            .await
        }
    };

    apply_start_outcome_to_record(
        handle,
        &mut rec,
        &outcome,
        pty,
        history_store.as_ref(),
        now_ms,
    )
    .await;
    outcome
}

#[allow(clippy::too_many_arguments)]
async fn drive_resume_once(
    handle: &Arc<AgentRunHandle>,
    supervisor: &Arc<ProcessSupervisor>,
    contexts: &Arc<Mutex<ExecutionContextRegistry>>,
    pty: &Arc<PtyManager>,
    approval_registry: &Arc<tokio::sync::Mutex<ApprovalRegistry>>,
    history_store: &Arc<HistoryStore>,
    driver_source: &RunDriverSource,
    now_ms: i64,
) -> Result<RunExecutionOutcome, RunWiringError> {
    let mut rec = handle.state.lock().await;
    let input = rec.base_input.clone();
    let cfg = rec.config.clone();
    let ws_path = rec.workspace_root.clone();
    let (allow_create, allow_tee) = handle.current_file_write_policy();
    let locale = handle.current_locale();
    let norm_ctx = AgentNormalizationContext::from_workspace_path_opt(ws_path.as_deref(), true)
        .with_file_write_policy(allow_create, allow_tee)
        .with_home_dir(dirs::home_dir())
        .with_locale(locale);

    let AgentRunRecord {
        run,
        plan_manager,
        approval_gate,
        ..
    } = &mut *rec;

    let mut handles = RunRuntimeHandles {
        pty: Arc::clone(pty),
        supervisor: Arc::clone(supervisor),
        contexts: Arc::clone(contexts),
        plan_manager,
        approval_gate,
        registry: approval_registry.as_ref(),
        history_store: history_store.as_ref(),
        norm_ctx: &norm_ctx,
    };

    let outcome = match driver_source {
        RunDriverSource::LiveBackend {
            backend,
            capability_registry,
            routing,
            history_store: drv_store,
        } => {
            let driver = AiBackendDelegationDriver {
                backend: backend.as_ref(),
                registry: capability_registry.as_ref(),
                routing,
                history_store: Some(drv_store.as_ref()),
            };
            resume_wired_run_after_approvals_with_cancel(
                run,
                &handle.session_id,
                &driver,
                &cfg,
                input,
                &mut handles,
                now_ms,
                Some(handle.cancel_requested.as_ref()),
            )
            .await
        }
        RunDriverSource::MockDriver(driver) => {
            resume_wired_run_after_approvals_with_cancel(
                run,
                &handle.session_id,
                driver.as_ref(),
                &cfg,
                input,
                &mut handles,
                now_ms,
                Some(handle.cancel_requested.as_ref()),
            )
            .await
        }
    };

    apply_exec_outcome_to_record(
        handle,
        &mut rec,
        &outcome,
        pty,
        history_store.as_ref(),
        now_ms,
    )
    .await;
    outcome
}

async fn apply_start_outcome_to_record(
    handle: &AgentRunHandle,
    rec: &mut AgentRunRecord,
    outcome: &Result<RunStartOutcome, RunWiringError>,
    pty: &PtyManager,
    history_store: &HistoryStore,
    now_ms: i64,
) {
    rec.driving = false;
    rec.updated_at_ms = now_ms;
    match outcome {
        Ok(RunStartOutcome::AwaitingApproval { .. }) => {
            rec.session_locked = true;
        }
        Ok(RunStartOutcome::Finished(exec)) => {
            rec.executed_results = exec.executed_results.clone();
            rec.had_execution_deferred = exec.had_execution_deferred;
            rec.session_locked = !exec.lock_released;
            if rec.base_input.initial_plan.status == PlanStatus::Stopped {
                rec.terminal_error = Some(format_plan_stop_reason(
                    rec.base_input.initial_plan.stop_reason.as_ref(),
                ));
            }
        }
        Err(err) => {
            rec.terminal_error = Some(err.to_string());
            if let Some(reason) = rec.run.terminal_reason() {
                if let Some(entry) = build_non_executed_outcome_from_registry_or_plan(
                    reason,
                    &rec.run,
                    None,
                    rec.plan_manager.active_plan(),
                    rec.base_input.cwd.as_deref(),
                ) {
                    rec.executed_results.push(entry);
                }
            }
            if !rec.run.state().is_terminal()
                && rec.run.state().can_transition_to(AgentRunState::Failed)
            {
                let _ = rec.run.transition(
                    AgentRunState::Failed,
                    RunTransitionReason::ExecutionError {
                        detail: err.to_string(),
                    },
                    now_ms,
                );
            }
            if let Ok(Some(holder)) = pty.session_lock_holder(&handle.session_id).await {
                if holder == handle.run_id {
                    let _ = pty
                        .unlock_session_for_run(&handle.session_id, &handle.run_id)
                        .await;
                    rec.session_locked = false;
                }
            }
        }
    }
    handle.refresh_snapshot(rec);
    persist_terminal_outcome_if_terminal(history_store, rec);
}

async fn apply_exec_outcome_to_record(
    handle: &AgentRunHandle,
    rec: &mut AgentRunRecord,
    outcome: &Result<RunExecutionOutcome, RunWiringError>,
    pty: &PtyManager,
    history_store: &HistoryStore,
    now_ms: i64,
) {
    rec.driving = false;
    rec.updated_at_ms = now_ms;
    match outcome {
        Ok(exec) => {
            rec.executed_results = exec.executed_results.clone();
            rec.had_execution_deferred = exec.had_execution_deferred;
            rec.session_locked = !exec.lock_released;
        }
        Err(err) => {
            rec.terminal_error = Some(err.to_string());
            if let Some(reason) = rec.run.terminal_reason() {
                if let Some(entry) = build_non_executed_outcome_from_registry_or_plan(
                    reason,
                    &rec.run,
                    None,
                    rec.plan_manager.active_plan(),
                    rec.base_input.cwd.as_deref(),
                ) {
                    rec.executed_results.push(entry);
                }
            }
            if !rec.run.state().is_terminal()
                && rec.run.state().can_transition_to(AgentRunState::Failed)
            {
                let _ = rec.run.transition(
                    AgentRunState::Failed,
                    RunTransitionReason::ExecutionError {
                        detail: err.to_string(),
                    },
                    now_ms,
                );
            }
            if let Ok(Some(holder)) = pty.session_lock_holder(&handle.session_id).await {
                if holder == handle.run_id {
                    let _ = pty
                        .unlock_session_for_run(&handle.session_id, &handle.run_id)
                        .await;
                    rec.session_locked = false;
                }
            }
        }
    }
    handle.refresh_snapshot(rec);
    persist_terminal_outcome_if_terminal(history_store, rec);
}

#[allow(clippy::too_many_arguments)]
fn spawn_monitored_start(
    handle: Arc<AgentRunHandle>,
    supervisor: Arc<ProcessSupervisor>,
    contexts: Arc<Mutex<ExecutionContextRegistry>>,
    pty: Arc<PtyManager>,
    approval_registry: Arc<tokio::sync::Mutex<ApprovalRegistry>>,
    history_store: Arc<HistoryStore>,
    driver_source: RunDriverSource,
    event_sink: Option<MilestoneEventSink>,
    now_ms: i64,
) {
    let monitor_handle = Arc::clone(&handle);
    let monitor_pty = Arc::clone(&pty);
    let monitor_store = Arc::clone(&history_store);
    let monitor_sink = event_sink.clone();
    let task = tokio::spawn(async move {
        let res = drive_start_once(
            &handle,
            &supervisor,
            &contexts,
            &pty,
            &approval_registry,
            &history_store,
            &driver_source,
            now_ms,
        )
        .await;
        match res {
            Ok(RunStartOutcome::AwaitingApproval { .. }) => {
                emit_milestone(
                    event_sink.as_ref(),
                    EVENT_AGENT_RUN_AWAITING_APPROVAL,
                    &handle.run_id,
                );
            }
            Ok(RunStartOutcome::Finished(exec)) => {
                emit_terminal_milestone(event_sink.as_ref(), exec.final_state, &handle.run_id);
            }
            Err(_) => {
                emit_milestone(event_sink.as_ref(), EVENT_AGENT_RUN_FAILED, &handle.run_id);
            }
        }
    });
    tokio::spawn(async move {
        if let Err(join_err) = task.await {
            fail_and_unlock_on_abort(
                &monitor_handle,
                &monitor_pty,
                &monitor_store,
                format!("background start task aborted: {}", join_err),
                monitor_sink.as_ref(),
            )
            .await;
        }
    });
}

#[allow(clippy::too_many_arguments)]
fn spawn_monitored_resume(
    handle: Arc<AgentRunHandle>,
    supervisor: Arc<ProcessSupervisor>,
    contexts: Arc<Mutex<ExecutionContextRegistry>>,
    pty: Arc<PtyManager>,
    approval_registry: Arc<tokio::sync::Mutex<ApprovalRegistry>>,
    history_store: Arc<HistoryStore>,
    driver_source: RunDriverSource,
    event_sink: Option<MilestoneEventSink>,
    now_ms: i64,
) {
    let monitor_handle = Arc::clone(&handle);
    let monitor_pty = Arc::clone(&pty);
    let monitor_store = Arc::clone(&history_store);
    let monitor_sink = event_sink.clone();
    let task = tokio::spawn(async move {
        let res = drive_resume_once(
            &handle,
            &supervisor,
            &contexts,
            &pty,
            &approval_registry,
            &history_store,
            &driver_source,
            now_ms,
        )
        .await;
        match res {
            Ok(exec) => {
                emit_terminal_milestone(event_sink.as_ref(), exec.final_state, &handle.run_id);
            }
            Err(_) => {
                emit_milestone(event_sink.as_ref(), EVENT_AGENT_RUN_FAILED, &handle.run_id);
            }
        }
    });
    tokio::spawn(async move {
        if let Err(join_err) = task.await {
            fail_and_unlock_on_abort(
                &monitor_handle,
                &monitor_pty,
                &monitor_store,
                format!("background resume task aborted: {}", join_err),
                monitor_sink.as_ref(),
            )
            .await;
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::agent::analysis::AnalysisResult;
    use crate::agent::delegation::DelegationRunContext;
    use crate::agent::investigation::{AgentSafeCommandExecutor, InvestigationResult};
    use crate::agent::request_analysis::{
        ExtractedRequestInfo, RequestAnalysisOutput, RequestIntent, TaskComplexity,
    };
    use crate::agent::review::ReviewResult;
    use crate::agent::run_state::RunLimitKind;
    use crate::agent::task_planner::{
        PlanStatus, PlanStepStatus, PlanStopReason, PlannedStep, StepLimitCheck,
    };
    use crate::agent::types::{
        evaluate_phase4_command_gate, ModelTarget, OrchestratorStage, Phase4ExecutionGate,
        SubagentInput, SubagentOutput, SubagentRole, SubagentStatus,
    };
    use crate::agent_review::approval::ApprovalState;
    use crate::ai_backend::budget::{allocate_token_budget, TokenBudget};
    use crate::ai_backend::capabilities::PipelineExecutionMode;
    use crate::ai_backend::error::AiBackendError;
    use crate::ai_backend::types::{BackendCapabilities, ContextInfoSource, ModelContextInfo};
    use crate::ai_backend::{AiResult, BackendKind};
    use crate::pty::PtyCreateOptions;
    use crate::shell_integration::{ShellIntegrationManager, ShellIntegrationMode};
    use futures_util::future::BoxFuture;
    use std::path::Path;
    use std::sync::atomic::AtomicU64;
    use std::time::Duration;

    struct TempWorkspace(PathBuf);

    impl TempWorkspace {
        fn new(label: &str) -> Self {
            static COUNTER: AtomicU64 = AtomicU64::new(0);
            let id = COUNTER.fetch_add(1, Ordering::Relaxed);
            let dir = std::env::temp_dir().join(format!(
                "waddle_step8_0_{}_{}_{}",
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
        fail_message: Option<String>,
    }

    impl DelegationDriver for ScriptedDriver {
        fn run_investigation_step<'a>(
            &'a self,
            step: &'a PlannedStep,
            subagent_input: SubagentInput,
            ctx: &'a DelegationRunContext,
            safe_executor: Option<&'a dyn AgentSafeCommandExecutor>,
        ) -> BoxFuture<'a, AiResult<InvestigationResult>> {
            let fail_msg = self.fail_message.clone();
            Box::pin(async move {
                if let Some(msg) = fail_msg {
                    return Err(AiBackendError::ConnectionFailed { reason: msg });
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
            Box::pin(async { unreachable!("unused in Step 8.0 tests") })
        }

        fn run_review_step<'a>(
            &'a self,
            _step: &'a PlannedStep,
            _subagent_input: SubagentInput,
            _current_plan: &'a TaskPlan,
            _ctx: &'a DelegationRunContext,
        ) -> BoxFuture<'a, AiResult<ReviewResult>> {
            Box::pin(async { unreachable!("unused in Step 8.0 tests") })
        }

        fn replan_task<'a>(
            &'a self,
            _replan_reason: &'a str,
            _next_revision: u32,
            _remaining_step_budget: u32,
            _ctx: &'a DelegationRunContext,
        ) -> BoxFuture<'a, AiResult<TaskPlan>> {
            Box::pin(async { unreachable!("unused in Step 8.0 tests") })
        }
    }

    fn sample_analysis() -> RequestAnalysisResult {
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
                summary: "step 8.0 test".to_string(),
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

    fn safe_step(step_index: u32, cmd: &str, ws: &Path) -> PlannedStep {
        let eval = evaluate_phase4_command_gate(cmd, Some(ws));
        assert_eq!(eval.gate, Phase4ExecutionGate::AllowedAgentSafe);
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

    fn review_step(step_index: u32, cmd: &str, ws: &Path) -> PlannedStep {
        let eval = evaluate_phase4_command_gate(cmd, Some(ws));
        assert_eq!(eval.gate, Phase4ExecutionGate::RequiresApprovalNotExecuted);
        PlannedStep {
            step_index,
            role: SubagentRole::Execution,
            objective: format!("review {}", cmd),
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
            goal_summary: "step 8.0 plan".to_string(),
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

    async fn provision_bash(
        registry: &AgentRunRegistry,
        pty: &PtyManager,
        ws: &TempWorkspace,
        run_id: &str,
    ) -> String {
        let temp_run = AgentRun::new_default(run_id, "init").unwrap();
        let si_mgr = ShellIntegrationManager::with_base_dir(ws.path().join(format!("si_{run_id}")));
        let mut ctx_snap = registry.contexts().lock().clone();
        let ctx = ctx_snap
            .provision_headless_with_shell_integration(
                pty,
                &temp_run,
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
        *registry.contexts().lock() = ctx_snap;
        registry
            .supervisor()
            .wait_for_shell_prompt(pty, &ctx.session_id, Duration::from_secs(5))
            .await
            .unwrap();
        ctx.session_id
    }

    async fn poll_until_terminal(
        registry: &AgentRunRegistry,
        run_id: &str,
        timeout: Duration,
    ) -> AgentRunSnapshot {
        let deadline = tokio::time::Instant::now() + timeout;
        loop {
            let snap = registry.get_snapshot(run_id).unwrap();
            if snap.state.is_terminal() && !snap.driving {
                return snap;
            }
            assert!(
                tokio::time::Instant::now() < deadline,
                "timed out waiting for run '{}' to terminate; last snapshot: {:?}",
                run_id,
                snap
            );
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    }

    async fn wait_for_osc133_c(
        mut rx: tokio::sync::mpsc::UnboundedReceiver<String>,
        timeout: Duration,
    ) -> bool {
        let deadline = tokio::time::Instant::now() + timeout;
        let mut acc = String::new();
        while let Ok(Some(chunk)) = tokio::time::timeout_at(deadline, rx.recv()).await {
            acc.push_str(&chunk);
            if acc.contains("133;C") {
                return true;
            }
        }
        false
    }

    fn make_registry() -> AgentRunRegistry {
        AgentRunRegistry::with_components(
            Arc::new(ProcessSupervisor::with_timeouts(
                Duration::from_secs(10),
                Duration::from_secs(3),
            )),
            Arc::new(Mutex::new(ExecutionContextRegistry::new())),
        )
    }

    #[tokio::test]
    async fn start_safe_run_completes_via_pull_without_events_and_emits_milestone() {
        let ws = TempWorkspace::new("safe_complete");
        let pty = Arc::new(PtyManager::new());
        let approvals = Arc::new(tokio::sync::Mutex::new(ApprovalRegistry::new()));
        let store = Arc::new(HistoryStore::open_in_memory().unwrap());
        let registry = make_registry();
        let events: Arc<Mutex<Vec<(String, String)>>> = Arc::new(Mutex::new(Vec::new()));
        let events_cb = Arc::clone(&events);
        let sink: MilestoneEventSink = Arc::new(move |ev, rid| {
            events_cb.lock().push((ev.to_string(), rid.to_string()));
        });

        let sid = provision_bash(&registry, &pty, &ws, "run-80-safe").await;
        let plan = make_plan(vec![safe_step(1, "pwd", ws.path())]);
        let start = registry
            .start_registered_run(
                "run-80-safe".to_string(),
                sid.clone(),
                sample_analysis(),
                plan,
                "check cwd".to_string(),
                Some(ws.path_str()),
                Some(ws.path_str()),
                Some("/bin/bash".to_string()),
                Vec::new(),
                DelegationConfig::default(),
                RunDriverSource::MockDriver(Arc::new(ScriptedDriver { fail_message: None })),
                Arc::clone(&pty),
                approvals,
                store,
                Some(sink),
                200,
            )
            .await
            .unwrap();
        assert_eq!(start.run_id, "run-80-safe");

        let final_snap =
            poll_until_terminal(&registry, "run-80-safe", Duration::from_secs(8)).await;
        assert_eq!(final_snap.state, AgentRunState::Completed);
        assert_eq!(
            final_snap.terminal_reason,
            Some(RunTransitionReason::NormalCompletion)
        );
        assert!(!final_snap.session_locked);
        assert!(!final_snap.had_execution_deferred);
        assert_eq!(final_snap.steps.len(), 1);
        assert_eq!(final_snap.steps[0].command_state, CommandState::Completed);
        assert!(final_snap.steps[0]
            .output_masked
            .as_deref()
            .unwrap_or("")
            .contains(&ws.path_str()));
        assert_eq!(
            *events.lock(),
            vec![(
                EVENT_AGENT_RUN_COMPLETED.to_string(),
                "run-80-safe".to_string()
            )]
        );

        let _ = pty.close(&sid).await;
    }

    #[tokio::test]
    async fn approval_wait_blocks_unapproved_resume_then_resumes_to_completion() {
        let ws = TempWorkspace::new("approval_resume");
        let pty = Arc::new(PtyManager::new());
        let approvals = Arc::new(tokio::sync::Mutex::new(ApprovalRegistry::new()));
        let store = Arc::new(HistoryStore::open_in_memory().unwrap());
        let registry = make_registry();
        let events: Arc<Mutex<Vec<(String, String)>>> = Arc::new(Mutex::new(Vec::new()));
        let events_cb = Arc::clone(&events);
        let sink: MilestoneEventSink = Arc::new(move |ev, rid| {
            events_cb.lock().push((ev.to_string(), rid.to_string()));
        });

        let sid = provision_bash(&registry, &pty, &ws, "run-80-apr").await;
        let cmd = "printf STEP80_OK";
        let plan = make_plan(vec![
            safe_step(1, "pwd", ws.path()),
            review_step(2, cmd, ws.path()),
        ]);
        let specs = AgentRunRegistry::build_approval_specs(
            "run-80-apr",
            &plan,
            Some(&ws.path_str()),
            &ws.path_str(),
        );
        assert_eq!(specs.len(), 1);
        let approval_id = specs[0].approval_id.clone();

        let start = registry
            .start_registered_run(
                "run-80-apr".to_string(),
                sid.clone(),
                sample_analysis(),
                plan,
                "run safe then printf".to_string(),
                Some(ws.path_str()),
                Some(ws.path_str()),
                Some("/bin/bash".to_string()),
                specs,
                DelegationConfig::default(),
                RunDriverSource::MockDriver(Arc::new(ScriptedDriver { fail_message: None })),
                Arc::clone(&pty),
                Arc::clone(&approvals),
                Arc::clone(&store),
                Some(Arc::clone(&sink)),
                200,
            )
            .await
            .unwrap();
        assert_eq!(start.snapshot.state, AgentRunState::AwaitingApproval);
        assert_eq!(start.snapshot.approval_bindings.len(), 1);
        assert!(start
            .snapshot
            .steps
            .iter()
            .all(|s| s.command_state == CommandState::Pending));

        // Resume while Pending must fail with ApprovalNotReady and execute zero commands.
        let not_ready_err = registry
            .resume_run(
                "run-80-apr",
                RunDriverSource::MockDriver(Arc::new(ScriptedDriver { fail_message: None })),
                Arc::clone(&pty),
                Arc::clone(&approvals),
                Arc::clone(&store),
                Some(Arc::clone(&sink)),
                210,
            )
            .await
            .unwrap_err();
        assert!(matches!(
            not_ready_err,
            RunRegistryError::ApprovalNotReady { .. }
        ));

        // Approve through the shared AppState ApprovalRegistry (single source of truth).
        {
            let norm_ctx =
                AgentNormalizationContext::from_workspace_path_opt(Some(ws.path()), true);
            let mut reg = approvals.lock().await;
            reg.approve_single_step_display_with_audit(
                &approval_id,
                220,
                None,
                &norm_ctx,
                Some(&store),
            )
            .unwrap();
        }

        // Resume without relying on events -> pull snapshot converges to Completed.
        registry
            .resume_run(
                "run-80-apr",
                RunDriverSource::MockDriver(Arc::new(ScriptedDriver { fail_message: None })),
                Arc::clone(&pty),
                Arc::clone(&approvals),
                Arc::clone(&store),
                Some(sink),
                230,
            )
            .await
            .unwrap();
        let final_snap = poll_until_terminal(&registry, "run-80-apr", Duration::from_secs(8)).await;
        assert_eq!(final_snap.state, AgentRunState::Completed);
        assert!(!final_snap.session_locked);
        assert_eq!(final_snap.steps[1].exit_code, Some(0));
        assert!(final_snap.steps[1]
            .output_masked
            .as_deref()
            .unwrap_or("")
            .contains("STEP80_OK"));
        {
            let reg = approvals.lock().await;
            let req = reg.get(&approval_id).unwrap();
            assert_eq!(req.state, ApprovalState::Consumed);
            assert!(req.executed);
        }
        assert_eq!(
            *events.lock(),
            vec![
                (
                    EVENT_AGENT_RUN_AWAITING_APPROVAL.to_string(),
                    "run-80-apr".to_string()
                ),
                (
                    EVENT_AGENT_RUN_COMPLETED.to_string(),
                    "run-80-apr".to_string()
                ),
            ]
        );

        let _ = pty.close(&sid).await;
    }

    #[tokio::test]
    async fn cancel_token_interrupts_active_background_step_and_keeps_shell_alive() {
        let ws = TempWorkspace::new("cancel_token");
        let pty = Arc::new(PtyManager::new());
        let approvals = Arc::new(tokio::sync::Mutex::new(ApprovalRegistry::new()));
        let store = Arc::new(HistoryStore::open_in_memory().unwrap());
        let registry = make_registry();

        let sid = provision_bash(&registry, &pty, &ws, "run-80-cancel").await;
        let cmd = "sleep 10";
        let plan = make_plan(vec![
            review_step(1, cmd, ws.path()),
            safe_step(2, "pwd", ws.path()),
        ]);
        let specs = AgentRunRegistry::build_approval_specs(
            "run-80-cancel",
            &plan,
            Some(&ws.path_str()),
            &ws.path_str(),
        );
        let approval_id = specs[0].approval_id.clone();

        registry
            .start_registered_run(
                "run-80-cancel".to_string(),
                sid.clone(),
                sample_analysis(),
                plan,
                "sleep then pwd".to_string(),
                Some(ws.path_str()),
                Some(ws.path_str()),
                Some("/bin/bash".to_string()),
                specs,
                DelegationConfig::default(),
                RunDriverSource::MockDriver(Arc::new(ScriptedDriver { fail_message: None })),
                Arc::clone(&pty),
                Arc::clone(&approvals),
                Arc::clone(&store),
                None,
                200,
            )
            .await
            .unwrap();
        {
            let norm_ctx =
                AgentNormalizationContext::from_workspace_path_opt(Some(ws.path()), true);
            approvals
                .lock()
                .await
                .approve_single_step_display_with_audit(
                    &approval_id,
                    210,
                    None,
                    &norm_ctx,
                    Some(&store),
                )
                .unwrap();
        }

        let rx_c = pty.subscribe_output(&sid).await.unwrap();
        registry
            .resume_run(
                "run-80-cancel",
                RunDriverSource::MockDriver(Arc::new(ScriptedDriver { fail_message: None })),
                Arc::clone(&pty),
                Arc::clone(&approvals),
                Arc::clone(&store),
                None,
                220,
            )
            .await
            .unwrap();
        assert!(wait_for_osc133_c(rx_c, Duration::from_secs(5)).await);
        // Bash emits OSC 133;C from PS0 before finishing fork/tcsetpgrp for `sleep 10`.
        tokio::time::sleep(Duration::from_millis(50)).await;

        let cancel_res = registry
            .request_cancel("run-80-cancel", &pty, &store, 250)
            .await
            .unwrap();
        assert!(cancel_res.accepted);

        let final_snap =
            poll_until_terminal(&registry, "run-80-cancel", Duration::from_secs(5)).await;
        assert_eq!(final_snap.state, AgentRunState::Cancelled);
        assert_eq!(
            final_snap.terminal_reason,
            Some(RunTransitionReason::UserCancelled)
        );
        assert!(final_snap.cancel_requested);
        assert!(!final_snap.session_locked);
        assert_eq!(final_snap.steps[0].command_state, CommandState::Interrupted);
        assert_eq!(final_snap.steps[0].exit_code, Some(130));
        assert_eq!(final_snap.steps[1].command_state, CommandState::Pending);
        assert!(pty.is_session_alive(&sid).await);

        // Cancelling an already-terminal run must fail with RunAlreadyTerminal.
        let err = registry
            .request_cancel("run-80-cancel", &pty, &store, 300)
            .await
            .unwrap_err();
        assert!(matches!(err, RunRegistryError::RunAlreadyTerminal { .. }));

        let _ = pty.close(&sid).await;
    }

    #[tokio::test]
    async fn rejections_driver_failure_and_concurrent_run_isolation() {
        let ws = TempWorkspace::new("reject_iso");
        let pty = Arc::new(PtyManager::new());
        let approvals = Arc::new(tokio::sync::Mutex::new(ApprovalRegistry::new()));
        let store = Arc::new(HistoryStore::open_in_memory().unwrap());
        let registry = make_registry();

        // Unknown run_id rejected across snapshot / resume / cancel.
        assert!(matches!(
            registry.get_snapshot("missing"),
            Err(RunRegistryError::UnknownRunId { .. })
        ));
        assert!(matches!(
            registry
                .resume_run(
                    "missing",
                    RunDriverSource::MockDriver(Arc::new(ScriptedDriver { fail_message: None })),
                    Arc::clone(&pty),
                    Arc::clone(&approvals),
                    Arc::clone(&store),
                    None,
                    100,
                )
                .await,
            Err(RunRegistryError::UnknownRunId { .. })
        ));
        assert!(matches!(
            registry.request_cancel("missing", &pty, &store, 100).await,
            Err(RunRegistryError::UnknownRunId { .. })
        ));

        // Duplicate run_id rejected & driver failure transitions run to Failed + unlocks.
        let sid_fail = provision_bash(&registry, &pty, &ws, "run-80-fail").await;
        let sid_ok = provision_bash(&registry, &pty, &ws, "run-80-ok").await;
        let mut fail_step = safe_step(1, "pwd", ws.path());
        fail_step.role = SubagentRole::Investigation;
        registry
            .start_registered_run(
                "run-80-fail".to_string(),
                sid_fail.clone(),
                sample_analysis(),
                make_plan(vec![fail_step]),
                "fail test".to_string(),
                Some(ws.path_str()),
                Some(ws.path_str()),
                Some("/bin/bash".to_string()),
                Vec::new(),
                DelegationConfig::default(),
                RunDriverSource::MockDriver(Arc::new(ScriptedDriver {
                    fail_message: Some("mock driver boom".to_string()),
                })),
                Arc::clone(&pty),
                Arc::clone(&approvals),
                Arc::clone(&store),
                None,
                200,
            )
            .await
            .unwrap();
        registry
            .start_registered_run(
                "run-80-ok".to_string(),
                sid_ok.clone(),
                sample_analysis(),
                make_plan(vec![safe_step(1, "ls", ws.path())]),
                "ok concurrent".to_string(),
                Some(ws.path_str()),
                Some(ws.path_str()),
                Some("/bin/bash".to_string()),
                Vec::new(),
                DelegationConfig::default(),
                RunDriverSource::MockDriver(Arc::new(ScriptedDriver { fail_message: None })),
                Arc::clone(&pty),
                Arc::clone(&approvals),
                Arc::clone(&store),
                None,
                200,
            )
            .await
            .unwrap();

        let dup_err = registry
            .start_registered_run(
                "run-80-fail".to_string(),
                sid_fail.clone(),
                sample_analysis(),
                make_plan(vec![safe_step(1, "pwd", ws.path())]),
                "dup".to_string(),
                Some(ws.path_str()),
                Some(ws.path_str()),
                Some("/bin/bash".to_string()),
                Vec::new(),
                DelegationConfig::default(),
                RunDriverSource::MockDriver(Arc::new(ScriptedDriver { fail_message: None })),
                Arc::clone(&pty),
                Arc::clone(&approvals),
                Arc::clone(&store),
                None,
                210,
            )
            .await
            .unwrap_err();
        assert!(matches!(dup_err, RunRegistryError::DuplicateRunId { .. }));

        let fail_snap = poll_until_terminal(&registry, "run-80-fail", Duration::from_secs(8)).await;
        let ok_snap = poll_until_terminal(&registry, "run-80-ok", Duration::from_secs(8)).await;
        assert_eq!(fail_snap.state, AgentRunState::Failed);
        assert!(!fail_snap.session_locked);
        assert_eq!(ok_snap.state, AgentRunState::Completed);
        assert!(!ok_snap.session_locked);
        assert_ne!(fail_snap.session_id, ok_snap.session_id);

        let _ = pty.close(&sid_fail).await;
        let _ = pty.close(&sid_ok).await;
    }

    #[tokio::test]
    async fn stopped_initial_plan_step_limit_exceeded_terminates_without_executing_or_leaking_invariant(
    ) {
        let ws = TempWorkspace::new("stopped_step_limit");
        let pty = Arc::new(PtyManager::new());
        let approvals = Arc::new(tokio::sync::Mutex::new(ApprovalRegistry::new()));
        let store = Arc::new(HistoryStore::open_in_memory().unwrap());
        let registry = make_registry();
        let events: Arc<Mutex<Vec<(String, String)>>> = Arc::new(Mutex::new(Vec::new()));
        let events_cb = Arc::clone(&events);
        let sink: MilestoneEventSink = Arc::new(move |ev, rid| {
            events_cb.lock().push((ev.to_string(), rid.to_string()));
        });

        let sid = provision_bash(&registry, &pty, &ws, "run-stopped-limit").await;
        let steps: Vec<PlannedStep> = (1..=24)
            .map(|i| {
                let mut step = safe_step(i, "pwd", ws.path());
                if i == 2 {
                    step.gate = PlannedStepGate::RequiresApprovalNotExecuted;
                }
                step
            })
            .collect();
        let mut plan = make_plan(steps);
        plan.step_limit = StepLimitCheck {
            max_steps: 20,
            actual_steps: 24,
            exceeded: true,
        };
        plan.mark_stopped(PlanStopReason::StepLimitExceeded {
            actual_steps: 24,
            max_steps: 20,
        });

        let start = registry
            .start_registered_run(
                "run-stopped-limit".to_string(),
                sid.clone(),
                sample_analysis(),
                plan,
                "too many steps".to_string(),
                Some(ws.path_str()),
                Some(ws.path_str()),
                Some("/bin/bash".to_string()),
                Vec::new(),
                DelegationConfig::default(),
                RunDriverSource::MockDriver(Arc::new(ScriptedDriver { fail_message: None })),
                Arc::clone(&pty),
                Arc::clone(&approvals),
                store,
                Some(sink),
                300,
            )
            .await
            .unwrap();

        let snap = start.snapshot;
        assert_eq!(snap.state, AgentRunState::Failed);
        assert!(!snap.driving);
        assert!(!snap.session_locked);
        assert_eq!(snap.total_steps_executed, 0);
        assert!(snap.approval_bindings.is_empty());
        assert_eq!(
            snap.terminal_reason,
            Some(RunTransitionReason::LimitReached {
                kind: RunLimitKind::StepLimitExceeded {
                    actual_steps: 24,
                    max_steps: 20,
                }
            })
        );
        let err_text = snap
            .terminal_error
            .as_deref()
            .expect("terminal_error must carry user-readable stop reason");
        assert!(err_text.contains("step limit exceeded"));
        assert!(err_text.contains("24"));
        assert!(err_text.contains("20"));
        assert!(!err_text.contains("plan must be Pending"));
        assert!(!err_text.contains("when adopted"));

        let apr_snap = approvals.lock().await.list_snapshot(300, None);
        assert!(apr_snap.items.is_empty());
        assert_eq!(
            *events.lock(),
            vec![(
                EVENT_AGENT_RUN_FAILED.to_string(),
                "run-stopped-limit".to_string()
            )]
        );

        let _ = pty.close(&sid).await;
    }

    #[tokio::test]
    async fn approval_list_lock_wait_during_approved_step_execution() {
        let ws = TempWorkspace::new("lock_wait");
        let pty = Arc::new(PtyManager::new());
        let approvals = Arc::new(tokio::sync::Mutex::new(ApprovalRegistry::new()));
        let store = Arc::new(HistoryStore::open_in_memory().unwrap());
        let registry = make_registry();

        let sid = provision_bash(&registry, &pty, &ws, "run-90-lock").await;
        let cmd = "sleep 0.4";
        let plan = make_plan(vec![review_step(1, cmd, ws.path())]);
        let specs = AgentRunRegistry::build_approval_specs(
            "run-90-lock",
            &plan,
            Some(&ws.path_str()),
            &ws.path_str(),
        );
        let approval_id = specs[0].approval_id.clone();

        registry
            .start_registered_run(
                "run-90-lock".to_string(),
                sid.clone(),
                sample_analysis(),
                plan,
                "sleep briefly".to_string(),
                Some(ws.path_str()),
                Some(ws.path_str()),
                Some("/bin/bash".to_string()),
                specs,
                DelegationConfig::default(),
                RunDriverSource::MockDriver(Arc::new(ScriptedDriver { fail_message: None })),
                Arc::clone(&pty),
                Arc::clone(&approvals),
                Arc::clone(&store),
                None,
                200,
            )
            .await
            .unwrap();
        {
            let norm_ctx =
                AgentNormalizationContext::from_workspace_path_opt(Some(ws.path()), true);
            approvals
                .lock()
                .await
                .approve_single_step_display_with_audit(
                    &approval_id,
                    210,
                    None,
                    &norm_ctx,
                    Some(&store),
                )
                .unwrap();
        }

        let rx_c = pty.subscribe_output(&sid).await.unwrap();
        registry
            .resume_run(
                "run-90-lock",
                RunDriverSource::MockDriver(Arc::new(ScriptedDriver { fail_message: None })),
                Arc::clone(&pty),
                Arc::clone(&approvals),
                Arc::clone(&store),
                None,
                220,
            )
            .await
            .unwrap();

        // Wait until the approved `sleep 0.4` has actually started executing in bash.
        wait_for_osc133_c(rx_c, Duration::from_secs(5)).await;
        let t0 = std::time::Instant::now();
        let snap = approvals
            .lock()
            .await
            .list_snapshot_with_audit(230, None, Some(&store))
            .unwrap();
        let elapsed_ms = t0.elapsed().as_secs_f64() * 1000.0;
        eprintln!(
            "MEASURE approval_list_lock_wait_ms={:.2} items={}",
            elapsed_ms,
            snap.items.len()
        );
        assert_eq!(snap.items.len(), 1);
        assert!(
            elapsed_ms < 150.0,
            "expected non-blocking approval list lookup, waited {elapsed_ms:.2}ms"
        );

        let _ = poll_until_terminal(&registry, "run-90-lock", Duration::from_secs(5)).await;
        let _ = pty.close(&sid).await;
    }

    #[tokio::test]
    async fn step9_5_snapshot_exposes_non_executed_result_for_denied_approval() {
        let ws = TempWorkspace::new("snap_denied");
        let pty = Arc::new(PtyManager::new());
        let approvals = Arc::new(tokio::sync::Mutex::new(ApprovalRegistry::new()));
        let store = Arc::new(HistoryStore::open_in_memory().unwrap());
        let registry = make_registry();

        let sid = provision_bash(&registry, &pty, &ws, "run-95-snap-deny").await;
        let plan = make_plan(vec![
            safe_step(1, "pwd", ws.path()),
            review_step(2, "printf SHOULD_NOT_RUN", ws.path()),
        ]);
        let specs = AgentRunRegistry::build_approval_specs(
            "run-95-snap-deny",
            &plan,
            Some(&ws.path_str()),
            &ws.path_str(),
        );
        let approval_id = specs[0].approval_id.clone();

        registry
            .start_registered_run(
                "run-95-snap-deny".to_string(),
                sid.clone(),
                sample_analysis(),
                plan,
                "deny snapshot".to_string(),
                Some(ws.path_str()),
                Some(ws.path_str()),
                Some("/bin/bash".to_string()),
                specs,
                DelegationConfig::default(),
                RunDriverSource::MockDriver(Arc::new(ScriptedDriver { fail_message: None })),
                Arc::clone(&pty),
                Arc::clone(&approvals),
                Arc::clone(&store),
                None,
                200,
            )
            .await
            .unwrap();

        approvals
            .lock()
            .await
            .deny_single_step(&approval_id, 210, Some("no".to_string()))
            .unwrap();

        let snap = registry
            .resume_run(
                "run-95-snap-deny",
                RunDriverSource::MockDriver(Arc::new(ScriptedDriver { fail_message: None })),
                Arc::clone(&pty),
                Arc::clone(&approvals),
                Arc::clone(&store),
                None,
                220,
            )
            .await
            .unwrap();

        assert_eq!(snap.state, AgentRunState::Cancelled);
        assert_eq!(snap.total_steps_executed, 0);
        assert_eq!(snap.steps[0].command_state, CommandState::Pending);
        assert_eq!(snap.steps[0].result, None);
        assert_eq!(snap.steps[1].command_state, CommandState::Unknown);
        assert_eq!(snap.steps[1].exit_code, None);
        let res = snap.steps[1]
            .result
            .as_ref()
            .expect("denied step must carry non-executed CommandResult in snapshot");
        assert_eq!(res.status, CommandState::Unknown);
        assert_eq!(
            res.termination_reason,
            Some(crate::execution_types::TerminationReason::ApprovalDenied)
        );
        assert_eq!(res.exit_code, None);
        assert_eq!(res.started_at_ms, None);
        assert_eq!(res.finished_at_ms, None);
        assert_eq!(res.duration_ms, None);
        assert_eq!(res.output_masked, "");

        let _ = pty.close(&sid).await;
    }

    #[tokio::test]
    async fn step9_5_snapshot_exposes_non_executed_result_for_blocked_step_on_arrival() {
        let ws = TempWorkspace::new("snap_blocked");
        let pty = Arc::new(PtyManager::new());
        let approvals = Arc::new(tokio::sync::Mutex::new(ApprovalRegistry::new()));
        let store = Arc::new(HistoryStore::open_in_memory().unwrap());
        let registry = make_registry();

        let sid = provision_bash(&registry, &pty, &ws, "run-95-snap-blk").await;
        let eval_blk = evaluate_phase4_command_gate("rm -rf /", Some(ws.path()));
        let blocked = PlannedStep {
            step_index: 2,
            role: SubagentRole::Execution,
            objective: "blocked step".to_string(),
            inputs: Vec::new(),
            expected_output: "never".to_string(),
            evaluated_commands: vec![eval_blk],
            gate: PlannedStepGate::BlockedByPolicy,
            status: PlanStepStatus::Pending,
            gate_note: Some("AgentBlock".to_string()),
        };
        let plan = make_plan(vec![
            review_step(1, "printf STEP1_OK", ws.path()),
            blocked,
            safe_step(3, "pwd", ws.path()),
        ]);
        let specs = AgentRunRegistry::build_approval_specs(
            "run-95-snap-blk",
            &plan,
            Some(&ws.path_str()),
            &ws.path_str(),
        );
        let approval_id = specs[0].approval_id.clone();

        registry
            .start_registered_run(
                "run-95-snap-blk".to_string(),
                sid.clone(),
                sample_analysis(),
                plan,
                "blocked snapshot".to_string(),
                Some(ws.path_str()),
                Some(ws.path_str()),
                Some("/bin/bash".to_string()),
                specs,
                DelegationConfig::default(),
                RunDriverSource::MockDriver(Arc::new(ScriptedDriver { fail_message: None })),
                Arc::clone(&pty),
                Arc::clone(&approvals),
                Arc::clone(&store),
                None,
                200,
            )
            .await
            .unwrap();

        {
            let norm_ctx =
                AgentNormalizationContext::from_workspace_path_opt(Some(ws.path()), true);
            approvals
                .lock()
                .await
                .approve_single_step_display_with_audit(
                    &approval_id,
                    210,
                    None,
                    &norm_ctx,
                    Some(&store),
                )
                .unwrap();
        }

        registry
            .resume_run(
                "run-95-snap-blk",
                RunDriverSource::MockDriver(Arc::new(ScriptedDriver { fail_message: None })),
                Arc::clone(&pty),
                Arc::clone(&approvals),
                Arc::clone(&store),
                None,
                220,
            )
            .await
            .unwrap();

        let snap = poll_until_terminal(&registry, "run-95-snap-blk", Duration::from_secs(5)).await;
        assert_eq!(snap.state, AgentRunState::Failed);
        assert_eq!(snap.steps[0].command_state, CommandState::Completed);
        assert_eq!(snap.steps[1].command_state, CommandState::Unknown);
        let res = snap.steps[1]
            .result
            .as_ref()
            .expect("blocked step must carry non-executed CommandResult in snapshot");
        assert_eq!(res.status, CommandState::Unknown);
        assert_eq!(
            res.termination_reason,
            Some(crate::execution_types::TerminationReason::BlockedByPolicy)
        );
        assert_eq!(res.exit_code, None);
        assert_eq!(res.started_at_ms, None);
        assert_eq!(res.finished_at_ms, None);
        assert_eq!(res.duration_ms, None);
        assert_eq!(res.output_masked, "");
        assert_eq!(snap.steps[2].command_state, CommandState::Pending);
        assert_eq!(snap.steps[2].result, None);

        let _ = pty.close(&sid).await;
    }

    #[tokio::test]
    async fn step9_8_agent_approved_resume_triad() {
        use crate::execution_adapter::ExecutionEventSink;
        use crate::execution_types::ExecutionSource;
        use crate::history_store::HistoryQuery;
        use crate::watchdog::{WatchdogExecutionEventSink, WatchdogService};

        let ws = TempWorkspace::new("step9_8_agent_triad");
        let pty = Arc::new(PtyManager::new());
        let approvals = Arc::new(tokio::sync::Mutex::new(ApprovalRegistry::new()));
        let store = Arc::new(HistoryStore::open_in_memory().unwrap());
        let wd_service = Arc::new(WatchdogService::new());
        let wd_sink: Arc<dyn ExecutionEventSink> = Arc::new(WatchdogExecutionEventSink::new(
            Arc::clone(&wd_service),
            Arc::clone(&store),
            Arc::new(|| true),
        ));
        let supervisor = Arc::new(
            ProcessSupervisor::with_timeouts(Duration::from_secs(10), Duration::from_secs(3))
                .with_history_store(Arc::clone(&store))
                .with_event_sink(wd_sink),
        );
        let registry = AgentRunRegistry::with_components(
            supervisor,
            Arc::new(Mutex::new(ExecutionContextRegistry::new())),
        );

        let sid = provision_bash(&registry, &pty, &ws, "run-98-agent").await;
        let plan = make_plan(vec![review_step(1, "printf STEP98_AGENT_OK", ws.path())]);
        let specs = AgentRunRegistry::build_approval_specs(
            "run-98-agent",
            &plan,
            Some(&ws.path_str()),
            &ws.path_str(),
        );
        let approval_id = specs[0].approval_id.clone();

        let start = registry
            .start_registered_run(
                "run-98-agent".to_string(),
                sid.clone(),
                sample_analysis(),
                plan,
                "step 9.8 agent triad".to_string(),
                Some(ws.path_str()),
                Some(ws.path_str()),
                Some("/bin/bash".to_string()),
                specs,
                DelegationConfig::default(),
                RunDriverSource::MockDriver(Arc::new(ScriptedDriver { fail_message: None })),
                Arc::clone(&pty),
                Arc::clone(&approvals),
                Arc::clone(&store),
                None,
                5_000,
            )
            .await
            .unwrap();
        assert_eq!(start.snapshot.state, AgentRunState::AwaitingApproval);

        {
            let norm_ctx =
                AgentNormalizationContext::from_workspace_path_opt(Some(ws.path()), true);
            approvals
                .lock()
                .await
                .approve_single_step_display_with_audit(
                    &approval_id,
                    5_100,
                    None,
                    &norm_ctx,
                    Some(store.as_ref()),
                )
                .unwrap();
        }

        registry
            .resume_run(
                "run-98-agent",
                RunDriverSource::MockDriver(Arc::new(ScriptedDriver { fail_message: None })),
                Arc::clone(&pty),
                Arc::clone(&approvals),
                Arc::clone(&store),
                None,
                5_200,
            )
            .await
            .unwrap();

        let final_snap =
            poll_until_terminal(&registry, "run-98-agent", Duration::from_secs(5)).await;
        assert_eq!(final_snap.state, AgentRunState::Completed);

        // (1) agent_audit_log
        let audit = store
            .query_audit_entries(Some("run-98-agent"), None)
            .unwrap();
        assert!(audit
            .iter()
            .any(|e| e.approval_status == "awaiting_approval"));
        assert!(audit
            .iter()
            .any(|e| e.approval_status == "approved" && e.exit_code == Some(0)));

        // (2) command_history: exactly 1 agent row with agent_run_id
        let rows = store
            .query_records(&HistoryQuery {
                session_id: Some(sid.clone()),
                limit: Some(50),
                ..Default::default()
            })
            .unwrap()
            .records;
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].source, ExecutionSource::Agent);
        assert_eq!(rows[0].agent_run_id.as_deref(), Some("run-98-agent"));
        assert_eq!(rows[0].pane_id, "");
        assert!(rows[0].osc133);
        assert_eq!(rows[0].exit_code, Some(0));

        // (3) Watchdog: exactly 1 Engine event
        assert_eq!(wd_service.metrics().total_events, 1);

        let _ = pty.close(&sid).await;
    }

    #[tokio::test]
    async fn step2_reset_inactive_approvals_sweeps_purges_and_preserves_active_and_pipeline() {
        use crate::agent_review::approval::ApprovalRequestParams;

        let ws = TempWorkspace::new("step2_reset_inactive");
        let pty = Arc::new(PtyManager::new());
        let approvals = Arc::new(tokio::sync::Mutex::new(ApprovalRegistry::new()));
        let store = Arc::new(HistoryStore::open_in_memory().unwrap());
        let supervisor = Arc::new(ProcessSupervisor::with_timeouts(
            Duration::from_secs(10),
            Duration::from_secs(3),
        ));
        let registry = AgentRunRegistry::with_components(
            supervisor,
            Arc::new(Mutex::new(ExecutionContextRegistry::new())),
        );

        // Start one active (AwaitingApproval) Agent run so it stays non-terminal in `registry`.
        let sid = provision_bash(&registry, &pty, &ws, "run-active").await;
        let plan = make_plan(vec![review_step(1, "printf ACTIVE_RUN", ws.path())]);
        let specs = AgentRunRegistry::build_approval_specs(
            "run-active",
            &plan,
            Some(&ws.path_str()),
            &ws.path_str(),
        );
        registry
            .start_registered_run(
                "run-active".to_string(),
                sid.clone(),
                sample_analysis(),
                plan,
                "active".to_string(),
                Some(ws.path_str()),
                Some(ws.path_str()),
                None,
                specs,
                DelegationConfig::default(),
                RunDriverSource::MockDriver(Arc::new(ScriptedDriver { fail_message: None })),
                Arc::clone(&pty),
                Arc::clone(&approvals),
                Arc::clone(&store),
                None,
                1_000,
            )
            .await
            .unwrap();

        // Seed stale overdue Agent ticket (absent from registry) and non-terminal Pipeline ticket.
        {
            let ctx = AgentNormalizationContext::from_workspace_path_opt(Some(ws.path()), true);
            let mut reg = approvals.lock().await;
            reg.submit_step_command_with_audit(
                ApprovalRequestParams {
                    approval_id: "apr_stale_old".to_string(),
                    run_id: "run-stale-old".to_string(),
                    step_index: 1,
                    session_id: sid.clone(),
                    pane_id: None,
                    workspace_root: Some(ws.path_str()),
                    cwd: ws.path_str(),
                    raw_command: "cargo test".to_string(),
                    created_at_ms: 1_000,
                    timeout_ms: Some(1_000),
                },
                &ctx,
                Some(&store),
            )
            .unwrap();
            reg.submit_step_command_with_audit(
                ApprovalRequestParams {
                    approval_id: "apr_pipe_live".to_string(),
                    run_id: "pipe_live_1".to_string(),
                    step_index: 0,
                    session_id: sid.clone(),
                    pane_id: None,
                    workspace_root: Some(ws.path_str()),
                    cwd: ws.path_str(),
                    raw_command: "cargo test".to_string(),
                    created_at_ms: 1_000,
                    timeout_ms: Some(60_000),
                },
                &ctx,
                Some(&store),
            )
            .unwrap();
        }

        // Sweep (now=3_000 expires apr_stale_old with timeout audit) -> purge inactive Agent tickets.
        let purged = registry
            .reset_inactive_approvals("run-new", &approvals, &store, 3_000)
            .await
            .unwrap();
        assert_eq!(purged, 1);

        let reg = approvals.lock().await;
        assert!(reg.get("apr_stale_old").is_none());
        assert!(reg.get("apr_run-active_1").is_some());
        assert!(reg.get("apr_pipe_live").is_some());
        drop(reg);

        let stale_audit = store
            .query_audit_entries(Some("run-stale-old"), Some(10))
            .unwrap();
        assert!(stale_audit.iter().any(|e| e.approval_status == "timeout"));

        let _ = pty.close(&sid).await;
    }

    #[tokio::test]
    async fn step3_run_outcomes_persisted_for_completed_failed_and_cancelled() {
        let ws = TempWorkspace::new("step3_outcomes");
        let pty = Arc::new(PtyManager::new());
        let approvals = Arc::new(tokio::sync::Mutex::new(ApprovalRegistry::new()));
        let store = Arc::new(HistoryStore::open_in_memory().unwrap());
        let registry = make_registry();

        // 1. Completed (AgentSafe normal_completion)
        let sid_ok = provision_bash(&registry, &pty, &ws, "run-s3-ok").await;
        registry
            .start_registered_run(
                "run-s3-ok".to_string(),
                sid_ok.clone(),
                sample_analysis(),
                make_plan(vec![safe_step(1, "pwd", ws.path())]),
                "ok".to_string(),
                Some(ws.path_str()),
                Some(ws.path_str()),
                Some("/bin/bash".to_string()),
                Vec::new(),
                DelegationConfig::default(),
                RunDriverSource::MockDriver(Arc::new(ScriptedDriver { fail_message: None })),
                Arc::clone(&pty),
                Arc::clone(&approvals),
                Arc::clone(&store),
                None,
                1_000,
            )
            .await
            .unwrap();
        let snap_ok = poll_until_terminal(&registry, "run-s3-ok", Duration::from_secs(5)).await;
        assert_eq!(snap_ok.state, AgentRunState::Completed);
        let rec_ok = store.get_agent_run_outcome("run-s3-ok").unwrap().unwrap();
        assert_eq!(rec_ok.terminal_state, "completed");
        assert!(rec_ok.terminal_reason.contains("normal_completion"));

        // 2. Failed (ApprovalExpired via resume_run gate path)
        let sid_exp = provision_bash(&registry, &pty, &ws, "run-s3-exp").await;
        let plan_exp = make_plan(vec![review_step(1, "printf EXP", ws.path())]);
        let mut specs_exp = AgentRunRegistry::build_approval_specs(
            "run-s3-exp",
            &plan_exp,
            Some(&ws.path_str()),
            &ws.path_str(),
        );
        specs_exp[0].timeout_ms = Some(1_000);
        registry
            .start_registered_run(
                "run-s3-exp".to_string(),
                sid_exp.clone(),
                sample_analysis(),
                plan_exp,
                "expire".to_string(),
                Some(ws.path_str()),
                Some(ws.path_str()),
                Some("/bin/bash".to_string()),
                specs_exp,
                DelegationConfig::default(),
                RunDriverSource::MockDriver(Arc::new(ScriptedDriver { fail_message: None })),
                Arc::clone(&pty),
                Arc::clone(&approvals),
                Arc::clone(&store),
                None,
                1_000,
            )
            .await
            .unwrap();
        let snap_exp = registry
            .resume_run(
                "run-s3-exp",
                RunDriverSource::MockDriver(Arc::new(ScriptedDriver { fail_message: None })),
                Arc::clone(&pty),
                Arc::clone(&approvals),
                Arc::clone(&store),
                None,
                3_000,
            )
            .await
            .unwrap();
        assert_eq!(snap_exp.state, AgentRunState::Failed);
        let rec_exp = store.get_agent_run_outcome("run-s3-exp").unwrap().unwrap();
        assert_eq!(rec_exp.terminal_state, "failed");
        assert!(rec_exp.terminal_reason.contains("approval_expired"));

        // 3. Failed (Malformed/driver failure via start driver path)
        let sid_mal = provision_bash(&registry, &pty, &ws, "run-s3-mal").await;
        let mut mal_step = safe_step(1, "pwd", ws.path());
        mal_step.role = SubagentRole::Investigation;
        registry
            .start_registered_run(
                "run-s3-mal".to_string(),
                sid_mal.clone(),
                sample_analysis(),
                make_plan(vec![mal_step]),
                "malformed".to_string(),
                Some(ws.path_str()),
                Some(ws.path_str()),
                Some("/bin/bash".to_string()),
                Vec::new(),
                DelegationConfig::default(),
                RunDriverSource::MockDriver(Arc::new(ScriptedDriver {
                    fail_message: Some("MalformedModelOutput: invalid JSON".to_string()),
                })),
                Arc::clone(&pty),
                Arc::clone(&approvals),
                Arc::clone(&store),
                None,
                1_000,
            )
            .await
            .unwrap();
        let snap_mal = poll_until_terminal(&registry, "run-s3-mal", Duration::from_secs(5)).await;
        assert_eq!(snap_mal.state, AgentRunState::Failed);
        let rec_mal = store.get_agent_run_outcome("run-s3-mal").unwrap().unwrap();
        assert_eq!(rec_mal.terminal_state, "failed");
        assert!(
            rec_mal.terminal_reason.contains("MalformedModelOutput")
                || rec_mal.terminal_reason.contains("execution_error")
                || rec_mal.terminal_reason.contains("failed"),
            "unexpected terminal_reason: {}",
            rec_mal.terminal_reason
        );

        // 4. Cancelled (idle cancel via request_cancel)
        let sid_can = provision_bash(&registry, &pty, &ws, "run-s3-can").await;
        let plan_can = make_plan(vec![review_step(1, "printf CANCEL", ws.path())]);
        let specs_can = AgentRunRegistry::build_approval_specs(
            "run-s3-can",
            &plan_can,
            Some(&ws.path_str()),
            &ws.path_str(),
        );
        registry
            .start_registered_run(
                "run-s3-can".to_string(),
                sid_can.clone(),
                sample_analysis(),
                plan_can,
                "cancel".to_string(),
                Some(ws.path_str()),
                Some(ws.path_str()),
                Some("/bin/bash".to_string()),
                specs_can,
                DelegationConfig::default(),
                RunDriverSource::MockDriver(Arc::new(ScriptedDriver { fail_message: None })),
                Arc::clone(&pty),
                Arc::clone(&approvals),
                Arc::clone(&store),
                None,
                1_000,
            )
            .await
            .unwrap();
        let cancel_res = registry
            .request_cancel("run-s3-can", &pty, &store, 1_500)
            .await
            .unwrap();
        assert_eq!(cancel_res.state, AgentRunState::Cancelled);
        let rec_can = store.get_agent_run_outcome("run-s3-can").unwrap().unwrap();
        assert_eq!(rec_can.terminal_state, "cancelled");
        assert!(rec_can.terminal_reason.contains("user_cancelled"));

        let _ = pty.close(&sid_ok).await;
        let _ = pty.close(&sid_exp).await;
        let _ = pty.close(&sid_mal).await;
        let _ = pty.close(&sid_can).await;
    }

    #[tokio::test]
    async fn step3_run_outcome_created_at_uses_persist_time_not_caller_now_ms() {
        let ws = TempWorkspace::new("step3_outcomes_created_at");
        let pty = Arc::new(PtyManager::new());
        let approvals = Arc::new(tokio::sync::Mutex::new(ApprovalRegistry::new()));
        let store = Arc::new(HistoryStore::open_in_memory().unwrap());
        let registry = make_registry();

        // 1. Start driver completion path with a stale caller `now_ms`.
        let stale_start_ms = 1_000_i64;
        let sid_ok = provision_bash(&registry, &pty, &ws, "run-s3-ts-ok").await;
        let before_ok_ms = now_epoch_ms();
        registry
            .start_registered_run(
                "run-s3-ts-ok".to_string(),
                sid_ok.clone(),
                sample_analysis(),
                make_plan(vec![safe_step(1, "pwd", ws.path())]),
                "ok".to_string(),
                Some(ws.path_str()),
                Some(ws.path_str()),
                Some("/bin/bash".to_string()),
                Vec::new(),
                DelegationConfig::default(),
                RunDriverSource::MockDriver(Arc::new(ScriptedDriver { fail_message: None })),
                Arc::clone(&pty),
                Arc::clone(&approvals),
                Arc::clone(&store),
                None,
                stale_start_ms,
            )
            .await
            .unwrap();
        let snap_ok = poll_until_terminal(&registry, "run-s3-ts-ok", Duration::from_secs(5)).await;
        assert_eq!(snap_ok.state, AgentRunState::Completed);
        assert_eq!(snap_ok.updated_at_ms, stale_start_ms);
        let rec_ok = store
            .get_agent_run_outcome("run-s3-ts-ok")
            .unwrap()
            .unwrap();
        let after_ok_ms = now_epoch_ms();
        assert!(
            rec_ok.created_at >= before_ok_ms && rec_ok.created_at <= after_ok_ms,
            "expected outcome created_at in [{before_ok_ms}, {after_ok_ms}], got {}",
            rec_ok.created_at
        );
        assert_ne!(rec_ok.created_at, stale_start_ms);

        // 2. Resume gate expiration path with a stale caller `now_ms`.
        let stale_resume_ms = 3_000_i64;
        let sid_exp = provision_bash(&registry, &pty, &ws, "run-s3-ts-exp").await;
        let plan_exp = make_plan(vec![review_step(1, "printf EXP", ws.path())]);
        let mut specs_exp = AgentRunRegistry::build_approval_specs(
            "run-s3-ts-exp",
            &plan_exp,
            Some(&ws.path_str()),
            &ws.path_str(),
        );
        specs_exp[0].timeout_ms = Some(1_000);
        registry
            .start_registered_run(
                "run-s3-ts-exp".to_string(),
                sid_exp.clone(),
                sample_analysis(),
                plan_exp,
                "expire".to_string(),
                Some(ws.path_str()),
                Some(ws.path_str()),
                Some("/bin/bash".to_string()),
                specs_exp,
                DelegationConfig::default(),
                RunDriverSource::MockDriver(Arc::new(ScriptedDriver { fail_message: None })),
                Arc::clone(&pty),
                Arc::clone(&approvals),
                Arc::clone(&store),
                None,
                stale_start_ms,
            )
            .await
            .unwrap();
        let before_exp_ms = now_epoch_ms();
        let snap_exp = registry
            .resume_run(
                "run-s3-ts-exp",
                RunDriverSource::MockDriver(Arc::new(ScriptedDriver { fail_message: None })),
                Arc::clone(&pty),
                Arc::clone(&approvals),
                Arc::clone(&store),
                None,
                stale_resume_ms,
            )
            .await
            .unwrap();
        let after_exp_ms = now_epoch_ms();
        assert_eq!(snap_exp.state, AgentRunState::Failed);
        assert_eq!(snap_exp.updated_at_ms, stale_resume_ms);
        let rec_exp = store
            .get_agent_run_outcome("run-s3-ts-exp")
            .unwrap()
            .unwrap();
        assert!(
            rec_exp.created_at >= before_exp_ms && rec_exp.created_at <= after_exp_ms,
            "expected outcome created_at in [{before_exp_ms}, {after_exp_ms}], got {}",
            rec_exp.created_at
        );
        assert_ne!(rec_exp.created_at, stale_resume_ms);

        // 3. Idle cancel path with a stale caller `now_ms`.
        let stale_cancel_ms = 1_500_i64;
        let sid_can = provision_bash(&registry, &pty, &ws, "run-s3-ts-can").await;
        let plan_can = make_plan(vec![review_step(1, "printf CANCEL", ws.path())]);
        let specs_can = AgentRunRegistry::build_approval_specs(
            "run-s3-ts-can",
            &plan_can,
            Some(&ws.path_str()),
            &ws.path_str(),
        );
        registry
            .start_registered_run(
                "run-s3-ts-can".to_string(),
                sid_can.clone(),
                sample_analysis(),
                plan_can,
                "cancel".to_string(),
                Some(ws.path_str()),
                Some(ws.path_str()),
                Some("/bin/bash".to_string()),
                specs_can,
                DelegationConfig::default(),
                RunDriverSource::MockDriver(Arc::new(ScriptedDriver { fail_message: None })),
                Arc::clone(&pty),
                Arc::clone(&approvals),
                Arc::clone(&store),
                None,
                stale_start_ms,
            )
            .await
            .unwrap();
        let before_can_ms = now_epoch_ms();
        let cancel_res = registry
            .request_cancel("run-s3-ts-can", &pty, &store, stale_cancel_ms)
            .await
            .unwrap();
        let after_can_ms = now_epoch_ms();
        assert_eq!(cancel_res.state, AgentRunState::Cancelled);
        let rec_can = store
            .get_agent_run_outcome("run-s3-ts-can")
            .unwrap()
            .unwrap();
        assert!(
            rec_can.created_at >= before_can_ms && rec_can.created_at <= after_can_ms,
            "expected outcome created_at in [{before_can_ms}, {after_can_ms}], got {}",
            rec_can.created_at
        );
        assert_ne!(rec_can.created_at, stale_cancel_ms);

        let _ = pty.close(&sid_ok).await;
        let _ = pty.close(&sid_exp).await;
        let _ = pty.close(&sid_can).await;
    }

    #[tokio::test]
    async fn dp10_21_snapshot_exposes_configured_max_steps_per_run() {
        let ws = TempWorkspace::new("dp10_21_snapshot_max_steps");
        let pty = Arc::new(PtyManager::new());
        let approvals = Arc::new(tokio::sync::Mutex::new(ApprovalRegistry::new()));
        let store = Arc::new(HistoryStore::open_in_memory().unwrap());
        let registry = make_registry();

        let sid = provision_bash(&registry, &pty, &ws, "run-dp10-21-max-steps").await;
        let cfg = DelegationConfig {
            max_steps_per_run: 7,
            ..DelegationConfig::default()
        };
        let snap = registry
            .start_registered_run(
                "run-dp10-21-max-steps".to_string(),
                sid.clone(),
                sample_analysis(),
                make_plan(vec![safe_step(1, "pwd", ws.path())]),
                "custom limit".to_string(),
                Some(ws.path_str()),
                Some(ws.path_str()),
                Some("/bin/bash".to_string()),
                Vec::new(),
                cfg,
                RunDriverSource::MockDriver(Arc::new(ScriptedDriver { fail_message: None })),
                Arc::clone(&pty),
                Arc::clone(&approvals),
                Arc::clone(&store),
                None,
                1_000,
            )
            .await
            .unwrap();
        assert_eq!(snap.snapshot.max_steps, 7);
        let serialized = serde_json::to_value(&snap.snapshot).unwrap();
        assert_eq!(serialized["max_steps"], 7);

        let _ =
            poll_until_terminal(&registry, "run-dp10-21-max-steps", Duration::from_secs(5)).await;
        let _ = pty.close(&sid).await;
    }
}
