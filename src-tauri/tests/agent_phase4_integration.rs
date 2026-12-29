//! Phase 4 Step 4.9 End-to-End Integration Tests
//!
//! Verifies the full Phase 4 pipeline across public crate boundaries:
//! Request Analysis (4.1) -> Task Planner (4.2) -> Delegation (4.6)
//!   -> Investigation (4.3) / Analysis (4.4) / Review (4.5) / AgentSafe Execution boundary
//!   -> Result Aggregation (4.7) & Permission Boundaries (4.8)
//!
//! Safety constraints:
//! - Uses only deterministic mock `AiBackend` and mock `AgentSafeCommandExecutor`.
//! - Never executes real OS commands (`AgentSafe` or otherwise).
//! - Stops cleanly on `AgentReview`, `AgentBlock`, step limit, timeout, replan limit, and malformed output.

use futures_util::future::BoxFuture;
use futures_util::stream;
use parking_lot::Mutex;
use std::collections::VecDeque;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;
use waddle_lib::agent::{
    aggregate_delegation_result, analyze_request, create_task_plan, run_delegation,
    AgentModelRouting, AgentSafeCommand, AgentSafeCommandExecutor, AggregatedExecutionStatus,
    AggregatedOutcomeStatus, AiBackendDelegationDriver, DelegationConfig, DelegationInput,
    PlanStatus, PlanStepStatus, PlanStopReason, RequestAnalysisInput, RequestIntent,
    SubagentStatus, TaskPlannerInput, DEFAULT_STEP_TIMEOUT_SECS, UNTRUSTED_TRUST_LEVEL,
};
use waddle_lib::ai_backend::types::ApiAuth;
use waddle_lib::ai_backend::{
    AiBackend, AiBackendError, AiResult, AuthStatus, BackendCapabilities, BackendKind,
    CapabilityRegistry, CapabilitySupport, ChatCompletionRequest, ChatCompletionResponse,
    ChatMessage, ChatStream, ConnectionState, ConnectionStatus, ContextInfoSource, FinishReason,
    LocalAiEndpoint, ModelContextInfo, ModelInfo, TokenUsage,
};
use waddle_lib::execution_types::{CommandResult, CommandState, MeasurementProvenance, TrustLevel};

struct MockE2eBackend {
    caps: BackendCapabilities,
    responses: Mutex<VecDeque<AiResult<String>>>,
    captured_requests: Mutex<Vec<ChatCompletionRequest>>,
    chat_delay: Duration,
    endpoint: LocalAiEndpoint,
}

impl MockE2eBackend {
    fn new(responses: Vec<AiResult<String>>) -> Self {
        Self {
            caps: BackendCapabilities {
                chat_completion: CapabilitySupport::Supported,
                streaming: CapabilitySupport::Supported,
                model_listing: CapabilitySupport::Supported,
                tool_calling: CapabilitySupport::Supported,
                structured_output: CapabilitySupport::Supported,
                model_context_info: CapabilitySupport::Supported,
                api_authentication: CapabilitySupport::Supported,
                connection_status: CapabilitySupport::Supported,
            },
            responses: Mutex::new(responses.into()),
            captured_requests: Mutex::new(Vec::new()),
            chat_delay: Duration::ZERO,
            endpoint: LocalAiEndpoint::default_ollama(),
        }
    }

    fn with_delay(mut self, delay: Duration) -> Self {
        self.chat_delay = delay;
        self
    }

    fn call_count(&self) -> usize {
        self.captured_requests.lock().len()
    }
}

impl AiBackend for MockE2eBackend {
    fn kind(&self) -> BackendKind {
        BackendKind::Ollama
    }

    fn endpoint(&self) -> &LocalAiEndpoint {
        &self.endpoint
    }

    fn auth_status(&self) -> AuthStatus {
        ApiAuth::None.to_status()
    }

    fn capabilities(&self, _model: Option<&str>) -> BackendCapabilities {
        self.caps.clone()
    }

