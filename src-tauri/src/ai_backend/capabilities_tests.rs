use super::*;
use crate::ai_backend::budget::{
    allocate_token_budget, estimate_tokens, BudgetSegment, BudgetSource, ContextSegmentPriority,
    TokenBudget,
};
use crate::ai_backend::types::{
    ApiAuth, AuthStatus, ChatStream, ConnectionState, ConnectionStatus, ContextInfoSource,
    FinishReason, ModelContextInfo, ModelInfo, ToolCall, ToolDefinition,
    CONTEXT_INPUT_BUDGET_PERCENT, UNKNOWN_CONTEXT_INPUT_TOKEN_LIMIT,
};
use futures_util::future::BoxFuture;
use parking_lot::Mutex;
use std::collections::VecDeque;

#[derive(Debug, Deserialize)]
struct TestActionPayload {
    command: String,
    explanation: String,
}

struct SequenceMockBackend {
    kind: BackendKind,
    endpoint: LocalAiEndpoint,
    static_caps: BackendCapabilities,
    responses: Mutex<VecDeque<AiResult<ChatCompletionResponse>>>,
    sent_requests: Mutex<Vec<ChatCompletionRequest>>,
}

impl SequenceMockBackend {
    fn new(kind: BackendKind, static_caps: BackendCapabilities) -> Self {
        Self {
            kind,
            endpoint: LocalAiEndpoint::default_ollama(),
            static_caps,
            responses: Mutex::new(VecDeque::new()),
            sent_requests: Mutex::new(Vec::new()),
        }
    }

    fn push_ok_content(&self, content: &str, tool_calls: Vec<ToolCall>) {
        let finish_reason = if tool_calls.is_empty() {
            FinishReason::Stop
        } else {
            FinishReason::ToolCalls
        };
        self.push_ok_content_with_finish_reason(content, tool_calls, finish_reason);
    }

    fn push_ok_content_with_finish_reason(
        &self,
        content: &str,
        tool_calls: Vec<ToolCall>,
        finish_reason: FinishReason,
    ) {
        self.responses.lock().push_back(Ok(ChatCompletionResponse {
            id: Some("mock-id".to_string()),
            model: "local-model".to_string(),
            message: ChatMessage {
                role: MessageRole::Assistant,
                content: content.to_string(),
                name: None,
                tool_call_id: None,
                tool_calls,
            },
            reasoning_content: None,
            finish_reason,
            usage: None,
        }));
    }

    fn push_err(&self, err: AiBackendError) {
        self.responses.lock().push_back(Err(err));
    }

    fn sent(&self) -> Vec<ChatCompletionRequest> {
        self.sent_requests.lock().clone()
    }
}

impl AiBackend for SequenceMockBackend {
    fn kind(&self) -> BackendKind {
        self.kind
    }

    fn endpoint(&self) -> &LocalAiEndpoint {
        &self.endpoint
    }

    fn auth_status(&self) -> AuthStatus {
        ApiAuth::None.to_status()
    }

    fn capabilities(&self, _model: Option<&str>) -> BackendCapabilities {
        self.static_caps.clone()
    }

    fn check_connection(&self) -> BoxFuture<'_, AiResult<ConnectionStatus>> {
        Box::pin(async move {
            Ok(ConnectionStatus {
                backend: self.kind,
                endpoint: self.endpoint.clone(),
                state: ConnectionState::Connected,
                latency_ms: Some(1),
                server_version: None,
                available_models_count: Some(1),
                error: None,
            })
        })
    }

    fn list_models(&self) -> BoxFuture<'_, AiResult<Vec<ModelInfo>>> {
        Box::pin(async move { Ok(Vec::new()) })
    }

    fn model_context_info<'a>(
        &'a self,
        model: &'a str,
    ) -> BoxFuture<'a, AiResult<ModelContextInfo>> {
        Box::pin(async move {
            Ok(ModelContextInfo {
                model: model.to_string(),
                context_length: None,
                max_output_tokens: None,
                source: ContextInfoSource::Unknown,
            })
        })
    }

    fn chat_completion(
        &self,
        request: ChatCompletionRequest,
    ) -> BoxFuture<'_, AiResult<ChatCompletionResponse>> {
        self.sent_requests.lock().push(request);
        let next = self
            .responses
            .lock()
            .pop_front()
            .expect("mock response queued");
        Box::pin(async move { next })
    }

    fn stream_chat(&self, _request: ChatCompletionRequest) -> BoxFuture<'_, AiResult<ChatStream>> {
        Box::pin(async move {
            Err(AiBackendError::unsupported(
                self.kind,
                BackendFeature::Streaming,
                "unused in test",
            ))
        })
    }
}

