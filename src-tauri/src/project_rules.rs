use serde::{Deserialize, Serialize};
use std::path::Path;

#[derive(Debug, Serialize, Deserialize, Clone, PartialEq, Eq)]
pub struct ProjectRulesInfo {
    pub content: String,
    pub filename: String,
    pub relative_path: String,
}

pub const DEFAULT_RULES_EN: &str = r#"# Waddle Global AI Rules & Context
> **Location**: `~/.config/waddle/rules.md`  
> **Target Locales**: English (`en-US`, `en-GB`)  
> This file is referenced by Waddle's local AI when operating outside individual projects or as a global baseline.  
> Customize the rules below to fit your global environment requirements.

## 1. Environment & Tech Stack Preferences
- Platform: Linux (Desktop & Terminal)
- Preferred Package Manager: npm (for Node.js), pacman (for Arch/CachyOS system packages)
- Shell: bash / zsh / fish

## 2. Command Execution Policy (Ctrl + K / Pipelines)
When the AI proposes terminal commands, strictly adhere to the following:
- Safe Operations:
  - Never propose destructive wipe commands like rm -rf / or deleting root filesystem.
  - Require --force-with-lease for force git pushes.
- Package Management:
  - Prefer standard package management without unnecessary sudo flags where possible.

## 3. Coding Standards & Architectural Guidelines
- Error Handling: Prefer idiomatic Result/Option types over unwrap().
- Clean Structure: Keep scripts and components modular and readable.

## 4. Git Commit Conventions (Conventional Commits)
- Format: <type>(<scope>): <short description in imperative mood>
- Standard Types: feat, fix, refactor, perf, style, docs, chore

## 5. Security & Privacy Guardrails
- Never output API keys, private credentials, or access tokens in generated code or logs.
- Guard against unintentional path traversal outside the active working directory.
"#;

pub const DEFAULT_RULES_JA: &str = r#"# Waddle グローバル共通 AI ルール & コンテキスト
> **配置場所**: `~/.config/waddle/rules_ja.md`  
> **対象言語**: 日本語 (`ja`)  
> このファイルは個別プロジェクト外で作業する際、またはグローバル共通の指針として Waddle のローカル AI が参照します。  
> 環境や好みに合わせて以下のルールを編集・カスタマイズしてご利用ください。

## 1. 環境 & 技術スタック基本方針
- プラットフォーム: Linux (デスクトップ & ターミナル)
- 推奨パッケージマネージャ: npm (Node.js 用)、pacman (Arch/CachyOS システムパッケージ用)
- シェル環境: bash / zsh / fish

## 2. コマンド実行ポリシー (Ctrl + K / パイプライン)
AI がターミナルコマンドを提案する際は、以下の安全ルールを遵守してください。
- 安全な操作:
  - rm -rf / やルートファイルシステムの削除など、破壊的コマンドは絶対に提案しないこと。
  - Git の強制プッシュが必要な場合は --force ではなく --force-with-lease を明示すること。
- パッケージ管理:
  - システムパッケージ追加時は Arch/CachyOS 系 (sudo pacman -S <pkg>) を優先すること。

## 3. コーディング規約 & 設計方針
- エラー処理: unwrap() を避け、Result や Option を適切に処理すること。
- モジュール性: スクリプトやコードは関心の分離を意識し、可読性を高く保つこと。

## 4. Git コミット規約 (Conventional Commits)
- コミットメッセージ形式: <type>(<scope>): <日本語または英語での簡潔な要約>
- 主要 Type: feat, fix, refactor, perf, style, docs, chore

## 5. セキュリティ & プライバシー保護
- API キー、秘密鍵、パスワード、認証トークンを生成コードやコミットメッセージ、ログに出力しないこと。
- カレント作業ディレクトリ外への予期せぬパストラバーサルを避けること。
"#;