    fn check_connection(&self) -> BoxFuture<'_, AiResult<ConnectionStatus>> {
        Box::pin(async move {
            Ok(ConnectionStatus {
                backend: BackendKind::Ollama,
                endpoint: self.endpoint.clone(),
                state: ConnectionState::Connected,
                latency_ms: Some(1),
                server_version: Some("mock-e2e".to_string()),
                available_models_count: Some(1),
                error: None,
            })
        })
    }

    fn list_models(&self) -> BoxFuture<'_, AiResult<Vec<ModelInfo>>> {
        Box::pin(async { Ok(Vec::new()) })
    }

    fn model_context_info<'a>(
        &'a self,
        model: &'a str,
    ) -> BoxFuture<'a, AiResult<ModelContextInfo>> {
        Box::pin(async move {
            Ok(ModelContextInfo {
                model: model.to_string(),
                context_length: Some(16384),
                max_output_tokens: Some(2048),
                source: ContextInfoSource::BackendApi,
            })
        })
    }

    fn chat_completion(
        &self,
        request: ChatCompletionRequest,
    ) -> BoxFuture<'_, AiResult<ChatCompletionResponse>> {
        Box::pin(async move {
            let model_name = request.model.clone();
            self.captured_requests.lock().push(request);
            if !self.chat_delay.is_zero() {
                tokio::time::sleep(self.chat_delay).await;
            }
            let content = self
                .responses
                .lock()
                .pop_front()
                .expect("MockE2eBackend ran out of queued responses")?;
            Ok(ChatCompletionResponse {
                id: Some("mock-resp-e2e".to_string()),
                model: model_name,
                message: ChatMessage::assistant(content),
                reasoning_content: None,
                finish_reason: FinishReason::Stop,
                usage: Some(TokenUsage {
                    prompt_tokens: 120,
                    completion_tokens: 80,
                    total_tokens: 200,
                }),
            })
        })
    }

    fn stream_chat(&self, request: ChatCompletionRequest) -> BoxFuture<'_, AiResult<ChatStream>> {
        Box::pin(async move { Ok(ChatStream::new(request.model, Box::pin(stream::empty()))) })
    }
}

struct MockE2eSafeExecutor {
    output_text: String,
    executed_commands: Mutex<Vec<String>>,
    seq: AtomicUsize,
}

impl MockE2eSafeExecutor {
    fn new(output_text: impl Into<String>) -> Self {
        Self {
            output_text: output_text.into(),
            executed_commands: Mutex::new(Vec::new()),
            seq: AtomicUsize::new(0),
        }
    }

    fn executed(&self) -> Vec<String> {
        self.executed_commands.lock().clone()
    }
}

impl AgentSafeCommandExecutor for MockE2eSafeExecutor {
    fn execute_agent_safe<'a>(
        &'a self,
        command: &'a AgentSafeCommand,
        _session_id: &'a str,
        run_id: &'a str,
        step_index: u32,
        _cwd: Option<&'a str>,
    ) -> BoxFuture<'a, Result<CommandResult, String>> {
        Box::pin(async move {
            let n = self.seq.fetch_add(1, Ordering::Relaxed) + 1;
            self.executed_commands
                .lock()
                .push(command.as_str().to_string());
            Ok(CommandResult {
                request_id: format!("mock-cmd-{run_id}-s{step_index}-{n}"),
                status: CommandState::Completed,
                exit_code: Some(0),
                trust: TrustLevel::Confirmed,
                provenance: MeasurementProvenance::Osc,
                output_masked: format!(
                    "[mock output #{n} for {}]\n{}",
                    command.as_str(),
                    self.output_text
                ),
                output_truncated: false,
                duration_ms: Some(5),
                started_at_ms: None,
                finished_at_ms: None,
                termination_reason: None,
            })
        })
    }
}

struct ForbiddenSafeExecutor;

impl AgentSafeCommandExecutor for ForbiddenSafeExecutor {
    fn execute_agent_safe<'a>(
        &'a self,
        command: &'a AgentSafeCommand,
        _session_id: &'a str,
        _run_id: &'a str,
        _step_index: u32,
        _cwd: Option<&'a str>,
    ) -> BoxFuture<'a, Result<CommandResult, String>> {
        panic!(
            "ForbiddenSafeExecutor must never be invoked, got '{}'",
            command.as_str()
        );
    }
}

fn routing() -> AgentModelRouting {
    AgentModelRouting::single_model(BackendKind::Ollama, "qwen2.5-coder:7b")
}

fn json_request_analysis(cmds: Vec<&str>) -> String {
    let requires_cmd = !cmds.is_empty();
    serde_json::json!({
        "intent": "investigate",
        "complexity": "multi_step",
        "requires_command_execution": requires_cmd,
        "can_proceed_to_planning": true,
        "summary": "Investigate workspace state, analyze output, review, and check cwd",
        "extracted_entities": {
            "target_paths": ["src-tauri/Cargo.toml"],
            "target_commands": cmds,
            "search_queries": ["waddle"],
            "constraints": ["read_only_agent_safe"],
            "missing_information": []
        },
        "recommended_subagents": ["investigation", "analysis", "review", "execution"]
    })
    .to_string()
}

fn json_task_plan(goal: &str, steps: Vec<(&str, &str, Vec<&str>)>) -> String {
    let step_objs: Vec<serde_json::Value> = steps
        .into_iter()
        .map(|(role, objective, cmds)| {
            serde_json::json!({
                "role": role,
                "objective": objective,
                "inputs": ["session_history"],
                "expected_output": format!("{role} structured output"),
                "candidate_commands": cmds,
            })
        })
        .collect();
    serde_json::json!({
        "goal_summary": goal,
        "steps": step_objs,
    })
    .to_string()
}

