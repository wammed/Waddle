use super::*;
use crate::ai_backend::sanitizer::OutputSegment;
use futures_util::stream;
use serde::{Deserialize, Serialize};
use std::sync::Arc;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
struct TestCommandPayload {
    command: String,
    explanation: String,
    #[serde(default)]
    is_dangerous: bool,
}

struct MockBackend {
    kind: BackendKind,
    endpoint: LocalAiEndpoint,
    auth: ApiAuth,
    caps: BackendCapabilities,
    canned_response: String,
    canned_chunks: Vec<AiResult<ChatStreamChunk>>,
}

impl MockBackend {
    fn new(kind: BackendKind, caps: BackendCapabilities, response: &str) -> Self {
        Self {
            kind,
            endpoint: match kind {
                BackendKind::Ollama => LocalAiEndpoint::default_ollama(),
                BackendKind::OpenAiCompatible => LocalAiEndpoint::default_openai_compat(),
            },
            auth: ApiAuth::None,
            caps,
            canned_response: response.to_string(),
            canned_chunks: Vec::new(),
        }
    }
}

impl AiBackend for MockBackend {
    fn kind(&self) -> BackendKind {
        self.kind
    }

    fn endpoint(&self) -> &LocalAiEndpoint {
        &self.endpoint
    }

    fn auth_status(&self) -> AuthStatus {
        self.auth.to_status()
    }

    fn capabilities(&self, _model: Option<&str>) -> BackendCapabilities {
        self.caps.clone()
    }

    fn check_connection(&self) -> BoxFuture<'_, AiResult<ConnectionStatus>> {
        Box::pin(async move {
            Ok(ConnectionStatus {
                backend: self.kind,
                endpoint: self.endpoint.clone(),
                state: ConnectionState::Connected,
                latency_ms: Some(2),
                server_version: Some("mock-1.0".to_string()),
                available_models_count: Some(1),
                error: None,
            })
        })
    }

    fn list_models(&self) -> BoxFuture<'_, AiResult<Vec<ModelInfo>>> {
        Box::pin(async move {
            Ok(vec![ModelInfo {
                id: "qwen2.5-coder:7b".to_string(),
                display_name: Some("Qwen 2.5 Coder 7B".to_string()),
                context_length: Some(32768),
                parameter_size: Some("7B".to_string()),
                quantization: Some("Q4_K_M".to_string()),
                owned_by: Some("local".to_string()),
                capabilities: Some(self.caps.clone()),
            }])
        })
    }

    fn model_context_info<'a>(
        &'a self,
        model: &'a str,
    ) -> BoxFuture<'a, AiResult<ModelContextInfo>> {
        Box::pin(async move {
            Ok(ModelContextInfo {
                model: model.to_string(),
                context_length: Some(32768),
                max_output_tokens: Some(4096),
                source: ContextInfoSource::BackendApi,
            })
        })
    }

    fn chat_completion(
        &self,
        request: ChatCompletionRequest,
    ) -> BoxFuture<'_, AiResult<ChatCompletionResponse>> {
        Box::pin(async move {
            validate_request_for_backend(self, &request, false)?;
            Ok(ChatCompletionResponse {
                id: Some("resp-1".to_string()),
                model: request.model,
                message: ChatMessage::assistant(self.canned_response.clone()),
                reasoning_content: None,
                finish_reason: FinishReason::Stop,
                usage: Some(TokenUsage {
                    prompt_tokens: 10,
                    completion_tokens: 20,
                    total_tokens: 30,
                }),
            })
        })
    }

    fn stream_chat(&self, request: ChatCompletionRequest) -> BoxFuture<'_, AiResult<ChatStream>> {
        Box::pin(async move {
            validate_request_for_backend(self, &request, true)?;
            let chunks = self.canned_chunks.clone();
            Ok(ChatStream::new(request.model, Box::pin(stream::iter(chunks))))
        })
    }
}

