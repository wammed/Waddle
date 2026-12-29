use base64::engine::general_purpose::STANDARD as BASE64_STANDARD;
use base64::Engine;
use serde::{Deserialize, Serialize};
use std::fs;
#[cfg(unix)]
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};

#[derive(Debug, Serialize, Deserialize, Clone)]
pub struct AiConfig {
    pub provider: String, // "ollama" | "openai_compatible"
    pub ollama_endpoint: String,
    pub ollama_model: String,
    #[serde(default = "default_openai_compat_endpoint")]
    pub openai_compat_endpoint: String,
    #[serde(default)]
    pub openai_compat_model: String,
    pub temperature: f32,
    pub custom_system_prompt: Option<String>,
    #[serde(default = "default_true")]
    pub enable_project_rules: bool,
    #[serde(default = "default_true")]
    pub agent_reset_approvals_on_run_start: bool,
    #[serde(default)]
    pub agent_allow_file_creation: bool,
    #[serde(default)]
    pub agent_allow_tee: bool,
    #[serde(default)]
    pub pipeline_allow_file_creation: bool,
    #[serde(default)]
    pub pipeline_allow_tee: bool,
}

fn default_true() -> bool {
    true
}

fn default_openai_compat_endpoint() -> String {
    "http://127.0.0.1:1234/v1".to_string()
}

impl AiConfig {
    /// Validates `ollama_endpoint` against D-C1 (`127.0.0.1` only) and D-P0-04 (`1024..=65535`).
    /// Never silently rewrites legacy `localhost` values (D-P0-05).
    pub fn validate_endpoint(&self) -> Result<crate::ai_backend::LocalAiEndpoint, String> {
        crate::ai_backend::LocalAiEndpoint::parse(&self.ollama_endpoint).map_err(|e| e.to_string())
    }

    /// Validates all AI backend settings (`provider`, `ollama_endpoint`, `openai_compat_endpoint`).
    pub fn validate_all(&self) -> Result<(), String> {
        if self.provider != "ollama" && self.provider != "openai_compatible" {
            return Err(format!(
                "Unsupported AI provider '{}': expected 'ollama' or 'openai_compatible'",
                self.provider
            ));
        }
        crate::ai_backend::LocalAiEndpoint::parse(&self.ollama_endpoint)
            .map_err(|e| format!("Ollama endpoint invalid: {e}"))?;
        crate::ai_backend::LocalAiEndpoint::parse(&self.openai_compat_endpoint)
            .map_err(|e| format!("OpenAI-compatible endpoint invalid: {e}"))?;
        Ok(())
    }
}

impl Default for AiConfig {
    fn default() -> Self {
        Self {
            provider: "ollama".to_string(),
            ollama_endpoint: "http://127.0.0.1:11434".to_string(),
            ollama_model: "llama3.2".to_string(),
            openai_compat_endpoint: default_openai_compat_endpoint(),
            openai_compat_model: String::new(),
            temperature: 0.2,
            custom_system_prompt: None,
            enable_project_rules: true,
            agent_reset_approvals_on_run_start: true,
            agent_allow_file_creation: false,
            agent_allow_tee: false,
            pipeline_allow_file_creation: false,
            pipeline_allow_tee: false,
        }
    }
}

#[derive(Debug, Serialize, Deserialize, Clone)]
pub struct TerminalConfig {
    pub font_family: String,
    pub font_size: u32,
    pub theme: String, // "tokyo_night" | "catppuccin_mocha" | "dracula" | "waddle_dark"
    pub cursor_style: String, // "block" | "underline" | "bar"
    pub cursor_blink: bool,
    pub opacity: f32,
    pub shell: Option<String>,
    pub scrollback: u32,
    #[serde(default = "default_background_image")]
    pub background_image: Option<String>,
    #[serde(default = "default_bg_opacity")]
    pub background_opacity: f32,
    #[serde(default)]
    pub background_blur: u32,
    #[serde(default = "default_true")]
    pub mask_secrets: bool,
    #[serde(default = "default_true")]
    pub watchdog_enabled: bool,
    #[serde(default = "default_true")]
    pub watchdog_auto_analyze: bool,
    #[serde(default)]
    pub shell_integration: crate::shell_integration::ShellIntegrationMode,
}

fn default_background_image() -> Option<String> {
    Some("preset_cyberpunk".to_string())
}

fn default_bg_opacity() -> f32 {
    0.85
}

