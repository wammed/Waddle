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

fn sse_ok(chunks: Vec<AiResult<Vec<u8>>>) -> AiResult<LocalHttpStreamResponse> {
    Ok(LocalHttpStreamResponse {
        status: 200,
        body_stream: Box::pin(stream::iter(chunks)),
    })
}

#[tokio::test]
async fn test_endpoint_v1_path_normalization_and_auth_forwarding() {
    // 1. Endpoint already ending with /v1 (e.g. LM Studio default http://127.0.0.1:1234/v1)
    let transport_v1 = Arc::new(MockTransport::new());
    let adapter_v1 = OpenAiCompatAdapter::with_transport(
        LocalAiEndpoint::default_openai_compat(),
        ApiAuth::Bearer(SecretString::new("lm-studio-secret")),
        transport_v1.clone(),
    );

    transport_v1.push_json(json_ok(serde_json::json!({
        "object": "list",
        "data": [{ "id": "qwen2.5-coder", "owned_by": "lmstudio" }]
    })));
    let status = adapter_v1.check_connection().await.unwrap();
    assert_eq!(status.state, ConnectionState::Connected);
    assert_eq!(status.available_models_count, Some(1));

    let reqs_v1 = transport_v1.recorded();
    assert_eq!(reqs_v1[0].method, HttpMethod::Get);
    assert_eq!(reqs_v1[0].endpoint, "http://127.0.0.1:1234/v1");
    assert_eq!(reqs_v1[0].path, "/models");
    assert_eq!(
        reqs_v1[0].auth,
        ApiAuth::Bearer(SecretString::new("lm-studio-secret"))
    );

    // 2. Endpoint without /v1 (e.g. llama.cpp server http://127.0.0.1:8080)
    let transport_root = Arc::new(MockTransport::new());
    let adapter_root = OpenAiCompatAdapter::with_transport(
        LocalAiEndpoint::parse("http://127.0.0.1:8080").unwrap(),
        ApiAuth::None,
        transport_root.clone(),
    );
    transport_root.push_json(json_ok(serde_json::json!({
        "object": "list",
        "data": [{ "id": "llama-3.2.gguf" }]
    })));
    let models = adapter_root.list_models().await.unwrap();
    assert_eq!(models.len(), 1);
    assert_eq!(models[0].id, "llama-3.2.gguf");
    assert_eq!(models[0].context_length, None);

    let reqs_root = transport_root.recorded();
    assert_eq!(reqs_root[0].endpoint, "http://127.0.0.1:8080");
    assert_eq!(reqs_root[0].path, "/v1/models");

    // 3. Verify reqwest transport attaches Authorization: Bearer header
    let client = reqwest::Client::new();
    let req = LocalHttpRequest {
        method: HttpMethod::Get,
        endpoint: LocalAiEndpoint::default_openai_compat(),
        path: ApiPath::new_checked("/models"),
        auth: ApiAuth::Bearer(SecretString::new("verify-bearer-token")),
        body: None,
        timeout: Duration::from_secs(5),
    };
    let built = ReqwestLocalTransport::build_request(&client, &req)
        .unwrap()
        .build()
        .unwrap();
    assert_eq!(built.url().as_str(), "http://127.0.0.1:1234/v1/models");
    assert_eq!(
        built
            .headers()
            .get("authorization")
            .unwrap()
            .to_str()
            .unwrap(),
        "Bearer verify-bearer-token"
    );
}

