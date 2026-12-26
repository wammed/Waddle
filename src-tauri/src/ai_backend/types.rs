use crate::ai_backend::error::{AiBackendError, AiResult, BackendFeature, BackendKind};
use futures_util::{Stream, StreamExt};
use serde::de::DeserializeOwned;
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use std::collections::BTreeMap;
use std::fmt;
use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::pin::Pin;
use std::task::{Context, Poll};

/// §6.4 fixed context budget ratio for known context limits (65%).
pub const CONTEXT_INPUT_BUDGET_PERCENT: u32 = 65;

/// §6.4 fixed fallback input token limit when model context limit is `Unknown`.
pub const UNKNOWN_CONTEXT_INPUT_TOKEN_LIMIT: u32 = 8192;

/// Default local Ollama port.
pub const DEFAULT_OLLAMA_PORT: u16 = 11434;

/// Default local OpenAI-compatible port (LM Studio convention).
pub const DEFAULT_OPENAI_COMPAT_PORT: u16 = 1234;

/// Allowed schemes for local AI endpoints (D-C1 / Step 0.5).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum LocalAiScheme {
    Http,
    Https,
}

impl LocalAiScheme {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Http => "http",
            Self::Https => "https",
        }
    }
}

impl fmt::Display for LocalAiScheme {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// Strictly validated non-privileged TCP port (`1024..=65535`, D-P0-04).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize)]
pub struct LocalAiPort(u16);

impl LocalAiPort {
    pub const MIN: u16 = 1024;
    pub const MAX: u16 = 65535;

    /// Validates an integer port is within the non-privileged range `1024..=65535`.
    pub fn new(port: u16) -> AiResult<Self> {
        if port < Self::MIN {
            return Err(AiBackendError::InvalidEndpoint {
                reason: format!(
                    "port {port} is outside allowed non-privileged range {}..={}",
                    Self::MIN,
                    Self::MAX
                ),
            });
        }
        Ok(Self(port))
    }

    /// Parses a raw port string, rejecting leading zeros (e.g., `011434`, `0`),
    /// non-ASCII digits, out-of-range values, and privileged ports.
    pub fn parse_strict(raw: &str) -> AiResult<Self> {
        if raw.is_empty() || raw.len() > 5 {
            return Err(AiBackendError::InvalidEndpoint {
                reason: format!("invalid port '{raw}': explicit port 1024..=65535 required"),
            });
        }
        if raw.starts_with('0') {
            return Err(AiBackendError::InvalidEndpoint {
                reason: format!("invalid port '{raw}': leading zeros are forbidden"),
            });
        }
        if !raw.bytes().all(|b| b.is_ascii_digit()) {
            return Err(AiBackendError::InvalidEndpoint {
                reason: format!("invalid port '{raw}': must contain ASCII digits only"),
            });
        }
        let port = raw
            .parse::<u16>()
            .map_err(|_| AiBackendError::InvalidEndpoint {
                reason: format!("invalid port '{raw}': out of 16-bit range"),
            })?;
        Self::new(port)
    }

    pub fn get(self) -> u16 {
        self.0
    }
}

impl<'de> Deserialize<'de> for LocalAiPort {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        let raw = u16::deserialize(deserializer)?;
        Self::new(raw).map_err(serde::de::Error::custom)
    }
}

impl fmt::Display for LocalAiPort {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.0)
    }
}

/// Strongly-typed local AI endpoint bound strictly to IPv4 `127.0.0.1` and explicit port `1024..=65535`.
///
/// Private fields prevent adapters or callers from constructing an endpoint with arbitrary URLs,
/// `localhost`, `::1`, private LAN IPs, DNS hostnames, or alternative IP representations (D-C1, D-P0-04).
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct LocalAiEndpoint {
    scheme: LocalAiScheme,
    host: Ipv4Addr,
    port: LocalAiPort,
    base_path: String,
}

impl LocalAiEndpoint {
    /// Returns the default local Ollama endpoint (`http://127.0.0.1:11434`).
    pub fn default_ollama() -> Self {
        Self {
            scheme: LocalAiScheme::Http,
            host: Ipv4Addr::LOCALHOST,
            port: LocalAiPort(DEFAULT_OLLAMA_PORT),
            base_path: String::new(),
        }
    }

