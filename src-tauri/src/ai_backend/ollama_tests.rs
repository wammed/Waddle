use super::*;
use crate::ai_backend::complete_structured;
use crate::ai_backend::transport::{LocalHttpResponse, LocalHttpStreamResponse};
use crate::ai_backend::types::{SecretString, ToolDefinition};
use futures_util::stream;
use parking_lot::Mutex;
use std::collections::VecDeque;

#[derive(Debug, Clone)]
struct RecordedRequest {
    method: HttpMethod,
    path: String,
    endpoint: String,
    auth: ApiAuth,
    body: Option<serde_json::Value>,
    timeout: Duration,
}

struct MockTransport {
    recorded: Mutex<Vec<RecordedRequest>>,
    json_responses: Mutex<VecDeque<AiResult<LocalHttpResponse>>>,
    stream_responses: Mutex<VecDeque<AiResult<LocalHttpStreamResponse>>>,
}

impl MockTransport {
    fn new() -> Self {
        Self {
            recorded: Mutex::new(Vec::new()),
            json_responses: Mutex::new(VecDeque::new()),
            stream_responses: Mutex::new(VecDeque::new()),
        }
    }

    fn push_json(&self, resp: AiResult<LocalHttpResponse>) {
        self.json_responses.lock().push_back(resp);
    }

    fn push_stream(&self, resp: AiResult<LocalHttpStreamResponse>) {
        self.stream_responses.lock().push_back(resp);
    }

    fn recorded(&self) -> Vec<RecordedRequest> {
        self.recorded.lock().clone()
    }
}

impl LocalHttpTransport for MockTransport {
    fn send_json(&self, request: LocalHttpRequest) -> BoxFuture<'_, AiResult<LocalHttpResponse>> {
        self.recorded.lock().push(RecordedRequest {
            method: request.method,
            path: request.path.as_str().to_string(),
            endpoint: request.endpoint.normalized_base_url(),
            auth: request.auth,
            body: request.body,
            timeout: request.timeout,
        });
        let next = self
            .json_responses
            .lock()
            .pop_front()
            .expect("mock json response queued");
        Box::pin(async move { next })
    }

    fn send_stream(
        &self,
        request: LocalHttpRequest,
    ) -> BoxFuture<'_, AiResult<LocalHttpStreamResponse>> {
        self.recorded.lock().push(RecordedRequest {
            method: request.method,
            path: request.path.as_str().to_string(),
            endpoint: request.endpoint.normalized_base_url(),
            auth: request.auth,
            body: request.body,
            timeout: request.timeout,
        });
        let next = self
            .stream_responses
            .lock()
            .pop_front()
            .expect("mock stream response queued");
        Box::pin(async move { next })
    }
}

fn json_ok(value: serde_json::Value) -> AiResult<LocalHttpResponse> {
    Ok(LocalHttpResponse {
        status: 200,
        body: serde_json::to_vec(&value).unwrap(),
    })
}

fn stream_ok(chunks: Vec<AiResult<Vec<u8>>>) -> AiResult<LocalHttpStreamResponse> {
    Ok(LocalHttpStreamResponse {
        status: 200,
        body_stream: Box::pin(stream::iter(chunks)),
    })
}