#[tokio::test]
async fn test_connection_auth_and_error_mapping_without_body_leak() {
    let transport = Arc::new(MockTransport::new());
    let adapter = OpenAiCompatAdapter::with_transport(
        LocalAiEndpoint::default_openai_compat(),
        ApiAuth::Bearer(SecretString::new("bad-token")),
        transport.clone(),
    );

    // 401 -> Unauthorized in check_connection, AuthenticationFailed in chat/list
    transport.push_json(Ok(LocalHttpResponse {
        status: 401,
        body: b"INTERNAL_KEY_DUMP_SHOULD_NOT_APPEAR".to_vec(),
    }));
    let unauth = adapter.check_connection().await.unwrap();
    assert_eq!(unauth.state, ConnectionState::Unauthorized);
    assert!(!unauth
        .error
        .as_deref()
        .unwrap_or("")
        .contains("INTERNAL_KEY_DUMP_SHOULD_NOT_APPEAR"));

    transport.push_json(Ok(LocalHttpResponse {
        status: 401,
        body: br#"{"error":{"message":"Incorrect API key provided","type":"invalid_request_error","code":"invalid_api_key"}}"#.to_vec(),
    }));
    let list_err = adapter.list_models().await.unwrap_err();
    assert!(matches!(
        list_err,
        AiBackendError::AuthenticationFailed { .. }
    ));

    // 500 -> Error without raw body leak
    transport.push_json(Ok(LocalHttpResponse {
        status: 500,
        body: b"stacktrace:/home/user/secret".to_vec(),
    }));
    let req = ChatCompletionRequest::new("local-model", vec![ChatMessage::user("hi")]);
    let chat_err = adapter.chat_completion(req).await.unwrap_err();
    assert!(matches!(
        chat_err,
        AiBackendError::HttpError { status: 500, ref body } if !body.contains("/home/user/secret")
    ));

    // model_context_info returns Unknown (no proprietary /props or /api/v0/* calls)
    let ctx = adapter.model_context_info("local-model").await.unwrap();
    assert_eq!(ctx.context_length, None);
    assert_eq!(ctx.source, ContextInfoSource::Unknown);
}

#[tokio::test]
async fn test_chat_completion_structured_output_and_common_pipeline() {
    let transport = Arc::new(MockTransport::new());
    let adapter = OpenAiCompatAdapter::with_transport(
        LocalAiEndpoint::default_openai_compat(),
        ApiAuth::None,
        transport.clone(),
    );

    transport.push_json(json_ok(serde_json::json!({
        "id": "chatcmpl-123",
        "model": "qwen2.5-coder",
        "choices": [{
            "index": 0,
            "message": {
                "role": "assistant",
                "content": "<think>checking</think>\n```json\n{\"command\":\"pwd\",\"explanation\":\"print dir\"}\n```",
                "reasoning_content": "step by step"
            },
            "finish_reason": "stop"
        }],
        "usage": {
            "prompt_tokens": 20,
            "completion_tokens": 15,
            "total_tokens": 35
        }
    })));

    let schema = serde_json::json!({
        "type": "object",
        "properties": {
            "command": { "type": "string" },
            "explanation": { "type": "string" }
        },
        "required": ["command", "explanation"],
        "additionalProperties": false
    });

    let mut req =
        ChatCompletionRequest::new("qwen2.5-coder", vec![ChatMessage::user("show current dir")]);
    req.temperature = Some(0.1);
    req.max_tokens = Some(256);
    req.timeout_ms = Some(2500);
    req.response_format = Some(ResponseFormat::JsonSchema {
        name: "cmd_response".to_string(),
        description: Some("Command suggestion".to_string()),
        schema: schema.clone(),
        strict: true,
    });

    #[derive(Debug, Deserialize)]
    struct CmdResp {
        command: String,
        explanation: String,
    }

    let (resp, validated) = complete_structured::<CmdResp>(&adapter, req.clone())
        .await
        .unwrap();
    assert_eq!(validated.value.command, "pwd");
    assert_eq!(validated.value.explanation, "print dir");
    assert_eq!(validated.sanitized.thinking_blocks, vec!["checking"]);
    assert_eq!(resp.id.as_deref(), Some("chatcmpl-123"));
    assert_eq!(resp.reasoning_content.as_deref(), Some("step by step"));
    assert_eq!(resp.finish_reason, FinishReason::Stop);
    assert_eq!(
        resp.usage,
        Some(TokenUsage {
            prompt_tokens: 20,
            completion_tokens: 15,
            total_tokens: 35
        })
    );

    let recorded = transport.recorded();
    assert_eq!(recorded[0].method, HttpMethod::Post);
    assert_eq!(recorded[0].path, "/chat/completions");
    assert_eq!(recorded[0].timeout, Duration::from_millis(2500));
    let body = recorded[0].body.as_ref().unwrap();
    assert_eq!(body["stream"], false);
    assert_eq!(body["response_format"]["type"], "json_schema");
    assert_eq!(
        body["response_format"]["json_schema"]["name"],
        "cmd_response"
    );
    assert_eq!(body["response_format"]["json_schema"]["strict"], true);

    // Unsupported structured output -> UnsupportedFeature(StructuredOutput), no fallback
    transport.push_json(Ok(LocalHttpResponse {
        status: 400,
        body: br#"{"error":{"message":"response_format json_schema is not supported by this server"}}"#.to_vec(),
    }));
    let err = adapter.chat_completion(req).await.unwrap_err();
    assert!(matches!(
        err,
        AiBackendError::UnsupportedFeature {
            backend: BackendKind::OpenAiCompatible,
            feature: BackendFeature::StructuredOutput,
            ..
        }
    ));
}