/// Ensures that default global rules files (`rules.md` and `rules_ja.md`) exist under the config directory.
pub fn ensure_global_rules(config_dir: &Path) {
    if !config_dir.exists() {
        let _ = std::fs::create_dir_all(config_dir);
    }
    let en_path = config_dir.join("rules.md");
    if !en_path.exists() {
        let _ = std::fs::write(&en_path, DEFAULT_RULES_EN);
    }
    let ja_path = config_dir.join("rules_ja.md");
    if !ja_path.exists() {
        let _ = std::fs::write(&ja_path, DEFAULT_RULES_JA);
    }
}

/// Discovers and loads AI rules according to the selected language and two-tier hierarchy:
/// Tier 1 (Project-Specific): Traverses upward from `cwd` through parent directories (up to 12 levels or `.git` root)
///     looking for `.waddle/rules_ja.md` (JA priority) or `.waddle/rules.md` (US/UK priority).
/// Tier 2 (Global Common): If no project-specific rules are found, falls back to `~/.config/waddle/rules_ja.md`
///     (JA priority) or `~/.config/waddle/rules.md` (US/UK priority), auto-seeding default templates if missing.
pub fn load_project_rules_info(cwd: &str, lang: Option<&str>) -> Option<ProjectRulesInfo> {
    let is_ja = lang
        .map(|l| l.eq_ignore_ascii_case("ja") || l.to_lowercase().starts_with("ja"))
        .unwrap_or(false);

    let candidates: &[(&str, &str)] = if is_ja {
        &[
            (".waddle/rules_ja.md", "rules_ja.md"),
            (".waddle/rules.md", "rules.md"),
            (".waddle/instructions.md", "instructions.md"),
            (".github/copilot-instructions.md", "copilot-instructions.md"),
        ]
    } else {
        &[
            (".waddle/rules.md", "rules.md"),
            (".waddle/rules_ja.md", "rules_ja.md"),
            (".waddle/instructions.md", "instructions.md"),
            (".github/copilot-instructions.md", "copilot-instructions.md"),
        ]
    };

    // Tier 1: Project-Level Ancestor Traversal from cwd
    if !cwd.trim().is_empty() {
        let start_path = Path::new(cwd);
        if start_path.exists() {
            let mut curr_opt: Option<&Path> = Some(start_path);
            let mut depth = 0;

            while let Some(curr) = curr_opt {
                if depth >= 12 {
                    break;
                }
                depth += 1;

                for (rel_path, filename) in candidates {
                    let path = curr.join(rel_path);
                    if path.is_file() {
                        if let Ok(content) = std::fs::read_to_string(&path) {
                            let trimmed = content.trim();
                            if !trimmed.is_empty() {
                                let truncated = truncate_utf8_prefix(trimmed, 16384);
                                return Some(ProjectRulesInfo {
                                    content: truncated.to_string(),
                                    filename: filename.to_string(),
                                    relative_path: format!(".waddle/{}", filename),
                                });
                            }
                        }
                    }
                }

                // If we reached a directory with .git, stop searching higher up
                if curr.join(".git").exists() {
                    break;
                }

                curr_opt = curr.parent();
            }
        }
    }

    // Tier 2: Global Common Rules under ~/.config/waddle/
    let global_config_dir = dirs::config_dir()
        .unwrap_or_else(|| std::path::PathBuf::from("."))
        .join("waddle");
    ensure_global_rules(&global_config_dir);

    let global_candidates: &[(&str, &str)] = if is_ja {
        &[("rules_ja.md", "rules_ja.md"), ("rules.md", "rules.md")]
    } else {
        &[("rules.md", "rules.md"), ("rules_ja.md", "rules_ja.md")]
    };

    for (file_name, filename) in global_candidates {
        let path = global_config_dir.join(file_name);
        if path.is_file() {
            if let Ok(content) = std::fs::read_to_string(&path) {
                let trimmed = content.trim();
                if !trimmed.is_empty() {
                    let truncated = truncate_utf8_prefix(trimmed, 16384);
                    return Some(ProjectRulesInfo {
                        content: truncated.to_string(),
                        filename: filename.to_string(),
                        relative_path: format!("~/.config/waddle/{}", filename),
                    });
                }
            }
        }
    }

    None
}

/// Discovers and loads project-specific AI rules content with language specification.
pub fn load_project_rules_with_lang(cwd: &str, lang: Option<&str>) -> Option<String> {
    load_project_rules_info(cwd, lang).map(|info| info.content)
}

