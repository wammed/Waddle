//! Phase 5 Step 5.2: Deterministic rule-based Watchdog detection and classification.
//!
//! Design invariants (Phase 5 decisions, 2026-12-17):
//! - Passive & observational only (`D-C4`): never executes commands or mutates files.
//! - Zero-exit (`CompletedZero`) is NEVER treated as an anomaly regardless of output text.
//! - Everyday non-zero exits (exit code `1` general, `130`/SIGINT, `141`/SIGPIPE) and
//!   fixed-excluded commands without a fatal crash signal are `RecordOnly`.
//! - Fatal patterns are strictly limited to fatal signals (`128+n` excluding `130`/`141` and
//!   non-crash control signals), explicit crash/OOM/disk-full/runtime-panic signatures on
//!   non-zero exits, and AI server stoppage backed by `WatchdogServerHealthEvidence`.
//! - Exclusion lists remain fixed (`WatchdogExclusionMode::FixedDefault`); the config slot
//!   reserves type space only.

use crate::watchdog::events::{
    WatchdogCommandEvent, WatchdogExclusionConfigSlot, WatchdogExclusionMode,
    WatchdogServerHealthEvidence, WatchdogTerminationKind,
};
use serde::{Deserialize, Serialize};

/// POSIX signal number for SIGINT (`128 + 2 = 130`).
pub const BENIGN_SIGNAL_SIGINT: i32 = 2;
/// POSIX signal number for SIGPIPE (`128 + 13 = 141`).
pub const BENIGN_SIGNAL_SIGPIPE: i32 = 13;

/// Fatal POSIX signal numbers (`128 + n`) treated as `WatchdogClassificationTier::FatalPattern`.
///
/// Explicitly excludes `2` (`SIGINT` / 130) and `13` (`SIGPIPE` / 141), as well as
/// control/termination signals (`SIGHUP` 1, `SIGTERM` 15, `SIGALRM` 14, `SIGUSR1` 10,
/// `SIGUSR2` 12, job-control signals) which remain non-fatal (`ExplicitDiagnosis`).
pub const FATAL_SIGNAL_NUMBERS: &[i32] = &[
    3,  // SIGQUIT (131) - quit with core dump
    4,  // SIGILL  (132) - illegal instruction
    5,  // SIGTRAP (133) - trace/breakpoint trap
    6,  // SIGABRT (134) - abort / assertion / allocator corruption
    7,  // SIGBUS  (135) - bus error
    8,  // SIGFPE  (136) - floating-point / arithmetic exception
    9,  // SIGKILL (137) - killed (OOM killer or uncatchable kill)
    11, // SIGSEGV (139) - segmentation fault
    24, // SIGXCPU (152) - CPU time limit exceeded
    25, // SIGXFSZ (153) - file size limit exceeded
    31, // SIGSYS  (159) - bad system call / seccomp violation
];

/// Fixed single-word command exclusions (`WatchdogExclusionMode::FixedDefault`).
///
/// Commands where non-zero exits (e.g. `grep`/`diff` returning `1`) or error-like text in
/// output are normal terminal usage.
pub const FIXED_EXCLUDED_COMMANDS: &[&str] = &[
    "grep",
    "egrep",
    "fgrep",
    "rg",
    "ag",
    "ack",
    "find",
    "fd",
    "diff",
    "sdiff",
    "colordiff",
    "cmp",
    "cat",
    "echo",
    "printf",
    "less",
    "more",
    "head",
    "tail",
    "man",
    "test",
    "[",
    "[[",
    "true",
    "false",
];

/// Fixed two-word `<cmd> <subcmd>` exclusions (`WatchdogExclusionMode::FixedDefault`).
pub const FIXED_EXCLUDED_TWO_WORD_COMMANDS: &[(&str, &str)] = &[
    ("git", "log"),
    ("git", "diff"),
    ("git", "show"),
    ("git", "status"),
    ("git", "grep"),
];