#[tokio::test]
async fn test_tool_calling_roundtrip_and_unsupported_mapping() {
    let transport = Arc::new(MockTransport::new());
    let adapter = OpenAiCompatAdapter::with_transport(
        LocalAiEndpoint::default_openai_compat(),
        ApiAuth::None,
        transport.clone(),
    );

    transport.push_json(json_ok(serde_json::json!({
        "id": "chatcmpl-tools",
        "model": "qwen2.5-coder",
        "choices": [{
            "message": {
                "role": "assistant",
                "content": null,
                "tool_calls": [{
                    "id": "call_abc",
                    "type": "function",
                    "function": {
                        "name": "read_file",
                        "arguments": "{\"path\":\"Cargo.toml\"}"
                    }
                }]
            },
            "finish_reason": "tool_calls"
        }]
    })));

    let mut req = ChatCompletionRequest::new(
        "qwen2.5-coder",
        vec![
            ChatMessage::user("read Cargo.toml"),
            ChatMessage {
                role: MessageRole::Assistant,
                content: String::new(),
                name: None,
                tool_call_id: None,
                tool_calls: vec![ToolCall {
                    id: "call_0".to_string(),
                    name: "pwd".to_string(),
                    arguments_json: "{}".to_string(),
                }],
            },
            ChatMessage::tool_result("call_0", Some("pwd".to_string()), "/workspace"),
        ],
    );
    req.tools.push(ToolDefinition {
        name: "read_file".to_string(),
        description: "Reads a file".to_string(),
        parameters_schema: serde_json::json!({ "type": "object" }),
    });
    req.tool_choice = Some(ToolChoice::Function {
        name: "read_file".to_string(),
    });

    let resp = adapter.chat_completion(req.clone()).await.unwrap();
    assert_eq!(resp.finish_reason, FinishReason::ToolCalls);
    assert_eq!(resp.message.tool_calls.len(), 1);
    assert_eq!(resp.message.tool_calls[0].id, "call_abc");
    assert_eq!(resp.message.tool_calls[0].name, "read_file");
    let args: serde_json::Value = resp.message.tool_calls[0].parse_arguments().unwrap();
    assert_eq!(args["path"], "Cargo.toml");

    let recorded = transport.recorded();
    let sent_body = recorded[0].body.as_ref().unwrap();
    assert_eq!(sent_body["tool_choice"]["type"], "function");
    assert_eq!(sent_body["tool_choice"]["function"]["name"], "read_file");
    assert_eq!(sent_body["messages"][2]["tool_call_id"], "call_0");

    // Server does not support tools -> UnsupportedFeature(ToolCalling)
    transport.push_json(Ok(LocalHttpResponse {
        status: 400,
        body: br#"{"error":{"message":"This model does not support tools"}}"#.to_vec(),
    }));
    let err = adapter.chat_completion(req).await.unwrap_err();
    assert!(matches!(
        err,
        AiBackendError::UnsupportedFeature {
            backend: BackendKind::OpenAiCompatible,
            feature: BackendFeature::ToolCalling,
            ..
        }
    ));
}

