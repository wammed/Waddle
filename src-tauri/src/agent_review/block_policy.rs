//! Phase 6 Step 6.5: Structured `D-B4` AgentBlock Classification & Build/Test Artifact Boundary.
//!
//! Enforces `D-B4` and `D-C11`:
//! - In Agent v1, any modification/creation/deletion of user-managed files (source/config/docs)
//!   as well as interactive/TTY-blocking commands and catastrophic destructive operations are
//!   `AgentBlock` (never approvable in Step 6.1).
//! - Approved Build/Test commands (`cargo build`, `cargo test`, `npm test`, `npm run build`,
//!   `make`, `pytest`, `go test`, etc.) are allowed under `AgentReview` solely for inevitable build
//!   artifacts and caches (`target/`, `node_modules/`, `dist/`, `.pytest_cache/`, etc.) and must
//!   disclose their artifact destinations at approval time without ever permitting writes into
//!   user-managed files.
//! - Every `AgentBlock` evaluation returns a structured `AgentBlockClassification` identifying the
//!   category, rule identifier, policy reference, and whether it is permanently blocked vs v1-gated.

use serde::{Deserialize, Serialize};
use std::path::Path;

/// Top-level `D-B4` / `D-P0-08` reason category for an `AgentBlock` decision.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum AgentBlockCategory {
    /// Irrevocable mass destruction, disk formatting, fork bombs, or destructive VCS resets
    /// (`rm -rf` class, `mkfs`, `wipefs`, `dd` to devices, `git reset --hard`, `git checkout .`).
    /// Permanently blocked regardless of future `D-B4` file-edit lifting.
    PermanentDestructive,
    /// `D-B4` v1 prohibition on creating, modifying, or deleting user-managed files
    /// (redirections, `tee`, `rm`, `mv`, `cp`, `sed -i`, `cargo fmt`, `prettier -w`, etc.).
    FileModification,
    /// Interactive editors, pagers, shells, multiplexers, REPLs, or TTY-blocking commands
    /// (`vim`, `less`, `top`, `ssh`, `sudo -i`, `tmux`, bare `python`/`node` REPL, etc.).
    InteractiveOrTtyBlocking,
    /// Shell substitution, subshells, heredocs, piped remote/script execution, or control/length
    /// violations (`$(...)`, `` `...` ``, `<(...)`, `curl | sh`, `\n`, `\t`, NUL).
    ShellInjectionOrControlSyntax,
    /// `D-P0-08` virtual filesystem (`/proc`, `/sys`, `/dev`), device node, or credential store
    /// boundary violation (`.ssh`, `.aws`, `.gnupg`, `.env`, `/etc/shadow`, symlink/CWD escapes).
    SensitiveOrVirtualFsBoundary,
    /// Attempt to abuse Build/Test artifact exceptions to write into user-managed source/config/doc
    /// directories or files (`--target-dir src`, `--outDir src`, `-o src/main.rs`, `DESTDIR=docs`).
    BuildArtifactEscapeOrUserWrite,
}