const CRASH_OUTPUT_SIGNATURES: &[&str] = &[
    "Segmentation fault (core dumped)",
    "Segmentation fault",
    "Aborted (core dumped)",
    "Bus error (core dumped)",
    "Illegal instruction (core dumped)",
    "Floating point exception (core dumped)",
];

const OOM_OUTPUT_SIGNATURES: &[&str] = &[
    "Out of memory:",
    "Out of memory: Killed process",
    "oom-killer",
    "Cannot allocate memory",
];

const DISK_FULL_OUTPUT_SIGNATURES: &[&str] = &["No space left on device"];

const RUNTIME_FATAL_SIGNATURES: &[&str] =
    &["panic: runtime error:", "fatal error: ", "panicked at "];

const SERVER_STOPPED_OUTPUT_SIGNATURES: &[&str] = &[
    "connection refused",
    "econnrefused",
    "could not connect to ollama",
    "failed to connect to 127.0.0.1:11434",
    "failed to connect to 127.0.0.1:1234",
];

const AI_SERVER_ENDPOINT_HINTS: &[&str] = &["127.0.0.1:11434", "127.0.0.1:1234", "ollama"];

/// Three-tier deterministic classification outcome for a `WatchdogCommandEvent` (Step 5.2).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WatchdogClassificationTier {
    /// Normal completion, excluded non-fatal command, everyday non-zero (1 / 130 / 141),
    /// or unknown/inconsistent termination. Never triggers automatic diagnosis or alerts.
    RecordOnly,
    /// Non-fatal failure eligible for user-initiated explicit diagnosis (Step 5.6),
    /// without triggering automatic diagnosis or notification.
    ExplicitDiagnosis,
    /// Limited fatal pattern eligible for automatic Watchdog diagnosis/notification flow
    /// (subject to Step 5.3 deduplication and Step 5.4 diagnosis request generation).
    FatalPattern,
}

/// Enumerated fatal pattern categories recognized by Step 5.2.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum WatchdogFatalPattern {
    /// Fatal POSIX signal (`128 + n`, excluding `130`/SIGINT, `141`/SIGPIPE, and
    /// non-crash control signals).
    FatalSignal { signal: i32 },
    /// Process crash / core-dump signature observed alongside a non-zero exit.
    ProcessCrashSignature,
    /// Out-of-memory killer or allocation failure observed alongside a non-zero exit.
    OutOfMemory,
    /// Filesystem out-of-space failure (`No space left on device`) on a non-zero exit.
    DiskFull,
    /// Fatal runtime panic/error observed on a non-zero exit outside test-runner noise.
    RuntimeFatalPanic,
    /// Local AI server unavailability backed by `WatchdogServerHealthEvidence`.
    AiServerStopped,
}

/// Deterministic explanation of why an event received its `WatchdogClassificationTier`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum WatchdogClassificationReason {
    /// Exited with code `0` (`CompletedZero`); output strings are never treated as errors.
    CompletedZero,
    /// Termination status was unobserved or inconsistent (`Unknown`); never fabricated.
    UnknownTermination,
    /// User interrupt `SIGINT` (`130`, signal `2`).
    EverydaySigint,
    /// Broken pipe `SIGPIPE` (`141`, signal `13`).
    EverydaySigpipe,
    /// Command matched the fixed Watchdog exclusion list without a fatal crash signal.
    ExcludedCommand,
    /// Everyday general exit code `1` without a fatal crash/OOM/disk-full/panic signature.
    EverydayExitOne,
    /// Non-fatal OS signal (`SIGHUP`, `SIGTERM`, job-control, etc.).
    NonFatalSignal { signal: i32 },
    /// Non-zero exit code (`!= 0, != 1`, e.g. `2`, `101`, `126`, `127`, `255`) for explicit diagnosis.
    NonZeroExitForExplicitDiagnosis { code: i32 },
    /// Active command aborted on PTY exit without a final signal/exit code.
    ProcessAbortedForExplicitDiagnosis,
    /// Connection failure symptom observed without verified connection-check failure evidence.
    ServerStoppedUnverified,
    /// Matched a limited fatal pattern.
    MatchedFatalPattern { pattern: WatchdogFatalPattern },
}