#[tokio::test]
async fn test_sse_stream_chat_utf8_comments_and_tool_call_delta_assembly() {
    let transport = Arc::new(MockTransport::new());
    let adapter = OpenAiCompatAdapter::with_transport(
        LocalAiEndpoint::default_openai_compat(),
        ApiAuth::Bearer(SecretString::new("sse-token")),
        transport.clone(),
    );

    // Split multi-byte UTF-8 character across SSE byte chunks + include SSE comment & CRLF
    let prefix = b": keep-alive\r\n\r\ndata: {\"choices\":[{\"delta\":{\"role\":\"assistant\",\"content\":\"";
    let utf8_char = "あ".as_bytes(); // 3 bytes
    let suffix = "\"}}]}\r\n\r\n".as_bytes();

    let mut chunk1 = Vec::new();
    chunk1.extend_from_slice(prefix);
    chunk1.extend_from_slice(&utf8_char[..2]);

    let mut chunk2 = Vec::new();
    chunk2.extend_from_slice(&utf8_char[2..]);
    chunk2.extend_from_slice(suffix);

    let chunk3 = br#"data: {"choices":[{"delta":{"tool_calls":[{"index":0,"id":"call_1","type":"function","function":{"name":"read_file","arguments":""}}]}}]}

data: {"choices":[{"delta":{"tool_calls":[{"index":0,"function":{"arguments":"{\"path\":"}}]}}]}

data: {"choices":[{"delta":{"tool_calls":[{"index":0,"function":{"arguments":"\"README.md\"}"}}]}}]}

data: {"choices":[{"delta":{},"finish_reason":"tool_calls"}],"usage":{"prompt_tokens":10,"completion_tokens":8,"total_tokens":18}}

data: [DONE]

"#;

    transport.push_stream(sse_ok(vec![Ok(chunk1), Ok(chunk2), Ok(chunk3.to_vec())]));

    let req = ChatCompletionRequest::new("qwen2.5-coder", vec![ChatMessage::user("stream")]);
    let stream = adapter.stream_chat(req).await.unwrap();
    let collected = stream.collect_response().await.unwrap();

    assert_eq!(collected.message.content, "あ");
    assert_eq!(collected.finish_reason, FinishReason::ToolCalls);
    assert_eq!(collected.message.tool_calls.len(), 1);
    assert_eq!(collected.message.tool_calls[0].id, "call_1");
    assert_eq!(collected.message.tool_calls[0].name, "read_file");
    assert_eq!(
        collected.message.tool_calls[0].arguments_json,
        r#"{"path":"README.md"}"#
    );
    assert_eq!(
        collected.usage,
        Some(TokenUsage {
            prompt_tokens: 10,
            completion_tokens: 8,
            total_tokens: 18
        })
    );
}

#[tokio::test]
async fn test_sse_stream_missing_done_and_invalid_lines() {
    let transport = Arc::new(MockTransport::new());
    let adapter = OpenAiCompatAdapter::with_transport(
        LocalAiEndpoint::default_openai_compat(),
        ApiAuth::None,
        transport.clone(),
    );
    let req = ChatCompletionRequest::new("qwen2.5-coder", vec![ChatMessage::user("stream")]);

    // 1. Missing [DONE] even after finish_reason -> StreamInterrupted
    transport.push_stream(sse_ok(vec![Ok(
        br#"data: {"choices":[{"delta":{"content":"partial"},"finish_reason":"stop"}]}

"#
        .to_vec(),
    )]));
    let err_missing_done = adapter
        .stream_chat(req.clone())
        .await
        .unwrap()
        .collect_response()
        .await
        .unwrap_err();
    assert!(matches!(
        err_missing_done,
        AiBackendError::StreamInterrupted { .. }
    ));

    // 2. Non-SSE garbage line -> StreamProtocolError
    transport.push_stream(sse_ok(vec![Ok(b"<html>bad gateway</html>\n\n".to_vec())]));
    let err_bad_sse = adapter
        .stream_chat(req.clone())
        .await
        .unwrap()
        .collect_response()
        .await
        .unwrap_err();
    assert!(matches!(
        err_bad_sse,
        AiBackendError::StreamProtocolError { .. }
    ));

    // 3. Invalid JSON after data: -> StreamProtocolError
    transport.push_stream(sse_ok(vec![Ok(b"data: {not-json}\n\n".to_vec())]));
    let err_bad_json = adapter
        .stream_chat(req.clone())
        .await
        .unwrap()
        .collect_response()
        .await
        .unwrap_err();
    assert!(matches!(
        err_bad_json,
        AiBackendError::StreamProtocolError { .. }
    ));

    // 4. HTTP 401 on stream_chat -> AuthenticationFailed
    transport.push_stream(Ok(LocalHttpStreamResponse {
        status: 401,
        body_stream: Box::pin(stream::iter(vec![Ok(b"SECRET_BEARER_HINT".to_vec())])),
    }));
    let err_auth = adapter.stream_chat(req).await.err().unwrap();
    assert!(matches!(
        err_auth,
        AiBackendError::AuthenticationFailed { .. }
    ));
}

