use serde::{Deserialize, Serialize};
use std::fs;
use std::path::{Path, PathBuf};
use uuid::Uuid;

#[cfg(unix)]
use std::os::unix::fs::PermissionsExt;

/// Shell Integration 設定モード（D-A1 により既定値は `auto`）
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum ShellIntegrationMode {
    #[default]
    Auto,
    Off,
}

/// 判定対象シェル種別
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ShellKind {
    Bash,
    Zsh,
    Fish,
    Unsupported,
}

/// PTY セッションまたは設定上の Shell Integration 状態
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ShellIntegrationState {
    Active,
    Disabled,
    Unsupported,
    Fallback,
}

/// フロントエンド／IPC へ公開する Shell Integration 状態サマリ
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ShellIntegrationStatus {
    pub mode: ShellIntegrationMode,
    pub shell_kind: ShellKind,
    pub state: ShellIntegrationState,
    pub script_dir: Option<String>,
    pub reason: Option<String>,
}

/// PTY 起動時に適用する統合引数・環境変数・補助 nonce をまとめた起動計画
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ShellLaunchPlan {
    pub args: Vec<String>,
    pub env_set: Vec<(String, String)>,
    pub env_remove: Vec<String>,
    pub nonce: Option<String>,
    pub status: ShellIntegrationStatus,
}

/// シェル別の組み込み統合スクリプト定義（Step 1.3〜1.5 で順次登録）
#[derive(Debug, Clone, Copy, Default)]
pub struct ShellScripts {
    pub bash: Option<&'static str>,
    pub zsh_zshenv: Option<&'static str>,
    pub zsh_zprofile: Option<&'static str>,
    pub zsh_zshrc: Option<&'static str>,
    pub fish: Option<&'static str>,
}

impl ShellScripts {
    /// 実運用向け組み込みスクリプト定義を返す。
    /// Step 1.1 時点では全シェル未登録（`None`）とし、安全な通常起動へフォールバックする。
    pub const fn builtin() -> Self {
        Self {
            bash: None,
            zsh_zshenv: None,
            zsh_zprofile: None,
            zsh_zshrc: None,
            fish: None,
        }
    }
}

/// `~/.config/waddle/shell-integration/` 配下のスクリプト配置と起動計画を管理する。
/// D-C2 に従い、ユーザーの `.bashrc` / `.zshrc` / `config.fish` 等は一切変更しない。
#[derive(Debug, Clone)]
pub struct ShellIntegrationManager {
    base_dir: PathBuf,
    scripts: ShellScripts,
}

impl Default for ShellIntegrationManager {
    fn default() -> Self {
        Self::new()
    }
}

impl ShellIntegrationManager {
    pub fn new() -> Self {
        let base_dir = dirs::config_dir()
            .unwrap_or_else(|| PathBuf::from("."))
            .join("waddle")
            .join("shell-integration");
        Self {
            base_dir,
            scripts: ShellScripts::builtin(),
        }
    }

    pub fn with_base_dir(base_dir: PathBuf) -> Self {
        Self {
            base_dir,
            scripts: ShellScripts::builtin(),
        }
    }

    pub fn with_base_dir_and_scripts(base_dir: PathBuf, scripts: ShellScripts) -> Self {
        Self { base_dir, scripts }
    }

    /// シェルパスまたはコマンド名から対応シェル種別を判定する。
    pub fn detect_shell_kind(shell_cmd: &str) -> ShellKind {
        let trimmed = shell_cmd.trim();
        if trimmed.is_empty() {
            return ShellKind::Unsupported;
        }
        let file_name = Path::new(trimmed)
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or(trimmed);
        let normalized = file_name.trim_start_matches('-').to_ascii_lowercase();
        match normalized.as_str() {
            "bash" => ShellKind::Bash,
            "zsh" => ShellKind::Zsh,
            "fish" => ShellKind::Fish,
            _ => ShellKind::Unsupported,
        }
    }

    /// PTY 起動単位の 128bit ランダム `nonce`（32 桁小文字 16 進数）を生成する（D-P0-03）。
    pub fn generate_nonce() -> String {
        Uuid::new_v4().simple().to_string()
    }

    pub fn script_dir(&self) -> &Path {
        &self.base_dir
    }

    pub fn bash_script_path(&self) -> PathBuf {
        self.base_dir.join("waddle.bash")
    }

    pub fn zsh_zdotdir_path(&self) -> PathBuf {
        self.base_dir.join("zdotdir")
    }

    pub fn fish_script_path(&self) -> PathBuf {
        self.base_dir.join("waddle.fish")
    }