/// Contextual inputs for Step 5.2 classification.
///
/// Kept side-effect-free: callers pass pre-observed config slot and connection-check evidence.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct WatchdogClassificationContext {
    #[serde(default)]
    pub exclusion_config: WatchdogExclusionConfigSlot,
    #[serde(default)]
    pub server_health: WatchdogServerHealthEvidence,
}

/// Deterministic classification result emitted by Step 5.2.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WatchdogClassification {
    pub tier: WatchdogClassificationTier,
    pub reason: WatchdogClassificationReason,
    pub fatal_pattern: Option<WatchdogFatalPattern>,
    pub matched_signature: Option<String>,
    pub excluded_command: Option<String>,
    pub server_stopped_claim_permitted: bool,
}

impl WatchdogClassification {
    fn record_only(
        reason: WatchdogClassificationReason,
        excluded_command: Option<String>,
        server_stopped_claim_permitted: bool,
    ) -> Self {
        Self {
            tier: WatchdogClassificationTier::RecordOnly,
            reason,
            fatal_pattern: None,
            matched_signature: None,
            excluded_command,
            server_stopped_claim_permitted,
        }
    }

    fn explicit_diagnosis(
        reason: WatchdogClassificationReason,
        server_stopped_claim_permitted: bool,
    ) -> Self {
        Self {
            tier: WatchdogClassificationTier::ExplicitDiagnosis,
            reason,
            fatal_pattern: None,
            matched_signature: None,
            excluded_command: None,
            server_stopped_claim_permitted,
        }
    }

    fn fatal(
        pattern: WatchdogFatalPattern,
        matched_signature: Option<String>,
        server_stopped_claim_permitted: bool,
    ) -> Self {
        Self {
            tier: WatchdogClassificationTier::FatalPattern,
            reason: WatchdogClassificationReason::MatchedFatalPattern { pattern },
            fatal_pattern: Some(pattern),
            matched_signature,
            excluded_command: None,
            server_stopped_claim_permitted,
        }
    }
}

/// Classifies a `WatchdogCommandEvent` deterministically using default context.
pub fn classify_command_event_default(event: &WatchdogCommandEvent) -> WatchdogClassification {
    classify_command_event(event, &WatchdogClassificationContext::default())
}