fn json_investigation(sufficient: bool) -> String {
    serde_json::json!({
        "summary": "Collected AgentSafe workspace listing and read-only evidence",
        "findings": ["Workspace directory listing retrieved"],
        "evidence": [{ "source": "ls -la", "fact": "Directory entries observed in mock output" }],
        "uncertainties": if sufficient { vec![] } else { vec!["Need deeper log inspection".to_string()] },
        "sufficient": sufficient
    })
    .to_string()
}

fn json_analysis(conclusion: &str) -> String {
    serde_json::json!({
        "root_cause_analysis": "Inspected collected workspace evidence cleanly",
        "conclusion": conclusion,
        "findings": ["Read-only inspection matches expectation"],
        "evidence": [{ "source": "ls -la", "fact": "Mock output status=Completed, exit=0" }],
        "uncertainties": [],
        "confidence_sufficient": true
    })
    .to_string()
}

fn json_review_valid() -> String {
    serde_json::json!({
        "verdict": "valid",
        "rationale": "Analysis conclusion matches cited evidence with no truncation dependency",
        "supports_conclusion": true,
        "truncation_dependency_detected": false,
        "discrepancies": [],
        "verified_evidence": [{ "source": "ls -la", "verification": "Confirmed in investigation output" }],
        "remaining_uncertainties": []
    })
    .to_string()
}

fn json_review_replan(verdict: &str, category: &str, desc: &str) -> String {
    serde_json::json!({
        "verdict": verdict,
        "rationale": desc,
        "supports_conclusion": false,
        "truncation_dependency_detected": false,
        "discrepancies": [{
            "category": category,
            "location": "step_2",
            "description": desc
        }],
        "verified_evidence": [{ "source": "ls -la", "verification": "Initial listing recorded" }],
        "remaining_uncertainties": [desc]
    })
    .to_string()
}

#[tokio::test]
async fn e2e_phase4_happy_path_multi_step_reaches_completed() {
    let backend = MockE2eBackend::new(vec![
        Ok(json_request_analysis(vec!["ls -la", "pwd"])),
        Ok(json_task_plan(
            "Inspect, analyze, review, and check pwd",
            vec![
                ("investigation", "Run read-only ls -la", vec!["ls -la"]),
                ("analysis", "Analyze investigation findings", vec![]),
                ("review", "Verify consistency and evidence", vec![]),
                (
                    "execution",
                    "Confirm pwd via AgentSafe executor",
                    vec!["pwd"],
                ),
            ],
        )),
        Ok(json_investigation(true)),
        Ok(json_analysis("Workspace structure is intact")),
        Ok(json_review_valid()),
    ]);
    let registry = CapabilityRegistry::new();
    let route = routing();
    let executor = MockE2eSafeExecutor::new("Cargo.toml\nsrc/");

    let req_res = analyze_request(
        &backend,
        &registry,
        &route,
        &RequestAnalysisInput::new("Check workspace files and pwd", "sess-e2e-ok"),
    )
    .await
    .expect("Step 4.1 Request Analysis should succeed");
    assert_eq!(req_res.analysis.intent, RequestIntent::Investigate);
    assert!(req_res.can_proceed_to_task_planning());

    let plan_res = create_task_plan(
        &backend,
        &registry,
        &route,
        &TaskPlannerInput::from_analysis(
            "Check workspace files and pwd",
            req_res.clone(),
            "sess-e2e-ok",
        ),
    )
    .await
    .expect("Step 4.2 Task Planner should succeed");
    assert!(plan_res.plan.can_start_delegation());
    assert_eq!(plan_res.plan.steps.len(), 4);

    let driver = AiBackendDelegationDriver {
        backend: &backend,
        registry: &registry,
        routing: &route,
        history_store: None,
    };
    let del_res = run_delegation(
        &driver,
        Some(&executor),
        &DelegationConfig::default(),
        DelegationInput {
            run_id: "run-e2e-ok".to_string(),
            session_id: "sess-e2e-ok".to_string(),
            pane_id: Some("pane-1".to_string()),
            workspace_root: None,
            cwd: None,
            shell: Some("/bin/bash".to_string()),
            user_request: "Check workspace files and pwd".to_string(),
            request_analysis: req_res,
            initial_plan: plan_res.plan,
            history_context: None,
            initial_step_logs: vec![],
            initial_step_summaries: vec![],
            allow_file_creation: false,
            allow_tee: false,
            home_dir: None,
            locale: waddle_lib::messages::Locale::En,
        },
    )
    .await
    .expect("Step 4.6 Delegation should complete");

    let agg = aggregate_delegation_result(&del_res);

    assert_eq!(agg.outcome, AggregatedOutcomeStatus::Completed);
    assert!(agg.is_complete);
    assert!(!agg.has_deferred_execution);
    assert_eq!(
        agg.execution_status,
        AggregatedExecutionStatus::AllPlannedCommandsExecuted { executed_count: 2 }
    );
    assert!(agg.execution_status.can_display_as_executed());
    assert_eq!(executor.executed(), vec!["ls -la", "pwd"]);
    assert_eq!(agg.total_steps_executed, 4);
    assert_eq!(agg.step_records.len(), 4);
    assert_eq!(agg.sliding_window.recent_raw_logs.len(), 2);
    assert_eq!(agg.untrusted_content_trust_level, UNTRUSTED_TRUST_LEVEL);
    assert!(!agg.latest_review.unwrap().execution_authorized_by_review);
}

