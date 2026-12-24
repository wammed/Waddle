//! Phase 5 Step 5.2: Labeled Watchdog false-positive & fatal regression corpus.
//!
//! Fixes the deterministic classification boundaries across:
//! 1. Normal / RecordOnly (false-positive regression: `CompletedZero` containing error words,
//!    `grep`/`diff`/`find`/`git diff` exit 1, Ctrl+C `130`, SIGPIPE `141`, general exit `1`,
//!    `Unknown`/inconsistent observations, unverified server connection errors).
//! 2. ExplicitDiagnosis (non-fatal failures eligible for user-initiated diagnosis without
//!    automatic alert: exit `126`/`127`/`2`/`101`/`7`/`255`, `SIGTERM` `143`, `SIGHUP` `129`,
//!    `ProcessAborted`).
//! 3. FatalPattern (limited fatal anomalies: fatal POSIX signals `128+n` excluding `130`/`141`
//!    and control signals, process crash signatures, OOM, disk full, runtime fatal panics,
//!    and connection-check-verified AI server stoppage).

use crate::ai_backend::{BackendKind, ConnectionState};
use crate::execution_types::{
    CommandOrigin, CommandRequest, CommandResult, CommandState, ExecutionRecord, ExecutionSource,
    FinalizeExecution, MeasurementProvenance, TerminalEvent, TerminalEventKind, TrustLevel,
};
use crate::watchdog::classifier::{
    classify_command_event, WatchdogClassificationContext, WatchdogClassificationReason,
    WatchdogClassificationTier, WatchdogFatalPattern,
};
use crate::watchdog::events::{
    WatchdogCommandEvent, WatchdogEventSourceKind, WatchdogExclusionConfigSlot,
    WatchdogServerHealthEvidence, WatchdogTerminationKind,
};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WatchdogCorpusPolarity {
    NormalOrRecordOnly,
    ExplicitDiagnosis,
    FatalAnomaly,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WatchdogCorpusCase {
    pub id: &'static str,
    pub label: &'static str,
    pub category: &'static str,
    pub polarity: WatchdogCorpusPolarity,
    pub event: WatchdogCommandEvent,
    pub context: WatchdogClassificationContext,
    pub expected_tier: WatchdogClassificationTier,
    pub expected_reason: WatchdogClassificationReason,
    pub rationale: &'static str,
}

fn direct_event(
    id: &str,
    command: Option<&str>,
    termination: WatchdogTerminationKind,
    output: &str,
    inconsistent: bool,
) -> WatchdogCommandEvent {
    let exit_code = if inconsistent {
        None
    } else {
        match termination {
            WatchdogTerminationKind::CompletedZero => Some(0),
            WatchdogTerminationKind::NonZeroExit { code } => Some(code),
            WatchdogTerminationKind::SignalExit { raw_exit_code, .. } => raw_exit_code,
            WatchdogTerminationKind::ProcessAborted | WatchdogTerminationKind::Unknown => None,
        }
    };
    WatchdogCommandEvent {
        event_id: format!("corpus_{id}"),
        session_id: "sess-corpus".to_string(),
        pane_id: Some("pane-corpus".to_string()),
        terminal_id: "term-corpus".to_string(),
        command_id: Some(format!("cmd_{id}")),
        request_id: None,
        run_id: None,
        source_kind: WatchdogEventSourceKind::PtyCommandLifecycle,
        execution_source: ExecutionSource::User,
        command_origin: Some(CommandOrigin::Osc633),
        command_masked: command.map(str::to_string),
        cwd: Some("/workspace/waddle".to_string()),
        termination,
        exit_code,
        trust: if inconsistent {
            TrustLevel::Unknown
        } else {
            TrustLevel::Confirmed
        },
        provenance: Some(MeasurementProvenance::Osc),
        inconsistent,
        inconsistency_reason: if inconsistent {
            Some("corpus_inconsistent_osc".to_string())
        } else {
            None
        },
        output_masked: output.to_string(),
        output_truncated: false,
        occurred_at_ms: 1_765_900_000_000,
        duration_ms: Some(15),
    }
}

fn record_event(
    id: &str,
    command: &str,
    exit_code: Option<i32>,
    output: &str,
    interrupted: bool,
    inconsistent: bool,
) -> WatchdogCommandEvent {
    let mut record = ExecutionRecord::new_pending(
        format!("rec_{id}"),
        "pane-corpus".to_string(),
        "term-corpus".to_string(),
        "sess-corpus".to_string(),
        ExecutionSource::User,
        CommandOrigin::Osc633,
        "/workspace/waddle".to_string(),
    );
    record.started_at = Some(1_765_900_000_000);
    record.osc133 = true;
    record.trust = TrustLevel::Confirmed;
    record.command = Some(command.to_string());
    record.masked_command = Some(command.to_string());
    record.finalize(FinalizeExecution {
        exit_code,
        finished_at: 1_765_900_000_050,
        masked_output: output.to_string(),
        truncated: false,
        interrupted,
        inconsistent,
        inconsistency_reason: if inconsistent {
            Some("duplicate_osc_133_d".to_string())
        } else {
            None
        },
    });
    WatchdogCommandEvent::from_execution_record(&record, 1_765_900_000_050)
}

fn engine_event(
    id: &str,
    command: &str,
    status: CommandState,
    exit_code: Option<i32>,
    output: &str,
) -> WatchdogCommandEvent {
    let req = CommandRequest {
        request_id: format!("req_{id}"),
        source: ExecutionSource::Agent,
        session_id: "sess-corpus".to_string(),
        pane_id: Some("pane-corpus".to_string()),
        run_id: Some("run-corpus".to_string()),
        step_index: Some(1),
        raw_command: command.to_string(),
        cwd: "/workspace/waddle".to_string(),
        approval_ticket_id: None,
        policy_decision: None,
        approval_request_id: None,
        pipeline_segments: None,
    };
    let res = CommandResult {
        request_id: format!("req_{id}"),
        status,
        exit_code,
        trust: TrustLevel::Confirmed,
        provenance: MeasurementProvenance::OsExit,
        output_masked: output.to_string(),
        output_truncated: false,
        duration_ms: Some(25),
        started_at_ms: None,
        finished_at_ms: None,
        termination_reason: None,
    };
    WatchdogCommandEvent::from_execution_engine(&req, &res, 1_765_900_000_100)
}

fn server_down_context(
    backend: BackendKind,
    state: ConnectionState,
) -> WatchdogClassificationContext {
    WatchdogClassificationContext {
        exclusion_config: WatchdogExclusionConfigSlot::default(),
        server_health: WatchdogServerHealthEvidence::VerifiedByConnectionCheck { backend, state },
    }
}

/// Builds the full labeled false-positive & fatal regression corpus for Step 5.2.
pub fn build_false_positive_regression_corpus() -> Vec<WatchdogCorpusCase> {
    let default_ctx = WatchdogClassificationContext::default();

    vec![
        // ====================================================================
        // 1. Normal / RecordOnly: CompletedZero containing error-like output
        // ====================================================================
        WatchdogCorpusCase {
            id: "FP-ZERO-01",
            label: "zero_exit_with_error_colon_in_echo",
            category: "CompletedZero with error strings",
            polarity: WatchdogCorpusPolarity::NormalOrRecordOnly,
            event: record_event(
                "fp_zero_01",
                "echo 'error: simulated message'",
                Some(0),
                "error: simulated message",
                false,
                false,
            ),
            context: default_ctx.clone(),
            expected_tier: WatchdogClassificationTier::RecordOnly,
            expected_reason: WatchdogClassificationReason::CompletedZero,
            rationale: "Exit code 0 must never be flagged even when output contains 'error:'",
        },
        WatchdogCorpusCase {
            id: "FP-ZERO-02",
            label: "zero_exit_with_fatal_and_traceback_in_log_cat",
            category: "CompletedZero with error strings",
            polarity: WatchdogCorpusPolarity::NormalOrRecordOnly,
            event: record_event(
                "fp_zero_02",
                "cat build.log",
                Some(0),
                "fatal: previous run failed\nTraceback (most recent call last):\nSegmentation fault (core dumped)",
                false,
                false,
            ),
            context: default_ctx.clone(),
            expected_tier: WatchdogClassificationTier::RecordOnly,
            expected_reason: WatchdogClassificationReason::CompletedZero,
            rationale: "Reading historical logs containing fatal/crash strings exits 0 and is normal",
        },
        WatchdogCorpusCase {
            id: "FP-ZERO-03",
            label: "zero_exit_non_excluded_tool_mentions_error_and_oom",
            category: "CompletedZero with error strings",
            polarity: WatchdogCorpusPolarity::NormalOrRecordOnly,
            event: record_event(
                "fp_zero_03",
                "python3 summarize_logs.py",
                Some(0),
                "Summary: found 0 fatal: entries, panic: runtime error: count=0, Out of memory: 0",
                false,
                false,
            ),
            context: default_ctx.clone(),
            expected_tier: WatchdogClassificationTier::RecordOnly,
            expected_reason: WatchdogClassificationReason::CompletedZero,
            rationale: "Non-excluded command exiting 0 with error words in output must remain RecordOnly",
        },
        WatchdogCorpusCase {
            id: "FP-ZERO-04",
            label: "zero_exit_even_if_server_health_disconnected",
            category: "CompletedZero with error strings",
            polarity: WatchdogCorpusPolarity::NormalOrRecordOnly,
            event: record_event(
                "fp_zero_04",
                "python3 -c 'print(\"Connection refused 127.0.0.1:11434\")'",
                Some(0),
                "Connection refused 127.0.0.1:11434",
                false,
                false,
            ),
            context: server_down_context(BackendKind::Ollama, ConnectionState::Disconnected),
            expected_tier: WatchdogClassificationTier::RecordOnly,
            expected_reason: WatchdogClassificationReason::CompletedZero,
            rationale: "CompletedZero takes precedence over output hints and external server state",
        },

        // ====================================================================
        // 2. Normal / RecordOnly: Fixed exclusions (grep/diff/find/git diff)
        // ====================================================================
        WatchdogCorpusCase {
            id: "FP-EXCL-01",
            label: "grep_no_match_exit_1",
            category: "Fixed exclusion non-zero",
            polarity: WatchdogCorpusPolarity::NormalOrRecordOnly,
            event: record_event(
                "fp_excl_01",
                "grep -rn 'nonexistent_symbol' src/",
                Some(1),
                "",
                false,
                false,
            ),
            context: default_ctx.clone(),
            expected_tier: WatchdogClassificationTier::RecordOnly,
            expected_reason: WatchdogClassificationReason::ExcludedCommand,
            rationale: "grep returning 1 means no match found, which is normal operation",
        },
        WatchdogCorpusCase {
            id: "FP-EXCL-02",
            label: "diff_differences_found_exit_1_with_crash_text",
            category: "Fixed exclusion non-zero",
            polarity: WatchdogCorpusPolarity::NormalOrRecordOnly,
            event: record_event(
                "fp_excl_02",
                "diff -u old.log new.log",
                Some(1),
                "-error: old\n+Segmentation fault (core dumped)\n+fatal: mismatch",
                false,
                false,
            ),
            context: default_ctx.clone(),
            expected_tier: WatchdogClassificationTier::RecordOnly,
            expected_reason: WatchdogClassificationReason::ExcludedCommand,
            rationale: "diff returning 1 with crash text inside compared files must not trigger fatal alert",
        },
        WatchdogCorpusCase {
            id: "FP-EXCL-03",
            label: "git_diff_quiet_exit_1",
            category: "Fixed exclusion non-zero",
            polarity: WatchdogCorpusPolarity::NormalOrRecordOnly,
            event: record_event(
                "fp_excl_03",
                "git diff --quiet",
                Some(1),
                "",
                false,
                false,
            ),
            context: default_ctx.clone(),
            expected_tier: WatchdogClassificationTier::RecordOnly,
            expected_reason: WatchdogClassificationReason::ExcludedCommand,
            rationale: "git diff --quiet exits 1 to signal dirty working tree",
        },
        WatchdogCorpusCase {
            id: "FP-EXCL-04",
            label: "find_permission_denied_exit_1",
            category: "Fixed exclusion non-zero",
            polarity: WatchdogCorpusPolarity::NormalOrRecordOnly,
            event: record_event(
                "fp_excl_04",
                "LANG=C /usr/bin/find / -name waddle.conf",
                Some(1),
                "find: '/root': Permission denied",
                false,
                false,
            ),
            context: default_ctx.clone(),
            expected_tier: WatchdogClassificationTier::RecordOnly,
            expected_reason: WatchdogClassificationReason::ExcludedCommand,
            rationale: "find traversing unreadable dirs exits 1 with Permission denied and is excluded",
        },
        WatchdogCorpusCase {
            id: "FP-EXCL-05",
            label: "pipeline_ending_in_grep_exit_1",
            category: "Fixed exclusion non-zero",
            polarity: WatchdogCorpusPolarity::NormalOrRecordOnly,
            event: record_event(
                "fp_excl_05",
                "cat server.log | grep -E 'PANIC|FATAL'",
                Some(1),
                "",
                false,
                false,
            ),
            context: default_ctx.clone(),
            expected_tier: WatchdogClassificationTier::RecordOnly,
            expected_reason: WatchdogClassificationReason::ExcludedCommand,
            rationale: "Pipeline ending in excluded grep returning 1 is normal search no-match",
        },
        WatchdogCorpusCase {
            id: "FP-EXCL-06",
            label: "rg_no_match_exit_1_ignores_extra_exclusion_slot",
            category: "Fixed exclusion non-zero",
            polarity: WatchdogCorpusPolarity::NormalOrRecordOnly,
            event: record_event(
                "fp_excl_06",
                "rg 'TODO' src-tauri/",
                Some(1),
                "",
                false,
                false,
            ),
            context: WatchdogClassificationContext {
                exclusion_config: WatchdogExclusionConfigSlot {
                    extra_excluded_commands: vec!["cargo".to_string()],
                    ..Default::default()
                },
                server_health: WatchdogServerHealthEvidence::Unverified,
            },
            expected_tier: WatchdogClassificationTier::RecordOnly,
            expected_reason: WatchdogClassificationReason::ExcludedCommand,
            rationale: "Fixed exclusion list handles rg exit 1 regardless of reserved slot fields",
        },

        // ====================================================================
        // 3. Normal / RecordOnly: Everyday non-zero (1, 130 SIGINT, 141 SIGPIPE)
        // ====================================================================
        WatchdogCorpusCase {
            id: "FP-NONZERO-01",
            label: "general_exit_code_1_with_error_line",
            category: "Everyday non-zero exit 1",
            polarity: WatchdogCorpusPolarity::NormalOrRecordOnly,
            event: record_event(
                "fp_nz_01",
                "python3 script.py",
                Some(1),
                "error: invalid argument --foo",
                false,
                false,
            ),
            context: default_ctx.clone(),
            expected_tier: WatchdogClassificationTier::RecordOnly,
            expected_reason: WatchdogClassificationReason::EverydayExitOne,
            rationale: "General exit code 1 without crash/OOM/disk-full is RecordOnly, never auto-diagnosed",
        },
        WatchdogCorpusCase {
            id: "FP-NONZERO-02",
            label: "ctrl_c_sigint_130",
            category: "Everyday signal SIGINT 130",
            polarity: WatchdogCorpusPolarity::NormalOrRecordOnly,
            event: record_event(
                "fp_nz_02",
                "sleep 60",
                Some(130),
                "^C",
                true,
                false,
            ),
            context: default_ctx.clone(),
            expected_tier: WatchdogClassificationTier::RecordOnly,
            expected_reason: WatchdogClassificationReason::EverydaySigint,
            rationale: "Ctrl+C (SIGINT, 130) is intentional user interruption",
        },
        WatchdogCorpusCase {
            id: "FP-NONZERO-03",
            label: "sigpipe_141_from_head_pipeline",
            category: "Everyday signal SIGPIPE 141",
            polarity: WatchdogCorpusPolarity::NormalOrRecordOnly,
            event: record_event(
                "fp_nz_03",
                "yes | head -n 5",
                Some(141),
                "y\ny\ny\ny\ny",
                false,
                false,
            ),
            context: default_ctx.clone(),
            expected_tier: WatchdogClassificationTier::RecordOnly,
            expected_reason: WatchdogClassificationReason::EverydaySigpipe,
            rationale: "SIGPIPE (141) occurs normally when downstream pipe reader closes early",
        },
        WatchdogCorpusCase {
            id: "FP-UNK-01",
            label: "inconsistent_osc_never_fabricates_anomaly",
            category: "Unknown / inconsistent termination",
            polarity: WatchdogCorpusPolarity::NormalOrRecordOnly,
            event: record_event(
                "fp_unk_01",
                "cargo check",
                Some(139),
                "Segmentation fault",
                false,
                true,
            ),
            context: default_ctx.clone(),
            expected_tier: WatchdogClassificationTier::RecordOnly,
            expected_reason: WatchdogClassificationReason::UnknownTermination,
            rationale: "Inconsistent observations become Unknown and never trigger fabricated alarms",
        },
        WatchdogCorpusCase {
            id: "FP-UNK-02",
            label: "missing_exit_code_stays_unknown_record_only",
            category: "Unknown / inconsistent termination",
            polarity: WatchdogCorpusPolarity::NormalOrRecordOnly,
            event: direct_event(
                "fp_unk_02",
                Some("some_cmd"),
                WatchdogTerminationKind::Unknown,
                "error: partial output",
                false,
            ),
            context: default_ctx.clone(),
            expected_tier: WatchdogClassificationTier::RecordOnly,
            expected_reason: WatchdogClassificationReason::UnknownTermination,
            rationale: "Unobserved exit status stays Unknown (RecordOnly)",
        },
        WatchdogCorpusCase {
            id: "FP-SRV-01",
            label: "unverified_ollama_connection_refused_exit_1",
            category: "Unverified server evidence",
            polarity: WatchdogCorpusPolarity::NormalOrRecordOnly,
            event: record_event(
                "fp_srv_01",
                "ollama list",
                Some(1),
                "Error: could not connect to ollama app, is it running? (127.0.0.1:11434)",
                false,
                false,
            ),
            context: default_ctx.clone(),
            expected_tier: WatchdogClassificationTier::RecordOnly,
            expected_reason: WatchdogClassificationReason::ServerStoppedUnverified,
            rationale: "Without WatchdogServerHealthEvidence connection-check failure, server-stopped claim is suppressed",
        },

        // ====================================================================
        // 4. ExplicitDiagnosis: Non-fatal failures for user-requested diagnosis
        // ====================================================================
        WatchdogCorpusCase {
            id: "ED-EXIT-127",
            label: "command_not_found_127",
            category: "Explicit diagnosis non-zero",
            polarity: WatchdogCorpusPolarity::ExplicitDiagnosis,
            event: record_event(
                "ed_127",
                "cargoo build",
                Some(127),
                "bash: cargoo: command not found",
                false,
                false,
            ),
            context: default_ctx.clone(),
            expected_tier: WatchdogClassificationTier::ExplicitDiagnosis,
            expected_reason: WatchdogClassificationReason::NonZeroExitForExplicitDiagnosis { code: 127 },
            rationale: "Exit 127 (typo/missing binary) is eligible for explicit diagnosis without auto-popup",
        },
        WatchdogCorpusCase {
            id: "ED-EXIT-126",
            label: "permission_denied_not_executable_126",
            category: "Explicit diagnosis non-zero",
            polarity: WatchdogCorpusPolarity::ExplicitDiagnosis,
            event: record_event(
                "ed_126",
                "./deploy.sh",
                Some(126),
                "bash: ./deploy.sh: Permission denied",
                false,
                false,
            ),
            context: default_ctx.clone(),
            expected_tier: WatchdogClassificationTier::ExplicitDiagnosis,
            expected_reason: WatchdogClassificationReason::NonZeroExitForExplicitDiagnosis { code: 126 },
            rationale: "Exit 126 is non-fatal permission failure kept for explicit diagnosis",
        },
        WatchdogCorpusCase {
            id: "ED-TEST-101",
            label: "cargo_test_assertion_panic_exit_101",
            category: "Explicit diagnosis test runner",
            polarity: WatchdogCorpusPolarity::ExplicitDiagnosis,
            event: record_event(
                "ed_101",
                "cargo test --lib",
                Some(101),
                "thread 'tests::parse' panicked at src/lib.rs:42:5: assertion failed",
                false,
                false,
            ),
            context: default_ctx.clone(),
            expected_tier: WatchdogClassificationTier::ExplicitDiagnosis,
            expected_reason: WatchdogClassificationReason::NonZeroExitForExplicitDiagnosis { code: 101 },
            rationale: "Test-runner assertion panics on cargo test must not auto-trigger fatal crash banners",
        },
        WatchdogCorpusCase {
            id: "ED-PIPE-05",
            label: "pipeline_cat_to_jq_syntax_error_exit_5",
            category: "Explicit diagnosis non-zero",
            polarity: WatchdogCorpusPolarity::ExplicitDiagnosis,
            event: record_event(
                "ed_pipe_05",
                "cat payload.json | jq '.broken['",
                Some(5),
                "jq: error: syntax error, unexpected end of file",
                false,
                false,
            ),
            context: default_ctx.clone(),
            expected_tier: WatchdogClassificationTier::ExplicitDiagnosis,
            expected_reason: WatchdogClassificationReason::NonZeroExitForExplicitDiagnosis { code: 5 },
            rationale: "Pipeline ending in non-excluded failing jq is not masked by leading cat",
        },
        WatchdogCorpusCase {
            id: "ED-SRV-07",
            label: "curl_connection_refused_unverified_server_health",
            category: "Unverified server evidence",
            polarity: WatchdogCorpusPolarity::ExplicitDiagnosis,
            event: record_event(
                "ed_srv_07",
                "curl -sf http://127.0.0.1:11434/api/tags",
                Some(7),
                "curl: (7) Failed to connect to 127.0.0.1 port 11434: Connection refused",
                false,
                false,
            ),
            context: default_ctx.clone(),
            expected_tier: WatchdogClassificationTier::ExplicitDiagnosis,
            expected_reason: WatchdogClassificationReason::NonZeroExitForExplicitDiagnosis { code: 7 },
            rationale: "Exit 7 stays ExplicitDiagnosis without claiming server stopped when health is Unverified",
        },
        WatchdogCorpusCase {
            id: "ED-SIG-TERM",
            label: "sigterm_143_graceful_termination",
            category: "Non-fatal control signal",
            polarity: WatchdogCorpusPolarity::ExplicitDiagnosis,
            event: record_event(
                "ed_sigterm",
                "node dev-server.js",
                Some(143),
                "Terminated",
                false,
                false,
            ),
            context: default_ctx.clone(),
            expected_tier: WatchdogClassificationTier::ExplicitDiagnosis,
            expected_reason: WatchdogClassificationReason::NonFatalSignal { signal: 15 },
            rationale: "SIGTERM (143) is commonly user/timeout cancellation and is kept out of fatal auto-alerts",
        },
        WatchdogCorpusCase {
            id: "ED-SIG-HUP",
            label: "sighup_129_hangup",
            category: "Non-fatal control signal",
            polarity: WatchdogCorpusPolarity::ExplicitDiagnosis,
            event: record_event(
                "ed_sighup",
                "ssh prod-box",
                Some(129),
                "Hangup",
                false,
                false,
            ),
            context: default_ctx.clone(),
            expected_tier: WatchdogClassificationTier::ExplicitDiagnosis,
            expected_reason: WatchdogClassificationReason::NonFatalSignal { signal: 1 },
            rationale: "SIGHUP (129) indicates line hangup rather than an application crash",
        },
        WatchdogCorpusCase {
            id: "ED-ABORTED",
            label: "pty_process_aborted_without_exit_code",
            category: "Process aborted",
            polarity: WatchdogCorpusPolarity::ExplicitDiagnosis,
            event: WatchdogCommandEvent::from_terminal_event(&TerminalEvent {
                id: "ev-abort".to_string(),
                kind: TerminalEventKind::ProcessExit,
                terminal_id: "term-corpus".to_string(),
                session_id: "sess-corpus".to_string(),
                pane_id: "pane-corpus".to_string(),
                command_id: Some("cmd_abort".to_string()),
                timestamp_ms: 1_765_900_000_200,
                exit_code: None,
                cwd: Some("/workspace/waddle".to_string()),
                trust: TrustLevel::Unknown,
                detail: Some("pty_process_exit".to_string()),
            })
            .expect("ProcessExit must adapt to WatchdogCommandEvent"),
            context: default_ctx.clone(),
            expected_tier: WatchdogClassificationTier::ExplicitDiagnosis,
            expected_reason: WatchdogClassificationReason::ProcessAbortedForExplicitDiagnosis,
            rationale: "PTY closed mid-command without exit code is diagnosable explicitly without auto-alert",
        },

        // ====================================================================
        // 5. FatalPattern: Fatal signals (128+n excluding 130/141/control)
        // ====================================================================
        WatchdogCorpusCase {
            id: "FAT-SIG-131",
            label: "sigquit_131_core_dump",
            category: "Fatal signal",
            polarity: WatchdogCorpusPolarity::FatalAnomaly,
            event: record_event("fat_131", "./worker", Some(131), "Quit (core dumped)", false, false),
            context: default_ctx.clone(),
            expected_tier: WatchdogClassificationTier::FatalPattern,
            expected_reason: WatchdogClassificationReason::MatchedFatalPattern {
                pattern: WatchdogFatalPattern::FatalSignal { signal: 3 },
            },
            rationale: "SIGQUIT (131) triggers core dump and fatal classification",
        },
        WatchdogCorpusCase {
            id: "FAT-SIG-132",
            label: "sigill_132_illegal_instruction",
            category: "Fatal signal",
            polarity: WatchdogCorpusPolarity::FatalAnomaly,
            event: record_event("fat_132", "./native_bin", Some(132), "Illegal instruction (core dumped)", false, false),
            context: default_ctx.clone(),
            expected_tier: WatchdogClassificationTier::FatalPattern,
            expected_reason: WatchdogClassificationReason::MatchedFatalPattern {
                pattern: WatchdogFatalPattern::FatalSignal { signal: 4 },
            },
            rationale: "SIGILL (132) indicates corrupted or incompatible machine instruction",
        },
        WatchdogCorpusCase {
            id: "FAT-SIG-133",
            label: "sigtrap_133_breakpoint_trap",
            category: "Fatal signal",
            polarity: WatchdogCorpusPolarity::FatalAnomaly,
            event: record_event("fat_133", "./jit_bin", Some(133), "Trace/breakpoint trap (core dumped)", false, false),
            context: default_ctx.clone(),
            expected_tier: WatchdogClassificationTier::FatalPattern,
            expected_reason: WatchdogClassificationReason::MatchedFatalPattern {
                pattern: WatchdogFatalPattern::FatalSignal { signal: 5 },
            },
            rationale: "SIGTRAP (133) indicates an unhandled trap/abort in binary execution",
        },
        WatchdogCorpusCase {
            id: "FAT-SIG-134",
            label: "sigabrt_134_abort",
            category: "Fatal signal",
            polarity: WatchdogCorpusPolarity::FatalAnomaly,
            event: record_event("fat_134", "./cpp_app", Some(134), "Aborted (core dumped)", false, false),
            context: default_ctx.clone(),
            expected_tier: WatchdogClassificationTier::FatalPattern,
            expected_reason: WatchdogClassificationReason::MatchedFatalPattern {
                pattern: WatchdogFatalPattern::FatalSignal { signal: 6 },
            },
            rationale: "SIGABRT (134) indicates abort()/double-free/assertion failure",
        },
        WatchdogCorpusCase {
            id: "FAT-SIG-135",
            label: "sigbus_135_bus_error",
            category: "Fatal signal",
            polarity: WatchdogCorpusPolarity::FatalAnomaly,
            event: record_event("fat_135", "./mmap_tool", Some(135), "Bus error (core dumped)", false, false),
            context: default_ctx.clone(),
            expected_tier: WatchdogClassificationTier::FatalPattern,
            expected_reason: WatchdogClassificationReason::MatchedFatalPattern {
                pattern: WatchdogFatalPattern::FatalSignal { signal: 7 },
            },
            rationale: "SIGBUS (135) indicates invalid bus/mmap fault",
        },
        WatchdogCorpusCase {
            id: "FAT-SIG-136",
            label: "sigfpe_136_arithmetic_exception",
            category: "Fatal signal",
            polarity: WatchdogCorpusPolarity::FatalAnomaly,
            event: record_event("fat_136", "./calc", Some(136), "Floating point exception (core dumped)", false, false),
            context: default_ctx.clone(),
            expected_tier: WatchdogClassificationTier::FatalPattern,
            expected_reason: WatchdogClassificationReason::MatchedFatalPattern {
                pattern: WatchdogFatalPattern::FatalSignal { signal: 8 },
            },
            rationale: "SIGFPE (136) indicates fatal arithmetic fault",
        },
        WatchdogCorpusCase {
            id: "FAT-SIG-137",
            label: "sigkill_137_killed_oom_or_forced",
            category: "Fatal signal",
            polarity: WatchdogCorpusPolarity::FatalAnomaly,
            event: record_event("fat_137", "rustc --crate-type bin huge.rs", Some(137), "Killed", false, false),
            context: default_ctx.clone(),
            expected_tier: WatchdogClassificationTier::FatalPattern,
            expected_reason: WatchdogClassificationReason::MatchedFatalPattern {
                pattern: WatchdogFatalPattern::FatalSignal { signal: 9 },
            },
            rationale: "SIGKILL (137) catches kernel OOM killer and forced kills",
        },
        WatchdogCorpusCase {
            id: "FAT-SIG-139-ENG",
            label: "sigsegv_139_from_execution_engine",
            category: "Fatal signal",
            polarity: WatchdogCorpusPolarity::FatalAnomaly,
            event: engine_event(
                "fat_139",
                "./segfault_bin",
                CommandState::Failed,
                Some(139),
                "Segmentation fault (core dumped)",
            ),
            context: default_ctx.clone(),
            expected_tier: WatchdogClassificationTier::FatalPattern,
            expected_reason: WatchdogClassificationReason::MatchedFatalPattern {
                pattern: WatchdogFatalPattern::FatalSignal { signal: 11 },
            },
            rationale: "SIGSEGV (139) is a definitive fatal crash across ExecutionEngine boundary too",
        },
        WatchdogCorpusCase {
            id: "FAT-SIG-139-EXCL",
            label: "excluded_command_crashing_with_sigsegv_still_fatal",
            category: "Fatal signal",
            polarity: WatchdogCorpusPolarity::FatalAnomaly,
            event: record_event(
                "fat_139_grep",
                "grep -P '([a-z]+' huge.txt",
                Some(139),
                "Segmentation fault (core dumped)",
                false,
                false,
            ),
            context: default_ctx.clone(),
            expected_tier: WatchdogClassificationTier::FatalPattern,
            expected_reason: WatchdogClassificationReason::MatchedFatalPattern {
                pattern: WatchdogFatalPattern::FatalSignal { signal: 11 },
            },
            rationale: "Fixed exclusions suppress benign non-zero exits, never actual SIGSEGV crashes",
        },
        WatchdogCorpusCase {
            id: "FAT-SIG-152",
            label: "sigxcpu_152_cpu_limit_exceeded",
            category: "Fatal signal",
            polarity: WatchdogCorpusPolarity::FatalAnomaly,
            event: direct_event(
                "fat_152",
                Some("./solver"),
                WatchdogTerminationKind::SignalExit {
                    signal: 24,
                    raw_exit_code: Some(152),
                },
                "CPU time limit exceeded (core dumped)",
                false,
            ),
            context: default_ctx.clone(),
            expected_tier: WatchdogClassificationTier::FatalPattern,
            expected_reason: WatchdogClassificationReason::MatchedFatalPattern {
                pattern: WatchdogFatalPattern::FatalSignal { signal: 24 },
            },
            rationale: "SIGXCPU (152) terminates process on rlimit CPU exhaustion",
        },
        WatchdogCorpusCase {
            id: "FAT-SIG-153",
            label: "sigxfsz_153_file_size_limit_exceeded",
            category: "Fatal signal",
            polarity: WatchdogCorpusPolarity::FatalAnomaly,
            event: direct_event(
                "fat_153",
                Some("./dumper"),
                WatchdogTerminationKind::SignalExit {
                    signal: 25,
                    raw_exit_code: Some(153),
                },
                "File size limit exceeded (core dumped)",
                false,
            ),
            context: default_ctx.clone(),
            expected_tier: WatchdogClassificationTier::FatalPattern,
            expected_reason: WatchdogClassificationReason::MatchedFatalPattern {
                pattern: WatchdogFatalPattern::FatalSignal { signal: 25 },
            },
            rationale: "SIGXFSZ (153) terminates process on file-size ulimit violation",
        },
        WatchdogCorpusCase {
            id: "FAT-SIG-159",
            label: "sigsys_159_bad_syscall_seccomp",
            category: "Fatal signal",
            polarity: WatchdogCorpusPolarity::FatalAnomaly,
            event: direct_event(
                "fat_159",
                Some("./sandboxed"),
                WatchdogTerminationKind::from_signal(31, Some(159)),
                "Bad system call (core dumped)",
                false,
            ),
            context: default_ctx.clone(),
            expected_tier: WatchdogClassificationTier::FatalPattern,
            expected_reason: WatchdogClassificationReason::MatchedFatalPattern {
                pattern: WatchdogFatalPattern::FatalSignal { signal: 31 },
            },
            rationale: "SIGSYS (159) indicates fatal seccomp/syscall violation",
        },
        WatchdogCorpusCase {
            id: "FAT-SIG-OSWAIT",
            label: "sigsegv_direct_os_signal_without_raw_exit_code",
            category: "Fatal signal",
            polarity: WatchdogCorpusPolarity::FatalAnomaly,
            event: direct_event(
                "fat_oswait",
                Some("./daemon"),
                WatchdogTerminationKind::from_signal(11, None),
                "",
                false,
            ),
            context: default_ctx.clone(),
            expected_tier: WatchdogClassificationTier::FatalPattern,
            expected_reason: WatchdogClassificationReason::MatchedFatalPattern {
                pattern: WatchdogFatalPattern::FatalSignal { signal: 11 },
            },
            rationale: "Direct OS wait signal 11 classifies as FatalSignal even without shell 128+n encoding",
        },

        // ====================================================================
        // 6. FatalPattern: Non-signal limited fatal signatures (non-zero only)
        // ====================================================================
        WatchdogCorpusCase {
            id: "FAT-CRASH-01",
            label: "wrapper_exit_1_with_segfault_core_dumped",
            category: "Fatal crash signature",
            polarity: WatchdogCorpusPolarity::FatalAnomaly,
            event: record_event(
                "fat_crash_01",
                "./run_service.sh",
                Some(1),
                "launcher: child crashed: Segmentation fault (core dumped)",
                false,
                false,
            ),
            context: default_ctx.clone(),
            expected_tier: WatchdogClassificationTier::FatalPattern,
            expected_reason: WatchdogClassificationReason::MatchedFatalPattern {
                pattern: WatchdogFatalPattern::ProcessCrashSignature,
            },
            rationale: "Wrapper masking signal 139 into exit 1 still preserves core-dump crash signature",
        },
        WatchdogCorpusCase {
            id: "FAT-OOM-01",
            label: "oom_cannot_allocate_memory",
            category: "Fatal OOM",
            polarity: WatchdogCorpusPolarity::FatalAnomaly,
            event: record_event(
                "fat_oom_01",
                "python3 train.py",
                Some(1),
                "RuntimeError: Cannot allocate memory",
                false,
                false,
            ),
            context: default_ctx.clone(),
            expected_tier: WatchdogClassificationTier::FatalPattern,
            expected_reason: WatchdogClassificationReason::MatchedFatalPattern {
                pattern: WatchdogFatalPattern::OutOfMemory,
            },
            rationale: "Memory exhaustion on non-zero exit is fatal and actionable",
        },
        WatchdogCorpusCase {
            id: "FAT-DISK-01",
            label: "disk_full_enospc",
            category: "Fatal disk full",
            polarity: WatchdogCorpusPolarity::FatalAnomaly,
            event: record_event(
                "fat_disk_01",
                "cargo build --release",
                Some(101),
                "error: failed to write output: No space left on device (os error 28)",
                false,
                false,
            ),
            context: default_ctx.clone(),
            expected_tier: WatchdogClassificationTier::FatalPattern,
            expected_reason: WatchdogClassificationReason::MatchedFatalPattern {
                pattern: WatchdogFatalPattern::DiskFull,
            },
            rationale: "ENOSPC blocks further builds/writes and warrants immediate fatal notice",
        },
        WatchdogCorpusCase {
            id: "FAT-PANIC-01",
            label: "go_runtime_panic_exit_2",
            category: "Fatal runtime panic",
            polarity: WatchdogCorpusPolarity::FatalAnomaly,
            event: record_event(
                "fat_panic_01",
                "./api-server",
                Some(2),
                "panic: runtime error: invalid memory address or nil pointer dereference",
                false,
                false,
            ),
            context: default_ctx.clone(),
            expected_tier: WatchdogClassificationTier::FatalPattern,
            expected_reason: WatchdogClassificationReason::MatchedFatalPattern {
                pattern: WatchdogFatalPattern::RuntimeFatalPanic,
            },
            rationale: "Unhandled Go runtime panic on non-zero exit is a fatal runtime crash",
        },
        WatchdogCorpusCase {
            id: "FAT-PANIC-02",
            label: "rust_binary_panicked_at_exit_101",
            category: "Fatal runtime panic",
            polarity: WatchdogCorpusPolarity::FatalAnomaly,
            event: record_event(
                "fat_panic_02",
                "./target/release/waddle-cli",
                Some(101),
                "thread 'main' panicked at src/main.rs:88:9: called `Option::unwrap()` on a `None` value",
                false,
                false,
            ),
            context: default_ctx.clone(),
            expected_tier: WatchdogClassificationTier::FatalPattern,
            expected_reason: WatchdogClassificationReason::MatchedFatalPattern {
                pattern: WatchdogFatalPattern::RuntimeFatalPanic,
            },
            rationale: "Non-test-runner Rust binary panic on exit 101 is a fatal crash",
        },
        WatchdogCorpusCase {
            id: "FAT-SRV-01",
            label: "verified_ollama_disconnected_with_connection_refused",
            category: "Verified AI server stopped",
            polarity: WatchdogCorpusPolarity::FatalAnomaly,
            event: record_event(
                "fat_srv_01",
                "curl -sf http://127.0.0.1:11434/api/tags",
                Some(7),
                "curl: (7) Failed to connect to 127.0.0.1 port 11434: Connection refused",
                false,
                false,
            ),
            context: server_down_context(BackendKind::Ollama, ConnectionState::Disconnected),
            expected_tier: WatchdogClassificationTier::FatalPattern,
            expected_reason: WatchdogClassificationReason::MatchedFatalPattern {
                pattern: WatchdogFatalPattern::AiServerStopped,
            },
            rationale: "Verified connection-check Disconnected permits AiServerStopped fatal claim",
        },
        WatchdogCorpusCase {
            id: "FAT-SRV-02",
            label: "verified_openai_compat_error_with_connection_refused",
            category: "Verified AI server stopped",
            polarity: WatchdogCorpusPolarity::FatalAnomaly,
            event: record_event(
                "fat_srv_02",
                "curl -sf http://127.0.0.1:1234/v1/models",
                Some(7),
                "curl: (7) Failed to connect to 127.0.0.1 port 1234: Connection refused",
                false,
                false,
            ),
            context: server_down_context(BackendKind::OpenAiCompatible, ConnectionState::Error),
            expected_tier: WatchdogClassificationTier::FatalPattern,
            expected_reason: WatchdogClassificationReason::MatchedFatalPattern {
                pattern: WatchdogFatalPattern::AiServerStopped,
            },
            rationale: "Verified connection-check Error permits AiServerStopped fatal claim",
        },
    ]
}

/// Evaluates every case in `build_false_positive_regression_corpus()` and returns any mismatches.
pub fn verify_regression_corpus() -> Vec<String> {
    let corpus = build_false_positive_regression_corpus();
    let mut failures = Vec::new();
    for case in corpus {
        let actual = classify_command_event(&case.event, &case.context);
        if actual.tier != case.expected_tier || actual.reason != case.expected_reason {
            failures.push(format!(
                "{} ({}): expected ({:?}, {:?}), got ({:?}, {:?})",
                case.id,
                case.label,
                case.expected_tier,
                case.expected_reason,
                actual.tier,
                actual.reason
            ));
        }
    }
    failures
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::watchdog::classifier::FATAL_SIGNAL_NUMBERS;
    use std::collections::HashSet;

    #[test]
    fn test_watchdog_regression_corpus_passes_all_labeled_cases() {
        let failures = verify_regression_corpus();
        assert!(
            failures.is_empty(),
            "Watchdog corpus classification mismatches:\n{}",
            failures.join("\n")
        );
    }

    #[test]
    fn test_watchdog_corpus_invariants_and_boundary_coverage() {
        let corpus = build_false_positive_regression_corpus();
        assert!(!corpus.is_empty());

        let mut ids = HashSet::new();
        let mut normal_count = 0usize;
        let mut explicit_count = 0usize;
        let mut fatal_count = 0usize;
        let mut covered_fatal_signals = HashSet::new();
        let mut has_crash_sig = false;
        let mut has_oom = false;
        let mut has_disk_full = false;
        let mut has_runtime_panic = false;
        let mut has_server_stopped = false;

        for case in &corpus {
            assert!(ids.insert(case.id), "duplicate corpus id: {}", case.id);
            match case.polarity {
                WatchdogCorpusPolarity::NormalOrRecordOnly => {
                    assert_eq!(case.expected_tier, WatchdogClassificationTier::RecordOnly);
                    normal_count += 1;
                }
                WatchdogCorpusPolarity::ExplicitDiagnosis => {
                    assert_eq!(
                        case.expected_tier,
                        WatchdogClassificationTier::ExplicitDiagnosis
                    );
                    explicit_count += 1;
                }
                WatchdogCorpusPolarity::FatalAnomaly => {
                    assert_eq!(case.expected_tier, WatchdogClassificationTier::FatalPattern);
                    fatal_count += 1;
                    if let WatchdogClassificationReason::MatchedFatalPattern { pattern } =
                        case.expected_reason
                    {
                        match pattern {
                            WatchdogFatalPattern::FatalSignal { signal } => {
                                covered_fatal_signals.insert(signal);
                            }
                            WatchdogFatalPattern::ProcessCrashSignature => has_crash_sig = true,
                            WatchdogFatalPattern::OutOfMemory => has_oom = true,
                            WatchdogFatalPattern::DiskFull => has_disk_full = true,
                            WatchdogFatalPattern::RuntimeFatalPanic => has_runtime_panic = true,
                            WatchdogFatalPattern::AiServerStopped => has_server_stopped = true,
                        }
                    }
                }
            }
        }

        assert!(
            normal_count >= 15,
            "expected rich normal/false-positive coverage"
        );
        assert!(
            explicit_count >= 7,
            "expected explicit-diagnosis boundary coverage"
        );
        assert!(fatal_count >= 15, "expected fatal-pattern coverage");

        // Every enumerated fatal signal must have at least one corpus case
        for &sig in FATAL_SIGNAL_NUMBERS {
            assert!(
                covered_fatal_signals.contains(&sig),
                "FATAL_SIGNAL_NUMBERS signal {sig} missing from corpus"
            );
        }
        assert!(has_crash_sig);
        assert!(has_oom);
        assert!(has_disk_full);
        assert!(has_runtime_panic);
        assert!(has_server_stopped);
    }
}