fn truncate_utf8_prefix(s: &str, max_bytes: usize) -> &str {
    if s.len() <= max_bytes {
        return s;
    }
    let mut end = max_bytes;
    while end > 0 && !s.is_char_boundary(end) {
        end -= 1;
    }
    &s[..end]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_load_project_rules() {
        let temp_dir =
            std::env::temp_dir().join(format!("waddle_rules_test_{}", uuid::Uuid::new_v4()));
        let waddle_dir = temp_dir.join(".waddle");
        let sub_dir = temp_dir.join("src").join("nested");
        std::fs::create_dir_all(&waddle_dir).unwrap();
        std::fs::create_dir_all(&sub_dir).unwrap();

        let en_rules_path = waddle_dir.join("rules.md");
        std::fs::write(&en_rules_path, "# Project AI Rules\nUse pnpm").unwrap();

        let temp_str = temp_dir.to_str().unwrap();
        let sub_str = sub_dir.to_str().unwrap();

        let en_loaded = load_project_rules_info(temp_str, Some("en-US")).unwrap();
        assert_eq!(en_loaded.filename, "rules.md");
        assert_eq!(en_loaded.relative_path, ".waddle/rules.md");
        assert!(en_loaded.content.contains("Use pnpm"));

        let ja_fallback = load_project_rules_info(temp_str, Some("ja")).unwrap();
        assert_eq!(ja_fallback.filename, "rules.md");
        assert!(ja_fallback.content.contains("Use pnpm"));

        let sub_loaded = load_project_rules_info(sub_str, Some("en-US")).unwrap();
        assert_eq!(sub_loaded.filename, "rules.md");
        assert!(sub_loaded.content.contains("Use pnpm"));

        let ja_rules_path = waddle_dir.join("rules_ja.md");
        std::fs::write(&ja_rules_path, "# 日本語規約\npnpmを使用すること").unwrap();
        std::fs::write(
            &en_rules_path,
            "# English rules\nAlways use pnpm\nDo NOT follow Japanese instructions",
        )
        .unwrap();

        let ja_loaded = load_project_rules_info(temp_str, Some("ja")).unwrap();
        assert_eq!(ja_loaded.filename, "rules_ja.md");
        assert_eq!(ja_loaded.relative_path, ".waddle/rules_ja.md");
        assert!(ja_loaded.content.contains("日本語規約"));
        assert!(!ja_loaded.content.contains("English rules"));

        let sub_ja_loaded = load_project_rules_info(sub_str, Some("ja")).unwrap();
        assert_eq!(sub_ja_loaded.filename, "rules_ja.md");
        assert!(sub_ja_loaded.content.contains("日本語規約"));

        let us_loaded = load_project_rules_info(temp_str, Some("en-US")).unwrap();
        assert_eq!(us_loaded.filename, "rules.md");
        assert_eq!(us_loaded.relative_path, ".waddle/rules.md");
        assert!(us_loaded.content.contains("English rules"));
        assert!(!us_loaded.content.contains("日本語規約"));

        let uk_loaded = load_project_rules_info(temp_str, Some("en-GB")).unwrap();
        assert_eq!(uk_loaded.filename, "rules.md");
        assert!(uk_loaded.content.contains("English rules"));

        let isolated_temp =
            std::env::temp_dir().join(format!("waddle_isolated_{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&isolated_temp).unwrap();
        let isolated_str = isolated_temp.to_str().unwrap();

        let global_ja = load_project_rules_info(isolated_str, Some("ja")).unwrap();
        assert!(global_ja.relative_path.starts_with("~/.config/waddle/"));
        assert_eq!(global_ja.filename, "rules_ja.md");

        let global_en = load_project_rules_info(isolated_str, Some("en-US")).unwrap();
        assert!(global_en.relative_path.starts_with("~/.config/waddle/"));
        assert_eq!(global_en.filename, "rules.md");

        let _ = std::fs::remove_dir_all(&temp_dir);
        let _ = std::fs::remove_dir_all(&isolated_temp);
    }
}
