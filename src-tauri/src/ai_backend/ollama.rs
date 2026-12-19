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
use serde::{Deserialize, Serialize};
use std::sync::Arc;
use std::time::{Duration, Instant};

const API_VERSION_PATH: ApiPath = ApiPath::new_checked("/api/version");
const API_TAGS_PATH: ApiPath = ApiPath::new_checked("/api/tags");
const API_SHOW_PATH: ApiPath = ApiPath::new_checked("/api/show");
const API_CHAT_PATH: ApiPath = ApiPath::new_checked("/api/chat");

const DEFAULT_OLLAMA_TIMEOUT: Duration = Duration::from_secs(300);
const HEALTH_CHECK_TIMEOUT: Duration = Duration::from_secs(5);
const MAX_NDJSON_LINE_BYTES: usize = 1024 * 1024;
const MAX_STREAM_ERROR_BODY_BYTES: usize = 8 * 1024;

/// Ollama API Adapter (`/api/version`, `/api/tags`, `/api/show`, `/api/chat`) (§6.3, Step 3.2).
///
/// Responsible strictly for Ollama wire-protocol translation. Output sanitization (`<think>` /
/// code fences / JSON extraction) stays in the Step 3.1 common pipeline.
pub struct OllamaAdapter {
    endpoint: LocalAiEndpoint,
    auth: ApiAuth,
    transport: Arc<dyn LocalHttpTransport>,
    default_timeout: Duration,
}

impl OllamaAdapter {
    /// Creates an `OllamaAdapter` backed by the default local `reqwest` transport.
    pub fn new(endpoint: LocalAiEndpoint, auth: ApiAuth) -> Self {
        Self::with_transport(endpoint, auth, Arc::new(ReqwestLocalTransport::new()))
    }

    /// Creates an `OllamaAdapter` with an injectable `LocalHttpTransport` (for tests and Step 3.4 hardening).
    pub fn with_transport(
        endpoint: LocalAiEndpoint,
        auth: ApiAuth,
        transport: Arc<dyn LocalHttpTransport>,
    ) -> Self {
        Self {
            endpoint,
            auth,
            transport,
            default_timeout: DEFAULT_OLLAMA_TIMEOUT,
        }
    }

