use crate::ai_backend::error::{AiBackendError, AiResult, BackendFeature, BackendKind};
use crate::ai_backend::transport::{
    ApiPath, HttpMethod, LocalHttpRequest, LocalHttpTransport, ReqwestLocalTransport,
    TransportByteStream,
};
use crate::ai_backend::types::{
    ApiAuth, AuthStatus, BackendCapabilities, CapabilitySupport, ChatCompletionRequest,
    ChatCompletionResponse, ChatMessage, ChatStream, ChatStreamChunk, ConnectionState,
    ConnectionStatus, ContextInfoSource, FinishReason, LocalAiEndpoint, MessageRole,
    ModelContextInfo, ModelInfo, ResponseFormat, TokenUsage, ToolCall, ToolCallDelta, ToolChoice,
};
use crate::ai_backend::{validate_request_for_backend, AiBackend};
use futures_util::future::BoxFuture;
use futures_util::{stream, StreamExt};
use serde::Deserialize;
use std::sync::Arc;
use std::time::{Duration, Instant};

const V1_MODELS_PATH: ApiPath = ApiPath::new_checked("/v1/models");
const MODELS_PATH: ApiPath = ApiPath::new_checked("/models");
const V1_CHAT_COMPLETIONS_PATH: ApiPath = ApiPath::new_checked("/v1/chat/completions");
const CHAT_COMPLETIONS_PATH: ApiPath = ApiPath::new_checked("/chat/completions");

const DEFAULT_OPENAI_TIMEOUT: Duration = Duration::from_secs(60);
const HEALTH_CHECK_TIMEOUT: Duration = Duration::from_secs(5);
const MAX_SSE_LINE_BYTES: usize = 1024 * 1024;
const MAX_SSE_EVENT_BYTES: usize = 2 * 1024 * 1024;
const MAX_STREAM_ERROR_BODY_BYTES: usize = 8 * 1024;

/// OpenAI-compatible API Adapter (`/v1/models`, `/v1/chat/completions`) (§6.3, Step 3.3).
///
/// Serves llama.cpp, LM Studio, and other local OpenAI-compatible servers without
/// vendor-specific proprietary endpoints (`/props`, `/api/v0/*`).
/// Output sanitization stays strictly in the Step 3.1 common pipeline.
pub struct OpenAiCompatAdapter {
    endpoint: LocalAiEndpoint,
    auth: ApiAuth,
    transport: Arc<dyn LocalHttpTransport>,
    default_timeout: Duration,
}

impl OpenAiCompatAdapter {
    /// Creates an `OpenAiCompatAdapter` backed by the default local `reqwest` transport.
    pub fn new(endpoint: LocalAiEndpoint, auth: ApiAuth) -> Self {
        Self::with_transport(endpoint, auth, Arc::new(ReqwestLocalTransport::new()))
    }

    /// Creates an `OpenAiCompatAdapter` with an injectable `LocalHttpTransport`.
    pub fn with_transport(
        endpoint: LocalAiEndpoint,
        auth: ApiAuth,
        transport: Arc<dyn LocalHttpTransport>,
    ) -> Self {
        Self {
            endpoint,
            auth,
            transport,
            default_timeout: DEFAULT_OPENAI_TIMEOUT,
        }
    }

    pub fn with_timeout(mut self, timeout: Duration) -> Self {
        if !timeout.is_zero() {
            self.default_timeout = timeout;
        }
        self
    }

    fn endpoint_has_v1_suffix(&self) -> bool {
        let base = self.endpoint.base_path();
        base == "/v1" || base.ends_with("/v1")
    }

    fn models_path(&self) -> ApiPath {
        if self.endpoint_has_v1_suffix() {
            MODELS_PATH
        } else {
            V1_MODELS_PATH
        }
    }

    fn chat_completions_path(&self) -> ApiPath {
        if self.endpoint_has_v1_suffix() {
            CHAT_COMPLETIONS_PATH
        } else {
            V1_CHAT_COMPLETIONS_PATH
        }
    }

    fn request_timeout(&self, req: &ChatCompletionRequest) -> Duration {
        req.timeout_ms
            .map(Duration::from_millis)
            .unwrap_or(self.default_timeout)
    }

    fn build_http_request(
        &self,
        method: HttpMethod,
        path: ApiPath,
        body: Option<serde_json::Value>,
        timeout: Duration,
    ) -> LocalHttpRequest {
        LocalHttpRequest {
            method,
            endpoint: self.endpoint.clone(),
            path,
            auth: self.auth.clone(),
            body,
            timeout,
        }
    }
}

impl AiBackend for OpenAiCompatAdapter {
    fn kind(&self) -> BackendKind {
        BackendKind::OpenAiCompatible
    }

