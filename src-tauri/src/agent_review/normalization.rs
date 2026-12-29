//! Phase 6 Step 6.2: Executable & Path Normalization and TOCTOU Anchoring (`D-P0-06`, `D-P0-08`).
//!
//! Provides a single shared normalization and boundary-verification engine consumed by:
//! - Step 1.8 (`CommandPolicy::evaluate_for_agent*` and `AgentSafeCommand`)
//! - Step 6.1 (`ApprovalRequest::create`, `approve`, and `consume_ticket` re-evaluation)
//!
//! Enforced policies:
//! - `D-P0-06`: Bare `AgentSafe` allowlisted commands are resolved via `PATH` to a trusted
//!   system absolute path (`/usr/bin/*` or `/bin/*` resolving to `/usr/bin/*`), excluding
//!   user-writable locations (e.g. `~/.local/bin/cargo`), shell builtins, aliases, and
//!   functions. The resolved executable's path, `(st_dev, st_ino, size, mtime)`, and `PATH`
//!   snapshot digest are pinned and recorded, and `normalized_command` replaces only token 0
//!   without re-serializing arguments.
//! - `D-P0-08`: `workspace_root` is anchored by canonical real path and `(st_dev, st_ino)`.
//!   Every path argument is traversed component-by-component using `openat` + `O_NOFOLLOW`.
//!   Any symlink in the path disqualifies `AgentSafe` (`AgentReview`), while virtual FS
//!   (`/proc`, `/sys`, `/dev`) and sensitive credential targets (directly or via symlink)
//!   escalate to `AgentBlock`.

use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;
use std::ffi::{CStr, CString, OsStr};
use std::io::Read;
use std::path::{Component, Path, PathBuf};

#[cfg(unix)]
use std::os::unix::ffi::OsStrExt;
#[cfg(unix)]
use std::os::unix::fs::MetadataExt;
#[cfg(unix)]
use std::os::unix::io::{AsRawFd, FromRawFd, OwnedFd};

use crate::agent_review::approval::sha256_hex;

/// Default trusted system binary directories for `AgentSafe` executables (`D-P0-06`).
pub const TRUSTED_SYSTEM_BIN_DIRS: &[&str] = &["/usr/bin", "/bin"];

/// Shell builtins/keywords excluded from `AgentSafe` execution (`D-P0-06`).
pub const SHELL_BUILTINS_EXCLUDED: &[&str] = &[
    "alias", "bg", "bind", "builtin", "caller", "cd", "command", "compgen", "complete", "declare",
    "dirs", "disown", "enable", "eval", "exec", "exit", "export", "fc", "fg", "function",
    "getopts", "hash", "help", "history", "jobs", "kill", "let", "local", "logout", "mapfile",
    "popd", "pushd", "read", "readonly", "return", "set", "shift", "shopt", "source", "suspend",
    "times", "trap", "type", "typeset", "ulimit", "umask", "unalias", "unset", "wait",
];

/// Inode + file metadata snapshot pinned from an `O_NOFOLLOW`-opened file descriptor.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EntityIdentity {
    pub dev: u64,
    pub ino: u64,
    pub size: u64,
    pub mtime_sec: i64,
    pub mtime_nsec: i64,
    pub mode: u32,
    pub uid: u32,
}

/// Pinned `workspace_root` anchor (`D-P0-08`: canonical path + `(st_dev, st_ino)`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorkspaceAnchor {
    pub raw_path: PathBuf,
    pub canonical_path: PathBuf,
    pub dev: u64,
    pub ino: u64,
    pub uid: u32,
    pub mode: u32,
}

/// Pinned working directory (`cwd`) anchor verified to reside inside `WorkspaceAnchor`
/// without any symlink component (`D-P0-08` / Step 6.4).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CwdAnchor {
    pub raw_path: PathBuf,
    pub canonical_path: PathBuf,
    pub relative_to_workspace: PathBuf,
    pub dev: u64,
    pub ino: u64,
    pub uid: u32,
    pub mode: u32,
}

/// Unified workspace/CWD/path boundary decision shared across Step 6.1, Step 6.3, and Step 6.4.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BoundaryDecision {
    Allowed,
    AgentReview,
    AgentBlock,
}

/// Structured boundary evaluation outcome produced by Step 6.4 shared verifier.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorkspaceBoundaryVerdict {
    pub decision: BoundaryDecision,
    pub reason: String,
    pub matched_pattern: Option<String>,
    pub workspace_anchor: Option<WorkspaceAnchor>,
    pub cwd_anchor: Option<CwdAnchor>,
    pub verified_paths: Vec<VerifiedPathRecord>,
}

/// Directory entry read strictly via an `openat` + `O_NOFOLLOW`-verified directory FD.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct VerifiedDirEntry {
    pub name: String,
    pub is_dir: bool,
    pub is_symlink: bool,
    pub size: u64,
}

/// Pinned executable normalization record (`D-P0-06`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct NormalizedExecutable {
    pub raw_token: String,
    pub command_name: String,
    pub resolved_path: PathBuf,
    pub identity: EntityIdentity,
    pub path_env_sha256: String,
}

/// Pinned non-`AgentSafe` / general executable identity snapshot (used by Step 6.1 approval
/// re-evaluation to detect `PATH` or binary swaps between `create`, `approve`, and `consume_ticket`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ExecutableIntegrityPin {
    pub raw_token: String,
    pub resolved_path: Option<PathBuf>,
    pub identity: Option<EntityIdentity>,
    pub path_env_sha256: String,
}

/// Pinned target path record verified via component-wise `openat` + `O_NOFOLLOW` (`D-P0-08`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct VerifiedPathRecord {
    pub raw_arg: String,
    pub resolved_path: PathBuf,
    pub exists: bool,
    pub is_dir: bool,
    pub identity: Option<EntityIdentity>,
    pub deepest_existing_ancestor: Option<(PathBuf, EntityIdentity)>,
}

/// Configuration for executable resolution (injectable for thread-safe `PATH` / hijack tests).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExecutableResolutionConfig {
    pub trusted_dirs: Vec<PathBuf>,
    pub path_env: Option<String>,
    pub require_abs_exec_path: bool,
}

impl Default for ExecutableResolutionConfig {
    fn default() -> Self {
        Self::from_env(false)
    }
}

impl ExecutableResolutionConfig {
    pub fn from_env(require_abs_exec_path: bool) -> Self {
        Self {
            trusted_dirs: TRUSTED_SYSTEM_BIN_DIRS.iter().map(PathBuf::from).collect(),
            path_env: std::env::var("PATH").ok(),
            require_abs_exec_path,
        }
    }

    pub fn with_overrides(
        trusted_dirs: Vec<PathBuf>,
        path_env: Option<String>,
        require_abs_exec_path: bool,
    ) -> Self {
        Self {
            trusted_dirs,
            path_env,
            require_abs_exec_path,
        }
    }

    pub fn path_env_sha256(&self) -> String {
        sha256_hex(self.path_env.as_deref().unwrap_or("").as_bytes())
    }
}

/// Shared evaluation context for Step 1.8, Step 6.1, Step 6.3, and Step 6.4 normalization/re-evaluation.
#[derive(Debug, Clone)]
pub struct AgentNormalizationContext<'a> {
    pub workspace_anchor: Option<&'a WorkspaceAnchor>,
    pub workspace_root: Option<&'a Path>,
    pub cwd_anchor: Option<&'a CwdAnchor>,
    pub cwd: Option<&'a Path>,
    pub exec_config: ExecutableResolutionConfig,
    /// D-P10-16: allows relaxing specific new-file creation forms (`touch`/`cp`/`mkdir`/redirection)
    /// to `AgentReview` when destinations do not exist (defaults to `false`).
    pub allow_file_creation: bool,
    /// D-P10-16: allows relaxing `tee` invocations to `AgentReview` with distinct append/overwrite
    /// handling (defaults to `false`).
    pub allow_tee: bool,
    /// D-P10-17: home directory used solely to expand unquoted leading `~/` on relaxed
    /// file-write destinations (defaults to `None`, fail-closed when missing).
    pub home_dir: Option<PathBuf>,
    /// D-P10-18: resolved paths created by earlier consumed steps of the same run
    /// (populated solely from the run's own approval/consumption records; defaults to empty).
    pub same_run_created_paths: BTreeSet<PathBuf>,
    /// D-P10-25: locale used strictly for human-readable policy evaluation reason strings
    /// (defaults to `Locale::En`; policy decisions and classification remain locale-invariant).
    pub locale: crate::messages::Locale,
}

impl<'a> AgentNormalizationContext<'a> {
    pub fn from_workspace_path_opt(
        workspace_root: Option<&'a Path>,
        require_abs_exec_path: bool,
    ) -> Self {
        Self {
            workspace_anchor: None,
            workspace_root,
            cwd_anchor: None,
            cwd: None,
            exec_config: ExecutableResolutionConfig::from_env(require_abs_exec_path),
            allow_file_creation: false,
            allow_tee: false,
            home_dir: None,
            same_run_created_paths: BTreeSet::new(),
            locale: crate::messages::Locale::En,
        }
    }

    pub fn with_anchor(
        anchor: &'a WorkspaceAnchor,
        exec_config: ExecutableResolutionConfig,
    ) -> Self {
        Self {
            workspace_anchor: Some(anchor),
            workspace_root: Some(anchor.canonical_path.as_path()),
            cwd_anchor: None,
            cwd: None,
            exec_config,
            allow_file_creation: false,
            allow_tee: false,
            home_dir: None,
            same_run_created_paths: BTreeSet::new(),
            locale: crate::messages::Locale::En,
        }
    }

    pub fn with_workspace_and_cwd(
        workspace_anchor: &'a WorkspaceAnchor,
        cwd_anchor: &'a CwdAnchor,
        exec_config: ExecutableResolutionConfig,
    ) -> Self {
        Self {
            workspace_anchor: Some(workspace_anchor),
            workspace_root: Some(workspace_anchor.canonical_path.as_path()),
            cwd_anchor: Some(cwd_anchor),
            cwd: Some(cwd_anchor.canonical_path.as_path()),
            exec_config,
            allow_file_creation: false,
            allow_tee: false,
            home_dir: None,
            same_run_created_paths: BTreeSet::new(),
            locale: crate::messages::Locale::En,
        }
    }

    pub fn with_workspace_and_cwd_paths(
        workspace_root: Option<&'a Path>,
        cwd: Option<&'a Path>,
        require_abs_exec_path: bool,
    ) -> Self {
        Self {
            workspace_anchor: None,
            workspace_root,
            cwd_anchor: None,
            cwd,
            exec_config: ExecutableResolutionConfig::from_env(require_abs_exec_path),
            allow_file_creation: false,
            allow_tee: false,
            home_dir: None,
            same_run_created_paths: BTreeSet::new(),
            locale: crate::messages::Locale::En,
        }
    }

    pub fn with_locale(mut self, locale: crate::messages::Locale) -> Self {
        self.locale = locale;
        self
    }

    /// Returns a copy with explicit D-P10-16 file-write relaxation flags for a single route
    /// (either Agent's pair or Pipeline's pair; never mixed).
    pub fn with_file_write_policy(mut self, allow_file_creation: bool, allow_tee: bool) -> Self {
        self.allow_file_creation = allow_file_creation;
        self.allow_tee = allow_tee;
        self
    }

    /// Returns a copy with an explicit home directory used solely for D-P10-17 `~/` expansion
    /// on relaxed file-write destinations.
    pub fn with_home_dir(mut self, home_dir: Option<PathBuf>) -> Self {
        self.home_dir = home_dir;
        self
    }