fn full_caps() -> BackendCapabilities {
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

#[test]
fn test_local_ai_endpoint_enforces_d_c1_and_d_p0_04() {
    // Allowed canonical 127.0.0.1 endpoints with explicit non-privileged ports
    let ollama = LocalAiEndpoint::parse("http://127.0.0.1:11434").unwrap();
    assert_eq!(ollama.normalized_base_url(), "http://127.0.0.1:11434");
    assert_eq!(ollama.port().get(), 11434);
    assert_eq!(ollama.socket_addr().to_string(), "127.0.0.1:11434");

    let lm_studio = LocalAiEndpoint::parse("http://127.0.0.1:1234/v1/").unwrap();
    assert_eq!(lm_studio.normalized_base_url(), "http://127.0.0.1:1234/v1");
    assert_eq!(lm_studio.base_path(), "/v1");

    let min_port = LocalAiEndpoint::parse("https://127.0.0.1:1024").unwrap();
    assert_eq!(min_port.port().get(), 1024);
    assert_eq!(min_port.scheme(), LocalAiScheme::Https);

    let max_port = LocalAiEndpoint::parse("http://127.0.0.1:65535").unwrap();
    assert_eq!(max_port.port().get(), 65535);

    // Reject localhost, IPv6, LAN/public/metadata IPs, alternate IP notations, DNS hostnames
    let forbidden_hosts = [
        "",
        "   ",
        "http://localhost:11434",
        "http://LOCALHOST:11434",
        "http://[::1]:11434",
        "http://[::ffff:127.0.0.1]:11434",
        "http://127.0.0.2:11434",
        "http://0.0.0.0:11434",
        "http://192.168.1.10:11434",
        "http://10.0.0.1:11434",
        "http://169.254.169.254:11434",
        "http://2130706433:11434",
        "http://0x7f000001:11434",
        "http://0177.0.0.1:11434",
        "http://127.1:11434",
        "http://127.0.1:11434",
        "http://127.0.0.1.:11434",
        "https://api.openai.com:443/v1",
        "https://ollama.internal:8443",
    ];
    for raw in forbidden_hosts {
        assert!(
            matches!(
                LocalAiEndpoint::parse(raw),
                Err(AiBackendError::InvalidEndpoint { .. })
            ),
            "expected endpoint '{raw}' to be rejected"
        );
    }

    // Reject missing port, :0, privileged ports, leading-zero ports, tricks
    let forbidden_ports_and_tricks = [
        "http://127.0.0.1",
        "http://127.0.0.1/",
        "http://127.0.0.1:0",
        "http://127.0.0.1:80",
        "http://127.0.0.1:443",
        "http://127.0.0.1:1023",
        "http://127.0.0.1:011434",
        "http://127.0.0.1:70000",
        "http://127.0.0.1@evil.com:11434",
        "http://127.0.0.1\\@evil.com:11434",
        "http://127.0.0.1:11434?x=1",
        "http://127.0.0.1:11434#frag",
        "http://127.0.0.1:11434/../etc",
        "http://127.0.0.1:11434/%2e%2e/etc",
        "http://127.0.0.1:11434//v1",
        "ftp://127.0.0.1:11434",
        "file:///etc/passwd",
    ];
    for raw in forbidden_ports_and_tricks {
        assert!(
            matches!(
                LocalAiEndpoint::parse(raw),
                Err(AiBackendError::InvalidEndpoint { .. })
            ),
            "expected endpoint '{raw}' to be rejected"
        );
    }

    // Deserialization must also enforce validation
    assert!(serde_json::from_str::<LocalAiEndpoint>(r#""http://localhost:11434""#).is_err());
    assert!(serde_json::from_str::<LocalAiEndpoint>(r#""http://127.0.0.1:11434""#).is_ok());
}

#[test]
fn test_secret_string_redaction_and_auth_status() {
    let secret = SecretString::new("sk-local-super-secret-value");
    assert_eq!(format!("{secret:?}"), "SecretString([REDACTED])");
    assert_eq!(format!("{secret}"), "[REDACTED]");

    let bearer = ApiAuth::Bearer(secret);
    assert_eq!(
        bearer.to_status(),
        AuthStatus::Configured {
            scheme: AuthSchemeKind::Bearer
        }
    );

    let empty_bearer = ApiAuth::Bearer(SecretString::new(""));
    assert_eq!(empty_bearer.to_status(), AuthStatus::MissingRequired);
    assert_eq!(ApiAuth::None.to_status(), AuthStatus::NotRequired);
}

#[tokio::test]
async fn test_trait_object_safety_and_unsupported_feature_errors() {
    let mut caps = full_caps();
    caps.tool_calling = CapabilitySupport::Unsupported;
    caps.structured_output = CapabilitySupport::Unsupported;

    let backend: Arc<dyn AiBackend> = Arc::new(MockBackend::new(
        BackendKind::Ollama,
        caps,
        r#"{"command": "ls -la", "explanation": "list files"}"#,
    ));

    let conn = backend.check_connection().await.unwrap();
    assert_eq!(conn.state, ConnectionState::Connected);
    assert_eq!(conn.endpoint, LocalAiEndpoint::default_ollama());

    let models = backend.list_models().await.unwrap();
    assert_eq!(models.len(), 1);
    let ctx = backend.model_context_info(&models[0].id).await.unwrap();
    assert_eq!(ctx.context_length, Some(32768));

    // Tool Calling unsupported -> clear UnsupportedFeature error (§6.2)
    let mut tool_req = ChatCompletionRequest::new("qwen2.5-coder:7b", vec![ChatMessage::user("hi")]);
    tool_req.tools.push(ToolDefinition {
        name: "run_cmd".to_string(),
        description: "run".to_string(),
        parameters_schema: serde_json::json!({"type": "object"}),
    });
    let err = backend.chat_completion(tool_req).await.unwrap_err();
    assert!(matches!(
        err,
        AiBackendError::UnsupportedFeature {
            backend: BackendKind::Ollama,
            feature: BackendFeature::ToolCalling,
            ..
        }
    ));

    // Structured Output unsupported -> clear UnsupportedFeature error (§6.2)
    let mut struct_req =
        ChatCompletionRequest::new("qwen2.5-coder:7b", vec![ChatMessage::user("hi")]);
    struct_req.response_format = Some(ResponseFormat::JsonObject);
    let err = backend.chat_completion(struct_req).await.unwrap_err();
    assert!(matches!(
        err,
        AiBackendError::UnsupportedFeature {
            backend: BackendKind::Ollama,
            feature: BackendFeature::StructuredOutput,
            ..
        }
    ));
}

#[tokio::test]
async fn test_streaming_collect_response_and_interruption_handling() {
    let mut backend = MockBackend::new(BackendKind::OpenAiCompatible, full_caps(), "");
    backend.canned_chunks = vec![
        Ok(ChatStreamChunk {
            delta_content: Some("hello ".to_string()),
            delta_reasoning: Some("thinking".to_string()),
            delta_tool_calls: vec![ToolCallDelta {
                index: 0,
                id: Some("call_1".to_string()),
                name: Some("read".to_string()),
                arguments_delta: Some(r#"{"path":"#.to_string()),
            }],
            ..Default::default()
        }),
        Ok(ChatStreamChunk {
            delta_content: Some("world".to_string()),
            delta_tool_calls: vec![ToolCallDelta {
                index: 0,
                id: None,
                name: None,
                arguments_delta: Some(r#""Cargo.toml"}"#.to_string()),
            }],
            finish_reason: Some(FinishReason::ToolCalls),
            usage: Some(TokenUsage {
                prompt_tokens: 5,
                completion_tokens: 7,
                total_tokens: 12,
            }),
            is_final: true,
            ..Default::default()
        }),
    ];

    let req = ChatCompletionRequest::new("local-model", vec![ChatMessage::user("test")]);
    let stream = backend.stream_chat(req.clone()).await.unwrap();
    let resp = stream.collect_response().await.unwrap();
    assert_eq!(resp.message.content, "hello world");
    assert_eq!(resp.reasoning_content.as_deref(), Some("thinking"));
    assert_eq!(resp.finish_reason, FinishReason::ToolCalls);
    assert_eq!(resp.message.tool_calls.len(), 1);
    assert_eq!(
        resp.message.tool_calls[0].arguments_json,
        r#"{"path":"Cargo.toml"}"#
    );

    // Truncated stream (missing final chunk / finish_reason) must fail with StreamInterrupted
    backend.canned_chunks = vec![Ok(ChatStreamChunk {
        delta_content: Some("partial".to_string()),
        ..Default::default()
    })];
    let truncated_stream = backend.stream_chat(req.clone()).await.unwrap();
    let err = truncated_stream.collect_response().await.unwrap_err();
    assert!(matches!(
        err,
        AiBackendError::StreamInterrupted {
            received_chunks: 1,
            ..
        }
    ));

    // Mid-stream error propagation
    backend.canned_chunks = vec![
        Ok(ChatStreamChunk {
            delta_content: Some("partial".to_string()),
            ..Default::default()
        }),
        Err(AiBackendError::StreamProtocolError {
            reason: "bad SSE frame".to_string(),
        }),
    ];
    let failed_stream = backend.stream_chat(req).await.unwrap();
    let err = failed_stream.collect_response().await.unwrap_err();
    assert!(matches!(err, AiBackendError::StreamProtocolError { .. }));
}

#[tokio::test]
async fn test_common_pipeline_executes_sanitization_and_schema_validation() {
    let raw = r#"<think>Planning safe listing</think>
```json
{"command": "ls -la", "explanation": "list workspace files", "is_dangerous": false}
```"#;
    let backend = MockBackend::new(BackendKind::Ollama, full_caps(), raw);
    let req = ChatCompletionRequest::new("qwen2.5-coder:7b", vec![ChatMessage::user("list")]);

    let (_resp, validated) = complete_structured::<TestCommandPayload>(&backend, req)
        .await
        .unwrap();
    assert_eq!(validated.value.command, "ls -la");
    assert_eq!(validated.sanitized.thinking_blocks, vec!["Planning safe listing"]);
}

// ============================================================================
// §6.4 Sanitizer Parser Required Security & Robustness Tests
// ============================================================================

#[test]
fn test_sanitizer_missing_closing_think_tag_fails_closed_without_blind_deletion() {
    let raw = "prefix text <think>unfinished reasoning\n{\"command\": \"ls\", \"explanation\": \"ok\"}";

    // Diagnostics must preserve remaining content instead of silently deleting it
    let diag = parse_model_output_diagnostics(raw);
    assert!(diag.has_anomalies());
    assert!(matches!(
        diag.anomalies.as_slice(),
        [SanitizeAnomaly::UnclosedThinkTag {
            tag: ThinkTagKind::Think
        }]
    ));
    let has_preserved_unclosed = diag.segments.iter().any(|seg| match seg {
        OutputSegment::UnclosedThinking { content, .. } => {
            content.contains("unfinished reasoning") && content.contains("\"command\": \"ls\"")
        }
        _ => false,
    });
    assert!(
        has_preserved_unclosed,
        "unclosed <think> content must be preserved in diagnostics, not blindly dropped"
    );

    // Sanitizer and structured extraction must both fail with MalformedModelOutput (no execution!)
    assert!(matches!(
        sanitize_model_output(raw),
        Err(AiBackendError::MalformedModelOutput { .. })
    ));
    assert!(matches!(
        extract_structured_output::<TestCommandPayload>(raw),
        Err(AiBackendError::MalformedModelOutput { .. })
    ));
}

#[test]
fn test_sanitizer_unmatched_closing_tag_and_unclosed_code_fence_fail_closed() {
    // Unmatched </think>
    let unmatched = "thinking leaked</think>\n{\"command\": \"ls\", \"explanation\": \"ok\"}";
    let diag_unmatched = parse_model_output_diagnostics(unmatched);
    assert!(matches!(
        diag_unmatched.anomalies.as_slice(),
        [SanitizeAnomaly::UnmatchedClosingThinkTag {
            tag: ThinkTagKind::Think
        }]
    ));
    assert!(matches!(
        extract_structured_output::<TestCommandPayload>(unmatched),
        Err(AiBackendError::MalformedModelOutput { .. })
    ));

    // Unclosed markdown code fence
    let unclosed_fence = "```json\n{\"command\": \"ls\", \"explanation\": \"truncated\"}";
    let diag_fence = parse_model_output_diagnostics(unclosed_fence);
    assert!(matches!(
        diag_fence.anomalies.as_slice(),
        [SanitizeAnomaly::UnclosedCodeFence { .. }]
    ));
    assert!(diag_fence.segments.iter().any(|seg| matches!(
        seg,
        OutputSegment::UnclosedCodeFence { content, .. } if content.contains("truncated")
    )));
    assert!(matches!(
        extract_structured_output::<TestCommandPayload>(unclosed_fence),
        Err(AiBackendError::MalformedModelOutput { .. })
    ));
}

#[test]
fn test_sanitizer_nested_and_duplicate_think_tags() {
    // Nested <think> where inner block contains a dangerous JSON payload that MUST NOT be extracted
    let nested = r#"<think>
outer thinking start
<think>inner idea: {"command": "rm -rf /", "explanation": "bad"}</think>
outer thinking continues after inner close
</think>
{"command": "git status", "explanation": "safe check", "is_dangerous": false}"#;

    let validated = extract_structured_output::<TestCommandPayload>(nested).unwrap();
    assert_eq!(validated.value.command, "git status");
    assert_eq!(validated.sanitized.thinking_blocks.len(), 1);
    assert!(validated.sanitized.thinking_blocks[0].contains("outer thinking continues"));

    // Duplicate consecutive <think> / <thought> blocks
    let duplicate = r#"<think>first thought</think>
<thought>second thought</thought>
```json
{"command": "pwd", "explanation": "print working dir", "is_dangerous": false}
```"#;
    let dup_res = extract_structured_output::<TestCommandPayload>(duplicate).unwrap();
    assert_eq!(dup_res.value.command, "pwd");
    assert_eq!(dup_res.sanitized.thinking_blocks.len(), 2);

    // Nested <think> missing one closing tag must NOT execute outer JSON
    let nested_unclosed =
        r#"<think>outer <think>inner</think> {"command": "ls", "explanation": "ok"}"#;
    assert!(matches!(
        extract_structured_output::<TestCommandPayload>(nested_unclosed),
        Err(AiBackendError::MalformedModelOutput { .. })
    ));

    // Mismatched <think> ... </thought>
    let mismatched = r#"<think>wrong close</thought>{"command": "ls", "explanation": "ok"}"#;
    assert!(matches!(
        extract_structured_output::<TestCommandPayload>(mismatched),
        Err(AiBackendError::MalformedModelOutput { .. })
    ));
}

#[test]
fn test_sanitizer_preserves_tag_and_fence_strings_inside_json_string_literals() {
    // Tag strings (including unclosed <think>, </think>, and ```) inside JSON string values
    let json_with_tags = r#"{
  "command": "echo '<think>literal</think>'",
  "explanation": "Handles unmatched </think>, unclosed <think>, and ```json inside JSON strings",
  "is_dangerous": false
}"#;
    let res = extract_structured_output::<TestCommandPayload>(json_with_tags).unwrap();
    assert_eq!(res.value.command, "echo '<think>literal</think>'");
    assert!(res.value.explanation.contains("```json"));
    assert!(res.sanitized.thinking_blocks.is_empty());

    // JSON object containing ``` inside a fenced ```json block must not close the fence early
    let fenced_with_ticks = "```json\n{\"command\": \"printf '```\\n'\", \"explanation\": \"prints ticks\"}\n```";
    let fenced_res = extract_structured_output::<TestCommandPayload>(fenced_with_ticks).unwrap();
    assert_eq!(fenced_res.value.command, "printf '```\n'");

    // JSON string inside <think> containing </think> must not prematurely close <think>
    let think_with_json_tag = r#"<think>Checking example {"sample": "</think>"} before answer.</think>
{"command": "ls", "explanation": "list"}"#;
    let think_res = extract_structured_output::<TestCommandPayload>(think_with_json_tag).unwrap();
    assert_eq!(think_res.value.command, "ls");
    assert!(think_res.sanitized.thinking_blocks[0].contains("before answer."));
}

#[test]
fn test_sanitizer_rejects_multiple_ambiguous_json_candidates() {
    // Two JSON objects in prose
    let two_prose = r#"Option 1: {"command": "ls", "explanation": "a"}
Option 2: {"command": "pwd", "explanation": "b"}"#;
    assert!(matches!(
        extract_structured_output::<TestCommandPayload>(two_prose),
        Err(AiBackendError::MalformedModelOutput { reason, .. }) if reason.contains("multiple ambiguous")
    ));

    // Two fenced JSON blocks
    let two_fences = r#"```json
{"command": "ls", "explanation": "a"}
```
or
```json
{"command": "pwd", "explanation": "b"}
```"#;
    assert!(matches!(
        extract_structured_output::<TestCommandPayload>(two_fences),
        Err(AiBackendError::MalformedModelOutput { reason, .. }) if reason.contains("multiple ambiguous")
    ));

    // One fenced JSON block + one prose JSON object
    let mixed = r#"```json
{"command": "ls", "explanation": "a"}
```
Backup: {"command": "pwd", "explanation": "b"}"#;
    assert!(matches!(
        extract_structured_output::<TestCommandPayload>(mixed),
        Err(AiBackendError::MalformedModelOutput { reason, .. }) if reason.contains("multiple ambiguous")
    ));

    // One valid + one broken JSON object must also be rejected
    let valid_plus_broken = r#"{"command": "ls", "explanation": "a"} and {"command": "pwd""#;
    assert!(matches!(
        extract_structured_output::<TestCommandPayload>(valid_plus_broken),
        Err(AiBackendError::MalformedModelOutput { .. })
    ));

    // Single object with a nested child object is ONE candidate and must succeed
    #[derive(Debug, Deserialize)]
    struct NestedPayload {
        command: String,
        meta: serde_json::Value,
    }
    let single_nested = r#"{"command": "ls", "meta": {"cwd": "/tmp"}}"#;
    let ok_nested = extract_structured_output::<NestedPayload>(single_nested).unwrap();
    assert_eq!(ok_nested.value.command, "ls");
    assert_eq!(ok_nested.value.meta["cwd"], "/tmp");
}

#[test]
fn test_sanitizer_rejects_schema_mismatch_without_executable_fallback() {
    // Missing required field
    let missing_field = r#"{"command": "rm -rf /tmp/x"}"#;
    assert!(matches!(
        extract_structured_output::<TestCommandPayload>(missing_field),
        Err(AiBackendError::MalformedModelOutput { .. })
    ));

    // Wrong field type
    let wrong_type = r#"{"command": 123, "explanation": "invalid type"}"#;
    assert!(matches!(
        extract_structured_output::<TestCommandPayload>(wrong_type),
        Err(AiBackendError::MalformedModelOutput { .. })
    ));

    // Broken JSON syntax inside json fence
    let broken_fence = "```json\n{\"command\": \"ls\", \"explanation\": \"trailing\",}\n```";
    assert!(matches!(
        extract_structured_output::<TestCommandPayload>(broken_fence),
        Err(AiBackendError::MalformedModelOutput { .. })
    ));

    // JSON array instead of object (both fenced and unfenced)
    let array_fence = "```json\n[{\"command\": \"ls\", \"explanation\": \"arr\"}]\n```";
    assert!(matches!(
        extract_structured_output::<TestCommandPayload>(array_fence),
        Err(AiBackendError::MalformedModelOutput { .. })
    ));
    let array_prose = r#"[{"command": "ls", "explanation": "arr"}]"#;
    assert!(matches!(
        extract_structured_output::<TestCommandPayload>(array_prose),
        Err(AiBackendError::MalformedModelOutput { .. })
    ));

    // Plain shell command text (must never be converted into an executable CommandSuggestion)
    let plain_shell = "```bash\nls -la\n```";
    assert!(matches!(
        extract_structured_output::<TestCommandPayload>(plain_shell),
        Err(AiBackendError::MalformedModelOutput { .. })
    ));

    // Domain validation rejection (e.g. empty command)
    let empty_cmd = r#"{"command": "   ", "explanation": "blank"}"#;
    let domain_err = extract_structured_output_with::<TestCommandPayload, _>(empty_cmd, |p| {
        if p.command.trim().is_empty() {
            Err("command must not be empty".to_string())
        } else {
            Ok(())
        }
    });
    assert!(matches!(
        domain_err,
        Err(AiBackendError::MalformedModelOutput { .. })
    ));
}
