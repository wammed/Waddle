use crate::ai_backend::error::BackendKind;
use crate::ai_backend::types::{ApiAuth, AuthSchemeKind, AuthStatus, SecretString};
use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use std::fmt;
use std::fs;
use std::io::Write;
#[cfg(unix)]
use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
use std::path::PathBuf;

const CREDENTIALS_FILE_NAME: &str = "ai_credentials.json";
const MAX_TOKEN_BYTES: usize = 8192;

#[derive(Clone, Default, Serialize, Deserialize)]
struct StoredCredentialsFile {
    #[serde(default)]
    ollama: Option<StoredAuthRecord>,
    #[serde(default)]
    openai_compatible: Option<StoredAuthRecord>,
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(tag = "scheme", rename_all = "snake_case")]
enum StoredAuthRecord {
    Bearer { token: String },
    ApiKeyHeader { header_name: String, value: String },
}

impl StoredAuthRecord {
    fn to_api_auth(&self) -> ApiAuth {
        match self {
            Self::Bearer { token } => ApiAuth::Bearer(SecretString::new(token.clone())),
            Self::ApiKeyHeader { header_name, value } => ApiAuth::ApiKeyHeader {
                header_name: header_name.clone(),
                value: SecretString::new(value.clone()),
            },
        }
    }