#[tokio::test]
async fn e2e_phase4_replan_recovery_and_replan_limit_exceeded() {
    let registry = CapabilityRegistry::new();
    let route = routing();

    // Case A: Initial plan -> Review requests Replan -> Option B creates Rev 2 -> Review Valid -> Completed
    let backend_recover = MockE2eBackend::new(vec![
        Ok(json_request_analysis(vec!["ls -la"])),
        Ok(json_task_plan(
            "Rev 1 initial investigation and review",
            vec![
                ("investigation", "Inspect files", vec!["ls -la"]),
                ("review", "Review initial evidence", vec![]),
            ],
        )),
        Ok(json_investigation(true)),
        Ok(json_review_replan(
            "needs_reanalysis",
            "insufficient_evidence",
            "Need dedicated Analysis pass before concluding",
        )),
        // Triggered by Option B Replan (Step 4.6 -> Step 4.2):
        Ok(json_task_plan(
            "Rev 2 analysis and final review",
            vec![
                ("analysis", "Analyze collected data", vec![]),
                ("review", "Verify after analysis", vec![]),
            ],
        )),
        Ok(json_analysis("Root cause confirmed from ls -la output")),
        Ok(json_review_valid()),
    ]);

    let req_ok = analyze_request(
        &backend_recover,
        &registry,
        &route,
        &RequestAnalysisInput::new("Diagnose workspace", "sess-replan-ok"),
    )
    .await
    .unwrap();
    let plan_ok = create_task_plan(
        &backend_recover,
        &registry,
        &route,
        &TaskPlannerInput::from_analysis("Diagnose workspace", req_ok.clone(), "sess-replan-ok"),
    )
    .await
    .unwrap();
    let executor = MockE2eSafeExecutor::new("Cargo.toml");
    let driver_ok = AiBackendDelegationDriver {
        backend: &backend_recover,
        registry: &registry,
        routing: &route,
        history_store: None,
    };
    let del_ok = run_delegation(
        &driver_ok,
        Some(&executor),
        &DelegationConfig::default(),
        DelegationInput {
            run_id: "run-replan-ok".to_string(),
            session_id: "sess-replan-ok".to_string(),
            pane_id: None,
            workspace_root: None,
            cwd: None,
            shell: None,
            user_request: "Diagnose workspace".to_string(),
            request_analysis: req_ok,
            initial_plan: plan_ok.plan,
            history_context: None,
            initial_step_logs: vec![],
            initial_step_summaries: vec![],
            allow_file_creation: false,
            allow_tee: false,
            home_dir: None,
            locale: waddle_lib::messages::Locale::En,
        },
    )
    .await
    .unwrap();
    let agg_ok = aggregate_delegation_result(&del_ok);

    assert_eq!(agg_ok.outcome, AggregatedOutcomeStatus::Completed);
    assert!(agg_ok.is_complete);
    assert_eq!(agg_ok.replans_used, 1);
    assert_eq!(agg_ok.plan_revisions.len(), 2);
    assert_eq!(agg_ok.total_steps_executed, 4);

    // Case B: Repeated Replan hits max_replans=2 -> StoppedReplanLimitExceeded
    let backend_limit = MockE2eBackend::new(vec![
        Ok(json_request_analysis(vec![])),
        Ok(json_task_plan(
            "Rev 1",
            vec![
                ("investigation", "Inspect rev 1", vec![]),
                ("review", "Verify rev 1", vec![]),
            ],
        )),
        Ok(json_investigation(true)),
        Ok(json_review_replan(
            "inconsistent",
            "plan_goal_mismatch",
            "Mismatch 1",
        )),
        Ok(json_task_plan(
            "Rev 2",
            vec![("review", "Verify rev 2", vec![])],
        )),
        Ok(json_review_replan(
            "inconsistent",
            "plan_goal_mismatch",
            "Mismatch 2",
        )),
        Ok(json_task_plan(
            "Rev 3",
            vec![("review", "Verify rev 3", vec![])],
        )),
        Ok(json_review_replan(
            "inconsistent",
            "plan_goal_mismatch",
            "Mismatch 3 exceeds cap",
        )),
    ]);
    let req_lim = analyze_request(
        &backend_limit,
        &registry,
        &route,
        &RequestAnalysisInput::new("Loop check", "sess-replan-lim"),
    )
    .await
    .unwrap();
    let plan_lim = create_task_plan(
        &backend_limit,
        &registry,
        &route,
        &TaskPlannerInput::from_analysis("Loop check", req_lim.clone(), "sess-replan-lim"),
    )
    .await
    .unwrap();
    let driver_lim = AiBackendDelegationDriver {
        backend: &backend_limit,
        registry: &registry,
        routing: &route,
        history_store: None,
    };
    let del_lim = run_delegation(
        &driver_lim,
        None,
        &DelegationConfig::default(),
        DelegationInput {
            run_id: "run-replan-lim".to_string(),
            session_id: "sess-replan-lim".to_string(),
            pane_id: None,
            workspace_root: None,
            cwd: None,
            shell: None,
            user_request: "Loop check".to_string(),
            request_analysis: req_lim,
            initial_plan: plan_lim.plan,
            history_context: None,
            initial_step_logs: vec![],
            initial_step_summaries: vec![],
            allow_file_creation: false,
            allow_tee: false,
            home_dir: None,
            locale: waddle_lib::messages::Locale::En,
        },
    )
    .await
    .unwrap();
    let agg_lim = aggregate_delegation_result(&del_lim);

    assert!(!agg_lim.is_complete);
    assert_eq!(
        agg_lim.outcome,
        AggregatedOutcomeStatus::StoppedReplanLimitExceeded {
            replans: 2,
            max_replans: 2,
        }
    );
    assert_eq!(agg_lim.plan_revisions.len(), 3);
    assert_eq!(agg_lim.total_steps_executed, 4);
    assert!(!agg_lim.execution_status.can_display_as_executed());
}

