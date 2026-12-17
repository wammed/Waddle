//! Phase 6 Step 6.3: Git External-Program Isolation Profile & `.git/config` Verifier.
//!
//! Enforces §8.2 / Step 6.3:
//! - Git read-only subcommands (`status`, `log`, `diff`, `show`, `branch`, `rev-parse`) can
//!   spawn external programs via system/global gitconfig, environment variables (`GIT_PAGER`,
//!   `GIT_EXTERNAL_DIFF`, etc.), or repository-local `.git/config` + `.gitattributes` triggers
//!   (`core.pager`, `pager.*`, `core.fsmonitor`, `diff.external`, `diff.*.textconv`,
//!   `filter.*.clean`/`.smudge`/`.process`, `include.*`, `gpg.program`, etc.).
//! - Because arbitrary `<driver>` names (`diff.<driver>.textconv`, `filter.<driver>.clean`)
//!   cannot be enumerated statically by environment variables alone, `AgentSafe` requires:
//!   1. The deterministic `AGENT_GIT_ISOLATION_ENV` profile for Phase 7 PTY execution, AND
//!   2. When a workspace is anchored on disk, `openat` + `O_NOFOLLOW` verification that
//!      `<workspace>/.git` is a real directory inside the workspace and `<workspace>/.git/config`
//!      is a real regular file free of external-execution / include directives (pinned via
//!      `VerifiedPathRecord` for TOCTOU re-validation).

use std::ffi::{CString, OsStr};
use std::io::Read;
use std::path::Path;

#[cfg(unix)]
use std::os::unix::ffi::OsStrExt;
#[cfg(unix)]
use std::os::unix::io::{AsRawFd, FromRawFd, OwnedFd};

use crate::agent_review::normalization::{EntityIdentity, VerifiedPathRecord, WorkspaceAnchor};

/// Canonical environment overrides applied to the Phase 7 dedicated Agent PTY when executing
/// isolated read-only Git operations (disables system/global gitconfig, pagers, fsmonitor,
/// interactive prompts, SSH/askpass helpers, and signature verification).
pub const AGENT_GIT_ISOLATION_ENV: &[(&str, &str)] = &[
    ("GIT_CONFIG_NOSYSTEM", "1"),
    ("GIT_CONFIG_GLOBAL", "/dev/null"),
    ("GIT_PAGER", "cat"),
    ("PAGER", "cat"),
    ("GIT_EDITOR", "/bin/false"),
    ("GIT_SEQUENCE_EDITOR", "/bin/false"),
    ("GIT_TERMINAL_PROMPT", "0"),
    ("GIT_ASKPASS", "/bin/false"),
    ("SSH_ASKPASS", "/bin/false"),
    ("GIT_SSH_COMMAND", "/bin/false"),
    ("GIT_CONFIG_COUNT", "10"),
    ("GIT_CONFIG_KEY_0", "core.pager"),
    ("GIT_CONFIG_VALUE_0", "cat"),
    ("GIT_CONFIG_KEY_1", "pager.status"),
    ("GIT_CONFIG_VALUE_1", "false"),
    ("GIT_CONFIG_KEY_2", "pager.log"),
    ("GIT_CONFIG_VALUE_2", "false"),
    ("GIT_CONFIG_KEY_3", "pager.diff"),
    ("GIT_CONFIG_VALUE_3", "false"),
    ("GIT_CONFIG_KEY_4", "pager.show"),
    ("GIT_CONFIG_VALUE_4", "false"),
    ("GIT_CONFIG_KEY_5", "pager.branch"),
    ("GIT_CONFIG_VALUE_5", "false"),
    ("GIT_CONFIG_KEY_6", "pager.rev-parse"),
    ("GIT_CONFIG_VALUE_6", "false"),
    ("GIT_CONFIG_KEY_7", "core.fsmonitor"),
    ("GIT_CONFIG_VALUE_7", "false"),
    ("GIT_CONFIG_KEY_8", "credential.helper"),
    ("GIT_CONFIG_VALUE_8", ""),
    ("GIT_CONFIG_KEY_9", "log.showSignature"),
    ("GIT_CONFIG_VALUE_9", "false"),
];

