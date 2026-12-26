use crate::ai_backend::error::{AiBackendError, AiResult, BackendFeature, BackendKind};
use crate::ai_backend::sanitizer::{
    extract_structured_output_with, sanitize_model_output, SanitizedOutput, ValidatedModelOutput,
};
use crate::ai_backend::types::{
    BackendCapabilities, CapabilitySupport, ChatCompletionRequest, ChatCompletionResponse,
    ChatMessage, FinishReason, LocalAiEndpoint, MessageRole, ResponseFormat, ToolChoice,
};
use crate::ai_backend::AiBackend;
use parking_lot::RwLock;
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;

/// Controls how HTTP 200 responses without `tool_calls` are interpreted when `tools` are supplied.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ToolExpectation {
    /// Normal chat mode (`ToolChoice::Auto`): a plain text answer without `tool_calls` is valid.
    Optional,
    /// Tool/agent pipeline mode: receiving HTTP 200 with empty `tool_calls` indicates silent non-support (Plan B).
    Expected,
}

/// Reason why the common pipeline switched to text-based JSON fallback (§6.4).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TextFallbackReason {
    ToolCallingNotSupported,
    StructuredOutputNotSupported,
    BothNotSupported,
    SilentToolCallingNoOp,
}

/// Execution mode reported back to callers so fallback is always observable (§6.4).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "mode", rename_all = "snake_case")]
pub enum PipelineExecutionMode {
    Native,
    TextFallback {
        reason: TextFallbackReason,
        retried_after_native: bool,
    },
}

/// Key identifying a specific backend endpoint + model for runtime capability tracking.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct CapabilityKey {
    pub backend: BackendKind,
    pub endpoint: String,
    pub model: String,
}

impl CapabilityKey {
    pub fn new(backend: BackendKind, endpoint: &LocalAiEndpoint, model: &str) -> Self {
        Self {
            backend,
            endpoint: endpoint.normalized_base_url(),
            model: model.trim().to_string(),
        }
    }
}

/// Runtime three-state (`Supported` / `Unsupported` / `Unknown`) capability manager (§6.2).
///
/// Seeds from each adapter's static `capabilities()` declaration and updates strictly from
/// observed runtime responses (never guesses `Supported` without evidence, and never sends
/// unsolicited probe requests).
#[derive(Debug, Default)]
pub struct CapabilityRegistry {
    entries: RwLock<HashMap<CapabilityKey, BackendCapabilities>>,
}

impl CapabilityRegistry {
    pub fn new() -> Self {
        Self::default()
    }

    /// Resolves effective capabilities for `(backend, model)`, seeding from static declarations if unseen.
    pub fn resolve(&self, backend: &dyn AiBackend, model: &str) -> BackendCapabilities {
        let key = CapabilityKey::new(backend.kind(), backend.endpoint(), model);
        if let Some(existing) = self.entries.read().get(&key) {
            return existing.clone();
        }
        let seeded = backend.capabilities(Some(model));
        let mut guard = self.entries.write();
        guard.entry(key).or_insert(seeded).clone()
    }

    /// Returns stored capabilities if already tracked.
    pub fn get(
        &self,
        backend: BackendKind,
        endpoint: &LocalAiEndpoint,
        model: &str,
    ) -> Option<BackendCapabilities> {
        let key = CapabilityKey::new(backend, endpoint, model);
        self.entries.read().get(&key).cloned()
    }

    /// Explicitly sets capabilities for a backend/model (for tests or Step 3.6 config overrides).
    pub fn set(
        &self,
        backend: BackendKind,
        endpoint: &LocalAiEndpoint,
        model: &str,
        caps: BackendCapabilities,
    ) {
        let key = CapabilityKey::new(backend, endpoint, model);
        self.entries.write().insert(key, caps);
    }

    /// Updates capability state when an observed backend error indicates unsupported functionality.
    pub fn record_error(
        &self,
        backend: &dyn AiBackend,
        model: &str,
        error: &AiBackendError,
    ) -> BackendCapabilities {
        let mut caps = self.resolve(backend, model);
        if let AiBackendError::UnsupportedFeature { feature, .. } = error {
            set_feature_support(&mut caps, *feature, CapabilitySupport::Unsupported);
            let key = CapabilityKey::new(backend.kind(), backend.endpoint(), model);
            self.entries.write().insert(key, caps.clone());
        }
        caps
    }