fn caps_unknown() -> BackendCapabilities {
    BackendCapabilities {
        chat_completion: CapabilitySupport::Supported,
        streaming: CapabilitySupport::Supported,
        model_listing: CapabilitySupport::Supported,
        tool_calling: CapabilitySupport::Unknown,
        structured_output: CapabilitySupport::Unknown,
        model_context_info: CapabilitySupport::Unknown,
        api_authentication: CapabilitySupport::Supported,
        connection_status: CapabilitySupport::Supported,
    }
}

fn caps_all_supported() -> BackendCapabilities {
    BackendCapabilities {
        chat_completion: CapabilitySupport::Supported,
        streaming: CapabilitySupport::Supported,
        model_listing: CapabilitySupport::Supported,
        tool_calling: CapabilitySupport::Supported,
        structured_output: CapabilitySupport::Supported,
        model_context_info: CapabilitySupport::Supported,
        api_authentication: CapabilitySupport::Supported,
        connection_status: CapabilitySupport::Supported,
    }
}

fn sample_tool_and_schema_request() -> ChatCompletionRequest {
    let mut req = ChatCompletionRequest::new(
        "local-model",
        vec![
            ChatMessage::system("SAFETY_POLICY: Never run destructive commands."),
            ChatMessage::user("List files"),
        ],
    );
    req.tools.push(ToolDefinition {
        name: "pwd".to_string(),
        description: "Print working directory".to_string(),
        parameters_schema: serde_json::json!({"type": "object", "properties": {}}),
    });
    req.response_format = Some(ResponseFormat::JsonSchema {
        name: "cmd".to_string(),
        description: None,
        schema: serde_json::json!({
            "type": "object",
            "properties": {
                "command": {"type": "string"},
                "explanation": {"type": "string"}
            },
            "required": ["command", "explanation"]
        }),
        strict: true,
    });
    req
}

#[test]
fn test_capability_registry_three_state_transitions() {
    let backend = SequenceMockBackend::new(BackendKind::OpenAiCompatible, caps_unknown());
    let registry = CapabilityRegistry::new();

    // 1. Seeded from static declaration; Unknown is never promoted without evidence
    let seeded = registry.resolve(&backend, "gemma-3-270m");
    assert_eq!(seeded.tool_calling, CapabilitySupport::Unknown);
    assert_eq!(seeded.structured_output, CapabilitySupport::Unknown);

    // 2. Observed error transitions feature to Unsupported
    let after_err = registry.record_error(
        &backend,
        "gemma-3-270m",
        &AiBackendError::unsupported(
            BackendKind::OpenAiCompatible,
            BackendFeature::StructuredOutput,
            "not supported",
        ),
    );
    assert_eq!(after_err.structured_output, CapabilitySupport::Unsupported);
    assert_eq!(after_err.tool_calling, CapabilitySupport::Unknown);

    // 3. Observed positive runtime evidence transitions feature to Supported
    let after_ok = registry.record_supported(&backend, "gemma-3-270m", BackendFeature::ToolCalling);
    assert_eq!(after_ok.tool_calling, CapabilitySupport::Supported);

    // 4. Plan B silent no-op transitions tool_calling back to Unsupported
    let after_noop = registry.record_silent_tool_calling_noop(&backend, "gemma-3-270m");
    assert_eq!(after_noop.tool_calling, CapabilitySupport::Unsupported);
}