    /// Returns the default local OpenAI-compatible endpoint (`http://127.0.0.1:1234/v1`).
    pub fn default_openai_compat() -> Self {
        Self {
            scheme: LocalAiScheme::Http,
            host: Ipv4Addr::LOCALHOST,
            port: LocalAiPort(DEFAULT_OPENAI_COMPAT_PORT),
            base_path: "/v1".to_string(),
        }
    }

    /// Builds a validated `127.0.0.1` endpoint from typed components.
    pub fn from_parts(
        scheme: LocalAiScheme,
        port: LocalAiPort,
        base_path: Option<&str>,
    ) -> AiResult<Self> {
        let normalized_path = match base_path {
            None | Some("") | Some("/") => String::new(),
            Some(raw_path) => normalize_and_validate_path(raw_path)?,
        };
        let endpoint = Self {
            scheme,
            host: Ipv4Addr::LOCALHOST,
            port,
            base_path: normalized_path,
        };
        endpoint.verify_url_invariants()?;
        Ok(endpoint)
    }

    /// Stage 2 structural re-verification via `reqwest::Url::parse` (Step 0.5 / Step 3.4).
    /// Ensures the reconstructed URL matches D-C1 (`127.0.0.1` only) and D-P0-04 (`1024..=65535`).
    pub fn verify_url_invariants(&self) -> AiResult<()> {
        if self.host != Ipv4Addr::LOCALHOST {
            return Err(AiBackendError::SecurityPolicyBlocked {
                reason: "endpoint host must strictly be 127.0.0.1".to_string(),
            });
        }
        let port = LocalAiPort::new(self.port.get())?;
        let reconstructed = self.normalized_base_url();
        let parsed =
            reqwest::Url::parse(&reconstructed).map_err(|_| AiBackendError::InvalidEndpoint {
                reason: "failed Stage 2 URL validation".to_string(),
            })?;

        if parsed.scheme() != self.scheme.as_str() {
            return Err(AiBackendError::InvalidEndpoint {
                reason: "Stage 2 URL scheme mismatch".to_string(),
            });
        }
        if !parsed.username().is_empty() || parsed.password().is_some() {
            return Err(AiBackendError::InvalidEndpoint {
                reason: "userinfo is forbidden in local AI endpoint".to_string(),
            });
        }
        if parsed.host_str() != Some("127.0.0.1")
            || parsed.host_str().and_then(|h| h.parse::<Ipv4Addr>().ok())
                != Some(Ipv4Addr::LOCALHOST)
        {
            return Err(AiBackendError::InvalidEndpoint {
                reason: "Stage 2 host verification failed: only 127.0.0.1 is permitted".to_string(),
            });
        }
        if parsed.port() != Some(port.get()) {
            return Err(AiBackendError::InvalidEndpoint {
                reason: "Stage 2 port verification failed".to_string(),
            });
        }
        if parsed.query().is_some() || parsed.fragment().is_some() {
            return Err(AiBackendError::InvalidEndpoint {
                reason: "query and fragment are forbidden in local AI endpoint".to_string(),
            });
        }
        Ok(())
    }

