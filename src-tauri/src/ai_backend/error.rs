use serde::{Deserialize, Serialize};
use std::fmt;

/// Supported local AI backend categories (§6.3).
/// llama.cpp and LM Studio connect via `OpenAiCompatible` without dedicated adapters.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BackendKind {
    Ollama,
    #[serde(rename = "openai_compatible")]
    OpenAiCompatible,
}

impl fmt::Display for BackendKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Ollama => f.write_str("ollama"),
            Self::OpenAiCompatible => f.write_str("openai_compatible"),
        }
    }
}

/// Core capabilities covered by the common AI backend interface (§6.1).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BackendFeature {
    ChatCompletion,
    Streaming,
    ModelListing,
    ToolCalling,
    StructuredOutput,
    ModelContextInfo,
    ApiAuthentication,
    ConnectionStatus,
}

impl fmt::Display for BackendFeature {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let label = match self {
            Self::ChatCompletion => "chat_completion",
            Self::Streaming => "streaming",
            Self::ModelListing => "model_listing",
            Self::ToolCalling => "tool_calling",
            Self::StructuredOutput => "structured_output",
            Self::ModelContextInfo => "model_context_info",
            Self::ApiAuthentication => "api_authentication",
            Self::ConnectionStatus => "connection_status",
        };
        f.write_str(label)
    }
}

/// Common error type across all AI backend adapters and the I/O pipeline (§6.1, §6.2, §6.4).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum AiBackendError {
    /// Local endpoint violated D-C1 (`127.0.0.1` only) or D-P0-04 (`1024..=65535` explicit port).
    InvalidEndpoint { reason: String },
    /// Failed to establish or maintain TCP/HTTP connection to the local backend.
    ConnectionFailed { reason: String },
    /// Redirect, proxy bypass, or runtime endpoint re-verification failed.
    SecurityPolicyBlocked { reason: String },
    /// Request or stream timed out in the specified phase.
    Timeout { phase: String, timeout_ms: u64 },
    /// Authentication failed or required credentials were missing/rejected.
    AuthenticationFailed { reason: String },
    /// Requested model was not available on the backend.
    ModelNotFound { model: String },
    /// Backend returned a non-success HTTP status code.
    HttpError { status: u16, body: String },
    /// Requested feature is unsupported on this backend/model (§6.2).
    UnsupportedFeature {
        backend: BackendKind,
        feature: BackendFeature,
        reason: String,
    },
    /// Caller supplied an invalid request (e.g., empty model name or empty messages).
    InvalidRequest { reason: String },
    /// Streaming ended prematurely before completion or failed mid-stream.
    StreamInterrupted {
        reason: String,
        received_chunks: usize,
    },
    /// Streaming frame (SSE / NDJSON) violated protocol framing.
    StreamProtocolError { reason: String },
    /// Backend protocol payload could not be parsed.
    InvalidBackendResponse { reason: String },
    /// Model output structure could not be safely restored or validated (§6.4).
    /// Callers must never execute commands when this error occurs.
    MalformedModelOutput { reason: String, raw_excerpt: String },
    /// Operation was cancelled before completion.
    Cancelled,
}

const MAX_RAW_EXCERPT_BYTES: usize = 256;

impl AiBackendError {
    /// Constructs `MalformedModelOutput` with a UTF-8-safe bounded excerpt.
    pub fn malformed_model_output(reason: impl Into<String>, raw: &str) -> Self {
        Self::MalformedModelOutput {
            reason: reason.into(),
            raw_excerpt: truncate_utf8_with_ellipsis(raw, MAX_RAW_EXCERPT_BYTES),
        }
    }

    /// Constructs `UnsupportedFeature` for clear §6.2 error reporting.
    pub fn unsupported(
        backend: BackendKind,
        feature: BackendFeature,
        reason: impl Into<String>,
    ) -> Self {
        Self::UnsupportedFeature {
            backend,
            feature,
            reason: reason.into(),
        }
    }
}

fn truncate_utf8_with_ellipsis(input: &str, max_bytes: usize) -> String {
    if input.len() <= max_bytes {
        return input.to_string();
    }
    let mut end = max_bytes;
    while end > 0 && !input.is_char_boundary(end) {
        end -= 1;
    }
    format!("{}...", &input[..end])
}

impl fmt::Display for AiBackendError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidEndpoint { reason } => write!(f, "Invalid local AI endpoint: {reason}"),
            Self::ConnectionFailed { reason } => {
                write!(f, "AI backend connection failed: {reason}")
            }
            Self::SecurityPolicyBlocked { reason } => {
                write!(f, "AI connection blocked by security policy: {reason}")
            }
            Self::Timeout { phase, timeout_ms } => {
                write!(
                    f,
                    "AI request timed out during {phase} after {timeout_ms}ms"
                )
            }
            Self::AuthenticationFailed { reason } => {
                write!(f, "AI backend authentication failed: {reason}")
            }
            Self::ModelNotFound { model } => write!(f, "AI model not found: {model}"),
            Self::HttpError { status, body } => {
                write!(f, "AI backend HTTP error ({status}): {body}")
            }
            Self::UnsupportedFeature {
                backend,
                feature,
                reason,
            } => write!(
                f,
                "Unsupported feature '{feature}' on backend '{backend}': {reason}"
            ),
            Self::InvalidRequest { reason } => write!(f, "Invalid AI request: {reason}"),
            Self::StreamInterrupted {
                reason,
                received_chunks,
            } => write!(
                f,
                "AI stream interrupted after {received_chunks} chunks: {reason}"
            ),
            Self::StreamProtocolError { reason } => {
                write!(f, "AI stream protocol error: {reason}")
            }
            Self::InvalidBackendResponse { reason } => {
                write!(f, "Invalid AI backend response: {reason}")
            }
            Self::MalformedModelOutput {
                reason,
                raw_excerpt,
            } => write!(
                f,
                "Malformed model output ({reason}); raw excerpt: {raw_excerpt}"
            ),
            Self::Cancelled => f.write_str("AI request was cancelled"),
        }
    }
}

impl std::error::Error for AiBackendError {}

pub type AiResult<T> = Result<T, AiBackendError>;