#[tokio::test]
async fn test_check_connection_states_and_no_raw_body_leak() {
    let transport = Arc::new(MockTransport::new());
    let adapter = OllamaAdapter::with_transport(
        LocalAiEndpoint::default_ollama(),
        ApiAuth::Bearer(SecretString::new("local-token")),
        transport.clone(),
    );

    // 1. Connected
    transport.push_json(json_ok(serde_json::json!({ "version": "0.5.7" })));
    transport.push_json(json_ok(serde_json::json!({
        "models": [{"name": "llama3.2"}, {"name": "qwen2.5-coder:7b"}]
    })));
    let status = adapter.check_connection().await.unwrap();
    assert_eq!(status.state, ConnectionState::Connected);
    assert_eq!(status.server_version.as_deref(), Some("0.5.7"));
    assert_eq!(status.available_models_count, Some(2));
    assert!(status.error.is_none());

    let reqs = transport.recorded();
    assert_eq!(reqs.len(), 2);
    assert_eq!(reqs[0].method, HttpMethod::Get);
    assert_eq!(reqs[0].path, "/api/version");
    assert_eq!(
        reqs[0].auth,
        ApiAuth::Bearer(SecretString::new("local-token"))
    );
    assert_eq!(reqs[1].method, HttpMethod::Get);
    assert_eq!(reqs[1].path, "/api/tags");
    assert_eq!(reqs[0].endpoint, "http://127.0.0.1:11434");

    // 2. Disconnected
    transport.push_json(Err(AiBackendError::ConnectionFailed {
        reason: "connection refused".to_string(),
    }));
    let disc = adapter.check_connection().await.unwrap();
    assert_eq!(disc.state, ConnectionState::Disconnected);

    // 3. Unauthorized (401)
    transport.push_json(Ok(LocalHttpResponse {
        status: 401,
        body: b"SECRET_STACK_TRACE_SHOULD_NOT_LEAK".to_vec(),
    }));
    let unauth = adapter.check_connection().await.unwrap();
    assert_eq!(unauth.state, ConnectionState::Unauthorized);
    assert!(!unauth
        .error
        .as_deref()
        .unwrap_or("")
        .contains("SECRET_STACK_TRACE_SHOULD_NOT_LEAK"));

    // 4. HTTP 500 must not leak raw server body
    transport.push_json(Ok(LocalHttpResponse {
        status: 500,
        body: b"internal panic at /home/secret/db.sqlite".to_vec(),
    }));
    let err_status = adapter.check_connection().await.unwrap();
    assert_eq!(err_status.state, ConnectionState::Error);
    let err_msg = err_status.error.unwrap();
    assert!(!err_msg.contains("/home/secret/db.sqlite"));
}

#[tokio::test]
async fn test_list_models_and_context_info() {
    let transport = Arc::new(MockTransport::new());
    let adapter = OllamaAdapter::with_transport(
        LocalAiEndpoint::default_ollama(),
        ApiAuth::None,
        transport.clone(),
    );

    transport.push_json(json_ok(serde_json::json!({
        "models": [
            {
                "name": "qwen2.5-coder:7b",
                "model": "qwen2.5-coder:7b",
                "details": {
                    "parameter_size": "7.6B",
                    "quantization_level": "Q4_K_M",
                    "family": "qwen2"
                }
            },
            { "name": "" }
        ]
    })));
    let models = adapter.list_models().await.unwrap();
    assert_eq!(models.len(), 1);
    assert_eq!(models[0].id, "qwen2.5-coder:7b");
    assert_eq!(models[0].parameter_size.as_deref(), Some("7.6B"));
    assert_eq!(models[0].quantization.as_deref(), Some("Q4_K_M"));
    assert_eq!(models[0].owned_by.as_deref(), Some("qwen2"));

    // /api/show with model_info.<arch>.context_length
    transport.push_json(json_ok(serde_json::json!({
        "model_info": {
            "general.architecture": "qwen2",
            "qwen2.context_length": 32768
        }
    })));
    let ctx = adapter
        .model_context_info("qwen2.5-coder:7b")
        .await
        .unwrap();
    assert_eq!(ctx.context_length, Some(32768));
    assert_eq!(ctx.source, ContextInfoSource::BackendApi);

    // /api/show fallback to parameters num_ctx
    transport.push_json(json_ok(serde_json::json!({
        "parameters": "temperature 0.2\nnum_ctx 16384\n"
    })));
    let ctx2 = adapter.model_context_info("custom-model").await.unwrap();
    assert_eq!(ctx2.context_length, Some(16384));
    assert_eq!(ctx2.source, ContextInfoSource::ModelMetadata);

    // /api/show 404 -> ModelNotFound
    transport.push_json(Ok(LocalHttpResponse {
        status: 404,
        body: br#"{"error":"model 'missing' not found"}"#.to_vec(),
    }));
    let err = adapter.model_context_info("missing").await.unwrap_err();
    assert!(matches!(
        err,
        AiBackendError::ModelNotFound { ref model } if model == "missing"
    ));
}