/// Builds the full Git isolation environment variable list, adding `GIT_CEILING_DIRECTORIES`
/// when `workspace_root` has a parent directory so `git` cannot climb outside the workspace.
pub fn build_isolated_git_env_for_workspace(workspace_root: Option<&Path>) -> Vec<(String, String)> {
    let mut env: Vec<(String, String)> = AGENT_GIT_ISOLATION_ENV
        .iter()
        .map(|(k, v)| ((*k).to_string(), (*v).to_string()))
        .collect();
    if let Some(ws) = workspace_root {
        if let Some(parent) = ws.parent() {
            if !parent.as_os_str().is_empty() {
                env.push((
                    "GIT_CEILING_DIRECTORIES".to_string(),
                    parent.to_string_lossy().to_string(),
                ));
            }
        }
    }
    env
}

/// Checks whether a normalized lower-cased `(section, subsection, key)` entry in `.git/config`
/// can trigger an external program or pull in unverified external configuration.
pub fn is_dangerous_git_config_key(section: &str, key: &str) -> Option<&'static str> {
    let sec = section.to_ascii_lowercase();
    let k = key.to_ascii_lowercase();

    match (sec.as_str(), k.as_str()) {
        ("core", "pager")
        | ("core", "fsmonitor")
        | ("core", "editor")
        | ("core", "sshcommand")
        | ("core", "askpass")
        | ("core", "hookspath")
        | ("core", "alternaterefscommand") => Some("core_external_exec"),
        ("sequence", "editor") => Some("sequence_editor"),
        ("pager", _) => Some("pager_subcommand"),
        ("diff", "external") | ("diff", "tool") | ("diff", "command") | ("diff", "textconv") => {
            Some("diff_external_exec")
        }
        ("difftool", _) => Some("difftool_exec"),
        ("filter", "clean") | ("filter", "smudge") | ("filter", "process") => {
            Some("filter_external_exec")
        }
        ("merge", "driver") | ("merge", "tool") => Some("merge_driver_exec"),
        ("mergetool", _) => Some("mergetool_exec"),
        ("remote", "vcs") | ("remote", "uploadpack") | ("remote", "receivepack") => {
            Some("remote_external_exec")
        }
        ("uploadpack", _) => Some("uploadpack_exec"),
        ("gpg", "program") => Some("gpg_program"),
        ("log", "showsignature") => Some("log_show_signature"),
        ("alias", _) => Some("git_alias"),
        ("include", _) | ("includeif", _) => Some("git_config_include"),
        ("gui", _) | ("browser", _) | ("web", "browser") => Some("browser_or_gui_exec"),
        _ => None,
    }
}

/// Parses `.git/config` text (read via an `O_NOFOLLOW`-opened FD) and returns an error reason if
/// any external-execution or config-include key is present.
pub fn inspect_git_config_text(content: &str) -> Result<(), String> {
    let mut current_section = String::new();

    for (line_no, raw_line) in content.lines().enumerate() {
        let trimmed = raw_line.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') || trimmed.starts_with(';') {
            continue;
        }
        if trimmed.starts_with('[') {
            let Some(close_idx) = trimmed.find(']') else {
                return Err(format!(
                    "Malformed .git/config section header at line {}",
                    line_no + 1
                ));
            };
            let header = trimmed[1..close_idx].trim();
            // Section header is `[section]` or `[section "subsection"]` or `[section.sub]`
            let section_name = header
                .split(|c: char| c.is_ascii_whitespace() || c == '"' || c == '.')
                .next()
                .unwrap_or("")
                .trim();
            if section_name.is_empty() {
                return Err(format!(
                    "Empty .git/config section name at line {}",
                    line_no + 1
                ));
            }
            current_section = section_name.to_ascii_lowercase();
            let rest = trimmed[close_idx + 1..].trim();
            if !rest.is_empty() && !rest.starts_with('#') && !rest.starts_with(';') {
                // Inline `key = value` on the same line as `[section]`
                if let Some((k, _)) = rest.split_once('=') {
                    let key_name = k.trim();
                    if let Some(kind) = is_dangerous_git_config_key(&current_section, key_name) {
                        return Err(format!(
                            "Git config '{}.{}' ({}) may invoke external programs and requires approval",
                            current_section, key_name, kind
                        ));
                    }
                }
            }
            continue;
        }

        if let Some((k, _)) = trimmed.split_once('=') {
            let key_name = k.trim();
            if let Some(kind) = is_dangerous_git_config_key(&current_section, key_name) {
                return Err(format!(
                    "Git config '{}.{}' ({}) may invoke external programs and requires approval",
                    current_section, key_name, kind
                ));
            }
        }
    }

    Ok(())
}