    /// Parses and strictly validates an endpoint URL string before any WHATWG normalization can occur.
    ///
    /// Rejects `localhost`, `::1`, non-`127.0.0.1` IPs, alternate IPv4 notations (decimal/hex/octal/short),
    /// missing or privileged ports, leading-zero ports, userinfo (`@`), backslashes, queries, and fragments.
    pub fn parse(raw: &str) -> AiResult<Self> {
        let trimmed = raw.trim();
        if trimmed.is_empty() {
            return Err(AiBackendError::InvalidEndpoint {
                reason: "endpoint URL cannot be empty (explicit http://127.0.0.1:<port> required)"
                    .to_string(),
            });
        }

        if trimmed
            .chars()
            .any(|c| c.is_ascii_control() || c.is_whitespace())
        {
            return Err(AiBackendError::InvalidEndpoint {
                reason: "endpoint URL must not contain whitespace or control characters"
                    .to_string(),
            });
        }

        for forbidden in ['\\', '@', '?', '#'] {
            if trimmed.contains(forbidden) {
                return Err(AiBackendError::InvalidEndpoint {
                    reason: format!("endpoint URL contains forbidden character '{forbidden}'"),
                });
            }
        }

        let (scheme, rest) = if let Some(after) = strip_ascii_prefix_ignore_case(trimmed, "http://")
        {
            (LocalAiScheme::Http, after)
        } else if let Some(after) = strip_ascii_prefix_ignore_case(trimmed, "https://") {
            (LocalAiScheme::Https, after)
        } else {
            return Err(AiBackendError::InvalidEndpoint {
                reason: "endpoint scheme must be http:// or https://".to_string(),
            });
        };

        let (raw_authority, raw_path) = match rest.find('/') {
            Some(idx) => (&rest[..idx], Some(&rest[idx..])),
            None => (rest, None),
        };

        let Some(raw_port) = raw_authority.strip_prefix("127.0.0.1:") else {
            return Err(AiBackendError::InvalidEndpoint {
                reason: format!(
                    "host/authority '{raw_authority}' is forbidden; only literal 127.0.0.1:<port> is allowed"
                ),
            });
        };

        let port = LocalAiPort::parse_strict(raw_port)?;
        Self::from_parts(scheme, port, raw_path)
    }

    pub fn scheme(&self) -> LocalAiScheme {
        self.scheme
    }

    /// Always returns `127.0.0.1`.
    pub fn host(&self) -> Ipv4Addr {
        self.host
    }

    pub fn port(&self) -> LocalAiPort {
        self.port
    }

    pub fn socket_addr(&self) -> SocketAddr {
        SocketAddr::new(IpAddr::V4(self.host), self.port.get())
    }

    pub fn base_path(&self) -> &str {
        &self.base_path
    }

    pub fn normalized_base_url(&self) -> String {
        format!(
            "{}://{}:{}{}",
            self.scheme.as_str(),
            self.host,
            self.port.get(),
            self.base_path
        )
    }
}

fn strip_ascii_prefix_ignore_case<'a>(input: &'a str, prefix: &str) -> Option<&'a str> {
    if input.len() < prefix.len() {
        return None;
    }
    let (head, tail) = input.split_at(prefix.len());
    if head.eq_ignore_ascii_case(prefix) {
        Some(tail)
    } else {
        None
    }
}

const MAX_ENDPOINT_BASE_PATH_BYTES: usize = 128;

fn normalize_and_validate_path(raw_path: &str) -> AiResult<String> {
    if !raw_path.starts_with('/') {
        return Err(AiBackendError::InvalidEndpoint {
            reason: "endpoint path must start with '/'".to_string(),
        });
    }
    if raw_path.len() > MAX_ENDPOINT_BASE_PATH_BYTES {
        return Err(AiBackendError::InvalidEndpoint {
            reason: format!(
                "endpoint base path exceeds {MAX_ENDPOINT_BASE_PATH_BYTES} bytes limit"
            ),
        });
    }
    if raw_path
        .chars()
        .any(|c| c.is_ascii_control() || c.is_whitespace())
    {
        return Err(AiBackendError::InvalidEndpoint {
            reason: "endpoint path must not contain whitespace or control characters".to_string(),
        });
    }
    for forbidden in ['\\', '@', '?', '#', '%'] {
        if raw_path.contains(forbidden) {
            return Err(AiBackendError::InvalidEndpoint {
                reason: format!("endpoint path contains forbidden character '{forbidden}'"),
            });
        }
    }
    if !raw_path
        .bytes()
        .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'/' | b'-' | b'_' | b'.' | b'~'))
    {
        return Err(AiBackendError::InvalidEndpoint {
            reason: "endpoint base path may only contain [A-Za-z0-9._~/-]".to_string(),
        });
    }
    if raw_path.contains("//") {
        return Err(AiBackendError::InvalidEndpoint {
            reason: "endpoint path must not contain empty '//' segments".to_string(),
        });
    }

    let trimmed = raw_path.trim_end_matches('/');
    if trimmed.is_empty() {
        return Ok(String::new());
    }
    for segment in trimmed.split('/').skip(1) {
        if segment == "." || segment == ".." {
            return Err(AiBackendError::InvalidEndpoint {
                reason: "endpoint path must not contain traversal segments ('.' or '..')"
                    .to_string(),
            });
        }
    }
    Ok(trimmed.to_string())
}

