use crate::ai_backend::credentials::AiCredentialStore;
use crate::ai_backend::error::{AiBackendError, BackendKind};
use crate::ai_backend::ollama::OllamaAdapter;
use crate::ai_backend::openai_compat::OpenAiCompatAdapter;
use crate::ai_backend::types::{
    AuthStatus, ConnectionState, LocalAiEndpoint, ModelInfo, DEFAULT_OLLAMA_PORT,
    DEFAULT_OPENAI_COMPAT_PORT,
};
use crate::ai_backend::AiBackend;
use crate::secret_masker::mask_all;
use serde::{Deserialize, Serialize};

/// Sanitized, UI-safe representation of `AiBackendError` (no raw HTTP bodies or secrets).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AiBackendErrorInfo {
    pub code: String,
    pub message: String,
    pub retryable: bool,
}

/// Complete UI status payload returned by `ai_backend_check_connection`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AiBackendStatusPayload {
    pub backend: BackendKind,
    pub endpoint: String,
    pub state: ConnectionState,
    pub latency_ms: Option<u64>,
    pub server_version: Option<String>,
    pub models: Vec<ModelInfo>,
    pub auth_status: AuthStatus,
    pub error: Option<AiBackendErrorInfo>,
    pub legacy_localhost_detected: bool,
}

/// Hint appended to model-output failures (never to policy/auth/backend/clarification errors).
pub const MODEL_SWITCH_HINT: &str =
    "This model's response could not be processed. Trying a different model may succeed.";

pub const fn model_switch_hint(locale: crate::messages::Locale) -> &'static str {
    crate::messages::pick(
        locale,
        MODEL_SWITCH_HINT,
        "このモデルの応答を処理できませんでした。別のモデルに切り替えると成功する場合があります。",
    )
}

/// Maps internal `AiBackendError` to a sanitized, user-facing diagnostic without raw HTTP bodies.
pub fn to_user_error(err: &AiBackendError) -> AiBackendErrorInfo {
    to_user_error_for_locale(err, crate::messages::Locale::En)
}