    fn to_status(&self) -> AuthStatus {
        match self {
            Self::Bearer { token } if token.is_empty() => AuthStatus::MissingRequired,
            Self::Bearer { .. } => AuthStatus::Configured {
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

/// Rust-only credential store backed by `$XDG_CONFIG_HOME/waddle/ai_credentials.json` (`0700`/`0600`).
///
/// Secrets are never included in `AppConfig` / `config.json` / `localStorage`, and are never
/// returned to the frontend or printed in `Debug` / error messages (Decision 2-A).
pub struct AiCredentialStore {
    config_dir: PathBuf,
    file_path: PathBuf,
    lock: Mutex<()>,
}

impl fmt::Debug for AiCredentialStore {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("AiCredentialStore")
            .field("file_path", &self.file_path)
            .field("secrets", &"[REDACTED]")
            .finish()
    }
}

impl Default for AiCredentialStore {
    fn default() -> Self {
        Self::new()
    }
}

impl AiCredentialStore {
    pub fn new() -> Self {
        let config_dir = dirs::config_dir()
            .unwrap_or_else(|| PathBuf::from("."))
            .join("waddle");
        Self::with_dir(config_dir)
    }

    pub fn with_dir(config_dir: PathBuf) -> Self {
        let file_path = config_dir.join(CREDENTIALS_FILE_NAME);
        Self {
            config_dir,
            file_path,
            lock: Mutex::new(()),
        }
    }

    /// Returns the runtime `ApiAuth` strictly for Rust adapter execution.
    pub fn get_auth(&self, kind: BackendKind) -> ApiAuth {
        let _guard = self.lock.lock();
        let data = self.load_file();
        match slot_ref(&data, kind) {
            Some(record) => record.to_api_auth(),
            None => ApiAuth::None,
        }
    }

    /// Returns secret-free `AuthStatus` safe to send across Tauri IPC.
    pub fn auth_status(&self, kind: BackendKind) -> AuthStatus {
        let _guard = self.lock.lock();
        let data = self.load_file();
        match slot_ref(&data, kind) {
            Some(record) => record.to_status(),
            None => AuthStatus::NotRequired,
        }
    }

    /// Validates and persists a Bearer token with `0700` directory and `0600` file permissions.
    pub fn set_bearer_token(
        &self,
        kind: BackendKind,
        token: SecretString,
    ) -> Result<AuthStatus, String> {
        let trimmed = token.expose_secret().trim();
        if trimmed.is_empty() {
            return Err("Bearer token must not be empty".to_string());
        }
        if trimmed.len() > MAX_TOKEN_BYTES {
            return Err("Bearer token exceeds maximum allowed length (8192 bytes)".to_string());
        }
        if trimmed.chars().any(|c| c.is_ascii_control()) {
            return Err("Bearer token must not contain control or newline characters".to_string());
        }

        let _guard = self.lock.lock();
        let mut data = self.load_file();
        let record = StoredAuthRecord::Bearer {
            token: trimmed.to_string(),
        };
        let status = record.to_status();
        *slot_mut(&mut data, kind) = Some(record);
        self.save_file(&data)?;
        Ok(status)
    }

    /// Removes stored credentials for the specified backend.
    pub fn clear_auth(&self, kind: BackendKind) -> Result<AuthStatus, String> {
        let _guard = self.lock.lock();
        let mut data = self.load_file();
        *slot_mut(&mut data, kind) = None;
        if data.ollama.is_none() && data.openai_compatible.is_none() {
            if self.file_path.exists() {
                fs::remove_file(&self.file_path)
                    .map_err(|_| "failed to remove stored AI credentials file".to_string())?;
            }
            return Ok(AuthStatus::NotRequired);
        }
        self.save_file(&data)?;
        Ok(AuthStatus::NotRequired)
    }

    fn load_file(&self) -> StoredCredentialsFile {
        if !self.file_path.exists() {
            return StoredCredentialsFile::default();
        }
        #[cfg(unix)]
        {
            let _ = fs::set_permissions(&self.config_dir, fs::Permissions::from_mode(0o700));
            let _ = fs::set_permissions(&self.file_path, fs::Permissions::from_mode(0o600));
        }
        match fs::read_to_string(&self.file_path) {
            Ok(content) => serde_json::from_str(&content).unwrap_or_default(),
            Err(_) => StoredCredentialsFile::default(),
        }
    }

    fn save_file(&self, data: &StoredCredentialsFile) -> Result<(), String> {
        if !self.config_dir.exists() {
            fs::create_dir_all(&self.config_dir)
                .map_err(|_| "failed to create AI credentials directory".to_string())?;
        }
        #[cfg(unix)]
        {
            fs::set_permissions(&self.config_dir, fs::Permissions::from_mode(0o700)).map_err(
                |_| "failed to enforce 0700 permissions on config directory".to_string(),
            )?;
        }

        let serialized = serde_json::to_string_pretty(data)
            .map_err(|_| "failed to serialize AI credentials".to_string())?;

        let tmp_path = self
            .config_dir
            .join(format!(".ai_credentials.tmp.{}", uuid::Uuid::new_v4()));

        let write_result = (|| -> std::io::Result<()> {
            #[cfg(unix)]
            let mut file = fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .mode(0o600)
                .open(&tmp_path)?;
            #[cfg(not(unix))]
            let mut file = fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(&tmp_path)?;

            file.write_all(serialized.as_bytes())?;
            file.sync_all()?;
            #[cfg(unix)]
            fs::set_permissions(&tmp_path, fs::Permissions::from_mode(0o600))?;
            fs::rename(&tmp_path, &self.file_path)?;
            #[cfg(unix)]
            fs::set_permissions(&self.file_path, fs::Permissions::from_mode(0o600))?;
            Ok(())
        })();

        if write_result.is_err() {
            let _ = fs::remove_file(&tmp_path);
            return Err("failed to save AI credentials securely".to_string());
        }
        Ok(())
    }
}

fn slot_ref(data: &StoredCredentialsFile, kind: BackendKind) -> Option<&StoredAuthRecord> {
    match kind {
        BackendKind::Ollama => data.ollama.as_ref(),
        BackendKind::OpenAiCompatible => data.openai_compatible.as_ref(),
    }
}

fn slot_mut(data: &mut StoredCredentialsFile, kind: BackendKind) -> &mut Option<StoredAuthRecord> {
    match kind {
        BackendKind::Ollama => &mut data.ollama,
        BackendKind::OpenAiCompatible => &mut data.openai_compatible,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_credential_store_persists_with_0700_0600_and_redacts_debug() {
        let temp_dir =
            std::env::temp_dir().join(format!("waddle_cred_test_{}", uuid::Uuid::new_v4()));
        let store = AiCredentialStore::with_dir(temp_dir.clone());

        assert_eq!(
            store.auth_status(BackendKind::Ollama),
            AuthStatus::NotRequired
        );
        assert_eq!(store.get_auth(BackendKind::Ollama), ApiAuth::None);

        let token = SecretString::new("sk-local-test-secret-12345");
        let status = store
            .set_bearer_token(BackendKind::OpenAiCompatible, token)
            .unwrap();
        assert_eq!(
            status,
            AuthStatus::Configured {
                scheme: AuthSchemeKind::Bearer
            }
        );

        // Debug representation must never leak secret
        let debug_str = format!("{store:?}");
        assert!(!debug_str.contains("sk-local-test-secret-12345"));

        // Re-open store from disk and verify persistence & permissions
        let reopened = AiCredentialStore::with_dir(temp_dir.clone());
        assert_eq!(
            reopened.auth_status(BackendKind::OpenAiCompatible),
            AuthStatus::Configured {
                scheme: AuthSchemeKind::Bearer
            }
        );
        match reopened.get_auth(BackendKind::OpenAiCompatible) {
            ApiAuth::Bearer(secret) => {
                assert_eq!(secret.expose_secret(), "sk-local-test-secret-12345");
            }
            other => panic!("unexpected auth variant: {other:?}"),
        }

        #[cfg(unix)]
        {
            let dir_mode = fs::metadata(&temp_dir).unwrap().permissions().mode() & 0o777;
            let file_mode = fs::metadata(temp_dir.join(CREDENTIALS_FILE_NAME))
                .unwrap()
                .permissions()
                .mode()
                & 0o777;
            assert_eq!(dir_mode, 0o700);
            assert_eq!(file_mode, 0o600);
        }

        // Control chars / empty token rejected without echoing secret
        let bad_err = reopened
            .set_bearer_token(
                BackendKind::OpenAiCompatible,
                SecretString::new("bad\nsecret-token"),
            )
            .unwrap_err();
        assert!(!bad_err.contains("secret-token"));

        // Clear removes stored token and deletes empty credential file
        let cleared = reopened.clear_auth(BackendKind::OpenAiCompatible).unwrap();
        assert_eq!(cleared, AuthStatus::NotRequired);
        assert!(!temp_dir.join(CREDENTIALS_FILE_NAME).exists());

        let _ = fs::remove_dir_all(&temp_dir);
    }
}