#[tokio::test]
async fn test_sse_stream_error_events_and_error_json_lines() {
    let transport = Arc::new(MockTransport::new());
    let adapter = OpenAiCompatAdapter::with_transport(
        LocalAiEndpoint::default_openai_compat(),
        ApiAuth::None,
        transport.clone(),
    );
    let req = ChatCompletionRequest::new("qwen2.5-coder", vec![ChatMessage::user("stream")]);

    // 1. SSE `event: error` with OpenAI JSON error payload -> AuthenticationFailed
    transport.push_stream(sse_ok(vec![Ok(
        b"event: error\ndata: {\"error\":{\"message\":\"Invalid key\",\"type\":\"authentication_error\"}}\n\n"
            .to_vec(),
    )]));
    let err_event_auth = adapter
        .stream_chat(req.clone())
        .await
        .unwrap()
        .collect_response()
        .await
        .unwrap_err();
    assert!(matches!(
        err_event_auth,
        AiBackendError::AuthenticationFailed { .. }
    ));

    // 2. Standard SSE `data:` containing JSON `{"error": ...}` -> ModelNotFound
    transport.push_stream(sse_ok(vec![Ok(
        b"data: {\"error\":{\"message\":\"Missing model\",\"code\":\"model_not_found\"}}\n\n"
            .to_vec(),
    )]));
    let err_json_model = adapter
        .stream_chat(req.clone())
        .await
        .unwrap()
        .collect_response()
        .await
        .unwrap_err();
    assert!(matches!(
        err_json_model,
        AiBackendError::ModelNotFound { .. }
    ));

    // 3. SSE `event: error` with non-JSON payload -> StreamProtocolError
    transport.push_stream(sse_ok(vec![Ok(
        b"event: error\ndata: unexpected upstream termination\n\n".to_vec(),
    )]));
    let err_event_proto = adapter
        .stream_chat(req)
        .await
        .unwrap()
        .collect_response()
        .await
        .unwrap_err();
    assert!(matches!(
        err_event_proto,
        AiBackendError::StreamProtocolError { .. }
    ));
}

#[tokio::test]
async fn test_timeout_and_403_error_mapping() {
    use tokio::io::AsyncReadExt;

    let transport = Arc::new(MockTransport::new());
    let adapter = OpenAiCompatAdapter::with_transport(
        LocalAiEndpoint::default_openai_compat(),
        ApiAuth::Bearer(SecretString::new("bad-token")),
        transport.clone(),
    );

    // 1. Transport Timeout -> check_connection maps to Disconnected; chat_completion returns Timeout
    transport.push_json(Err(AiBackendError::Timeout {
        phase: "request_send".to_string(),
        timeout_ms: 2000,
    }));
    let conn_timeout = adapter.check_connection().await.unwrap();
    assert_eq!(conn_timeout.state, ConnectionState::Disconnected);

    transport.push_json(Err(AiBackendError::Timeout {
        phase: "request_send".to_string(),
        timeout_ms: 2000,
    }));
    let req = ChatCompletionRequest::new("local-model", vec![ChatMessage::user("hi")]);
    let chat_timeout = adapter.chat_completion(req.clone()).await.unwrap_err();
    assert!(matches!(
        chat_timeout,
        AiBackendError::Timeout {
            timeout_ms: 2000,
            ..
        }
    ));

    // 2. HTTP 408 / 504 -> Timeout
    for status in [408u16, 504u16] {
        transport.push_json(Ok(LocalHttpResponse {
            status,
            body: b"GATEWAY_TIMEOUT_STACK".to_vec(),
        }));
        let err = adapter.chat_completion(req.clone()).await.unwrap_err();
        assert!(matches!(err, AiBackendError::Timeout { .. }));
    }

    // 3. HTTP 403 -> Unauthorized in check_connection, AuthenticationFailed in list_models/stream_chat without raw leak
    transport.push_json(Ok(LocalHttpResponse {
        status: 403,
        body: b"SECRET_FORBIDDEN_DUMP".to_vec(),
    }));
    let conn_403 = adapter.check_connection().await.unwrap();
    assert_eq!(conn_403.state, ConnectionState::Unauthorized);
    assert!(!conn_403
        .error
        .as_deref()
        .unwrap_or("")
        .contains("SECRET_FORBIDDEN_DUMP"));

    transport.push_json(Ok(LocalHttpResponse {
        status: 403,
        body: b"SECRET_FORBIDDEN_MODELS".to_vec(),
    }));
    let list_403 = adapter.list_models().await.unwrap_err();
    assert!(matches!(
        list_403,
        AiBackendError::AuthenticationFailed { .. }
    ));
    assert!(!list_403.to_string().contains("SECRET_FORBIDDEN_MODELS"));

    transport.push_stream(Ok(LocalHttpStreamResponse {
        status: 403,
        body_stream: Box::pin(stream::iter(vec![Ok(b"SECRET_FORBIDDEN_STREAM".to_vec())])),
    }));
    let stream_403 = adapter.stream_chat(req.clone()).await.err().unwrap();
    assert!(matches!(
        stream_403,
        AiBackendError::AuthenticationFailed { .. }
    ));

    // 4. Real ReqwestLocalTransport timeout against a slow local 127.0.0.1 TCP listener
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let server = tokio::spawn(async move {
        if let Ok((mut sock, _)) = listener.accept().await {
            let mut buf = [0u8; 512];
            let _ = sock.read(&mut buf).await;
            tokio::time::sleep(Duration::from_millis(250)).await;
        }
    });

    let slow_ep = LocalAiEndpoint::parse(&format!("http://127.0.0.1:{port}/v1")).unwrap();
    let real_adapter = OpenAiCompatAdapter::new(slow_ep, ApiAuth::None);
    let mut fast_timeout_req = req;
    fast_timeout_req.timeout_ms = Some(40);
    let real_timeout = real_adapter
        .chat_completion(fast_timeout_req)
        .await
        .unwrap_err();
    assert!(matches!(
        real_timeout,
        AiBackendError::Timeout { timeout_ms: 40, .. }
    ));
    server.abort();
}