/// Locale-aware variant of `to_user_error` for Tauri IPC commands.
pub fn to_user_error_for_locale(
    err: &AiBackendError,
    locale: crate::messages::Locale,
) -> AiBackendErrorInfo {
    use crate::messages::Locale;

    let (code, raw_message, retryable) = match (err, locale) {
        (AiBackendError::InvalidEndpoint { reason }, Locale::En) => (
            "invalid_endpoint",
            format!("Invalid endpoint: {reason}"),
            false,
        ),
        (AiBackendError::InvalidEndpoint { reason }, Locale::Ja) => (
            "invalid_endpoint",
            format!("無効なエンドポイントです: {reason}"),
            false,
        ),
        (AiBackendError::ConnectionFailed { reason }, Locale::En) => (
            "connection_failed",
            format!("Unable to connect to local AI server ({reason})"),
            true,
        ),
        (AiBackendError::ConnectionFailed { reason }, Locale::Ja) => (
            "connection_failed",
            format!("ローカル AI サーバーに接続できません ({reason})"),
            true,
        ),
        (AiBackendError::SecurityPolicyBlocked { reason }, Locale::En) => (
            "security_policy_blocked",
            format!("Blocked by local-only security policy: {reason}"),
            false,
        ),
        (AiBackendError::SecurityPolicyBlocked { reason }, Locale::Ja) => (
            "security_policy_blocked",
            format!("ローカル限定セキュリティポリシーによりブロックされました: {reason}"),
            false,
        ),
        (AiBackendError::Timeout { phase, timeout_ms }, Locale::En) => (
            "timeout",
            format!("Request timed out during {phase} ({timeout_ms}ms)"),
            true,
        ),
        (AiBackendError::Timeout { phase, timeout_ms }, Locale::Ja) => (
            "timeout",
            format!("リクエストがタイムアウトしました（{phase} / {timeout_ms}ms）"),
            true,
        ),
        (AiBackendError::AuthenticationFailed { .. }, Locale::En) => (
            "authentication_failed",
            "Authentication failed: check or re-enter your API token.".to_string(),
            false,
        ),
        (AiBackendError::AuthenticationFailed { .. }, Locale::Ja) => (
            "authentication_failed",
            "認証に失敗しました。API トークンを確認または再入力してください。".to_string(),
            false,
        ),
        (AiBackendError::ModelNotFound { model }, Locale::En) => (
            "model_not_found",
            format!("Model '{model}' was not found on the local backend."),
            false,
        ),
        (AiBackendError::ModelNotFound { model }, Locale::Ja) => (
            "model_not_found",
            format!("モデル '{model}' がローカルバックエンドに見つかりません。"),
            false,
        ),
        (AiBackendError::HttpError { status, .. }, Locale::En) => (
            "http_error",
            format!("Backend returned HTTP {status}."),
            *status >= 500 || *status == 429,
        ),
        (AiBackendError::HttpError { status, .. }, Locale::Ja) => (
            "http_error",
            format!("バックエンドが HTTP {status} を返しました。"),
            *status >= 500 || *status == 429,
        ),
        (
            AiBackendError::UnsupportedFeature {
                backend,
                feature,
                reason,
            },
            Locale::En,
        ) => (
            "unsupported_feature",
            format!("Feature '{feature}' is unsupported on '{backend}': {reason}"),
            false,
        ),
        (
            AiBackendError::UnsupportedFeature {
                backend,
                feature,
                reason,
            },
            Locale::Ja,
        ) => (
            "unsupported_feature",
            format!("機能 '{feature}' は '{backend}' でサポートされていません: {reason}"),
            false,
        ),
        (AiBackendError::InvalidRequest { reason }, Locale::En) => (
            "invalid_request",
            format!("Invalid request: {reason}"),
            false,
        ),
        (AiBackendError::InvalidRequest { reason }, Locale::Ja) => (
            "invalid_request",
            format!("無効なリクエストです: {reason}"),
            false,
        ),
        (AiBackendError::StreamInterrupted { reason, .. }, Locale::En) => (
            "stream_interrupted",
            format!("Streaming ended prematurely: {reason}"),
            true,
        ),
        (AiBackendError::StreamInterrupted { reason, .. }, Locale::Ja) => (
            "stream_interrupted",
            format!("ストリーミングが途中で中断されました: {reason}"),
            true,
        ),
        (AiBackendError::StreamProtocolError { reason }, Locale::En) => (
            "stream_protocol_error",
            format!("Streaming protocol error: {reason}"),
            false,
        ),
        (AiBackendError::StreamProtocolError { reason }, Locale::Ja) => (
            "stream_protocol_error",
            format!("ストリーミングプロトコルエラー: {reason}"),
            false,
        ),
        (AiBackendError::InvalidBackendResponse { reason }, Locale::En) => (
            "invalid_backend_response",
            format!("Invalid backend response: {reason}"),
            false,
        ),
        (AiBackendError::InvalidBackendResponse { reason }, Locale::Ja) => (
            "invalid_backend_response",
            format!("バックエンドから無効な応答が返されました: {reason}"),
            false,
        ),
        (AiBackendError::MalformedModelOutput { reason, .. }, Locale::En) => (
            "malformed_model_output",
            format!("Model output structure could not be restored: {reason} {MODEL_SWITCH_HINT}"),
            false,
        ),
        (AiBackendError::MalformedModelOutput { reason, .. }, Locale::Ja) => (
            "malformed_model_output",
            format!(
                "モデル出力の構造を復元できませんでした: {reason} {}",
                model_switch_hint(Locale::Ja)
            ),
            false,
        ),
        (AiBackendError::Cancelled, Locale::En) => {
            ("cancelled", "Request was cancelled.".to_string(), false)
        }
        (AiBackendError::Cancelled, Locale::Ja) => (
            "cancelled",
            "リクエストはキャンセルされました。".to_string(),
            false,
        ),
    };

    let masked = mask_all(&raw_message).masked_text;
    AiBackendErrorInfo {
        code: code.to_string(),
        message: masked,
        retryable,
    }
}

/// Detects whether `raw` uses legacy `localhost` host so UI can offer D-P0-05 1-click migration.
pub fn is_legacy_localhost_url(raw: &str) -> bool {
    let trimmed = raw.trim();
    let rest = if let Some(after) = trimmed.strip_prefix("http://") {
        after
    } else if let Some(after) = trimmed.strip_prefix("https://") {
        after
    } else if trimmed.len() >= 7 && trimmed[..7].eq_ignore_ascii_case("http://") {
        &trimmed[7..]
    } else if trimmed.len() >= 8 && trimmed[..8].eq_ignore_ascii_case("https://") {
        &trimmed[8..]
    } else {
        return false;
    };

    let authority = rest.split('/').next().unwrap_or("");
    let host = authority.split(':').next().unwrap_or("");
    host.eq_ignore_ascii_case("localhost")
}