    pub fn with_timeout(mut self, timeout: Duration) -> Self {
        if !timeout.is_zero() {
            self.default_timeout = timeout;
        }
        self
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

impl AiBackend for OllamaAdapter {
    fn kind(&self) -> BackendKind {
        BackendKind::Ollama
    }

    fn endpoint(&self) -> &LocalAiEndpoint {
        &self.endpoint
    }

    fn auth_status(&self) -> AuthStatus {
        self.auth.to_status()
    }

    fn capabilities(&self, _model: Option<&str>) -> BackendCapabilities {
        // Static capabilities only; dynamic per-model probing and text-based fallbacks belong to Step 3.5.
        BackendCapabilities {
            chat_completion: CapabilitySupport::Supported,
            streaming: CapabilitySupport::Supported,
            model_listing: CapabilitySupport::Supported,
            tool_calling: CapabilitySupport::Unknown,
            structured_output: CapabilitySupport::Supported,
            model_context_info: CapabilitySupport::Supported,
            api_authentication: CapabilitySupport::Supported,
            connection_status: CapabilitySupport::Supported,
        }
    }

    fn check_connection(&self) -> BoxFuture<'_, AiResult<ConnectionStatus>> {
        Box::pin(async move {
            let started = Instant::now();

            let version_req = self.build_http_request(
                HttpMethod::Get,
                API_VERSION_PATH,
                None,
                HEALTH_CHECK_TIMEOUT,
            );
            let mut server_version: Option<String> = None;
            match self.transport.send_json(version_req).await {
                Ok(resp) if (200..300).contains(&resp.status) => {
                    if let Ok(parsed) = serde_json::from_slice::<OllamaVersionResponse>(&resp.body)
                    {
                        server_version = parsed.version.filter(|v| !v.trim().is_empty());
                    }
                }
                Ok(resp) => {
                    let mapped = map_http_error(resp.status, &resp.body, None);
                    return Ok(connection_status_from_error(
                        self.endpoint.clone(),
                        started.elapsed(),
                        &mapped,
                    ));
                }
                Err(err) => {
                    return Ok(connection_status_from_error(
                        self.endpoint.clone(),
                        started.elapsed(),
                        &err,
                    ));
                }
            }

            let tags_req =
                self.build_http_request(HttpMethod::Get, API_TAGS_PATH, None, HEALTH_CHECK_TIMEOUT);
            match self.transport.send_json(tags_req).await {
                Ok(resp) if (200..300).contains(&resp.status) => {
                    let count = serde_json::from_slice::<OllamaTagsResponse>(&resp.body)
                        .ok()
                        .map(|t| t.models.into_iter().filter(|m| !m.name.is_empty()).count());
                    Ok(ConnectionStatus {
                        backend: BackendKind::Ollama,
                        endpoint: self.endpoint.clone(),
                        state: ConnectionState::Connected,
                        latency_ms: Some(started.elapsed().as_millis().min(u64::MAX as u128) as u64),
                        server_version,
                        available_models_count: count,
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
            let req =
                self.build_http_request(HttpMethod::Get, API_TAGS_PATH, None, self.default_timeout);
            let resp = self.transport.send_json(req).await?;
            if !(200..300).contains(&resp.status) {
                return Err(map_http_error(resp.status, &resp.body, None));
            }

            let parsed: OllamaTagsResponse = serde_json::from_slice(&resp.body).map_err(|_| {
                AiBackendError::InvalidBackendResponse {
                    reason: "failed to decode Ollama /api/tags response".to_string(),
                }
            })?;

            let models = parsed
                .models
                .into_iter()
                .filter(|m| !m.name.trim().is_empty())
                .map(|entry| {
                    let display_name = entry
                        .model
                        .filter(|m| !m.trim().is_empty())
                        .or_else(|| Some(entry.name.clone()));
                    let details = entry.details.unwrap_or_default();
                    ModelInfo {
                        id: entry.name,
                        display_name,
                        context_length: details.context_length.filter(|&c| c > 0),
                        parameter_size: details.parameter_size.filter(|s| !s.trim().is_empty()),
                        quantization: details.quantization_level.filter(|s| !s.trim().is_empty()),
                        owned_by: details.family.filter(|s| !s.trim().is_empty()),
                        capabilities: None,
                    }
                })
                .collect();

            Ok(models)
        })
    }

    fn model_context_info<'a>(
        &'a self,
        model: &'a str,
    ) -> BoxFuture<'a, AiResult<ModelContextInfo>> {
        Box::pin(async move {
            if model.trim().is_empty() {
                return Err(AiBackendError::InvalidRequest {
                    reason: "model name must not be empty".to_string(),
                });
            }

            let body = serde_json::json!({ "model": model });
            let req = self.build_http_request(
                HttpMethod::Post,
                API_SHOW_PATH,
                Some(body),
                self.default_timeout,
            );
            let resp = self.transport.send_json(req).await?;
            if !(200..300).contains(&resp.status) {
                return Err(map_http_error(resp.status, &resp.body, Some(model)));
            }

            let parsed: OllamaShowResponse = serde_json::from_slice(&resp.body).map_err(|_| {
                AiBackendError::InvalidBackendResponse {
                    reason: "failed to decode Ollama /api/show response".to_string(),
                }
            })?;

            if let Some(err_msg) = parsed.error.as_deref() {
                return Err(map_ollama_error_message(err_msg, Some(model)));
            }

            let (context_length, source) = extract_context_length(&parsed);
            Ok(ModelContextInfo {
                model: model.to_string(),
                context_length,
                max_output_tokens: None,
                source,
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
            let payload = build_ollama_chat_payload(&request, false)?;

            let req =
                self.build_http_request(HttpMethod::Post, API_CHAT_PATH, Some(payload), timeout);
            let resp = self.transport.send_json(req).await?;
            if !(200..300).contains(&resp.status) {
                return Err(map_http_error(resp.status, &resp.body, Some(&model_name)));
            }

            let parsed: OllamaChatResponse = serde_json::from_slice(&resp.body).map_err(|_| {
                AiBackendError::InvalidBackendResponse {
                    reason: "failed to decode Ollama /api/chat response".to_string(),
                }
            })?;

            if let Some(err_msg) = parsed.error.as_deref() {
                return Err(map_ollama_error_message(err_msg, Some(&model_name)));
            }

            if !parsed.done {
                return Err(AiBackendError::InvalidBackendResponse {
                    reason: "non-streaming Ollama /api/chat response returned done=false"
                        .to_string(),
                });
            }

            map_ollama_chat_response(parsed, &model_name)
        })
    }

    fn stream_chat(&self, request: ChatCompletionRequest) -> BoxFuture<'_, AiResult<ChatStream>> {
        Box::pin(async move {
            validate_request_for_backend(self, &request, true)?;
            let timeout = self.request_timeout(&request);
            let model_name = request.model.clone();
            let payload = build_ollama_chat_payload(&request, true)?;

            let req =
                self.build_http_request(HttpMethod::Post, API_CHAT_PATH, Some(payload), timeout);
            let stream_resp = self.transport.send_stream(req).await?;

            if !(200..300).contains(&stream_resp.status) {
                let err_bytes = read_bounded_error_bytes(stream_resp.body_stream).await;
                return Err(map_http_error(
                    stream_resp.status,
                    &err_bytes,
                    Some(&model_name),
                ));
            }

            let ndjson_stream =
                build_ollama_ndjson_stream(stream_resp.body_stream, model_name.clone());
            Ok(ChatStream::new(model_name, Box::pin(ndjson_stream)))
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
        backend: BackendKind::Ollama,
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

fn build_ollama_chat_payload(
    request: &ChatCompletionRequest,
    stream: bool,
) -> AiResult<serde_json::Value> {
    let mut messages = Vec::with_capacity(request.messages.len());
    for msg in &request.messages {
        messages.push(encode_ollama_message(msg)?);
    }

    let mut root = serde_json::Map::new();
    root.insert(
        "model".to_string(),
        serde_json::Value::String(request.model.clone()),
    );
    root.insert("messages".to_string(), serde_json::Value::Array(messages));
    root.insert("stream".to_string(), serde_json::Value::Bool(stream));

    let mut options = serde_json::Map::new();
    if let Some(temp) = request.temperature {
        options.insert("temperature".to_string(), serde_json::json!(temp));
    }
    if let Some(max_tokens) = request.max_tokens {
        options.insert("num_predict".to_string(), serde_json::json!(max_tokens));
    }
    if !request.stop.is_empty() {
        options.insert("stop".to_string(), serde_json::json!(request.stop));
    }
    if !options.is_empty() {
        root.insert("options".to_string(), serde_json::Value::Object(options));
    }

    match &request.tool_choice {
        Some(ToolChoice::Required) | Some(ToolChoice::Function { .. }) => {
            return Err(AiBackendError::unsupported(
                BackendKind::Ollama,
                BackendFeature::ToolCalling,
                "Ollama /api/chat does not support forced tool_choice",
            ));
        }
        Some(ToolChoice::None) => {}
        Some(ToolChoice::Auto) | None => {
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
        }
    }

    if let Some(format) = &request.response_format {
        match format {
            ResponseFormat::Text => {}
            ResponseFormat::JsonObject => {
                root.insert(
                    "format".to_string(),
                    serde_json::Value::String("json".to_string()),
                );
            }
            ResponseFormat::JsonSchema { schema, .. } => {
                root.insert("format".to_string(), schema.clone());
            }
        }
    }

    Ok(serde_json::Value::Object(root))
}

fn encode_ollama_message(msg: &ChatMessage) -> AiResult<serde_json::Value> {
    let role = match msg.role {
        MessageRole::System => "system",
        MessageRole::User => "user",
        MessageRole::Assistant => "assistant",
        MessageRole::Tool => "tool",
    };

    let mut obj = serde_json::Map::new();
    obj.insert(
        "role".to_string(),
        serde_json::Value::String(role.to_string()),
    );
    obj.insert(
        "content".to_string(),
        serde_json::Value::String(msg.content.clone()),
    );

    if msg.role == MessageRole::Tool {
        if let Some(name) = msg.name.as_deref().filter(|s| !s.trim().is_empty()) {
            obj.insert(
                "tool_name".to_string(),
                serde_json::Value::String(name.to_string()),
            );
        }
    }

    if !msg.tool_calls.is_empty() {
        let mut encoded_calls = Vec::with_capacity(msg.tool_calls.len());
        for tc in &msg.tool_calls {
            let args_val = if tc.arguments_json.trim().is_empty() {
                serde_json::json!({})
            } else {
                serde_json::from_str::<serde_json::Value>(&tc.arguments_json).map_err(|err| {
                    AiBackendError::InvalidRequest {
                        reason: format!(
                            "assistant history tool call '{}' has invalid JSON arguments: {err}",
                            tc.name
                        ),
                    }
                })?
            };
            encoded_calls.push(serde_json::json!({
                "function": {
                    "name": tc.name,
                    "arguments": args_val
                }
            }));
        }
        obj.insert(
            "tool_calls".to_string(),
            serde_json::Value::Array(encoded_calls),
        );
    }

    Ok(serde_json::Value::Object(obj))
}

fn map_ollama_chat_response(
    parsed: OllamaChatResponse,
    fallback_model: &str,
) -> AiResult<ChatCompletionResponse> {
    let msg = parsed
        .message
        .ok_or_else(|| AiBackendError::InvalidBackendResponse {
            reason: "Ollama /api/chat response missing message object".to_string(),
        })?;

    let tool_calls = convert_ollama_tool_calls(msg.tool_calls)?;
    let finish_reason =
        resolve_finish_reason(parsed.done_reason.as_deref(), !tool_calls.is_empty());
    let usage = build_token_usage(parsed.prompt_eval_count, parsed.eval_count);
    let reasoning_content = msg.thinking.filter(|s| !s.is_empty());
    let model = parsed
        .model
        .filter(|m| !m.trim().is_empty())
        .unwrap_or_else(|| fallback_model.to_string());

    Ok(ChatCompletionResponse {
        id: None,
        model,
        message: ChatMessage {
            role: parse_ollama_role(msg.role.as_deref()),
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

fn parse_ollama_role(role: Option<&str>) -> MessageRole {
    match role {
        Some("system") => MessageRole::System,
        Some("user") => MessageRole::User,
        Some("tool") => MessageRole::Tool,
        _ => MessageRole::Assistant,
    }
}

fn convert_ollama_tool_calls(raw_calls: Option<Vec<OllamaToolCall>>) -> AiResult<Vec<ToolCall>> {
    let Some(calls) = raw_calls else {
        return Ok(Vec::new());
    };
    let mut out = Vec::with_capacity(calls.len());
    for (idx, call) in calls.into_iter().enumerate() {
        let name = call.function.name.trim().to_string();
        if name.is_empty() {
            return Err(AiBackendError::InvalidBackendResponse {
                reason: "Ollama tool call missing function name".to_string(),
            });
        }
        let arguments_json = match call.function.arguments {
            Some(serde_json::Value::String(s)) => s,
            Some(val) => {
                serde_json::to_string(&val).map_err(|_| AiBackendError::InvalidBackendResponse {
                    reason: "failed to serialize Ollama tool call arguments".to_string(),
                })?
            }
            None => "{}".to_string(),
        };
        let id = call
            .id
            .filter(|id| !id.trim().is_empty())
            .unwrap_or_else(|| format!("ollama_tc_{idx}"));
        out.push(ToolCall {
            id,
            name,
            arguments_json,
        });
    }
    Ok(out)
}

fn resolve_finish_reason(done_reason: Option<&str>, has_tool_calls: bool) -> FinishReason {
    match done_reason {
        Some("length") => FinishReason::Length,
        Some("stop") => {
            if has_tool_calls {
                FinishReason::ToolCalls
            } else {
                FinishReason::Stop
            }
        }
        Some("load" | "unload") => FinishReason::Unknown,
        None if has_tool_calls => FinishReason::ToolCalls,
        None => FinishReason::Stop,
        Some(_) => {
            if has_tool_calls {
                FinishReason::ToolCalls
            } else {
                FinishReason::Unknown
            }
        }
    }
}

fn build_token_usage(
    prompt_tokens: Option<u32>,
    completion_tokens: Option<u32>,
) -> Option<TokenUsage> {
    match (prompt_tokens, completion_tokens) {
        (None, None) => None,
        (p, c) => {
            let prompt = p.unwrap_or(0);
            let completion = c.unwrap_or(0);
            Some(TokenUsage {
                prompt_tokens: prompt,
                completion_tokens: completion,
                total_tokens: prompt.saturating_add(completion),
            })
        }
    }
}

fn extract_context_length(show: &OllamaShowResponse) -> (Option<u32>, ContextInfoSource) {
    if let Some(info_map) = &show.model_info {
        for (key, value) in info_map {
            if key.ends_with(".context_length") {
                if let Some(num) = value.as_u64() {
                    if let Ok(ctx) = u32::try_from(num) {
                        if ctx > 0 {
                            return (Some(ctx), ContextInfoSource::BackendApi);
                        }
                    }
                }
            }
        }
    }

    if let Some(params) = &show.parameters {
        for line in params.lines() {
            let mut parts = line.split_whitespace();
            if parts.next() == Some("num_ctx") {
                if let Some(raw_val) = parts.next() {
                    if let Ok(ctx) = raw_val.parse::<u32>() {
                        if ctx > 0 {
                            return (Some(ctx), ContextInfoSource::ModelMetadata);
                        }
                    }
                }
            }
        }
    }

    (None, ContextInfoSource::Unknown)
}

fn map_http_error(status: u16, body: &[u8], model_hint: Option<&str>) -> AiBackendError {
    if status == 401 || status == 403 {
        return AiBackendError::AuthenticationFailed {
            reason: format!("Ollama rejected credentials (HTTP {status})"),
        };
    }

    if let Ok(err_obj) = serde_json::from_slice::<OllamaErrorPayload>(body) {
        if let Some(msg) = err_obj.error.as_deref() {
            let mapped = map_ollama_error_message(msg, model_hint);
            if !matches!(mapped, AiBackendError::InvalidBackendResponse { .. }) {
                return mapped;
            }
            if status == 400 || status == 422 {
                return AiBackendError::InvalidRequest {
                    reason: format!("Ollama rejected request (HTTP {status})"),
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
            reason: format!("Ollama rejected request (HTTP {status})"),
        };
    }

    AiBackendError::HttpError {
        status,
        body: safe_http_status_summary(status).to_string(),
    }
}

fn safe_http_status_summary(status: u16) -> &'static str {
    match status {
        400..=499 => "Ollama client request error",
        500..=599 => "Ollama internal server error",
        _ => "unexpected Ollama HTTP status",
    }
}

fn map_ollama_error_message(raw_msg: &str, model_hint: Option<&str>) -> AiBackendError {
    let lower = raw_msg.to_ascii_lowercase();
    if lower.contains("does not support tools")
        || lower.contains("tool calling is not supported")
        || lower.contains("tools are not supported")
    {
        return AiBackendError::unsupported(
            BackendKind::Ollama,
            BackendFeature::ToolCalling,
            "selected Ollama model does not support tool calling",
        );
    }
    if lower.contains("does not support format") || lower.contains("invalid format") {
        return AiBackendError::unsupported(
            BackendKind::Ollama,
            BackendFeature::StructuredOutput,
            "selected Ollama model or version does not support structured output format",
        );
    }
    if lower.contains("not found") || lower.contains("try pulling") {
        let model = model_hint
            .filter(|m| !m.trim().is_empty())
            .map(|m| m.to_string())
            .or_else(|| extract_quoted_model_name(raw_msg))
            .unwrap_or_else(|| "unknown".to_string());
        return AiBackendError::ModelNotFound { model };
    }
    if lower.contains("unauthorized") || lower.contains("forbidden") {
        return AiBackendError::AuthenticationFailed {
            reason: "Ollama rejected authentication".to_string(),
        };
    }

    AiBackendError::InvalidBackendResponse {
        reason: "Ollama returned an API error".to_string(),
    }
}

fn extract_quoted_model_name(msg: &str) -> Option<String> {
    let start = msg.find('\'')?;
    let rest = &msg[start + 1..];
    let end = rest.find('\'')?;
    let candidate = rest[..end].trim();
    if candidate.is_empty() {
        None
    } else {
        Some(candidate.to_string())
    }
}

struct NdjsonStreamState {
    stream: TransportByteStream,
    model_name: String,
    buffer: Vec<u8>,
    received_chunks: usize,
    next_tool_call_index: usize,
    saw_tool_calls: bool,
    saw_done: bool,
    terminated: bool,
}

fn build_ollama_ndjson_stream(
    body_stream: TransportByteStream,
    model_name: String,
) -> impl futures_util::Stream<Item = AiResult<ChatStreamChunk>> + Send {
    let initial = NdjsonStreamState {
        stream: body_stream,
        model_name,
        buffer: Vec::new(),
        received_chunks: 0,
        next_tool_call_index: 0,
        saw_tool_calls: false,
        saw_done: false,
        terminated: false,
    };

    stream::unfold(initial, |mut state| async move {
        if state.terminated {
            return None;
        }

        loop {
            if let Some(nl_pos) = state.buffer.iter().position(|&b| b == b'\n') {
                let line_bytes: Vec<u8> = state.buffer.drain(..=nl_pos).collect();
                let line_slice = trim_line_endings(&line_bytes);
                if is_ascii_whitespace_only(line_slice) {
                    continue;
                }
                match parse_ndjson_chunk(
                    line_slice,
                    &state.model_name,
                    &mut state.next_tool_call_index,
                    &mut state.saw_tool_calls,
                ) {
                    Ok(chunk) => {
                        state.received_chunks += 1;
                        if chunk.is_final {
                            state.saw_done = true;
                        }
                        return Some((Ok(chunk), state));
                    }
                    Err(err) => {
                        state.terminated = true;
                        return Some((Err(err), state));
                    }
                }
            }

            match state.stream.next().await {
                Some(Ok(bytes)) => {
                    if state.buffer.len().saturating_add(bytes.len()) > MAX_NDJSON_LINE_BYTES {
                        state.terminated = true;
                        return Some((
                            Err(AiBackendError::StreamProtocolError {
                                reason: "Ollama NDJSON line exceeded 1 MiB safety limit"
                                    .to_string(),
                            }),
                            state,
                        ));
                    }
                    state.buffer.extend_from_slice(&bytes);
                }
                Some(Err(err)) => {
                    state.terminated = true;
                    return Some((Err(err), state));
                }
                None => {
                    state.terminated = true;
                    let trailing = trim_line_endings(&state.buffer);
                    if !is_ascii_whitespace_only(trailing) {
                        match parse_ndjson_chunk(
                            trailing,
                            &state.model_name,
                            &mut state.next_tool_call_index,
                            &mut state.saw_tool_calls,
                        ) {
                            Ok(chunk) if chunk.is_final => {
                                state.saw_done = true;
                                state.received_chunks += 1;
                                return Some((Ok(chunk), state));
                            }
                            Ok(_) => {
                                return Some((
                                    Err(AiBackendError::StreamInterrupted {
                                        reason: "Ollama NDJSON stream ended without done=true"
                                            .to_string(),
                                        received_chunks: state.received_chunks + 1,
                                    }),
                                    state,
                                ));
                            }
                            Err(err) => {
                                return Some((Err(err), state));
                            }
                        }
                    }

                    if !state.saw_done {
                        return Some((
                            Err(AiBackendError::StreamInterrupted {
                                reason: "Ollama NDJSON stream ended before receiving done=true"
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

fn is_ascii_whitespace_only(bytes: &[u8]) -> bool {
    bytes.iter().all(|b| b.is_ascii_whitespace())
}

fn parse_ndjson_chunk(
    line_bytes: &[u8],
    model_name: &str,
    next_tool_call_index: &mut usize,
    saw_tool_calls: &mut bool,
) -> AiResult<ChatStreamChunk> {
    let line_str =
        std::str::from_utf8(line_bytes).map_err(|_| AiBackendError::StreamProtocolError {
            reason: "Ollama NDJSON chunk contained invalid UTF-8".to_string(),
        })?;

    let parsed: OllamaChatResponse =
        serde_json::from_str(line_str).map_err(|_| AiBackendError::StreamProtocolError {
            reason: "failed to parse Ollama NDJSON chunk as JSON".to_string(),
        })?;

    if let Some(err_msg) = parsed.error.as_deref() {
        return Err(map_ollama_error_message(err_msg, Some(model_name)));
    }

    let (delta_content, delta_reasoning, delta_tool_calls) = match parsed.message {
        Some(msg) => {
            let content = msg.content.filter(|s| !s.is_empty());
            let reasoning = msg.thinking.filter(|s| !s.is_empty());
            let converted_calls = convert_ollama_tool_calls(msg.tool_calls)?;
            let deltas: Vec<ToolCallDelta> = converted_calls
                .into_iter()
                .map(|tc| {
                    let index = *next_tool_call_index;
                    *next_tool_call_index += 1;
                    let id = if tc.id.starts_with("ollama_tc_") {
                        format!("ollama_tc_{index}")
                    } else {
                        tc.id
                    };
                    ToolCallDelta {
                        index,
                        id: Some(id),
                        name: Some(tc.name),
                        arguments_delta: Some(tc.arguments_json),
                    }
                })
                .collect();
            if !deltas.is_empty() {
                *saw_tool_calls = true;
            }
            (content, reasoning, deltas)
        }
        None => (None, None, Vec::new()),
    };

    let finish_reason = if parsed.done {
        Some(resolve_finish_reason(
            parsed.done_reason.as_deref(),
            *saw_tool_calls,
        ))
    } else {
        None
    };

    Ok(ChatStreamChunk {
        delta_content,
        delta_reasoning,
        delta_tool_calls,
        finish_reason,
        usage: build_token_usage(parsed.prompt_eval_count, parsed.eval_count),
        is_final: parsed.done,
    })
}

#[derive(Debug, Deserialize)]
struct OllamaVersionResponse {
    version: Option<String>,
}

#[derive(Debug, Deserialize)]
struct OllamaTagsResponse {
    #[serde(default)]
    models: Vec<OllamaTagEntry>,
}

#[derive(Debug, Deserialize)]
struct OllamaTagEntry {
    #[serde(default)]
    name: String,
    model: Option<String>,
    details: Option<OllamaModelDetails>,
}

#[derive(Debug, Default, Deserialize)]
struct OllamaModelDetails {
    parameter_size: Option<String>,
    quantization_level: Option<String>,
    family: Option<String>,
    context_length: Option<u32>,
}

#[derive(Debug, Deserialize)]
struct OllamaShowResponse {
    #[serde(default)]
    model_info: Option<serde_json::Map<String, serde_json::Value>>,
    parameters: Option<String>,
    error: Option<String>,
}

#[derive(Debug, Deserialize)]
struct OllamaErrorPayload {
    error: Option<String>,
}

#[derive(Debug, Deserialize)]
struct OllamaChatResponse {
    model: Option<String>,
    message: Option<OllamaChatMessage>,
    #[serde(default)]
    done: bool,
    done_reason: Option<String>,
    prompt_eval_count: Option<u32>,
    eval_count: Option<u32>,
    error: Option<String>,
}

#[derive(Debug, Deserialize)]
struct OllamaChatMessage {
    role: Option<String>,
    content: Option<String>,
    thinking: Option<String>,
    tool_calls: Option<Vec<OllamaToolCall>>,
}

#[derive(Debug, Deserialize, Serialize)]
struct OllamaToolCall {
    id: Option<String>,
    function: OllamaToolFunction,
}

#[derive(Debug, Deserialize, Serialize)]
struct OllamaToolFunction {
    name: String,
    arguments: Option<serde_json::Value>,
}

#[cfg(test)]
#[path = "ollama_tests.rs"]
mod tests;