    fn endpoint(&self) -> &LocalAiEndpoint {
        &self.endpoint
    }

    fn auth_status(&self) -> AuthStatus {
        self.auth.to_status()
    }

    fn capabilities(&self, _model: Option<&str>) -> BackendCapabilities {
        // Static capabilities only; dynamic probing and fallbacks are Step 3.5.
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

    fn check_connection(&self) -> BoxFuture<'_, AiResult<ConnectionStatus>> {
        Box::pin(async move {
            let started = Instant::now();
            let req = self.build_http_request(
                HttpMethod::Get,
                self.models_path(),
                None,
                HEALTH_CHECK_TIMEOUT,
            );

            match self.transport.send_json(req).await {
                Ok(resp) if (200..300).contains(&resp.status) => {
                    let parsed: OpenAiModelsResponse =
                        match serde_json::from_slice(&resp.body) {
                            Ok(v) => v,
                            Err(_) => {
                                let err = AiBackendError::InvalidBackendResponse {
                                    reason: "failed to decode /v1/models response".to_string(),
                                };
                                return Ok(connection_status_from_error(
                                    self.endpoint.clone(),
                                    started.elapsed(),
                                    &err,
                                ));
                            }
                        };
                    let count = parsed
                        .data
                        .into_iter()
                        .filter(|m| !m.id.trim().is_empty())
                        .count();
                    Ok(ConnectionStatus {
                        backend: BackendKind::OpenAiCompatible,
                        endpoint: self.endpoint.clone(),
                        state: ConnectionState::Connected,
                        latency_ms: Some(
                            started.elapsed().as_millis().min(u64::MAX as u128) as u64,
                        ),
                        server_version: None,
                        available_models_count: Some(count),
                        error: None,
                    })
                }
                Ok(resp) => {
                    let mapped = map_http_error(resp.status, &resp.body, None);
                    Ok(connection_status_from_error(
                        self.endpoint.clone(),
                        started.elapsed(),
                        &mapped,
                    ))
                }
                Err(err) => Ok(connection_status_from_error(
                    self.endpoint.clone(),
                    started.elapsed(),
                    &err,
                )),
            }
        })
    }

    fn list_models(&self) -> BoxFuture<'_, AiResult<Vec<ModelInfo>>> {
        Box::pin(async move {
            let req = self.build_http_request(
                HttpMethod::Get,
                self.models_path(),
                None,
                self.default_timeout,
            );
            let resp = self.transport.send_json(req).await?;
            if !(200..300).contains(&resp.status) {
                return Err(map_http_error(resp.status, &resp.body, None));
            }

            let parsed: OpenAiModelsResponse = serde_json::from_slice(&resp.body).map_err(|_| {
                AiBackendError::InvalidBackendResponse {
                    reason: "failed to decode OpenAI-compatible /v1/models response".to_string(),
                }
            })?;

            let models = parsed
                .data
                .into_iter()
                .filter(|entry| !entry.id.trim().is_empty())
                .map(|entry| ModelInfo {
                    display_name: Some(entry.id.clone()),
                    id: entry.id,
                    context_length: None,
                    parameter_size: None,
                    quantization: None,
                    owned_by: entry.owned_by.filter(|s| !s.trim().is_empty()),
                    capabilities: None,
                })
                .collect();

            Ok(models)
        })
    }

    fn model_context_info<'a>(&'a self, model: &'a str) -> BoxFuture<'a, AiResult<ModelContextInfo>> {
        Box::pin(async move {
            if model.trim().is_empty() {
                return Err(AiBackendError::InvalidRequest {
                    reason: "model name must not be empty".to_string(),
                });
            }
            // Standard OpenAI /v1/models does not provide context window sizes; avoid vendor-specific
            // endpoints (/props, /api/v0/*) and return Unknown for Step 3.5 fallback budgeting.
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
        Box::pin(async move {
            validate_request_for_backend(self, &request, false)?;
            let timeout = self.request_timeout(&request);
            let model_name = request.model.clone();
            let payload = build_openai_chat_payload(&request, false)?;

            let req = self.build_http_request(
                HttpMethod::Post,
                self.chat_completions_path(),
                Some(payload),
                timeout,
            );
            let resp = self.transport.send_json(req).await?;
            if !(200..300).contains(&resp.status) {
                return Err(map_http_error(resp.status, &resp.body, Some(&model_name)));
            }

            let parsed: OpenAiChatCompletionResponse =
                serde_json::from_slice(&resp.body).map_err(|_| {
                    AiBackendError::InvalidBackendResponse {
                        reason: "failed to decode OpenAI-compatible /v1/chat/completions response"
                            .to_string(),
                    }
                })?;

            if let Some(err_payload) = parsed.error.as_ref() {
                return Err(map_openai_error_object(err_payload, Some(&model_name)));
            }

            map_openai_chat_response(parsed, &model_name)
        })
    }

    fn stream_chat(&self, request: ChatCompletionRequest) -> BoxFuture<'_, AiResult<ChatStream>> {
        Box::pin(async move {
            validate_request_for_backend(self, &request, true)?;
            let timeout = self.request_timeout(&request);
            let model_name = request.model.clone();
            let payload = build_openai_chat_payload(&request, true)?;

            let req = self.build_http_request(
                HttpMethod::Post,
                self.chat_completions_path(),
                Some(payload),
                timeout,
            );
            let stream_resp = self.transport.send_stream(req).await?;

            if !(200..300).contains(&stream_resp.status) {
                let err_bytes = read_bounded_error_bytes(stream_resp.body_stream).await;
                return Err(map_http_error(
                    stream_resp.status,
                    &err_bytes,
                    Some(&model_name),
                ));
            }

            let sse_stream = build_openai_sse_stream(stream_resp.body_stream, model_name.clone());
            Ok(ChatStream::new(model_name, Box::pin(sse_stream)))
        })
    }
}