    /// 指定シェルのスクリプトを安全に配置する。
    /// スクリプト未登録時は `Ok(false)` を返し、ディレクトリ・ファイルは作成しない。
    pub fn deploy_scripts_for(&self, kind: ShellKind) -> Result<bool, String> {
        match kind {
            ShellKind::Bash => {
                let Some(content) = self.scripts.bash else {
                    return Ok(false);
                };
                ensure_secure_dir(&self.base_dir)?;
                write_secure_script(&self.bash_script_path(), content)?;
                Ok(true)
            }
            ShellKind::Zsh => {
                let (Some(zshenv), Some(zprofile), Some(zshrc)) = (
                    self.scripts.zsh_zshenv,
                    self.scripts.zsh_zprofile,
                    self.scripts.zsh_zshrc,
                ) else {
                    return Ok(false);
                };
                ensure_secure_dir(&self.base_dir)?;
                let zdotdir = self.zsh_zdotdir_path();
                ensure_secure_dir(&zdotdir)?;
                write_secure_script(&zdotdir.join(".zshenv"), zshenv)?;
                write_secure_script(&zdotdir.join(".zprofile"), zprofile)?;
                write_secure_script(&zdotdir.join(".zshrc"), zshrc)?;
                Ok(true)
            }
            ShellKind::Fish => {
                let Some(content) = self.scripts.fish else {
                    return Ok(false);
                };
                ensure_secure_dir(&self.base_dir)?;
                write_secure_script(&self.fish_script_path(), content)?;
                Ok(true)
            }
            ShellKind::Unsupported => Ok(false),
        }
    }

    /// シェル起動時に使用する注入計画を生成する。
    /// 配置エラー時・スクリプト未登録時もパニックせず、素の通常起動へフォールバックする。
    pub fn prepare_launch(&self, shell_cmd: &str, mode: ShellIntegrationMode) -> ShellLaunchPlan {
        let shell_kind = Self::detect_shell_kind(shell_cmd);
        let script_dir_str = self.base_dir.to_string_lossy().to_string();

        if mode == ShellIntegrationMode::Off {
            return ShellLaunchPlan {
                args: Vec::new(),
                env_set: Vec::new(),
                env_remove: Vec::new(),
                nonce: None,
                status: ShellIntegrationStatus {
                    mode,
                    shell_kind,
                    state: ShellIntegrationState::Disabled,
                    script_dir: Some(script_dir_str),
                    reason: Some("Shell integration is disabled in settings".to_string()),
                },
            };
        }

        if shell_kind == ShellKind::Unsupported {
            return ShellLaunchPlan {
                args: Vec::new(),
                env_set: Vec::new(),
                env_remove: Vec::new(),
                nonce: None,
                status: ShellIntegrationStatus {
                    mode,
                    shell_kind,
                    state: ShellIntegrationState::Unsupported,
                    script_dir: Some(script_dir_str),
                    reason: Some(format!("Unsupported shell for integration: {}", shell_cmd)),
                },
            };
        }

        match self.deploy_scripts_for(shell_kind) {
            Ok(false) => ShellLaunchPlan {
                args: Vec::new(),
                env_set: Vec::new(),
                env_remove: Vec::new(),
                nonce: None,
                status: ShellIntegrationStatus {
                    mode,
                    shell_kind,
                    state: ShellIntegrationState::Fallback,
                    script_dir: Some(script_dir_str),
                    reason: Some(
                        "Shell integration script is not registered for this shell".to_string(),
                    ),
                },
            },
            Err(err) => ShellLaunchPlan {
                args: Vec::new(),
                env_set: Vec::new(),
                env_remove: Vec::new(),
                nonce: None,
                status: ShellIntegrationStatus {
                    mode,
                    shell_kind,
                    state: ShellIntegrationState::Fallback,
                    script_dir: Some(script_dir_str),
                    reason: Some(err),
                },
            },
            Ok(true) => {
                let nonce = Self::generate_nonce();
                let mut args = Vec::new();
                let mut env_set = vec![
                    ("WADDLE_SHELL_INTEGRATION".to_string(), "1".to_string()),
                    ("WADDLE_OSC_NONCE".to_string(), nonce.clone()),
                ];
                let env_remove = Vec::new();

                match shell_kind {
                    ShellKind::Bash => {
                        args.push("--init-file".to_string());
                        args.push(self.bash_script_path().to_string_lossy().to_string());
                    }
                    ShellKind::Zsh => {
                        let wrap_zdotdir = self.zsh_zdotdir_path().to_string_lossy().to_string();
                        if let Ok(orig_zdotdir) = std::env::var("ZDOTDIR") {
                            if orig_zdotdir != wrap_zdotdir {
                                env_set.push(("WADDLE_ORIG_ZDOTDIR".to_string(), orig_zdotdir));
                            }
                        }
                        env_set.push(("WADDLE_WRAP_ZDOTDIR".to_string(), wrap_zdotdir.clone()));
                        env_set.push(("ZDOTDIR".to_string(), wrap_zdotdir));
                    }
                    ShellKind::Fish => {
                        let escaped_path = self
                            .fish_script_path()
                            .to_string_lossy()
                            .replace('\'', "\\'");
                        args.push("--init-command".to_string());
                        args.push(format!("test -r '{p}'; and source '{p}'", p = escaped_path));
                    }
                    ShellKind::Unsupported => {}
                }

                ShellLaunchPlan {
                    args,
                    env_set,
                    env_remove,
                    nonce: Some(nonce),
                    status: ShellIntegrationStatus {
                        mode,
                        shell_kind,
                        state: ShellIntegrationState::Active,
                        script_dir: Some(script_dir_str),
                        reason: None,
                    },
                }
            }
        }
    }