impl fmt::Display for LocalAiEndpoint {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.normalized_base_url())
    }
}

impl Serialize for LocalAiEndpoint {
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: Serializer,
    {
        serializer.serialize_str(&self.normalized_base_url())
    }
}

impl<'de> Deserialize<'de> for LocalAiEndpoint {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        let raw = String::deserialize(deserializer)?;
        Self::parse(&raw).map_err(serde::de::Error::custom)
    }
}

/// Redacting wrapper for runtime API secrets.
/// Intentionally omits `Serialize`/`Deserialize` so credential persistence is not pre-decided before Step 3.6.
#[derive(Clone, PartialEq, Eq)]
pub struct SecretString(String);

impl SecretString {
    pub fn new(secret: impl Into<String>) -> Self {
        Self(secret.into())
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    pub fn expose_secret(&self) -> &str {
        &self.0
    }
}

impl fmt::Debug for SecretString {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("SecretString([REDACTED])")
    }
}

impl fmt::Display for SecretString {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("[REDACTED]")
    }
}

/// Non-secret authentication scheme descriptor (§6.1 API Authentication).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AuthSchemeKind {
    None,
    Bearer,
    ApiKeyHeader,
}

/// Runtime authentication configuration passed to an adapter (storage deferred to Step 3.6).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub enum ApiAuth {
    #[default]
    None,
    Bearer(SecretString),
    ApiKeyHeader {
        header_name: String,
        value: SecretString,
    },
}

impl ApiAuth {
    pub fn scheme_kind(&self) -> AuthSchemeKind {
        match self {
            Self::None => AuthSchemeKind::None,
            Self::Bearer(_) => AuthSchemeKind::Bearer,
            Self::ApiKeyHeader { .. } => AuthSchemeKind::ApiKeyHeader,
        }
    }

    pub fn to_status(&self) -> AuthStatus {
        match self {
            Self::None => AuthStatus::NotRequired,
            Self::Bearer(secret) if secret.is_empty() => AuthStatus::MissingRequired,
            Self::Bearer(_) => AuthStatus::Configured {
                scheme: AuthSchemeKind::Bearer,
            },
            Self::ApiKeyHeader { header_name, value } => {
                if header_name.trim().is_empty() || value.is_empty() {
                    AuthStatus::MissingRequired
                } else {
                    AuthStatus::Configured {
                        scheme: AuthSchemeKind::ApiKeyHeader,
                    }
                }
            }
        }
    }
}

/// Public, secret-free authentication status (§6.1).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "status", rename_all = "snake_case")]
pub enum AuthStatus {
    NotRequired,
    Configured { scheme: AuthSchemeKind },
    MissingRequired,
    Rejected { reason: String },
}

/// Support status for each backend feature (§6.2).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CapabilitySupport {
    Supported,
    Unsupported,
    Unknown,
}

/// Per-backend or per-model capability matrix (§6.1, §6.2).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BackendCapabilities {
    pub chat_completion: CapabilitySupport,
    pub streaming: CapabilitySupport,
    pub model_listing: CapabilitySupport,
    pub tool_calling: CapabilitySupport,
    pub structured_output: CapabilitySupport,
    pub model_context_info: CapabilitySupport,
    pub api_authentication: CapabilitySupport,
    pub connection_status: CapabilitySupport,
}

impl Default for BackendCapabilities {
    fn default() -> Self {
        Self {
            chat_completion: CapabilitySupport::Unknown,
            streaming: CapabilitySupport::Unknown,
            model_listing: CapabilitySupport::Unknown,
            tool_calling: CapabilitySupport::Unknown,
            structured_output: CapabilitySupport::Unknown,
            model_context_info: CapabilitySupport::Unknown,
            api_authentication: CapabilitySupport::Unknown,
            connection_status: CapabilitySupport::Unknown,
        }
    }
}