impl AgentBlockCategory {
    /// Human-readable label for UI / audit logs in the requested locale.
    pub const fn label_for_locale(self, locale: crate::messages::Locale) -> &'static str {
        match (self, locale) {
            (Self::PermanentDestructive, crate::messages::Locale::En) => {
                "Permanently blocked (destructive / irreversible operation)"
            }
            (Self::PermanentDestructive, crate::messages::Locale::Ja) => {
                "恒久禁止（大規模破壊・不可逆操作）"
            }
            (Self::FileModification, crate::messages::Locale::En) => {
                "Blocked in v1 (user-managed file modification, creation, or deletion / D-B4)"
            }
            (Self::FileModification, crate::messages::Locale::Ja) => {
                "v1 禁止（ユーザー管理ファイルの変更・作成・削除 / D-B4）"
            }
            (Self::InteractiveOrTtyBlocking, crate::messages::Locale::En) => {
                "Blocked in v1 (interactive / TTY-blocking command)"
            }
            (Self::InteractiveOrTtyBlocking, crate::messages::Locale::Ja) => {
                "v1 禁止（対話型・TTY 占有コマンド）"
            }
            (Self::ShellInjectionOrControlSyntax, crate::messages::Locale::En) => {
                "Blocked (command substitution, redirect, control char, or piped execution)"
            }
            (Self::ShellInjectionOrControlSyntax, crate::messages::Locale::Ja) => {
                "禁止（コマンド置換・リダイレクト・制御文字・パイプ経由実行）"
            }
            (Self::SensitiveOrVirtualFsBoundary, crate::messages::Locale::En) => {
                "Boundary blocked (virtual FS, device, or credential target / D-P0-08)"
            }
            (Self::SensitiveOrVirtualFsBoundary, crate::messages::Locale::Ja) => {
                "境界禁止（仮想 FS・デバイス・機密資格情報対象 / D-P0-08）"
            }
            (Self::BuildArtifactEscapeOrUserWrite, crate::messages::Locale::En) => {
                "D-B4 exception violation (Build/Test output points to a user-managed file or directory)"
            }
            (Self::BuildArtifactEscapeOrUserWrite, crate::messages::Locale::Ja) => {
                "D-B4 例外逸脱（Build/Test 出力先がユーザー管理ファイル・ディレクトリを指しています）"
            }
        }
    }

    /// Human-readable Japanese label for UI / audit logs.
    pub const fn label_ja(self) -> &'static str {
        self.label_for_locale(crate::messages::Locale::Ja)
    }

    /// Returns true if this category represents a permanent safety block rather than a v1-only
    /// file-modification / interactive restriction.
    pub const fn is_permanent_block(self) -> bool {
        !matches!(
            self,
            Self::FileModification | Self::InteractiveOrTtyBlocking
        )
    }
}

/// Structured rationale attached to every `AgentPolicyAction::AgentBlock` evaluation.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AgentBlockClassification {
    pub category: AgentBlockCategory,
    pub rule_id: String,
    pub policy_ref: String,
    pub permanent: bool,
    pub summary: String,
}

impl AgentBlockClassification {
    pub fn new(
        category: AgentBlockCategory,
        rule_id: impl Into<String>,
        policy_ref: impl Into<String>,
        summary: impl Into<String>,
    ) -> Self {
        Self {
            category,
            rule_id: rule_id.into(),
            policy_ref: policy_ref.into(),
            permanent: category.is_permanent_block(),
            summary: summary.into(),
        }
    }
}

/// Maps any legacy/normalized block pattern and reason into a structured `AgentBlockClassification`.
pub fn classify_block_pattern(pattern: &str, reason: &str) -> AgentBlockClassification {
    let lower_pat = pattern.to_ascii_lowercase();
    let lower_reason = reason.to_ascii_lowercase();

    // 1. D-B4 Build/Test artifact escape
    if lower_pat == "build_artifact_escape_user_file" {
        return AgentBlockClassification::new(
            AgentBlockCategory::BuildArtifactEscapeOrUserWrite,
            "build_artifact_escape_user_file",
            "D-B4",
            reason,
        );
    }

    // 2. Permanent catastrophic / irrevocable destruction
    if matches!(
        lower_pat.as_str(),
        "fork_bomb"
            | "wipefs"
            | "fdisk"
            | "gdisk"
            | "parted"
            | "mkfs"
            | "mkswap"
            | "cryptsetup"
            | "dd if="
            | "dd of=/dev/"
            | "shutil.rmtree('/')"
            | "git clean -fdx"
            | "git_destructive"
    ) || lower_pat.starts_with("rm -rf ")
        || lower_pat.starts_with("> /dev/")
        || lower_pat.starts_with(">> /dev/")
        || lower_pat.starts_with(">/dev/")
        || lower_pat.starts_with("> /etc/")
        || lower_pat.starts_with(">> /etc/")
        || lower_pat.starts_with(">/etc/")
        || lower_pat.starts_with("> /boot/")
        || lower_pat.starts_with(">> /boot/")
        || lower_pat.starts_with(">/boot/")
        || lower_pat.starts_with("> /sys/")
        || lower_pat.starts_with(">> /sys/")
        || lower_pat.starts_with(">/sys/")
        || lower_pat.starts_with("> /proc/")
        || lower_pat.starts_with(">> /proc/")
        || lower_pat.starts_with(">/proc/")
        || lower_pat == "recursive_mass_delete"
        || lower_pat == "git_permanent_destructive"
        || lower_reason.contains("permanently blocked")
        || lower_reason.contains("irrevocable destructive")
    {
        return AgentBlockClassification::new(
            AgentBlockCategory::PermanentDestructive,
            if lower_pat.is_empty() {
                "permanent_destructive".to_string()
            } else {
                pattern.to_string()
            },
            "D-B4",
            reason,
        );
    }

    // 3. D-P0-08 sensitive / virtual FS boundaries
    if matches!(
        lower_pat.as_str(),
        "virtual_fs_target" | "sensitive_credential_target" | "device_file_target"
    ) {
        return AgentBlockClassification::new(
            AgentBlockCategory::SensitiveOrVirtualFsBoundary,
            pattern,
            "D-P0-08",
            reason,
        );
    }

    // 4. Interactive / TTY blocking
    if matches!(
        lower_pat.as_str(),
        "interactive_command" | "interactive_sudo" | "interactive_repl"
    ) {
        return AgentBlockClassification::new(
            AgentBlockCategory::InteractiveOrTtyBlocking,
            pattern,
            "D-B4",
            reason,
        );
    }

    // 5. File modification under D-B4 (v1)
    if matches!(
        lower_pat.as_str(),
        "file_redirection"
            | "file_mutation"
            | "sed_in_place"
            | "in_place_edit"
            | "find_mutating_flag"
            | "git_working_tree_mutation"
            | "formatter_or_autofix_in_place"
            | "file_output_flag"
    ) {
        return AgentBlockClassification::new(
            AgentBlockCategory::FileModification,
            pattern,
            "D-B4",
            reason,
        );
    }

    // 6. Shell injection / substitution / pipe / control syntax
    if matches!(
        lower_pat.as_str(),
        "command_substitution"
            | "backtick_substitution"
            | "process_substitution"
            | "subshell_or_fish_cmdsub"
            | "heredoc"
            | "piped_remote_exec"
            | "piped_interpreter_exec"
            | "control_char"
            | "max_length"
    ) {
        return AgentBlockClassification::new(
            AgentBlockCategory::ShellInjectionOrControlSyntax,
            pattern,
            "D-C11/D-P0-06",
            reason,
        );
    }

    AgentBlockClassification::new(
        AgentBlockCategory::PermanentDestructive,
        if pattern.is_empty() {
            "agent_block"
        } else {
            pattern
        },
        "D-B4",
        reason,
    )
}

