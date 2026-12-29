//! Phase 7 Step 7.10: Wiring-level Agent Runtime Test Suite.
//!
//! Exercises all 7 plan §22 Step 7.10 scenarios through `run_wiring` against real
//! `/bin/bash` PTYs and a scripted `DelegationDriver` (no live LLM, no IPC/UI):
//! 1. Normal execution (`AgentSafe` plan -> `Completed`, lock released, handoff ready)
//! 2. Approval wait & resume (`AwaitingApproval` -> `awaiting_approval` audit -> approve ->
//!    `Completed`, `ApprovalRequest.executed == true`, append-only `aud_exec_*` audit row with
//!    `exit_code` and execution status; plus non-zero exit_code recording & two-phase guard)
//! 3. Denial (`deny` -> `Cancelled(ApprovalDenied)`, zero commands run, `executed == false`)
//! 4. Abnormal termination (shell exits mid-step -> `Interrupted` + `OsExit`, run
//!    `Failed(ShellExitedUnexpectedly)`, trailing step skipped, handoff reports `ShellExited`)
//! 5. Cancellation (Step 7.7 `cancel_wired_run` interrupts active step -> `Interrupted`,
//!    run `Cancelled(UserCancelled)`, trailing step unexecuted, lock released, shell survives)
//! 6. Timeout (inject short timeout via existing `ProcessSupervisor::with_timeouts` seam —
//!    product default 120s unchanged — interrupts step, trailing step skipped, shell survives)
//! 7. Manual input rejection (locked user writes rejected, pure `"\x03"` passes and interrupts,
//!    normal input restored after lock release / handoff)

use crate::agent::analysis::AnalysisResult;
use crate::agent::approval_gate::{ApprovalGate, ApprovalSubmissionSpec};
use crate::agent::delegation::{
    DelegationConfig, DelegationDriver, DelegationInput, DelegationRunContext,
};
use crate::agent::execution_context::{ExecutionContextRegistry, HandoffOutcome};
use crate::agent::investigation::{AgentSafeCommandExecutor, InvestigationResult};
use crate::agent::plan_manager::ManagedTaskPlan;
use crate::agent::process_supervisor::ProcessSupervisor;
use crate::agent::request_analysis::{
    ExtractedRequestInfo, RequestAnalysisOutput, RequestAnalysisResult, RequestIntent,
    TaskComplexity,
};
use crate::agent::review::ReviewResult;
use crate::agent::run_state::{AgentRun, AgentRunState, RunTransitionReason};
use crate::agent::run_wiring::{
    cancel_wired_run, handoff_wired_run, resume_wired_run_after_approvals, start_wired_run,
    RunRuntimeHandles, RunStartOutcome,
};
use crate::agent::task_planner::{
    PlanStatus, PlanStepStatus, PlannedStep, PlannedStepGate, StepLimitCheck, TaskPlan,
};
use crate::agent::types::{
    evaluate_phase4_command_gate, ModelTarget, OrchestratorStage, Phase4ExecutionGate,
    SubagentInput, SubagentOutput, SubagentRole, SubagentStatus,
};
use crate::agent_review::approval::{
    ApprovalModelError, ApprovalRegistry, ApprovalRequestParams, ApprovalState,
};
use crate::agent_review::normalization::AgentNormalizationContext;
use crate::ai_backend::budget::{allocate_token_budget, TokenBudget};
use crate::ai_backend::capabilities::PipelineExecutionMode;
use crate::ai_backend::error::AiBackendError;
use crate::ai_backend::types::{BackendCapabilities, ContextInfoSource, ModelContextInfo};
use crate::ai_backend::{AiResult, BackendKind};
use crate::execution_types::{CommandState, MeasurementProvenance};
use crate::history_store::HistoryStore;
use crate::pty::{PtyCreateOptions, PtyManager, SessionLockError};
use crate::shell_integration::{ShellIntegrationManager, ShellIntegrationMode};
use futures_util::future::BoxFuture;
use parking_lot::Mutex;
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
            "waddle_step7_10_{}_{}_{}",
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

struct ScriptedDriver;

