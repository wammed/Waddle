use crate::ai_backend::error::{AiBackendError, AiResult};
use crate::ai_backend::types::{ApiAuth, LocalAiEndpoint};
use futures_util::future::BoxFuture;
use futures_util::{Stream, StreamExt};
use std::pin::Pin;
use std::time::Duration;

/// HTTP method supported by local AI backend transports.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HttpMethod {
    Get,
    Post,
}

/// Validated relative API path (e.g., `/api/chat`, `/api/tags`).
/// Prevents URL override, authority injection, query/fragment smuggling, and traversal.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ApiPath(&'static str);

impl ApiPath {
    pub const fn new_checked(path: &'static str) -> Self {
        Self(path)
    }

    pub fn parse(path: &'static str) -> AiResult<Self> {
        if !path.starts_with('/') {
            return Err(AiBackendError::InvalidRequest {
                reason: "API path must start with '/'".to_string(),
            });
        }
        if path.contains("://")
            || path.contains("//")
            || path.contains("..")
            || path.contains('\\')
            || path.contains('@')
            || path.contains('?')
            || path.contains('#')
            || path
                .chars()
                .any(|c| c.is_ascii_control() || c.is_whitespace())
        {
            return Err(AiBackendError::InvalidRequest {
                reason: "API path contains disallowed characters or segments".to_string(),
            });
        }
        Ok(Self(path))
    }

    pub fn as_str(&self) -> &'static str {
        self.0
    }
}

/// Strongly-typed request passed to `LocalHttpTransport`.
/// Never accepts raw URL strings; endpoint is always bound to `LocalAiEndpoint`.
#[derive(Debug, Clone)]
pub struct LocalHttpRequest {
    pub method: HttpMethod,
    pub endpoint: LocalAiEndpoint,
    pub path: ApiPath,
    pub auth: ApiAuth,
    pub body: Option<serde_json::Value>,
    pub timeout: Duration,
}

/// Buffered HTTP response from a local AI backend.
#[derive(Debug, Clone)]
pub struct LocalHttpResponse {
    pub status: u16,
    pub body: Vec<u8>,
}

/// Streaming byte chunk type returned by `LocalHttpTransport::send_stream`.
pub type TransportByteStream = Pin<Box<dyn Stream<Item = AiResult<Vec<u8>>> + Send>>;

/// Streaming HTTP response from a local AI backend.
pub struct LocalHttpStreamResponse {
    pub status: u16,
    pub body_stream: TransportByteStream,
}

/// Pluggable local HTTP transport seam.
///
/// Step 3.2/3.3 adapters use this trait exclusively for HTTP I/O, enabling mock unit tests
/// without live servers and allowing Step 3.4 to harden the concrete transport implementation
/// (`no_proxy`, redirect rejection, and pre-send URL verification) in one place.
pub trait LocalHttpTransport: Send + Sync {
    fn send_json(&self, request: LocalHttpRequest) -> BoxFuture<'_, AiResult<LocalHttpResponse>>;

    fn send_stream(
        &self,
        request: LocalHttpRequest,
    ) -> BoxFuture<'_, AiResult<LocalHttpStreamResponse>>;
}

/// Default `reqwest`-backed local transport.
/// Note: full `.no_proxy()`, 3xx response rejection, and Stage 2 `Url` re-verification
/// are hardened in Step 3.4 within this transport layer.
#[derive(Debug, Default, Clone)]
pub struct ReqwestLocalTransport;

impl ReqwestLocalTransport {
    pub fn new() -> Self {
        Self
    }

    fn build_client(endpoint: &LocalAiEndpoint, timeout: Duration) -> AiResult<reqwest::Client> {
        reqwest::Client::builder()
            .resolve("127.0.0.1", endpoint.socket_addr())
            .redirect(reqwest::redirect::Policy::none())
            .connect_timeout(Duration::from_secs(5))
            .timeout(timeout)
            .build()
            .map_err(|_| AiBackendError::ConnectionFailed {
                reason: "failed to initialize local HTTP client".to_string(),
            })
    }

