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
    assert_eq!(
        built.url().as_str(),
        "http://127.0.0.1:1234/v1/models"
    );
    assert_eq!(
        built.headers().get("authorization").unwrap().to_str().unwrap(),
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
    assert!(matches!(list_err, AiBackendError::AuthenticationFailed { .. }));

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

    let mut req = ChatCompletionRequest::new(
        "qwen2.5-coder",
        vec![ChatMessage::user("show current dir")],
    );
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
    assert_eq!(body["response_format"]["json_schema"]["name"], "cmd_response");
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

    transport.push_stream(sse_ok(vec![
        Ok(chunk1),
        Ok(chunk2),
        Ok(chunk3.to_vec()),
    ]));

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