impl DelegationDriver for ScriptedDriver {
    fn run_investigation_step<'a>(
        &'a self,
        step: &'a PlannedStep,
        subagent_input: SubagentInput,
        ctx: &'a DelegationRunContext,
        safe_executor: Option<&'a dyn AgentSafeCommandExecutor>,
    ) -> BoxFuture<'a, AiResult<InvestigationResult>> {
        Box::pin(async move {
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
        Box::pin(async { unreachable!("not used in Step 7.10 runtime tests") })
    }

    fn run_review_step<'a>(
        &'a self,
        _step: &'a PlannedStep,
        _subagent_input: SubagentInput,
        _current_plan: &'a TaskPlan,
        _ctx: &'a DelegationRunContext,
    ) -> BoxFuture<'a, AiResult<ReviewResult>> {
        Box::pin(async { unreachable!("not used in Step 7.10 runtime tests") })
    }

    fn replan_task<'a>(
        &'a self,
        _replan_reason: &'a str,
        _next_revision: u32,
        _remaining_step_budget: u32,
        _ctx: &'a DelegationRunContext,
    ) -> BoxFuture<'a, AiResult<TaskPlan>> {
        Box::pin(async { unreachable!("not used in Step 7.10 runtime tests") })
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
            summary: "step 7.10 runtime test".to_string(),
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
        Phase4ExecutionGate::AllowedAgentSafe,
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
    assert_eq!(
        eval.gate,
        Phase4ExecutionGate::RequiresApprovalNotExecuted,
        "expected '{}' to be AgentReview, got {:?}",
        cmd,
        eval
    );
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
        goal_summary: "step 7.10 plan".to_string(),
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
        user_request: "step 7.10 test".to_string(),
        request_analysis: sample_request_analysis(),
        initial_plan: plan,
        history_context: None,
        initial_step_logs: Vec::new(),
        initial_step_summaries: Vec::new(),
        allow_file_creation: false,
        allow_tee: false,
        home_dir: None,
        locale: crate::messages::Locale::En,
    }
}

fn approval_spec(
    step_index: u32,
    approval_id: &str,
    ws: &TempWorkspace,
    cmd: &str,
) -> ApprovalSubmissionSpec {
    ApprovalSubmissionSpec {
        step_index,
        approval_id: approval_id.to_string(),
        pane_id: None,
        workspace_root: Some(ws.path_str()),
        cwd: ws.path_str(),
        raw_command: cmd.to_string(),
        timeout_ms: Some(60_000),
    }
}