    /// ディスク書込や nonce 生成を伴わずに現在設定と対象シェルから有効状態を算出する。
    pub fn effective_status(
        &self,
        shell_cmd: &str,
        mode: ShellIntegrationMode,
    ) -> ShellIntegrationStatus {
        let shell_kind = Self::detect_shell_kind(shell_cmd);
        let script_dir = Some(self.base_dir.to_string_lossy().to_string());

        if mode == ShellIntegrationMode::Off {
            return ShellIntegrationStatus {
                mode,
                shell_kind,
                state: ShellIntegrationState::Disabled,
                script_dir,
                reason: Some("Shell integration is disabled in settings".to_string()),
            };
        }

        if shell_kind == ShellKind::Unsupported {
            return ShellIntegrationStatus {
                mode,
                shell_kind,
                state: ShellIntegrationState::Unsupported,
                script_dir,
                reason: Some(format!("Unsupported shell for integration: {}", shell_cmd)),
            };
        }

        let has_script = match shell_kind {
            ShellKind::Bash => self.scripts.bash.is_some(),
            ShellKind::Zsh => {
                self.scripts.zsh_zshenv.is_some()
                    && self.scripts.zsh_zprofile.is_some()
                    && self.scripts.zsh_zshrc.is_some()
            }
            ShellKind::Fish => self.scripts.fish.is_some(),
            ShellKind::Unsupported => false,
        };

        if !has_script {
            return ShellIntegrationStatus {
                mode,
                shell_kind,
                state: ShellIntegrationState::Fallback,
                script_dir,
                reason: Some(
                    "Shell integration script is not registered for this shell".to_string(),
                ),
            };
        }

        ShellIntegrationStatus {
            mode,
            shell_kind,
            state: ShellIntegrationState::Active,
            script_dir,
            reason: None,
        }
    }
}