fn connection_status_from_error(
    endpoint: LocalAiEndpoint,
    elapsed: Duration,
    err: &AiBackendError,
) -> ConnectionStatus {
    let state = match err {
        AiBackendError::AuthenticationFailed { .. } => ConnectionState::Unauthorized,
        AiBackendError::SecurityPolicyBlocked { .. } => ConnectionState::PolicyBlocked,
        AiBackendError::ConnectionFailed { .. } | AiBackendError::Timeout { .. } => {
            ConnectionState::Disconnected
        }
        _ => ConnectionState::Error,
    };
    ConnectionStatus {
        backend: BackendKind::OpenAiCompatible,
        endpoint,
        state,
        latency_ms: Some(elapsed.as_millis().min(u64::MAX as u128) as u64),
        server_version: None,
        available_models_count: None,
        error: Some(err.to_string()),
    }
}

async fn read_bounded_error_bytes(mut stream: TransportByteStream) -> Vec<u8> {
    let mut collected = Vec::new();
    while let Some(Ok(chunk)) = stream.next().await {
        let remaining = MAX_STREAM_ERROR_BODY_BYTES.saturating_sub(collected.len());
        if remaining == 0 {
            break;
        }
        let take = chunk.len().min(remaining);
        collected.extend_from_slice(&chunk[..take]);
        if collected.len() >= MAX_STREAM_ERROR_BODY_BYTES {
            break;
        }
    }
    collected
}

fn build_openai_chat_payload(
    request: &ChatCompletionRequest,
    stream: bool,
) -> AiResult<serde_json::Value> {
    let mut messages = Vec::with_capacity(request.messages.len());
    for msg in &request.messages {
        messages.push(encode_openai_message(msg)?);
    }

    let mut root = serde_json::Map::new();
    root.insert(
        "model".to_string(),
        serde_json::Value::String(request.model.clone()),
    );
    root.insert("messages".to_string(), serde_json::Value::Array(messages));
    root.insert("stream".to_string(), serde_json::Value::Bool(stream));

    if let Some(temp) = request.temperature {
        root.insert("temperature".to_string(), serde_json::json!(temp));
    }
    if let Some(max_tokens) = request.max_tokens {
        root.insert("max_tokens".to_string(), serde_json::json!(max_tokens));
    }
    if !request.stop.is_empty() {
        root.insert("stop".to_string(), serde_json::json!(request.stop));
    }

    if !request.tools.is_empty() {
        let encoded_tools: Vec<serde_json::Value> = request
            .tools
            .iter()
            .map(|tool| {
                serde_json::json!({
                    "type": "function",
                    "function": {
                        "name": tool.name,
                        "description": tool.description,
                        "parameters": tool.parameters_schema,
                    }
                })
            })
            .collect();
        root.insert("tools".to_string(), serde_json::Value::Array(encoded_tools));
    }

    if let Some(choice) = &request.tool_choice {
        let encoded_choice = match choice {
            ToolChoice::Auto => serde_json::Value::String("auto".to_string()),
            ToolChoice::None => serde_json::Value::String("none".to_string()),
            ToolChoice::Required => serde_json::Value::String("required".to_string()),
            ToolChoice::Function { name } => serde_json::json!({
                "type": "function",
                "function": { "name": name }
            }),
        };
        root.insert("tool_choice".to_string(), encoded_choice);
    }

    if let Some(format) = &request.response_format {
        match format {
            ResponseFormat::Text => {}
            ResponseFormat::JsonObject => {
                root.insert(
                    "response_format".to_string(),
                    serde_json::json!({ "type": "json_object" }),
                );
            }
            ResponseFormat::JsonSchema {
                name,
                description,
                schema,
                strict,
            } => {
                let mut json_schema_obj = serde_json::Map::new();
                json_schema_obj.insert("name".to_string(), serde_json::json!(name));
                if let Some(desc) = description.as_deref().filter(|s| !s.trim().is_empty()) {
                    json_schema_obj.insert("description".to_string(), serde_json::json!(desc));
                }
                json_schema_obj.insert("schema".to_string(), schema.clone());
                json_schema_obj.insert("strict".to_string(), serde_json::json!(strict));

                root.insert(
                    "response_format".to_string(),
                    serde_json::json!({
                        "type": "json_schema",
                        "json_schema": serde_json::Value::Object(json_schema_obj),
                    }),
                );
            }
        }
    }

    Ok(serde_json::Value::Object(root))
}