    /// Records positive runtime evidence that a feature works on `(backend, model)`.
    pub fn record_supported(
        &self,
        backend: &dyn AiBackend,
        model: &str,
        feature: BackendFeature,
    ) -> BackendCapabilities {
        let mut caps = self.resolve(backend, model);
        set_feature_support(&mut caps, feature, CapabilitySupport::Supported);
        let key = CapabilityKey::new(backend.kind(), backend.endpoint(), model);
        self.entries.write().insert(key, caps.clone());
        caps
    }

    /// Plan B: marks `tool_calling` as `Unsupported` when a tool-expecting request received HTTP 200
    /// without any `tool_calls`.
    pub fn record_silent_tool_calling_noop(
        &self,
        backend: &dyn AiBackend,
        model: &str,
    ) -> BackendCapabilities {
        let mut caps = self.resolve(backend, model);
        caps.tool_calling = CapabilitySupport::Unsupported;
        let key = CapabilityKey::new(backend.kind(), backend.endpoint(), model);
        self.entries.write().insert(key, caps.clone());
        caps
    }
}

fn set_feature_support(
    caps: &mut BackendCapabilities,
    feature: BackendFeature,
    support: CapabilitySupport,
) {
    match feature {
        BackendFeature::ChatCompletion => caps.chat_completion = support,
        BackendFeature::Streaming => caps.streaming = support,
        BackendFeature::ModelListing => caps.model_listing = support,
        BackendFeature::ToolCalling => caps.tool_calling = support,
        BackendFeature::StructuredOutput => caps.structured_output = support,
        BackendFeature::ModelContextInfo => caps.model_context_info = support,
        BackendFeature::ApiAuthentication => caps.api_authentication = support,
        BackendFeature::ConnectionStatus => caps.connection_status = support,
    }
}

/// Result of common chat execution with capability tracking and text-based fallback (§6.2, §6.4).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PipelineChatResult {
    pub response: ChatCompletionResponse,
    pub sanitized: SanitizedOutput,
    pub execution_mode: PipelineExecutionMode,
    pub effective_capabilities: BackendCapabilities,
}

/// Result of common structured-output execution with capability tracking and text-based fallback (§6.2, §6.4).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PipelineStructuredResult<T> {
    pub response: ChatCompletionResponse,
    pub validated: ValidatedModelOutput<T>,
    pub execution_mode: PipelineExecutionMode,
    pub effective_capabilities: BackendCapabilities,
    /// `true` when extraction/validation returned `MalformedModelOutput` on the first response
    /// and the same effective request was resent once (R1).
    pub output_retried: bool,
}