impl BackendCapabilities {
    pub fn support_for(&self, feature: BackendFeature) -> CapabilitySupport {
        match feature {
            BackendFeature::ChatCompletion => self.chat_completion,
            BackendFeature::Streaming => self.streaming,
            BackendFeature::ModelListing => self.model_listing,
            BackendFeature::ToolCalling => self.tool_calling,
            BackendFeature::StructuredOutput => self.structured_output,
            BackendFeature::ModelContextInfo => self.model_context_info,
            BackendFeature::ApiAuthentication => self.api_authentication,
            BackendFeature::ConnectionStatus => self.connection_status,
        }
    }
}

/// Origin of model context window metadata (§6.1).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ContextInfoSource {
    BackendApi,
    ModelMetadata,
    Unknown,
}

/// Model context window information (§6.1 Model Context Information).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ModelContextInfo {
    pub model: String,
    pub context_length: Option<u32>,
    pub max_output_tokens: Option<u32>,
    pub source: ContextInfoSource,
}

/// Model metadata returned by `list_models` (§6.1 Model Listing).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ModelInfo {
    pub id: String,
    pub display_name: Option<String>,
    pub context_length: Option<u32>,
    pub parameter_size: Option<String>,
    pub quantization: Option<String>,
    pub owned_by: Option<String>,
    pub capabilities: Option<BackendCapabilities>,
}

/// Connection health state (§6.1 Connection Status).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ConnectionState {
    Connected,
    Disconnected,
    Unauthorized,
    PolicyBlocked,
    Error,
}

/// Backend connection status payload (§6.1 Connection Status).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ConnectionStatus {
    pub backend: BackendKind,
    pub endpoint: LocalAiEndpoint,
    pub state: ConnectionState,
    pub latency_ms: Option<u64>,
    pub server_version: Option<String>,
    pub available_models_count: Option<usize>,
    pub error: Option<String>,
}

/// Backend configuration passed to initialize adapters without raw URL strings.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BackendConfig {
    pub kind: BackendKind,
    pub endpoint: LocalAiEndpoint,
    pub default_model: Option<String>,
}

/// Chat message role.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum MessageRole {
    System,
    User,
    Assistant,
    Tool,
}

/// Tool call emitted by a model (§6.1 Tool Calling).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ToolCall {
    pub id: String,
    pub name: String,
    pub arguments_json: String,
}

impl ToolCall {
    /// Parses `arguments_json` into the expected schema, returning `MalformedModelOutput` on failure.
    pub fn parse_arguments<T: DeserializeOwned>(&self) -> AiResult<T> {
        serde_json::from_str::<T>(&self.arguments_json).map_err(|err| {
            AiBackendError::malformed_model_output(
                format!("invalid tool call arguments for '{}': {err}", self.name),
                &self.arguments_json,
            )
        })
    }
}

/// Tool schema definition provided to the model (§6.1 Tool Calling).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ToolDefinition {
    pub name: String,
    pub description: String,
    pub parameters_schema: serde_json::Value,
}

/// Tool selection strategy for a completion request.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "mode", rename_all = "snake_case")]
pub enum ToolChoice {
    Auto,
    None,
    Required,
    Function { name: String },
}

/// Structured output constraint for a completion request (§6.1 Structured Output).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum ResponseFormat {
    Text,
    JsonObject,
    JsonSchema {
        name: String,
        description: Option<String>,
        schema: serde_json::Value,
        strict: bool,
    },
}

/// Single message in a chat conversation.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChatMessage {
    pub role: MessageRole,
    pub content: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tool_call_id: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub tool_calls: Vec<ToolCall>,
}

impl ChatMessage {
    pub fn system(content: impl Into<String>) -> Self {
        Self {
            role: MessageRole::System,
            content: content.into(),
            name: None,
            tool_call_id: None,
            tool_calls: Vec::new(),
        }
    }

    pub fn user(content: impl Into<String>) -> Self {
        Self {
            role: MessageRole::User,
            content: content.into(),
            name: None,
            tool_call_id: None,
            tool_calls: Vec::new(),
        }
    }

    pub fn assistant(content: impl Into<String>) -> Self {
        Self {
            role: MessageRole::Assistant,
            content: content.into(),
            name: None,
            tool_call_id: None,
            tool_calls: Vec::new(),
        }
    }

    pub fn tool_result(
        tool_call_id: impl Into<String>,
        name: Option<String>,
        content: impl Into<String>,
    ) -> Self {
        Self {
            role: MessageRole::Tool,
            content: content.into(),
            name,
            tool_call_id: Some(tool_call_id.into()),
            tool_calls: Vec::new(),
        }
    }
}