fn encode_openai_message(msg: &ChatMessage) -> AiResult<serde_json::Value> {
    let role = match msg.role {
        MessageRole::System => "system",
        MessageRole::User => "user",
        MessageRole::Assistant => "assistant",
        MessageRole::Tool => "tool",
    };

    let mut obj = serde_json::Map::new();
    obj.insert("role".to_string(), serde_json::Value::String(role.to_string()));
    obj.insert(
        "content".to_string(),
        serde_json::Value::String(msg.content.clone()),
    );

    if let Some(name) = msg.name.as_deref().filter(|s| !s.trim().is_empty()) {
        obj.insert("name".to_string(), serde_json::Value::String(name.to_string()));
    }

    if msg.role == MessageRole::Tool {
        let Some(call_id) = msg
            .tool_call_id
            .as_deref()
            .filter(|s| !s.trim().is_empty())
        else {
            return Err(AiBackendError::InvalidRequest {
                reason: "tool message requires non-empty tool_call_id".to_string(),
            });
        };
        obj.insert(
            "tool_call_id".to_string(),
            serde_json::Value::String(call_id.to_string()),
        );
    }

    if !msg.tool_calls.is_empty() {
        let encoded_calls: Vec<serde_json::Value> = msg
            .tool_calls
            .iter()
            .map(|tc| {
                serde_json::json!({
                    "id": tc.id,
                    "type": "function",
                    "function": {
                        "name": tc.name,
                        "arguments": tc.arguments_json,
                    }
                })
            })
            .collect();
        obj.insert(
            "tool_calls".to_string(),
            serde_json::Value::Array(encoded_calls),
        );
    }

    Ok(serde_json::Value::Object(obj))
}

fn map_openai_chat_response(
    parsed: OpenAiChatCompletionResponse,
    fallback_model: &str,
) -> AiResult<ChatCompletionResponse> {
    let choice = parsed
        .choices
        .into_iter()
        .next()
        .ok_or_else(|| AiBackendError::InvalidBackendResponse {
            reason: "OpenAI-compatible response contained empty choices array".to_string(),
        })?;

    let msg = choice
        .message
        .ok_or_else(|| AiBackendError::InvalidBackendResponse {
            reason: "OpenAI-compatible choice missing message object".to_string(),
        })?;

    let tool_calls = convert_openai_tool_calls(msg.tool_calls)?;
    let finish_reason = resolve_finish_reason(choice.finish_reason.as_deref(), !tool_calls.is_empty());
    let reasoning_content = msg
        .reasoning_content
        .or(msg.reasoning)
        .filter(|s| !s.is_empty());

    let model = parsed
        .model
        .filter(|m| !m.trim().is_empty())
        .unwrap_or_else(|| fallback_model.to_string());

    let usage = parsed.usage.map(|u| TokenUsage {
        prompt_tokens: u.prompt_tokens,
        completion_tokens: u.completion_tokens,
        total_tokens: u.total_tokens,
    });

    Ok(ChatCompletionResponse {
        id: parsed.id.filter(|s| !s.trim().is_empty()),
        model,
        message: ChatMessage {
            role: parse_openai_role(msg.role.as_deref()),
            content: msg.content.unwrap_or_default(),
            name: None,
            tool_call_id: None,
            tool_calls,
        },
        reasoning_content,
        finish_reason,
        usage,
    })
}

fn parse_openai_role(role: Option<&str>) -> MessageRole {
    match role {
        Some("system") => MessageRole::System,
        Some("user") => MessageRole::User,
        Some("tool") => MessageRole::Tool,
        _ => MessageRole::Assistant,
    }
}