#[tokio::test]
async fn e2e_phase4_stops_on_approval_block_step_limit_and_timeout() {
    let registry = CapabilityRegistry::new();
    let route = routing();

    // Case A: AgentReview ("cargo test") -> stops awaiting approval without executing
    let backend_review = MockE2eBackend::new(vec![
        Ok(json_request_analysis(vec!["cargo test"])),
        Ok(json_task_plan(
            "Run tests",
            vec![
                ("investigation", "Inspect project", vec![]),
                ("execution", "Run cargo test", vec!["cargo test"]),
            ],
        )),
        Ok(json_investigation(true)),
    ]);
    let req_rev = analyze_request(
        &backend_review,
        &registry,
        &route,
        &RequestAnalysisInput::new("Run tests", "sess-stop-rev"),
    )
    .await
    .unwrap();
    let plan_rev = create_task_plan(
        &backend_review,
        &registry,
        &route,
        &TaskPlannerInput::from_analysis("Run tests", req_rev.clone(), "sess-stop-rev"),
    )
    .await
    .unwrap();
    let del_rev = run_delegation(
        &AiBackendDelegationDriver {
            backend: &backend_review,
            registry: &registry,
            routing: &route,
            history_store: None,
        },
        Some(&ForbiddenSafeExecutor),
        &DelegationConfig::default(),
        DelegationInput {
            run_id: "run-stop-rev".to_string(),
            session_id: "sess-stop-rev".to_string(),
            pane_id: None,
            workspace_root: None,
            cwd: None,
            shell: None,
            user_request: "Run tests".to_string(),
            request_analysis: req_rev,
            initial_plan: plan_rev.plan,
            history_context: None,
            initial_step_logs: vec![],
            initial_step_summaries: vec![],
            allow_file_creation: false,
            allow_tee: false,
            home_dir: None,
            locale: waddle_lib::messages::Locale::En,
        },
    )
    .await
    .unwrap();
    let agg_rev = aggregate_delegation_result(&del_rev);
    assert_eq!(
        agg_rev.outcome,
        AggregatedOutcomeStatus::IncompleteAwaitingApproval { step_index: 2 }
    );
    assert!(!agg_rev.is_complete);
    assert!(!agg_rev.execution_status.can_display_as_executed());

    // Case B: AgentBlock ("rm -rf /") -> stops immediately with BlockedByPolicy
    let backend_block = MockE2eBackend::new(vec![
        Ok(json_request_analysis(vec!["rm -rf /"])),
        Ok(json_task_plan(
            "Dangerous command",
            vec![("execution", "Attempt destructive cmd", vec!["rm -rf /"])],
        )),
    ]);
    let req_blk = analyze_request(
        &backend_block,
        &registry,
        &route,
        &RequestAnalysisInput::new("Wipe root", "sess-stop-blk"),
    )
    .await
    .unwrap();
    let plan_blk = create_task_plan(
        &backend_block,
        &registry,
        &route,
        &TaskPlannerInput::from_analysis("Wipe root", req_blk.clone(), "sess-stop-blk"),
    )
    .await
    .unwrap();
    let del_blk = run_delegation(
        &AiBackendDelegationDriver {
            backend: &backend_block,
            registry: &registry,
            routing: &route,
            history_store: None,
        },
        Some(&ForbiddenSafeExecutor),
        &DelegationConfig::default(),
        DelegationInput {
            run_id: "run-stop-blk".to_string(),
            session_id: "sess-stop-blk".to_string(),
            pane_id: None,
            workspace_root: None,
            cwd: None,
            shell: None,
            user_request: "Wipe root".to_string(),
            request_analysis: req_blk,
            initial_plan: plan_blk.plan,
            history_context: None,
            initial_step_logs: vec![],
            initial_step_summaries: vec![],
            allow_file_creation: false,
            allow_tee: false,
            home_dir: None,
            locale: waddle_lib::messages::Locale::En,
        },
    )
    .await
    .unwrap();
    let agg_blk = aggregate_delegation_result(&del_blk);
    assert!(matches!(
        agg_blk.outcome,
        AggregatedOutcomeStatus::StoppedBlockedByPolicy { step_index: 1, .. }
    ));
    assert_eq!(agg_blk.total_steps_executed, 0);

    // Case C: Step limit exceeded (planner emits >20 steps refused upfront; bounded run_delegation stops at cap)
    let twenty_one: Vec<(&str, &str, Vec<&str>)> = (1..=21)
        .map(|_| ("investigation", "Inspect", vec![]))
        .collect();
    let backend_21 = MockE2eBackend::new(vec![
        Ok(json_request_analysis(vec![])),
        Ok(json_task_plan("21 steps", twenty_one)),
    ]);
    let req_21 = analyze_request(
        &backend_21,
        &registry,
        &route,
        &RequestAnalysisInput::new("Too many steps", "sess-stop-21"),
    )
    .await
    .unwrap();
    let plan_21 = create_task_plan(
        &backend_21,
        &registry,
        &route,
        &TaskPlannerInput::from_analysis("Too many steps", req_21.clone(), "sess-stop-21"),
    )
    .await
    .unwrap();
    assert!(plan_21.plan.step_limit.exceeded);
    assert!(!plan_21.plan.can_start_delegation());
    assert!(matches!(
        plan_21.plan.stop_reason,
        Some(PlanStopReason::StepLimitExceeded {
            actual_steps: 21,
            max_steps: 20
        })
    ));

    let backend_cap = MockE2eBackend::new(vec![
        Ok(json_request_analysis(vec![])),
        Ok(json_task_plan(
            "3-step plan",
            vec![
                ("investigation", "Step 1", vec![]),
                ("analysis", "Step 2", vec![]),
                ("review", "Step 3", vec![]),
            ],
        )),
        Ok(json_investigation(true)),
        Ok(json_analysis("Mid check")),
    ]);
    let req_cap = analyze_request(
        &backend_cap,
        &registry,
        &route,
        &RequestAnalysisInput::new("Hit cap", "sess-stop-cap"),
    )
    .await
    .unwrap();
    let plan_cap = create_task_plan(
        &backend_cap,
        &registry,
        &route,
        &TaskPlannerInput::from_analysis("Hit cap", req_cap.clone(), "sess-stop-cap"),
    )
    .await
    .unwrap();
    let del_cap = run_delegation(
        &AiBackendDelegationDriver {
            backend: &backend_cap,
            registry: &registry,
            routing: &route,
            history_store: None,
        },
        None,
        &DelegationConfig {
            max_steps_per_run: 2,
            ..Default::default()
        },
        DelegationInput {
            run_id: "run-stop-cap".to_string(),
            session_id: "sess-stop-cap".to_string(),
            pane_id: None,
            workspace_root: None,
            cwd: None,
            shell: None,
            user_request: "Hit cap".to_string(),
            request_analysis: req_cap,
            initial_plan: plan_cap.plan,
            history_context: None,
            initial_step_logs: vec![],
            initial_step_summaries: vec![],
            allow_file_creation: false,
            allow_tee: false,
            home_dir: None,
            locale: waddle_lib::messages::Locale::En,
        },
    )
    .await
    .unwrap();
    let agg_cap = aggregate_delegation_result(&del_cap);
    assert_eq!(
        agg_cap.outcome,
        AggregatedOutcomeStatus::StoppedStepLimitExceeded {
            actual_steps: 3,
            max_steps: 2,
        }
    );

    // Case D: Step timeout -> stops without auto-continuing
    assert_eq!(DEFAULT_STEP_TIMEOUT_SECS, 120);
    let fast_backend = MockE2eBackend::new(vec![
        Ok(json_request_analysis(vec![])),
        Ok(json_task_plan(
            "Timeout check",
            vec![
                ("investigation", "Slow step", vec![]),
                ("analysis", "Must never auto-continue", vec![]),
            ],
        )),
    ]);
    let req_to = analyze_request(
        &fast_backend,
        &registry,
        &route,
        &RequestAnalysisInput::new("Timeout", "sess-stop-to"),
    )
    .await
    .unwrap();
    let plan_to = create_task_plan(
        &fast_backend,
        &registry,
        &route,
        &TaskPlannerInput::from_analysis("Timeout", req_to.clone(), "sess-stop-to"),
    )
    .await
    .unwrap();
    let slow_driver_backend = MockE2eBackend::new(vec![
        Ok(json_investigation(true)),
        Ok(json_analysis("Never")),
    ])
    .with_delay(Duration::from_millis(250));
    let del_to = run_delegation(
        &AiBackendDelegationDriver {
            backend: &slow_driver_backend,
            registry: &registry,
            routing: &route,
            history_store: None,
        },
        None,
        &DelegationConfig {
            step_timeout: Duration::from_millis(40),
            ..Default::default()
        },
        DelegationInput {
            run_id: "run-stop-to".to_string(),
            session_id: "sess-stop-to".to_string(),
            pane_id: None,
            workspace_root: None,
            cwd: None,
            shell: None,
            user_request: "Timeout".to_string(),
            request_analysis: req_to,
            initial_plan: plan_to.plan,
            history_context: None,
            initial_step_logs: vec![],
            initial_step_summaries: vec![],
            allow_file_creation: false,
            allow_tee: false,
            home_dir: None,
            locale: waddle_lib::messages::Locale::En,
        },
    )
    .await
    .unwrap();
    let agg_to = aggregate_delegation_result(&del_to);
    assert!(matches!(
        agg_to.outcome,
        AggregatedOutcomeStatus::StoppedStepTimeout { step_index: 1, .. }
    ));
    assert_eq!(agg_to.total_steps_executed, 1);
    assert_eq!(agg_to.final_plan.steps[1].status, PlanStepStatus::Pending);
    assert_eq!(slow_driver_backend.call_count(), 1);
}