#[tokio::test]
async fn test_default_timeout_is_300s_for_chat_and_stream() {
    let transport = Arc::new(MockTransport::new());
    let adapter = OpenAiCompatAdapter::with_transport(
        LocalAiEndpoint::parse("http://127.0.0.1:1234/v1").unwrap(),
        ApiAuth::None,
        transport.clone(),
    );

    transport.push_json(Ok(LocalHttpResponse {
        status: 200,
        body: br#"{"id":"c1","model":"local","choices":[{"index":0,"message":{"role":"assistant","content":"ok"},"finish_reason":"stop"}]}"#.to_vec(),
    }));
    let req = ChatCompletionRequest::new("local", vec![ChatMessage::user("hi")]);
    assert!(req.timeout_ms.is_none());
    adapter.chat_completion(req.clone()).await.unwrap();

    transport.push_stream(Ok(LocalHttpStreamResponse {
        status: 200,
        body_stream: Box::pin(stream::iter(vec![Ok(
            b"data: {\"id\":\"c1\",\"model\":\"local\",\"choices\":[{\"index\":0,\"delta\":{\"content\":\"ok\"},\"finish_reason\":\"stop\"}]}\n\ndata: [DONE]\n\n".to_vec(),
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
#[ignore = "requires local llama-server running at 127.0.0.1:9931"]
async fn test_live_llama_server_smoke() {
    let ep = LocalAiEndpoint::parse("http://127.0.0.1:9931").unwrap();
    let adapter = OpenAiCompatAdapter::new(ep, ApiAuth::None);

    let conn = adapter.check_connection().await.unwrap();
    eprintln!("LLAMA_CONN: {:?}", conn);
    assert_eq!(conn.state, ConnectionState::Connected);

    let models = adapter.list_models().await.unwrap();
    eprintln!("LLAMA_MODELS: {:?}", models);
    assert!(!models.is_empty());

    let model = models
        .iter()
        .find(|m| m.id.contains("gemma-3-270m"))
        .unwrap_or(&models[0])
        .id
        .clone();

    let mut chat_req = ChatCompletionRequest::new(
        model.clone(),
        vec![ChatMessage::user("Reply with one word: pong")],
    );
    chat_req.max_tokens = Some(16);
    chat_req.temperature = Some(0.0);
    let chat_resp = adapter.chat_completion(chat_req.clone()).await;
    eprintln!("LLAMA_CHAT: {:?}", chat_resp);
    assert!(chat_resp.is_ok());

    let stream_res = adapter
        .stream_chat(chat_req)
        .await
        .unwrap()
        .collect_response()
        .await;
    eprintln!("LLAMA_STREAM: {:?}", stream_res);
    assert!(stream_res.is_ok());

    // Structured output probe (json_object)
    let mut json_obj_req = ChatCompletionRequest::new(
        model.clone(),
        vec![ChatMessage::user("Return JSON {\"ok\": true}")],
    );
    json_obj_req.max_tokens = Some(32);
    json_obj_req.temperature = Some(0.0);
    json_obj_req.response_format = Some(ResponseFormat::JsonObject);
    let json_obj_res = adapter.chat_completion(json_obj_req).await;
    eprintln!("LLAMA_JSON_OBJECT: {:?}", json_obj_res);

    // Structured output probe (json_schema)
    let mut json_schema_req = ChatCompletionRequest::new(
        model.clone(),
        vec![ChatMessage::user("Return JSON with ok=true")],
    );
    json_schema_req.max_tokens = Some(32);
    json_schema_req.temperature = Some(0.0);
    json_schema_req.response_format = Some(ResponseFormat::JsonSchema {
        name: "ping_schema".to_string(),
        description: None,
        schema: serde_json::json!({
            "type": "object",
            "properties": { "ok": { "type": "boolean" } },
            "required": ["ok"],
            "additionalProperties": false
        }),
        strict: true,
    });
    let json_schema_res = adapter.chat_completion(json_schema_req).await;
    eprintln!("LLAMA_JSON_SCHEMA: {:?}", json_schema_res);

    // Tool calling probe
    let mut tool_req = ChatCompletionRequest::new(
        model,
        vec![ChatMessage::user("Check current directory using pwd tool")],
    );
    tool_req.max_tokens = Some(48);
    tool_req.temperature = Some(0.0);
    tool_req.tools.push(ToolDefinition {
        name: "pwd".to_string(),
        description: "Print working directory".to_string(),
        parameters_schema: serde_json::json!({ "type": "object", "properties": {} }),
    });
    let tool_res = adapter.chat_completion(tool_req).await;
    eprintln!("LLAMA_TOOL_CALLING: {:?}", tool_res);
}

#[tokio::test]
#[ignore = "requires local LM Studio server running at 127.0.0.1:1234"]
async fn test_live_lm_studio_smoke() {
    // 1. Without /v1 suffix
    let ep_root = LocalAiEndpoint::parse("http://127.0.0.1:1234").unwrap();
    let adapter_root = OpenAiCompatAdapter::new(ep_root, ApiAuth::None);
    let conn_root = adapter_root.check_connection().await.unwrap();
    eprintln!("LMS_CONN_ROOT: {:?}", conn_root);
    assert_eq!(conn_root.state, ConnectionState::Connected);
    let models_root = adapter_root.list_models().await.unwrap();
    eprintln!("LMS_MODELS_ROOT: {:?}", models_root);
    assert!(!models_root.is_empty());

    // 2. With /v1 suffix
    let ep_v1 = LocalAiEndpoint::parse("http://127.0.0.1:1234/v1").unwrap();
    let adapter_v1 = OpenAiCompatAdapter::new(ep_v1, ApiAuth::None);
    let conn_v1 = adapter_v1.check_connection().await.unwrap();
    eprintln!("LMS_CONN_V1: {:?}", conn_v1);
    assert_eq!(conn_v1.state, ConnectionState::Connected);
    let models_v1 = adapter_v1.list_models().await.unwrap();
    eprintln!("LMS_MODELS_V1: {:?}", models_v1);
    assert_eq!(models_root.len(), models_v1.len());

    // 3. Attempt chat_completion on loaded embedding model and record error/outcome
    let model = models_v1
        .iter()
        .find(|m| m.id.contains("nomic-embed"))
        .unwrap_or(&models_v1[0])
        .id
        .clone();
    let mut req = ChatCompletionRequest::new(model, vec![ChatMessage::user("hi")]);
    req.max_tokens = Some(8);
    let chat_attempt = adapter_v1.chat_completion(req).await;
    eprintln!("LMS_CHAT_EMBEDDING_ATTEMPT: {:?}", chat_attempt);
}