/// Classifies a `WatchdogCommandEvent` deterministically into `RecordOnly`,
/// `ExplicitDiagnosis`, or `FatalPattern`.
pub fn classify_command_event(
    event: &WatchdogCommandEvent,
    context: &WatchdogClassificationContext,
) -> WatchdogClassification {
    let server_stopped_permitted = context.server_health.permits_server_stopped_claim();

    // 1. Inconsistent or unobserved exit statuses must never fabricate errors.
    if event.inconsistent || matches!(event.termination, WatchdogTerminationKind::Unknown) {
        return WatchdogClassification::record_only(
            WatchdogClassificationReason::UnknownTermination,
            None,
            server_stopped_permitted,
        );
    }

    // 2. Normal completion (exit code 0) is NEVER an anomaly regardless of output text.
    if matches!(event.termination, WatchdogTerminationKind::CompletedZero) {
        return WatchdogClassification::record_only(
            WatchdogClassificationReason::CompletedZero,
            None,
            server_stopped_permitted,
        );
    }

    // 3. Benign everyday signals: SIGINT (130) and SIGPIPE (141).
    if let WatchdogTerminationKind::SignalExit { signal, .. } = event.termination {
        if signal == BENIGN_SIGNAL_SIGINT {
            return WatchdogClassification::record_only(
                WatchdogClassificationReason::EverydaySigint,
                None,
                server_stopped_permitted,
            );
        }
        if signal == BENIGN_SIGNAL_SIGPIPE {
            return WatchdogClassification::record_only(
                WatchdogClassificationReason::EverydaySigpipe,
                None,
                server_stopped_permitted,
            );
        }
        // 4. Fatal POSIX crash/abort/resource signals (128+n excluding 130/141/control).
        if is_fatal_signal(signal) {
            return WatchdogClassification::fatal(
                WatchdogFatalPattern::FatalSignal { signal },
                Some(format!("signal:{signal}")),
                server_stopped_permitted,
            );
        }
    }

    // 5. Fixed exclusion list (checked before output signatures and non-fatal signals
    //    so e.g. `diff` exiting 1 with crash text or `tail -f` killed by SIGTERM does not alarm).
    if let Some(excluded) =
        match_fixed_excluded_command(event.command_masked.as_deref(), &context.exclusion_config)
    {
        return WatchdogClassification::record_only(
            WatchdogClassificationReason::ExcludedCommand,
            Some(excluded.to_string()),
            server_stopped_permitted,
        );
    }

    // 6. Non-fatal OS signals (SIGHUP, SIGTERM, job-control, user signals).
    if let WatchdogTerminationKind::SignalExit { signal, .. } = event.termination {
        return WatchdogClassification::explicit_diagnosis(
            WatchdogClassificationReason::NonFatalSignal { signal },
            server_stopped_permitted,
        );
    }

    // 7. Limited fatal output patterns on non-excluded, non-zero / aborted commands.
    if let Some((pattern, signature)) = detect_fatal_output_pattern(
        event.command_masked.as_deref(),
        &event.output_masked,
        server_stopped_permitted,
    ) {
        return WatchdogClassification::fatal(
            pattern,
            Some(signature.to_string()),
            server_stopped_permitted,
        );
    }

    let mentions_server_stop = mentions_ai_server_connection_failure(
        event.command_masked.as_deref(),
        &event.output_masked,
    );

    // 8. Remaining non-zero exits and ProcessAborted.
    match event.termination {
        WatchdogTerminationKind::NonZeroExit { code: 1 } => {
            let reason = if mentions_server_stop && !server_stopped_permitted {
                WatchdogClassificationReason::ServerStoppedUnverified
            } else {
                WatchdogClassificationReason::EverydayExitOne
            };
            WatchdogClassification::record_only(reason, None, server_stopped_permitted)
        }
        WatchdogTerminationKind::NonZeroExit { code } => {
            WatchdogClassification::explicit_diagnosis(
                WatchdogClassificationReason::NonZeroExitForExplicitDiagnosis { code },
                server_stopped_permitted,
            )
        }
        WatchdogTerminationKind::ProcessAborted => WatchdogClassification::explicit_diagnosis(
            WatchdogClassificationReason::ProcessAbortedForExplicitDiagnosis,
            server_stopped_permitted,
        ),
        WatchdogTerminationKind::CompletedZero
        | WatchdogTerminationKind::SignalExit { .. }
        | WatchdogTerminationKind::Unknown => unreachable!("handled above"),
    }
}

/// Returns `true` when `signal` is in the enumerated fatal POSIX signal set.
pub fn is_fatal_signal(signal: i32) -> bool {
    FATAL_SIGNAL_NUMBERS.contains(&signal)
}