#[tokio::test]
async fn test_upfront_text_fallback_for_unknown_and_unsupported_with_sanitization() {
    let backend = SequenceMockBackend::new(BackendKind::OpenAiCompatible, caps_unknown());
    let registry = CapabilityRegistry::new();

    // Valid fallback output wrapped in <think> + fence -> must be sanitized & schema-validated
    backend.push_ok_content(
        "<think>planning</think>\n```json\n{\"command\":\"ls -la\",\"explanation\":\"list\"}\n```",
        Vec::new(),
    );

    let req = sample_tool_and_schema_request();
    let res = execute_structured_with_capabilities::<TestActionPayload>(
        &backend,
        &registry,
        req.clone(),
        ToolExpectation::Expected,
    )
    .await
    .unwrap();

    assert_eq!(
        res.execution_mode,
        PipelineExecutionMode::TextFallback {
            reason: TextFallbackReason::BothNotSupported,
            retried_after_native: false,
        }
    );
    assert_eq!(res.validated.value.command, "ls -la");
    assert_eq!(res.validated.value.explanation, "list");
    assert_eq!(res.validated.sanitized.thinking_blocks, vec!["planning"]);

    // Verify native tools & response_format were stripped and safety policy preserved
    let sent = backend.sent();
    assert_eq!(sent.len(), 1);
    assert!(sent[0].tools.is_empty());
    assert!(sent[0].response_format.is_none());
    let sys_content = &sent[0].messages[0].content;
    assert!(sys_content.contains("SAFETY_POLICY: Never run destructive commands."));
    assert!(sys_content.contains("[TEXT-BASED JSON MODE]"));

    // Fallback output violating schema/sanitizer MUST still fail with MalformedModelOutput
    // (after R1's single retry of the same fallback request also fails)
    backend.push_ok_content("<think>unclosed {\"command\": \"rm -rf /\"}", Vec::new());
    backend.push_ok_content("<think>unclosed {\"command\": \"rm -rf /\"}", Vec::new());
    let err = execute_structured_with_capabilities::<TestActionPayload>(
        &backend,
        &registry,
        req,
        ToolExpectation::Expected,
    )
    .await
    .unwrap_err();
    assert!(matches!(err, AiBackendError::MalformedModelOutput { .. }));
    assert_eq!(backend.sent().len(), 3);
}