/// Explicitly migrates a legacy `http(s)://localhost[:port][/path]` string to `127.0.0.1` (D-P0-05).
/// Never called automatically on config load; invoked only on explicit user action.
pub fn migrate_legacy_localhost_endpoint(
    raw: &str,
    backend: BackendKind,
) -> Result<String, AiBackendErrorInfo> {
    let trimmed = raw.trim();
    let (scheme, rest) = if trimmed.len() >= 7 && trimmed[..7].eq_ignore_ascii_case("http://") {
        ("http://", &trimmed[7..])
    } else if trimmed.len() >= 8 && trimmed[..8].eq_ignore_ascii_case("https://") {
        ("https://", &trimmed[8..])
    } else {
        return Err(to_user_error(&AiBackendError::InvalidEndpoint {
            reason: "endpoint scheme must be http:// or https://".to_string(),
        }));
    };

    let (authority, path_part) = match rest.find('/') {
        Some(idx) => (&rest[..idx], &rest[idx..]),
        None => (rest, ""),
    };

    let (host, port_part) = match authority.split_once(':') {
        Some((h, p)) => (h, Some(p)),
        None => (authority, None),
    };

    if !host.eq_ignore_ascii_case("localhost") {
        return Err(to_user_error(&AiBackendError::InvalidEndpoint {
            reason: "1-click migration applies only to legacy localhost endpoints".to_string(),
        }));
    }

    let default_port = match backend {
        BackendKind::Ollama => DEFAULT_OLLAMA_PORT,
        BackendKind::OpenAiCompatible => DEFAULT_OPENAI_COMPAT_PORT,
    };
    let port_str = match port_part {
        Some(p) if !p.is_empty() => p.to_string(),
        _ => default_port.to_string(),
    };

    let candidate = format!("{scheme}127.0.0.1:{port_str}{path_part}");
    let parsed = LocalAiEndpoint::parse(&candidate).map_err(|err| to_user_error(&err))?;
    Ok(parsed.normalized_base_url())
}

/// Builds the appropriate `AiBackend` adapter from validated `LocalAiEndpoint` + `AiCredentialStore`.
pub fn build_backend_adapter(
    kind: BackendKind,
    endpoint: LocalAiEndpoint,
    credentials: &AiCredentialStore,
) -> Box<dyn AiBackend> {
    let auth = credentials.get_auth(kind);
    match kind {
        BackendKind::Ollama => Box::new(OllamaAdapter::new(endpoint, auth)),
        BackendKind::OpenAiCompatible => Box::new(OpenAiCompatAdapter::new(endpoint, auth)),
    }
}

/// Checks connection status and fetches model list using any `AiBackend` implementation.
pub async fn check_backend_with_adapter(backend: &dyn AiBackend) -> AiBackendStatusPayload {
    let kind = backend.kind();
    let endpoint_str = backend.endpoint().normalized_base_url();
    let auth_status = backend.auth_status();

    match backend.check_connection().await {
        Ok(status) => {
            if status.state == ConnectionState::Connected {
                match backend.list_models().await {
                    Ok(models) => AiBackendStatusPayload {
                        backend: kind,
                        endpoint: endpoint_str,
                        state: ConnectionState::Connected,
                        latency_ms: status.latency_ms,
                        server_version: status.server_version,
                        models,
                        auth_status,
                        error: None,
                        legacy_localhost_detected: false,
                    },
                    Err(err) => AiBackendStatusPayload {
                        backend: kind,
                        endpoint: endpoint_str,
                        state: ConnectionState::Error,
                        latency_ms: status.latency_ms,
                        server_version: status.server_version,
                        models: Vec::new(),
                        auth_status,
                        error: Some(to_user_error(&err)),
                        legacy_localhost_detected: false,
                    },
                }
            } else {
                let err_info = status.error.map(|msg| {
                    let code = match status.state {
                        ConnectionState::Unauthorized => "authentication_failed",
                        ConnectionState::PolicyBlocked => "security_policy_blocked",
                        ConnectionState::Disconnected => "connection_failed",
                        _ => "backend_error",
                    };
                    AiBackendErrorInfo {
                        code: code.to_string(),
                        message: mask_all(&msg).masked_text,
                        retryable: status.state == ConnectionState::Disconnected,
                    }
                });
                AiBackendStatusPayload {
                    backend: kind,
                    endpoint: endpoint_str,
                    state: status.state,
                    latency_ms: status.latency_ms,
                    server_version: status.server_version,
                    models: Vec::new(),
                    auth_status,
                    error: err_info,
                    legacy_localhost_detected: false,
                }
            }
        }
        Err(err) => AiBackendStatusPayload {
            backend: kind,
            endpoint: endpoint_str,
            state: ConnectionState::Error,
            latency_ms: None,
            server_version: None,
            models: Vec::new(),
            auth_status,
            error: Some(to_user_error(&err)),
            legacy_localhost_detected: false,
        },
    }
}