#[tokio::test]
async fn test_chat_completion_and_common_pipeline_integration() {
    let transport = Arc::new(MockTransport::new());
    let adapter = OllamaAdapter::with_transport(
        LocalAiEndpoint::default_ollama(),
        ApiAuth::None,
        transport.clone(),
    );

    transport.push_json(json_ok(serde_json::json!({
        "model": "qwen2.5-coder:7b",
        "message": {
            "role": "assistant",
            "content": "<think>checking</think>\n```json\n{\"command\":\"ls -la\",\"explanation\":\"list files\"}\n```",
            "thinking": "internal field thinking"
        },
        "done": true,
        "done_reason": "stop",
        "prompt_eval_count": 120,
        "eval_count": 35
    })));

    let mut req = ChatCompletionRequest::new(
        "qwen2.5-coder:7b",
        vec![
            ChatMessage::system("system rules"),
            ChatMessage::user("list files"),
        ],
    );
    req.temperature = Some(0.2);
    req.max_tokens = Some(512);
    req.stop = vec!["END".to_string()];
    req.response_format = Some(ResponseFormat::JsonObject);
    req.timeout_ms = Some(1500);

    #[derive(Debug, Deserialize)]
    struct CmdResp {
        command: String,
        explanation: String,
    }

    // Adapter preserves raw content so common pipeline handles <think> and JSON extraction
    let (resp, validated) = complete_structured::<CmdResp>(&adapter, req).await.unwrap();
    assert_eq!(validated.value.command, "ls -la");
    assert_eq!(validated.value.explanation, "list files");
    assert_eq!(validated.sanitized.thinking_blocks, vec!["checking"]);
    assert_eq!(
        resp.reasoning_content.as_deref(),
        Some("internal field thinking")
    );
    assert_eq!(resp.finish_reason, FinishReason::Stop);
    assert_eq!(
        resp.usage,
        Some(TokenUsage {
            prompt_tokens: 120,
            completion_tokens: 35,
            total_tokens: 155
        })
    );

    // Inspect sent Ollama request JSON
    let recorded = transport.recorded();
    assert_eq!(recorded[0].method, HttpMethod::Post);
    assert_eq!(recorded[0].timeout, Duration::from_millis(1500));
    let sent_body = recorded[0].body.as_ref().unwrap();
    assert_eq!(sent_body["model"], "qwen2.5-coder:7b");
    assert_eq!(sent_body["stream"], false);
    assert_eq!(sent_body["format"], "json");
    assert_eq!(sent_body["options"]["num_predict"], 512);
    assert_eq!(sent_body["options"]["stop"][0], "END");
}

#[tokio::test]
async fn test_tool_calling_roundtrip_and_unsupported_error_mapping() {
    let transport = Arc::new(MockTransport::new());
    let adapter = OllamaAdapter::with_transport(
        LocalAiEndpoint::default_ollama(),
        ApiAuth::None,
        transport.clone(),
    );

    transport.push_json(json_ok(serde_json::json!({
        "model": "qwen2.5-coder:7b",
        "message": {
            "role": "assistant",
            "content": "",
            "tool_calls": [
                {
                    "function": {
                        "name": "read_file",
                        "arguments": { "path": "Cargo.toml" }
                    }
                }
            ]
        },
        "done": true,
        "done_reason": "stop"
    })));

    let mut req = ChatCompletionRequest::new(
        "qwen2.5-coder:7b",
        vec![
            ChatMessage::user("inspect Cargo.toml"),
            ChatMessage {
                role: MessageRole::Assistant,
                content: String::new(),
                name: None,
                tool_call_id: None,
                tool_calls: vec![ToolCall {
                    id: "tc_prev".to_string(),
                    name: "pwd".to_string(),
                    arguments_json: "{}".to_string(),
                }],
            },
            ChatMessage::tool_result("tc_prev", Some("pwd".to_string()), "/workspace"),
        ],
    );
    req.tools.push(ToolDefinition {
        name: "read_file".to_string(),
        description: "Reads a file".to_string(),
        parameters_schema: serde_json::json!({
            "type": "object",
            "properties": { "path": { "type": "string" } }
        }),
    });

    let resp = adapter.chat_completion(req.clone()).await.unwrap();
    assert_eq!(resp.finish_reason, FinishReason::ToolCalls);
    assert_eq!(resp.message.tool_calls.len(), 1);
    assert_eq!(resp.message.tool_calls[0].name, "read_file");
    let args: serde_json::Value = resp.message.tool_calls[0].parse_arguments().unwrap();
    assert_eq!(args["path"], "Cargo.toml");

    // Verify tool_name forwarded on Tool role message
    let sent = transport.recorded();
    assert_eq!(
        sent[0].body.as_ref().unwrap()["messages"][2]["tool_name"],
        "pwd"
    );

    // Model rejects tools -> UnsupportedFeature(ToolCalling)
    transport.push_json(Ok(LocalHttpResponse {
        status: 400,
        body: br#"{"error":"registry.ollama.ai/library/gemma2:latest does not support tools"}"#
            .to_vec(),
    }));
    let err = adapter.chat_completion(req.clone()).await.unwrap_err();
    assert!(matches!(
        err,
        AiBackendError::UnsupportedFeature {
            backend: BackendKind::Ollama,
            feature: BackendFeature::ToolCalling,
            ..
        }
    ));

    // Forced ToolChoice::Required -> UnsupportedFeature(ToolCalling) before transport call
    req.tool_choice = Some(ToolChoice::Required);
    let err_forced = adapter.chat_completion(req).await.unwrap_err();
    assert!(matches!(
        err_forced,
        AiBackendError::UnsupportedFeature {
            backend: BackendKind::Ollama,
            feature: BackendFeature::ToolCalling,
            ..
        }
    ));
}