impl Default for TerminalConfig {
    fn default() -> Self {
        Self {
            font_family: "JetBrainsMono Nerd Font, JetBrains Mono, monospace".to_string(),
            font_size: 14,
            theme: "waddle_dark".to_string(),
            cursor_style: "block".to_string(),
            cursor_blink: true,
            opacity: 0.95,
            shell: None,
            scrollback: 10000,
            background_image: default_background_image(),
            background_opacity: 0.85,
            background_blur: 0,
            mask_secrets: true,
            watchdog_enabled: true,
            watchdog_auto_analyze: true,
            shell_integration: crate::shell_integration::ShellIntegrationMode::Auto,
        }
    }
}

#[derive(Debug, Serialize, Deserialize, Clone)]
pub struct GeneralConfig {
    #[serde(default = "default_language")]
    pub language: String,
}

fn default_language() -> String {
    "en-US".to_string()
}

impl Default for GeneralConfig {
    fn default() -> Self {
        Self {
            language: default_language(),
        }
    }
}

#[derive(Debug, Serialize, Deserialize, Clone)]
pub struct GitIntegrationConfig {
    #[serde(default = "default_git_enabled")]
    pub enabled: bool,
    #[serde(default = "default_restrict_to_github")]
    pub restrict_to_github: bool,
}

fn default_git_enabled() -> bool {
    true
}

fn default_restrict_to_github() -> bool {
    true
}

impl Default for GitIntegrationConfig {
    fn default() -> Self {
        Self {
            enabled: default_git_enabled(),
            restrict_to_github: default_restrict_to_github(),
        }
    }
}

#[derive(Debug, Serialize, Deserialize, Clone)]
pub struct KittyGraphicsConfig {
    #[serde(default = "default_kitty_enabled")]
    pub enabled: bool,
    #[serde(default = "default_kitty_max_dimension")]
    pub max_dimension: u32,
    #[serde(default = "default_kitty_max_payload_mb")]
    pub max_payload_mb: u32,
    #[serde(default = "default_kitty_cache_limit_mb")]
    pub cache_limit_mb: u32,
    #[serde(default = "default_kitty_allowed_dir")]
    pub allowed_dir: String,
}

fn default_kitty_enabled() -> bool {
    true
}

fn default_kitty_max_dimension() -> u32 {
    4096
}

fn default_kitty_max_payload_mb() -> u32 {
    16
}

fn default_kitty_cache_limit_mb() -> u32 {
    256
}

fn default_kitty_allowed_dir() -> String {
    "$HOME/Pictures".to_string()
}

impl Default for KittyGraphicsConfig {
    fn default() -> Self {
        Self {
            enabled: default_kitty_enabled(),
            max_dimension: default_kitty_max_dimension(),
            max_payload_mb: default_kitty_max_payload_mb(),
            cache_limit_mb: default_kitty_cache_limit_mb(),
            allowed_dir: default_kitty_allowed_dir(),
        }
    }
}

#[derive(Debug, Serialize, Deserialize, Clone)]
pub struct EditorConfig {
    #[serde(default = "default_editor_autosave")]
    pub autosave: bool,
}

fn default_editor_autosave() -> bool {
    true
}

impl Default for EditorConfig {
    fn default() -> Self {
        Self {
            autosave: default_editor_autosave(),
        }
    }
}

pub const HISTORY_RETENTION_DAYS_DEFAULT: u32 = 30;
pub const HISTORY_RETENTION_DAYS_MIN: u32 = 7;
pub const HISTORY_RETENTION_DAYS_MAX: u32 = 90;
pub const HISTORY_MAX_SIZE_MB_DEFAULT: u32 = 50;
pub const HISTORY_MAX_SIZE_MB_MIN: u32 = 5;
pub const HISTORY_MAX_SIZE_MB_MAX: u32 = 50;
pub const HISTORY_MAX_RECORDS_DEFAULT: usize = 10_000;
pub const HISTORY_MAX_RECORDS_MIN: usize = 100;
pub const HISTORY_MAX_RECORDS_MAX: usize = 10_000;

#[derive(Debug, Serialize, Deserialize, Clone, PartialEq, Eq)]
pub struct HistoryConfig {
    #[serde(default = "default_history_retention_days")]
    pub retention_days: u32,
    #[serde(default = "default_history_max_size_mb")]
    pub max_size_mb: u32,
    #[serde(default = "default_history_max_records")]
    pub max_records: usize,
}

fn default_history_retention_days() -> u32 {
    HISTORY_RETENTION_DAYS_DEFAULT
}

fn default_history_max_size_mb() -> u32 {
    HISTORY_MAX_SIZE_MB_DEFAULT
}

fn default_history_max_records() -> usize {
    HISTORY_MAX_RECORDS_DEFAULT
}

impl Default for HistoryConfig {
    fn default() -> Self {
        Self {
            retention_days: HISTORY_RETENTION_DAYS_DEFAULT,
            max_size_mb: HISTORY_MAX_SIZE_MB_DEFAULT,
            max_records: HISTORY_MAX_RECORDS_DEFAULT,
        }
    }
}