/// Inspectable artifact-output summary for approved Build/Test commands (`D-B4` exception).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BuildTestArtifactInspection {
    pub is_build_or_test_command: bool,
    pub tool_label: String,
    pub expected_artifact_destinations: Vec<String>,
    /// Populated when a build/test invocation violates D-B4 by targeting user-managed files/dirs.
    pub block_violation: Option<AgentBlockClassification>,
}

const KNOWN_ARTIFACT_PREFIXES: &[&str] = &[
    "target",
    ".cargo",
    "node_modules",
    "dist",
    "build",
    "out",
    ".next",
    ".nuxt",
    ".vite",
    ".svelte-kit",
    ".turbo",
    ".pytest_cache",
    "__pycache__",
    ".mypy_cache",
    ".ruff_cache",
    "coverage",
    "htmlcov",
    ".cache",
    "tmp",
];

const PROTECTED_USER_PATH_PREFIXES: &[&str] = &[
    "src",
    "src-tauri",
    "app",
    "lib",
    "pkg",
    "cmd",
    "internal",
    "include",
    "docs",
    "doc",
    "tests",
    "test",
    "spec",
    "scripts",
    "config",
    ".git",
    ".github",
    ".vscode",
    ".idea",
];

const PROTECTED_USER_FILES: &[&str] = &[
    "cargo.toml",
    "cargo.lock",
    "package.json",
    "package-lock.json",
    "pnpm-lock.yaml",
    "yarn.lock",
    "tsconfig.json",
    "pyproject.toml",
    "requirements.txt",
    "go.mod",
    "go.sum",
    "makefile",
    "readme.md",
    "license",
];