/// Executes a chat request through the common capability-aware pipeline (§6.2, §6.4, Plan B + 1 retry).
///
/// - When requested `ToolCalling` or `StructuredOutput` is `Unsupported` / `Unknown`, switches
///   upfront to text-based JSON mode without sending native `tools` / `response_format`.
/// - When `Supported` is attempted and the backend either returns `UnsupportedFeature` or (under
///   Plan B when tool calling is required/expected) returns HTTP 200 with empty `tool_calls`,
///   updates `registry` to `Unsupported` and retries strictly ONCE in text-based mode.
pub async fn execute_chat_with_capabilities(
    backend: &dyn AiBackend,
    registry: &CapabilityRegistry,
    request: ChatCompletionRequest,
    tool_expectation: ToolExpectation,
) -> AiResult<PipelineChatResult> {
    request.validate()?;
    let caps = registry.resolve(backend, &request.model);
    if caps.chat_completion == CapabilitySupport::Unsupported {
        return Err(AiBackendError::unsupported(
            backend.kind(),
            BackendFeature::ChatCompletion,
            "chat completion is unsupported by this backend",
        ));
    }

    if let Some(reason) = upfront_fallback_reason(&request, &caps) {
        let fallback_req = build_text_fallback_request(&request, reason);
        let response = backend.chat_completion(fallback_req).await?;
        let sanitized = sanitize_model_output(&response.message.content)?;
        return Ok(PipelineChatResult {
            response,
            sanitized,
            execution_mode: PipelineExecutionMode::TextFallback {
                reason,
                retried_after_native: false,
            },
            effective_capabilities: caps,
        });
    }

    match backend.chat_completion(request.clone()).await {
        Ok(response) => {
            if response.message.tool_calls.is_empty()
                && should_treat_empty_tool_calls_as_noop(&request, tool_expectation)
            {
                let updated_caps =
                    registry.record_silent_tool_calling_noop(backend, &request.model);
                let retry_reason = TextFallbackReason::SilentToolCallingNoOp;
                let fallback_req = build_text_fallback_request(&request, retry_reason);
                let retry_resp = backend.chat_completion(fallback_req).await?;
                let sanitized = sanitize_model_output(&retry_resp.message.content)?;
                return Ok(PipelineChatResult {
                    response: retry_resp,
                    sanitized,
                    execution_mode: PipelineExecutionMode::TextFallback {
                        reason: retry_reason,
                        retried_after_native: true,
                    },
                    effective_capabilities: updated_caps,
                });
            }

            let mut updated_caps = caps;
            if !response.message.tool_calls.is_empty() {
                updated_caps =
                    registry.record_supported(backend, &request.model, BackendFeature::ToolCalling);
            }
            let sanitized = sanitize_model_output(&response.message.content)?;
            Ok(PipelineChatResult {
                response,
                sanitized,
                execution_mode: PipelineExecutionMode::Native,
                effective_capabilities: updated_caps,
            })
        }
        Err(err) if is_fallback_recoverable_error(&err) => {
            let updated_caps = registry.record_error(backend, &request.model, &err);
            let reason = reason_from_error(&err);
            let fallback_req = build_text_fallback_request(&request, reason);
            let retry_resp = backend.chat_completion(fallback_req).await?;
            let sanitized = sanitize_model_output(&retry_resp.message.content)?;
            Ok(PipelineChatResult {
                response: retry_resp,
                sanitized,
                execution_mode: PipelineExecutionMode::TextFallback {
                    reason,
                    retried_after_native: true,
                },
                effective_capabilities: updated_caps,
            })
        }
        Err(err) => {
            registry.record_error(backend, &request.model, &err);
            Err(err)
        }
    }
}

/// Executes a structured-output request through the common capability-aware pipeline (§6.2, §6.4).
///
/// Both native responses and text-based fallback outputs pass through Step 3.1's stateful
/// sanitizer and strict schema deserialization/validation (`extract_structured_output_with`).
pub async fn execute_structured_with_capabilities<T: DeserializeOwned>(
    backend: &dyn AiBackend,
    registry: &CapabilityRegistry,
    request: ChatCompletionRequest,
    tool_expectation: ToolExpectation,
) -> AiResult<PipelineStructuredResult<T>> {
    execute_structured_with_capabilities_and_validator(
        backend,
        registry,
        request,
        tool_expectation,
        |_| Ok(()),
    )
    .await
}