/// Matches a command string against the fixed Phase 5 exclusion list.
///
/// Phase 5 enforces `WatchdogExclusionMode::FixedDefault`; `extra_excluded_commands` in
/// `WatchdogExclusionConfigSlot` is intentionally ignored until a future configurable phase.
pub fn match_fixed_excluded_command(
    command_masked: Option<&str>,
    slot: &WatchdogExclusionConfigSlot,
) -> Option<&'static str> {
    let _mode: WatchdogExclusionMode = slot.mode;
    let cmd = command_masked?.trim();
    if cmd.is_empty() {
        return None;
    }

    let segment = last_command_segment(cmd);
    let (first, second) = extract_command_tokens(segment)?;

    if let Some(sub) = second {
        for &(base, subcmd) in FIXED_EXCLUDED_TWO_WORD_COMMANDS {
            if first == base && sub == subcmd {
                return Some(match (base, subcmd) {
                    ("git", "log") => "git log",
                    ("git", "diff") => "git diff",
                    ("git", "show") => "git show",
                    ("git", "status") => "git status",
                    ("git", "grep") => "git grep",
                    _ => base,
                });
            }
        }
    }

    FIXED_EXCLUDED_COMMANDS
        .iter()
        .copied()
        .find(|&excluded| first == excluded)
}

fn detect_fatal_output_pattern(
    command_masked: Option<&str>,
    output_masked: &str,
    server_stopped_permitted: bool,
) -> Option<(WatchdogFatalPattern, &'static str)> {
    if output_masked.is_empty() {
        return None;
    }

    for &sig in CRASH_OUTPUT_SIGNATURES {
        if output_masked.contains(sig) {
            return Some((WatchdogFatalPattern::ProcessCrashSignature, sig));
        }
    }

    for &sig in OOM_OUTPUT_SIGNATURES {
        if output_masked.contains(sig) {
            return Some((WatchdogFatalPattern::OutOfMemory, sig));
        }
    }

    for &sig in DISK_FULL_OUTPUT_SIGNATURES {
        if output_masked.contains(sig) {
            return Some((WatchdogFatalPattern::DiskFull, sig));
        }
    }

    if !is_test_runner_command(command_masked) {
        for &sig in RUNTIME_FATAL_SIGNATURES {
            if output_masked.contains(sig) {
                return Some((WatchdogFatalPattern::RuntimeFatalPanic, sig));
            }
        }
    }

    if server_stopped_permitted
        && mentions_ai_server_connection_failure(command_masked, output_masked)
    {
        return Some((
            WatchdogFatalPattern::AiServerStopped,
            "verified_ai_server_stopped",
        ));
    }

    None
}

fn mentions_ai_server_connection_failure(
    command_masked: Option<&str>,
    output_masked: &str,
) -> bool {
    let lower_out = output_masked.to_ascii_lowercase();
    let has_conn_failure = SERVER_STOPPED_OUTPUT_SIGNATURES
        .iter()
        .any(|sig| lower_out.contains(sig));
    if !has_conn_failure {
        return false;
    }
    let lower_cmd = command_masked.unwrap_or_default().to_ascii_lowercase();
    AI_SERVER_ENDPOINT_HINTS
        .iter()
        .any(|hint| lower_out.contains(hint) || lower_cmd.contains(hint))
}

fn is_test_runner_command(command_masked: Option<&str>) -> bool {
    let Some(cmd) = command_masked else {
        return false;
    };
    let segment = last_command_segment(cmd.trim());
    let Some((first, second)) = extract_command_tokens(segment) else {
        return false;
    };
    matches!(
        (first, second),
        ("cargo", Some("test" | "nextest"))
            | ("go", Some("test"))
            | ("pytest", _)
            | ("vitest", _)
            | ("jest", _)
            | ("npm" | "pnpm" | "yarn", Some("test"))
            | ("python" | "python3", Some("-m"))
    )
}