/// Validates endpoint, constructs the configured adapter, and runs `check_backend_with_adapter`.
pub async fn check_backend_connection_for_settings(
    backend: BackendKind,
    raw_endpoint: &str,
    credentials: &AiCredentialStore,
) -> AiBackendStatusPayload {
    let auth_status = credentials.auth_status(backend);
    let legacy_localhost_detected = is_legacy_localhost_url(raw_endpoint);

    let endpoint = match LocalAiEndpoint::parse(raw_endpoint) {
        Ok(ep) => ep,
        Err(err) => {
            return AiBackendStatusPayload {
                backend,
                endpoint: raw_endpoint.trim().to_string(),
                state: ConnectionState::PolicyBlocked,
                latency_ms: None,
                server_version: None,
                models: Vec::new(),
                auth_status,
                error: Some(to_user_error(&err)),
                legacy_localhost_detected,
            };
        }
    };

    let adapter = build_backend_adapter(backend, endpoint, credentials);
    check_backend_with_adapter(adapter.as_ref()).await
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ai_backend::types::{ApiAuth, ContextInfoSource, ModelContextInfo};
    use crate::ai_backend::{
        AiResult, BackendCapabilities, CapabilitySupport, ChatCompletionRequest,
        ChatCompletionResponse, ChatStream, ConnectionStatus, SecretString,
    };
    use futures_util::future::BoxFuture;

    struct StubBackend {
        kind: BackendKind,
        endpoint: LocalAiEndpoint,
        auth_status: AuthStatus,
        conn_result: ConnectionStatus,
        models_result: AiResult<Vec<ModelInfo>>,
    }

    impl AiBackend for StubBackend {
        fn kind(&self) -> BackendKind {
            self.kind
        }
        fn endpoint(&self) -> &LocalAiEndpoint {
            &self.endpoint
        }
        fn auth_status(&self) -> AuthStatus {
            self.auth_status.clone()
        }
        fn capabilities(&self, _model: Option<&str>) -> BackendCapabilities {
            BackendCapabilities {
                chat_completion: CapabilitySupport::Supported,
                ..Default::default()
            }
        }
        fn check_connection(&self) -> BoxFuture<'_, AiResult<ConnectionStatus>> {
            let res = self.conn_result.clone();
            Box::pin(async move { Ok(res) })
        }
        fn list_models(&self) -> BoxFuture<'_, AiResult<Vec<ModelInfo>>> {
            let res = self.models_result.clone();
            Box::pin(async move { res })
        }
        fn model_context_info<'a>(
            &'a self,
            model: &'a str,
        ) -> BoxFuture<'a, AiResult<ModelContextInfo>> {
            let m = model.to_string();
            Box::pin(async move {
                Ok(ModelContextInfo {
                    model: m,
                    context_length: None,
                    max_output_tokens: None,
                    source: ContextInfoSource::Unknown,
                })
            })
        }
        fn chat_completion(
            &self,
            _req: ChatCompletionRequest,
        ) -> BoxFuture<'_, AiResult<ChatCompletionResponse>> {
            Box::pin(async move { Err(AiBackendError::Cancelled) })
        }
        fn stream_chat(&self, _req: ChatCompletionRequest) -> BoxFuture<'_, AiResult<ChatStream>> {
            Box::pin(async move { Err(AiBackendError::Cancelled) })
        }
    }

    #[test]
    fn test_legacy_localhost_detection_and_explicit_migration() {
        assert!(is_legacy_localhost_url("http://localhost:11434"));
        assert!(is_legacy_localhost_url("HTTP://LOCALHOST:1234/v1"));
        assert!(!is_legacy_localhost_url("http://127.0.0.1:11434"));

        assert_eq!(
            migrate_legacy_localhost_endpoint("http://localhost:11434", BackendKind::Ollama)
                .unwrap(),
            "http://127.0.0.1:11434"
        );
        assert_eq!(
            migrate_legacy_localhost_endpoint(
                "http://localhost:1234/v1/",
                BackendKind::OpenAiCompatible
            )
            .unwrap(),
            "http://127.0.0.1:1234/v1"
        );
        assert!(migrate_legacy_localhost_endpoint(
            "http://192.168.1.10:11434",
            BackendKind::Ollama
        )
        .is_err());
        assert!(
            migrate_legacy_localhost_endpoint("http://localhost:80", BackendKind::Ollama).is_err()
        );
    }

    #[test]
    fn test_to_user_error_sanitizes_secrets_and_never_leaks_raw_output() {
        let malformed = AiBackendError::malformed_model_output(
            "bad json",
            "RAW_SECRET_TOKEN=sk-proj-abcdefghijklmnopqrstuvwxyz123456",
        );
        let ui_err = to_user_error(&malformed);
        assert_eq!(ui_err.code, "malformed_model_output");
        assert!(!ui_err.message.contains("sk-proj-"));
        assert!(ui_err.message.contains(MODEL_SWITCH_HINT));

        let invalid_req = AiBackendError::InvalidRequest {
            reason: "empty user request".to_string(),
        };
        let ui_invalid = to_user_error(&invalid_req);
        assert_eq!(ui_invalid.code, "invalid_request");
        assert_eq!(ui_invalid.message, "Invalid request: empty user request");
        assert!(!ui_invalid.message.contains(MODEL_SWITCH_HINT));

        let cancelled = AiBackendError::Cancelled;
        let ui_cancelled = to_user_error(&cancelled);
        assert_eq!(ui_cancelled.code, "cancelled");
        assert_eq!(ui_cancelled.message, "Request was cancelled.");
        assert!(!ui_cancelled.message.contains(MODEL_SWITCH_HINT));

        let http_err = AiBackendError::HttpError {
            status: 500,
            body: "Ollama internal server error".to_string(),
        };
        let ui_http = to_user_error(&http_err);
        assert_eq!(ui_http.code, "http_error");
        assert!(ui_http.retryable);
        assert_eq!(ui_http.message, "Backend returned HTTP 500.");
        assert!(!ui_http.message.contains("Ollama internal server error"));
        assert!(!ui_http.message.contains(MODEL_SWITCH_HINT));

        let timeout_err = AiBackendError::Timeout {
            phase: "request_send".to_string(),
            timeout_ms: 5000,
        };
        let ui_timeout = to_user_error(&timeout_err);
        assert_eq!(ui_timeout.code, "timeout");
        assert!(ui_timeout.retryable);
        assert!(ui_timeout.message.contains("5000ms"));
    }

    #[tokio::test]
    async fn test_check_backend_connection_for_settings_states() {
        let temp_dir =
            std::env::temp_dir().join(format!("waddle_settings_api_{}", uuid::Uuid::new_v4()));
        let store = AiCredentialStore::with_dir(temp_dir.clone());
        store
            .set_bearer_token(
                BackendKind::OpenAiCompatible,
                SecretString::new("sk-local-test-secret-abcdef"),
            )
            .unwrap();

        // 1. Legacy localhost rejected with PolicyBlocked + legacy flag + no token leak
        let legacy = check_backend_connection_for_settings(
            BackendKind::Ollama,
            "http://localhost:11434",
            &store,
        )
        .await;
        assert_eq!(legacy.state, ConnectionState::PolicyBlocked);
        assert!(legacy.legacy_localhost_detected);
        assert_eq!(legacy.error.as_ref().unwrap().code, "invalid_endpoint");

        // 2. Connected with models
        let ep = LocalAiEndpoint::default_openai_compat();
        let connected_stub = StubBackend {
            kind: BackendKind::OpenAiCompatible,
            endpoint: ep.clone(),
            auth_status: store.auth_status(BackendKind::OpenAiCompatible),
            conn_result: ConnectionStatus {
                backend: BackendKind::OpenAiCompatible,
                endpoint: ep.clone(),
                state: ConnectionState::Connected,
                latency_ms: Some(4),
                server_version: None,
                available_models_count: Some(1),
                error: None,
            },
            models_result: Ok(vec![ModelInfo {
                id: "qwen2.5-coder".to_string(),
                display_name: Some("qwen2.5-coder".to_string()),
                context_length: None,
                parameter_size: None,
                quantization: None,
                owned_by: Some("local".to_string()),
                capabilities: None,
            }]),
        };
        let ok_payload = check_backend_with_adapter(&connected_stub).await;
        assert_eq!(ok_payload.state, ConnectionState::Connected);
        assert_eq!(ok_payload.models.len(), 1);
        assert_eq!(ok_payload.models[0].id, "qwen2.5-coder");
        assert!(!format!("{ok_payload:?}").contains("sk-local-test-secret-abcdef"));

        // 3. Unauthorized state
        let unauth_stub = StubBackend {
            kind: BackendKind::OpenAiCompatible,
            endpoint: ep.clone(),
            auth_status: ApiAuth::None.to_status(),
            conn_result: ConnectionStatus {
                backend: BackendKind::OpenAiCompatible,
                endpoint: ep,
                state: ConnectionState::Unauthorized,
                latency_ms: Some(3),
                server_version: None,
                available_models_count: None,
                error: Some("Authentication rejected".to_string()),
            },
            models_result: Ok(Vec::new()),
        };
        let unauth_payload = check_backend_with_adapter(&unauth_stub).await;
        assert_eq!(unauth_payload.state, ConnectionState::Unauthorized);
        assert_eq!(
            unauth_payload.error.as_ref().unwrap().code,
            "authentication_failed"
        );

        let _ = std::fs::remove_dir_all(&temp_dir);
    }

    #[test]
    fn test_ipc_backend_kind_and_payload_serde_contract() {
        // BackendKind wire names must match TypeScript AiBackendKind & config.json provider ("ollama" | "openai_compatible")
        assert_eq!(
            serde_json::to_string(&BackendKind::Ollama).unwrap(),
            "\"ollama\""
        );
        assert_eq!(
            serde_json::to_string(&BackendKind::OpenAiCompatible).unwrap(),
            "\"openai_compatible\""
        );
        assert_eq!(
            BackendKind::OpenAiCompatible.to_string(),
            "openai_compatible"
        );
        assert_eq!(
            serde_json::from_str::<BackendKind>("\"ollama\"").unwrap(),
            BackendKind::Ollama
        );
        assert_eq!(
            serde_json::from_str::<BackendKind>("\"openai_compatible\"").unwrap(),
            BackendKind::OpenAiCompatible
        );
        assert!(serde_json::from_str::<BackendKind>("\"open_ai_compatible\"").is_err());

        // ConnectionState & AuthStatus & AiBackendStatusPayload wire format round-trip
        let payload = AiBackendStatusPayload {
            backend: BackendKind::OpenAiCompatible,
            endpoint: "http://127.0.0.1:9931/v1".to_string(),
            state: ConnectionState::Connected,
            latency_ms: Some(12),
            server_version: None,
            models: vec![],
            auth_status: AuthStatus::NotRequired,
            error: None,
            legacy_localhost_detected: false,
        };
        let encoded = serde_json::to_value(&payload).unwrap();
        assert_eq!(encoded["backend"], "openai_compatible");
        assert_eq!(encoded["state"], "connected");
        assert_eq!(encoded["auth_status"]["status"], "not_required");
        let decoded: AiBackendStatusPayload = serde_json::from_value(encoded).unwrap();
        assert_eq!(decoded, payload);
    }

    #[test]
    fn test_to_user_error_for_locale_en_and_ja() {
        let err = AiBackendError::MalformedModelOutput {
            reason: "bad json".to_string(),
            raw_excerpt: String::new(),
        };
        let en = to_user_error_for_locale(&err, crate::messages::Locale::En);
        assert!(en
            .message
            .contains("Model output structure could not be restored"));
        assert!(en.message.contains(MODEL_SWITCH_HINT));

        let ja = to_user_error_for_locale(&err, crate::messages::Locale::Ja);
        assert!(ja
            .message
            .contains("モデル出力の構造を復元できませんでした"));
        assert!(ja
            .message
            .contains(model_switch_hint(crate::messages::Locale::Ja)));

        let cancel_ja =
            to_user_error_for_locale(&AiBackendError::Cancelled, crate::messages::Locale::Ja);
        assert_eq!(cancel_ja.message, "リクエストはキャンセルされました。");
    }
}