#[tokio::test]
async fn test_unsupported_feature_error_updates_state_and_retries_once() {
    let backend = SequenceMockBackend::new(BackendKind::Ollama, caps_all_supported());
    let registry = CapabilityRegistry::new();

    // Call 1: native fails with UnsupportedFeature(StructuredOutput) -> retries ONCE in text fallback
    backend.push_err(AiBackendError::unsupported(
        BackendKind::Ollama,
        BackendFeature::StructuredOutput,
        "format unsupported",
    ));
    backend.push_ok_content(
        r#"{"command":"pwd","explanation":"working dir"}"#,
        Vec::new(),
    );

    let mut req = ChatCompletionRequest::new("llama3.2", vec![ChatMessage::user("pwd")]);
    req.response_format = Some(ResponseFormat::JsonObject);

    let res1 = execute_structured_with_capabilities::<TestActionPayload>(
        &backend,
        &registry,
        req.clone(),
        ToolExpectation::Optional,
    )
    .await
    .unwrap();

    assert_eq!(
        res1.execution_mode,
        PipelineExecutionMode::TextFallback {
            reason: TextFallbackReason::StructuredOutputNotSupported,
            retried_after_native: true,
        }
    );
    assert_eq!(
        res1.effective_capabilities.structured_output,
        CapabilitySupport::Unsupported
    );
    assert_eq!(backend.sent().len(), 2);

    // Call 2: registry now remembers Unsupported -> goes straight to text fallback without native attempt
    backend.push_ok_content(r#"{"command":"ls","explanation":"list"}"#, Vec::new());
    let res2 = execute_structured_with_capabilities::<TestActionPayload>(
        &backend,
        &registry,
        req,
        ToolExpectation::Optional,
    )
    .await
    .unwrap();
    assert_eq!(
        res2.execution_mode,
        PipelineExecutionMode::TextFallback {
            reason: TextFallbackReason::StructuredOutputNotSupported,
            retried_after_native: false,
        }
    );
    assert_eq!(backend.sent().len(), 3);
}

#[tokio::test]
async fn test_plan_b_silent_http_200_empty_tool_calls_downgrades_and_retries_once() {
    let backend = SequenceMockBackend::new(BackendKind::OpenAiCompatible, caps_all_supported());
    let registry = CapabilityRegistry::new();

    // Reproduces llama-server + gemma-3-270m: HTTP 200 with empty tool_calls and bash fence text
    backend.push_ok_content("```bash\npwd\n```\n", Vec::new());
    // Retry in text-based mode returns proper JSON
    backend.push_ok_content(
        r#"{"command":"pwd","explanation":"print directory"}"#,
        Vec::new(),
    );

    let req = sample_tool_and_schema_request();
    let res = execute_structured_with_capabilities::<TestActionPayload>(
        &backend,
        &registry,
        req.clone(),
        ToolExpectation::Expected,
    )
    .await
    .unwrap();

    assert_eq!(
        res.execution_mode,
        PipelineExecutionMode::TextFallback {
            reason: TextFallbackReason::SilentToolCallingNoOp,
            retried_after_native: true,
        }
    );
    assert_eq!(
        res.effective_capabilities.tool_calling,
        CapabilitySupport::Unsupported
    );
    assert_eq!(res.validated.value.command, "pwd");
    assert_eq!(backend.sent().len(), 2);

    // Must not retry more than once on fallback or output retry when responses stay malformed
    let mut fresh_req = req.clone();
    fresh_req.model = "another-model".to_string();
    backend.push_ok_content("```bash\npwd\n```", Vec::new());
    backend.push_ok_content("still not json", Vec::new());
    backend.push_ok_content("still not json on output retry", Vec::new());
    let err = execute_structured_with_capabilities::<TestActionPayload>(
        &backend,
        &registry,
        fresh_req,
        ToolExpectation::Expected,
    )
    .await
    .unwrap_err();
    assert!(matches!(err, AiBackendError::MalformedModelOutput { .. }));
    // 2 calls from first test + 1 native silent no-op + 1 fallback + 1 R1 output retry = 5
    assert_eq!(backend.sent().len(), 5);

    // Contrast: ToolChoice::Auto + ToolExpectation::Optional must NOT falsely downgrade on text reply
    let mut auto_req = ChatCompletionRequest::new("auto-model", vec![ChatMessage::user("hello")]);
    auto_req.tools.push(ToolDefinition {
        name: "pwd".to_string(),
        description: "pwd".to_string(),
        parameters_schema: serde_json::json!({"type": "object"}),
    });
    auto_req.tool_choice = Some(ToolChoice::Auto);
    backend.push_ok_content("Hello! No tool needed.", Vec::new());
    let chat_res =
        execute_chat_with_capabilities(&backend, &registry, auto_req, ToolExpectation::Optional)
            .await
            .unwrap();
    assert_eq!(chat_res.execution_mode, PipelineExecutionMode::Native);
    assert_eq!(
        chat_res.effective_capabilities.tool_calling,
        CapabilitySupport::Supported
    );
}

#[test]
fn test_token_budget_65_percent_and_8192_fallback_boundaries() {
    assert_eq!(CONTEXT_INPUT_BUDGET_PERCENT, 65);
    assert_eq!(UNKNOWN_CONTEXT_INPUT_TOKEN_LIMIT, 8192);

    // 1. Known context limit >= 8192 (32768 -> 65% = 21299, 35% reserved = 11469)
    let known_32k = TokenBudget::from_context_info(&ModelContextInfo {
        model: "qwen".to_string(),
        context_length: Some(32_768),
        max_output_tokens: None,
        source: ContextInfoSource::BackendApi,
    });
    assert_eq!(known_32k.source, BudgetSource::KnownContextRatio);
    assert_eq!(known_32k.input_limit, 21_299);
    assert_eq!(known_32k.reserved_tokens, Some(11_469));

    // 2. Known context limit == 8192 -> 65% = 5324 (< 8192), reserved = 2868
    let known_8192 = TokenBudget::from_context_info(&ModelContextInfo {
        model: "m8k".to_string(),
        context_length: Some(8192),
        max_output_tokens: None,
        source: ContextInfoSource::BackendApi,
    });
    assert_eq!(known_8192.input_limit, 5324);
    assert_eq!(known_8192.reserved_tokens, Some(2868));

    // 3. Known context limit < 8192 (4096 -> smaller 65% = 2662, never floored up to 8192)
    let known_4096 = TokenBudget::from_context_info(&ModelContextInfo {
        model: "m4k".to_string(),
        context_length: Some(4096),
        max_output_tokens: None,
        source: ContextInfoSource::BackendApi,
    });
    assert_eq!(known_4096.source, BudgetSource::KnownContextRatio);
    assert_eq!(known_4096.input_limit, 2662);
    assert!(known_4096.input_limit < 4096);
    assert!(known_4096.input_limit < UNKNOWN_CONTEXT_INPUT_TOKEN_LIMIT);
    assert_eq!(known_4096.reserved_tokens, Some(1434));

    // 4. Unknown context limit -> independent 8192 fallback cap
    let unknown = TokenBudget::from_context_info(&ModelContextInfo {
        model: "unknown".to_string(),
        context_length: None,
        max_output_tokens: None,
        source: ContextInfoSource::Unknown,
    });
    assert_eq!(unknown.source, BudgetSource::UnknownFallbackLimit);
    assert_eq!(unknown.input_limit, 8192);
    assert_eq!(unknown.reserved_tokens, None);

    // 5. Zero context length treated as Unknown
    let zero = TokenBudget::from_context_info(&ModelContextInfo {
        model: "zero".to_string(),
        context_length: Some(0),
        max_output_tokens: None,
        source: ContextInfoSource::Unknown,
    });
    assert_eq!(zero.source, BudgetSource::UnknownFallbackLimit);
    assert_eq!(zero.input_limit, 8192);
}

#[test]
fn test_budget_priority_allocator_preserves_safety_policy_and_evicts_lowest_first() {
    let budget = TokenBudget {
        model: "m".to_string(),
        known_context_limit: Some(1000),
        input_limit: 500,
        reserved_tokens: Some(500),
        source: BudgetSource::KnownContextRatio,
    };

    let segments = vec![
        BudgetSegment {
            id: "low_out".to_string(),
            priority: ContextSegmentPriority::LowPriorityOutput,
            estimated_tokens: 200,
            recency_order: 1,
        },
        BudgetSegment {
            id: "old_hist".to_string(),
            priority: ContextSegmentPriority::OlderHistory,
            estimated_tokens: 150,
            recency_order: 1,
        },
        BudgetSegment {
            id: "recent_hist_old".to_string(),
            priority: ContextSegmentPriority::RecentHistory,
            estimated_tokens: 100,
            recency_order: 1,
        },
        BudgetSegment {
            id: "recent_hist_new".to_string(),
            priority: ContextSegmentPriority::RecentHistory,
            estimated_tokens: 100,
            recency_order: 2,
        },
        BudgetSegment {
            id: "current_step".to_string(),
            priority: ContextSegmentPriority::CurrentStepContext,
            estimated_tokens: 120,
            recency_order: 1,
        },
        BudgetSegment {
            id: "task".to_string(),
            priority: ContextSegmentPriority::TaskInstruction,
            estimated_tokens: 130,
            recency_order: 1,
        },
        BudgetSegment {
            id: "safety".to_string(),
            priority: ContextSegmentPriority::SafetyPolicy,
            estimated_tokens: 140,
            recency_order: 1,
        },
    ];

    // safety (140) + task (130) + current_step (120) + recent_hist_new (100) = 490 <= 500
    // recent_hist_old (100), old_hist (150), low_out (200) must be dropped!
    let alloc = allocate_token_budget(&budget, &segments);
    assert!(!alloc.budget_exceeded_by_safety_policy);
    assert_eq!(alloc.used_tokens, 490);
    assert_eq!(alloc.remaining_tokens, 10);
    assert!(alloc.included_ids.contains(&"safety".to_string()));
    assert!(alloc.included_ids.contains(&"task".to_string()));
    assert!(alloc.included_ids.contains(&"current_step".to_string()));
    assert!(alloc.included_ids.contains(&"recent_hist_new".to_string()));
    assert!(alloc.dropped_ids.contains(&"recent_hist_old".to_string()));
    assert!(alloc.dropped_ids.contains(&"old_hist".to_string()));
    assert!(alloc.dropped_ids.contains(&"low_out".to_string()));

    // SafetyPolicy MUST NEVER be dropped even when it alone exceeds input_limit
    let tight_budget = TokenBudget {
        model: "tiny".to_string(),
        known_context_limit: Some(200),
        input_limit: 100,
        reserved_tokens: Some(100),
        source: BudgetSource::KnownContextRatio,
    };
    let safety_heavy = vec![
        BudgetSegment {
            id: "safety".to_string(),
            priority: ContextSegmentPriority::SafetyPolicy,
            estimated_tokens: 150,
            recency_order: 1,
        },
        BudgetSegment {
            id: "task".to_string(),
            priority: ContextSegmentPriority::TaskInstruction,
            estimated_tokens: 20,
            recency_order: 1,
        },
    ];
    let forced = allocate_token_budget(&tight_budget, &safety_heavy);
    assert!(forced.budget_exceeded_by_safety_policy);
    assert_eq!(forced.included_ids, vec!["safety"]);
    assert_eq!(forced.dropped_ids, vec!["task"]);
    assert_eq!(forced.safety_policy_tokens, 150);

    // Sanity check token estimator on ASCII and Japanese text
    assert_eq!(estimate_tokens(""), 0);
    assert!(estimate_tokens("hello world") > 0);
    assert!(estimate_tokens("セキュリティポリシー") >= 10);
}

#[tokio::test]
async fn test_output_retry_succeeds_on_second_attempt_with_same_native_request() {
    let backend = SequenceMockBackend::new(BackendKind::Ollama, caps_all_supported());
    let registry = CapabilityRegistry::new();

    backend.push_ok_content("not valid json", Vec::new());
    backend.push_ok_content(
        r#"{"command":"ls -la","explanation":"list files"}"#,
        Vec::new(),
    );

    let mut req = ChatCompletionRequest::new("qwen2.5", vec![ChatMessage::user("list files")]);
    req.response_format = Some(ResponseFormat::JsonObject);

    let res = execute_structured_with_capabilities::<TestActionPayload>(
        &backend,
        &registry,
        req.clone(),
        ToolExpectation::Optional,
    )
    .await
    .unwrap();

    assert!(res.output_retried);
    assert_eq!(res.execution_mode, PipelineExecutionMode::Native);
    assert_eq!(res.validated.value.command, "ls -la");
    let sent = backend.sent();
    assert_eq!(sent.len(), 2);
    assert_eq!(sent[0], req);
    assert_eq!(sent[1], req);
}

#[tokio::test]
async fn test_output_retry_caps_at_two_calls_when_both_responses_malformed() {
    let backend = SequenceMockBackend::new(BackendKind::Ollama, caps_all_supported());
    let registry = CapabilityRegistry::new();

    backend.push_ok_content("first bad output", Vec::new());
    backend.push_ok_content("second bad output", Vec::new());
    backend.push_ok_content(
        r#"{"command":"should-never-be-read","explanation":"unused"}"#,
        Vec::new(),
    );

    let mut req = ChatCompletionRequest::new("qwen2.5", vec![ChatMessage::user("list files")]);
    req.response_format = Some(ResponseFormat::JsonObject);

    let err = execute_structured_with_capabilities::<TestActionPayload>(
        &backend,
        &registry,
        req,
        ToolExpectation::Optional,
    )
    .await
    .unwrap_err();

    match err {
        AiBackendError::MalformedModelOutput {
            reason,
            raw_excerpt,
        } => {
            assert_eq!(raw_excerpt, "second bad output");
            assert!(!reason.contains("finish_reason=length"));
        }
        other => panic!("expected MalformedModelOutput, got {other:?}"),
    }
    assert_eq!(backend.sent().len(), 2);
}

#[tokio::test]
async fn test_output_retry_not_triggered_on_valid_first_response() {
    let backend = SequenceMockBackend::new(BackendKind::Ollama, caps_all_supported());
    let registry = CapabilityRegistry::new();

    backend.push_ok_content(r#"{"command":"pwd","explanation":"print dir"}"#, Vec::new());

    let mut req = ChatCompletionRequest::new("qwen2.5", vec![ChatMessage::user("pwd")]);
    req.response_format = Some(ResponseFormat::JsonObject);

    let res = execute_structured_with_capabilities::<TestActionPayload>(
        &backend,
        &registry,
        req,
        ToolExpectation::Optional,
    )
    .await
    .unwrap();

    assert!(!res.output_retried);
    assert_eq!(backend.sent().len(), 1);
}

#[tokio::test]
async fn test_output_retry_annotates_length_finish_reason_from_failing_response() {
    let backend = SequenceMockBackend::new(BackendKind::OpenAiCompatible, caps_all_supported());
    let registry = CapabilityRegistry::new();

    // Case 1: Both attempts truncated with FinishReason::Length -> note must be appended
    backend.push_ok_content_with_finish_reason(
        r#"{"command":"ls"#,
        Vec::new(),
        FinishReason::Length,
    );
    backend.push_ok_content_with_finish_reason(
        r#"{"command":"ls -la""#,
        Vec::new(),
        FinishReason::Length,
    );

    let mut req = ChatCompletionRequest::new("ministral", vec![ChatMessage::user("list")]);
    req.response_format = Some(ResponseFormat::JsonObject);

    let err = execute_structured_with_capabilities::<TestActionPayload>(
        &backend,
        &registry,
        req.clone(),
        ToolExpectation::Optional,
    )
    .await
    .unwrap_err();

    match err {
        AiBackendError::MalformedModelOutput { reason, .. } => {
            assert!(
                reason.ends_with(" [finish_reason=length: output may have been truncated]"),
                "unexpected reason: {reason}"
            );
        }
        other => panic!("expected MalformedModelOutput, got {other:?}"),
    }
    assert_eq!(backend.sent().len(), 2);

    // Case 2: Attempt 1 truncated (Length), Attempt 2 malformed with Stop -> note must NOT be appended
    backend.push_ok_content_with_finish_reason(
        r#"{"command":"ls"#,
        Vec::new(),
        FinishReason::Length,
    );
    backend.push_ok_content_with_finish_reason(
        "plain prose failure",
        Vec::new(),
        FinishReason::Stop,
    );

    let err2 = execute_structured_with_capabilities::<TestActionPayload>(
        &backend,
        &registry,
        req,
        ToolExpectation::Optional,
    )
    .await
    .unwrap_err();

    match err2 {
        AiBackendError::MalformedModelOutput { reason, .. } => {
            assert!(
                !reason.contains("[finish_reason=length: output may have been truncated]"),
                "unexpected length annotation: {reason}"
            );
        }
        other => panic!("expected MalformedModelOutput, got {other:?}"),
    }
    assert_eq!(backend.sent().len(), 4);
}

#[tokio::test]
async fn test_output_retry_resends_text_fallback_request_when_fallback_output_malformed() {
    let backend = SequenceMockBackend::new(BackendKind::OpenAiCompatible, caps_unknown());
    let registry = CapabilityRegistry::new();

    backend.push_ok_content("not json on first fallback attempt", Vec::new());
    backend.push_ok_content(
        r#"{"command":"whoami","explanation":"show user"}"#,
        Vec::new(),
    );

    let req = sample_tool_and_schema_request();
    let res = execute_structured_with_capabilities::<TestActionPayload>(
        &backend,
        &registry,
        req,
        ToolExpectation::Expected,
    )
    .await
    .unwrap();

    assert!(res.output_retried);
    assert_eq!(
        res.execution_mode,
        PipelineExecutionMode::TextFallback {
            reason: TextFallbackReason::BothNotSupported,
            retried_after_native: false,
        }
    );
    assert_eq!(res.validated.value.command, "whoami");
    let sent = backend.sent();
    assert_eq!(sent.len(), 2);
    assert!(sent[0].tools.is_empty());
    assert!(sent[0].response_format.is_none());
    assert!(sent[0].messages[0]
        .content
        .contains("[TEXT-BASED JSON MODE]"));
    assert_eq!(sent[0], sent[1]);
}

#[tokio::test]
async fn test_output_retry_does_not_trigger_on_backend_http_error() {
    let backend = SequenceMockBackend::new(BackendKind::OpenAiCompatible, caps_all_supported());
    let registry = CapabilityRegistry::new();

    // Case 1: Backend error on first attempt -> propagated immediately, no retry
    backend.push_err(AiBackendError::HttpError {
        status: 500,
        body: "internal server error".to_string(),
    });

    let mut req = ChatCompletionRequest::new("qwen2.5", vec![ChatMessage::user("pwd")]);
    req.response_format = Some(ResponseFormat::JsonObject);

    let err = execute_structured_with_capabilities::<TestActionPayload>(
        &backend,
        &registry,
        req.clone(),
        ToolExpectation::Optional,
    )
    .await
    .unwrap_err();
    assert!(matches!(err, AiBackendError::HttpError { status: 500, .. }));
    assert_eq!(backend.sent().len(), 1);

    // Case 2: Backend error during output retry -> propagated immediately without further retry
    backend.push_ok_content("malformed first output", Vec::new());
    backend.push_err(AiBackendError::HttpError {
        status: 502,
        body: "bad gateway".to_string(),
    });

    let err2 = execute_structured_with_capabilities::<TestActionPayload>(
        &backend,
        &registry,
        req,
        ToolExpectation::Optional,
    )
    .await
    .unwrap_err();
    assert!(matches!(
        err2,
        AiBackendError::HttpError { status: 502, .. }
    ));
    assert_eq!(backend.sent().len(), 3);
}