fn convert_openai_tool_calls(raw_calls: Option<Vec<OpenAiToolCall>>) -> AiResult<Vec<ToolCall>> {
    let Some(calls) = raw_calls else {
        return Ok(Vec::new());
    };
    let mut out = Vec::with_capacity(calls.len());
    for (idx, call) in calls.into_iter().enumerate() {
        let name = call.function.name.trim().to_string();
        if name.is_empty() {
            return Err(AiBackendError::InvalidBackendResponse {
                reason: "OpenAI-compatible tool call missing function name".to_string(),
            });
        }
        let arguments_json = match call.function.arguments {
            Some(serde_json::Value::String(s)) => s,
            Some(val) => serde_json::to_string(&val).map_err(|_| {
                AiBackendError::InvalidBackendResponse {
                    reason: "failed to serialize tool call arguments".to_string(),
                }
            })?,
            None => String::new(),
        };
        let id = call
            .id
            .filter(|s| !s.trim().is_empty())
            .unwrap_or_else(|| format!("openai_tc_{idx}"));
        out.push(ToolCall {
            id,
            name,
            arguments_json,
        });
    }
    Ok(out)
}

fn resolve_finish_reason(raw: Option<&str>, has_tool_calls: bool) -> FinishReason {
    match raw {
        Some("stop") => {
            if has_tool_calls {
                FinishReason::ToolCalls
            } else {
                FinishReason::Stop
            }
        }
        Some("length") => FinishReason::Length,
        Some("tool_calls" | "function_call") => FinishReason::ToolCalls,
        Some("content_filter") => FinishReason::ContentFilter,
        None if has_tool_calls => FinishReason::ToolCalls,
        None => FinishReason::Unknown,
        Some(_) => {
            if has_tool_calls {
                FinishReason::ToolCalls
            } else {
                FinishReason::Unknown
            }
        }
    }
}

fn map_http_error(status: u16, body: &[u8], model_hint: Option<&str>) -> AiBackendError {
    if status == 401 || status == 403 {
        return AiBackendError::AuthenticationFailed {
            reason: format!("OpenAI-compatible backend rejected credentials (HTTP {status})"),
        };
    }

    if let Ok(wrapper) = serde_json::from_slice::<OpenAiErrorEnvelope>(body) {
        if let Some(err_obj) = wrapper.error {
            let mapped = map_openai_error_object(&err_obj, model_hint);
            if !matches!(mapped, AiBackendError::InvalidBackendResponse { .. }) {
                return mapped;
            }
            if status == 400 || status == 422 {
                return AiBackendError::InvalidRequest {
                    reason: format!("OpenAI-compatible backend rejected request (HTTP {status})"),
                };
            }
        }
    }

    if status == 404 {
        return AiBackendError::ModelNotFound {
            model: model_hint.unwrap_or("unknown").to_string(),
        };
    }
    if status == 408 || status == 504 {
        return AiBackendError::Timeout {
            phase: "backend_http".to_string(),
            timeout_ms: 0,
        };
    }
    if status == 400 || status == 422 {
        return AiBackendError::InvalidRequest {
            reason: format!("OpenAI-compatible backend rejected request (HTTP {status})"),
        };
    }

    AiBackendError::HttpError {
        status,
        body: safe_http_status_summary(status).to_string(),
    }
}

fn safe_http_status_summary(status: u16) -> &'static str {
    match status {
        429 => "OpenAI-compatible backend rate limited",
        400..=499 => "OpenAI-compatible client request error",
        500..=599 => "OpenAI-compatible internal server error",
        _ => "unexpected OpenAI-compatible HTTP status",
    }
}

fn map_openai_error_object(err: &OpenAiErrorValue, model_hint: Option<&str>) -> AiBackendError {
    let (msg, code, err_type) = match err {
        OpenAiErrorValue::Object(obj) => (
            obj.message.as_deref().unwrap_or(""),
            obj.code.as_deref().unwrap_or(""),
            obj.err_type.as_deref().unwrap_or(""),
        ),
        OpenAiErrorValue::String(s) => (s.as_str(), "", ""),
    };

    let lower_msg = msg.to_ascii_lowercase();
    let lower_code = code.to_ascii_lowercase();
    let lower_type = err_type.to_ascii_lowercase();

    if lower_code == "invalid_api_key"
        || lower_type == "authentication_error"
        || lower_msg.contains("unauthorized")
        || lower_msg.contains("invalid api key")
        || lower_msg.contains("authentication")
    {
        return AiBackendError::AuthenticationFailed {
            reason: "OpenAI-compatible backend rejected authentication".to_string(),
        };
    }

    if lower_msg.contains("does not support tools")
        || lower_msg.contains("tools are not supported")
        || lower_msg.contains("tool calling is not supported")
        || lower_msg.contains("function calling is not supported")
        || lower_msg.contains("tool_choice")
        || lower_msg.contains("tool_calls is not supported")
    {
        return AiBackendError::unsupported(
            BackendKind::OpenAiCompatible,
            BackendFeature::ToolCalling,
            "OpenAI-compatible server or model does not support tool calling",
        );
    }

    if lower_msg.contains("response_format")
        || lower_msg.contains("json_schema")
        || lower_msg.contains("json_object")
        || lower_msg.contains("structured output")
    {
        return AiBackendError::unsupported(
            BackendKind::OpenAiCompatible,
            BackendFeature::StructuredOutput,
            "OpenAI-compatible server or model does not support structured output",
        );
    }

    if lower_code == "model_not_found"
        || (lower_msg.contains("model")
            && (lower_msg.contains("not found")
                || lower_msg.contains("does not exist")
                || lower_msg.contains("no models loaded")))
    {
        return AiBackendError::ModelNotFound {
            model: model_hint
                .filter(|s| !s.trim().is_empty())
                .unwrap_or("unknown")
                .to_string(),
        };
    }

    AiBackendError::InvalidBackendResponse {
        reason: "OpenAI-compatible backend returned an API error".to_string(),
    }
}