#[tokio::test]
async fn e2e_phase4_execution_deferred_without_executor_is_incomplete() {
    let backend = MockE2eBackend::new(vec![
        Ok(json_request_analysis(vec!["pwd"])),
        Ok(json_task_plan(
            "Deferred check",
            vec![
                ("investigation", "Inspect state", vec![]),
                ("execution", "Run AgentSafe pwd", vec!["pwd"]),
            ],
        )),
        Ok(json_investigation(true)),
    ]);
    let registry = CapabilityRegistry::new();
    let route = routing();

    let req = analyze_request(
        &backend,
        &registry,
        &route,
        &RequestAnalysisInput::new("Inspect pwd", "sess-def"),
    )
    .await
    .unwrap();
    let plan = create_task_plan(
        &backend,
        &registry,
        &route,
        &TaskPlannerInput::from_analysis("Inspect pwd", req.clone(), "sess-def"),
    )
    .await
    .unwrap();

    let del = run_delegation(
        &AiBackendDelegationDriver {
            backend: &backend,
            registry: &registry,
            routing: &route,
            history_store: None,
        },
        None, // No Phase 7 executor injected
        &DelegationConfig::default(),
        DelegationInput {
            run_id: "run-def".to_string(),
            session_id: "sess-def".to_string(),
            pane_id: None,
            workspace_root: None,
            cwd: None,
            shell: None,
            user_request: "Inspect pwd".to_string(),
            request_analysis: req,
            initial_plan: plan.plan,
            history_context: None,
            initial_step_logs: vec![],
            initial_step_summaries: vec![],
            allow_file_creation: false,
            allow_tee: false,
            home_dir: None,
            locale: waddle_lib::messages::Locale::En,
        },
    )
    .await
    .unwrap();

    let agg = aggregate_delegation_result(&del);
    assert_eq!(agg.raw_plan_status, PlanStatus::Completed);
    assert!(!agg.is_complete);
    assert!(agg.has_deferred_execution);
    assert_eq!(
        agg.outcome,
        AggregatedOutcomeStatus::IncompleteExecutionDeferred {
            deferred_step_indices: vec![2],
            deferred_command_count: 1,
        }
    );
    assert!(!agg.execution_status.can_display_as_executed());
    assert!(agg
        .uncertainties
        .iter()
        .any(|u| u.source == "execution_deferred"));
}