fn ensure_not_symlink(path: &Path) -> Result<(), String> {
    match fs::symlink_metadata(path) {
        Ok(meta) if meta.file_type().is_symlink() => Err(format!(
            "Refusing symlink path in shell integration directory: {}",
            path.display()
        )),
        Ok(_) => Ok(()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(format!("Failed to inspect path {}: {}", path.display(), e)),
    }
}

fn ensure_secure_dir(dir: &Path) -> Result<(), String> {
    if let Some(parent) = dir.parent() {
        ensure_not_symlink(parent)?;
    }
    ensure_not_symlink(dir)?;
    if !dir.exists() {
        fs::create_dir_all(dir)
            .map_err(|e| format!("Failed to create shell integration dir: {}", e))?;
    }
    #[cfg(unix)]
    {
        fs::set_permissions(dir, fs::Permissions::from_mode(0o700))
            .map_err(|e| format!("Failed to set 0700 permissions on dir: {}", e))?;
    }
    Ok(())
}

fn write_secure_script(path: &Path, content: &str) -> Result<(), String> {
    ensure_not_symlink(path)?;
    if let Ok(existing) = fs::read_to_string(path) {
        if existing == content {
            #[cfg(unix)]
            {
                let _ = fs::set_permissions(path, fs::Permissions::from_mode(0o600));
            }
            return Ok(());
        }
    }
    fs::write(path, content).map_err(|e| format!("Failed to write shell script: {}", e))?;
    #[cfg(unix)]
    {
        fs::set_permissions(path, fs::Permissions::from_mode(0o600))
            .map_err(|e| format!("Failed to set 0600 permissions on script: {}", e))?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mock_scripts() -> ShellScripts {
        ShellScripts {
            bash: Some("# mock waddle.bash\n"),
            zsh_zshenv: Some("# mock .zshenv\n"),
            zsh_zprofile: Some("# mock .zprofile\n"),
            zsh_zshrc: Some("# mock .zshrc\n"),
            fish: Some("# mock waddle.fish\n"),
        }
    }

    fn temp_test_dir(label: &str) -> PathBuf {
        std::env::temp_dir().join(format!(
            "waddle_shell_int_test_{}_{}",
            label,
            Uuid::new_v4().simple()
        ))
    }

    #[test]
    fn test_detect_shell_kind_variants() {
        assert_eq!(
            ShellIntegrationManager::detect_shell_kind("/bin/bash"),
            ShellKind::Bash
        );
        assert_eq!(
            ShellIntegrationManager::detect_shell_kind("/usr/bin/zsh"),
            ShellKind::Zsh
        );
        assert_eq!(
            ShellIntegrationManager::detect_shell_kind("/usr/bin/fish"),
            ShellKind::Fish
        );
        assert_eq!(
            ShellIntegrationManager::detect_shell_kind("-zsh"),
            ShellKind::Zsh
        );
        assert_eq!(
            ShellIntegrationManager::detect_shell_kind("/bin/sh"),
            ShellKind::Unsupported
        );
        assert_eq!(
            ShellIntegrationManager::detect_shell_kind("nu"),
            ShellKind::Unsupported
        );
        assert_eq!(
            ShellIntegrationManager::detect_shell_kind("  "),
            ShellKind::Unsupported
        );
    }

    #[test]
    fn test_shell_integration_mode_default_and_serde() {
        assert_eq!(ShellIntegrationMode::default(), ShellIntegrationMode::Auto);
        assert_eq!(
            serde_json::to_string(&ShellIntegrationMode::Auto).unwrap(),
            "\"auto\""
        );
        assert_eq!(
            serde_json::to_string(&ShellIntegrationMode::Off).unwrap(),
            "\"off\""
        );
        let parsed_off: ShellIntegrationMode = serde_json::from_str("\"off\"").unwrap();
        assert_eq!(parsed_off, ShellIntegrationMode::Off);
    }

    #[test]
    fn test_prepare_launch_off_returns_disabled() {
        let dir = temp_test_dir("off");
        let mgr = ShellIntegrationManager::with_base_dir_and_scripts(dir.clone(), mock_scripts());
        let plan = mgr.prepare_launch("/usr/bin/bash", ShellIntegrationMode::Off);

        assert!(plan.args.is_empty());
        assert!(plan.env_set.is_empty());
        assert!(plan.nonce.is_none());
        assert_eq!(plan.status.mode, ShellIntegrationMode::Off);
        assert_eq!(plan.status.shell_kind, ShellKind::Bash);
        assert_eq!(plan.status.state, ShellIntegrationState::Disabled);
        assert!(!dir.exists());
    }

    #[test]
    fn test_prepare_launch_unsupported_shell() {
        let dir = temp_test_dir("unsupported");
        let mgr = ShellIntegrationManager::with_base_dir_and_scripts(dir.clone(), mock_scripts());
        let plan = mgr.prepare_launch("/bin/dash", ShellIntegrationMode::Auto);

        assert!(plan.args.is_empty());
        assert!(plan.env_set.is_empty());
        assert!(plan.nonce.is_none());
        assert_eq!(plan.status.shell_kind, ShellKind::Unsupported);
        assert_eq!(plan.status.state, ShellIntegrationState::Unsupported);
        assert!(!dir.exists());
    }

    #[test]
    fn test_prepare_launch_builtin_unregistered_falls_back_safely() {
        let dir = temp_test_dir("builtin_fallback");
        let mgr = ShellIntegrationManager::with_base_dir(dir.clone());
        let plan = mgr.prepare_launch("/usr/bin/fish", ShellIntegrationMode::Auto);

        assert!(plan.args.is_empty());
        assert!(plan.env_set.is_empty());
        assert!(plan.nonce.is_none());
        assert_eq!(plan.status.shell_kind, ShellKind::Fish);
        assert_eq!(plan.status.state, ShellIntegrationState::Fallback);
        assert!(!dir.exists());
    }

    #[test]
    fn test_prepare_launch_bash_deploys_and_builds_init_file_args() {
        let dir = temp_test_dir("bash");
        let mgr = ShellIntegrationManager::with_base_dir_and_scripts(dir.clone(), mock_scripts());
        let plan = mgr.prepare_launch("/usr/bin/bash", ShellIntegrationMode::Auto);

        assert_eq!(plan.status.state, ShellIntegrationState::Active);
        assert_eq!(plan.args.len(), 2);
        assert_eq!(plan.args[0], "--init-file");
        assert_eq!(plan.args[1], mgr.bash_script_path().to_string_lossy());

        let nonce = plan.nonce.expect("nonce should be generated");
        assert_eq!(nonce.len(), 32);
        assert!(nonce.chars().all(|c| c.is_ascii_hexdigit()));
        assert!(plan
            .env_set
            .contains(&("WADDLE_SHELL_INTEGRATION".to_string(), "1".to_string())));
        assert!(plan
            .env_set
            .contains(&("WADDLE_OSC_NONCE".to_string(), nonce)));

        #[cfg(unix)]
        {
            let dir_mode = fs::metadata(&dir).unwrap().permissions().mode() & 0o777;
            let file_mode = fs::metadata(mgr.bash_script_path())
                .unwrap()
                .permissions()
                .mode()
                & 0o777;
            assert_eq!(dir_mode, 0o700);
            assert_eq!(file_mode, 0o600);
        }

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn test_prepare_launch_zsh_deploys_zdotdir_and_env() {
        let dir = temp_test_dir("zsh");
        let mgr = ShellIntegrationManager::with_base_dir_and_scripts(dir.clone(), mock_scripts());
        let plan = mgr.prepare_launch("/usr/bin/zsh", ShellIntegrationMode::Auto);

        assert_eq!(plan.status.state, ShellIntegrationState::Active);
        assert!(plan.args.is_empty());
        let expected_zdotdir = mgr.zsh_zdotdir_path().to_string_lossy().to_string();
        assert!(plan
            .env_set
            .contains(&("ZDOTDIR".to_string(), expected_zdotdir.clone())));
        assert!(plan
            .env_set
            .contains(&("WADDLE_WRAP_ZDOTDIR".to_string(), expected_zdotdir)));
        assert!(mgr.zsh_zdotdir_path().join(".zshenv").is_file());
        assert!(mgr.zsh_zdotdir_path().join(".zprofile").is_file());
        assert!(mgr.zsh_zdotdir_path().join(".zshrc").is_file());

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn test_prepare_launch_fish_deploys_init_command_and_escapes_quotes() {
        let dir = temp_test_dir("fish's");
        let mgr = ShellIntegrationManager::with_base_dir_and_scripts(dir.clone(), mock_scripts());
        let plan = mgr.prepare_launch("/usr/bin/fish", ShellIntegrationMode::Auto);

        assert_eq!(plan.status.state, ShellIntegrationState::Active);
        assert_eq!(plan.args.len(), 2);
        assert_eq!(plan.args[0], "--init-command");
        assert!(plan.args[1].contains("\\'"));
        assert!(plan.args[1].starts_with("test -r '"));
        assert!(mgr.fish_script_path().is_file());

        let _ = fs::remove_dir_all(&dir);
    }

    #[cfg(unix)]
    #[test]
    fn test_prepare_launch_rejects_symlink_base_dir_and_falls_back() {
        let target = temp_test_dir("sym_target");
        let link = temp_test_dir("sym_link");
        fs::create_dir_all(&target).unwrap();
        std::os::unix::fs::symlink(&target, &link).unwrap();

        let mgr = ShellIntegrationManager::with_base_dir_and_scripts(link.clone(), mock_scripts());
        let plan = mgr.prepare_launch("/usr/bin/bash", ShellIntegrationMode::Auto);

        assert_eq!(plan.status.state, ShellIntegrationState::Fallback);
        assert!(plan.args.is_empty());
        assert!(plan.nonce.is_none());
        assert!(plan
            .status
            .reason
            .as_deref()
            .unwrap_or("")
            .contains("symlink"));

        let _ = fs::remove_file(&link);
        let _ = fs::remove_dir_all(&target);
    }

    #[test]
    fn test_effective_status_does_not_create_dir() {
        let dir = temp_test_dir("effective");
        let mgr = ShellIntegrationManager::with_base_dir_and_scripts(dir.clone(), mock_scripts());
        let status = mgr.effective_status("/usr/bin/zsh", ShellIntegrationMode::Auto);

        assert_eq!(status.state, ShellIntegrationState::Active);
        assert_eq!(status.shell_kind, ShellKind::Zsh);
        assert!(!dir.exists());
    }
}