struct SseStreamState {
    stream: TransportByteStream,
    model_name: String,
    byte_buffer: Vec<u8>,
    event_data_lines: Vec<String>,
    event_data_bytes: usize,
    event_name: Option<String>,
    received_chunks: usize,
    last_finish_reason: Option<FinishReason>,
    saw_tool_calls: bool,
    saw_done: bool,
    terminated: bool,
}

fn build_openai_sse_stream(
    body_stream: TransportByteStream,
    model_name: String,
) -> impl futures_util::Stream<Item = AiResult<ChatStreamChunk>> + Send {
    let initial = SseStreamState {
        stream: body_stream,
        model_name,
        byte_buffer: Vec::new(),
        event_data_lines: Vec::new(),
        event_data_bytes: 0,
        event_name: None,
        received_chunks: 0,
        last_finish_reason: None,
        saw_tool_calls: false,
        saw_done: false,
        terminated: false,
    };

    stream::unfold(initial, |mut state| async move {
        if state.terminated {
            return None;
        }

        loop {
            if let Some(nl_pos) = state.byte_buffer.iter().position(|&b| b == b'\n') {
                let raw_line: Vec<u8> = state.byte_buffer.drain(..=nl_pos).collect();
                let trimmed = trim_line_endings(&raw_line);
                let line_str = match std::str::from_utf8(trimmed) {
                    Ok(s) => s,
                    Err(_) => {
                        state.terminated = true;
                        return Some((
                            Err(AiBackendError::StreamProtocolError {
                                reason: "SSE stream contained invalid UTF-8".to_string(),
                            }),
                            state,
                        ));
                    }
                };

                if line_str.is_empty() {
                    if let Some(result) = dispatch_sse_event(&mut state) {
                        return Some((result, state));
                    }
                    continue;
                }

                if let Err(err) = ingest_sse_line(line_str, &mut state) {
                    state.terminated = true;
                    return Some((Err(err), state));
                }
                continue;
            }

            match state.stream.next().await {
                Some(Ok(bytes)) => {
                    if state.byte_buffer.len().saturating_add(bytes.len()) > MAX_SSE_LINE_BYTES {
                        state.terminated = true;
                        return Some((
                            Err(AiBackendError::StreamProtocolError {
                                reason: "SSE line exceeded 1 MiB safety limit".to_string(),
                            }),
                            state,
                        ));
                    }
                    state.byte_buffer.extend_from_slice(&bytes);
                }
                Some(Err(err)) => {
                    state.terminated = true;
                    return Some((Err(err), state));
                }
                None => {
                    state.terminated = true;
                    // Flush trailing line if stream closed without final newline
                    if !state.byte_buffer.is_empty() {
                        let trailing = trim_line_endings(&state.byte_buffer);
                        let line_str = match std::str::from_utf8(trailing) {
                            Ok(s) => s.to_string(),
                            Err(_) => {
                                return Some((
                                    Err(AiBackendError::StreamProtocolError {
                                        reason: "SSE trailing line contained invalid UTF-8"
                                            .to_string(),
                                    }),
                                    state,
                                ));
                            }
                        };
                        state.byte_buffer.clear();
                        if !line_str.is_empty() {
                            if let Err(err) = ingest_sse_line(&line_str, &mut state) {
                                return Some((Err(err), state));
                            }
                        }
                    }

                    if !state.event_data_lines.is_empty() {
                        if let Some(result) = dispatch_sse_event(&mut state) {
                            // If [DONE] was dispatched cleanly here, emit it; if it wasn't [DONE],
                            // [DONE] is still missing so fail closed with StreamInterrupted instead of
                            // returning a non-final chunk as complete.
                            if state.saw_done || result.is_err() {
                                return Some((result, state));
                            }
                            return Some((
                                Err(AiBackendError::StreamInterrupted {
                                    reason: "OpenAI SSE stream ended without [DONE] terminator"
                                        .to_string(),
                                    received_chunks: state.received_chunks + 1,
                                }),
                                state,
                            ));
                        }
                    }

                    if !state.saw_done {
                        return Some((
                            Err(AiBackendError::StreamInterrupted {
                                reason: "OpenAI SSE stream ended before receiving [DONE]"
                                    .to_string(),
                                received_chunks: state.received_chunks,
                            }),
                            state,
                        ));
                    }

                    return None;
                }
            }
        }
    })
}