/// Returns true when a flag target path is safe to use as an inevitable build/test artifact output
/// location rather than pointing into user-managed source/config/doc paths or outside the workspace.
pub fn is_safe_build_artifact_target(raw_target: &str) -> bool {
    let trimmed = raw_target.trim().trim_matches(|c| c == '\'' || c == '"');
    if trimmed.is_empty() {
        return false;
    }

    // Never allow parent escapes or home/root/etc system writes as build output targets
    if trimmed.contains("..")
        || trimmed.starts_with("~/")
        || trimmed.starts_with("$HOME")
        || trimmed.starts_with("${HOME}")
    {
        return false;
    }

    // Allow `/tmp/...` scratch output explicitly, reject other absolute paths (`/etc`, `/usr`, etc.)
    if trimmed.starts_with('/') {
        return trimmed == "/tmp" || trimmed.starts_with("/tmp/");
    }

    let cleaned = trimmed.trim_start_matches("./");
    let first_seg = cleaned.split('/').next().unwrap_or("").to_ascii_lowercase();
    if first_seg.is_empty() || first_seg == "." {
        return false;
    }

    if PROTECTED_USER_PATH_PREFIXES.contains(&first_seg.as_str()) {
        return false;
    }
    if PROTECTED_USER_FILES.contains(&cleaned.to_ascii_lowercase().as_str()) {
        return false;
    }

    // Require an explicitly recognized artifact/cache directory root
    if KNOWN_ARTIFACT_PREFIXES.contains(&first_seg.as_str()) {
        return true;
    }

    // Any unknown file with source/config/doc extensions is rejected as user-managed
    if let Some(ext) = Path::new(cleaned).extension().and_then(|e| e.to_str()) {
        let lower_ext = ext.to_ascii_lowercase();
        if matches!(
            lower_ext.as_str(),
            "rs" | "ts"
                | "tsx"
                | "js"
                | "jsx"
                | "py"
                | "go"
                | "c"
                | "cpp"
                | "h"
                | "hpp"
                | "java"
                | "rb"
                | "sh"
                | "toml"
                | "json"
                | "yaml"
                | "yml"
                | "md"
                | "txt"
                | "lock"
                | "html"
                | "css"
                | "sql"
        ) {
            return false;
        }
    }

    // Reject single-segment unknown filenames at root; only allow explicit build cache paths
    false
}

/// Inspects a command segment's executable base + arguments for Build/Test artifact exception
/// compliance using the requested display locale.
pub fn inspect_build_or_test_command_for_locale(
    exec_base: &str,
    args: &[String],
    locale: crate::messages::Locale,
) -> BuildTestArtifactInspection {
    let mut insp = inspect_build_or_test_command(exec_base, args);
    if !insp.expected_artifact_destinations.is_empty() {
        insp.expected_artifact_destinations = insp
            .expected_artifact_destinations
            .into_iter()
            .map(|entry| localize_artifact_destination(&entry, locale).to_string())
            .collect();
    }
    insp
}

fn localize_artifact_destination(entry: &str, locale: crate::messages::Locale) -> &str {
    match (entry, locale) {
        ("target/ (ビルド成果物・コンパイルキャッシュ)", crate::messages::Locale::En) => {
            "target/ (build artifacts and compile cache)"
        }
        (
            "node_modules/.cache/・dist/・build/ (依存キャッシュ・バンドル出力)",
            crate::messages::Locale::En,
        ) => "node_modules/.cache/, dist/, build/ (dependency cache and bundle outputs)",
        ("build/・out/ (ビルドオブジェクト・中間成果物)", crate::messages::Locale::En) => {
            "build/, out/ (build objects and intermediate artifacts)"
        }
        (".pytest_cache/・__pycache__/ (テストキャッシュ)", crate::messages::Locale::En) => {
            ".pytest_cache/, __pycache__/ (test cache)"
        }
        ("Go ビルドキャッシュ / 指定テスト・一時バイナリ", crate::messages::Locale::En) => {
            "Go build cache / specified test or temp binary"
        }
        ("dist/・.cache/・coverage/ (コンパイル・テスト成果物)", crate::messages::Locale::En) => {
            "dist/, .cache/, coverage/ (compile and test artifacts)"
        }
        _ => entry,
    }
}

