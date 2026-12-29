pub mod budget;
pub mod capabilities;
pub mod credentials;
pub mod error;
pub mod ollama;
pub mod openai_compat;
pub mod sanitizer;
pub mod service;
pub mod settings_api;
pub mod transport;
pub mod types;

#[cfg(test)]
mod tests;

pub use budget::{
    allocate_token_budget, estimate_tokens, BudgetAllocation, BudgetSegment, BudgetSource,
    ContextSegmentPriority, TokenBudget,
};
pub use capabilities::{
    build_text_fallback_request, execute_chat_with_capabilities,
    execute_structured_with_capabilities, execute_structured_with_capabilities_and_validator,
    CapabilityKey, CapabilityRegistry, PipelineChatResult, PipelineExecutionMode,
    PipelineStructuredResult, TextFallbackReason, ToolExpectation,
};
pub use credentials::AiCredentialStore;
pub use error::{AiBackendError, AiResult, BackendFeature, BackendKind};
pub use ollama::OllamaAdapter;
pub use openai_compat::OpenAiCompatAdapter;
pub use sanitizer::{
    extract_structured_output, extract_structured_output_with, parse_model_output_diagnostics,
    sanitize_model_output, CodeFenceBlock, ModelOutputDiagnostics, SanitizeAnomaly,
    SanitizedOutput, ThinkTagKind, ValidatedModelOutput,
};
pub use settings_api::{
    build_backend_adapter, check_backend_connection_for_settings, check_backend_with_adapter,
    is_legacy_localhost_url, migrate_legacy_localhost_endpoint, model_switch_hint, to_user_error,
    to_user_error_for_locale, AiBackendErrorInfo, AiBackendStatusPayload, MODEL_SWITCH_HINT,
};
pub use transport::{
    ApiPath, HttpMethod, LocalHttpRequest, LocalHttpResponse, LocalHttpStreamResponse,
    LocalHttpTransport, ReqwestLocalTransport, TransportByteStream,
};
pub use types::{
    coalesce_consecutive_role_messages, ApiAuth, AuthSchemeKind, AuthStatus, BackendCapabilities,
    BackendConfig, CapabilitySupport, ChatCompletionRequest, ChatCompletionResponse, ChatMessage,
    ChatStream, ChatStreamChunk, ConnectionState, ConnectionStatus, ContextInfoSource,
    FinishReason, LocalAiEndpoint, LocalAiPort, LocalAiScheme, MessageRole, ModelContextInfo,
    ModelInfo, ResponseFormat, SecretString, StreamTermination, TokenUsage, ToolCall,
    ToolCallDelta, ToolChoice, ToolDefinition, CONTEXT_INPUT_BUDGET_PERCENT, DEFAULT_OLLAMA_PORT,
    DEFAULT_OPENAI_COMPAT_PORT, UNKNOWN_CONTEXT_INPUT_TOKEN_LIMIT,
};

use futures_util::future::BoxFuture;
use serde::de::DeserializeOwned;

/// Common asynchronous interface for all local AI backends (§6.1, §6.3).
///
/// Adapters (`OllamaAdapter` in Step 3.2, `OpenAiCompatAdapter` in Step 3.3) must implement
/// protocol translation only and must not implement custom URL relaxation, token budgeting,
/// or output sanitization (§6.4 / Step 0.8 §3.2).
pub trait AiBackend: Send + Sync {
    /// Returns the backend kind (`Ollama` or `OpenAiCompatible`).
    fn kind(&self) -> BackendKind;

    /// Returns the strictly validated local endpoint (`127.0.0.1:<1024..=65535>`).
    fn endpoint(&self) -> &LocalAiEndpoint;

    /// Returns the current secret-free authentication status (§6.1 API Authentication).
    fn auth_status(&self) -> AuthStatus;

    /// Returns backend or per-model capability support (§6.2).
    fn capabilities(&self, model: Option<&str>) -> BackendCapabilities;

    /// Checks connectivity and availability of the local backend (§6.1 Connection Status).
    fn check_connection(&self) -> BoxFuture<'_, AiResult<ConnectionStatus>>;