/// Returns the final top-level pipeline/compound segment while respecting quotes and escapes.
fn last_command_segment(cmd: &str) -> &str {
    let bytes = cmd.as_bytes();
    let mut in_single = false;
    let mut in_double = false;
    let mut escaped = false;
    let mut last_split_end = 0;
    let mut i = 0;

    while i < bytes.len() {
        let b = bytes[i];
        if escaped {
            escaped = false;
            i += 1;
            continue;
        }
        if !in_single && b == b'\\' {
            escaped = true;
            i += 1;
            continue;
        }
        if !in_double && b == b'\'' {
            in_single = !in_single;
            i += 1;
            continue;
        }
        if !in_single && b == b'"' {
            in_double = !in_double;
            i += 1;
            continue;
        }
        if !in_single && !in_double && (b == b';' || b == b'|' || b == b'&') {
            if (b == b'|' || b == b'&') && i + 1 < bytes.len() && bytes[i + 1] == b {
                i += 2;
            } else {
                i += 1;
            }
            last_split_end = i;
            continue;
        }
        i += 1;
    }

    let tail = cmd[last_split_end..].trim();
    if tail.is_empty() {
        cmd.trim()
    } else {
        tail
    }
}

/// Extracts `(basename(executable), next_non_flag_token)` after skipping leading `KEY=VAL` assignments.
fn extract_command_tokens(segment: &str) -> Option<(&str, Option<&str>)> {
    let mut iter = segment.split_whitespace().peekable();
    while let Some(&tok) = iter.peek() {
        if is_env_assignment(tok) {
            iter.next();
        } else {
            break;
        }
    }

    let first_raw = iter.next()?;
    let first = first_raw
        .rsplit('/')
        .next()
        .unwrap_or(first_raw)
        .trim_matches(|c| c == '\'' || c == '"');
    if first.is_empty() {
        return None;
    }

    let second = iter.find(|tok| !tok.starts_with('-') || *tok == "-m");
    Some((first, second))
}