    pub(crate) fn build_request(
        client: &reqwest::Client,
        req: &LocalHttpRequest,
    ) -> AiResult<reqwest::RequestBuilder> {
        let validated_path = ApiPath::parse(req.path.as_str())?;
        let url = format!(
            "{}{}",
            req.endpoint.normalized_base_url(),
            validated_path.as_str()
        );

        let mut builder = match req.method {
            HttpMethod::Get => client.get(&url),
            HttpMethod::Post => client.post(&url),
        };

        match &req.auth {
            ApiAuth::None => {}
            ApiAuth::Bearer(secret) => {
                if secret.is_empty() {
                    return Err(AiBackendError::AuthenticationFailed {
                        reason: "bearer token is empty".to_string(),
                    });
                }
                builder = builder.bearer_auth(secret.expose_secret());
            }
            ApiAuth::ApiKeyHeader { header_name, value } => {
                if header_name.trim().is_empty() || value.is_empty() {
                    return Err(AiBackendError::AuthenticationFailed {
                        reason: "API key header or value is empty".to_string(),
                    });
                }
                builder = builder.header(header_name.trim(), value.expose_secret());
            }
        }

        if let Some(json_body) = &req.body {
            builder = builder.json(json_body);
        }

        Ok(builder)
    }

    fn map_reqwest_error(err: reqwest::Error, timeout: Duration, phase: &str) -> AiBackendError {
        if err.is_timeout() {
            return AiBackendError::Timeout {
                phase: phase.to_string(),
                timeout_ms: timeout.as_millis().min(u64::MAX as u128) as u64,
            };
        }
        if err.is_redirect() {
            return AiBackendError::SecurityPolicyBlocked {
                reason: "HTTP redirect is forbidden for local AI backends".to_string(),
            };
        }
        if err.is_connect() {
            return AiBackendError::ConnectionFailed {
                reason: "unable to connect to local AI endpoint".to_string(),
            };
        }
        AiBackendError::ConnectionFailed {
            reason: format!("local AI transport error during {phase}"),
        }
    }
}

impl LocalHttpTransport for ReqwestLocalTransport {
    fn send_json(&self, request: LocalHttpRequest) -> BoxFuture<'_, AiResult<LocalHttpResponse>> {
        Box::pin(async move {
            let client = Self::build_client(&request.endpoint, request.timeout)?;
            let builder = Self::build_request(&client, &request)?;
            let timeout = request.timeout;

            let response = builder
                .send()
                .await
                .map_err(|e| Self::map_reqwest_error(e, timeout, "request"))?;

            let status = response.status().as_u16();
            if (300..=399).contains(&status) {
                return Err(AiBackendError::SecurityPolicyBlocked {
                    reason: format!("HTTP redirect ({status}) is forbidden for local AI backends"),
                });
            }

            let body = response
                .bytes()
                .await
                .map_err(|e| Self::map_reqwest_error(e, timeout, "response_body"))?
                .to_vec();

            Ok(LocalHttpResponse { status, body })
        })
    }

    fn send_stream(
        &self,
        request: LocalHttpRequest,
    ) -> BoxFuture<'_, AiResult<LocalHttpStreamResponse>> {
        Box::pin(async move {
            let client = Self::build_client(&request.endpoint, request.timeout)?;
            let builder = Self::build_request(&client, &request)?;
            let timeout = request.timeout;

            let response = builder
                .send()
                .await
                .map_err(|e| Self::map_reqwest_error(e, timeout, "stream_connect"))?;

            let status = response.status().as_u16();
            if (300..=399).contains(&status) {
                return Err(AiBackendError::SecurityPolicyBlocked {
                    reason: format!("HTTP redirect ({status}) is forbidden for local AI backends"),
                });
            }

            let mapped_stream = response.bytes_stream().map(move |item| match item {
                Ok(bytes) => Ok(bytes.to_vec()),
                Err(err) => Err(Self::map_reqwest_error(err, timeout, "stream_read")),
            });

            Ok(LocalHttpStreamResponse {
                status,
                body_stream: Box::pin(mapped_stream),
            })
        })
    }
}