#[tokio::test]
async fn test_stream_chat_ndjson_chunking_utf8_and_tool_calls() {
    let transport = Arc::new(MockTransport::new());
    let adapter = OllamaAdapter::with_transport(
        LocalAiEndpoint::default_ollama(),
        ApiAuth::None,
        transport.clone(),
    );

    // Split a multi-byte UTF-8 character ('あ' = 0xE3 0x81 0x82) and JSON line across TCP chunks
    let line1 = br#"{"model":"qwen2.5-coder:7b","message":{"role":"assistant","content":""#;
    let line1_mid = "あ".as_bytes(); // 3 bytes
    let line1_end = "い\"},\"done\":false}\n".as_bytes();
    let mut part_a = Vec::new();
    part_a.extend_from_slice(line1);
    part_a.extend_from_slice(&line1_mid[..2]);
    let mut part_b = Vec::new();
    part_b.extend_from_slice(&line1_mid[2..]);
    part_b.extend_from_slice(line1_end);

    let line2 = br#"{"model":"qwen2.5-coder:7b","message":{"role":"assistant","content":"","tool_calls":[{"function":{"name":"ls","arguments":{"dir":"."}}}]},"done":false}
{"model":"qwen2.5-coder:7b","message":{"role":"assistant","content":""},"done":true,"done_reason":"stop","prompt_eval_count":10,"eval_count":5}
"#;

    transport.push_stream(stream_ok(vec![Ok(part_a), Ok(part_b), Ok(line2.to_vec())]));

    let req = ChatCompletionRequest::new("qwen2.5-coder:7b", vec![ChatMessage::user("test")]);
    let chat_stream = adapter.stream_chat(req).await.unwrap();
    let collected = chat_stream.collect_response().await.unwrap();

    assert_eq!(collected.message.content, "あい");
    assert_eq!(collected.finish_reason, FinishReason::ToolCalls);
    assert_eq!(collected.message.tool_calls.len(), 1);
    assert_eq!(collected.message.tool_calls[0].name, "ls");
    assert_eq!(
        collected.usage,
        Some(TokenUsage {
            prompt_tokens: 10,
            completion_tokens: 5,
            total_tokens: 15
        })
    );
}