fn is_plain_message(msg: &ChatMessage) -> bool {
    msg.name.is_none() && msg.tool_call_id.is_none() && msg.tool_calls.is_empty()
}

/// Coalesces consecutive plain messages that share the same role by joining their contents
/// with `"\n\n"` while preserving order.
///
/// Messages carrying `name`, `tool_call_id`, or non-empty `tool_calls` are never merged
/// and act as boundaries so structured/tool messages remain intact.
pub fn coalesce_consecutive_role_messages(messages: Vec<ChatMessage>) -> Vec<ChatMessage> {
    let mut result: Vec<ChatMessage> = Vec::with_capacity(messages.len());
    for msg in messages {
        let can_merge = is_plain_message(&msg)
            && result
                .last()
                .is_some_and(|prev| is_plain_message(prev) && prev.role == msg.role);
        if can_merge {
            if let Some(prev) = result.last_mut() {
                prev.content.push_str("\n\n");
                prev.content.push_str(&msg.content);
            }
        } else {
            result.push(msg);
        }
    }
    result
}

/// Common chat completion request (§6.1).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ChatCompletionRequest {
    pub model: String,
    pub messages: Vec<ChatMessage>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub temperature: Option<f32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_tokens: Option<u32>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub stop: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub tools: Vec<ToolDefinition>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tool_choice: Option<ToolChoice>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub response_format: Option<ResponseFormat>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub timeout_ms: Option<u64>,
}

impl ChatCompletionRequest {
    pub fn new(model: impl Into<String>, messages: Vec<ChatMessage>) -> Self {
        Self {
            model: model.into(),
            messages,
            temperature: None,
            max_tokens: None,
            stop: Vec::new(),
            tools: Vec::new(),
            tool_choice: None,
            response_format: None,
            timeout_ms: None,
        }
    }

    /// Validates caller invariants before an adapter dispatches the request.
    pub fn validate(&self) -> AiResult<()> {
        if self.model.trim().is_empty() {
            return Err(AiBackendError::InvalidRequest {
                reason: "model name must not be empty".to_string(),
            });
        }
        if self.messages.is_empty() {
            return Err(AiBackendError::InvalidRequest {
                reason: "messages list must not be empty".to_string(),
            });
        }
        if let Some(temp) = self.temperature {
            if !temp.is_finite() || !(0.0..=2.0).contains(&temp) {
                return Err(AiBackendError::InvalidRequest {
                    reason: format!("temperature {temp} must be finite and within 0.0..=2.0"),
                });
            }
        }
        if matches!(self.max_tokens, Some(0)) {
            return Err(AiBackendError::InvalidRequest {
                reason: "max_tokens must be greater than 0 when specified".to_string(),
            });
        }
        if matches!(self.timeout_ms, Some(0)) {
            return Err(AiBackendError::InvalidRequest {
                reason: "timeout_ms must be greater than 0 when specified".to_string(),
            });
        }
        Ok(())
    }

    pub fn requires_tool_calling(&self) -> bool {
        !self.tools.is_empty()
            || matches!(
                self.tool_choice,
                Some(ToolChoice::Required | ToolChoice::Function { .. })
            )
    }

    pub fn requires_structured_output(&self) -> bool {
        matches!(
            self.response_format,
            Some(ResponseFormat::JsonObject | ResponseFormat::JsonSchema { .. })
        )
    }
}

/// Completion stop reason.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FinishReason {
    Stop,
    Length,
    ToolCalls,
    ContentFilter,
    Cancelled,
    Unknown,
}

/// Token accounting reported by a backend.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct TokenUsage {
    pub prompt_tokens: u32,
    pub completion_tokens: u32,
    pub total_tokens: u32,
}

/// Common non-streaming chat completion response (§6.1).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChatCompletionResponse {
    pub id: Option<String>,
    pub model: String,
    pub message: ChatMessage,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reasoning_content: Option<String>,
    pub finish_reason: FinishReason,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub usage: Option<TokenUsage>,
}

/// Incremental tool-call delta received during streaming.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ToolCallDelta {
    pub index: usize,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub arguments_delta: Option<String>,
}