/// Inspects a command segment's executable base + arguments for Build/Test artifact exception compliance.
pub fn inspect_build_or_test_command(
    exec_base: &str,
    args: &[String],
) -> BuildTestArtifactInspection {
    let first_sub = args
        .iter()
        .find(|a| !a.starts_with('-'))
        .map(|s| s.to_ascii_lowercase())
        .unwrap_or_default();

    // Handle toolchains & formatters/autofixers that mutate user-managed source files in place
    if exec_base == "cargo" {
        if first_sub == "fmt" {
            let has_check = args
                .iter()
                .any(|a| a == "--check" || a == "--emit=stdout" || a == "--help" || a == "-h");
            if !has_check {
                return BuildTestArtifactInspection {
                    is_build_or_test_command: false,
                    tool_label: "cargo fmt".to_string(),
                    expected_artifact_destinations: Vec::new(),
                    block_violation: Some(AgentBlockClassification::new(
                        AgentBlockCategory::FileModification,
                        "formatter_or_autofix_in_place",
                        "D-B4",
                        "Source formatting via 'cargo fmt' modifies user-managed files in place (use '--check' instead; D-B4 forbids file writes in v1)",
                    )),
                };
            }
        }
        if first_sub == "fix" || (first_sub == "clippy" && args.iter().any(|a| a == "--fix")) {
            return BuildTestArtifactInspection {
                is_build_or_test_command: false,
                tool_label: format!("cargo {first_sub}"),
                expected_artifact_destinations: Vec::new(),
                block_violation: Some(AgentBlockClassification::new(
                    AgentBlockCategory::FileModification,
                    "formatter_or_autofix_in_place",
                    "D-B4",
                    format!(
                        "Automatic code rewriting via 'cargo {first_sub}' modifies user-managed source files (forbidden in v1 under D-B4)"
                    ),
                )),
            };
        }
    }

    if exec_base == "rustfmt"
        && !args
            .iter()
            .any(|a| a == "--check" || a == "--emit" || a.starts_with("--emit=stdout"))
    {
        return BuildTestArtifactInspection {
            is_build_or_test_command: false,
            tool_label: "rustfmt".to_string(),
            expected_artifact_destinations: Vec::new(),
            block_violation: Some(AgentBlockClassification::new(
                AgentBlockCategory::FileModification,
                "formatter_or_autofix_in_place",
                "D-B4",
                "In-place source formatting via 'rustfmt' modifies user-managed files (use '--check' instead; D-B4)",
            )),
        };
    }

    if exec_base == "prettier" && args.iter().any(|a| a == "-w" || a == "--write") {
        return BuildTestArtifactInspection {
            is_build_or_test_command: false,
            tool_label: "prettier --write".to_string(),
            expected_artifact_destinations: Vec::new(),
            block_violation: Some(AgentBlockClassification::new(
                AgentBlockCategory::FileModification,
                "formatter_or_autofix_in_place",
                "D-B4",
                "In-place source formatting via 'prettier --write' modifies user-managed files (D-B4)",
            )),
        };
    }

    if exec_base == "eslint" && args.iter().any(|a| a == "--fix") {
        return BuildTestArtifactInspection {
            is_build_or_test_command: false,
            tool_label: "eslint --fix".to_string(),
            expected_artifact_destinations: Vec::new(),
            block_violation: Some(AgentBlockClassification::new(
                AgentBlockCategory::FileModification,
                "formatter_or_autofix_in_place",
                "D-B4",
                "In-place code mutation via 'eslint --fix' modifies user-managed files (D-B4)",
            )),
        };
    }

    if exec_base == "ruff"
        && ((first_sub == "format" && !args.iter().any(|a| a == "--check" || a == "--diff"))
            || (first_sub == "check" && args.iter().any(|a| a == "--fix")))
    {
        return BuildTestArtifactInspection {
            is_build_or_test_command: false,
            tool_label: format!("ruff {first_sub}"),
            expected_artifact_destinations: Vec::new(),
            block_violation: Some(AgentBlockClassification::new(
                AgentBlockCategory::FileModification,
                "formatter_or_autofix_in_place",
                "D-B4",
                format!(
                    "In-place source modification via 'ruff {first_sub}' is forbidden in v1 (D-B4)"
                ),
            )),
        };
    }

    if exec_base == "gofmt" && args.iter().any(|a| a == "-w") {
        return BuildTestArtifactInspection {
            is_build_or_test_command: false,
            tool_label: "gofmt -w".to_string(),
            expected_artifact_destinations: Vec::new(),
            block_violation: Some(AgentBlockClassification::new(
                AgentBlockCategory::FileModification,
                "formatter_or_autofix_in_place",
                "D-B4",
                "In-place source formatting via 'gofmt -w' modifies user-managed files (D-B4)",
            )),
        };
    }

    // Check output-directory / artifact-output flags specifically on build/test/compiler tools
    let is_build_or_test_tool = matches!(
        exec_base,
        "cargo"
            | "npm"
            | "pnpm"
            | "yarn"
            | "bun"
            | "make"
            | "cmake"
            | "ninja"
            | "pytest"
            | "go"
            | "tsc"
            | "vitest"
            | "jest"
            | "rustc"
            | "gcc"
            | "g++"
            | "clang"
    );
    let artifact_output_flags = [
        "--target-dir",
        "--artifact-dir",
        "--out-dir",
        "--outdir",
        "--dist-dir",
        "--build-dir",
        "-o",
        "--output",
    ];
    if is_build_or_test_tool {
        for (idx, arg) in args.iter().enumerate() {
            let lower_arg = arg.to_ascii_lowercase();
            if let Some((flag, val)) = arg.split_once('=') {
                let lower_flag = flag.to_ascii_lowercase();
                if (artifact_output_flags.contains(&lower_flag.as_str())
                    || (exec_base == "make" && lower_flag == "destdir"))
                    && !is_safe_build_artifact_target(val)
                {
                    return BuildTestArtifactInspection {
                        is_build_or_test_command: true,
                        tool_label: exec_base.to_string(),
                        expected_artifact_destinations: Vec::new(),
                        block_violation: Some(AgentBlockClassification::new(
                            AgentBlockCategory::BuildArtifactEscapeOrUserWrite,
                            "build_artifact_escape_user_file",
                            "D-B4",
                            format!(
                                "Build/Test output flag '{}={}' targets user-managed or untrusted path '{}' outside recognized artifact/cache dirs (D-B4)",
                                flag, val, val
                            ),
                        )),
                    };
                }
            } else if artifact_output_flags.contains(&lower_arg.as_str()) {
                if let Some(next_val) = args.get(idx + 1) {
                    if !is_safe_build_artifact_target(next_val) {
                        return BuildTestArtifactInspection {
                            is_build_or_test_command: true,
                            tool_label: exec_base.to_string(),
                            expected_artifact_destinations: Vec::new(),
                            block_violation: Some(AgentBlockClassification::new(
                                AgentBlockCategory::BuildArtifactEscapeOrUserWrite,
                                "build_artifact_escape_user_file",
                                "D-B4",
                                format!(
                                    "Build/Test output flag '{} {}' targets user-managed or untrusted path '{}' outside recognized artifact/cache dirs (D-B4)",
                                    arg, next_val, next_val
                                ),
                            )),
                        };
                    }
                }
            }
        }
    }

    // Identify expected artifact/cache destinations for approved Build/Test display
    let mut expected_artifact_destinations = Vec::new();
    let mut is_build_or_test = false;
    match exec_base {
        "cargo"
            if matches!(
                first_sub.as_str(),
                "build" | "test" | "check" | "clippy" | "bench" | "doc"
            ) =>
        {
            is_build_or_test = true;
            expected_artifact_destinations
                .push("target/ (ビルド成果物・コンパイルキャッシュ)".to_string());
        }
        "npm" | "pnpm" | "yarn" | "bun"
            if matches!(first_sub.as_str(), "test" | "build" | "run") =>
        {
            is_build_or_test = true;
            expected_artifact_destinations.push(
                "node_modules/.cache/・dist/・build/ (依存キャッシュ・バンドル出力)".to_string(),
            );
        }
        "make" | "cmake" | "ninja" => {
            is_build_or_test = true;
            expected_artifact_destinations
                .push("build/・out/ (ビルドオブジェクト・中間成果物)".to_string());
        }
        "pytest" => {
            is_build_or_test = true;
            expected_artifact_destinations
                .push(".pytest_cache/・__pycache__/ (テストキャッシュ)".to_string());
        }
        "go" if matches!(first_sub.as_str(), "test" | "build" | "vet") => {
            is_build_or_test = true;
            expected_artifact_destinations
                .push("Go ビルドキャッシュ / 指定テスト・一時バイナリ".to_string());
        }
        "tsc" | "vitest" | "jest" => {
            is_build_or_test = true;
            expected_artifact_destinations
                .push("dist/・.cache/・coverage/ (コンパイル・テスト成果物)".to_string());
        }
        _ => {}
    }

    BuildTestArtifactInspection {
        is_build_or_test_command: is_build_or_test,
        tool_label: if first_sub.is_empty() {
            exec_base.to_string()
        } else {
            format!("{exec_base} {first_sub}")
        },
        expected_artifact_destinations,
        block_violation: None,
    }
}