async fn setup_bash(
    ws: &TempWorkspace,
    run: &AgentRun,
    step_timeout: Duration,
    interrupt_grace: Duration,
) -> (
    Arc<PtyManager>,
    Arc<ProcessSupervisor>,
    Arc<Mutex<ExecutionContextRegistry>>,
    String,
) {
    let pty = Arc::new(PtyManager::new());
    let supervisor = Arc::new(ProcessSupervisor::with_timeouts(
        step_timeout,
        interrupt_grace,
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

async fn send_and_wait_for_marker(
    pty: &PtyManager,
    session_id: &str,
    command: &str,
    marker: &str,
    timeout: Duration,
) {
    let mut rx = pty.subscribe_output(session_id).await.unwrap();
    pty.write(session_id, command).await.unwrap();
    let mut acc = String::new();
    let deadline = tokio::time::Instant::now() + timeout;
    loop {
        match tokio::time::timeout_at(deadline, rx.recv()).await {
            Ok(Some(chunk)) => {
                acc.push_str(&chunk);
                if acc.contains(marker) {
                    return;
                }
            }
            Ok(None) => panic!(
                "PTY stream closed before marker '{}' appeared; got: {}",
                marker, acc
            ),
            Err(_) => panic!("timed out waiting for marker '{}'; got: {}", marker, acc),
        }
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

async fn do_handoff(
    contexts: &Mutex<ExecutionContextRegistry>,
    run: &AgentRun,
    pty: &PtyManager,
    now_ms: i64,
) -> HandoffOutcome {
    let mut snapshot = contexts.lock().clone();
    let outcome = handoff_wired_run(run, &mut snapshot, pty, now_ms)
        .await
        .unwrap();
    *contexts.lock() = snapshot;
    outcome
}

/// Scenario 1: 正常実行 (`AgentSafe` plan -> `Completed`, step states recorded, lock released, handoff ready).
#[tokio::test]
async fn runtime_1_normal_execution_agent_safe_completes_and_hands_off() {
    let ws = TempWorkspace::new("normal");
    let init_run = AgentRun::new_default("run-710-normal", "init").unwrap();
    let (pty, supervisor, contexts, sid) = setup_bash(
        &ws,
        &init_run,
        Duration::from_secs(10),
        Duration::from_secs(3),
    )
    .await;
    let mut run = AgentRun::new_default("run-710-normal", &sid).unwrap();
    let mut plan_manager = ManagedTaskPlan::new();
    let mut approval_gate = ApprovalGate::new();
    let registry = tokio::sync::Mutex::new(ApprovalRegistry::new());
    let store = HistoryStore::open_in_memory().unwrap();
    let norm_ctx = AgentNormalizationContext::from_workspace_path_opt(Some(ws.path()), true);

    let plan = make_plan(vec![
        safe_exec_step(1, "pwd", ws.path()),
        safe_exec_step(2, "ls", ws.path()),
    ]);
    let input = make_delegation_input(&run, &sid, &ws, plan);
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
        &ScriptedDriver,
        &DelegationConfig::default(),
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
    assert_eq!(
        outcome.terminal_reason,
        Some(RunTransitionReason::NormalCompletion)
    );
    assert!(!outcome.had_execution_deferred);
    assert!(outcome.lock_released);
    assert_eq!(outcome.executed_results.len(), 2);
    assert_eq!(run.step_states().get(&1), Some(&CommandState::Completed));
    assert_eq!(run.step_states().get(&2), Some(&CommandState::Completed));
    assert!(outcome.executed_results[0]
        .1
        .output_masked
        .contains(&ws.path_str()));
    assert_eq!(pty.session_lock_holder(&sid).await.unwrap(), None);

    let handoff = do_handoff(&contexts, &run, &pty, 300).await;
    assert!(matches!(handoff, HandoffOutcome::ReadyForUser { .. }));

    let _ = pty.close(&sid).await;
}

/// Scenario 2: 承認待ち (`AwaitingApproval` stops with `awaiting_approval` audit -> approve ->
/// `Completed`, `executed == true`, appended `aud_exec_*` audit entry with `exit_code == Some(0)`).
#[tokio::test]
async fn runtime_2_approval_wait_resume_records_executed_and_audit_exit_code() {
    let ws = TempWorkspace::new("approval_ok");
    let init_run = AgentRun::new_default("run-710-apr", "init").unwrap();
    let (pty, supervisor, contexts, sid) = setup_bash(
        &ws,
        &init_run,
        Duration::from_secs(10),
        Duration::from_secs(3),
    )
    .await;
    let mut run = AgentRun::new_default("run-710-apr", &sid).unwrap();
    let mut plan_manager = ManagedTaskPlan::new();
    let mut approval_gate = ApprovalGate::new();
    let registry = tokio::sync::Mutex::new(ApprovalRegistry::new());
    let store = HistoryStore::open_in_memory().unwrap();
    let norm_ctx = AgentNormalizationContext::from_workspace_path_opt(Some(ws.path()), true);

    let cmd = "printf APPROVED_710_OK";
    let plan = make_plan(vec![
        safe_exec_step(1, "pwd", ws.path()),
        review_exec_step(2, cmd, ws.path()),
    ]);
    let input = make_delegation_input(&run, &sid, &ws, plan);
    let specs = vec![approval_spec(2, "apr-710-ok", &ws, cmd)];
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
        &ScriptedDriver,
        &DelegationConfig::default(),
        input.clone(),
        specs,
        &mut handles,
        200,
    )
    .await
    .unwrap();
    assert!(matches!(start, RunStartOutcome::AwaitingApproval { .. }));
    assert_eq!(run.state(), AgentRunState::AwaitingApproval);
    assert!(
        !handles
            .registry
            .lock()
            .await
            .get("apr-710-ok")
            .unwrap()
            .executed
    );

    let audit_before = store
        .query_audit_entries(Some("run-710-apr"), Some(50))
        .unwrap();
    assert!(
        audit_before
            .iter()
            .any(|e| e.approval_status == "awaiting_approval" && e.step_index == 2),
        "expected awaiting_approval audit entry, got {:?}",
        audit_before
    );

    // Approve -> still unexecuted until resume runs the step.
    handles
        .registry
        .lock()
        .await
        .approve_single_step_display_with_audit("apr-710-ok", 250, None, &norm_ctx, Some(&store))
        .unwrap();
    assert!(
        !handles
            .registry
            .lock()
            .await
            .get("apr-710-ok")
            .unwrap()
            .executed
    );

    let outcome = resume_wired_run_after_approvals(
        &mut run,
        &sid,
        &ScriptedDriver,
        &DelegationConfig::default(),
        input,
        &mut handles,
        300,
    )
    .await
    .unwrap();
    assert_eq!(outcome.final_state, AgentRunState::Completed);
    assert!(outcome.lock_released);
    assert_eq!(outcome.executed_results.len(), 2);
    assert!(outcome.executed_results[1]
        .1
        .output_masked
        .contains("APPROVED_710_OK"));

    let req_guard = registry.lock().await;
    let req = req_guard.get("apr-710-ok").unwrap();
    assert_eq!(req.state, ApprovalState::Consumed);
    assert!(req.executed);
    assert!(req.to_display_info().was_executed);

    // Audit log is append-only: awaiting_approval + approved(consume) + aud_exec_*(exit_code=0).
    let audit_after = store
        .query_audit_entries(Some("run-710-apr"), Some(50))
        .unwrap();
    assert!(audit_after
        .iter()
        .any(|e| e.approval_status == "awaiting_approval" && e.step_index == 2));
    let exec_entry = audit_after
        .iter()
        .find(|e| e.id.starts_with("aud_exec_"))
        .expect("expected appended aud_exec_* audit entry");
    assert_eq!(exec_entry.step_index, 2);
    assert_eq!(exec_entry.approval_status, "approved");
    assert_eq!(exec_entry.exit_code, Some(0));
    assert!(exec_entry.policy_reason.contains("Completed"));
    assert!(exec_entry.policy_reason.contains("Osc"));

    let handoff = do_handoff(&contexts, &run, &pty, 400).await;
    assert!(matches!(handoff, HandoffOutcome::ReadyForUser { .. }));

    let _ = pty.close(&sid).await;
}

/// Scenario 2b: Approved step with non-zero exit code records `executed == true`,
/// `exit_code == Some(non-zero)`, and `Failed` label in append-only audit log.
#[tokio::test]
async fn runtime_2b_approved_nonzero_exit_records_failed_audit_and_executed() {
    let ws = TempWorkspace::new("approval_nonzero");
    let init_run = AgentRun::new_default("run-710-apr-nz", "init").unwrap();
    let (pty, supervisor, contexts, sid) = setup_bash(
        &ws,
        &init_run,
        Duration::from_secs(10),
        Duration::from_secs(3),
    )
    .await;
    let mut run = AgentRun::new_default("run-710-apr-nz", &sid).unwrap();
    let mut plan_manager = ManagedTaskPlan::new();
    let mut approval_gate = ApprovalGate::new();
    let registry = tokio::sync::Mutex::new(ApprovalRegistry::new());
    let store = HistoryStore::open_in_memory().unwrap();
    let norm_ctx = AgentNormalizationContext::from_workspace_path_opt(Some(ws.path()), true);

    let cmd = "test -f nonexistent_file_710";
    let plan = make_plan(vec![review_exec_step(1, cmd, ws.path())]);
    let input = make_delegation_input(&run, &sid, &ws, plan);
    let specs = vec![approval_spec(1, "apr-710-nz", &ws, cmd)];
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
        &ScriptedDriver,
        &DelegationConfig::default(),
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
        .approve_single_step_display_with_audit("apr-710-nz", 250, None, &norm_ctx, Some(&store))
        .unwrap();

    let outcome = resume_wired_run_after_approvals(
        &mut run,
        &sid,
        &ScriptedDriver,
        &DelegationConfig::default(),
        input,
        &mut handles,
        300,
    )
    .await
    .unwrap();
    assert_eq!(outcome.final_state, AgentRunState::Failed);
    assert!(outcome.lock_released);
    assert_eq!(outcome.executed_results[0].1.status, CommandState::Failed);
    let exit_code = outcome.executed_results[0].1.exit_code.unwrap();
    assert_ne!(exit_code, 0);

    {
        let req_guard = registry.lock().await;
        let req = req_guard.get("apr-710-nz").unwrap();
        assert_eq!(req.state, ApprovalState::Consumed);
        assert!(req.executed);
    }

    let entries = store
        .query_audit_entries(Some("run-710-apr-nz"), Some(50))
        .unwrap();
    let exec_entry = entries
        .iter()
        .find(|e| e.id.starts_with("aud_exec_"))
        .expect("expected aud_exec_* row for failed approved step");
    assert_eq!(exec_entry.approval_status, "approved");
    assert_eq!(exec_entry.exit_code, Some(exit_code));
    assert!(exec_entry.policy_reason.contains("Failed"));

    // Duplicate recording must be rejected.
    let dup_err = registry
        .lock()
        .await
        .record_approved_execution_result_with_audit(
            "apr-710-nz",
            "run-710-apr-nz",
            1,
            CommandState::Failed,
            Some(exit_code),
            MeasurementProvenance::Osc,
            350,
            Some(&store),
        )
        .unwrap_err();
    assert!(matches!(
        dup_err,
        ApprovalModelError::InvalidStateTransition { .. }
    ));

    let _ = pty.close(&sid).await;
}

/// Scenario 2c: Two-phase consistency for `record_approved_execution_result_with_audit`
/// (DB failure must leave `executed == false`, and non-Consumed state is rejected).
#[test]
fn runtime_2c_execution_result_audit_failure_keeps_executed_false() {
    let ws = TempWorkspace::new("audit_fail_2p");
    let mut registry = ApprovalRegistry::new();
    let store = HistoryStore::open_in_memory().unwrap();
    let norm_ctx = AgentNormalizationContext::from_workspace_path_opt(Some(ws.path()), true);

    let cmd = "printf TWO_PHASE_710";
    registry
        .submit_step_command_with_audit(
            ApprovalRequestParams {
                approval_id: "apr-710-2p".to_string(),
                run_id: "run-710-2p".to_string(),
                step_index: 1,
                session_id: "sess-710-2p".to_string(),
                pane_id: None,
                workspace_root: Some(ws.path_str()),
                cwd: ws.path_str(),
                raw_command: cmd.to_string(),
                created_at_ms: 200,
                timeout_ms: Some(60_000),
            },
            &norm_ctx,
            Some(&store),
        )
        .unwrap();
    // Pending cannot record execution outcome.
    assert!(matches!(
        registry.record_approved_execution_result_with_audit(
            "apr-710-2p",
            "run-710-2p",
            1,
            CommandState::Completed,
            Some(0),
            MeasurementProvenance::Osc,
            210,
            Some(&store),
        ),
        Err(ApprovalModelError::InvalidStateTransition { .. })
    ));

    registry
        .approve_single_step_display_with_audit("apr-710-2p", 220, None, &norm_ctx, Some(&store))
        .unwrap();
    registry
        .consume_issued_ticket_for_phase7_with_audit(
            "apr-710-2p",
            "run-710-2p",
            1,
            cmd,
            230,
            &norm_ctx,
            Some(&store),
        )
        .unwrap();

    // Inject DB failure -> must error and keep executed == false.
    store.debug_set_fail_audit_inserts(true);
    let err = registry
        .record_approved_execution_result_with_audit(
            "apr-710-2p",
            "run-710-2p",
            1,
            CommandState::Completed,
            Some(0),
            MeasurementProvenance::Osc,
            240,
            Some(&store),
        )
        .unwrap_err();
    assert!(matches!(
        err,
        ApprovalModelError::AuditLogWriteFailed { .. }
    ));
    assert!(!registry.get("apr-710-2p").unwrap().executed);

    // Clear fault -> recording succeeds and sets executed == true.
    store.debug_set_fail_audit_inserts(false);
    registry
        .record_approved_execution_result_with_audit(
            "apr-710-2p",
            "run-710-2p",
            1,
            CommandState::Completed,
            Some(0),
            MeasurementProvenance::Osc,
            250,
            Some(&store),
        )
        .unwrap();
    assert!(registry.get("apr-710-2p").unwrap().executed);
}

/// Scenario 3: 拒否 (`deny` prevents any command execution, run ends `Cancelled(ApprovalDenied)`).
#[tokio::test]
async fn runtime_3_denial_cancels_without_executing_and_keeps_executed_false() {
    let ws = TempWorkspace::new("deny");
    let init_run = AgentRun::new_default("run-710-deny", "init").unwrap();
    let (pty, supervisor, contexts, sid) = setup_bash(
        &ws,
        &init_run,
        Duration::from_secs(10),
        Duration::from_secs(3),
    )
    .await;
    let mut run = AgentRun::new_default("run-710-deny", &sid).unwrap();
    let mut plan_manager = ManagedTaskPlan::new();
    let mut approval_gate = ApprovalGate::new();
    let registry = tokio::sync::Mutex::new(ApprovalRegistry::new());
    let store = HistoryStore::open_in_memory().unwrap();
    let norm_ctx = AgentNormalizationContext::from_workspace_path_opt(Some(ws.path()), true);

    let cmd = "printf MUST_NOT_RUN_710";
    let plan = make_plan(vec![
        safe_exec_step(1, "pwd", ws.path()),
        review_exec_step(2, cmd, ws.path()),
    ]);
    let input = make_delegation_input(&run, &sid, &ws, plan);
    let specs = vec![approval_spec(2, "apr-710-deny", &ws, cmd)];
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
        &ScriptedDriver,
        &DelegationConfig::default(),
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
        .deny_single_step("apr-710-deny", 250, Some("rejected by user".to_string()))
        .unwrap();

    let outcome = resume_wired_run_after_approvals(
        &mut run,
        &sid,
        &ScriptedDriver,
        &DelegationConfig::default(),
        input,
        &mut handles,
        300,
    )
    .await
    .unwrap();
    assert_eq!(outcome.final_state, AgentRunState::Cancelled);
    assert_eq!(
        outcome.terminal_reason,
        Some(RunTransitionReason::ApprovalDenied {
            approval_id: Some("apr-710-deny".to_string()),
            step_index: 2,
        })
    );
    assert_eq!(outcome.executed_results.len(), 1);
    assert_eq!(outcome.executed_results[0].0, 2);
    assert_eq!(outcome.executed_results[0].1.status, CommandState::Unknown);
    assert_eq!(
        outcome.executed_results[0].1.termination_reason,
        Some(crate::execution_types::TerminationReason::ApprovalDenied)
    );
    assert_eq!(outcome.executed_results[0].1.exit_code, None);
    assert_eq!(outcome.executed_results[0].1.started_at_ms, None);
    assert_eq!(outcome.executed_results[0].1.finished_at_ms, None);
    assert_eq!(outcome.executed_results[0].1.duration_ms, None);
    assert_eq!(outcome.executed_results[0].1.output_masked, "");
    assert!(outcome.lock_released);
    assert!(!registry.lock().await.get("apr-710-deny").unwrap().executed);

    let entries = store
        .query_audit_entries(Some("run-710-deny"), Some(50))
        .unwrap();
    assert!(entries.iter().all(|e| !e.id.starts_with("aud_exec_")));

    let _ = pty.close(&sid).await;
}

/// Scenario 4: 異常終了 (shell exits mid-step during wired run -> step `Interrupted` with `OsExit`,
/// run `Failed(ShellExitedUnexpectedly)`, trailing step skipped, handoff returns `ShellExited`).
#[tokio::test]
async fn runtime_4_abnormal_shell_exit_stops_wired_run_and_handoff_reports_shell_exited() {
    let ws = TempWorkspace::new("shell_exit");
    let init_run = AgentRun::new_default("run-710-exit", "init").unwrap();
    let (pty, supervisor, contexts, sid) = setup_bash(
        &ws,
        &init_run,
        Duration::from_secs(10),
        Duration::from_secs(3),
    )
    .await;
    let mut run = AgentRun::new_default("run-710-exit", &sid).unwrap();
    let mut plan_manager = ManagedTaskPlan::new();
    let mut approval_gate = ApprovalGate::new();
    let registry = tokio::sync::Mutex::new(ApprovalRegistry::new());
    let store = HistoryStore::open_in_memory().unwrap();
    let norm_ctx = AgentNormalizationContext::from_workspace_path_opt(Some(ws.path()), true);

    let cmd = "sleep 10";
    let plan = make_plan(vec![
        review_exec_step(1, cmd, ws.path()),
        safe_exec_step(2, "pwd", ws.path()),
    ]);
    let input = make_delegation_input(&run, &sid, &ws, plan);
    let specs = vec![approval_spec(1, "apr-710-exit", &ws, cmd)];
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
        &ScriptedDriver,
        &DelegationConfig::default(),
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
        .approve_single_step_display_with_audit("apr-710-exit", 250, None, &norm_ctx, Some(&store))
        .unwrap();

    // Subscribe BEFORE resuming so OSC 133;C cannot be missed due to task scheduling.
    let rx_killer = pty.subscribe_output(&sid).await.unwrap();
    let pty_killer = Arc::clone(&pty);
    let sid_killer = sid.clone();
    let killer = tokio::spawn(async move {
        assert!(
            wait_for_osc133_c(rx_killer, Duration::from_secs(5)).await,
            "expected OSC 133;C before closing shell"
        );
        let _ = pty_killer.close(&sid_killer).await;
    });

    let outcome = resume_wired_run_after_approvals(
        &mut run,
        &sid,
        &ScriptedDriver,
        &DelegationConfig::default(),
        input,
        &mut handles,
        300,
    )
    .await
    .unwrap();
    killer.await.unwrap();

    assert_eq!(outcome.final_state, AgentRunState::Failed);
    assert!(matches!(
        outcome.terminal_reason,
        Some(RunTransitionReason::ShellExitedUnexpectedly {
            active_step_index: Some(1),
            step_state: Some(CommandState::Interrupted),
            ..
        })
    ));
    assert_eq!(run.step_states().get(&1), Some(&CommandState::Interrupted));
    assert_eq!(run.step_states().get(&2), None);
    assert_eq!(outcome.executed_results.len(), 1);
    assert_eq!(
        outcome.executed_results[0].1.provenance,
        MeasurementProvenance::OsExit
    );

    let handoff = do_handoff(&contexts, &run, &pty, 400).await;
    assert!(matches!(handoff, HandoffOutcome::ShellExited { .. }));
}

/// Scenario 5: キャンセル (Step 7.7 `cancel_wired_run` interrupts active step, sets
/// `Cancelled(UserCancelled)`, skips trailing step, releases lock, keeps shell alive).
#[tokio::test]
async fn runtime_5_cancellation_interrupts_active_step_skips_trailing_and_survives() {
    let ws = TempWorkspace::new("cancel");
    let init_run = AgentRun::new_default("run-710-cancel", "init").unwrap();
    let (pty, supervisor, contexts, sid) = setup_bash(
        &ws,
        &init_run,
        Duration::from_secs(10),
        Duration::from_secs(3),
    )
    .await;
    let mut run = AgentRun::new_default("run-710-cancel", &sid).unwrap();
    let mut plan_manager = ManagedTaskPlan::new();

    run.transition(
        AgentRunState::Planning,
        RunTransitionReason::PlanningStarted,
        10,
    )
    .unwrap();
    let plan = make_plan(vec![
        review_exec_step(1, "sleep 10", ws.path()),
        safe_exec_step(2, "pwd", ws.path()),
    ]);
    plan_manager.adopt_plan(&run, plan).unwrap();
    run.transition(
        AgentRunState::AwaitingApproval,
        RunTransitionReason::AwaitingApproval {
            step_indices: vec![1],
        },
        20,
    )
    .unwrap();
    run.transition(
        AgentRunState::Running,
        RunTransitionReason::ApprovalsSatisfied {
            approval_ids: vec!["apr-710-cancel".to_string()],
        },
        30,
    )
    .unwrap();
    contexts
        .lock()
        .verify_execution_target(run.run_id(), &sid)
        .unwrap();
    pty.lock_session_for_run(&sid, run.run_id()).await.unwrap();

    let rx_cancel = pty.subscribe_output(&sid).await.unwrap();
    let pty_bg = Arc::clone(&pty);
    let sup_bg = Arc::clone(&supervisor);
    let sid_bg = sid.clone();
    let rid_bg = run.run_id().to_string();
    let task = tokio::spawn(async move {
        sup_bg
            .execute_in_session(
                &pty_bg,
                &sid_bg,
                &rid_bg,
                "req-710-cancel",
                "sleep 10",
                None,
            )
            .await
    });
    assert!(
        wait_for_osc133_c(rx_cancel, Duration::from_secs(5)).await,
        "expected OSC 133;C before issuing cancel"
    );
    // Bash emits OSC 133;C from PS0 before completing fork/tcsetpgrp for `sleep 10`.
    // Wait briefly so Ctrl+C is delivered to `sleep 10` rather than racing bash's setup.
    tokio::time::sleep(Duration::from_millis(50)).await;

    let cancel_outcome = {
        let ctx_snapshot = contexts.lock().clone();
        cancel_wired_run(&mut run, Some(1), &supervisor, &ctx_snapshot, &pty, 300)
            .await
            .unwrap()
    };
    assert!(cancel_outcome.interrupt_sent);
    assert!(cancel_outcome.lock_released);
    assert_eq!(run.step_states().get(&1), Some(&CommandState::Interrupted));
    assert_eq!(run.step_states().get(&2), None);
    assert_eq!(run.state(), AgentRunState::Cancelled);
    assert_eq!(
        run.terminal_reason(),
        Some(&RunTransitionReason::UserCancelled)
    );

    let res = tokio::time::timeout(Duration::from_secs(5), task)
        .await
        .unwrap()
        .unwrap()
        .unwrap();
    assert_eq!(res.status, CommandState::Interrupted);
    assert_eq!(res.exit_code, Some(130));
    assert_eq!(pty.session_lock_holder(&sid).await.unwrap(), None);

    let handoff = do_handoff(&contexts, &run, &pty, 400).await;
    assert!(matches!(handoff, HandoffOutcome::ReadyForUser { .. }));

    let _ = pty.close(&sid).await;
}

/// Scenario 6: タイムアウト (short timeout injected via existing `ProcessSupervisor::with_timeouts`
/// seam; product default 120s unchanged). Interrupts `sleep 10`, skips trailing step, unlocks,
/// records `executed == true` and `exit_code == Some(130)` in audit, and shell survives handoff.
#[tokio::test]
async fn runtime_6_timeout_interrupts_wired_step_and_shell_survives() {
    let ws = TempWorkspace::new("timeout");
    let init_run = AgentRun::new_default("run-710-to", "init").unwrap();
    let (pty, supervisor, contexts, sid) = setup_bash(
        &ws,
        &init_run,
        Duration::from_millis(600),
        Duration::from_secs(3),
    )
    .await;
    let mut run = AgentRun::new_default("run-710-to", &sid).unwrap();
    let mut plan_manager = ManagedTaskPlan::new();
    let mut approval_gate = ApprovalGate::new();
    let registry = tokio::sync::Mutex::new(ApprovalRegistry::new());
    let store = HistoryStore::open_in_memory().unwrap();
    let norm_ctx = AgentNormalizationContext::from_workspace_path_opt(Some(ws.path()), true);

    let cmd = "sleep 10";
    let plan = make_plan(vec![
        review_exec_step(1, cmd, ws.path()),
        safe_exec_step(2, "pwd", ws.path()),
    ]);
    let input = make_delegation_input(&run, &sid, &ws, plan);
    let specs = vec![approval_spec(1, "apr-710-to", &ws, cmd)];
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
        &ScriptedDriver,
        &DelegationConfig::default(),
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
        .approve_single_step_display_with_audit("apr-710-to", 250, None, &norm_ctx, Some(&store))
        .unwrap();

    let outcome = resume_wired_run_after_approvals(
        &mut run,
        &sid,
        &ScriptedDriver,
        &DelegationConfig::default(),
        input,
        &mut handles,
        300,
    )
    .await
    .unwrap();

    assert_eq!(outcome.final_state, AgentRunState::Failed);
    assert!(outcome.lock_released);
    assert_eq!(outcome.executed_results.len(), 1);
    assert_eq!(
        outcome.executed_results[0].1.status,
        CommandState::Interrupted
    );
    assert_eq!(outcome.executed_results[0].1.exit_code, Some(130));
    assert_eq!(run.step_states().get(&1), Some(&CommandState::Interrupted));
    assert_eq!(run.step_states().get(&2), None);

    let req_guard = registry.lock().await;
    let req = req_guard.get("apr-710-to").unwrap();
    assert!(req.executed);
    let entries = store
        .query_audit_entries(Some("run-710-to"), Some(50))
        .unwrap();
    let exec_entry = entries
        .iter()
        .find(|e| e.id.starts_with("aud_exec_"))
        .expect("expected aud_exec_* row after timeout interrupt");
    assert_eq!(exec_entry.exit_code, Some(130));
    assert!(exec_entry.policy_reason.contains("Interrupted"));

    // Shell survives and accepts normal user commands after handoff.
    let handoff = do_handoff(&contexts, &run, &pty, 400).await;
    assert!(matches!(handoff, HandoffOutcome::ReadyForUser { .. }));
    send_and_wait_for_marker(
        &pty,
        &sid,
        "echo SURVIVED_TIMEOUT_710\n",
        "SURVIVED_TIMEOUT_710",
        Duration::from_secs(3),
    )
    .await;

    let _ = pty.close(&sid).await;
}

/// Scenario 7: 手動入力拒否 (locked during active wired step: normal text, paste, and mixed
/// `\x03` are rejected; pure `"\x03"` passes and interrupts cleanly; normal user input recovers
/// after lock release / handoff).
#[tokio::test]
async fn runtime_7_manual_input_rejected_except_etx_and_restored_after_handoff() {
    let ws = TempWorkspace::new("manual_lock");
    let init_run = AgentRun::new_default("run-710-lock", "init").unwrap();
    let (pty, supervisor, contexts, sid) = setup_bash(
        &ws,
        &init_run,
        Duration::from_secs(10),
        Duration::from_secs(3),
    )
    .await;
    let mut run = AgentRun::new_default("run-710-lock", &sid).unwrap();
    let mut plan_manager = ManagedTaskPlan::new();
    let mut approval_gate = ApprovalGate::new();
    let registry = tokio::sync::Mutex::new(ApprovalRegistry::new());
    let store = HistoryStore::open_in_memory().unwrap();
    let norm_ctx = AgentNormalizationContext::from_workspace_path_opt(Some(ws.path()), true);

    let cmd = "sleep 10";
    let plan = make_plan(vec![
        review_exec_step(1, cmd, ws.path()),
        safe_exec_step(2, "pwd", ws.path()),
    ]);
    let input = make_delegation_input(&run, &sid, &ws, plan);
    let specs = vec![approval_spec(1, "apr-710-lock", &ws, cmd)];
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
        &ScriptedDriver,
        &DelegationConfig::default(),
        input.clone(),
        specs,
        &mut handles,
        200,
    )
    .await
    .unwrap();
    assert_eq!(
        pty.session_lock_holder(&sid).await.unwrap().as_deref(),
        Some("run-710-lock")
    );
    // Also locked during AwaitingApproval.
    assert!(matches!(
        pty.write(&sid, "echo BLOCKED_IN_WAIT\n").await,
        Err(ref e) if e.contains(&SessionLockError::LockedByRun {
            session_id: sid.clone(),
            holder_run_id: "run-710-lock".to_string(),
        }.to_string())
    ));

    handles
        .registry
        .lock()
        .await
        .approve_single_step_display_with_audit("apr-710-lock", 250, None, &norm_ctx, Some(&store))
        .unwrap();

    // Subscribe BEFORE resuming so OSC 133;C cannot be missed due to task scheduling.
    let rx_user = pty.subscribe_output(&sid).await.unwrap();
    let pty_user = Arc::clone(&pty);
    let sid_user = sid.clone();
    let user_probe = tokio::spawn(async move {
        assert!(
            wait_for_osc133_c(rx_user, Duration::from_secs(5)).await,
            "expected OSC 133;C before probing manual input lock"
        );
        // Bash emits OSC 133;C from PS0 before completing fork/tcsetpgrp for `sleep 10`.
        tokio::time::sleep(Duration::from_millis(50)).await;
        let err_char = pty_user.write(&sid_user, "a").await;
        let err_paste = pty_user.write(&sid_user, "echo pasted\n").await;
        let err_mixed = pty_user.write(&sid_user, "x\x03").await;
        let ok_etx = pty_user.write(&sid_user, "\x03").await;
        (err_char, err_paste, err_mixed, ok_etx)
    });

    let outcome = tokio::time::timeout(
        Duration::from_secs(5),
        resume_wired_run_after_approvals(
            &mut run,
            &sid,
            &ScriptedDriver,
            &DelegationConfig::default(),
            input,
            &mut handles,
            300,
        ),
    )
    .await
    .expect("user ETX must interrupt immediately without waiting for the 10s step timeout")
    .unwrap();
    let (err_char, err_paste, err_mixed, ok_etx) = user_probe.await.unwrap();
    assert!(err_char.is_err());
    assert!(err_paste.is_err());
    assert!(err_mixed.is_err());
    assert!(ok_etx.is_ok());

    assert_eq!(outcome.final_state, AgentRunState::Failed);
    assert!(outcome.lock_released);
    assert_eq!(
        outcome.executed_results[0].1.status,
        CommandState::Interrupted
    );
    assert_eq!(outcome.executed_results[0].1.exit_code, Some(130));
    assert_eq!(run.step_states().get(&2), None);

    // After handoff, normal user input works again.
    let handoff = do_handoff(&contexts, &run, &pty, 400).await;
    assert!(matches!(handoff, HandoffOutcome::ReadyForUser { .. }));
    send_and_wait_for_marker(
        &pty,
        &sid,
        "echo RECOVERED_INPUT_710\n",
        "RECOVERED_INPUT_710",
        Duration::from_secs(3),
    )
    .await;

    let _ = pty.close(&sid).await;
}