#[cfg(unix)]
fn open_dir_nofollow(path: &Path) -> std::io::Result<OwnedFd> {
    let c_path = CString::new(path.as_os_str().as_bytes())
        .map_err(|_| std::io::Error::new(std::io::ErrorKind::InvalidInput, "NUL in path"))?;
    let fd = unsafe {
        libc::open(
            c_path.as_ptr(),
            libc::O_RDONLY | libc::O_DIRECTORY | libc::O_NOFOLLOW | libc::O_CLOEXEC,
        )
    };
    if fd < 0 {
        return Err(std::io::Error::last_os_error());
    }
    Ok(unsafe { OwnedFd::from_raw_fd(fd) })
}

#[cfg(unix)]
fn openat_dir_nofollow(dir_fd: &OwnedFd, name: &OsStr) -> std::io::Result<OwnedFd> {
    let c_name = CString::new(name.as_bytes())
        .map_err(|_| std::io::Error::new(std::io::ErrorKind::InvalidInput, "NUL in component"))?;
    let fd = unsafe {
        libc::openat(
            dir_fd.as_raw_fd(),
            c_name.as_ptr(),
            libc::O_RDONLY | libc::O_DIRECTORY | libc::O_NOFOLLOW | libc::O_CLOEXEC,
        )
    };
    if fd < 0 {
        return Err(std::io::Error::last_os_error());
    }
    Ok(unsafe { OwnedFd::from_raw_fd(fd) })
}

#[cfg(unix)]
fn openat_reg_nofollow(dir_fd: &OwnedFd, name: &OsStr) -> std::io::Result<OwnedFd> {
    let c_name = CString::new(name.as_bytes())
        .map_err(|_| std::io::Error::new(std::io::ErrorKind::InvalidInput, "NUL in component"))?;
    let fd = unsafe {
        libc::openat(
            dir_fd.as_raw_fd(),
            c_name.as_ptr(),
            libc::O_RDONLY | libc::O_NOFOLLOW | libc::O_CLOEXEC,
        )
    };
    if fd < 0 {
        return Err(std::io::Error::last_os_error());
    }
    Ok(unsafe { OwnedFd::from_raw_fd(fd) })
}

#[cfg(unix)]
fn fstat_identity(fd: &OwnedFd) -> std::io::Result<EntityIdentity> {
    let mut stat_buf: libc::stat = unsafe { std::mem::zeroed() };
    let rc = unsafe { libc::fstat(fd.as_raw_fd(), &mut stat_buf) };
    if rc != 0 {
        return Err(std::io::Error::last_os_error());
    }
    Ok(EntityIdentity {
        dev: stat_buf.st_dev as u64,
        ino: stat_buf.st_ino as u64,
        size: stat_buf.st_size.max(0) as u64,
        mtime_sec: stat_buf.st_mtime as i64,
        mtime_nsec: stat_buf.st_mtime_nsec as i64,
        mode: stat_buf.st_mode as u32,
        uid: stat_buf.st_uid as u32,
    })
}