fn is_env_assignment(token: &str) -> bool {
    let Some((name, _val)) = token.split_once('=') else {
        return false;
    };
    !name.is_empty()
        && name.bytes().enumerate().all(|(idx, b)| {
            (b == b'_' || b.is_ascii_alphabetic()) || (idx > 0 && b.is_ascii_digit())
        })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ai_backend::{BackendKind, ConnectionState};
    use crate::execution_types::{
        CommandOrigin, ExecutionSource, MeasurementProvenance, TrustLevel,
    };
    use crate::watchdog::events::WatchdogEventSourceKind;

    fn make_event(
        command: Option<&str>,
        termination: WatchdogTerminationKind,
        output: &str,
    ) -> WatchdogCommandEvent {
        let exit_code = match termination {
            WatchdogTerminationKind::CompletedZero => Some(0),
            WatchdogTerminationKind::NonZeroExit { code } => Some(code),
            WatchdogTerminationKind::SignalExit { raw_exit_code, .. } => raw_exit_code,
            WatchdogTerminationKind::ProcessAborted | WatchdogTerminationKind::Unknown => None,
        };
        WatchdogCommandEvent {
            event_id: "wd_test_1".to_string(),
            session_id: "sess-1".to_string(),
            pane_id: Some("pane-1".to_string()),
            terminal_id: "term-1".to_string(),
            command_id: Some("cmd-1".to_string()),
            request_id: None,
            run_id: None,
            source_kind: WatchdogEventSourceKind::PtyCommandLifecycle,
            execution_source: ExecutionSource::User,
            command_origin: Some(CommandOrigin::Osc633),
            command_masked: command.map(str::to_string),
            cwd: Some("/tmp".to_string()),
            termination,
            exit_code,
            trust: TrustLevel::Confirmed,
            provenance: Some(MeasurementProvenance::Osc),
            inconsistent: false,
            inconsistency_reason: None,
            output_masked: output.to_string(),
            output_truncated: false,
            occurred_at_ms: 1_700_000_000_000,
            duration_ms: Some(12),
        }
    }

    #[test]
    fn test_excluded_command_extraction_handles_paths_env_pipelines_and_subcommands() {
        let slot = WatchdogExclusionConfigSlot {
            mode: WatchdogExclusionMode::FixedDefault,
            extra_excluded_commands: vec!["cargo".to_string()],
        };

        assert_eq!(
            match_fixed_excluded_command(
                Some("LANG=C /usr/bin/grep -E 'error|fatal' app.log"),
                &slot
            ),
            Some("grep")
        );
        assert_eq!(
            match_fixed_excluded_command(Some("git --no-pager diff --quiet"), &slot),
            Some("git diff")
        );
        assert_eq!(
            match_fixed_excluded_command(Some("git log -n 5"), &slot),
            Some("git log")
        );
        assert_eq!(
            match_fixed_excluded_command(Some("cat log.txt | grep -i panic"), &slot),
            Some("grep")
        );
        // Pipeline ending in a non-excluded command must NOT be excluded just because it starts with `cat`
        assert_eq!(
            match_fixed_excluded_command(Some("cat data.json | jq '.items'"), &slot),
            None
        );
        // extra_excluded_commands is reserved for future configurability and ignored under FixedDefault
        assert_eq!(
            match_fixed_excluded_command(Some("cargo build"), &slot),
            None
        );
    }

    #[test]
    fn test_server_health_evidence_gates_server_stopped_classification() {
        let event = make_event(
            Some("curl -sf http://127.0.0.1:11434/api/tags"),
            WatchdogTerminationKind::NonZeroExit { code: 7 },
            "curl: (7) Failed to connect to 127.0.0.1 port 11434: Connection refused",
        );

        let unverified = classify_command_event(&event, &WatchdogClassificationContext::default());
        assert_eq!(
            unverified.tier,
            WatchdogClassificationTier::ExplicitDiagnosis
        );
        assert!(!unverified.server_stopped_claim_permitted);
        assert_ne!(
            unverified.fatal_pattern,
            Some(WatchdogFatalPattern::AiServerStopped)
        );

        let connected_ctx = WatchdogClassificationContext {
            exclusion_config: WatchdogExclusionConfigSlot::default(),
            server_health: WatchdogServerHealthEvidence::VerifiedByConnectionCheck {
                backend: BackendKind::Ollama,
                state: ConnectionState::Connected,
            },
        };
        let connected = classify_command_event(&event, &connected_ctx);
        assert_eq!(
            connected.tier,
            WatchdogClassificationTier::ExplicitDiagnosis
        );
        assert!(!connected.server_stopped_claim_permitted);

        let down_ctx = WatchdogClassificationContext {
            exclusion_config: WatchdogExclusionConfigSlot::default(),
            server_health: WatchdogServerHealthEvidence::VerifiedByConnectionCheck {
                backend: BackendKind::Ollama,
                state: ConnectionState::Disconnected,
            },
        };
        let down = classify_command_event(&event, &down_ctx);
        assert_eq!(down.tier, WatchdogClassificationTier::FatalPattern);
        assert_eq!(
            down.fatal_pattern,
            Some(WatchdogFatalPattern::AiServerStopped)
        );
        assert!(down.server_stopped_claim_permitted);

        // Even if server health check says Disconnected, a CompletedZero command is never fatal
        let ok_event = make_event(
            Some("echo 'Connection refused to 127.0.0.1:11434'"),
            WatchdogTerminationKind::CompletedZero,
            "Connection refused to 127.0.0.1:11434",
        );
        let ok_res = classify_command_event(&ok_event, &down_ctx);
        assert_eq!(ok_res.tier, WatchdogClassificationTier::RecordOnly);
        assert_eq!(ok_res.reason, WatchdogClassificationReason::CompletedZero);
    }

    #[test]
    fn test_classification_serde_roundtrip() {
        let ev = make_event(
            Some("./app"),
            WatchdogTerminationKind::SignalExit {
                signal: 11,
                raw_exit_code: Some(139),
            },
            "Segmentation fault (core dumped)",
        );
        let res = classify_command_event_default(&ev);
        let json = serde_json::to_string(&res).unwrap();
        let back: WatchdogClassification = serde_json::from_str(&json).unwrap();
        assert_eq!(back, res);
    }
}