#[tokio::test]
async fn test_stream_chat_interrupted_and_error_lines() {
    let transport = Arc::new(MockTransport::new());
    let adapter = OllamaAdapter::with_transport(
        LocalAiEndpoint::default_ollama(),
        ApiAuth::None,
        transport.clone(),
    );
    let req = ChatCompletionRequest::new("qwen2.5-coder:7b", vec![ChatMessage::user("test")]);

    // 1. Stream ends without done=true -> StreamInterrupted
    transport.push_stream(stream_ok(vec![Ok(
        br#"{"model":"qwen2.5-coder:7b","message":{"role":"assistant","content":"partial"},"done":false}
"#
        .to_vec(),
    )]));
    let err = adapter
        .stream_chat(req.clone())
        .await
        .unwrap()
        .collect_response()
        .await
        .unwrap_err();
    assert!(matches!(
        err,
        AiBackendError::StreamInterrupted {
            received_chunks: 1,
            ..
        }
    ));

    // 2. Trailing incomplete JSON fragment without newline -> StreamProtocolError / StreamInterrupted
    transport.push_stream(stream_ok(vec![Ok(
        br#"{"model":"qwen2.5-coder:7b","message":{"role":"assistant","content":"hi"},"done":false"#
            .to_vec(),
    )]));
    let err_partial = adapter
        .stream_chat(req.clone())
        .await
        .unwrap()
        .collect_response()
        .await
        .unwrap_err();
    assert!(matches!(
        err_partial,
        AiBackendError::StreamProtocolError { .. } | AiBackendError::StreamInterrupted { .. }
    ));

    // 3. NDJSON error line: model not found -> ModelNotFound
    transport.push_stream(stream_ok(vec![Ok(br#"{"error":"model 'ghost' not found"}
"#
    .to_vec())]));
    let err_model = adapter
        .stream_chat(req.clone())
        .await
        .unwrap()
        .collect_response()
        .await
        .unwrap_err();
    assert!(matches!(err_model, AiBackendError::ModelNotFound { .. }));

    // 4. NDJSON error line: tool unsupported -> UnsupportedFeature(ToolCalling)
    transport.push_stream(stream_ok(vec![Ok(
        br#"{"error":"qwen:0.5b does not support tools"}
"#
        .to_vec(),
    )]));
    let err_tools = adapter
        .stream_chat(req.clone())
        .await
        .unwrap()
        .collect_response()
        .await
        .unwrap_err();
    assert!(matches!(
        err_tools,
        AiBackendError::UnsupportedFeature {
            backend: BackendKind::Ollama,
            feature: BackendFeature::ToolCalling,
            ..
        }
    ));

    // 5. HTTP 500 on stream_chat -> sanitized HttpError without leaking raw body
    transport.push_stream(Ok(LocalHttpStreamResponse {
        status: 500,
        body_stream: Box::pin(stream::iter(vec![Ok(b"SENSITIVE_STREAM_TRACE".to_vec())])),
    }));
    let err_http = adapter.stream_chat(req).await.err().unwrap();
    assert!(matches!(
        err_http,
        AiBackendError::HttpError { status: 500, ref body } if !body.contains("SENSITIVE_STREAM_TRACE")
    ));
}

#[tokio::test]
async fn test_timeout_and_403_error_mapping() {
    let transport = Arc::new(MockTransport::new());
    let adapter = OllamaAdapter::with_transport(
        LocalAiEndpoint::default_ollama(),
        ApiAuth::Bearer(SecretString::new("bad-token")),
        transport.clone(),
    );

    // 1. Transport Timeout -> check_connection maps to Disconnected; chat_completion returns Timeout
    transport.push_json(Err(AiBackendError::Timeout {
        phase: "request_send".to_string(),
        timeout_ms: 1500,
    }));
    let conn_timeout = adapter.check_connection().await.unwrap();
    assert_eq!(conn_timeout.state, ConnectionState::Disconnected);

    transport.push_json(Err(AiBackendError::Timeout {
        phase: "request_send".to_string(),
        timeout_ms: 1500,
    }));
    let req = ChatCompletionRequest::new("llama3.2", vec![ChatMessage::user("hi")]);
    let chat_timeout = adapter.chat_completion(req.clone()).await.unwrap_err();
    assert!(matches!(
        chat_timeout,
        AiBackendError::Timeout {
            timeout_ms: 1500,
            ..
        }
    ));

    // 2. HTTP 408 / 504 -> Timeout without raw body leak
    for status in [408u16, 504u16] {
        transport.push_json(Ok(LocalHttpResponse {
            status,
            body: b"INTERNAL_GATEWAY_TRACE".to_vec(),
        }));
        let err = adapter.chat_completion(req.clone()).await.unwrap_err();
        assert!(matches!(err, AiBackendError::Timeout { .. }));
    }

    // 3. HTTP 403 -> Unauthorized in check_connection, AuthenticationFailed in chat_completion & stream_chat
    transport.push_json(Ok(LocalHttpResponse {
        status: 403,
        body: b"SECRET_403_POLICY_BODY".to_vec(),
    }));
    let conn_403 = adapter.check_connection().await.unwrap();
    assert_eq!(conn_403.state, ConnectionState::Unauthorized);
    assert!(!conn_403
        .error
        .as_deref()
        .unwrap_or("")
        .contains("SECRET_403_POLICY_BODY"));

    transport.push_json(Ok(LocalHttpResponse {
        status: 403,
        body: b"SECRET_403_CHAT_BODY".to_vec(),
    }));
    let err_403 = adapter.chat_completion(req.clone()).await.unwrap_err();
    assert!(matches!(
        err_403,
        AiBackendError::AuthenticationFailed { .. }
    ));
    assert!(!err_403.to_string().contains("SECRET_403_CHAT_BODY"));

    transport.push_stream(Ok(LocalHttpStreamResponse {
        status: 403,
        body_stream: Box::pin(stream::iter(vec![Ok(b"SECRET_403_STREAM_BODY".to_vec())])),
    }));
    let stream_403 = adapter.stream_chat(req).await.err().unwrap();
    assert!(matches!(
        stream_403,
        AiBackendError::AuthenticationFailed { .. }
    ));
    assert!(!stream_403.to_string().contains("SECRET_403_STREAM_BODY"));
}

