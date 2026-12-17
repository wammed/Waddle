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
use std::ffi::{CString, OsStr};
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

/// Shared evaluation context for Step 1.8 and Step 6.1 normalization/re-evaluation.
#[derive(Debug, Clone)]
pub struct AgentNormalizationContext<'a> {
    pub workspace_anchor: Option<&'a WorkspaceAnchor>,
    pub workspace_root: Option<&'a Path>,
    pub exec_config: ExecutableResolutionConfig,
}

impl<'a> AgentNormalizationContext<'a> {
    pub fn from_workspace_path_opt(
        workspace_root: Option<&'a Path>,
        require_abs_exec_path: bool,
    ) -> Self {
        Self {
            workspace_anchor: None,
            workspace_root,
            exec_config: ExecutableResolutionConfig::from_env(require_abs_exec_path),
        }
    }

    pub fn with_anchor(anchor: &'a WorkspaceAnchor, exec_config: ExecutableResolutionConfig) -> Self {
        Self {
            workspace_anchor: Some(anchor),
            workspace_root: Some(anchor.canonical_path.as_path()),
            exec_config,
        }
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
            Self::UnsafeWorldWritableDir { reason } => {
                (false, reason, "unsafe_world_writable_dir")
            }
            Self::WorkspaceNotFound { reason } => (false, reason, "workspace_root_not_found"),
            Self::WorkspaceToctouMismatch { reason } => (false, reason, "workspace_toctou_mismatch"),
            Self::PathToctouMismatch { reason } => (false, reason, "path_toctou_mismatch"),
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
fn inspect_trusted_binary_in_dir(
    dir: &Path,
    bin_name: &str,
    trusted_dirs: &[PathBuf],
) -> Result<(PathBuf, EntityIdentity), ExecutableNormalizationError> {
    let (resolved_dir, dir_fd) =
        resolve_canonical_trusted_dir(dir, trusted_dirs).map_err(|reason| {
            ExecutableNormalizationError::UntrustedExecutablePath {
                raw_token: dir.join(bin_name).to_string_lossy().to_string(),
                resolved_path: Some(dir.join(bin_name)),
                reason,
            }
        })?;

    let exec_fd = openat_entry_nofollow(&dir_fd, OsStr::new(bin_name)).map_err(|e| {
        let candidate = resolved_dir.join(bin_name);
        if e.raw_os_error() == Some(libc::ELOOP) {
            ExecutableNormalizationError::SymlinkExecutable {
                path: candidate.clone(),
                reason: format!(
                    "Executable '{}' is a symbolic link and cannot be trusted for AgentSafe",
                    candidate.display()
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
        }
    })?;

    let id = fstat_identity(&exec_fd).map_err(|e| {
        ExecutableNormalizationError::UntrustedExecutablePath {
            raw_token: resolved_dir.join(bin_name).to_string_lossy().to_string(),
            resolved_path: Some(resolved_dir.join(bin_name)),
            reason: format!("Failed to fstat executable: {}", e),
        }
    })?;

    let fmt = id.mode & libc::S_IFMT;
    if fmt == libc::S_IFLNK {
        let candidate = resolved_dir.join(bin_name);
        return Err(ExecutableNormalizationError::SymlinkExecutable {
            path: candidate.clone(),
            reason: format!(
                "Executable '{}' is a symbolic link and cannot be trusted for AgentSafe",
                candidate.display()
            ),
        });
    }
    let is_reg = fmt == libc::S_IFREG;
    if !is_reg {
        return Err(ExecutableNormalizationError::UntrustedExecutablePath {
            raw_token: resolved_dir.join(bin_name).to_string_lossy().to_string(),
            resolved_path: Some(resolved_dir.join(bin_name)),
            reason: format!(
                "Executable '{}' is not a regular file",
                resolved_dir.join(bin_name).display()
            ),
        });
    }
    if (id.mode & 0o111) == 0 {
        return Err(ExecutableNormalizationError::UntrustedExecutablePath {
            raw_token: resolved_dir.join(bin_name).to_string_lossy().to_string(),
            resolved_path: Some(resolved_dir.join(bin_name)),
            reason: format!(
                "Executable '{}' does not have execute permissions",
                resolved_dir.join(bin_name).display()
            ),
        });
    }
    if (id.mode & 0o002) != 0 {
        return Err(ExecutableNormalizationError::UntrustedExecutablePath {
            raw_token: resolved_dir.join(bin_name).to_string_lossy().to_string(),
            resolved_path: Some(resolved_dir.join(bin_name)),
            reason: format!(
                "Executable '{}' is world-writable",
                resolved_dir.join(bin_name).display()
            ),
        });
    }

    Ok((resolved_dir.join(bin_name), id))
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
    if dir_path != Path::new("/usr/lib/git-core")
        && dir_path != Path::new("/usr/libexec/git-core")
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
                if is_world_writable_unsticky_mode(next_id.mode)
                    && fmt == libc::S_IFDIR
                {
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

/// Normalizes and validates every path argument against `anchor` per `D-P0-08`.
pub fn check_workspace_paths_d_p0_08(
    args: &[String],
    anchor: Option<&WorkspaceAnchor>,
) -> Result<Vec<VerifiedPathRecord>, PathNormalizationError> {
    if let Some(ws_anchor) = anchor {
        ws_anchor.verify_unchanged()?;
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
                        let rel = rhs_path.strip_prefix(&ws_anchor.canonical_path).map_err(|_| {
                            PathNormalizationError::OutsideWorkspace {
                                reason: format!("Path '{}' is outside workspace root", rhs),
                            }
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
            #[cfg(unix)]
            records.push(traverse_relative_no_follow(ws_anchor, arg, Path::new(arg))?);
        }
    }

    Ok(records)
}

/// Re-verifies previously pinned `VerifiedPathRecord`s against `anchor` to detect TOCTOU
/// symlink swaps or inode replacements (`D-P0-08`).
pub fn verify_path_records_unchanged(
    anchor: &WorkspaceAnchor,
    prior_records: &[VerifiedPathRecord],
) -> Result<(), PathNormalizationError> {
    anchor.verify_unchanged()?;

    for prior in prior_records {
        let rel = if Path::new(&prior.raw_arg).is_absolute() {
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
            Path::new(&prior.raw_arg)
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
        let base = std::env::temp_dir().join(format!(
            "waddle_s62_exec_{}",
            uuid::Uuid::new_v4().simple()
        ));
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
            exec_config: clean_cfg.clone(),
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
        assert_eq!(safe_cmd.normalized_as_str(), "/usr/bin/ls -la 'hello world'");
        assert_eq!(
            safe_cmd.normalized_executable().unwrap().resolved_path,
            PathBuf::from("/usr/bin/ls")
        );

        // 2b. Git hook PATH (/usr/lib/git-core ahead of /usr/bin) resolves cleanly to /usr/bin/git
        if Path::new("/usr/lib/git-core/git").exists() && Path::new("/usr/bin/git").is_file() {
            let git_hook_cfg = ExecutableResolutionConfig::with_overrides(
                vec![PathBuf::from("/usr/bin"), PathBuf::from("/bin")],
                Some("/usr/lib/git-core:/usr/bin".to_string()),
                false,
            );
            let git_hook_ctx = AgentNormalizationContext {
                workspace_anchor: None,
                workspace_root: None,
                exec_config: git_hook_cfg,
            };
            let git_eval = CommandPolicy::evaluate_for_agent_with_context("git status", &git_hook_ctx);
            assert_eq!(git_eval.action, AgentPolicyAction::AgentSafe);
            assert_eq!(
                git_eval.normalized_command.as_deref(),
                Some("/usr/bin/git status")
            );
            assert_eq!(
                git_eval.normalized_executable.as_ref().unwrap().resolved_path,
                PathBuf::from("/usr/bin/git")
            );
        }

        // 3. Shell-only builtins excluded (D-P0-06)
        for builtin in ["cd /tmp", "export FOO=bar", "alias ls=echo", "source ~/.bashrc"] {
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
        let eval_drop =
            CommandPolicy::evaluate_for_agent_with_context("cat note.txt", &ctx_before);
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
}