fn trim_line_endings(bytes: &[u8]) -> &[u8] {
    let mut end = bytes.len();
    while end > 0 && (bytes[end - 1] == b'\n' || bytes[end - 1] == b'\r') {
        end -= 1;
    }
    &bytes[..end]
}

fn ingest_sse_line(line: &str, state: &mut SseStreamState) -> AiResult<()> {
    // SSE comment line
    if line.starts_with(':') {
        return Ok(());
    }

    let (field, value) = match line.find(':') {
        Some(idx) => {
            let f = &line[..idx];
            let rest = &line[idx + 1..];
            let v = rest.strip_prefix(' ').unwrap_or(rest);
            (f, v)
        }
        None => (line, ""),
    };

    match field {
        "data" => {
            if state.event_data_bytes.saturating_add(value.len()) > MAX_SSE_EVENT_BYTES {
                return Err(AiBackendError::StreamProtocolError {
                    reason: "SSE event payload exceeded 2 MiB safety limit".to_string(),
                });
            }
            state.event_data_bytes += value.len();
            state.event_data_lines.push(value.to_string());
            Ok(())
        }
        "event" => {
            state.event_name = Some(value.to_string());
            Ok(())
        }
        "id" | "retry" => Ok(()),
        _ => Err(AiBackendError::StreamProtocolError {
            reason: format!("invalid SSE field '{field}' in stream"),
        }),
    }
}

fn dispatch_sse_event(state: &mut SseStreamState) -> Option<AiResult<ChatStreamChunk>> {
    if state.event_data_lines.is_empty() {
        state.event_name = None;
        return None;
    }

    let payload = state.event_data_lines.join("\n");
    state.event_data_lines.clear();
    state.event_data_bytes = 0;
    let event_name = state.event_name.take();

    let trimmed = payload.trim();
    if trimmed.is_empty() {
        return None;
    }

    if trimmed == "[DONE]" {
        state.saw_done = true;
        state.terminated = true;
        let resolved_finish = match state.last_finish_reason {
            Some(FinishReason::Stop) if state.saw_tool_calls => FinishReason::ToolCalls,
            Some(reason) => reason,
            None if state.saw_tool_calls => FinishReason::ToolCalls,
            None => FinishReason::Stop,
        };
        return Some(Ok(ChatStreamChunk {
            delta_content: None,
            delta_reasoning: None,
            delta_tool_calls: Vec::new(),
            finish_reason: Some(resolved_finish),
            usage: None,
            is_final: true,
        }));
    }

    if event_name.as_deref() == Some("error") {
        if let Ok(err_env) = serde_json::from_str::<OpenAiErrorEnvelope>(trimmed) {
            if let Some(err_val) = err_env.error {
                state.terminated = true;
                return Some(Err(map_openai_error_object(
                    &err_val,
                    Some(&state.model_name),
                )));
            }
        }
        state.terminated = true;
        return Some(Err(AiBackendError::StreamProtocolError {
            reason: "SSE stream emitted error event".to_string(),
        }));
    }

    let parsed: OpenAiChatCompletionChunk = match serde_json::from_str(trimmed) {
        Ok(v) => v,
        Err(_) => {
            state.terminated = true;
            return Some(Err(AiBackendError::StreamProtocolError {
                reason: "failed to parse SSE data line as OpenAI JSON chunk".to_string(),
            }));
        }
    };

    if let Some(err_val) = parsed.error.as_ref() {
        state.terminated = true;
        return Some(Err(map_openai_error_object(
            err_val,
            Some(&state.model_name),
        )));
    }

    let mut delta_content = None;
    let mut delta_reasoning = None;
    let mut delta_tool_calls = Vec::new();
    let mut chunk_finish_reason = None;

    if let Some(choice) = parsed.choices.into_iter().next() {
        if let Some(delta) = choice.delta {
            delta_content = delta.content.filter(|s| !s.is_empty());
            delta_reasoning = delta
                .reasoning_content
                .or(delta.reasoning)
                .filter(|s| !s.is_empty());
            if let Some(raw_tcs) = delta.tool_calls {
                for tc in raw_tcs {
                    let (name, args) = match tc.function {
                        Some(f) => (f.name.filter(|s| !s.is_empty()), f.arguments),
                        None => (None, None),
                    };
                    delta_tool_calls.push(ToolCallDelta {
                        index: tc.index,
                        id: tc.id.filter(|s| !s.is_empty()),
                        name,
                        arguments_delta: args,
                    });
                }
                if !delta_tool_calls.is_empty() {
                    state.saw_tool_calls = true;
                }
            }
        }
        if let Some(raw_reason) = choice.finish_reason.as_deref() {
            let mapped = resolve_finish_reason(Some(raw_reason), state.saw_tool_calls);
            state.last_finish_reason = Some(mapped);
            chunk_finish_reason = Some(mapped);
        }
    }

    let usage = parsed.usage.map(|u| TokenUsage {
        prompt_tokens: u.prompt_tokens,
        completion_tokens: u.completion_tokens,
        total_tokens: u.total_tokens,
    });

    state.received_chunks += 1;
    Some(Ok(ChatStreamChunk {
        delta_content,
        delta_reasoning,
        delta_tool_calls,
        finish_reason: chunk_finish_reason,
        usage,
        is_final: false,
    }))
}