    /// Lists models available on the local backend (§6.1 Model Listing).
    fn list_models(&self) -> BoxFuture<'_, AiResult<Vec<ModelInfo>>>;

    /// Retrieves context window metadata for the specified model (§6.1 Model Context Information).
    fn model_context_info<'a>(
        &'a self,
        model: &'a str,
    ) -> BoxFuture<'a, AiResult<ModelContextInfo>>;

    /// Executes a non-streaming chat completion (§6.1 Chat Completion / Tool Calling / Structured Output).
    fn chat_completion(
        &self,
        request: ChatCompletionRequest,
    ) -> BoxFuture<'_, AiResult<ChatCompletionResponse>>;

    /// Executes a streaming chat completion (§6.1 Streaming).
    fn stream_chat(&self, request: ChatCompletionRequest) -> BoxFuture<'_, AiResult<ChatStream>>;
}

/// Validates request invariants and checks declared feature support before adapter dispatch (§6.2).
///
/// Note: Capability fallback (text-based mode for `Unsupported`/`Unknown`) is implemented in Step 3.5;
/// in Step 3.1, calling an explicitly `Unsupported` feature fails closed with `UnsupportedFeature`.
pub fn validate_request_for_backend(
    backend: &dyn AiBackend,
    request: &ChatCompletionRequest,
    streaming: bool,
) -> AiResult<()> {
    request.validate()?;
    let caps = backend.capabilities(Some(&request.model));
    let kind = backend.kind();

    if caps.chat_completion == CapabilitySupport::Unsupported {
        return Err(AiBackendError::unsupported(
            kind,
            BackendFeature::ChatCompletion,
            "chat completion is unsupported by this backend",
        ));
    }
    if streaming && caps.streaming == CapabilitySupport::Unsupported {
        return Err(AiBackendError::unsupported(
            kind,
            BackendFeature::Streaming,
            "streaming is unsupported by this backend",
        ));
    }
    if request.requires_tool_calling() && caps.tool_calling == CapabilitySupport::Unsupported {
        return Err(AiBackendError::unsupported(
            kind,
            BackendFeature::ToolCalling,
            "native tool calling is unsupported by this backend/model",
        ));
    }
    if request.requires_structured_output()
        && caps.structured_output == CapabilitySupport::Unsupported
    {
        return Err(AiBackendError::unsupported(
            kind,
            BackendFeature::StructuredOutput,
            "native structured output is unsupported by this backend/model",
        ));
    }

    Ok(())
}

/// Shared output pipeline entry point (§6.4): executes a chat completion through `backend`
/// and runs the common stateful output sanitizer on the response.
pub async fn complete_and_sanitize(
    backend: &dyn AiBackend,
    request: ChatCompletionRequest,
) -> AiResult<(ChatCompletionResponse, SanitizedOutput)> {
    validate_request_for_backend(backend, &request, false)?;
    let response = backend.chat_completion(request).await?;
    let sanitized = sanitize_model_output(&response.message.content)?;
    Ok((response, sanitized))
}

/// Shared structured-output pipeline entry point (§6.4): executes a chat completion through `backend`,
/// sanitizes `<think>` / code fences, verifies a unique JSON object candidate, and deserializes/validates `T`.
pub async fn complete_structured<T: DeserializeOwned>(
    backend: &dyn AiBackend,
    request: ChatCompletionRequest,
) -> AiResult<(ChatCompletionResponse, ValidatedModelOutput<T>)> {
    validate_request_for_backend(backend, &request, false)?;
    let response = backend.chat_completion(request).await?;
    let validated = extract_structured_output::<T>(&response.message.content)?;
    Ok((response, validated))
}

/// Shared structured-output pipeline with an additional domain validator closure.
pub async fn complete_structured_with<T, F>(
    backend: &dyn AiBackend,
    request: ChatCompletionRequest,
    validator: F,
) -> AiResult<(ChatCompletionResponse, ValidatedModelOutput<T>)>
where
    T: DeserializeOwned,
    F: Fn(&T) -> Result<(), String>,
{
    validate_request_for_backend(backend, &request, false)?;
    let response = backend.chat_completion(request).await?;
    let validated = extract_structured_output_with::<T, F>(&response.message.content, validator)?;
    Ok((response, validated))
}