impl HistoryConfig {
    /// Clamps history retention and capacity limits to safe bounds (`D-P0-07`: unlimited disabled).
    pub fn normalized(&self) -> Self {
        Self {
            retention_days: self
                .retention_days
                .clamp(HISTORY_RETENTION_DAYS_MIN, HISTORY_RETENTION_DAYS_MAX),
            max_size_mb: self
                .max_size_mb
                .clamp(HISTORY_MAX_SIZE_MB_MIN, HISTORY_MAX_SIZE_MB_MAX),
            max_records: self
                .max_records
                .clamp(HISTORY_MAX_RECORDS_MIN, HISTORY_MAX_RECORDS_MAX),
        }
    }
}

#[derive(Debug, Serialize, Deserialize, Clone, Default)]
pub struct AppConfig {
    #[serde(default)]
    pub general: GeneralConfig,
    pub ai: AiConfig,
    pub terminal: TerminalConfig,
    #[serde(default)]
    pub git: GitIntegrationConfig,
    #[serde(default)]
    pub kitty_graphics: KittyGraphicsConfig,
    #[serde(default)]
    pub editor: EditorConfig,
    #[serde(default)]
    pub history: HistoryConfig,
}

#[derive(Clone)]
pub struct ConfigManager {
    config_path: PathBuf,
    config_dir: PathBuf,
}

fn validate_image_data_and_filename_for_locale(
    file_name: &str,
    data: &[u8],
    locale: crate::messages::Locale,
) -> Result<String, String> {
    if data.is_empty() {
        return Err(crate::messages::pick(
            locale,
            "EINVAL: Image data is empty.",
            "EINVAL: 画像データが空です。",
        )
        .to_string());
    }

    // 1. Validate magic bytes for supported image formats
    let detected_ext = if data.starts_with(b"\x89PNG\r\n\x1a\n") {
        "png"
    } else if data.starts_with(b"\xFF\xD8\xFF") {
        "jpg"
    } else if data.len() >= 12 && &data[0..4] == b"RIFF" && &data[8..12] == b"WEBP" {
        "webp"
    } else if data.starts_with(b"GIF87a") || data.starts_with(b"GIF89a") {
        "gif"
    } else if data.starts_with(b"BM") {
        "bmp"
    } else if data.starts_with(b"<svg")
        || (data.starts_with(b"<?xml")
            && String::from_utf8_lossy(&data[..data.len().min(512)]).contains("<svg"))
    {
        "svg"
    } else {
        return Err(crate::messages::pick(
            locale,
            "EINVAL: Unsupported image format. Only PNG, JPEG, WebP, GIF, BMP, and SVG images are supported.",
            "EINVAL: 許可されていないファイル形式です。PNG, JPEG, WebP, GIF, BMP, SVG 画像のみ対応しています。",
        )
        .to_string());
    };

    // 2. Prevent path traversal by taking only the file name
    let clean_name = Path::new(file_name)
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("wallpaper.png");

    let allowed_extensions = ["png", "jpg", "jpeg", "webp", "gif", "bmp", "svg"];
    let ext = Path::new(clean_name)
        .extension()
        .and_then(|e| e.to_str())
        .map(|e| e.to_lowercase());

    let final_name = match ext {
        Some(ref e) if allowed_extensions.contains(&e.as_str()) => clean_name.to_string(),
        _ => {
            let stem = Path::new(clean_name)
                .file_stem()
                .and_then(|s| s.to_str())
                .unwrap_or("wallpaper");
            format!("{}.{}", stem, detected_ext)
        }
    };

    Ok(final_name)
}

impl Default for ConfigManager {
    fn default() -> Self {
        Self::new()
    }
}

impl ConfigManager {
    pub fn new() -> Self {
        let config_dir = dirs::config_dir()
            .unwrap_or_else(|| PathBuf::from("."))
            .join("waddle");
        let _ = fs::create_dir_all(&config_dir);
        #[cfg(unix)]
        {
            let _ = fs::set_permissions(&config_dir, fs::Permissions::from_mode(0o700));
        }
        crate::project_rules::ensure_global_rules(&config_dir);
        Self {
            config_path: config_dir.join("config.json"),
            config_dir,
        }
    }

    pub fn save_wallpaper_data(&self, file_name: &str, data: &[u8]) -> Result<String, String> {
        self.save_wallpaper_data_for_locale(file_name, data, crate::messages::Locale::En)
    }