/// Single chunk yielded by a streaming chat completion (§6.1 Streaming).
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct ChatStreamChunk {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub delta_content: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub delta_reasoning: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub delta_tool_calls: Vec<ToolCallDelta>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub finish_reason: Option<FinishReason>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub usage: Option<TokenUsage>,
    pub is_final: bool,
}

/// Explicit outcome classification when consuming a stream to completion.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "outcome", rename_all = "snake_case")]
pub enum StreamTermination {
    Completed {
        finish_reason: FinishReason,
    },
    Truncated {
        reason: String,
        received_chunks: usize,
    },
    Failed {
        error: AiBackendError,
        received_chunks: usize,
    },
    Cancelled {
        received_chunks: usize,
    },
}

/// Common streaming response wrapper (`futures_util::Stream<Item = AiResult<ChatStreamChunk>>`).
pub struct ChatStream {
    model: String,
    inner: Pin<Box<dyn Stream<Item = AiResult<ChatStreamChunk>> + Send>>,
}

impl ChatStream {
    pub fn new(
        model: impl Into<String>,
        stream: Pin<Box<dyn Stream<Item = AiResult<ChatStreamChunk>> + Send>>,
    ) -> Self {
        Self {
            model: model.into(),
            inner: stream,
        }
    }

    pub fn model(&self) -> &str {
        &self.model
    }

    /// Consumes the stream into a full `ChatCompletionResponse`.
    ///
    /// Fails closed with `StreamInterrupted` if the stream ends without a final marker or `finish_reason`,
    /// ensuring truncated streams are never treated as complete responses.
    pub async fn collect_response(mut self) -> AiResult<ChatCompletionResponse> {
        let mut content = String::new();
        let mut reasoning = String::new();
        let mut tool_calls: BTreeMap<usize, ToolCall> = BTreeMap::new();
        let mut finish_reason: Option<FinishReason> = None;
        let mut usage: Option<TokenUsage> = None;
        let mut saw_final = false;
        let mut received_chunks = 0usize;

        while let Some(item) = self.inner.next().await {
            let chunk = item?;
            received_chunks += 1;

            if let Some(delta) = chunk.delta_content {
                content.push_str(&delta);
            }
            if let Some(delta_r) = chunk.delta_reasoning {
                reasoning.push_str(&delta_r);
            }
            for tc_delta in chunk.delta_tool_calls {
                let entry = tool_calls
                    .entry(tc_delta.index)
                    .or_insert_with(|| ToolCall {
                        id: String::new(),
                        name: String::new(),
                        arguments_json: String::new(),
                    });
                if let Some(id) = tc_delta.id {
                    entry.id.push_str(&id);
                }
                if let Some(name) = tc_delta.name {
                    entry.name.push_str(&name);
                }
                if let Some(args) = tc_delta.arguments_delta {
                    entry.arguments_json.push_str(&args);
                }
            }
            if let Some(reason) = chunk.finish_reason {
                finish_reason = Some(reason);
            }
            if let Some(u) = chunk.usage {
                usage = Some(u);
            }
            if chunk.is_final {
                saw_final = true;
            }
        }

        if !saw_final && finish_reason.is_none() {
            return Err(AiBackendError::StreamInterrupted {
                reason: "stream ended before receiving terminal chunk or finish_reason".to_string(),
                received_chunks,
            });
        }

        let resolved_finish = finish_reason.unwrap_or(FinishReason::Unknown);
        if resolved_finish == FinishReason::Cancelled {
            return Err(AiBackendError::Cancelled);
        }

        Ok(ChatCompletionResponse {
            id: None,
            model: self.model,
            message: ChatMessage {
                role: MessageRole::Assistant,
                content,
                name: None,
                tool_call_id: None,
                tool_calls: tool_calls.into_values().collect(),
            },
            reasoning_content: if reasoning.is_empty() {
                None
            } else {
                Some(reasoning)
            },
            finish_reason: resolved_finish,
            usage,
        })
    }
}

impl Stream for ChatStream {
    type Item = AiResult<ChatStreamChunk>;

    fn poll_next(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Option<Self::Item>> {
        self.inner.as_mut().poll_next(cx)
    }
}