#[derive(Debug, Deserialize)]
struct OpenAiModelsResponse {
    #[serde(default)]
    data: Vec<OpenAiModelEntry>,
}

#[derive(Debug, Deserialize)]
struct OpenAiModelEntry {
    #[serde(default)]
    id: String,
    owned_by: Option<String>,
}

#[derive(Debug, Deserialize)]
struct OpenAiErrorEnvelope {
    error: Option<OpenAiErrorValue>,
}

#[derive(Debug, Deserialize)]
#[serde(untagged)]
enum OpenAiErrorValue {
    Object(OpenAiErrorObject),
    String(String),
}

#[derive(Debug, Deserialize)]
struct OpenAiErrorObject {
    message: Option<String>,
    #[serde(rename = "type")]
    err_type: Option<String>,
    code: Option<String>,
}

#[derive(Debug, Deserialize)]
struct OpenAiChatCompletionResponse {
    id: Option<String>,
    model: Option<String>,
    #[serde(default)]
    choices: Vec<OpenAiResponseChoice>,
    usage: Option<OpenAiUsage>,
    error: Option<OpenAiErrorValue>,
}

#[derive(Debug, Deserialize)]
struct OpenAiResponseChoice {
    message: Option<OpenAiResponseMessage>,
    finish_reason: Option<String>,
}

#[derive(Debug, Deserialize)]
struct OpenAiResponseMessage {
    role: Option<String>,
    content: Option<String>,
    reasoning_content: Option<String>,
    reasoning: Option<String>,
    tool_calls: Option<Vec<OpenAiToolCall>>,
}

#[derive(Debug, Deserialize)]
struct OpenAiToolCall {
    id: Option<String>,
    function: OpenAiToolFunction,
}

#[derive(Debug, Deserialize)]
struct OpenAiToolFunction {
    #[serde(default)]
    name: String,
    arguments: Option<serde_json::Value>,
}

#[derive(Debug, Deserialize)]
struct OpenAiUsage {
    #[serde(default)]
    prompt_tokens: u32,
    #[serde(default)]
    completion_tokens: u32,
    #[serde(default)]
    total_tokens: u32,
}

#[derive(Debug, Deserialize)]
struct OpenAiChatCompletionChunk {
    #[serde(default)]
    choices: Vec<OpenAiChunkChoice>,
    usage: Option<OpenAiUsage>,
    error: Option<OpenAiErrorValue>,
}

#[derive(Debug, Deserialize)]
struct OpenAiChunkChoice {
    delta: Option<OpenAiChunkDelta>,
    finish_reason: Option<String>,
}

#[derive(Debug, Deserialize)]
struct OpenAiChunkDelta {
    content: Option<String>,
    reasoning_content: Option<String>,
    reasoning: Option<String>,
    tool_calls: Option<Vec<OpenAiChunkToolCall>>,
}

#[derive(Debug, Deserialize)]
struct OpenAiChunkToolCall {
    #[serde(default)]
    index: usize,
    id: Option<String>,
    function: Option<OpenAiChunkToolFunction>,
}

#[derive(Debug, Deserialize)]
struct OpenAiChunkToolFunction {
    name: Option<String>,
    arguments: Option<String>,
}

#[cfg(test)]
#[path = "openai_compat_tests.rs"]
mod tests;