    pub fn save_wallpaper_data_for_locale(
        &self,
        file_name: &str,
        data: &[u8],
        locale: crate::messages::Locale,
    ) -> Result<String, String> {
        let safe_name = validate_image_data_and_filename_for_locale(file_name, data, locale)?;
        let wallpapers_dir = self.config_dir.join("wallpapers");
        let _ = fs::create_dir_all(&wallpapers_dir);
        #[cfg(unix)]
        {
            let _ = fs::set_permissions(&self.config_dir, fs::Permissions::from_mode(0o700));
            let _ = fs::set_permissions(&wallpapers_dir, fs::Permissions::from_mode(0o700));
        }

        let file_path = wallpapers_dir.join(safe_name);

        fs::write(&file_path, data).map_err(|e| match locale {
            crate::messages::Locale::En => format!("Failed to save wallpaper image: {}", e),
            crate::messages::Locale::Ja => format!("壁紙画像の保存に失敗しました: {}", e),
        })?;
        #[cfg(unix)]
        {
            let _ = fs::set_permissions(&file_path, fs::Permissions::from_mode(0o600));
        }

        Ok(file_path.to_string_lossy().to_string())
    }

    pub fn migrate_base64_wallpaper(&self, cfg: &mut AppConfig) -> bool {
        if let Some(ref bg) = cfg.terminal.background_image {
            if bg.starts_with("data:image/") {
                if let Some(comma_pos) = bg.find(',') {
                    let header = &bg[..comma_pos];
                    let base64_str = &bg[comma_pos + 1..];
                    let ext = if header.contains("image/jpeg") || header.contains("image/jpg") {
                        "jpg"
                    } else if header.contains("image/webp") {
                        "webp"
                    } else if header.contains("image/gif") {
                        "gif"
                    } else {
                        "png"
                    };

                    if let Ok(decoded_bytes) = BASE64_STANDARD.decode(base64_str.trim()) {
                        let file_name = format!("migrated_wallpaper.{}", ext);
                        if let Ok(saved_path) = self.save_wallpaper_data(&file_name, &decoded_bytes)
                        {
                            cfg.terminal.background_image = Some(saved_path);
                            return true;
                        }
                    }
                }
            }
        }
        false
    }

    pub fn load(&self) -> AppConfig {
        #[cfg(unix)]
        {
            if self.config_dir.exists() {
                let _ = fs::set_permissions(&self.config_dir, fs::Permissions::from_mode(0o700));
            }
        }
        if self.config_path.exists() {
            #[cfg(unix)]
            {
                let _ = fs::set_permissions(&self.config_path, fs::Permissions::from_mode(0o600));
            }
            if let Ok(content) = fs::read_to_string(&self.config_path) {
                if let Ok(mut cfg) = serde_json::from_str::<AppConfig>(&content) {
                    let mut needs_save = self.migrate_base64_wallpaper(&mut cfg);
                    let normalized_history = cfg.history.normalized();
                    if cfg.history != normalized_history {
                        cfg.history = normalized_history;
                        needs_save = true;
                    }
                    if needs_save {
                        let _ = self.save_internal(&cfg);
                    }
                    return cfg;
                }
            }
        }
        let default_cfg = AppConfig::default();
        let _ = self.save(&default_cfg);
        default_cfg
    }

    fn save_internal(&self, config: &AppConfig) -> Result<(), String> {
        if !self.config_dir.exists() {
            let _ = fs::create_dir_all(&self.config_dir);
        }
        #[cfg(unix)]
        {
            let _ = fs::set_permissions(&self.config_dir, fs::Permissions::from_mode(0o700));
        }
        let json = serde_json::to_string_pretty(config)
            .map_err(|e| format!("Failed to serialize config: {}", e))?;
        fs::write(&self.config_path, json)
            .map_err(|e| format!("Failed to write config file: {}", e))?;
        #[cfg(unix)]
        {
            let _ = fs::set_permissions(&self.config_path, fs::Permissions::from_mode(0o600));
        }
        Ok(())
    }

    pub fn save(&self, config: &AppConfig) -> Result<(), String> {
        let mut cfg = config.clone();
        let locale = crate::messages::Locale::from_language_tag(&cfg.general.language);
        cfg.ai.validate_all()?;
        cfg.history = cfg.history.normalized();
        if let Some(ref bg) = cfg.terminal.background_image {
            validate_wallpaper_file_path_for_locale(bg, locale)?;
        }
        self.migrate_base64_wallpaper(&mut cfg);
        self.save_internal(&cfg)
    }
}

pub fn validate_wallpaper_file_path(path_str: &str) -> Result<(), String> {
    validate_wallpaper_file_path_for_locale(path_str, crate::messages::Locale::En)
}