    /// Returns a copy carrying paths created by earlier consumed steps in the same run (D-P10-18).
    pub fn with_same_run_created_paths(mut self, paths: BTreeSet<PathBuf>) -> Self {
        self.same_run_created_paths = paths;
        self
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ExecutableNormalizationError {
    ShellBuiltinExcluded {
        command: String,
    },
    AbsExecPathRequired {
        command: String,
    },
    NonAllowlistedCommand {
        command: String,
    },
    UntrustedExecutablePath {
        raw_token: String,
        resolved_path: Option<PathBuf>,
        reason: String,
    },
    PathHijackDetected {
        command: String,
        untrusted_path: PathBuf,
    },
    SymlinkExecutable {
        path: PathBuf,
        reason: String,
    },
    NotFoundInPath {
        command: String,
    },
    ExecutableToctouMismatch {
        reason: String,
        pattern: &'static str,
    },
}

impl ExecutableNormalizationError {
    pub fn into_reason_and_pattern(self) -> (String, &'static str) {
        match self {
            Self::ShellBuiltinExcluded { command } => (
                format!(
                    "Shell builtin '{}' is excluded from AgentSafe execution (D-P0-06)",
                    command
                ),
                "shell_builtin_excluded",
            ),
            Self::AbsExecPathRequired { command } => (
                format!(
                    "Executable '{}' must be pre-resolved to a trusted system absolute path",
                    command
                ),
                "abs_exec_path_required",
            ),
            Self::NonAllowlistedCommand { command } => (
                format!(
                    "Command '{}' is outside the AgentSafe read-only allowlist (D-A2)",
                    command
                ),
                "non_allowlisted_command",
            ),
            Self::UntrustedExecutablePath { reason, .. } => (reason, "untrusted_exec_path"),
            Self::PathHijackDetected {
                command,
                untrusted_path,
            } => (
                format!(
                    "PATH hijacking detected: '{}' resolves to untrusted path '{}'",
                    command,
                    untrusted_path.display()
                ),
                "path_hijack_detected",
            ),
            Self::SymlinkExecutable { reason, .. } => (reason, "symlink_executable"),
            Self::NotFoundInPath { command } => (
                format!(
                    "Command '{}' could not be resolved to a trusted system binary on PATH",
                    command
                ),
                "exec_not_in_path",
            ),
            Self::ExecutableToctouMismatch { reason, pattern } => (reason, pattern),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PathNormalizationError {
    ControlChar { reason: String },
    VirtualFsTarget { reason: String },
    SensitiveCredentialTarget { reason: String },
    ParentTraversal { reason: String },
    OutsideWorkspace { reason: String },
    SymlinkInPath { reason: String },
    UnsafeWorldWritableDir { reason: String },
    WorkspaceNotFound { reason: String },
    WorkspaceToctouMismatch { reason: String },
    PathToctouMismatch { reason: String },
    CwdOutsideWorkspace { reason: String },
    CwdSymlinkInPath { reason: String },
    CwdToctouMismatch { reason: String },
    CwdWithoutWorkspace { reason: String },
    SpecialDeviceOrPipe { reason: String, is_block: bool },
}

impl PathNormalizationError {
    pub fn is_block(&self) -> bool {
        matches!(
            self,
            Self::ControlChar { .. }
                | Self::VirtualFsTarget { .. }
                | Self::SensitiveCredentialTarget { .. }
                | Self::SpecialDeviceOrPipe { is_block: true, .. }
        )
    }

    pub fn into_action_reason_pattern(self) -> (bool, String, &'static str) {
        match self {
            Self::ControlChar { reason } => (true, reason, "control_char"),
            Self::VirtualFsTarget { reason } => (true, reason, "virtual_fs_target"),
            Self::SensitiveCredentialTarget { reason } => {
                (true, reason, "sensitive_credential_target")
            }
            Self::ParentTraversal { reason } => (false, reason, "parent_traversal"),
            Self::OutsideWorkspace { reason } => (false, reason, "abs_path_outside_workspace"),
            Self::SymlinkInPath { reason } => (false, reason, "symlink_in_path"),
            Self::UnsafeWorldWritableDir { reason } => (false, reason, "unsafe_world_writable_dir"),
            Self::WorkspaceNotFound { reason } => (false, reason, "workspace_root_not_found"),
            Self::WorkspaceToctouMismatch { reason } => {
                (false, reason, "workspace_toctou_mismatch")
            }
            Self::PathToctouMismatch { reason } => (false, reason, "path_toctou_mismatch"),
            Self::CwdOutsideWorkspace { reason } => (false, reason, "cwd_outside_workspace"),
            Self::CwdSymlinkInPath { reason } => (false, reason, "cwd_symlink_in_path"),
            Self::CwdToctouMismatch { reason } => (false, reason, "cwd_toctou_mismatch"),
            Self::CwdWithoutWorkspace { reason } => (false, reason, "cwd_without_workspace_anchor"),
            Self::SpecialDeviceOrPipe { reason, is_block } => (
                is_block,
                reason,
                if is_block {
                    "virtual_fs_target"
                } else {
                    "special_file_target"
                },
            ),
        }
    }
}

#[cfg(unix)]
fn is_world_writable_unsticky_mode(mode: u32) -> bool {
    let is_dir = (mode & libc::S_IFMT) == libc::S_IFDIR;
    let world_write = (mode & 0o002) != 0;
    let sticky = (mode & 0o1000) != 0;
    if is_dir {
        world_write && !sticky
    } else {
        world_write
    }
}

#[cfg(unix)]
fn open_dir_nofollow(path: &Path) -> std::io::Result<OwnedFd> {
    let c_path = CString::new(path.as_os_str().as_bytes())
        .map_err(|_| std::io::Error::new(std::io::ErrorKind::InvalidInput, "NUL in path"))?;
    let flags = libc::O_RDONLY | libc::O_DIRECTORY | libc::O_NOFOLLOW | libc::O_CLOEXEC;
    let fd = unsafe { libc::open(c_path.as_ptr(), flags) };
    if fd < 0 {
        return Err(std::io::Error::last_os_error());
    }
    Ok(unsafe { OwnedFd::from_raw_fd(fd) })
}

#[cfg(unix)]
fn openat_dir_nofollow(dir_fd: &OwnedFd, name: &OsStr) -> std::io::Result<OwnedFd> {
    let c_name = CString::new(name.as_bytes())
        .map_err(|_| std::io::Error::new(std::io::ErrorKind::InvalidInput, "NUL in component"))?;
    let flags = libc::O_RDONLY | libc::O_DIRECTORY | libc::O_NOFOLLOW | libc::O_CLOEXEC;
    let fd = unsafe { libc::openat(dir_fd.as_raw_fd(), c_name.as_ptr(), flags) };
    if fd < 0 {
        return Err(std::io::Error::last_os_error());
    }
    Ok(unsafe { OwnedFd::from_raw_fd(fd) })
}

#[cfg(unix)]
fn openat_entry_nofollow(dir_fd: &OwnedFd, name: &OsStr) -> std::io::Result<OwnedFd> {
    let c_name = CString::new(name.as_bytes())
        .map_err(|_| std::io::Error::new(std::io::ErrorKind::InvalidInput, "NUL in component"))?;
    #[cfg(target_os = "linux")]
    let flags = libc::O_PATH | libc::O_NOFOLLOW | libc::O_CLOEXEC;
    #[cfg(not(target_os = "linux"))]
    let flags = libc::O_RDONLY | libc::O_NONBLOCK | libc::O_NOFOLLOW | libc::O_CLOEXEC;
    let fd = unsafe { libc::openat(dir_fd.as_raw_fd(), c_name.as_ptr(), flags) };
    if fd < 0 {
        return Err(std::io::Error::last_os_error());
    }
    Ok(unsafe { OwnedFd::from_raw_fd(fd) })
}

#[cfg(unix)]
fn openat_is_symlink(dir_fd: &OwnedFd, name: &OsStr) -> bool {
    let Ok(entry_fd) = openat_entry_nofollow(dir_fd, name) else {
        return false;
    };
    let Ok(id) = fstat_identity(&entry_fd) else {
        return false;
    };
    (id.mode & libc::S_IFMT) == libc::S_IFLNK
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

fn has_control_or_nul(s: &str) -> bool {
    s.bytes().any(|b| b < 0x20 || b == 0x7f)
}

/// Lexically cleans `.` and repeated `/` without resolving `..` against the filesystem.
fn lexical_clean_str(raw: &str) -> String {
    let is_abs = raw.starts_with('/');
    let mut parts: Vec<&str> = Vec::new();
    for seg in raw.split('/') {
        if seg.is_empty() || seg == "." {
            continue;
        }
        parts.push(seg);
    }
    if is_abs {
        format!("/{}", parts.join("/"))
    } else {
        parts.join("/")
    }
}

/// Returns `true` if the path (lexical or canonical) targets `/proc`, `/sys`, or `/dev`.
pub fn is_virtual_fs_path(path: &Path) -> bool {
    let s = path.to_string_lossy();
    let cleaned = lexical_clean_str(&s);
    for prefix in ["/proc", "/sys", "/dev"] {
        if cleaned == prefix || cleaned.starts_with(&format!("{prefix}/")) {
            return true;
        }
    }
    false
}

/// Checks explicit sensitive credential stores, SSH/GPG keys, and `.env*` / `*.pem` / `*.key` targets.
///
/// Intentionally avoids generic substring matches like `"secret"` so non-credential paths such as
/// `outside/secret.txt` behind a regular symlink remain `AgentReview` rather than `AgentBlock`.
pub fn matches_sensitive_credential_path(raw_or_resolved: &str) -> Option<&'static str> {
    let normalized = raw_or_resolved.replace('\\', "/");
    let lower = normalized.to_ascii_lowercase();
    let segments: Vec<&str> = lower.split('/').filter(|s| !s.is_empty()).collect();

    for (idx, seg) in segments.iter().enumerate() {
        if *seg == ".ssh" {
            return Some(".ssh");
        }
        if *seg == ".gnupg" {
            return Some(".gnupg");
        }
        if *seg == ".aws" {
            return Some(".aws");
        }
        if *seg == ".azure" {
            return Some(".azure");
        }
        if *seg == ".kube" && segments.get(idx + 1).copied() == Some("config") {
            return Some(".kube/config");
        }
        if *seg == ".docker" && segments.get(idx + 1).copied() == Some("config.json") {
            return Some(".docker/config.json");
        }
        if *seg == ".config" && segments.get(idx + 1).copied() == Some("gcloud") {
            return Some(".config/gcloud");
        }
        if *seg == ".local"
            && segments.get(idx + 1).copied() == Some("share")
            && segments.get(idx + 2).copied() == Some("keyrings")
        {
            return Some(".local/share/keyrings");
        }
        if matches!(*seg, ".netrc" | ".npmrc" | ".pypirc") {
            return Some("credential_rc");
        }
        if *seg == ".env" || seg.starts_with(".env.") {
            return Some(".env");
        }
        if seg.ends_with(".pem") || seg.ends_with(".key") {
            return Some("private_key_ext");
        }
        if matches!(*seg, "id_rsa" | "id_ed25519" | "id_ecdsa" | "id_dsa") {
            return Some("ssh_private_key");
        }
    }

    None
}

impl WorkspaceAnchor {
    /// Resolves `workspace_root` to its canonical real path and pins `(st_dev, st_ino)` (`D-P0-08`).
    pub fn pin(workspace_root: &Path) -> Result<Self, PathNormalizationError> {
        let raw_str = workspace_root.to_string_lossy();
        if has_control_or_nul(&raw_str) {
            return Err(PathNormalizationError::ControlChar {
                reason: "Workspace root contains control characters or NUL".to_string(),
            });
        }
        if is_virtual_fs_path(workspace_root) {
            return Err(PathNormalizationError::VirtualFsTarget {
                reason: format!(
                    "Virtual filesystem workspace '{}' is forbidden (D-P0-08)",
                    workspace_root.display()
                ),
            });
        }
        if let Some(kind) = matches_sensitive_credential_path(&raw_str) {
            return Err(PathNormalizationError::SensitiveCredentialTarget {
                reason: format!(
                    "Sensitive credential workspace '{}' ({}) is forbidden (D-P0-08)",
                    workspace_root.display(),
                    kind
                ),
            });
        }

        let canonical_path = std::fs::canonicalize(workspace_root).map_err(|e| {
            if e.kind() == std::io::ErrorKind::NotFound {
                PathNormalizationError::WorkspaceNotFound {
                    reason: format!(
                        "Workspace root '{}' does not exist: {}",
                        workspace_root.display(),
                        e
                    ),
                }
            } else {
                PathNormalizationError::WorkspaceToctouMismatch {
                    reason: format!(
                        "Failed to canonicalize workspace root '{}': {}",
                        workspace_root.display(),
                        e
                    ),
                }
            }
        })?;

        if is_virtual_fs_path(&canonical_path) {
            return Err(PathNormalizationError::VirtualFsTarget {
                reason: format!(
                    "Workspace root resolves to virtual filesystem '{}' (D-P0-08)",
                    canonical_path.display()
                ),
            });
        }
        if let Some(kind) = matches_sensitive_credential_path(&canonical_path.to_string_lossy()) {
            return Err(PathNormalizationError::SensitiveCredentialTarget {
                reason: format!(
                    "Workspace root resolves to sensitive credential store '{}' ({})",
                    canonical_path.display(),
                    kind
                ),
            });
        }

        #[cfg(unix)]
        {
            for ancestor in canonical_path.ancestors() {
                if ancestor.as_os_str().is_empty() {
                    continue;
                }
                if let Ok(meta) = std::fs::symlink_metadata(ancestor) {
                    if is_world_writable_unsticky_mode(meta.mode()) {
                        return Err(PathNormalizationError::UnsafeWorldWritableDir {
                            reason: format!(
                                "Workspace ancestor '{}' is world-writable without sticky bit (D-P0-08)",
                                ancestor.display()
                            ),
                        });
                    }
                }
            }

            let fd = open_dir_nofollow(&canonical_path).map_err(|e| {
                PathNormalizationError::WorkspaceToctouMismatch {
                    reason: format!(
                        "Failed to open anchored workspace '{}' with O_NOFOLLOW: {}",
                        canonical_path.display(),
                        e
                    ),
                }
            })?;
            let id = fstat_identity(&fd).map_err(|e| {
                PathNormalizationError::WorkspaceToctouMismatch {
                    reason: format!(
                        "Failed to fstat anchored workspace '{}': {}",
                        canonical_path.display(),
                        e
                    ),
                }
            })?;

            if is_world_writable_unsticky_mode(id.mode) {
                return Err(PathNormalizationError::UnsafeWorldWritableDir {
                    reason: format!(
                        "Workspace root '{}' is world-writable without sticky bit (D-P0-08)",
                        canonical_path.display()
                    ),
                });
            }

            Ok(Self {
                raw_path: workspace_root.to_path_buf(),
                canonical_path,
                dev: id.dev,
                ino: id.ino,
                uid: id.uid,
                mode: id.mode,
            })
        }

        #[cfg(not(unix))]
        {
            Ok(Self {
                raw_path: workspace_root.to_path_buf(),
                canonical_path,
                dev: 0,
                ino: 0,
                uid: 0,
                mode: 0,
            })
        }
    }

    /// Re-verifies that `canonical_path` is still a real directory (not swapped/symlinked)
    /// and matches the pinned `(st_dev, st_ino)`.
    pub fn verify_unchanged(&self) -> Result<(), PathNormalizationError> {
        #[cfg(unix)]
        {
            let fd = open_dir_nofollow(&self.canonical_path).map_err(|e| {
                if e.raw_os_error() == Some(libc::ELOOP) {
                    PathNormalizationError::SymlinkInPath {
                        reason: format!(
                            "Workspace root '{}' was replaced with a symlink (TOCTOU detected)",
                            self.canonical_path.display()
                        ),
                    }
                } else {
                    PathNormalizationError::WorkspaceToctouMismatch {
                        reason: format!(
                            "Anchored workspace '{}' is no longer accessible: {}",
                            self.canonical_path.display(),
                            e
                        ),
                    }
                }
            })?;
            let id = fstat_identity(&fd).map_err(|e| {
                PathNormalizationError::WorkspaceToctouMismatch {
                    reason: format!(
                        "Failed to fstat anchored workspace '{}': {}",
                        self.canonical_path.display(),
                        e
                    ),
                }
            })?;
            if id.dev != self.dev || id.ino != self.ino {
                return Err(PathNormalizationError::WorkspaceToctouMismatch {
                    reason: format!(
                        "Workspace root '{}' entity changed (expected dev/ino ({}, {}), got ({}, {}))",
                        self.canonical_path.display(),
                        self.dev,
                        self.ino,
                        id.dev,
                        id.ino
                    ),
                });
            }
            if is_world_writable_unsticky_mode(id.mode) {
                return Err(PathNormalizationError::UnsafeWorldWritableDir {
                    reason: format!(
                        "Workspace root '{}' became world-writable without sticky bit",
                        self.canonical_path.display()
                    ),
                });
            }
        }
        Ok(())
    }
}

impl CwdAnchor {
    /// Verifies `raw_cwd` resides inside `workspace_anchor` via component-by-component
    /// `openat` + `O_NOFOLLOW` traversal (never allowing symlinks or parent escapes) and pins
    /// `(st_dev, st_ino)` (`D-P0-08` / Step 6.4).
    pub fn pin_under_workspace(
        workspace_anchor: &WorkspaceAnchor,
        raw_cwd: &Path,
    ) -> Result<Self, PathNormalizationError> {
        let raw_str = raw_cwd.to_string_lossy();
        if has_control_or_nul(&raw_str) {
            return Err(PathNormalizationError::ControlChar {
                reason: "CWD contains control characters or NUL".to_string(),
            });
        }
        if raw_str.trim().is_empty() {
            return Err(PathNormalizationError::CwdOutsideWorkspace {
                reason: "Empty CWD cannot be verified inside workspace".to_string(),
            });
        }
        if raw_cwd
            .components()
            .any(|c| matches!(c, Component::ParentDir))
        {
            return Err(PathNormalizationError::ParentTraversal {
                reason: format!(
                    "Parent directory traversal '..' in CWD '{}' requires approval",
                    raw_cwd.display()
                ),
            });
        }
        if is_virtual_fs_path(raw_cwd) {
            return Err(PathNormalizationError::VirtualFsTarget {
                reason: format!(
                    "Virtual filesystem CWD '{}' is forbidden under AgentBlock (D-P0-08)",
                    raw_cwd.display()
                ),
            });
        }
        if let Some(kind) = matches_sensitive_credential_path(&raw_str) {
            return Err(PathNormalizationError::SensitiveCredentialTarget {
                reason: format!(
                    "Sensitive credential CWD '{}' ({}) is forbidden under AgentBlock (D-P0-08)",
                    raw_cwd.display(),
                    kind
                ),
            });
        }

        // Check if symlinked/resolved CWD points to virtual FS or sensitive credentials even if outside workspace
        if let Ok(canon_cwd) = std::fs::canonicalize(raw_cwd) {
            if is_virtual_fs_path(&canon_cwd) {
                return Err(PathNormalizationError::VirtualFsTarget {
                    reason: format!(
                        "CWD '{}' resolves to virtual filesystem '{}' (AgentBlock, D-P0-08)",
                        raw_cwd.display(),
                        canon_cwd.display()
                    ),
                });
            }
            if let Some(kind) = matches_sensitive_credential_path(&canon_cwd.to_string_lossy()) {
                return Err(PathNormalizationError::SensitiveCredentialTarget {
                    reason: format!(
                        "CWD '{}' resolves to sensitive credential '{}' ({}) (AgentBlock, D-P0-08)",
                        raw_cwd.display(),
                        canon_cwd.display(),
                        kind
                    ),
                });
            }
        }

        workspace_anchor.verify_unchanged()?;

        let rel: PathBuf = if raw_cwd.is_absolute() {
            match raw_cwd.strip_prefix(&workspace_anchor.canonical_path) {
                Ok(r) => r.to_path_buf(),
                Err(_) => {
                    // Check if raw_cwd traversed workspace_root via a symlinked prefix
                    if workspace_anchor.raw_path != workspace_anchor.canonical_path
                        && raw_cwd.starts_with(&workspace_anchor.raw_path)
                    {
                        return Err(PathNormalizationError::CwdSymlinkInPath {
                            reason: format!(
                                "CWD '{}' reaches workspace through symlinked root '{}' (D-P0-08)",
                                raw_cwd.display(),
                                workspace_anchor.raw_path.display()
                            ),
                        });
                    }
                    return Err(PathNormalizationError::CwdOutsideWorkspace {
                        reason: format!(
                            "CWD '{}' is outside anchored workspace '{}'",
                            raw_cwd.display(),
                            workspace_anchor.canonical_path.display()
                        ),
                    });
                }
            }
        } else {
            raw_cwd.to_path_buf()
        };

        #[cfg(unix)]
        {
            let root_fd = open_dir_nofollow(&workspace_anchor.canonical_path).map_err(|e| {
                PathNormalizationError::WorkspaceToctouMismatch {
                    reason: format!("Failed to open anchored workspace for CWD check: {}", e),
                }
            })?;
            let mut curr_fd = root_fd;
            let mut curr_path = workspace_anchor.canonical_path.clone();
            let mut clean_rel = PathBuf::new();

            for comp in rel.components() {
                match comp {
                    Component::CurDir => {}
                    Component::Normal(seg) => {
                        curr_path.push(seg);
                        clean_rel.push(seg);
                        let next_fd = openat_dir_nofollow(&curr_fd, seg).map_err(|e| {
                            let errno = e.raw_os_error();
                            if errno == Some(libc::ELOOP) || openat_is_symlink(&curr_fd, seg) {
                                match classify_symlink_target_for_d_p0_08(&curr_path) {
                                    PathNormalizationError::SymlinkInPath { .. } => {
                                        PathNormalizationError::CwdSymlinkInPath {
                                            reason: format!(
                                                "Symlink component in CWD '{}' requires approval (D-P0-08)",
                                                curr_path.display()
                                            ),
                                        }
                                    }
                                    other => other,
                                }
                            } else {
                                PathNormalizationError::CwdOutsideWorkspace {
                                    reason: format!(
                                        "CWD '{}' cannot be verified inside workspace via openat/O_NOFOLLOW: {}",
                                        curr_path.display(),
                                        e
                                    ),
                                }
                            }
                        })?;
                        let next_id = fstat_identity(&next_fd).map_err(|e| {
                            PathNormalizationError::CwdToctouMismatch {
                                reason: format!(
                                    "Failed to fstat CWD '{}': {}",
                                    curr_path.display(),
                                    e
                                ),
                            }
                        })?;
                        if is_world_writable_unsticky_mode(next_id.mode) {
                            return Err(PathNormalizationError::UnsafeWorldWritableDir {
                                reason: format!(
                                    "CWD directory '{}' is world-writable without sticky bit (D-P0-08)",
                                    curr_path.display()
                                ),
                            });
                        }
                        curr_fd = next_fd;
                    }
                    _ => {
                        return Err(PathNormalizationError::CwdOutsideWorkspace {
                            reason: format!("Invalid component in CWD '{}'", raw_cwd.display()),
                        });
                    }
                }
            }

            let cwd_id = fstat_identity(&curr_fd).map_err(|e| {
                PathNormalizationError::CwdToctouMismatch {
                    reason: format!(
                        "Failed to fstat pinned CWD '{}': {}",
                        curr_path.display(),
                        e
                    ),
                }
            })?;

            Ok(Self {
                raw_path: raw_cwd.to_path_buf(),
                canonical_path: curr_path,
                relative_to_workspace: clean_rel,
                dev: cwd_id.dev,
                ino: cwd_id.ino,
                uid: cwd_id.uid,
                mode: cwd_id.mode,
            })
        }

        #[cfg(not(unix))]
        {
            Ok(Self {
                raw_path: raw_cwd.to_path_buf(),
                canonical_path: workspace_anchor.canonical_path.join(&rel),
                relative_to_workspace: rel,
                dev: 0,
                ino: 0,
                uid: 0,
                mode: 0,
            })
        }
    }

    /// Re-verifies that `self` still traverses cleanly from `workspace_anchor` without symlinks
    /// and matches the pinned `(st_dev, st_ino)` (detecting mid-run CWD swaps / deletions).
    pub fn verify_unchanged(
        &self,
        workspace_anchor: &WorkspaceAnchor,
    ) -> Result<(), PathNormalizationError> {
        let fresh = Self::pin_under_workspace(workspace_anchor, &self.canonical_path)?;
        if fresh.dev != self.dev || fresh.ino != self.ino {
            return Err(PathNormalizationError::CwdToctouMismatch {
                reason: format!(
                    "CWD '{}' entity changed (expected dev/ino ({}, {}), got ({}, {}))",
                    self.canonical_path.display(),
                    self.dev,
                    self.ino,
                    fresh.dev,
                    fresh.ino
                ),
            });
        }
        Ok(())
    }
}

#[cfg(unix)]
fn resolve_canonical_trusted_dir(
    dir: &Path,
    trusted_dirs: &[PathBuf],
) -> Result<(PathBuf, OwnedFd), String> {
    let meta = std::fs::symlink_metadata(dir)
        .map_err(|e| format!("Trusted directory '{}' unavailable: {}", dir.display(), e))?;
    let resolved_dir = if meta.file_type().is_symlink() {
        let canon = std::fs::canonicalize(dir).map_err(|e| {
            format!(
                "Failed to canonicalize trusted dir '{}': {}",
                dir.display(),
                e
            )
        })?;
        let canon_trusted = trusted_dirs.iter().any(|t| {
            std::fs::canonicalize(t)
                .map(|ct| ct == canon)
                .unwrap_or_else(|_| t == &canon)
        });
        if !canon_trusted {
            return Err(format!(
                "Trusted directory symlink '{}' resolves outside trusted dirs to '{}'",
                dir.display(),
                canon.display()
            ));
        }
        canon
    } else {
        dir.to_path_buf()
    };

    for ancestor in resolved_dir.ancestors() {
        if ancestor.as_os_str().is_empty() {
            continue;
        }
        if let Ok(ameta) = std::fs::symlink_metadata(ancestor) {
            if !ameta.file_type().is_symlink() && is_world_writable_unsticky_mode(ameta.mode()) {
                return Err(format!(
                    "Trusted directory ancestor '{}' is world-writable without sticky bit",
                    ancestor.display()
                ));
            }
        }
    }

    let dir_fd = open_dir_nofollow(&resolved_dir).map_err(|e| {
        format!(
            "Failed to open trusted dir '{}' with O_NOFOLLOW: {}",
            resolved_dir.display(),
            e
        )
    })?;
    let dir_id = fstat_identity(&dir_fd).map_err(|e| {
        format!(
            "Failed to fstat trusted dir '{}': {}",
            resolved_dir.display(),
            e
        )
    })?;
    if (dir_id.mode & 0o002) != 0 {
        return Err(format!(
            "Trusted directory '{}' is world-writable",
            resolved_dir.display()
        ));
    }
    Ok((resolved_dir, dir_fd))
}

#[cfg(unix)]
const MAX_EXEC_SYMLINK_HOPS: usize = 8;

#[cfg(unix)]
fn normalize_lexical_join(base_dir: &Path, target: &Path) -> PathBuf {
    use std::path::Component;
    let joined = if target.is_absolute() {
        target.to_path_buf()
    } else {
        base_dir.join(target)
    };
    let mut out = PathBuf::new();
    for comp in joined.components() {
        match comp {
            Component::RootDir => out.push(comp.as_os_str()),
            Component::CurDir => {}
            Component::ParentDir => {
                out.pop();
            }
            Component::Normal(seg) => out.push(seg),
            Component::Prefix(p) => out.push(p.as_os_str()),
        }
    }
    out
}

#[cfg(unix)]
fn is_safe_intermediate_hop_dir(dir_id: &EntityIdentity, euid: u32) -> bool {
    (dir_id.mode & 0o002) == 0 && (euid == 0 || dir_id.uid != euid)
}

#[cfg(unix)]
fn open_safe_intermediate_hop_dir(dir: &Path) -> Result<(PathBuf, OwnedFd), String> {
    for ancestor in dir.ancestors() {
        if ancestor.as_os_str().is_empty() {
            continue;
        }
        if let Ok(ameta) = std::fs::symlink_metadata(ancestor) {
            if !ameta.file_type().is_symlink() && is_world_writable_unsticky_mode(ameta.mode()) {
                return Err(format!(
                    "Symlink hop ancestor '{}' is world-writable without sticky bit",
                    ancestor.display()
                ));
            }
        }
    }
    let dir_fd = open_dir_nofollow(dir).map_err(|e| {
        format!(
            "Failed to open symlink hop dir '{}' with O_NOFOLLOW: {}",
            dir.display(),
            e
        )
    })?;
    let dir_id = fstat_identity(&dir_fd)
        .map_err(|e| format!("Failed to fstat symlink hop dir '{}': {}", dir.display(), e))?;
    let euid = unsafe { libc::geteuid() } as u32;
    if !is_safe_intermediate_hop_dir(&dir_id, euid) {
        return Err(format!(
            "Symlink hop dir '{}' is writable or owned by current non-root user",
            dir.display()
        ));
    }
    Ok((dir.to_path_buf(), dir_fd))
}

#[cfg(unix)]
fn inspect_trusted_binary_in_dir(
    dir: &Path,
    bin_name: &str,
    trusted_dirs: &[PathBuf],
) -> Result<(PathBuf, EntityIdentity), ExecutableNormalizationError> {
    let initial_candidate = dir.join(bin_name);
    let mut current_dir = dir.to_path_buf();
    let mut current_name = std::ffi::OsString::from(bin_name);
    let mut hops = 0usize;

    loop {
        let in_trusted_dir = is_trusted_dir_match(&current_dir, trusted_dirs);
        let (resolved_dir, dir_fd) = if in_trusted_dir {
            resolve_canonical_trusted_dir(&current_dir, trusted_dirs).map_err(|reason| {
                ExecutableNormalizationError::UntrustedExecutablePath {
                    raw_token: initial_candidate.to_string_lossy().to_string(),
                    resolved_path: Some(current_dir.join(&current_name)),
                    reason,
                }
            })?
        } else {
            // An intermediate hop outside trusted_dirs (e.g. Debian/Ubuntu /etc/alternatives/which)
            // may only be traversed if its directory is non-world-writable and not owned by non-root euid.
            // Final regular files outside trusted_dirs are always rejected below.
            open_safe_intermediate_hop_dir(&current_dir).map_err(|reason| {
                ExecutableNormalizationError::SymlinkExecutable {
                    path: initial_candidate.clone(),
                    reason: format!(
                        "Executable symlink '{}' traverses unsafe directory: {}",
                        initial_candidate.display(),
                        reason
                    ),
                }
            })?
        };

        let candidate = resolved_dir.join(&current_name);
        let follow_symlink = |hops: &mut usize,
                              current_dir: &mut PathBuf,
                              current_name: &mut std::ffi::OsString| {
            if *hops >= MAX_EXEC_SYMLINK_HOPS {
                return Err(ExecutableNormalizationError::SymlinkExecutable {
                    path: initial_candidate.clone(),
                    reason: format!(
                        "Executable symlink '{}' exceeded max hop limit ({})",
                        initial_candidate.display(),
                        MAX_EXEC_SYMLINK_HOPS
                    ),
                });
            }
            let raw_target = std::fs::read_link(&candidate).map_err(|re| {
                ExecutableNormalizationError::SymlinkExecutable {
                    path: initial_candidate.clone(),
                    reason: format!(
                        "Failed to read executable symlink '{}': {}",
                        candidate.display(),
                        re
                    ),
                }
            })?;
            let next_path = normalize_lexical_join(&resolved_dir, &raw_target);
            let (Some(next_parent), Some(next_name)) = (next_path.parent(), next_path.file_name())
            else {
                return Err(ExecutableNormalizationError::SymlinkExecutable {
                    path: initial_candidate.clone(),
                    reason: format!(
                        "Executable symlink '{}' resolves to invalid path '{}'",
                        initial_candidate.display(),
                        next_path.display()
                    ),
                });
            };
            *current_dir = next_parent.to_path_buf();
            *current_name = next_name.to_os_string();
            *hops += 1;
            Ok(())
        };

        let exec_fd = match openat_entry_nofollow(&dir_fd, &current_name) {
            Ok(fd) => fd,
            Err(e) if e.raw_os_error() == Some(libc::ELOOP) => {
                follow_symlink(&mut hops, &mut current_dir, &mut current_name)?;
                continue;
            }
            Err(e) => {
                let err = if hops > 0 {
                    ExecutableNormalizationError::SymlinkExecutable {
                        path: initial_candidate.clone(),
                        reason: format!(
                            "Executable symlink '{}' target '{}' cannot be opened safely with O_NOFOLLOW: {}",
                            initial_candidate.display(),
                            candidate.display(),
                            e
                        ),
                    }
                } else {
                    ExecutableNormalizationError::UntrustedExecutablePath {
                        raw_token: candidate.to_string_lossy().to_string(),
                        resolved_path: Some(candidate.clone()),
                        reason: format!(
                            "Executable '{}' cannot be opened safely with O_NOFOLLOW: {}",
                            candidate.display(),
                            e
                        ),
                    }
                };
                return Err(err);
            }
        };

        let id = fstat_identity(&exec_fd).map_err(|e| {
            ExecutableNormalizationError::UntrustedExecutablePath {
                raw_token: candidate.to_string_lossy().to_string(),
                resolved_path: Some(candidate.clone()),
                reason: format!("Failed to fstat executable: {}", e),
            }
        })?;

        let fmt = id.mode & libc::S_IFMT;
        if fmt == libc::S_IFLNK {
            // On Linux, `openat(O_PATH | O_NOFOLLOW)` returns an fd for the symlink itself instead of `ELOOP`.
            follow_symlink(&mut hops, &mut current_dir, &mut current_name)?;
            continue;
        }
        if !in_trusted_dir {
            return Err(ExecutableNormalizationError::SymlinkExecutable {
                path: initial_candidate.clone(),
                reason: format!(
                    "Executable symlink '{}' resolves outside trusted system directories to '{}'",
                    initial_candidate.display(),
                    candidate.display()
                ),
            });
        }
        let is_reg = fmt == libc::S_IFREG;
        if !is_reg {
            return Err(ExecutableNormalizationError::UntrustedExecutablePath {
                raw_token: candidate.to_string_lossy().to_string(),
                resolved_path: Some(candidate.clone()),
                reason: format!("Executable '{}' is not a regular file", candidate.display()),
            });
        }
        if (id.mode & 0o111) == 0 {
            return Err(ExecutableNormalizationError::UntrustedExecutablePath {
                raw_token: candidate.to_string_lossy().to_string(),
                resolved_path: Some(candidate.clone()),
                reason: format!(
                    "Executable '{}' does not have execute permissions",
                    candidate.display()
                ),
            });
        }
        if (id.mode & 0o002) != 0 {
            return Err(ExecutableNormalizationError::UntrustedExecutablePath {
                raw_token: candidate.to_string_lossy().to_string(),
                resolved_path: Some(candidate.clone()),
                reason: format!("Executable '{}' is world-writable", candidate.display()),
            });
        }

        return Ok((candidate, id));
    }
}

#[cfg(unix)]
fn is_trusted_dir_match(path_dir: &Path, trusted_dirs: &[PathBuf]) -> bool {
    if trusted_dirs.iter().any(|t| t == path_dir) {
        return true;
    }
    if let Ok(meta) = std::fs::symlink_metadata(path_dir) {
        if meta.file_type().is_symlink() {
            if let Ok(canon) = std::fs::canonicalize(path_dir) {
                return trusted_dirs.iter().any(|t| {
                    std::fs::canonicalize(t)
                        .map(|ct| ct == canon)
                        .unwrap_or_else(|_| t == &canon)
                });
            }
        }
    }
    false
}

#[cfg(unix)]
fn resolve_system_git_core_alias(
    dir_path: &Path,
    exec_token: &str,
    trusted_dirs: &[PathBuf],
) -> Option<(PathBuf, EntityIdentity)> {
    if exec_token != "git" {
        return None;
    }
    if dir_path != Path::new("/usr/lib/git-core") && dir_path != Path::new("/usr/libexec/git-core")
    {
        return None;
    }
    let usr_bin = Path::new("/usr/bin");
    if !trusted_dirs.iter().any(|t| t == usr_bin) {
        return None;
    }

    let dir_fd = open_dir_nofollow(dir_path).ok()?;
    let dir_id = fstat_identity(&dir_fd).ok()?;
    let euid = unsafe { libc::geteuid() } as u32;
    if (dir_id.mode & 0o002) != 0 || (euid != 0 && dir_id.uid == euid) {
        return None;
    }

    let (trusted_path, trusted_id) =
        inspect_trusted_binary_in_dir(usr_bin, exec_token, trusted_dirs).ok()?;
    let candidate = dir_path.join(exec_token);
    if let Ok(canon) = std::fs::canonicalize(&candidate) {
        if canon == trusted_path {
            return Some((trusted_path, trusted_id));
        }
    }
    if let Ok(cand_fd) = openat_entry_nofollow(&dir_fd, OsStr::new(exec_token)) {
        if let Ok(cand_id) = fstat_identity(&cand_fd) {
            if cand_id.dev == trusted_id.dev && cand_id.ino == trusted_id.ino {
                return Some((trusted_path, trusted_id));
            }
        }
    }
    None
}

#[cfg(unix)]
fn entry_exists_as_executable_or_symlink(path: &Path) -> bool {
    let Ok(sym_meta) = std::fs::symlink_metadata(path) else {
        return false;
    };
    if sym_meta.file_type().is_symlink() {
        return true;
    }
    sym_meta.is_file() && (sym_meta.mode() & 0o111) != 0
}

/// Resolves, validates, and pins an `AgentSafe` allowlisted executable (`D-P0-06`).
///
/// - Rejects shell-only builtins (`cd`, `export`, `alias`, `eval`, etc.).
/// - Rejects user-local paths (`~/.local/bin/*`, `/home/*`, `/tmp/*`, relative `./*`) outside
///   `config.trusted_dirs`.
/// - Walks `config.path_env` in search order to detect `PATH` hijacking/shadowing before any
///   trusted system directory is reached.
/// - Opens the target binary with `O_NOFOLLOW` and pins `(st_dev, st_ino, size, mtime, mode, uid)`
///   plus `path_env_sha256`.
pub fn normalize_allowlisted_executable(
    exec_token: &str,
    allowlist: &[&str],
    config: &ExecutableResolutionConfig,
) -> Result<NormalizedExecutable, ExecutableNormalizationError> {
    if exec_token.is_empty() || has_control_or_nul(exec_token) {
        return Err(ExecutableNormalizationError::UntrustedExecutablePath {
            raw_token: exec_token.to_string(),
            resolved_path: None,
            reason: "Empty or control-character executable token".to_string(),
        });
    }

    let path_env_sha256 = config.path_env_sha256();

    if exec_token.contains('/') {
        let exec_path = Path::new(exec_token);
        if !exec_path.is_absolute()
            || exec_path
                .components()
                .any(|c| matches!(c, Component::ParentDir | Component::CurDir))
        {
            return Err(ExecutableNormalizationError::UntrustedExecutablePath {
                raw_token: exec_token.to_string(),
                resolved_path: Some(exec_path.to_path_buf()),
                reason: format!(
                    "Executable path '{}' is outside trusted system directories",
                    exec_token
                ),
            });
        }

        let Some(parent) = exec_path.parent() else {
            return Err(ExecutableNormalizationError::UntrustedExecutablePath {
                raw_token: exec_token.to_string(),
                resolved_path: Some(exec_path.to_path_buf()),
                reason: format!("Invalid executable path '{}'", exec_token),
            });
        };
        let Some(bin_name) = exec_path.file_name().and_then(|n| n.to_str()) else {
            return Err(ExecutableNormalizationError::UntrustedExecutablePath {
                raw_token: exec_token.to_string(),
                resolved_path: Some(exec_path.to_path_buf()),
                reason: format!("Invalid executable path '{}'", exec_token),
            });
        };

        if !config.trusted_dirs.iter().any(|t| t == parent) {
            return Err(ExecutableNormalizationError::UntrustedExecutablePath {
                raw_token: exec_token.to_string(),
                resolved_path: Some(exec_path.to_path_buf()),
                reason: format!(
                    "Executable path '{}' is outside trusted system directories",
                    exec_token
                ),
            });
        }

        if !allowlist.contains(&bin_name) {
            return Err(ExecutableNormalizationError::NonAllowlistedCommand {
                command: bin_name.to_string(),
            });
        }

        #[cfg(unix)]
        let (resolved_path, identity) =
            inspect_trusted_binary_in_dir(parent, bin_name, &config.trusted_dirs)?;
        #[cfg(not(unix))]
        let (resolved_path, identity) = (
            exec_path.to_path_buf(),
            EntityIdentity {
                dev: 0,
                ino: 0,
                size: 0,
                mtime_sec: 0,
                mtime_nsec: 0,
                mode: 0,
                uid: 0,
            },
        );

        return Ok(NormalizedExecutable {
            raw_token: exec_token.to_string(),
            command_name: bin_name.to_string(),
            resolved_path,
            identity,
            path_env_sha256,
        });
    }

    // Bare command name
    if SHELL_BUILTINS_EXCLUDED.contains(&exec_token) {
        return Err(ExecutableNormalizationError::ShellBuiltinExcluded {
            command: exec_token.to_string(),
        });
    }

    if !allowlist.contains(&exec_token) {
        return Err(ExecutableNormalizationError::NonAllowlistedCommand {
            command: exec_token.to_string(),
        });
    }

    if config.require_abs_exec_path {
        return Err(ExecutableNormalizationError::AbsExecPathRequired {
            command: exec_token.to_string(),
        });
    }

    let path_str = config.path_env.as_deref().unwrap_or("");
    for raw_entry in path_str.split(':') {
        // Empty entry or relative entry in PATH resolves via CWD (classic hijack vector)
        if raw_entry.is_empty() || !Path::new(raw_entry).is_absolute() {
            let cwd_candidate = if raw_entry.is_empty() {
                PathBuf::from(".").join(exec_token)
            } else {
                PathBuf::from(raw_entry).join(exec_token)
            };
            #[cfg(unix)]
            if entry_exists_as_executable_or_symlink(&cwd_candidate) {
                return Err(ExecutableNormalizationError::PathHijackDetected {
                    command: exec_token.to_string(),
                    untrusted_path: cwd_candidate,
                });
            }
            continue;
        }

        let dir_path = Path::new(raw_entry);
        #[cfg(unix)]
        if is_trusted_dir_match(dir_path, &config.trusted_dirs) {
            let candidate = dir_path.join(exec_token);
            if std::fs::symlink_metadata(&candidate).is_ok() {
                let (resolved_path, identity) =
                    inspect_trusted_binary_in_dir(dir_path, exec_token, &config.trusted_dirs)?;
                return Ok(NormalizedExecutable {
                    raw_token: exec_token.to_string(),
                    command_name: exec_token.to_string(),
                    resolved_path,
                    identity,
                    path_env_sha256,
                });
            }
        } else {
            let candidate = dir_path.join(exec_token);
            if entry_exists_as_executable_or_symlink(&candidate) {
                if let Some((resolved_path, identity)) =
                    resolve_system_git_core_alias(dir_path, exec_token, &config.trusted_dirs)
                {
                    return Ok(NormalizedExecutable {
                        raw_token: exec_token.to_string(),
                        command_name: exec_token.to_string(),
                        resolved_path,
                        identity,
                        path_env_sha256,
                    });
                }
                return Err(ExecutableNormalizationError::PathHijackDetected {
                    command: exec_token.to_string(),
                    untrusted_path: candidate,
                });
            }
        }
    }

    Err(ExecutableNormalizationError::NotFoundInPath {
        command: exec_token.to_string(),
    })
}

/// Re-verifies a previously pinned `NormalizedExecutable` against current `PATH` and filesystem state.
///
/// Detects:
/// - `PATH` environment swaps (digest mismatch or new shadowing binary in an earlier `PATH` entry)
/// - Executable replacement with a symlink (`ELOOP`)
/// - Executable inode / size / mtime / permission changes
pub fn verify_executable_unchanged(
    pinned: &NormalizedExecutable,
    allowlist: &[&str],
    config: &ExecutableResolutionConfig,
) -> Result<(), ExecutableNormalizationError> {
    let current_path_sha = config.path_env_sha256();
    if current_path_sha != pinned.path_env_sha256 {
        return Err(ExecutableNormalizationError::ExecutableToctouMismatch {
            reason: format!(
                "PATH changed after executable '{}' normalization (expected digest {}, got {})",
                pinned.raw_token, pinned.path_env_sha256, current_path_sha
            ),
            pattern: "path_hijack_detected",
        });
    }

    let fresh = normalize_allowlisted_executable(&pinned.raw_token, allowlist, config)?;
    if fresh.resolved_path != pinned.resolved_path {
        return Err(ExecutableNormalizationError::ExecutableToctouMismatch {
            reason: format!(
                "Executable '{}' resolved path changed from '{}' to '{}'",
                pinned.raw_token,
                pinned.resolved_path.display(),
                fresh.resolved_path.display()
            ),
            pattern: "exec_toctou_mismatch",
        });
    }
    if fresh.identity != pinned.identity {
        return Err(ExecutableNormalizationError::ExecutableToctouMismatch {
            reason: format!(
                "Executable '{}' binary identity changed (expected dev/ino ({}, {}), got ({}, {}))",
                pinned.resolved_path.display(),
                pinned.identity.dev,
                pinned.identity.ino,
                fresh.identity.dev,
                fresh.identity.ino
            ),
            pattern: "exec_toctou_mismatch",
        });
    }

    Ok(())
}

/// Pins any executable (including `AgentReview` binaries like `cargo` or user-local paths) for
/// Step 6.1 approval re-evaluation TOCTOU detection.
pub fn pin_any_executable(
    exec_token: &str,
    config: &ExecutableResolutionConfig,
) -> ExecutableIntegrityPin {
    let path_env_sha256 = config.path_env_sha256();
    let trimmed = exec_token.trim();
    if trimmed.is_empty() || has_control_or_nul(trimmed) {
        return ExecutableIntegrityPin {
            raw_token: trimmed.to_string(),
            resolved_path: None,
            identity: None,
            path_env_sha256,
        };
    }

    #[cfg(unix)]
    {
        let resolved = if trimmed.contains('/') {
            let p = PathBuf::from(trimmed);
            if p.is_absolute() && std::fs::symlink_metadata(&p).is_ok() {
                Some(p)
            } else {
                None
            }
        } else {
            let path_str = config.path_env.as_deref().unwrap_or("");
            let mut found = None;
            for raw_entry in path_str.split(':') {
                if raw_entry.is_empty() {
                    continue;
                }
                let candidate = Path::new(raw_entry).join(trimmed);
                if entry_exists_as_executable_or_symlink(&candidate) {
                    found = Some(candidate);
                    break;
                }
            }
            found
        };

        let identity = resolved.as_ref().and_then(|p| {
            let parent = p.parent()?;
            let name = p.file_name()?;
            let dir_fd = open_dir_nofollow(parent).ok()?;
            let entry_fd = openat_entry_nofollow(&dir_fd, name).ok()?;
            fstat_identity(&entry_fd).ok()
        });

        ExecutableIntegrityPin {
            raw_token: trimmed.to_string(),
            resolved_path: resolved,
            identity,
            path_env_sha256,
        }
    }

    #[cfg(not(unix))]
    {
        ExecutableIntegrityPin {
            raw_token: trimmed.to_string(),
            resolved_path: None,
            identity: None,
            path_env_sha256,
        }
    }
}

/// Verifies that a previously pinned general executable (`AgentReview` step) has not suffered a
/// `PATH` or binary swap between `create`, `approve`, and `consume_ticket`.
pub fn verify_any_executable_unchanged(
    pin: &ExecutableIntegrityPin,
    config: &ExecutableResolutionConfig,
) -> Result<(), String> {
    let current = pin_any_executable(&pin.raw_token, config);
    if current.path_env_sha256 != pin.path_env_sha256 {
        return Err(format!(
            "PATH changed for '{}' between approval steps",
            pin.raw_token
        ));
    }
    if current.resolved_path != pin.resolved_path {
        return Err(format!(
            "Resolved executable path changed for '{}': {:?} -> {:?}",
            pin.raw_token, pin.resolved_path, current.resolved_path
        ));
    }
    if current.identity != pin.identity {
        return Err(format!(
            "Executable binary identity changed for '{}' ({:?})",
            pin.raw_token, pin.resolved_path
        ));
    }
    Ok(())
}

/// Replaces only token 0 of `trimmed_cmd` with `resolved_exec_path`, preserving all argument
/// quoting and spacing verbatim without re-serializing (`D-P0-06`).
pub fn build_normalized_command_string(trimmed_cmd: &str, resolved_exec_path: &Path) -> String {
    let resolved_str = resolved_exec_path.to_string_lossy();
    match trimmed_cmd.find(' ') {
        Some(idx) => format!("{}{}", resolved_str, &trimmed_cmd[idx..]),
        None => resolved_str.to_string(),
    }
}

/// Checks whether a command argument list targets virtual FS or sensitive credentials lexically.
///
/// Used early in `evaluate_for_agent` so `AgentBlock` applies consistently even when metacharacters
/// or `CommandPolicy::Review` would otherwise short-circuit to `AgentReview`.
pub fn check_lexical_d_p0_08_block_targets<'a>(
    tokens: impl IntoIterator<Item = &'a str>,
) -> Option<PathNormalizationError> {
    for raw in tokens {
        if has_control_or_nul(raw) {
            return Some(PathNormalizationError::ControlChar {
                reason: "Control character or NUL in path argument".to_string(),
            });
        }
        let unquoted = raw.trim_matches(|c| c == '\'' || c == '"');
        let path_candidate = if let Some((_, rhs)) = unquoted.split_once('=') {
            if unquoted.starts_with('-') {
                rhs
            } else {
                unquoted
            }
        } else {
            unquoted
        };
        if path_candidate.is_empty() {
            continue;
        }
        if is_virtual_fs_path(Path::new(path_candidate)) {
            return Some(PathNormalizationError::VirtualFsTarget {
                reason: format!(
                    "Virtual filesystem target '{}' is forbidden under AgentBlock (D-P0-08)",
                    path_candidate
                ),
            });
        }
        if let Some(kind) = matches_sensitive_credential_path(path_candidate) {
            return Some(PathNormalizationError::SensitiveCredentialTarget {
                reason: format!(
                    "Sensitive credential target '{}' ({}) is forbidden under AgentBlock (D-P0-08)",
                    path_candidate, kind
                ),
            });
        }
    }
    None
}

#[cfg(unix)]
fn classify_symlink_target_for_d_p0_08(full_link_path: &Path) -> PathNormalizationError {
    // Try canonicalize first; if dangling, fall back to raw read_link inspection.
    if let Ok(canon) = std::fs::canonicalize(full_link_path) {
        if is_virtual_fs_path(&canon) {
            return PathNormalizationError::VirtualFsTarget {
                reason: format!(
                    "Symlink '{}' resolves to virtual filesystem '{}' (AgentBlock, D-P0-08)",
                    full_link_path.display(),
                    canon.display()
                ),
            };
        }
        if let Some(kind) = matches_sensitive_credential_path(&canon.to_string_lossy()) {
            return PathNormalizationError::SensitiveCredentialTarget {
                reason: format!(
                    "Symlink '{}' resolves to sensitive credential '{}' ({}) (AgentBlock, D-P0-08)",
                    full_link_path.display(),
                    canon.display(),
                    kind
                ),
            };
        }
    } else if let Ok(raw_target) = std::fs::read_link(full_link_path) {
        let joined_target = if raw_target.is_absolute() {
            raw_target
        } else if let Some(parent) = full_link_path.parent() {
            parent.join(raw_target)
        } else {
            raw_target
        };
        if is_virtual_fs_path(&joined_target) {
            return PathNormalizationError::VirtualFsTarget {
                reason: format!(
                    "Symlink '{}' points to virtual filesystem '{}' (AgentBlock, D-P0-08)",
                    full_link_path.display(),
                    joined_target.display()
                ),
            };
        }
        if let Some(kind) = matches_sensitive_credential_path(&joined_target.to_string_lossy()) {
            return PathNormalizationError::SensitiveCredentialTarget {
                reason: format!(
                    "Symlink '{}' points to sensitive credential '{}' ({}) (AgentBlock, D-P0-08)",
                    full_link_path.display(),
                    joined_target.display(),
                    kind
                ),
            };
        }
    }

    PathNormalizationError::SymlinkInPath {
        reason: format!(
            "Symlink component in path '{}' requires approval (D-P0-08)",
            full_link_path.display()
        ),
    }
}

#[cfg(unix)]
fn traverse_relative_no_follow(
    anchor: &WorkspaceAnchor,
    raw_arg: &str,
    rel: &Path,
) -> Result<VerifiedPathRecord, PathNormalizationError> {
    let root_fd = open_dir_nofollow(&anchor.canonical_path).map_err(|e| {
        if e.raw_os_error() == Some(libc::ELOOP) {
            PathNormalizationError::SymlinkInPath {
                reason: format!(
                    "Workspace root '{}' was replaced with a symlink",
                    anchor.canonical_path.display()
                ),
            }
        } else {
            PathNormalizationError::WorkspaceToctouMismatch {
                reason: format!(
                    "Failed to open anchored workspace '{}': {}",
                    anchor.canonical_path.display(),
                    e
                ),
            }
        }
    })?;
    let root_id =
        fstat_identity(&root_fd).map_err(|e| PathNormalizationError::WorkspaceToctouMismatch {
            reason: format!("Failed to fstat anchored workspace: {}", e),
        })?;
    if root_id.dev != anchor.dev || root_id.ino != anchor.ino {
        return Err(PathNormalizationError::WorkspaceToctouMismatch {
            reason: "Workspace root entity changed during path traversal (TOCTOU)".to_string(),
        });
    }
    if is_world_writable_unsticky_mode(root_id.mode) {
        return Err(PathNormalizationError::UnsafeWorldWritableDir {
            reason: format!(
                "Workspace root '{}' is world-writable without sticky bit (D-P0-08)",
                anchor.canonical_path.display()
            ),
        });
    }

    let components: Vec<&OsStr> = rel
        .components()
        .filter_map(|c| match c {
            Component::Normal(s) => Some(s),
            Component::CurDir => None,
            _ => None,
        })
        .collect();

    if components.is_empty() {
        return Ok(VerifiedPathRecord {
            raw_arg: raw_arg.to_string(),
            resolved_path: anchor.canonical_path.clone(),
            exists: true,
            is_dir: true,
            identity: Some(root_id),
            deepest_existing_ancestor: None,
        });
    }

    let mut curr_fd = root_fd;
    let mut curr_path = anchor.canonical_path.clone();
    let mut curr_id = root_id;

    for (idx, seg) in components.iter().enumerate() {
        let is_last = idx + 1 == components.len();
        curr_path.push(seg);

        let open_res = if is_last {
            openat_entry_nofollow(&curr_fd, seg)
        } else {
            openat_dir_nofollow(&curr_fd, seg)
        };

        match open_res {
            Ok(next_fd) => {
                let next_id = fstat_identity(&next_fd).map_err(|e| {
                    PathNormalizationError::PathToctouMismatch {
                        reason: format!("Failed to fstat '{}': {}", curr_path.display(), e),
                    }
                })?;

                let fmt = next_id.mode & libc::S_IFMT;
                if fmt == libc::S_IFLNK {
                    return Err(classify_symlink_target_for_d_p0_08(&curr_path));
                }
                if fmt == libc::S_IFCHR || fmt == libc::S_IFBLK {
                    return Err(PathNormalizationError::SpecialDeviceOrPipe {
                        reason: format!(
                            "Device file '{}' is forbidden under AgentBlock (D-P0-08)",
                            curr_path.display()
                        ),
                        is_block: true,
                    });
                }
                if fmt == libc::S_IFIFO || fmt == libc::S_IFSOCK {
                    return Err(PathNormalizationError::SpecialDeviceOrPipe {
                        reason: format!(
                            "FIFO/socket '{}' requires approval (D-P0-08)",
                            curr_path.display()
                        ),
                        is_block: false,
                    });
                }
                if is_world_writable_unsticky_mode(next_id.mode) && fmt == libc::S_IFDIR {
                    return Err(PathNormalizationError::UnsafeWorldWritableDir {
                        reason: format!(
                            "Directory '{}' is world-writable without sticky bit (D-P0-08)",
                            curr_path.display()
                        ),
                    });
                }

                if is_last {
                    let parent_ancestor = curr_path
                        .parent()
                        .map(Path::to_path_buf)
                        .unwrap_or_else(|| anchor.canonical_path.clone());
                    return Ok(VerifiedPathRecord {
                        raw_arg: raw_arg.to_string(),
                        resolved_path: curr_path,
                        exists: true,
                        is_dir: fmt == libc::S_IFDIR,
                        identity: Some(next_id),
                        deepest_existing_ancestor: Some((parent_ancestor, curr_id)),
                    });
                }

                curr_fd = next_fd;
                curr_id = next_id;
            }
            Err(e) => {
                let errno = e.raw_os_error();
                if errno == Some(libc::ELOOP) {
                    return Err(classify_symlink_target_for_d_p0_08(&curr_path));
                }
                if errno == Some(libc::ENOENT) {
                    let ancestor_path = curr_path
                        .parent()
                        .map(Path::to_path_buf)
                        .unwrap_or_else(|| anchor.canonical_path.clone());
                    let mut full_logical = anchor.canonical_path.clone();
                    for rem in &components {
                        full_logical.push(rem);
                    }
                    return Ok(VerifiedPathRecord {
                        raw_arg: raw_arg.to_string(),
                        resolved_path: full_logical,
                        exists: false,
                        is_dir: false,
                        identity: None,
                        deepest_existing_ancestor: Some((ancestor_path, curr_id)),
                    });
                }
                if errno == Some(libc::ENOTDIR) {
                    return Err(PathNormalizationError::OutsideWorkspace {
                        reason: format!(
                            "Non-directory intermediate component in '{}'",
                            curr_path.display()
                        ),
                    });
                }
                return Err(PathNormalizationError::OutsideWorkspace {
                    reason: format!(
                        "Cannot verify path '{}' safely via openat/O_NOFOLLOW: {}",
                        curr_path.display(),
                        e
                    ),
                });
            }
        }
    }

    unreachable!()
}

/// Returns `true` if `args` contains any path-like arguments requiring an anchored workspace.
pub fn args_contain_path_candidates(args: &[String]) -> bool {
    args.iter().any(|arg| {
        if arg.is_empty() {
            return false;
        }
        if arg.starts_with('-') {
            if let Some((_, rhs)) = arg.split_once('=') {
                return rhs.starts_with('/') || rhs.split('/').any(|s| s == "..");
            }
            return false;
        }
        true
    })
}

/// Normalizes and validates every path argument against `anchor` (and optional `cwd_anchor`)
/// per `D-P0-08`. Relative arguments are resolved anchored at `workspace_anchor` (starting from
/// `cwd_anchor.relative_to_workspace` when present).
pub fn check_workspace_paths_d_p0_08(
    args: &[String],
    anchor: Option<&WorkspaceAnchor>,
) -> Result<Vec<VerifiedPathRecord>, PathNormalizationError> {
    check_workspace_paths_d_p0_08_with_cwd(args, anchor, None)
}

/// Normalizes and validates every path argument against `anchor` and `cwd_anchor` per `D-P0-08` / Step 6.4.
pub fn check_workspace_paths_d_p0_08_with_cwd(
    args: &[String],
    anchor: Option<&WorkspaceAnchor>,
    cwd_anchor: Option<&CwdAnchor>,
) -> Result<Vec<VerifiedPathRecord>, PathNormalizationError> {
    if let Some(ws_anchor) = anchor {
        ws_anchor.verify_unchanged()?;
        if let Some(cwd_a) = cwd_anchor {
            cwd_a.verify_unchanged(ws_anchor)?;
        }
    }

    let mut records = Vec::new();

    for arg in args {
        if has_control_or_nul(arg) {
            return Err(PathNormalizationError::ControlChar {
                reason: "Control character or NUL in path argument".to_string(),
            });
        }

        // Check flag=path values as well if they look like absolute/traversal/sensitive paths
        if arg.starts_with('-') {
            if arg.split('/').any(|seg| seg == "..") {
                return Err(PathNormalizationError::ParentTraversal {
                    reason: format!(
                        "Parent directory traversal '..' in '{}' requires approval",
                        arg
                    ),
                });
            }
            if let Some((_, rhs)) = arg.split_once('=') {
                if !rhs.is_empty() {
                    if is_virtual_fs_path(Path::new(rhs)) {
                        return Err(PathNormalizationError::VirtualFsTarget {
                            reason: format!(
                                "Virtual filesystem target '{}' is forbidden under AgentBlock (D-P0-08)",
                                rhs
                            ),
                        });
                    }
                    if let Some(kind) = matches_sensitive_credential_path(rhs) {
                        return Err(PathNormalizationError::SensitiveCredentialTarget {
                            reason: format!(
                                "Sensitive credential target '{}' ({}) is forbidden under AgentBlock (D-P0-08)",
                                rhs, kind
                            ),
                        });
                    }
                    if rhs.starts_with('/') {
                        let Some(ws_anchor) = anchor else {
                            return Err(PathNormalizationError::OutsideWorkspace {
                                reason: format!(
                                    "Absolute path '{}' without bound workspace requires approval",
                                    rhs
                                ),
                            });
                        };
                        let rhs_path = Path::new(rhs);
                        let rel =
                            rhs_path
                                .strip_prefix(&ws_anchor.canonical_path)
                                .map_err(|_| PathNormalizationError::OutsideWorkspace {
                                    reason: format!("Path '{}' is outside workspace root", rhs),
                                })?;
                        #[cfg(unix)]
                        records.push(traverse_relative_no_follow(ws_anchor, rhs, rel)?);
                    }
                }
            }
            continue;
        }

        if arg.is_empty() {
            continue;
        }

        if arg.split('/').any(|seg| seg == "..") {
            return Err(PathNormalizationError::ParentTraversal {
                reason: format!(
                    "Parent directory traversal '..' in '{}' requires approval",
                    arg
                ),
            });
        }

        if is_virtual_fs_path(Path::new(arg)) {
            return Err(PathNormalizationError::VirtualFsTarget {
                reason: format!(
                    "Virtual filesystem target '{}' is forbidden under AgentBlock (D-P0-08)",
                    arg
                ),
            });
        }
        if let Some(kind) = matches_sensitive_credential_path(arg) {
            return Err(PathNormalizationError::SensitiveCredentialTarget {
                reason: format!(
                    "Sensitive credential target '{}' ({}) is forbidden under AgentBlock (D-P0-08)",
                    arg, kind
                ),
            });
        }

        if arg.starts_with('/') {
            let Some(ws_anchor) = anchor else {
                return Err(PathNormalizationError::OutsideWorkspace {
                    reason: format!(
                        "Absolute path '{}' without bound workspace requires approval",
                        arg
                    ),
                });
            };
            let arg_path = Path::new(arg);
            let rel = arg_path
                .strip_prefix(&ws_anchor.canonical_path)
                .map_err(|_| PathNormalizationError::OutsideWorkspace {
                    reason: format!("Path '{}' is outside workspace root", arg),
                })?;
            #[cfg(unix)]
            records.push(traverse_relative_no_follow(ws_anchor, arg, rel)?);
        } else if let Some(ws_anchor) = anchor {
            let rel = if let Some(cwd_a) = cwd_anchor {
                cwd_a.relative_to_workspace.join(arg)
            } else {
                PathBuf::from(arg)
            };
            #[cfg(unix)]
            records.push(traverse_relative_no_follow(ws_anchor, arg, &rel)?);
        }
    }

    Ok(records)
}

/// Checks a raw `cwd` path lexically (used when no on-disk `WorkspaceAnchor` exists or as pre-check).
pub fn check_cwd_lexical_boundary(
    raw_cwd: &Path,
    workspace_root: Option<&Path>,
) -> Result<(), PathNormalizationError> {
    let raw_str = raw_cwd.to_string_lossy();
    if has_control_or_nul(&raw_str) {
        return Err(PathNormalizationError::ControlChar {
            reason: "CWD contains control characters or NUL".to_string(),
        });
    }
    if is_virtual_fs_path(raw_cwd) {
        return Err(PathNormalizationError::VirtualFsTarget {
            reason: format!(
                "Virtual filesystem CWD '{}' is forbidden under AgentBlock (D-P0-08)",
                raw_cwd.display()
            ),
        });
    }
    if let Some(kind) = matches_sensitive_credential_path(&raw_str) {
        return Err(PathNormalizationError::SensitiveCredentialTarget {
            reason: format!(
                "Sensitive credential CWD '{}' ({}) is forbidden under AgentBlock (D-P0-08)",
                raw_cwd.display(),
                kind
            ),
        });
    }
    if raw_cwd
        .components()
        .any(|c| matches!(c, Component::ParentDir))
    {
        return Err(PathNormalizationError::ParentTraversal {
            reason: format!(
                "Parent directory traversal '..' in CWD '{}' requires approval",
                raw_cwd.display()
            ),
        });
    }
    if let Ok(canon) = std::fs::canonicalize(raw_cwd) {
        if is_virtual_fs_path(&canon) {
            return Err(PathNormalizationError::VirtualFsTarget {
                reason: format!(
                    "CWD '{}' resolves to virtual filesystem '{}' (AgentBlock, D-P0-08)",
                    raw_cwd.display(),
                    canon.display()
                ),
            });
        }
        if let Some(kind) = matches_sensitive_credential_path(&canon.to_string_lossy()) {
            return Err(PathNormalizationError::SensitiveCredentialTarget {
                reason: format!(
                    "CWD '{}' resolves to sensitive credential '{}' ({}) (AgentBlock, D-P0-08)",
                    raw_cwd.display(),
                    canon.display(),
                    kind
                ),
            });
        }
    }
    if raw_cwd.is_absolute() {
        let Some(ws) = workspace_root else {
            return Err(PathNormalizationError::CwdWithoutWorkspace {
                reason: format!(
                    "CWD '{}' without an anchored workspace_root requires approval",
                    raw_cwd.display()
                ),
            });
        };
        if !raw_cwd.starts_with(ws) {
            return Err(PathNormalizationError::CwdOutsideWorkspace {
                reason: format!(
                    "CWD '{}' is outside workspace root '{}'",
                    raw_cwd.display(),
                    ws.display()
                ),
            });
        }
    }
    Ok(())
}

fn boundary_verdict_from_err(err: PathNormalizationError) -> WorkspaceBoundaryVerdict {
    let (is_block, reason, pat) = err.into_action_reason_pattern();
    WorkspaceBoundaryVerdict {
        decision: if is_block {
            BoundaryDecision::AgentBlock
        } else {
            BoundaryDecision::AgentReview
        },
        reason,
        matched_pattern: Some(pat.to_string()),
        workspace_anchor: None,
        cwd_anchor: None,
        verified_paths: Vec::new(),
    }
}

/// Shared Step 6.4 workspace + CWD + argument-path boundary evaluator used by Step 1.8 / 6.3
/// (`CommandPolicy::evaluate_for_agent*`) and Step 6.1 (`ApprovalRequest`).
pub fn evaluate_workspace_boundary(
    args: &[String],
    ctx: &AgentNormalizationContext<'_>,
) -> WorkspaceBoundaryVerdict {
    let owned_ws_anchor: Option<WorkspaceAnchor>;
    let active_ws_anchor: Option<&WorkspaceAnchor> = if let Some(anchor) = ctx.workspace_anchor {
        if let Err(err) = anchor.verify_unchanged() {
            return boundary_verdict_from_err(err);
        }
        Some(anchor)
    } else if let Some(root) = ctx.workspace_root {
        match WorkspaceAnchor::pin(root) {
            Ok(anchor) => {
                owned_ws_anchor = Some(anchor);
                owned_ws_anchor.as_ref()
            }
            Err(PathNormalizationError::WorkspaceNotFound { .. }) => None,
            Err(err) => return boundary_verdict_from_err(err),
        }
    } else {
        None
    };

    let owned_cwd_anchor: Option<CwdAnchor>;
    let active_cwd_anchor: Option<&CwdAnchor> = if let Some(cwd_a) = ctx.cwd_anchor {
        let Some(ws_a) = active_ws_anchor else {
            return boundary_verdict_from_err(PathNormalizationError::CwdWithoutWorkspace {
                reason: "Pinned CWD cannot be verified without an anchored workspace".to_string(),
            });
        };
        if let Err(err) = cwd_a.verify_unchanged(ws_a) {
            return boundary_verdict_from_err(err);
        }
        if let Some(raw_cwd) = ctx.cwd {
            if raw_cwd != cwd_a.raw_path && raw_cwd != cwd_a.canonical_path {
                match CwdAnchor::pin_under_workspace(ws_a, raw_cwd) {
                    Ok(moved) if moved.dev == cwd_a.dev && moved.ino == cwd_a.ino => {}
                    Ok(_) => {
                        return boundary_verdict_from_err(
                            PathNormalizationError::CwdToctouMismatch {
                                reason: format!(
                                    "CWD changed from '{}' to '{}' during evaluation/execution",
                                    cwd_a.canonical_path.display(),
                                    raw_cwd.display()
                                ),
                            },
                        );
                    }
                    Err(err) => return boundary_verdict_from_err(err),
                }
            }
        }
        Some(cwd_a)
    } else if let Some(raw_cwd) = ctx.cwd {
        if let Some(ws_a) = active_ws_anchor {
            match CwdAnchor::pin_under_workspace(ws_a, raw_cwd) {
                Ok(ca) => {
                    owned_cwd_anchor = Some(ca);
                    owned_cwd_anchor.as_ref()
                }
                Err(err) => return boundary_verdict_from_err(err),
            }
        } else {
            if let Err(err) = check_cwd_lexical_boundary(raw_cwd, ctx.workspace_root) {
                return boundary_verdict_from_err(err);
            }
            None
        }
    } else {
        None
    };

    let verified_paths =
        match check_workspace_paths_d_p0_08_with_cwd(args, active_ws_anchor, active_cwd_anchor) {
            Ok(records) => records,
            Err(err) => return boundary_verdict_from_err(err),
        };

    WorkspaceBoundaryVerdict {
        decision: BoundaryDecision::Allowed,
        reason: "Workspace and CWD boundaries verified under D-P0-08".to_string(),
        matched_pattern: None,
        workspace_anchor: active_ws_anchor.cloned(),
        cwd_anchor: active_cwd_anchor.cloned(),
        verified_paths,
    }
}

/// Re-verifies previously pinned `VerifiedPathRecord`s against `anchor` to detect TOCTOU
/// symlink swaps or inode replacements (`D-P0-08`).
pub fn verify_path_records_unchanged(
    anchor: &WorkspaceAnchor,
    prior_records: &[VerifiedPathRecord],
) -> Result<(), PathNormalizationError> {
    anchor.verify_unchanged()?;

    for prior in prior_records {
        let rel_buf: PathBuf;
        let rel = if prior.resolved_path.starts_with(&anchor.canonical_path) {
            prior
                .resolved_path
                .strip_prefix(&anchor.canonical_path)
                .map_err(|_| PathNormalizationError::PathToctouMismatch {
                    reason: format!(
                        "Path '{}' no longer falls under anchored workspace '{}'",
                        prior.raw_arg,
                        anchor.canonical_path.display()
                    ),
                })?
        } else if Path::new(&prior.raw_arg).is_absolute() {
            Path::new(&prior.raw_arg)
                .strip_prefix(&anchor.canonical_path)
                .map_err(|_| PathNormalizationError::PathToctouMismatch {
                    reason: format!(
                        "Path '{}' no longer falls under anchored workspace '{}'",
                        prior.raw_arg,
                        anchor.canonical_path.display()
                    ),
                })?
        } else {
            rel_buf = PathBuf::from(&prior.raw_arg);
            rel_buf.as_path()
        };

        #[cfg(unix)]
        let fresh = traverse_relative_no_follow(anchor, &prior.raw_arg, rel)?;
        #[cfg(not(unix))]
        let fresh = prior.clone();

        if fresh.exists != prior.exists {
            return Err(PathNormalizationError::PathToctouMismatch {
                reason: format!(
                    "Path '{}' existence changed after verification (was {}, now {})",
                    prior.raw_arg, prior.exists, fresh.exists
                ),
            });
        }
        if fresh.identity != prior.identity {
            return Err(PathNormalizationError::PathToctouMismatch {
                reason: format!(
                    "Path '{}' target entity changed after verification (TOCTOU detected)",
                    prior.raw_arg
                ),
            });
        }
        if !prior.exists && fresh.deepest_existing_ancestor != prior.deepest_existing_ancestor {
            return Err(PathNormalizationError::PathToctouMismatch {
                reason: format!(
                    "Ancestor directory of '{}' changed after verification (TOCTOU detected)",
                    prior.raw_arg
                ),
            });
        }
    }

    Ok(())
}

/// Re-verifies a pinned `WorkspaceBoundaryVerdict` (`WorkspaceAnchor`, `CwdAnchor`, and
/// `VerifiedPathRecord`s) against live state (`D-P0-08` / Step 6.4).
pub fn verify_workspace_boundary_unchanged(
    prior: &WorkspaceBoundaryVerdict,
    ctx: &AgentNormalizationContext<'_>,
) -> Result<(), PathNormalizationError> {
    if let Some(ws_a) = prior.workspace_anchor.as_ref() {
        ws_a.verify_unchanged()?;
        if let Some(ctx_ws) = ctx.workspace_anchor {
            if ctx_ws.canonical_path != ws_a.canonical_path
                || ctx_ws.dev != ws_a.dev
                || ctx_ws.ino != ws_a.ino
            {
                return Err(PathNormalizationError::WorkspaceToctouMismatch {
                    reason: "Workspace anchor changed between verification steps (TOCTOU)"
                        .to_string(),
                });
            }
        }
        if let Some(cwd_a) = prior.cwd_anchor.as_ref() {
            cwd_a.verify_unchanged(ws_a)?;
            if let Some(raw_cwd) = ctx.cwd {
                let fresh_cwd = CwdAnchor::pin_under_workspace(ws_a, raw_cwd)?;
                if fresh_cwd.dev != cwd_a.dev || fresh_cwd.ino != cwd_a.ino {
                    return Err(PathNormalizationError::CwdToctouMismatch {
                        reason: format!(
                            "CWD '{}' moved or changed to '{}' (TOCTOU detected)",
                            cwd_a.canonical_path.display(),
                            raw_cwd.display()
                        ),
                    });
                }
            }
        } else if let Some(raw_cwd) = ctx.cwd {
            CwdAnchor::pin_under_workspace(ws_a, raw_cwd)?;
        }
        if !prior.verified_paths.is_empty() {
            if ctx.same_run_created_paths.is_empty() {
                verify_path_records_unchanged(ws_a, &prior.verified_paths)?;
            } else {
                // D-P10-18: Exclude paths created by earlier consumed steps of the same run
                // (they are still strictly verified as regular non-symlink files during live
                // policy evaluation and file-write target verification).
                let remaining: Vec<VerifiedPathRecord> = prior
                    .verified_paths
                    .iter()
                    .filter(|r| {
                        !(!r.exists && ctx.same_run_created_paths.contains(&r.resolved_path))
                    })
                    .cloned()
                    .collect();
                if !remaining.is_empty() {
                    verify_path_records_unchanged(ws_a, &remaining)?;
                }
            }
        }
    } else if let Some(raw_cwd) = ctx.cwd {
        check_cwd_lexical_boundary(raw_cwd, ctx.workspace_root)?;
    }

    Ok(())
}

#[cfg(unix)]
fn open_verified_rel_components_from_workspace(
    anchor: &WorkspaceAnchor,
    cwd_anchor: Option<&CwdAnchor>,
    raw_path: &str,
    expect_dir: bool,
) -> Result<(OwnedFd, EntityIdentity, PathBuf), String> {
    let trimmed = raw_path.trim();
    if trimmed.is_empty() || has_control_or_nul(trimmed) {
        return Err("EACCES: Empty or control-character path is forbidden".to_string());
    }
    let p = Path::new(trimmed);
    if p.components().any(|c| matches!(c, Component::ParentDir)) {
        return Err(
            "EACCES: Parent directory traversal '..' is forbidden in investigation".to_string(),
        );
    }
    if is_virtual_fs_path(p) {
        return Err(
            "EACCES: Reading virtual/system directories (/proc, /sys, /dev) is forbidden"
                .to_string(),
        );
    }
    if let Some(kind) = matches_sensitive_credential_path(trimmed) {
        return Err(format!(
            "EACCES: Sensitive credential/env target ({}) is restricted in AgentSafe investigation",
            kind
        ));
    }

    anchor.verify_unchanged().map_err(|e| {
        let (_, reason, _) = e.into_action_reason_pattern();
        format!("EACCES: {reason}")
    })?;
    if let Some(cwd_a) = cwd_anchor {
        cwd_a.verify_unchanged(anchor).map_err(|e| {
            let (_, reason, _) = e.into_action_reason_pattern();
            format!("EACCES: {reason}")
        })?;
    }

    let rel: PathBuf = if p.is_absolute() {
        p.strip_prefix(&anchor.canonical_path)
            .map(|r| r.to_path_buf())
            .map_err(|_| {
                format!(
                    "EACCES: Target '{}' is outside bound workspace_root",
                    raw_path
                )
            })?
    } else if let Some(cwd_a) = cwd_anchor {
        cwd_a.relative_to_workspace.join(p)
    } else {
        p.to_path_buf()
    };

    let components: Vec<&OsStr> = rel
        .components()
        .filter_map(|c| match c {
            Component::Normal(s) => Some(s),
            Component::CurDir => None,
            _ => None,
        })
        .collect();

    let mut curr_fd = open_dir_nofollow(&anchor.canonical_path)
        .map_err(|e| format!("EACCES: Failed to open workspace root: {e}"))?;
    let mut curr_path = anchor.canonical_path.clone();

    if components.is_empty() {
        if !expect_dir {
            return Err("EACCES: Target is a directory, not a regular file".to_string());
        }
        let id = fstat_identity(&curr_fd)
            .map_err(|e| format!("EACCES: Failed to fstat workspace root: {e}"))?;
        return Ok((curr_fd, id, curr_path));
    }

    for (idx, seg) in components.iter().enumerate() {
        let is_last = idx + 1 == components.len();
        curr_path.push(seg);

        let c_name = CString::new(seg.as_bytes())
            .map_err(|_| "EACCES: NUL byte in path component".to_string())?;
        let flags = if !is_last || expect_dir {
            libc::O_RDONLY | libc::O_DIRECTORY | libc::O_NOFOLLOW | libc::O_CLOEXEC
        } else {
            libc::O_RDONLY | libc::O_NONBLOCK | libc::O_NOFOLLOW | libc::O_CLOEXEC
        };
        let raw_fd = unsafe { libc::openat(curr_fd.as_raw_fd(), c_name.as_ptr(), flags) };
        if raw_fd < 0 {
            let err = std::io::Error::last_os_error();
            if err.raw_os_error() == Some(libc::ELOOP) || openat_is_symlink(&curr_fd, seg) {
                return Err(format!(
                    "EACCES: Symlink component in path '{}' is forbidden in AgentSafe investigation (D-P0-08)",
                    raw_path
                ));
            }
            if err.raw_os_error() == Some(libc::ENOTDIR) {
                return Err(format!("EACCES: '{}' is not a directory", raw_path));
            }
            return Err(format!(
                "EACCES: Failed to open '{}' safely with openat/O_NOFOLLOW: {}",
                raw_path, err
            ));
        }
        let next_fd = unsafe { OwnedFd::from_raw_fd(raw_fd) };
        let next_id = fstat_identity(&next_fd)
            .map_err(|e| format!("EACCES: Failed to fstat '{}': {e}", raw_path))?;

        let fmt = next_id.mode & libc::S_IFMT;
        if fmt == libc::S_IFLNK {
            return Err(format!(
                "EACCES: Symlink component in path '{}' is forbidden in AgentSafe investigation (D-P0-08)",
                raw_path
            ));
        }
        if fmt == libc::S_IFDIR && is_world_writable_unsticky_mode(next_id.mode) {
            return Err(format!(
                "EACCES: Directory '{}' is world-writable without sticky bit (D-P0-08)",
                curr_path.display()
            ));
        }

        if is_last {
            if expect_dir && fmt != libc::S_IFDIR {
                return Err(format!("EACCES: '{}' is not a directory", raw_path));
            }
            if !expect_dir && fmt != libc::S_IFREG {
                return Err(format!("EACCES: '{}' is not a regular file", raw_path));
            }
            return Ok((next_fd, next_id, curr_path));
        }
        curr_fd = next_fd;
    }

    unreachable!()
}

/// Opens and reads up to `max_bytes` of a regular file strictly via `openat` + `O_NOFOLLOW` FD
/// inside `anchor` (and optional `cwd_anchor`), eliminating path-based TOCTOU (`D-P0-08`).
pub fn read_verified_workspace_file_nofollow(
    anchor: &WorkspaceAnchor,
    cwd_anchor: Option<&CwdAnchor>,
    raw_path: &str,
    max_bytes: usize,
) -> Result<(Vec<u8>, bool), String> {
    #[cfg(unix)]
    {
        let (fd, _id, _path) =
            open_verified_rel_components_from_workspace(anchor, cwd_anchor, raw_path, false)?;
        let file = std::fs::File::from(fd);
        let mut buf = Vec::new();
        file.take((max_bytes + 1) as u64)
            .read_to_end(&mut buf)
            .map_err(|e| format!("Failed to read verified file FD: {e}"))?;
        let truncated = buf.len() > max_bytes;
        if truncated {
            buf.truncate(max_bytes);
        }
        Ok((buf, truncated))
    }

    #[cfg(not(unix))]
    {
        let _ = (anchor, cwd_anchor, raw_path, max_bytes);
        Err("FD-based O_NOFOLLOW file reading requires Unix".to_string())
    }
}

/// Opens and lists a directory strictly via `openat` + `O_DIRECTORY | O_NOFOLLOW` + `fdopendir` +
/// `fstatat(..., AT_SYMLINK_NOFOLLOW)` inside `anchor` (`D-P0-08`).
pub fn read_verified_workspace_directory_nofollow(
    anchor: &WorkspaceAnchor,
    cwd_anchor: Option<&CwdAnchor>,
    raw_path: &str,
    show_hidden: bool,
    limit: usize,
) -> Result<(Vec<VerifiedDirEntry>, bool), String> {
    #[cfg(unix)]
    {
        let (dir_fd, _id, _path) =
            open_verified_rel_components_from_workspace(anchor, cwd_anchor, raw_path, true)?;
        let dup_fd = unsafe { libc::dup(dir_fd.as_raw_fd()) };
        if dup_fd < 0 {
            return Err(format!(
                "Failed to dup verified directory FD: {}",
                std::io::Error::last_os_error()
            ));
        }
        let dir_ptr = unsafe { libc::fdopendir(dup_fd) };
        if dir_ptr.is_null() {
            let err = std::io::Error::last_os_error();
            unsafe { libc::close(dup_fd) };
            return Err(format!("Failed to fdopendir verified FD: {err}"));
        }

        struct DirGuard(*mut libc::DIR);
        impl Drop for DirGuard {
            fn drop(&mut self) {
                unsafe {
                    libc::closedir(self.0);
                }
            }
        }
        let _guard = DirGuard(dir_ptr);

        let mut entries = Vec::new();
        loop {
            let entry_ptr = unsafe { libc::readdir(dir_ptr) };
            if entry_ptr.is_null() {
                break;
            }
            let c_name = unsafe { CStr::from_ptr((*entry_ptr).d_name.as_ptr()) };
            let Ok(name) = c_name.to_str() else {
                continue;
            };
            if name == "." || name == ".." {
                continue;
            }
            if !show_hidden && name.starts_with('.') {
                continue;
            }
            if name == ".git" {
                continue;
            }

            let mut st: libc::stat = unsafe { std::mem::zeroed() };
            let rc = unsafe {
                libc::fstatat(
                    dir_fd.as_raw_fd(),
                    c_name.as_ptr(),
                    &mut st,
                    libc::AT_SYMLINK_NOFOLLOW,
                )
            };
            if rc != 0 {
                continue;
            }
            let mode = st.st_mode;
            let fmt = mode & libc::S_IFMT;
            entries.push(VerifiedDirEntry {
                name: name.to_string(),
                is_dir: fmt == libc::S_IFDIR,
                is_symlink: fmt == libc::S_IFLNK,
                size: st.st_size.max(0) as u64,
            });
        }

        entries.sort_by(|a, b| {
            b.is_dir
                .cmp(&a.is_dir)
                .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
        });
        let has_more = entries.len() > limit;
        if has_more {
            entries.truncate(limit);
        }
        Ok((entries, has_more))
    }

    #[cfg(not(unix))]
    {
        let _ = (anchor, cwd_anchor, raw_path, show_hidden, limit);
        Err("FD-based O_NOFOLLOW directory reading requires Unix".to_string())
    }
}

/// Isolated temporary trusted-bin fixture for unit tests so policy/grammar/argv-schema
/// verification does not depend on host-installed packages or distro binary layout.
#[cfg(test)]
pub(crate) struct TestTrustedBinEnv {
    base: PathBuf,
    sys_bin: PathBuf,
}

#[cfg(test)]
impl TestTrustedBinEnv {
    pub fn new(allowlist: &[&str]) -> Self {
        let base = std::env::temp_dir().join(format!(
            "waddle_test_sysbin_{}",
            uuid::Uuid::new_v4().simple()
        ));
        let sys_bin = base.join("sysbin");
        std::fs::create_dir_all(&sys_bin).expect("create test sysbin dir");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&base, std::fs::Permissions::from_mode(0o755))
                .expect("chmod test base dir");
            std::fs::set_permissions(&sys_bin, std::fs::Permissions::from_mode(0o755))
                .expect("chmod test sysbin dir");
        }
        for cmd in allowlist {
            let bin_path = sys_bin.join(cmd);
            std::fs::write(&bin_path, "#!/bin/sh\nexit 0\n").expect("write test stub bin");
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                std::fs::set_permissions(&bin_path, std::fs::Permissions::from_mode(0o755))
                    .expect("chmod test stub bin");
            }
        }
        Self { base, sys_bin }
    }

    pub fn normalization_context(&self) -> AgentNormalizationContext<'_> {
        AgentNormalizationContext {
            workspace_anchor: None,
            workspace_root: None,
            cwd_anchor: None,
            cwd: None,
            exec_config: ExecutableResolutionConfig::with_overrides(
                vec![self.sys_bin.clone()],
                Some(self.sys_bin.display().to_string()),
                false,
            ),
            allow_file_creation: false,
            allow_tee: false,
            home_dir: None,
            same_run_created_paths: BTreeSet::new(),
            locale: crate::messages::Locale::En,
        }
    }
}