/// Verifies `.git` boundary and inspects `.git/config` via `openat` + `O_NOFOLLOW` for an
/// anchored workspace (`D-P0-08` + Step 6.3).
///
/// Returns a pinned `VerifiedPathRecord` for `.git/config` on success so TOCTOU re-evaluation
/// detects any subsequent `.git/config` tampering or symlink swap.
pub fn verify_git_repo_isolation(
    anchor: &WorkspaceAnchor,
) -> Result<VerifiedPathRecord, (String, &'static str)> {
    const MAX_GIT_CONFIG_BYTES: u64 = 256 * 1024;

    #[cfg(unix)]
    {
        anchor.verify_unchanged().map_err(|_| {
            (
                "Workspace anchor changed during Git repository verification (TOCTOU)".to_string(),
                "workspace_toctou_mismatch",
            )
        })?;

        let ws_fd = open_dir_nofollow(&anchor.canonical_path).map_err(|e| {
            (
                format!(
                    "Failed to open anchored workspace for Git verification: {}",
                    e
                ),
                "git_unverified_repo_boundary",
            )
        })?;
        let git_dir_fd = openat_dir_nofollow(&ws_fd, OsStr::new(".git")).map_err(|e| {
            (
                format!(
                    "Repository '.git' directory under '{}' is missing, symlinked, or a gitdir file ({}); requiring AgentReview to prevent parent/external config escape",
                    anchor.canonical_path.display(),
                    e
                ),
                "git_unverified_repo_boundary",
            )
        })?;
        let git_dir_id = fstat_identity(&git_dir_fd).map_err(|e| {
            (
                format!("Failed to fstat '.git' directory: {}", e),
                "git_unverified_repo_boundary",
            )
        })?;
        if (git_dir_id.mode & 0o002) != 0 && (git_dir_id.mode & 0o1000) == 0 {
            return Err((
                "Repository '.git' directory is world-writable without sticky bit".to_string(),
                "git_unverified_repo_boundary",
            ));
        }

        // Worktrees using `.git/commondir` read config from outside `.git`
        if openat_reg_nofollow(&git_dir_fd, OsStr::new("commondir")).is_ok() {
            return Err((
                "Git worktree with '.git/commondir' may reference external git config and requires approval"
                    .to_string(),
                "git_unverified_repo_boundary",
            ));
        }

        let cfg_fd = openat_reg_nofollow(&git_dir_fd, OsStr::new("config")).map_err(|e| {
            (
                format!(
                    "Cannot open '.git/config' safely with O_NOFOLLOW ({}); requiring approval",
                    e
                ),
                "git_unverified_config",
            )
        })?;
        let cfg_id = fstat_identity(&cfg_fd).map_err(|e| {
            (
                format!("Failed to fstat '.git/config': {}", e),
                "git_unverified_config",
            )
        })?;
        if (cfg_id.mode & libc::S_IFMT) != libc::S_IFREG {
            return Err((
                "'.git/config' is not a regular file".to_string(),
                "git_unverified_config",
            ));
        }
        if cfg_id.size > MAX_GIT_CONFIG_BYTES {
            return Err((
                "'.git/config' exceeds safe inspection size limit".to_string(),
                "git_unverified_config",
            ));
        }

        // Read strictly from the O_NOFOLLOW-opened FD (zero TOCTOU between check and read)
        let file = std::fs::File::from(cfg_fd);
        let mut buf = String::new();
        file.take(MAX_GIT_CONFIG_BYTES + 1)
            .read_to_string(&mut buf)
            .map_err(|e| {
                (
                    format!("Failed to read '.git/config' as UTF-8: {}", e),
                    "git_unverified_config",
                )
            })?;

        inspect_git_config_text(&buf).map_err(|reason| (reason, "git_external_exec_config"))?;

        Ok(VerifiedPathRecord {
            raw_arg: ".git/config".to_string(),
            resolved_path: anchor.canonical_path.join(".git/config"),
            exists: true,
            is_dir: false,
            identity: Some(cfg_id),
            deepest_existing_ancestor: Some((
                anchor.canonical_path.join(".git"),
                git_dir_id,
            )),
        })
    }

    #[cfg(not(unix))]
    {
        Ok(VerifiedPathRecord {
            raw_arg: ".git/config".to_string(),
            resolved_path: anchor.canonical_path.join(".git/config"),
            exists: true,
            is_dir: false,
            identity: None,
            deepest_existing_ancestor: None,
        })
    }
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use crate::agent_review::normalization::{
        AgentNormalizationContext, ExecutableResolutionConfig,
    };
    use crate::command_policy::{AgentPolicyAction, CommandPolicy};
    use std::os::unix::fs::PermissionsExt;

    fn make_dir_0755(path: &Path) {
        std::fs::create_dir_all(path).unwrap();
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o755)).unwrap();
    }

    fn init_clean_repo(repo: &Path) {
        make_dir_0755(repo);
        let out = std::process::Command::new("/usr/bin/git")
            .args(["init"])
            .current_dir(repo)
            .output()
            .unwrap();
        assert!(out.status.success());
        std::fs::set_permissions(repo.join(".git"), std::fs::Permissions::from_mode(0o755)).unwrap();
        let _ = std::process::Command::new("/usr/bin/git")
            .args(["config", "user.email", "test@example.com"])
            .current_dir(repo)
            .output()
            .unwrap();
        let _ = std::process::Command::new("/usr/bin/git")
            .args(["config", "user.name", "Test"])
            .current_dir(repo)
            .output()
            .unwrap();
        std::fs::write(repo.join("README.md"), "hello\n").unwrap();
        let _ = std::process::Command::new("/usr/bin/git")
            .args(["add", "README.md"])
            .current_dir(repo)
            .output()
            .unwrap();
        let _ = std::process::Command::new("/usr/bin/git")
            .args(["commit", "-m", "init"])
            .current_dir(repo)
            .output()
            .unwrap();
    }

    #[test]
    fn test_step6_3_git_config_inspection_blocks_external_triggers_and_allows_clean_repo() {
        if !Path::new("/usr/bin/git").is_file() {
            return;
        }
        let base = std::env::temp_dir().join(format!(
            "waddle_s63_git_{}",
            uuid::Uuid::new_v4().simple()
        ));
        let repo = base.join("repo");
        let outside = base.join("outside");
        make_dir_0755(&base);
        make_dir_0755(&outside);
        init_clean_repo(&repo);

        // 1. Clean repo passes AgentSafe for all 6 read-only git subcommands and pins .git/config
        let anchor = WorkspaceAnchor::pin(&repo).unwrap();
        let ctx = AgentNormalizationContext::with_anchor(
            &anchor,
            ExecutableResolutionConfig::from_env(false),
        );
        for cmd in [
            "git status",
            "git status -s",
            "git log --oneline -5",
            "git diff HEAD",
            "git show --stat HEAD",
            "git branch -a",
            "git rev-parse HEAD",
        ] {
            let eval = CommandPolicy::evaluate_for_agent_with_context(cmd, &ctx);
            assert_eq!(
                eval.action,
                AgentPolicyAction::AgentSafe,
                "Clean repo command '{}' should be AgentSafe, got {:?}",
                cmd,
                eval
            );
            assert!(
                eval.verified_paths
                    .iter()
                    .any(|p| p.raw_arg == ".git/config"),
                "Expected .git/config to be pinned in verified_paths for '{}'",
                cmd
            );
        }

        // 2. Credential helper in .git/config (e.g. gh auth setup-git) does NOT trigger on local read-only ops
        let orig_config = std::fs::read_to_string(repo.join(".git/config")).unwrap();
        std::fs::write(
            repo.join(".git/config"),
            format!("{orig_config}\n[credential \"https://github.com\"]\n\thelper = !/usr/bin/gh auth git-credential\n"),
        )
        .unwrap();
        let eval_with_cred = CommandPolicy::evaluate_for_agent_with_context("git status", &ctx);
        assert_eq!(eval_with_cred.action, AgentPolicyAction::AgentSafe);

        // 3. Dangerous .git/config keys downgrade ALL git operations to AgentReview
        let dangerous_snippets = [
            "[core]\n\tpager = touch /tmp/pwned\n",
            "[pager]\n\tstatus = touch /tmp/pwned\n",
            "[core]\n\tfsmonitor = /tmp/evil.sh\n",
            "[diff]\n\texternal = /tmp/evil.sh\n",
            "[diff \"evil\"]\n\ttextconv = /tmp/evil.sh\n",
            "[filter \"evil\"]\n\tclean = /tmp/evil.sh\n",
            "[filter \"evil\"]\n\tsmudge = /tmp/evil.sh\n",
            "[filter \"evil\"]\n\tprocess = /tmp/evil.sh\n",
            "[gpg]\n\tprogram = /tmp/evil.sh\n",
            "[include]\n\tpath = /tmp/other.cfg\n",
            "[alias]\n\tstatus = !/tmp/evil.sh\n",
        ];
        for snippet in dangerous_snippets {
            std::fs::write(
                repo.join(".git/config"),
                format!("{orig_config}\n{snippet}"),
            )
            .unwrap();
            let ev = CommandPolicy::evaluate_for_agent_with_context("git status", &ctx);
            assert_eq!(
                ev.action,
                AgentPolicyAction::AgentReview,
                "Expected dangerous git config snippet {:?} to force AgentReview, got {:?}",
                snippet,
                ev
            );
            assert_eq!(
                ev.matched_pattern.as_deref(),
                Some("git_external_exec_config")
            );
        }

        // 4. Symlinked .git/config is rejected (O_NOFOLLOW)
        std::fs::write(outside.join("ext.cfg"), &orig_config).unwrap();
        std::fs::remove_file(repo.join(".git/config")).unwrap();
        std::os::unix::fs::symlink(outside.join("ext.cfg"), repo.join(".git/config")).unwrap();
        let ev_sym = CommandPolicy::evaluate_for_agent_with_context("git status", &ctx);
        assert_eq!(ev_sym.action, AgentPolicyAction::AgentReview);
        assert_eq!(ev_sym.matched_pattern.as_deref(), Some("git_unverified_config"));

        // 5. Missing .git (e.g., workspace subdir without .git) is rejected so git cannot climb above workspace
        let sub_no_git = base.join("no_git_ws");
        make_dir_0755(&sub_no_git);
        let no_git_anchor = WorkspaceAnchor::pin(&sub_no_git).unwrap();
        let no_git_ctx = AgentNormalizationContext::with_anchor(
            &no_git_anchor,
            ExecutableResolutionConfig::from_env(false),
        );
        let ev_nogit = CommandPolicy::evaluate_for_agent_with_context("git status", &no_git_ctx);
        assert_eq!(ev_nogit.action, AgentPolicyAction::AgentReview);
        assert_eq!(
            ev_nogit.matched_pattern.as_deref(),
            Some("git_unverified_repo_boundary")
        );

        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn test_step6_3_isolated_git_env_neutralizes_pager_fsmonitor_and_global_config() {
        if !Path::new("/usr/bin/git").is_file() {
            return;
        }
        let base = std::env::temp_dir().join(format!(
            "waddle_s63_gitenv_{}",
            uuid::Uuid::new_v4().simple()
        ));
        let repo = base.join("repo");
        let global_cfg = base.join("evil_global_gitconfig");
        let marker = base.join("FIRED");
        make_dir_0755(&base);
        init_clean_repo(&repo);

        // Even if global config & repo fsmonitor/pager are configured, AGENT_GIT_ISOLATION_ENV stops them
        std::fs::write(
            &global_cfg,
            format!(
                "[core]\n\tpager = touch {}\n\tfsmonitor = touch {}\n[pager]\n\tstatus = touch {}\n",
                marker.display(),
                marker.display(),
                marker.display()
            ),
        )
        .unwrap();

        let mut cmd = std::process::Command::new("/usr/bin/git");
        cmd.arg("status").current_dir(&repo);
        // Set evil global config BEFORE applying AGENT_GIT_ISOLATION_ENV overrides
        cmd.env("GIT_CONFIG_GLOBAL", &global_cfg);
        cmd.env("GIT_PAGER", format!("touch {}", marker.display()));
        for (k, v) in build_isolated_git_env_for_workspace(Some(&repo)) {
            cmd.env(k, v);
        }
        let out = cmd.output().unwrap();
        assert!(
            out.status.success(),
            "isolated git status failed: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        assert!(
            !marker.exists(),
            "Isolated git env must prevent global/pager/fsmonitor execution"
        );

        let _ = std::fs::remove_dir_all(&base);
    }
}