#[tokio::test]
async fn test_default_timeout_is_300s_for_chat_and_stream() {
    let transport = Arc::new(MockTransport::new());
    let adapter = OllamaAdapter::with_transport(
        LocalAiEndpoint::default_ollama(),
        ApiAuth::None,
        transport.clone(),
    );

    transport.push_json(Ok(LocalHttpResponse {
        status: 200,
        body: br#"{"model":"qwen3:8b","message":{"role":"assistant","content":"ok"},"done":true,"done_reason":"stop"}"#.to_vec(),
    }));
    let req = ChatCompletionRequest::new("qwen3:8b", vec![ChatMessage::user("hi")]);
    assert!(req.timeout_ms.is_none());
    adapter.chat_completion(req.clone()).await.unwrap();

    transport.push_stream(Ok(LocalHttpStreamResponse {
        status: 200,
        body_stream: Box::pin(stream::iter(vec![Ok(
            b"{\"model\":\"qwen3:8b\",\"message\":{\"role\":\"assistant\",\"content\":\"ok\"},\"done\":true}\n".to_vec(),
        )])),
    }));
    let mut chat_stream = adapter.stream_chat(req).await.unwrap();
    while chat_stream.next().await.is_some() {}

    let recorded = transport.recorded();
    assert_eq!(recorded.len(), 2);
    assert_eq!(recorded[0].timeout, Duration::from_secs(300));
    assert_eq!(recorded[1].timeout, Duration::from_secs(300));
}

#[tokio::test]
#[ignore = "requires local Ollama server running at 127.0.0.1:11434"]
async fn test_live_ollama_smoke() {
    let adapter = OllamaAdapter::new(LocalAiEndpoint::default_ollama(), ApiAuth::None);
    let conn = adapter.check_connection().await.unwrap();
    assert_eq!(conn.state, ConnectionState::Connected);
    let models = adapter.list_models().await.unwrap();
    assert!(!models.is_empty());

    let model = models
        .iter()
        .find(|m| m.id.contains("nemotron-3.5-bolt-e4b"))
        .unwrap_or(&models[0])
        .id
        .clone();
    let ctx = adapter.model_context_info(&model).await.unwrap();
    assert!(ctx.context_length.is_some());

    let mut req = ChatCompletionRequest::new(
        model.clone(),
        vec![ChatMessage::user("Reply with a single word: pong")],
    );
    req.max_tokens = Some(16);
    req.temperature = Some(0.0);
    let resp = adapter.chat_completion(req.clone()).await.unwrap();
    assert!(!resp.message.content.is_empty() || resp.reasoning_content.is_some());

    let streamed = adapter
        .stream_chat(req)
        .await
        .unwrap()
        .collect_response()
        .await
        .unwrap();
    assert!(!streamed.message.content.is_empty() || streamed.reasoning_content.is_some());
    eprintln!(
        "LIVE_OLLAMA_OK version={:?} model={} ctx={:?} chat_len={} stream_len={}",
        conn.server_version,
        model,
        ctx.context_length,
        resp.message.content.len(),
        streamed.message.content.len()
    );
}