/// Same as `execute_structured_with_capabilities` with an additional domain validator closure.
pub async fn execute_structured_with_capabilities_and_validator<T, F>(
    backend: &dyn AiBackend,
    registry: &CapabilityRegistry,
    request: ChatCompletionRequest,
    tool_expectation: ToolExpectation,
    validator: F,
) -> AiResult<PipelineStructuredResult<T>>
where
    T: DeserializeOwned,
    F: Fn(&T) -> Result<(), String>,
{
    request.validate()?;
    let caps = registry.resolve(backend, &request.model);
    if caps.chat_completion == CapabilitySupport::Unsupported {
        return Err(AiBackendError::unsupported(
            backend.kind(),
            BackendFeature::ChatCompletion,
            "chat completion is unsupported by this backend",
        ));
    }

    if let Some(reason) = upfront_fallback_reason(&request, &caps) {
        let fallback_req = build_text_fallback_request(&request, reason);
        let response = backend.chat_completion(fallback_req.clone()).await?;
        let (response, validated, output_retried) =
            extract_with_single_output_retry::<T, _>(backend, &fallback_req, response, &validator)
                .await?;
        return Ok(PipelineStructuredResult {
            response,
            validated,
            execution_mode: PipelineExecutionMode::TextFallback {
                reason,
                retried_after_native: false,
            },
            effective_capabilities: caps,
            output_retried,
        });
    }

    match backend.chat_completion(request.clone()).await {
        Ok(response) => {
            if response.message.tool_calls.is_empty()
                && should_treat_empty_tool_calls_as_noop(&request, tool_expectation)
            {
                let updated_caps =
                    registry.record_silent_tool_calling_noop(backend, &request.model);
                let retry_reason = TextFallbackReason::SilentToolCallingNoOp;
                let fallback_req = build_text_fallback_request(&request, retry_reason);
                let retry_resp = backend.chat_completion(fallback_req.clone()).await?;
                let (retry_resp, validated, output_retried) =
                    extract_with_single_output_retry::<T, _>(
                        backend,
                        &fallback_req,
                        retry_resp,
                        &validator,
                    )
                    .await?;
                return Ok(PipelineStructuredResult {
                    response: retry_resp,
                    validated,
                    execution_mode: PipelineExecutionMode::TextFallback {
                        reason: retry_reason,
                        retried_after_native: true,
                    },
                    effective_capabilities: updated_caps,
                    output_retried,
                });
            }

            let mut updated_caps = caps;
            if !response.message.tool_calls.is_empty() {
                updated_caps =
                    registry.record_supported(backend, &request.model, BackendFeature::ToolCalling);
            }
            let (response, validated, output_retried) =
                extract_with_single_output_retry::<T, _>(backend, &request, response, &validator)
                    .await?;
            if request.requires_structured_output() {
                updated_caps = registry.record_supported(
                    backend,
                    &request.model,
                    BackendFeature::StructuredOutput,
                );
            }
            Ok(PipelineStructuredResult {
                response,
                validated,
                execution_mode: PipelineExecutionMode::Native,
                effective_capabilities: updated_caps,
                output_retried,
            })
        }
        Err(err) if is_fallback_recoverable_error(&err) => {
            let updated_caps = registry.record_error(backend, &request.model, &err);
            let reason = reason_from_error(&err);
            let fallback_req = build_text_fallback_request(&request, reason);
            let retry_resp = backend.chat_completion(fallback_req.clone()).await?;
            let (retry_resp, validated, output_retried) = extract_with_single_output_retry::<T, _>(
                backend,
                &fallback_req,
                retry_resp,
                &validator,
            )
            .await?;
            Ok(PipelineStructuredResult {
                response: retry_resp,
                validated,
                execution_mode: PipelineExecutionMode::TextFallback {
                    reason,
                    retried_after_native: true,
                },
                effective_capabilities: updated_caps,
                output_retried,
            })
        }
        Err(err) => {
            registry.record_error(backend, &request.model, &err);
            Err(err)
        }
    }
}

const LENGTH_TRUNCATION_NOTE: &str = " [finish_reason=length: output may have been truncated]";

fn annotate_malformed_for_finish_reason(
    err: AiBackendError,
    finish_reason: FinishReason,
) -> AiBackendError {
    if finish_reason != FinishReason::Length {
        return err;
    }
    match err {
        AiBackendError::MalformedModelOutput {
            mut reason,
            raw_excerpt,
        } => {
            reason.push_str(LENGTH_TRUNCATION_NOTE);
            AiBackendError::MalformedModelOutput {
                reason,
                raw_excerpt,
            }
        }
        other => other,
    }
}

async fn extract_with_single_output_retry<T, F>(
    backend: &dyn AiBackend,
    effective_request: &ChatCompletionRequest,
    response: ChatCompletionResponse,
    validator: &F,
) -> AiResult<(ChatCompletionResponse, ValidatedModelOutput<T>, bool)>
where
    T: DeserializeOwned,
    F: Fn(&T) -> Result<(), String>,
{
    match extract_structured_output_with::<T, _>(&response.message.content, validator) {
        Ok(validated) => Ok((response, validated, false)),
        Err(AiBackendError::MalformedModelOutput { .. }) => {
            let retry_resp = backend.chat_completion(effective_request.clone()).await?;
            let validated =
                extract_structured_output_with::<T, _>(&retry_resp.message.content, validator)
                    .map_err(|err| {
                        annotate_malformed_for_finish_reason(err, retry_resp.finish_reason)
                    })?;
            Ok((retry_resp, validated, true))
        }
        Err(err) => Err(err),
    }
}

fn upfront_fallback_reason(
    request: &ChatCompletionRequest,
    caps: &BackendCapabilities,
) -> Option<TextFallbackReason> {
    let need_tools =
        request.requires_tool_calling() && caps.tool_calling != CapabilitySupport::Supported;
    let need_structured = request.requires_structured_output()
        && caps.structured_output != CapabilitySupport::Supported;

    match (need_tools, need_structured) {
        (true, true) => Some(TextFallbackReason::BothNotSupported),
        (true, false) => Some(TextFallbackReason::ToolCallingNotSupported),
        (false, true) => Some(TextFallbackReason::StructuredOutputNotSupported),
        (false, false) => None,
    }
}