#[tokio::test]
async fn e2e_phase4_malformed_model_output_fails_closed_at_each_stage() {
    let registry = CapabilityRegistry::new();
    let route = routing();

    // Case A: Request Analysis schema validation failure stops before Task Planner
    // (queued twice for R1's single output retry)
    let bad_req_backend = MockE2eBackend::new(vec![
        Ok("not json at all".to_string()),
        Ok("not json at all".to_string()),
    ]);
    let req_err = analyze_request(
        &bad_req_backend,
        &registry,
        &route,
        &RequestAnalysisInput::new("Check", "sess-mal-req"),
    )
    .await
    .expect_err("malformed request analysis output must fail closed");
    assert!(matches!(
        req_err,
        AiBackendError::MalformedModelOutput { .. }
    ));

    // Case B: Task Planner schema validation failure stops before Delegation
    // (bad plan queued twice for R1's single output retry)
    let bad_plan = serde_json::json!({ "goal_summary": "empty steps", "steps": [] }).to_string();
    let bad_plan_backend = MockE2eBackend::new(vec![
        Ok(json_request_analysis(vec![])),
        Ok(bad_plan.clone()),
        Ok(bad_plan),
    ]);
    let ok_req = analyze_request(
        &bad_plan_backend,
        &registry,
        &route,
        &RequestAnalysisInput::new("Check", "sess-mal-plan"),
    )
    .await
    .unwrap();
    let plan_err = create_task_plan(
        &bad_plan_backend,
        &registry,
        &route,
        &TaskPlannerInput::from_analysis("Check", ok_req, "sess-mal-plan"),
    )
    .await
    .expect_err("malformed/empty task plan output must fail closed");
    assert!(matches!(
        plan_err,
        AiBackendError::MalformedModelOutput { .. }
    ));

    // Case C: Analysis step emits unsupported conclusion (empty evidence) mid-delegation -> Failed, step 3 Pending
    // (bad analysis queued twice for R1's single output retry)
    let bad_analysis = serde_json::json!({
        "root_cause_analysis": "guessed",
        "conclusion": "unsupported claim without evidence",
        "findings": [],
        "evidence": [],
        "uncertainties": [],
        "confidence_sufficient": true
    })
    .to_string();
    let bad_step_backend = MockE2eBackend::new(vec![
        Ok(json_request_analysis(vec![])),
        Ok(json_task_plan(
            "Fail on step 2 analysis",
            vec![
                ("investigation", "Inspect", vec![]),
                ("analysis", "Analyze with invalid output", vec![]),
                ("execution", "Never reach step 3", vec!["pwd"]),
            ],
        )),
        Ok(json_investigation(true)),
        Ok(bad_analysis.clone()),
        Ok(bad_analysis),
    ]);
    let req_mid = analyze_request(
        &bad_step_backend,
        &registry,
        &route,
        &RequestAnalysisInput::new("Analyze workspace", "sess-mal-mid"),
    )
    .await
    .unwrap();
    let plan_mid = create_task_plan(
        &bad_step_backend,
        &registry,
        &route,
        &TaskPlannerInput::from_analysis("Analyze workspace", req_mid.clone(), "sess-mal-mid"),
    )
    .await
    .unwrap();

    let del_mid = run_delegation(
        &AiBackendDelegationDriver {
            backend: &bad_step_backend,
            registry: &registry,
            routing: &route,
            history_store: None,
        },
        Some(&ForbiddenSafeExecutor),
        &DelegationConfig::default(),
        DelegationInput {
            run_id: "run-mal-mid".to_string(),
            session_id: "sess-mal-mid".to_string(),
            pane_id: None,
            workspace_root: None,
            cwd: None,
            shell: None,
            user_request: "Analyze workspace".to_string(),
            request_analysis: req_mid,
            initial_plan: plan_mid.plan,
            history_context: None,
            initial_step_logs: vec![],
            initial_step_summaries: vec![],
            allow_file_creation: false,
            allow_tee: false,
            home_dir: None,
            locale: waddle_lib::messages::Locale::En,
        },
    )
    .await
    .expect("mid-run malformed model output should transition plan cleanly to Failed");

    let agg_mid = aggregate_delegation_result(&del_mid);
    assert!(!agg_mid.is_complete);
    assert!(matches!(
        agg_mid.outcome,
        AggregatedOutcomeStatus::Failed { .. }
    ));
    assert_eq!(
        agg_mid.step_records[1].subagent_status,
        SubagentStatus::MalformedOutput
    );
    assert_eq!(agg_mid.final_plan.steps[2].status, PlanStepStatus::Pending);
    assert!(!agg_mid.execution_status.can_display_as_executed());
}