#[cfg(test)]
impl Drop for TestTrustedBinEnv {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.base);
    }
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use crate::agent::types::AgentSafeCommand;
    use crate::agent_review::approval::{
        ApprovalModelError, ApprovalRequest, ApprovalRequestParams, ApprovalState,
    };
    use crate::command_policy::{AgentPolicyAction, CommandPolicy, AGENT_SAFE_INITIAL_ALLOWLIST};
    use std::os::unix::fs::PermissionsExt;

    fn make_dir_0755(path: &Path) {
        std::fs::create_dir_all(path).unwrap();
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o755)).unwrap();
    }

    fn make_exec_file(path: &Path, body: &str) {
        std::fs::write(path, body).unwrap();
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o755)).unwrap();
    }

    #[test]
    fn test_step6_2_executable_normalization_pins_entity_and_rejects_user_local_and_builtins() {
        let base =
            std::env::temp_dir().join(format!("waddle_s62_exec_{}", uuid::Uuid::new_v4().simple()));
        let sys_bin = base.join("sysbin");
        let local_bin = base.join("home_user/.local/bin");
        make_dir_0755(&base);
        make_dir_0755(&sys_bin);
        make_dir_0755(&base.join("home_user"));
        make_dir_0755(&base.join("home_user/.local"));
        make_dir_0755(&local_bin);

        let sys_ls = sys_bin.join("ls");
        make_exec_file(&sys_ls, "#!/bin/sh\necho sys_ls\n");
        let user_cargo = local_bin.join("cargo");
        make_exec_file(&user_cargo, "#!/bin/sh\necho user_cargo\n");
        let user_ls = local_bin.join("ls");
        make_exec_file(&user_ls, "#!/bin/sh\necho user_ls\n");

        // 1. Bare allowlisted command resolves to trusted system dir, preserves arg quoting verbatim, and pins inode
        let clean_cfg = ExecutableResolutionConfig::with_overrides(
            vec![sys_bin.clone()],
            Some(format!("{}", sys_bin.display())),
            false,
        );
        let ctx = AgentNormalizationContext {
            workspace_anchor: None,
            workspace_root: None,
            cwd_anchor: None,
            cwd: None,
            exec_config: clean_cfg.clone(),
            allow_file_creation: false,
            allow_tee: false,
            home_dir: None,
            same_run_created_paths: BTreeSet::new(),
            locale: crate::messages::Locale::En,
        };
        let eval = CommandPolicy::evaluate_for_agent_with_context("ls -la 'hello world'", &ctx);
        assert_eq!(eval.action, AgentPolicyAction::AgentSafe);
        assert_eq!(
            eval.normalized_command.as_deref(),
            Some(format!("{} -la 'hello world'", sys_ls.display()).as_str())
        );
        let pinned = eval
            .normalized_executable
            .as_ref()
            .expect("normalized_executable must be recorded");
        assert_eq!(pinned.resolved_path, sys_ls);
        assert_eq!(pinned.raw_token, "ls");
        assert_eq!(pinned.command_name, "ls");
        assert!(pinned.identity.ino != 0);
        assert_eq!(pinned.path_env_sha256, clean_cfg.path_env_sha256());

        // 2. Real system AgentSafeCommand records normalized_command + pinned /usr/bin/*
        let safe_cmd = AgentSafeCommand::try_new("ls -la 'hello world'", None).unwrap();
        assert_eq!(safe_cmd.as_str(), "ls -la 'hello world'");
        assert_eq!(
            safe_cmd.normalized_as_str(),
            "/usr/bin/ls -la 'hello world'"
        );
        assert_eq!(
            safe_cmd.normalized_executable().unwrap().resolved_path,
            PathBuf::from("/usr/bin/ls")
        );

        // 2b. Git hook PATH (/usr/lib/git-core ahead of /usr/bin) resolves cleanly to /usr/bin/git
        // when /usr/lib/git-core/git is a symlink or hardlink alias of /usr/bin/git; on distros
        // where they are distinct regular-file inodes (e.g. Ubuntu 24.04), fail-closed AgentReview applies.
        let git_core_git = Path::new("/usr/lib/git-core/git");
        let usr_bin_git = Path::new("/usr/bin/git");
        if git_core_git.exists() && usr_bin_git.is_file() {
            let is_alias = std::fs::canonicalize(git_core_git)
                .ok()
                .zip(std::fs::canonicalize(usr_bin_git).ok())
                .is_some_and(|(a, b)| a == b)
                || std::fs::symlink_metadata(git_core_git)
                    .ok()
                    .zip(std::fs::symlink_metadata(usr_bin_git).ok())
                    .is_some_and(|(a, b)| a.dev() == b.dev() && a.ino() == b.ino());
            let git_hook_cfg = ExecutableResolutionConfig::with_overrides(
                vec![PathBuf::from("/usr/bin"), PathBuf::from("/bin")],
                Some("/usr/lib/git-core:/usr/bin".to_string()),
                false,
            );
            let git_hook_ctx = AgentNormalizationContext {
                workspace_anchor: None,
                workspace_root: None,
                cwd_anchor: None,
                cwd: None,
                exec_config: git_hook_cfg,
                allow_file_creation: false,
                allow_tee: false,
                home_dir: None,
                same_run_created_paths: BTreeSet::new(),
                locale: crate::messages::Locale::En,
            };
            let git_eval =
                CommandPolicy::evaluate_for_agent_with_context("git status", &git_hook_ctx);
            if is_alias {
                assert_eq!(git_eval.action, AgentPolicyAction::AgentSafe);
                assert_eq!(
                    git_eval.normalized_command.as_deref(),
                    Some("/usr/bin/git status")
                );
                assert_eq!(
                    git_eval
                        .normalized_executable
                        .as_ref()
                        .unwrap()
                        .resolved_path,
                    PathBuf::from("/usr/bin/git")
                );
            } else {
                assert_eq!(git_eval.action, AgentPolicyAction::AgentReview);
                assert_eq!(
                    git_eval.matched_pattern.as_deref(),
                    Some("path_hijack_detected")
                );
            }
        }

        // 3. Shell-only builtins excluded (D-P0-06)
        for builtin in [
            "cd /tmp",
            "export FOO=bar",
            "alias ls=echo",
            "source ~/.bashrc",
        ] {
            let b_eval = CommandPolicy::evaluate_for_agent_with_context(builtin, &ctx);
            assert_ne!(
                b_eval.action,
                AgentPolicyAction::AgentSafe,
                "Builtin '{}' must never be AgentSafe",
                builtin
            );
        }

        // 4. User-local paths (~/.local/bin/cargo, ~/.local/bin/ls) are excluded (D-P0-06)
        for untrusted in [
            format!("{} --version", user_cargo.display()),
            format!("{} -la", user_ls.display()),
            "~/.local/bin/cargo --version".to_string(),
            "cargo --version".to_string(),
        ] {
            let u_eval = CommandPolicy::evaluate_for_agent_with_context(&untrusted, &ctx);
            assert_eq!(
                u_eval.action,
                AgentPolicyAction::AgentReview,
                "User-local or non-allowlisted '{}' must be AgentReview, got {:?}",
                untrusted,
                u_eval
            );
        }

        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn test_step6_2_path_hijack_and_binary_swap_detection() {
        let base = std::env::temp_dir().join(format!(
            "waddle_s62_hijack_{}",
            uuid::Uuid::new_v4().simple()
        ));
        let sys_bin = base.join("sysbin");
        let early_dir = base.join("early_user_bin");
        let ws = base.join("ws");
        make_dir_0755(&base);
        make_dir_0755(&sys_bin);
        make_dir_0755(&early_dir);
        make_dir_0755(&ws);

        let sys_cat = sys_bin.join("cat");
        make_exec_file(&sys_cat, "#!/bin/sh\necho real_cat\n");
        std::fs::write(ws.join("note.txt"), "hello").unwrap();

        let anchor = WorkspaceAnchor::pin(&ws).unwrap();

        // A. Initially early_dir is empty on PATH -> resolves cleanly to sys_bin/cat
        let path_before = format!("{}:{}", early_dir.display(), sys_bin.display());
        let cfg_before = ExecutableResolutionConfig::with_overrides(
            vec![sys_bin.clone()],
            Some(path_before.clone()),
            false,
        );
        let ctx_before = AgentNormalizationContext::with_anchor(&anchor, cfg_before);
        let eval_before =
            CommandPolicy::evaluate_for_agent_with_context("cat note.txt", &ctx_before);
        assert_eq!(eval_before.action, AgentPolicyAction::AgentSafe);

        // B. Attack 1: Drop a shadowing executable into early_dir (PATH hijack without changing PATH string!)
        let evil_cat = early_dir.join("cat");
        make_exec_file(&evil_cat, "#!/bin/sh\necho HIJACKED\n");
        let eval_drop = CommandPolicy::evaluate_for_agent_with_context("cat note.txt", &ctx_before);
        assert_eq!(eval_drop.action, AgentPolicyAction::AgentReview);
        assert_eq!(
            eval_drop.matched_pattern.as_deref(),
            Some("path_hijack_detected")
        );
        let reval_drop = CommandPolicy::revalidate_agent_evaluation_with_context(
            "cat note.txt",
            &eval_before,
            &ctx_before,
        );
        assert_eq!(reval_drop.action, AgentPolicyAction::AgentReview);
        assert_eq!(
            reval_drop.matched_pattern.as_deref(),
            Some("path_hijack_detected")
        );
        std::fs::remove_file(&evil_cat).unwrap();

        // C. Attack 2: Swap PATH variable order/contents -> detected via path_env_sha256
        let path_swapped = format!("{}:{}:/tmp", early_dir.display(), sys_bin.display());
        let cfg_swapped = ExecutableResolutionConfig::with_overrides(
            vec![sys_bin.clone()],
            Some(path_swapped),
            false,
        );
        let ctx_swapped = AgentNormalizationContext::with_anchor(&anchor, cfg_swapped);
        let reval_path_swap = CommandPolicy::revalidate_agent_evaluation_with_context(
            "cat note.txt",
            &eval_before,
            &ctx_swapped,
        );
        assert_eq!(reval_path_swap.action, AgentPolicyAction::AgentReview);
        assert_eq!(
            reval_path_swap.matched_pattern.as_deref(),
            Some("path_hijack_detected")
        );

        // D. Attack 3: Swap binary inode in-place inside trusted sys_bin -> detected via pinned (dev, ino)
        let replacement = base.join("replacement_cat");
        make_exec_file(&replacement, "#!/bin/sh\necho swapped_binary\n");
        std::fs::rename(&replacement, &sys_cat).unwrap();
        let reval_inode_swap = CommandPolicy::revalidate_agent_evaluation_with_context(
            "cat note.txt",
            &eval_before,
            &ctx_before,
        );
        assert_eq!(reval_inode_swap.action, AgentPolicyAction::AgentReview);
        assert_eq!(
            reval_inode_swap.matched_pattern.as_deref(),
            Some("exec_toctou_mismatch")
        );

        // E. Attack 4: Replace binary with symlink -> rejected via O_NOFOLLOW
        std::fs::remove_file(&sys_cat).unwrap();
        let outside_bin = base.join("outside_cat");
        make_exec_file(&outside_bin, "#!/bin/sh\necho symlink_target\n");
        std::os::unix::fs::symlink(&outside_bin, &sys_cat).unwrap();
        let eval_symlink_bin =
            CommandPolicy::evaluate_for_agent_with_context("cat note.txt", &ctx_before);
        assert_eq!(eval_symlink_bin.action, AgentPolicyAction::AgentReview);
        assert_eq!(
            eval_symlink_bin.matched_pattern.as_deref(),
            Some("symlink_executable")
        );
        assert!(matches!(
            verify_executable_unchanged(
                eval_before.normalized_executable.as_ref().unwrap(),
                AGENT_SAFE_INITIAL_ALLOWLIST,
                &ctx_before.exec_config
            ),
            Err(ExecutableNormalizationError::SymlinkExecutable { .. })
        ));

        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn test_step6_2_path_toctou_symlink_swap_and_virtual_or_sensitive_escalation() {
        let base = std::env::temp_dir().join(format!(
            "waddle_s62_toctou_{}",
            uuid::Uuid::new_v4().simple()
        ));
        let ws = base.join("ws");
        let sub = ws.join("sub");
        let outside = base.join("outside");
        make_dir_0755(&base);
        make_dir_0755(&ws);
        make_dir_0755(&sub);
        make_dir_0755(&outside);

        let target = sub.join("data.txt");
        std::fs::write(&target, "safe content\n").unwrap();
        let outside_plain = outside.join("other.txt");
        std::fs::write(&outside_plain, "outside\n").unwrap();
        let outside_env = outside.join(".env");
        std::fs::write(&outside_env, "API_KEY=123\n").unwrap();

        let anchor = WorkspaceAnchor::pin(&ws).unwrap();
        let ctx = AgentNormalizationContext::with_anchor(
            &anchor,
            ExecutableResolutionConfig::from_env(false),
        );

        // 1. Initial evaluation passes AgentSafe and pins target inode
        let initial = CommandPolicy::evaluate_for_agent_with_context("cat sub/data.txt", &ctx);
        assert_eq!(initial.action, AgentPolicyAction::AgentSafe);
        assert_eq!(initial.verified_paths.len(), 1);
        assert!(initial.verified_paths[0].exists);
        let pinned_ino = initial.verified_paths[0].identity.as_ref().unwrap().ino;
        assert_ne!(pinned_ino, 0);

        // 2. Replace target with a different regular file (new inode) -> TOCTOU detected
        std::fs::remove_file(&target).unwrap();
        let alt_file = outside.join("alt.txt");
        std::fs::write(&alt_file, "different inode\n").unwrap();
        std::fs::rename(&alt_file, &target).unwrap();
        let reval_inode = CommandPolicy::revalidate_agent_evaluation_with_context(
            "cat sub/data.txt",
            &initial,
            &ctx,
        );
        assert_eq!(reval_inode.action, AgentPolicyAction::AgentReview);
        assert_eq!(
            reval_inode.matched_pattern.as_deref(),
            Some("path_toctou_mismatch")
        );

        // 3. Swap target to symlink -> outside/other.txt -> AgentReview (symlink_in_path)
        std::fs::remove_file(&target).unwrap();
        std::os::unix::fs::symlink(&outside_plain, &target).unwrap();
        let reval_symlink = CommandPolicy::revalidate_agent_evaluation_with_context(
            "cat sub/data.txt",
            &initial,
            &ctx,
        );
        assert_eq!(reval_symlink.action, AgentPolicyAction::AgentReview);
        assert_eq!(
            reval_symlink.matched_pattern.as_deref(),
            Some("symlink_in_path")
        );

        // 4. Swap target to symlink -> outside/.env -> AgentBlock (D-P0-08 sensitive target)
        std::fs::remove_file(&target).unwrap();
        std::os::unix::fs::symlink(&outside_env, &target).unwrap();
        let reval_env_link = CommandPolicy::revalidate_agent_evaluation_with_context(
            "cat sub/data.txt",
            &initial,
            &ctx,
        );
        assert_eq!(reval_env_link.action, AgentPolicyAction::AgentBlock);
        assert_eq!(
            reval_env_link.matched_pattern.as_deref(),
            Some("sensitive_credential_target")
        );

        // 5. Swap target to symlink -> /proc/cpuinfo -> AgentBlock (D-P0-08 virtual FS)
        std::fs::remove_file(&target).unwrap();
        std::os::unix::fs::symlink("/proc/cpuinfo", &target).unwrap();
        let reval_proc_link = CommandPolicy::revalidate_agent_evaluation_with_context(
            "cat sub/data.txt",
            &initial,
            &ctx,
        );
        assert_eq!(reval_proc_link.action, AgentPolicyAction::AgentBlock);
        assert_eq!(
            reval_proc_link.matched_pattern.as_deref(),
            Some("virtual_fs_target")
        );

        // 6. Direct virtual FS & sensitive paths are AgentBlock
        for direct_block in [
            "cat /proc/self/environ",
            "ls /sys",
            "cat /dev/null",
            "cat .env",
        ] {
            let b = CommandPolicy::evaluate_for_agent_with_context(direct_block, &ctx);
            assert_eq!(
                b.action,
                AgentPolicyAction::AgentBlock,
                "Expected '{}' to be AgentBlock, got {:?}",
                direct_block,
                b
            );
        }

        // 7. World-writable unsticky directory inside workspace is excluded from AgentSafe
        let ww_dir = ws.join("ww_unsticky");
        make_dir_0755(&ww_dir);
        std::fs::set_permissions(&ww_dir, std::fs::Permissions::from_mode(0o777)).unwrap();
        std::fs::write(ww_dir.join("f.txt"), "x").unwrap();
        let ww_eval = CommandPolicy::evaluate_for_agent_with_context("cat ww_unsticky/f.txt", &ctx);
        assert_eq!(ww_eval.action, AgentPolicyAction::AgentReview);
        assert_eq!(
            ww_eval.matched_pattern.as_deref(),
            Some("unsafe_world_writable_dir")
        );

        // 8. Swap workspace_root itself -> WorkspaceAnchor detects (st_dev, st_ino) mismatch
        let ws_backup = base.join("ws_backup");
        std::fs::rename(&ws, &ws_backup).unwrap();
        make_dir_0755(&ws);
        make_dir_0755(&ws.join("sub"));
        std::fs::write(ws.join("sub/data.txt"), "safe content\n").unwrap();
        let reval_ws_swap = CommandPolicy::revalidate_agent_evaluation_with_context(
            "cat sub/data.txt",
            &initial,
            &ctx,
        );
        assert_eq!(reval_ws_swap.action, AgentPolicyAction::AgentReview);
        assert_eq!(
            reval_ws_swap.matched_pattern.as_deref(),
            Some("workspace_toctou_mismatch")
        );

        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn test_step6_2_shared_reevaluation_in_step6_1_approval_detects_swaps() {
        let base = std::env::temp_dir().join(format!(
            "waddle_s62_approval_{}",
            uuid::Uuid::new_v4().simple()
        ));
        let ws = base.join("ws");
        let outside = base.join("outside");
        let bin_dir = base.join("bin");
        make_dir_0755(&base);
        make_dir_0755(&ws);
        make_dir_0755(&outside);
        make_dir_0755(&bin_dir);

        let outside_ok = outside.join("readme.txt");
        let outside_env = outside.join(".env");
        std::fs::write(&outside_ok, "ok\n").unwrap();
        std::fs::write(&outside_env, "SECRET=1\n").unwrap();

        let link = ws.join("ext_link");
        std::os::unix::fs::symlink(&outside_ok, &link).unwrap();

        let custom_cat = bin_dir.join("cat");
        make_exec_file(&custom_cat, "#!/bin/sh\necho cat_v1\n");

        let cfg = ExecutableResolutionConfig::with_overrides(
            vec![PathBuf::from("/usr/bin")],
            Some(format!("{}:/usr/bin", bin_dir.display())),
            false,
        );
        let anchor = WorkspaceAnchor::pin(&ws).unwrap();
        let ctx = AgentNormalizationContext::with_anchor(&anchor, cfg.clone());

        // Case 1: Symlink initially points to safe outside file -> AgentReview -> ApprovalRequest Pending.
        // Then attacker retargets symlink to outside/.env before approve() -> BlockedPolicyCannotBeApproved!
        let params1 = ApprovalRequestParams {
            approval_id: "apr_s62_1".to_string(),
            run_id: "run_s62".to_string(),
            step_index: 1,
            session_id: "sess_s62".to_string(),
            pane_id: None,
            workspace_root: None,
            cwd: ws.to_string_lossy().to_string(),
            raw_command: "cat ext_link".to_string(),
            created_at_ms: 1_766_000_000_000,
            timeout_ms: Some(60_000),
        };
        let mut req1 = ApprovalRequest::create_with_context(params1, &ctx).unwrap();
        assert_eq!(req1.state, ApprovalState::Pending);
        assert!(req1.pinned_workspace_anchor.is_some());
        assert!(req1.pinned_executable_integrity.is_some());

        std::fs::remove_file(&link).unwrap();
        std::os::unix::fs::symlink(&outside_env, &link).unwrap();
        let err_block = req1
            .approve_with_context(1_766_000_001_000, None, &ctx)
            .unwrap_err();
        assert!(matches!(
            err_block,
            ApprovalModelError::BlockedPolicyCannotBeApproved { .. }
        ));

        // Restore safe symlink for next cases
        std::fs::remove_file(&link).unwrap();
        std::os::unix::fs::symlink(&outside_ok, &link).unwrap();

        // Case 2: Executable binary swapped between approve() and consume_ticket() -> NormalizationIntegrityViolation!
        let params2 = ApprovalRequestParams {
            approval_id: "apr_s62_2".to_string(),
            run_id: "run_s62".to_string(),
            step_index: 2,
            session_id: "sess_s62".to_string(),
            pane_id: None,
            workspace_root: None,
            cwd: ws.to_string_lossy().to_string(),
            raw_command: "cat ext_link".to_string(),
            created_at_ms: 1_766_000_000_000,
            timeout_ms: Some(60_000),
        };
        let mut req2 = ApprovalRequest::create_with_context(params2, &ctx).unwrap();
        let ticket2 = req2
            .approve_with_context(1_766_000_001_000, None, &ctx)
            .unwrap();

        let alt_cat = base.join("alt_cat");
        make_exec_file(&alt_cat, "#!/bin/sh\necho cat_v2\n");
        std::fs::rename(&alt_cat, &custom_cat).unwrap();
        let err_exec_swap = req2
            .consume_ticket_with_context(
                &ticket2,
                "run_s62",
                2,
                "cat ext_link",
                1_766_000_002_000,
                &ctx,
            )
            .unwrap_err();
        assert!(matches!(
            err_exec_swap,
            ApprovalModelError::NormalizationIntegrityViolation { .. }
        ));

        // Case 3: Workspace root swapped between create() and approve() -> NormalizationIntegrityViolation!
        let params3 = ApprovalRequestParams {
            approval_id: "apr_s62_3".to_string(),
            run_id: "run_s62".to_string(),
            step_index: 3,
            session_id: "sess_s62".to_string(),
            pane_id: None,
            workspace_root: None,
            cwd: ws.to_string_lossy().to_string(),
            raw_command: "cat ext_link".to_string(),
            created_at_ms: 1_766_000_000_000,
            timeout_ms: Some(60_000),
        };
        let mut req3 = ApprovalRequest::create_with_context(params3, &ctx).unwrap();
        let ws_old = base.join("ws_old");
        std::fs::rename(&ws, &ws_old).unwrap();
        make_dir_0755(&ws);
        std::os::unix::fs::symlink(&outside_ok, ws.join("ext_link")).unwrap();
        let err_ws_swap = req3
            .approve_with_context(1_766_000_001_000, None, &ctx)
            .unwrap_err();
        assert!(matches!(
            err_ws_swap,
            ApprovalModelError::NormalizationIntegrityViolation { .. }
        ));

        let _ = std::fs::remove_dir_all(&base);
    }

    #[cfg(unix)]
    #[test]
    fn test_step6_4_cwd_anchor_relative_resolution_and_escape_rejection() {
        let base = std::env::temp_dir().join(format!(
            "waddle_s64_cwd_rel_{}",
            uuid::Uuid::new_v4().simple()
        ));
        let ws = base.join("ws");
        let sub = ws.join("sub");
        let deep = sub.join("deep");
        let outside = base.join("outside");
        let outside_ssh = outside.join(".ssh");
        make_dir_0755(&base);
        make_dir_0755(&ws);
        make_dir_0755(&sub);
        make_dir_0755(&deep);
        make_dir_0755(&outside);
        make_dir_0755(&outside_ssh);

        let ok_file = sub.join("ok.txt");
        std::fs::write(&ok_file, "inside-sub\n").unwrap();
        let ws_root_file = ws.join("root.txt");
        std::fs::write(&ws_root_file, "inside-root\n").unwrap();
        let outside_file = outside.join("secret.txt");
        std::fs::write(&outside_file, "outside-secret\n").unwrap();

        let link_out = sub.join("link_out.txt");
        std::os::unix::fs::symlink(&outside_file, &link_out).unwrap();
        let sym_sub = ws.join("sym_sub");
        std::os::unix::fs::symlink(&outside, &sym_sub).unwrap();
        let sym_ssh = ws.join("sym_ssh");
        std::os::unix::fs::symlink(&outside_ssh, &sym_ssh).unwrap();
        let sym_proc = ws.join("sym_proc");
        std::os::unix::fs::symlink("/proc", &sym_proc).unwrap();

        let ws_anchor = WorkspaceAnchor::pin(&ws).unwrap();
        let cwd_anchor = CwdAnchor::pin_under_workspace(&ws_anchor, &sub).unwrap();
        assert_eq!(cwd_anchor.relative_to_workspace, PathBuf::from("sub"));
        assert_eq!(
            cwd_anchor.canonical_path,
            ws_anchor.canonical_path.join("sub")
        );

        let ctx = AgentNormalizationContext::with_workspace_and_cwd(
            &ws_anchor,
            &cwd_anchor,
            ExecutableResolutionConfig::from_env(false),
        );

        // 1. Relative file/dir inside pinned CWD resolves from workspace_root and yields AgentSafe
        let eval_cat = CommandPolicy::evaluate_for_agent_with_context("cat ok.txt", &ctx);
        assert_eq!(eval_cat.action, AgentPolicyAction::AgentSafe);
        assert_eq!(eval_cat.verified_paths.len(), 1);
        assert_eq!(
            eval_cat.verified_paths[0].resolved_path,
            ws_anchor.canonical_path.join("sub/ok.txt")
        );
        assert!(eval_cat.cwd_anchor.is_some());
        let reval_ok =
            CommandPolicy::revalidate_agent_evaluation_with_context("cat ok.txt", &eval_cat, &ctx);
        assert_eq!(reval_ok.action, AgentPolicyAction::AgentSafe);

        // `../root.txt` stays inside ws_anchor, but parent `..` traversal is still denied for AgentSafe!
        let eval_parent_in_ws =
            CommandPolicy::evaluate_for_agent_with_context("cat ../root.txt", &ctx);
        assert_eq!(eval_parent_in_ws.action, AgentPolicyAction::AgentReview);
        assert_eq!(
            eval_parent_in_ws.matched_pattern.as_deref(),
            Some("parent_traversal")
        );

        // 2. Listing `.` under verified CWD resolves to ws/sub and is AgentSafe
        let eval_ls = CommandPolicy::evaluate_for_agent_with_context("ls .", &ctx);
        assert_eq!(eval_ls.action, AgentPolicyAction::AgentSafe);
        assert_eq!(eval_ls.verified_paths.len(), 1);
        assert_eq!(
            eval_ls.verified_paths[0].resolved_path,
            ws_anchor.canonical_path.join("sub")
        );

        // 3. Relative escape out of workspace -> AgentReview
        let eval_escape =
            CommandPolicy::evaluate_for_agent_with_context("cat ../../outside/secret.txt", &ctx);
        assert_eq!(eval_escape.action, AgentPolicyAction::AgentReview);

        // 4. Symlink argument inside verified CWD -> AgentReview (symlink_in_path)
        let eval_symlink = CommandPolicy::evaluate_for_agent_with_context("cat link_out.txt", &ctx);
        assert_eq!(eval_symlink.action, AgentPolicyAction::AgentReview);
        assert!(matches!(
            eval_symlink.matched_pattern.as_deref(),
            Some("symlink_in_path") | Some("symlink_target_outside_workspace")
        ));

        // 5. Direct CwdAnchor::pin_under_workspace denials
        assert!(matches!(
            CwdAnchor::pin_under_workspace(&ws_anchor, &outside),
            Err(PathNormalizationError::CwdOutsideWorkspace { .. })
        ));
        assert!(matches!(
            CwdAnchor::pin_under_workspace(&ws_anchor, &sym_sub),
            Err(PathNormalizationError::CwdSymlinkInPath { .. })
        ));

        // 6. Symlink CWD resolving to sensitive credential or virtual FS -> AgentBlock
        let ctx_ssh = AgentNormalizationContext::with_workspace_and_cwd_paths(
            Some(&ws),
            Some(&sym_ssh),
            false,
        );
        let verdict_ssh = evaluate_workspace_boundary(&[], &ctx_ssh);
        assert_eq!(verdict_ssh.decision, BoundaryDecision::AgentBlock);
        assert_eq!(
            verdict_ssh.matched_pattern.as_deref(),
            Some("sensitive_credential_target")
        );

        let ctx_proc = AgentNormalizationContext::with_workspace_and_cwd_paths(
            Some(&ws),
            Some(&sym_proc),
            false,
        );
        let verdict_proc = evaluate_workspace_boundary(&[], &ctx_proc);
        assert_eq!(verdict_proc.decision, BoundaryDecision::AgentBlock);
        assert_eq!(
            verdict_proc.matched_pattern.as_deref(),
            Some("virtual_fs_target")
        );

        let _ = std::fs::remove_dir_all(&base);
    }

    #[cfg(unix)]
    #[test]
    fn test_step6_4_cwd_out_of_workspace_or_symlink_blocks_flag_only_agent_safe() {
        let base = std::env::temp_dir().join(format!(
            "waddle_s64_cwd_flags_{}",
            uuid::Uuid::new_v4().simple()
        ));
        let ws = base.join("ws");
        let outside = base.join("outside");
        make_dir_0755(&base);
        make_dir_0755(&ws);
        make_dir_0755(&outside);

        let sym_cwd = ws.join("sym_cwd");
        std::os::unix::fs::symlink(&outside, &sym_cwd).unwrap();
        let sym_proc = ws.join("sym_proc");
        std::os::unix::fs::symlink("/proc", &sym_proc).unwrap();

        // Flag-only command `ls -la` with CWD outside workspace -> AgentReview (NOT AgentSafe)
        let ctx_out = AgentNormalizationContext::with_workspace_and_cwd_paths(
            Some(&ws),
            Some(&outside),
            false,
        );
        let eval_out = CommandPolicy::evaluate_for_agent_with_context("ls -la", &ctx_out);
        assert_eq!(eval_out.action, AgentPolicyAction::AgentReview);
        assert_eq!(
            eval_out.matched_pattern.as_deref(),
            Some("cwd_outside_workspace")
        );

        // `pwd` with symlinked CWD -> AgentReview (NOT AgentSafe)
        let ctx_sym = AgentNormalizationContext::with_workspace_and_cwd_paths(
            Some(&ws),
            Some(&sym_cwd),
            false,
        );
        let eval_sym = CommandPolicy::evaluate_for_agent_with_context("pwd", &ctx_sym);
        assert_eq!(eval_sym.action, AgentPolicyAction::AgentReview);
        assert_eq!(
            eval_sym.matched_pattern.as_deref(),
            Some("cwd_symlink_in_path")
        );

        // `ls -la` with CWD symlinked to /proc -> AgentBlock
        let ctx_proc = AgentNormalizationContext::with_workspace_and_cwd_paths(
            Some(&ws),
            Some(&sym_proc),
            false,
        );
        let eval_proc = CommandPolicy::evaluate_for_agent_with_context("ls -la", &ctx_proc);
        assert_eq!(eval_proc.action, AgentPolicyAction::AgentBlock);
        assert_eq!(
            eval_proc.matched_pattern.as_deref(),
            Some("virtual_fs_target")
        );

        // CWD without bound workspace_root -> AgentReview (never AgentSafe)
        let ctx_no_ws =
            AgentNormalizationContext::with_workspace_and_cwd_paths(None, Some(&ws), false);
        let eval_no_ws = CommandPolicy::evaluate_for_agent_with_context("pwd", &ctx_no_ws);
        assert_eq!(eval_no_ws.action, AgentPolicyAction::AgentReview);

        let _ = std::fs::remove_dir_all(&base);
    }

    #[cfg(unix)]
    #[test]
    fn test_step6_4_cwd_toctou_swap_rejected_in_policy_and_approval() {
        let base = std::env::temp_dir().join(format!(
            "waddle_s64_cwd_toctou_{}",
            uuid::Uuid::new_v4().simple()
        ));
        let ws = base.join("ws");
        let sub = ws.join("sub");
        let sub_other = ws.join("sub_other");
        let sub_old = ws.join("sub_old");
        let outside = base.join("outside");
        make_dir_0755(&base);
        make_dir_0755(&ws);
        make_dir_0755(&sub);
        make_dir_0755(&sub_other);
        make_dir_0755(&outside);

        std::fs::write(sub.join("ok.txt"), "v1\n").unwrap();
        std::fs::write(sub_other.join("ok.txt"), "v2\n").unwrap();
        std::fs::write(outside.join("ext.txt"), "ext\n").unwrap();

        let ws_anchor = WorkspaceAnchor::pin(&ws).unwrap();
        let cwd_anchor = CwdAnchor::pin_under_workspace(&ws_anchor, &sub).unwrap();
        let exec_cfg = ExecutableResolutionConfig::from_env(false);
        let ctx = AgentNormalizationContext::with_workspace_and_cwd(
            &ws_anchor,
            &cwd_anchor,
            exec_cfg.clone(),
        );

        // 1. Revalidation in CommandPolicy fails if CWD directory is swapped mid-run
        let eval_safe = CommandPolicy::evaluate_for_agent_with_context("cat ok.txt", &ctx);
        assert_eq!(eval_safe.action, AgentPolicyAction::AgentSafe);
        assert!(eval_safe.cwd_anchor.is_some());

        std::fs::rename(&sub, &sub_old).unwrap();
        std::fs::rename(&sub_other, &sub).unwrap();
        let reval_swapped =
            CommandPolicy::revalidate_agent_evaluation_with_context("cat ok.txt", &eval_safe, &ctx);
        assert_eq!(reval_swapped.action, AgentPolicyAction::AgentReview);
        assert_eq!(
            reval_swapped.matched_pattern.as_deref(),
            Some("cwd_toctou_mismatch")
        );

        // 2. Step 6.1 ApprovalRequest: CWD swapped between create() and approve() -> NormalizationIntegrityViolation
        let sub2 = ws.join("sub2");
        let sub2_swap = ws.join("sub2_swap");
        let sub2_old = ws.join("sub2_old");
        make_dir_0755(&sub2);
        make_dir_0755(&sub2_swap);

        let ctx_create =
            AgentNormalizationContext::with_workspace_and_cwd_paths(Some(&ws), Some(&sub2), false);
        let params1 = ApprovalRequestParams {
            approval_id: "apr_s64_1".to_string(),
            run_id: "run_s64".to_string(),
            step_index: 1,
            session_id: "sess_s64".to_string(),
            pane_id: None,
            workspace_root: Some(ws.to_string_lossy().to_string()),
            cwd: sub2.to_string_lossy().to_string(),
            raw_command: "cat ../../outside/ext.txt".to_string(),
            created_at_ms: 1_766_000_000_000,
            timeout_ms: Some(60_000),
        };
        let mut req1 = ApprovalRequest::create_with_context(params1, &ctx_create).unwrap();
        assert_eq!(req1.state, ApprovalState::Pending);
        assert!(req1.pinned_cwd_anchor.is_some());
        assert_eq!(
            req1.boundary_verdict.as_ref().map(|v| v.decision),
            Some(BoundaryDecision::AgentReview)
        );

        std::fs::rename(&sub2, &sub2_old).unwrap();
        std::fs::rename(&sub2_swap, &sub2).unwrap();
        let err_approve = req1
            .approve_with_context(1_766_000_001_000, None, &ctx_create)
            .unwrap_err();
        assert!(matches!(
            err_approve,
            ApprovalModelError::NormalizationIntegrityViolation { .. }
        ));

        // 3. Step 6.1 ApprovalRequest: CWD replaced with symlink between approve() and consume_ticket()
        let sub3 = ws.join("sub3");
        make_dir_0755(&sub3);
        let ctx_sub3 =
            AgentNormalizationContext::with_workspace_and_cwd_paths(Some(&ws), Some(&sub3), false);
        let params2 = ApprovalRequestParams {
            approval_id: "apr_s64_2".to_string(),
            run_id: "run_s64".to_string(),
            step_index: 2,
            session_id: "sess_s64".to_string(),
            pane_id: None,
            workspace_root: Some(ws.to_string_lossy().to_string()),
            cwd: sub3.to_string_lossy().to_string(),
            raw_command: "cat ../../outside/ext.txt".to_string(),
            created_at_ms: 1_766_000_000_000,
            timeout_ms: Some(60_000),
        };
        let mut req2 = ApprovalRequest::create_with_context(params2, &ctx_sub3).unwrap();
        let ticket2 = req2
            .approve_with_context(1_766_000_001_000, None, &ctx_sub3)
            .unwrap();

        std::fs::remove_dir(&sub3).unwrap();
        std::os::unix::fs::symlink(&outside, &sub3).unwrap();
        let err_consume = req2
            .consume_ticket_with_context(
                &ticket2,
                "run_s64",
                2,
                "cat ../../outside/ext.txt",
                1_766_000_002_000,
                &ctx_sub3,
            )
            .unwrap_err();
        assert!(matches!(
            err_consume,
            ApprovalModelError::NormalizationIntegrityViolation { .. }
        ));

        let _ = std::fs::remove_dir_all(&base);
    }

    #[cfg(unix)]
    #[test]
    fn test_step6_4_investigation_nofollow_readers_and_cwd_boundary() {
        let base = std::env::temp_dir().join(format!(
            "waddle_s64_inv_nofollow_{}",
            uuid::Uuid::new_v4().simple()
        ));
        let ws = base.join("ws");
        let sub = ws.join("sub");
        let outside = base.join("outside");
        make_dir_0755(&base);
        make_dir_0755(&ws);
        make_dir_0755(&sub);
        make_dir_0755(&outside);

        std::fs::write(sub.join("notes.txt"), "hello-nofollow").unwrap();
        std::fs::write(outside.join("secret.txt"), "top-secret").unwrap();
        std::os::unix::fs::symlink(outside.join("secret.txt"), sub.join("sym_file.txt")).unwrap();
        std::os::unix::fs::symlink(&outside, sub.join("sym_dir")).unwrap();

        let ws_anchor = WorkspaceAnchor::pin(&ws).unwrap();
        let cwd_anchor = CwdAnchor::pin_under_workspace(&ws_anchor, &sub).unwrap();

        // Regular relative file read succeeds via openat + O_NOFOLLOW + fstat + File::from(fd)
        let (bytes, truncated) =
            read_verified_workspace_file_nofollow(&ws_anchor, Some(&cwd_anchor), "notes.txt", 1024)
                .unwrap();
        assert!(!truncated);
        assert_eq!(bytes, b"hello-nofollow");

        // Regular directory listing succeeds via openat + O_DIRECTORY + O_NOFOLLOW + fdopendir
        let (entries, dir_truncated) = read_verified_workspace_directory_nofollow(
            &ws_anchor,
            Some(&cwd_anchor),
            ".",
            true,
            50,
        )
        .unwrap();
        assert!(!dir_truncated);
        assert!(entries
            .iter()
            .any(|e| e.name == "notes.txt" && !e.is_dir && !e.is_symlink));
        assert!(entries
            .iter()
            .any(|e| e.name == "sym_file.txt" && e.is_symlink));

        // Symlink file & symlink directory targets are rejected with EACCES
        let err_file = read_verified_workspace_file_nofollow(
            &ws_anchor,
            Some(&cwd_anchor),
            "sym_file.txt",
            1024,
        )
        .unwrap_err();
        assert!(err_file.contains("EACCES"));

        let err_dir = read_verified_workspace_directory_nofollow(
            &ws_anchor,
            Some(&cwd_anchor),
            "sym_dir",
            true,
            50,
        )
        .unwrap_err();
        assert!(err_dir.contains("EACCES"));

        // Escape traversal rejected with EACCES
        let err_escape = read_verified_workspace_file_nofollow(
            &ws_anchor,
            Some(&cwd_anchor),
            "../../outside/secret.txt",
            1024,
        )
        .unwrap_err();
        assert!(err_escape.contains("EACCES"));

        let _ = std::fs::remove_dir_all(&base);
    }

    #[cfg(unix)]
    #[test]
    fn test_step9_2_trusted_symlink_chain_and_hop_safety() {
        let base =
            std::env::temp_dir().join(format!("waddle_s92_sym_{}", uuid::Uuid::new_v4().simple()));
        let sys_bin = base.join("sys_bin");
        let outside = base.join("outside");
        let hop_dir = base.join("alt_hop");
        make_dir_0755(&base);
        make_dir_0755(&sys_bin);
        make_dir_0755(&outside);
        make_dir_0755(&hop_dir);

        let which_real = sys_bin.join("which.debianutils");
        let ls_real = sys_bin.join("ls");
        let evil_real = outside.join("which.evil");
        make_exec_file(&which_real, "#!/bin/sh\necho which_ok\n");
        make_exec_file(&ls_real, "#!/bin/sh\necho ls_ok\n");
        make_exec_file(&evil_real, "#!/bin/sh\necho evil\n");

        let cfg = ExecutableResolutionConfig::with_overrides(
            vec![sys_bin.clone()],
            Some(sys_bin.to_string_lossy().to_string()),
            false,
        );
        let ctx = AgentNormalizationContext {
            workspace_anchor: None,
            workspace_root: None,
            cwd_anchor: None,
            cwd: None,
            exec_config: cfg.clone(),
            allow_file_creation: false,
            allow_tee: false,
            home_dir: None,
            same_run_created_paths: BTreeSet::new(),
            locale: crate::messages::Locale::En,
        };

        // 1. Direct check of intermediate hop dir safety helper (simulates root-owned /etc/alternatives)
        let root_0755 = EntityIdentity {
            dev: 1,
            ino: 1,
            size: 0,
            mtime_sec: 0,
            mtime_nsec: 0,
            mode: 0o040755,
            uid: 0,
        };
        let root_0777 = EntityIdentity {
            mode: 0o040777,
            ..root_0755
        };
        let user_0755 = EntityIdentity {
            uid: 1000,
            ..root_0755
        };
        assert!(is_safe_intermediate_hop_dir(&root_0755, 1000));
        assert!(!is_safe_intermediate_hop_dir(&root_0777, 1000));
        assert!(!is_safe_intermediate_hop_dir(&user_0755, 1000));
        assert!(is_safe_intermediate_hop_dir(&user_0755, 0));

        // 2. Trusted-dir symlink -> trusted regular file: AgentSafe, pinned to final regular file path
        let which_link = sys_bin.join("which");
        std::os::unix::fs::symlink("which.debianutils", &which_link).unwrap();
        let ok_eval = CommandPolicy::evaluate_execution_policy("which ls", &ctx);
        assert_eq!(ok_eval.action, AgentPolicyAction::AgentSafe, "{ok_eval:?}");
        let pinned_exec = ok_eval.normalized_executable.as_ref().unwrap();
        assert_eq!(pinned_exec.resolved_path, which_real);
        assert_eq!(
            ok_eval.normalized_command.as_deref(),
            Some(format!("{} ls", which_real.display()).as_str())
        );

        // 3. Repointing symlink to another trusted regular file triggers TOCTOU mismatch
        std::fs::remove_file(&which_link).unwrap();
        std::os::unix::fs::symlink(&ls_real, &which_link).unwrap();
        assert!(matches!(
            verify_executable_unchanged(pinned_exec, AGENT_SAFE_INITIAL_ALLOWLIST, &cfg),
            Err(ExecutableNormalizationError::ExecutableToctouMismatch {
                pattern: "exec_toctou_mismatch",
                ..
            })
        ));

        // 4. Symlink pointing outside trusted_dirs remains AgentReview (symlink_executable)
        std::fs::remove_file(&which_link).unwrap();
        std::os::unix::fs::symlink(&evil_real, &which_link).unwrap();
        let ext_eval = CommandPolicy::evaluate_execution_policy("which ls", &ctx);
        assert_eq!(ext_eval.action, AgentPolicyAction::AgentReview);
        assert_eq!(
            ext_eval.matched_pattern.as_deref(),
            Some("symlink_executable")
        );

        // 5. Symlink traversing an untrusted writable/user-owned intermediate dir remains AgentReview
        let hop_link = hop_dir.join("which");
        std::os::unix::fs::symlink(&which_real, &hop_link).unwrap();
        std::fs::remove_file(&which_link).unwrap();
        std::os::unix::fs::symlink(&hop_link, &which_link).unwrap();
        let hop_eval = CommandPolicy::evaluate_execution_policy("which ls", &ctx);
        assert_eq!(hop_eval.action, AgentPolicyAction::AgentReview);
        assert_eq!(
            hop_eval.matched_pattern.as_deref(),
            Some("symlink_executable")
        );

        // 6. Symlink loop exceeds hop limit and remains AgentReview
        let loop_b = sys_bin.join("which_b");
        std::fs::remove_file(&which_link).unwrap();
        std::os::unix::fs::symlink(&loop_b, &which_link).unwrap();
        std::os::unix::fs::symlink(&which_link, &loop_b).unwrap();
        let loop_eval = CommandPolicy::evaluate_execution_policy("which ls", &ctx);
        assert_eq!(loop_eval.action, AgentPolicyAction::AgentReview);
        assert_eq!(
            loop_eval.matched_pattern.as_deref(),
            Some("symlink_executable")
        );

        let _ = std::fs::remove_dir_all(&base);
    }
}