fn should_treat_empty_tool_calls_as_noop(
    request: &ChatCompletionRequest,
    expectation: ToolExpectation,
) -> bool {
    if !request.requires_tool_calling() {
        return false;
    }
    matches!(
        request.tool_choice,
        Some(ToolChoice::Required | ToolChoice::Function { .. })
    ) || expectation == ToolExpectation::Expected
}

fn is_fallback_recoverable_error(err: &AiBackendError) -> bool {
    matches!(
        err,
        AiBackendError::UnsupportedFeature {
            feature: BackendFeature::ToolCalling | BackendFeature::StructuredOutput,
            ..
        }
    )
}

fn reason_from_error(err: &AiBackendError) -> TextFallbackReason {
    match err {
        AiBackendError::UnsupportedFeature {
            feature: BackendFeature::ToolCalling,
            ..
        } => TextFallbackReason::ToolCallingNotSupported,
        AiBackendError::UnsupportedFeature {
            feature: BackendFeature::StructuredOutput,
            ..
        } => TextFallbackReason::StructuredOutputNotSupported,
        _ => TextFallbackReason::BothNotSupported,
    }
}

/// Converts a native request into a text-based JSON mode request by stripping unsupported
/// protocol fields (`tools` / `tool_choice` / `response_format`) and appending minimal JSON
/// format guidance to the system prompt without dropping any existing safety instructions (§6.4).
pub fn build_text_fallback_request(
    original: &ChatCompletionRequest,
    reason: TextFallbackReason,
) -> ChatCompletionRequest {
    let mut fallback = original.clone();

    let strip_tools = matches!(
        reason,
        TextFallbackReason::ToolCallingNotSupported
            | TextFallbackReason::BothNotSupported
            | TextFallbackReason::SilentToolCallingNoOp
    );
    let strip_response_format = matches!(
        reason,
        TextFallbackReason::StructuredOutputNotSupported
            | TextFallbackReason::BothNotSupported
            | TextFallbackReason::SilentToolCallingNoOp
    );

    if strip_tools {
        fallback.tools.clear();
        fallback.tool_choice = None;
    }
    if strip_response_format {
        fallback.response_format = None;
    }

    let guidance = build_minimal_json_guidance(original, strip_tools);
    if let Some(sys_msg) = fallback
        .messages
        .iter_mut()
        .find(|m| m.role == MessageRole::System)
    {
        if !sys_msg.content.trim().is_empty() {
            sys_msg.content.push_str("\n\n");
        }
        sys_msg.content.push_str(&guidance);
    } else {
        fallback.messages.insert(0, ChatMessage::system(guidance));
    }

    fallback
}

fn build_minimal_json_guidance(original: &ChatCompletionRequest, include_tools: bool) -> String {
    let mut parts = Vec::new();
    parts.push(
        "[TEXT-BASED JSON MODE] Native tool calling / structured output is unavailable. \
         Respond with ONLY a single valid JSON object (no markdown fences or extra prose)."
            .to_string(),
    );

    if include_tools && !original.tools.is_empty() {
        let tool_list: Vec<String> = original
            .tools
            .iter()
            .map(|t| format!("{} ({})", t.name, t.description))
            .collect();
        parts.push(format!("Available tools: {}", tool_list.join("; ")));
        parts.push(
            "Minimal JSON example for tool invocation:\n\
             {\"tool\": \"<tool_name>\", \"arguments\": {}}"
                .to_string(),
        );
    }

    if let Some(format) = &original.response_format {
        match format {
            ResponseFormat::Text => {}
            ResponseFormat::JsonObject => {
                parts.push("Minimal JSON example:\n{\"result\": \"<value>\"}".to_string());
            }
            ResponseFormat::JsonSchema { name, schema, .. } => {
                let compact_schema =
                    serde_json::to_string(schema).unwrap_or_else(|_| "{}".to_string());
                parts.push(format!(
                    "Match JSON schema '{name}' strictly:\n{compact_schema}"
                ));
            }
        }
    }

    parts.join("\n")
}

#[cfg(test)]
#[path = "capabilities_tests.rs"]
mod tests;