pub fn validate_wallpaper_file_path_for_locale(
    path_str: &str,
    locale: crate::messages::Locale,
) -> Result<(), String> {
    let trimmed = path_str.trim();
    if trimmed.is_empty()
        || trimmed == "none"
        || trimmed == "preset_cyberpunk"
        || trimmed == "preset_official"
    {
        return Ok(());
    }
    let expanded = if let Some(rest) = trimmed.strip_prefix("~/") {
        if let Some(home) = dirs::home_dir() {
            home.join(rest)
        } else {
            PathBuf::from(trimmed)
        }
    } else if let Some(rest) = trimmed.strip_prefix("$HOME/") {
        if let Some(home) = dirs::home_dir() {
            home.join(rest)
        } else {
            PathBuf::from(trimmed)
        }
    } else {
        PathBuf::from(trimmed)
    };

    if !expanded.is_file() {
        return Err(match locale {
            crate::messages::Locale::En => {
                format!("ENOENT: Wallpaper file does not exist: {}", trimmed)
            }
            crate::messages::Locale::Ja => {
                format!("ENOENT: 指定された壁紙ファイルが存在しません: {}", trimmed)
            }
        });
    }

    use std::io::Read;
    let mut file = fs::File::open(&expanded).map_err(|e| match locale {
        crate::messages::Locale::En => format!("EACCES: Failed to open wallpaper file: {}", e),
        crate::messages::Locale::Ja => format!("EACCES: 壁紙ファイルを開けませんでした: {}", e),
    })?;
    let mut buffer = [0u8; 512];
    let bytes_read = file.read(&mut buffer).map_err(|e| match locale {
        crate::messages::Locale::En => format!("EIO: Failed to read wallpaper file: {}", e),
        crate::messages::Locale::Ja => format!("EIO: 壁紙ファイルの読み込みに失敗しました: {}", e),
    })?;
    if bytes_read == 0 {
        return Err(crate::messages::pick(
            locale,
            "EINVAL: Wallpaper file is empty.",
            "EINVAL: 壁紙ファイルが空です。",
        )
        .to_string());
    }

    validate_image_data_and_filename_for_locale(
        expanded
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("wallpaper.png"),
        &buffer[..bytes_read],
        locale,
    )
    .map(|_| ())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_base64_wallpaper_migration() {
        let temp_dir = std::env::temp_dir().join(format!("waddle_test_{}", uuid::Uuid::new_v4()));
        let _ = fs::create_dir_all(&temp_dir);

        let manager = ConfigManager {
            config_path: temp_dir.join("config.json"),
            config_dir: temp_dir.clone(),
        };

        let dummy_png_bytes = b"\x89PNG\r\n\x1a\nfake-png-image-binary-data";
        let encoded = BASE64_STANDARD.encode(dummy_png_bytes);
        let mut cfg = AppConfig::default();
        cfg.terminal.background_image = Some(format!("data:image/png;base64,{}", encoded));

        let migrated = manager.migrate_base64_wallpaper(&mut cfg);
        assert!(migrated);

        let new_bg = cfg.terminal.background_image.clone().unwrap();
        assert!(new_bg.ends_with("migrated_wallpaper.png"));
        assert!(Path::new(&new_bg).exists());

        let read_data = fs::read(&new_bg).unwrap();
        assert_eq!(read_data, dummy_png_bytes);

        // Save and verify config file does not contain base64
        manager.save(&cfg).unwrap();
        let saved_json = fs::read_to_string(&manager.config_path).unwrap();
        assert!(!saved_json.contains("data:image/png;base64"));
        assert!(saved_json.contains("migrated_wallpaper.png"));

        let _ = fs::remove_dir_all(&temp_dir);
    }

    #[test]
    fn test_save_wallpaper_validation() {
        let temp_dir =
            std::env::temp_dir().join(format!("waddle_wp_test_{}", uuid::Uuid::new_v4()));
        let manager = ConfigManager {
            config_path: temp_dir.join("config.json"),
            config_dir: temp_dir.clone(),
        };

        // 1. Valid PNG
        let valid_png = b"\x89PNG\r\n\x1a\nvalid_png_content";
        assert!(manager.save_wallpaper_data("custom.png", valid_png).is_ok());

        // 2. Valid JPEG
        let valid_jpg = b"\xFF\xD8\xFFvalid_jpg_content";
        assert!(manager.save_wallpaper_data("photo.jpg", valid_jpg).is_ok());

        // 3. Invalid script or binary must be rejected
        let evil_script = b"#!/bin/bash\nrm -rf /";
        assert!(manager
            .save_wallpaper_data("script.sh", evil_script)
            .is_err());

        let evil_png_named_script = b"#!/bin/bash\necho pwned";
        assert!(manager
            .save_wallpaper_data("fake.png", evil_png_named_script)
            .is_err());

        let _ = fs::remove_dir_all(&temp_dir);
    }

    #[test]
    fn test_general_config_default() {
        let json_without_general = r#"{
            "ai": {
                "provider": "ollama",
                "ollama_endpoint": "http://localhost:11434",
                "ollama_model": "llama3.2",
                "temperature": 0.2
            },
            "terminal": {
                "font_family": "monospace",
                "font_size": 14,
                "theme": "waddle_dark",
                "cursor_style": "block",
                "cursor_blink": true,
                "opacity": 0.95,
                "scrollback": 10000
            }
        }"#;

        let cfg: AppConfig = serde_json::from_str(json_without_general).unwrap();
        assert_eq!(cfg.general.language, "en-US");
        assert!(cfg.git.enabled);
        assert!(cfg.git.restrict_to_github);
    }

    #[test]
    fn test_git_config_custom() {
        let json_custom_git = r#"{
            "ai": {
                "provider": "ollama",
                "ollama_endpoint": "http://localhost:11434",
                "ollama_model": "llama3.2",
                "temperature": 0.2
            },
            "terminal": {
                "font_family": "monospace",
                "font_size": 14,
                "theme": "waddle_dark",
                "cursor_style": "block",
                "cursor_blink": true,
                "opacity": 0.95,
                "scrollback": 10000
            },
            "git": {
                "enabled": false,
                "restrict_to_github": false
            }
        }"#;

        let cfg: AppConfig = serde_json::from_str(json_custom_git).unwrap();
        assert!(!cfg.git.enabled);
        assert!(!cfg.git.restrict_to_github);
    }

    #[test]
    fn test_validate_wallpaper_file_path() {
        let temp_dir =
            std::env::temp_dir().join(format!("waddle_val_test_{}", uuid::Uuid::new_v4()));
        let _ = fs::create_dir_all(&temp_dir);

        // Valid preset / none
        assert!(validate_wallpaper_file_path("none").is_ok());
        assert!(validate_wallpaper_file_path("preset_cyberpunk").is_ok());

        // Fake png with text content must be rejected
        let fake_png_path = temp_dir.join("test.png");
        fs::write(&fake_png_path, b"this is a text file masquerading as png").unwrap();
        let res_ja = validate_wallpaper_file_path_for_locale(
            fake_png_path.to_str().unwrap(),
            crate::messages::Locale::Ja,
        );
        assert!(res_ja.is_err());
        let err_ja = res_ja.unwrap_err();
        assert!(err_ja.starts_with("EINVAL:"));
        assert!(err_ja.contains("許可されていないファイル形式"));

        let res_en = validate_wallpaper_file_path_for_locale(
            fake_png_path.to_str().unwrap(),
            crate::messages::Locale::En,
        );
        assert!(res_en.is_err());
        let err_en = res_en.unwrap_err();
        assert!(err_en.starts_with("EINVAL:"));
        assert!(err_en.contains("Unsupported image format"));

        let missing_en = validate_wallpaper_file_path_for_locale(
            temp_dir.join("missing.png").to_str().unwrap(),
            crate::messages::Locale::En,
        )
        .unwrap_err();
        assert!(missing_en.starts_with("ENOENT:"));
        assert!(missing_en.contains("Wallpaper file does not exist"));

        let missing_ja = validate_wallpaper_file_path_for_locale(
            temp_dir.join("missing.png").to_str().unwrap(),
            crate::messages::Locale::Ja,
        )
        .unwrap_err();
        assert!(missing_ja.starts_with("ENOENT:"));
        assert!(missing_ja.contains("指定された壁紙ファイルが存在しません"));

        // Valid png must be accepted
        let real_png_path = temp_dir.join("real.png");
        fs::write(
            &real_png_path,
            b"\x89PNG\r\n\x1a\nvalid_png_header_and_data",
        )
        .unwrap();
        assert!(validate_wallpaper_file_path(real_png_path.to_str().unwrap()).is_ok());

        let _ = fs::remove_dir_all(&temp_dir);
    }

    #[test]
    fn test_terminal_config_shell_integration_default_and_serde() {
        use crate::shell_integration::ShellIntegrationMode;

        let default_cfg = TerminalConfig::default();
        assert_eq!(default_cfg.shell_integration, ShellIntegrationMode::Auto);

        let json_missing_field = r#"{
            "font_family": "monospace",
            "font_size": 14,
            "theme": "waddle_dark",
            "cursor_style": "block",
            "cursor_blink": true,
            "opacity": 0.95,
            "scrollback": 10000
        }"#;
        let parsed: TerminalConfig = serde_json::from_str(json_missing_field).unwrap();
        assert_eq!(parsed.shell_integration, ShellIntegrationMode::Auto);

        let off_cfg = TerminalConfig {
            shell_integration: ShellIntegrationMode::Off,
            ..Default::default()
        };
        let serialized = serde_json::to_string(&off_cfg).unwrap();
        assert!(serialized.contains("\"shell_integration\":\"off\""));
        let round_trip: TerminalConfig = serde_json::from_str(&serialized).unwrap();
        assert_eq!(round_trip.shell_integration, ShellIntegrationMode::Off);
    }

    #[test]
    fn test_history_config_clamping_and_permissions() {
        let temp_dir =
            std::env::temp_dir().join(format!("waddle_hist_cfg_{}", uuid::Uuid::new_v4()));
        fs::create_dir_all(&temp_dir).unwrap();
        let manager = ConfigManager {
            config_path: temp_dir.join("config.json"),
            config_dir: temp_dir.clone(),
        };

        let mut cfg = AppConfig::default();
        assert_eq!(cfg.history.retention_days, 30);
        assert_eq!(cfg.history.max_size_mb, 50);
        assert_eq!(cfg.history.max_records, 10_000);

        // Out-of-range inputs (e.g., 0 or "unlimited" large numbers) must be clamped
        cfg.history.retention_days = 0;
        cfg.history.max_size_mb = 999;
        cfg.history.max_records = 50_000;
        manager.save(&cfg).unwrap();

        let loaded = manager.load();
        assert_eq!(loaded.history.retention_days, HISTORY_RETENTION_DAYS_MIN);
        assert_eq!(loaded.history.max_size_mb, HISTORY_MAX_SIZE_MB_MAX);
        assert_eq!(loaded.history.max_records, HISTORY_MAX_RECORDS_MAX);

        cfg.history.retention_days = 365;
        assert_eq!(
            cfg.history.normalized().retention_days,
            HISTORY_RETENTION_DAYS_MAX
        );

        #[cfg(unix)]
        {
            let dir_mode = fs::metadata(&temp_dir).unwrap().permissions().mode() & 0o777;
            let file_mode = fs::metadata(&manager.config_path)
                .unwrap()
                .permissions()
                .mode()
                & 0o777;
            assert_eq!(dir_mode, 0o700);
            assert_eq!(file_mode, 0o600);
        }

        let _ = fs::remove_dir_all(&temp_dir);
    }

    #[test]
    fn test_d_p0_05_legacy_localhost_config_not_silently_migrated_and_rejected_on_save() {
        let temp_dir = std::env::temp_dir().join(format!("waddle_dp005_{}", uuid::Uuid::new_v4()));
        fs::create_dir_all(&temp_dir).unwrap();
        let manager = ConfigManager {
            config_path: temp_dir.join("config.json"),
            config_dir: temp_dir.clone(),
        };

        let legacy_json = r#"{
            "ai": {
                "provider": "ollama",
                "ollama_endpoint": "http://localhost:11434",
                "ollama_model": "llama3.2",
                "temperature": 0.2
            },
            "terminal": {
                "font_family": "monospace",
                "font_size": 14,
                "theme": "waddle_dark",
                "cursor_style": "block",
                "cursor_blink": true,
                "opacity": 0.95,
                "scrollback": 10000
            }
        }"#;
        fs::write(&manager.config_path, legacy_json).unwrap();

        // 1. Load must NOT silently rewrite localhost -> 127.0.0.1
        let loaded = manager.load();
        assert_eq!(loaded.ai.ollama_endpoint, "http://localhost:11434");

        // 2. Explicit validation detects legacy localhost as an error
        assert!(loaded.ai.validate_endpoint().is_err());

        // 3. Saving legacy/invalid endpoint is explicitly rejected
        assert!(manager.save(&loaded).is_err());

        // 4. Default config uses 127.0.0.1 and passes validation & save
        let default_cfg = AppConfig::default();
        assert_eq!(default_cfg.ai.ollama_endpoint, "http://127.0.0.1:11434");
        assert_eq!(
            default_cfg.ai.openai_compat_endpoint,
            "http://127.0.0.1:1234/v1"
        );
        assert!(default_cfg.ai.validate_all().is_ok());
        assert!(manager.save(&default_cfg).is_ok());

        let _ = fs::remove_dir_all(&temp_dir);
    }

    #[test]
    fn test_step_3_6_ai_config_validates_openai_compat_and_provider() {
        let temp_dir =
            std::env::temp_dir().join(format!("waddle_step36_cfg_{}", uuid::Uuid::new_v4()));
        fs::create_dir_all(&temp_dir).unwrap();
        let manager = ConfigManager {
            config_path: temp_dir.join("config.json"),
            config_dir: temp_dir.clone(),
        };

        // Unknown provider is rejected on save
        let mut invalid_provider = AppConfig::default();
        invalid_provider.ai.provider = "cloud_openai".to_string();
        assert!(invalid_provider.ai.validate_all().is_err());
        assert!(manager.save(&invalid_provider).is_err());

        // Invalid openai_compat_endpoint (localhost / remote / missing port) is rejected on save
        let mut invalid_compat = AppConfig::default();
        invalid_compat.ai.openai_compat_endpoint = "http://localhost:1234/v1".to_string();
        assert!(invalid_compat.ai.validate_all().is_err());
        assert!(manager.save(&invalid_compat).is_err());

        let mut remote_compat = AppConfig::default();
        remote_compat.ai.openai_compat_endpoint = "https://api.example.com:443/v1".to_string();
        assert!(remote_compat.ai.validate_all().is_err());

        // Valid openai_compatible config with custom safe base path is persisted
        let mut valid_compat = AppConfig::default();
        valid_compat.ai.provider = "openai_compatible".to_string();
        valid_compat.ai.openai_compat_endpoint = "http://127.0.0.1:9931/v1".to_string();
        valid_compat.ai.openai_compat_model = "gemma-3-270m-it".to_string();
        assert!(valid_compat.ai.validate_all().is_ok());
        assert!(manager.save(&valid_compat).is_ok());

        let reloaded = manager.load();
        assert_eq!(reloaded.ai.provider, "openai_compatible");
        assert_eq!(
            reloaded.ai.openai_compat_endpoint,
            "http://127.0.0.1:9931/v1"
        );
        assert_eq!(reloaded.ai.openai_compat_model, "gemma-3-270m-it");

        // Legacy config.json without openai_compat_* fields deserializes cleanly with defaults
        let partial_json = r#"{
            "ai": {
                "provider": "ollama",
                "ollama_endpoint": "http://127.0.0.1:11434",
                "ollama_model": "llama3.2",
                "temperature": 0.2
            },
            "terminal": {
                "font_family": "monospace",
                "font_size": 14,
                "theme": "waddle_dark",
                "cursor_style": "block",
                "cursor_blink": true,
                "opacity": 0.95,
                "scrollback": 10000
            }
        }"#;
        fs::write(&manager.config_path, partial_json).unwrap();
        let loaded_partial = manager.load();
        assert_eq!(
            loaded_partial.ai.openai_compat_endpoint,
            "http://127.0.0.1:1234/v1"
        );
        assert_eq!(loaded_partial.ai.openai_compat_model, "");
        assert!(loaded_partial.ai.validate_all().is_ok());
        assert!(loaded_partial.terminal.watchdog_enabled);
        assert!(loaded_partial.terminal.watchdog_auto_analyze);
        assert!(loaded_partial.ai.agent_reset_approvals_on_run_start);

        // Saving and loading explicit agent_reset_approvals_on_run_start=false preserves it
        let mut reset_off = loaded_partial.clone();
        reset_off.ai.agent_reset_approvals_on_run_start = false;
        manager.save(&reset_off).unwrap();
        let reloaded_reset_off = manager.load();
        assert!(!reloaded_reset_off.ai.agent_reset_approvals_on_run_start);

        // Legacy config with explicit watchdog_auto_analyze=false preserves it and defaults watchdog_enabled=true
        let legacy_auto_off = r#"{
            "ai": {
                "provider": "ollama",
                "ollama_endpoint": "http://127.0.0.1:11434",
                "ollama_model": "llama3.2",
                "temperature": 0.2
            },
            "terminal": {
                "font_family": "monospace",
                "font_size": 14,
                "theme": "waddle_dark",
                "cursor_style": "block",
                "cursor_blink": true,
                "opacity": 0.95,
                "scrollback": 10000,
                "watchdog_auto_analyze": false
            }
        }"#;
        fs::write(&manager.config_path, legacy_auto_off).unwrap();
        let loaded_legacy_off = manager.load();
        assert!(loaded_legacy_off.terminal.watchdog_enabled);
        assert!(!loaded_legacy_off.terminal.watchdog_auto_analyze);
        assert!(!loaded_legacy_off.ai.agent_allow_file_creation);
        assert!(!loaded_legacy_off.ai.agent_allow_tee);
        assert!(!loaded_legacy_off.ai.pipeline_allow_file_creation);
        assert!(!loaded_legacy_off.ai.pipeline_allow_tee);

        // Explicit D-P10-16 toggles round-trip independently.
        let mut custom = loaded_legacy_off.clone();
        custom.ai.agent_allow_file_creation = true;
        custom.ai.pipeline_allow_tee = true;
        manager.save(&custom).unwrap();
        let reloaded_custom = manager.load();
        assert!(reloaded_custom.ai.agent_allow_file_creation);
        assert!(!reloaded_custom.ai.agent_allow_tee);
        assert!(!reloaded_custom.ai.pipeline_allow_file_creation);
        assert!(reloaded_custom.ai.pipeline_allow_tee);

        let _ = fs::remove_dir_all(&temp_dir);
    }
}
