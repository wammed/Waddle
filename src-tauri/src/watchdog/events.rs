//! Phase 5 Step 5.1: Watchdog event source types and Phase 7 ingestion boundaries.
//!
//! Scope constraints (Phase 5 kickoff decisions, 2026-12-17):
//! - Watchdog is strictly passive/observational (`D-C4`: never executes commands or mutates files).
//! - Non-zero exit codes alone (e.g., `grep`/`diff` = 1, Ctrl+C = 130, SIGPIPE = 141) do not
//!   imply an anomaly; Step 5.2 defines fatal-pattern classification and fixed exclusions.
//! - Claims that an AI server stopped require explicit connection-check failure evidence, never
//!   output pattern matching alone.
//! - No live Execution Engine path, UI presentation, or audit-log wiring is implemented here.

use crate::ai_backend::{BackendKind, ConnectionState};
use crate::execution_types::{
    CommandOrigin, CommandRequest, CommandResult, CommandState, ExecutionRecord, ExecutionSource,
    MeasurementProvenance, TerminalEvent, TerminalEventKind, TrustLevel,
};
use crate::secret_masker::mask_all;
use serde::{Deserialize, Serialize};

/// Origin stream feeding an event into Watchdog.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WatchdogEventSourceKind {
    /// Phase 2 `ExecutionTracker` / OSC 133/633 lifecycle completion (`ExecutionRecord` or `CommandEnd`).
    PtyCommandLifecycle,
    /// PTY child process termination (`pty-exit-*` / `TerminalEventKind::ProcessExit`).
    PtyProcessExit,
    /// Future Phase 7 Execution Engine completion (`CommandRequest` + `CommandResult`).
    ExecutionEngine,
}

/// Structural representation of how a command or PTY process ended.
///
/// Step 5.1 records termination facts without fabricating missing exit codes and without
/// classifying normal non-zero / signal exits (1, 130, 141, ...) as errors (deferred to Step 5.2).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum WatchdogTerminationKind {
    /// Command completed normally with exit code `0`.
    CompletedZero,
    /// Command exited with a non-zero status code outside the POSIX `129..=255` signal range.
    NonZeroExit { code: i32 },
    /// Process/command terminated by a POSIX signal (e.g. `130` -> signal `2`, `141` -> signal `13`).
    SignalExit {
        signal: i32,
        raw_exit_code: Option<i32>,
    },
    /// Active command was interrupted or aborted on PTY exit without a final signal/exit code.
    ProcessAborted,
    /// Exit status was unobserved or marked inconsistent; never fabricated as `0` or `1`.
    Unknown,
}

impl WatchdogTerminationKind {
    /// Builds termination metadata from canonical `CommandState`, optional `exit_code`, and `inconsistent`.
    pub fn from_observation(
        status: CommandState,
        exit_code: Option<i32>,
        inconsistent: bool,
    ) -> Self {
        if inconsistent {
            return Self::Unknown;
        }

        if status == CommandState::Interrupted {
            return match exit_code {
                Some(code) if (129..=255).contains(&code) => Self::SignalExit {
                    signal: code - 128,
                    raw_exit_code: Some(code),
                },
                _ => Self::ProcessAborted,
            };
        }

        match exit_code {
            Some(0) => Self::CompletedZero,
            Some(code) if (129..=255).contains(&code) => Self::SignalExit {
                signal: code - 128,
                raw_exit_code: Some(code),
            },
            Some(code) => Self::NonZeroExit { code },
            None => Self::Unknown,
        }
    }

    /// Constructs a `SignalExit` when an OS wait status reports a signal number directly.
    pub const fn from_signal(signal: i32, raw_exit_code: Option<i32>) -> Self {
        Self::SignalExit {
            signal,
            raw_exit_code,
        }
    }
}

/// Normalized command/process termination event consumed at the Watchdog ingress boundary.
///
/// All command strings and output snippets stored on this type are masked.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WatchdogCommandEvent {
    pub event_id: String,
    pub session_id: String,
    /// Pane ID when a frontend pane exists (`None` on headless Agent paths; never substituted with `session_id`).
    pub pane_id: Option<String>,
    /// Frontend terminal ID (empty string when no frontend pane exists, e.g. Agent path; never substituted with `session_id`).
    pub terminal_id: String,
    pub command_id: Option<String>,
    pub request_id: Option<String>,
    pub run_id: Option<String>,
    pub source_kind: WatchdogEventSourceKind,
    pub execution_source: ExecutionSource,
    pub command_origin: Option<CommandOrigin>,
    pub command_masked: Option<String>,
    pub cwd: Option<String>,
    pub termination: WatchdogTerminationKind,
    pub exit_code: Option<i32>,
    pub trust: TrustLevel,
    pub provenance: Option<MeasurementProvenance>,
    pub inconsistent: bool,
    pub inconsistency_reason: Option<String>,
    pub output_masked: String,
    pub output_truncated: bool,
    pub occurred_at_ms: i64,
    pub duration_ms: Option<u64>,
}

impl WatchdogCommandEvent {
    /// Adapts a finalized Phase 2 `ExecutionRecord` into a Watchdog event without fabricating
    /// missing or inconsistent exit codes.
    pub fn from_execution_record(record: &ExecutionRecord, occurred_at_ms: i64) -> Self {
        let effective_exit_code = if record.inconsistent {
            None
        } else {
            record.exit_code
        };
        let effective_trust = if record.inconsistent {
            TrustLevel::Unknown
        } else {
            record.trust
        };
        let command_masked = record
            .masked_command
            .as_deref()
            .or(record.command.as_deref())
            .map(|cmd| mask_all(cmd).masked_text);
        let duration_ms = match (record.started_at, record.finished_at) {
            (Some(start), Some(end)) if end >= start => Some((end - start) as u64),
            _ => None,
        };
        let provenance = match (record.osc133, record.command_origin) {
            (true, _) => Some(MeasurementProvenance::Osc),
            (false, CommandOrigin::InputTracking) => Some(MeasurementProvenance::Manual),
            _ => None,
        };

        Self {
            event_id: format!("wd_rec_{}", record.id),
            session_id: record.session_id.clone(),
            pane_id: Some(record.pane_id.clone()),
            terminal_id: record.terminal_id.clone(),
            command_id: Some(record.id.clone()),
            request_id: None,
            run_id: record.agent_run_id.clone(),
            source_kind: WatchdogEventSourceKind::PtyCommandLifecycle,
            execution_source: record.source,
            command_origin: Some(record.command_origin),
            command_masked,
            cwd: Some(record.cwd.clone()).filter(|c| !c.is_empty()),
            termination: WatchdogTerminationKind::from_observation(
                record.status,
                effective_exit_code,
                record.inconsistent,
            ),
            exit_code: effective_exit_code,
            trust: effective_trust,
            provenance,
            inconsistent: record.inconsistent,
            inconsistency_reason: record.inconsistency_reason.clone(),
            output_masked: mask_all(&record.output).masked_text,
            output_truncated: record.truncated,
            occurred_at_ms: record.finished_at.unwrap_or(occurred_at_ms),
            duration_ms,
        }
    }

    /// Adapts a `TerminalEvent` (`CommandEnd` or `ProcessExit` only) into a Watchdog event.
    /// Non-termination lifecycle events (`PromptStart`, `CwdChanged`, etc.) return `None`.
    pub fn from_terminal_event(event: &TerminalEvent) -> Option<Self> {
        let (source_kind, status, provenance) = match event.kind {
            TerminalEventKind::CommandEnd => {
                let status = CommandState::from_exit_code(event.exit_code, false);
                (
                    WatchdogEventSourceKind::PtyCommandLifecycle,
                    status,
                    Some(MeasurementProvenance::Osc),
                )
            }
            TerminalEventKind::ProcessExit => (
                WatchdogEventSourceKind::PtyProcessExit,
                CommandState::Interrupted,
                Some(MeasurementProvenance::OsExit),
            ),
            _ => return None,
        };

        Some(Self {
            event_id: format!("wd_evt_{}", event.id),
            session_id: event.session_id.clone(),
            pane_id: Some(event.pane_id.clone()),
            terminal_id: event.terminal_id.clone(),
            command_id: event.command_id.clone(),
            request_id: None,
            run_id: None,
            source_kind,
            execution_source: ExecutionSource::User,
            command_origin: None,
            command_masked: None,
            cwd: event.cwd.clone(),
            termination: WatchdogTerminationKind::from_observation(status, event.exit_code, false),
            exit_code: event.exit_code,
            trust: event.trust,
            provenance,
            inconsistent: false,
            inconsistency_reason: event.detail.clone(),
            output_masked: String::new(),
            output_truncated: false,
            occurred_at_ms: event.timestamp_ms,
            duration_ms: None,
        })
    }

    /// Phase 7 Execution Engine boundary adapter: converts `(CommandRequest, CommandResult)`
    /// into a `WatchdogCommandEvent` without coupling Phase 5 to a live Execution Engine.
    pub fn from_execution_engine(
        request: &CommandRequest,
        result: &CommandResult,
        occurred_at_ms: i64,
    ) -> Self {
        let inconsistent = result.status == CommandState::Unknown && result.exit_code.is_some();
        let effective_exit_code = if inconsistent { None } else { result.exit_code };
        let effective_trust = if inconsistent {
            TrustLevel::Unknown
        } else {
            result.trust
        };

        // Step 9.3 Decision 1 / Step 9.6: preserve CommandRequest.pane_id as Option<String>
        // (None stays None on Agent path; never substitute session_id). terminal_id stays empty
        // string when pane_id is absent (no frontend terminal pane).
        let pane_id = request.pane_id.clone();
        let terminal_id = pane_id.clone().unwrap_or_default();
        Self {
            event_id: format!("wd_eng_{}", request.request_id),
            session_id: request.session_id.clone(),
            pane_id,
            terminal_id,
            command_id: None,
            request_id: Some(request.request_id.clone()),
            run_id: request.run_id.clone(),
            source_kind: WatchdogEventSourceKind::ExecutionEngine,
            execution_source: request.source,
            command_origin: Some(match request.source {
                ExecutionSource::Agent => CommandOrigin::Agent,
                ExecutionSource::User | ExecutionSource::Pipeline => CommandOrigin::InputTracking,
            }),
            command_masked: Some(mask_all(&request.raw_command).masked_text),
            cwd: Some(request.cwd.clone()).filter(|c| !c.is_empty()),
            termination: WatchdogTerminationKind::from_observation(
                result.status,
                effective_exit_code,
                inconsistent,
            ),
            exit_code: effective_exit_code,
            trust: effective_trust,
            provenance: Some(result.provenance),
            inconsistent,
            inconsistency_reason: None,
            output_masked: mask_all(&result.output_masked).masked_text,
            output_truncated: result.output_truncated,
            occurred_at_ms,
            duration_ms: result.duration_ms,
        }
    }
}

/// Type-level mode for Watchdog command exclusions.
///
/// Phase 5 uses `FixedDefault` only; user-configurable exclusion editing is out of scope.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WatchdogExclusionMode {
    #[default]
    FixedDefault,
}

/// Type placeholder reserving configuration schema room for command exclusion customization
/// while keeping Phase 5 exclusions fixed (`WatchdogExclusionMode::FixedDefault`).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct WatchdogExclusionConfigSlot {
    #[serde(default)]
    pub mode: WatchdogExclusionMode,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub extra_excluded_commands: Vec<String>,
}

/// Evidence gate ensuring Watchdog never claims an AI server stopped based solely on
/// terminal output pattern matches.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum WatchdogServerHealthEvidence {
    #[default]
    Unverified,
    VerifiedByConnectionCheck {
        backend: BackendKind,
        state: ConnectionState,
    },
}

impl WatchdogServerHealthEvidence {
    /// Returns `true` only when an explicit connection check observed a non-connected state.
    pub const fn permits_server_stopped_claim(&self) -> bool {
        match self {
            Self::Unverified => false,
            Self::VerifiedByConnectionCheck { state, .. } => {
                !matches!(state, ConnectionState::Connected)
            }
        }
    }
}

/// Result returned by `WatchdogEventSink::ingest_command_event`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WatchdogIngressStatus {
    /// Event accepted into the Watchdog boundary for downstream Step 5.2+ handling.
    Accepted,
    /// Event skipped because Watchdog is disabled.
    Disabled,
}

/// Phase 5 boundary trait for receiving command/process termination events from PTY lifecycle
/// trackers or future Phase 7 Execution Engine runners.
///
/// Implementations must remain strictly non-executing (`D-C4`).
pub trait WatchdogEventSink: Send + Sync {
    fn ingest_command_event(&self, event: WatchdogCommandEvent) -> WatchdogIngressStatus;
}

/// Inert default sink used when Watchdog is disabled or not yet wired to a classifier.
#[derive(Debug, Clone, Copy, Default)]
pub struct NoopWatchdogEventSink {
    pub enabled: bool,
}

impl WatchdogEventSink for NoopWatchdogEventSink {
    fn ingest_command_event(&self, _event: WatchdogCommandEvent) -> WatchdogIngressStatus {
        if self.enabled {
            WatchdogIngressStatus::Accepted
        } else {
            WatchdogIngressStatus::Disabled
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use parking_lot::Mutex;

    struct RecordingBoundarySink {
        enabled: bool,
        events: Mutex<Vec<WatchdogCommandEvent>>,
    }

    impl RecordingBoundarySink {
        fn new(enabled: bool) -> Self {
            Self {
                enabled,
                events: Mutex::new(Vec::new()),
            }
        }
    }

    impl WatchdogEventSink for RecordingBoundarySink {
        fn ingest_command_event(&self, event: WatchdogCommandEvent) -> WatchdogIngressStatus {
            if !self.enabled {
                return WatchdogIngressStatus::Disabled;
            }
            self.events.lock().push(event);
            WatchdogIngressStatus::Accepted
        }
    }

    #[test]
    fn test_termination_kind_distinguishes_zero_nonzero_signal_aborted_and_unknown() {
        assert_eq!(
            WatchdogTerminationKind::from_observation(CommandState::Completed, Some(0), false),
            WatchdogTerminationKind::CompletedZero
        );
        assert_eq!(
            WatchdogTerminationKind::from_observation(CommandState::Failed, Some(1), false),
            WatchdogTerminationKind::NonZeroExit { code: 1 }
        );
        assert_eq!(
            WatchdogTerminationKind::from_observation(CommandState::Interrupted, Some(130), false),
            WatchdogTerminationKind::SignalExit {
                signal: 2,
                raw_exit_code: Some(130)
            }
        );
        assert_eq!(
            WatchdogTerminationKind::from_observation(CommandState::Failed, Some(141), false),
            WatchdogTerminationKind::SignalExit {
                signal: 13,
                raw_exit_code: Some(141)
            }
        );
        assert_eq!(
            WatchdogTerminationKind::from_observation(CommandState::Failed, Some(139), false),
            WatchdogTerminationKind::SignalExit {
                signal: 11,
                raw_exit_code: Some(139)
            }
        );
        assert_eq!(
            WatchdogTerminationKind::from_observation(CommandState::Interrupted, None, false),
            WatchdogTerminationKind::ProcessAborted
        );
        assert_eq!(
            WatchdogTerminationKind::from_observation(CommandState::Unknown, None, false),
            WatchdogTerminationKind::Unknown
        );
        // Inconsistent observations never fabricate 0/1 or signal exits
        assert_eq!(
            WatchdogTerminationKind::from_observation(CommandState::Completed, Some(0), true),
            WatchdogTerminationKind::Unknown
        );
        assert_eq!(
            WatchdogTerminationKind::from_signal(15, None),
            WatchdogTerminationKind::SignalExit {
                signal: 15,
                raw_exit_code: None
            }
        );
    }

    #[test]
    fn test_from_execution_record_preserves_provenance_masks_and_never_fabricates_exit_code() {
        let mut record = ExecutionRecord::new_pending(
            "rec-42".to_string(),
            "pane-1".to_string(),
            "term-1".to_string(),
            "sess-1".to_string(),
            ExecutionSource::User,
            CommandOrigin::Osc633,
            "/tmp/work".to_string(),
        );
        record.started_at = Some(1000);
        record.osc133 = true;
        record.trust = TrustLevel::Confirmed;
        let fake_bearer = ["super-secret", "jwt"].join("-");
        record.command = Some(format!(
            "curl -H '{}: {} {}' http://127.0.0.1:8080",
            "Authorization", "Bearer", fake_bearer
        ));
        record.masked_command = None;
        record.finalize(crate::execution_types::FinalizeExecution {
            exit_code: Some(1),
            finished_at: 1250,
            masked_output: "error: something happened".to_string(),
            truncated: false,
            interrupted: false,
            inconsistent: false,
            inconsistency_reason: None,
        });

        let event = WatchdogCommandEvent::from_execution_record(&record, 1250);
        assert_eq!(event.pane_id.as_deref(), Some("pane-1"));
        assert_eq!(
            event.source_kind,
            WatchdogEventSourceKind::PtyCommandLifecycle
        );
        assert_eq!(
            event.termination,
            WatchdogTerminationKind::NonZeroExit { code: 1 }
        );
        assert_eq!(event.exit_code, Some(1));
        assert_eq!(event.duration_ms, Some(250));
        assert_eq!(event.provenance, Some(MeasurementProvenance::Osc));
        assert!(!event
            .command_masked
            .as_deref()
            .unwrap()
            .contains(&fake_bearer));

        // Inconsistent record drops exit_code and becomes Unknown
        record.finalize(crate::execution_types::FinalizeExecution {
            exit_code: Some(2),
            finished_at: 1300,
            masked_output: String::new(),
            truncated: false,
            interrupted: false,
            inconsistent: true,
            inconsistency_reason: Some("duplicate_osc_133_d".to_string()),
        });
        let inconsistent_ev = WatchdogCommandEvent::from_execution_record(&record, 1300);
        assert_eq!(inconsistent_ev.exit_code, None);
        assert_eq!(
            inconsistent_ev.termination,
            WatchdogTerminationKind::Unknown
        );
        assert_eq!(inconsistent_ev.trust, TrustLevel::Unknown);
        assert!(inconsistent_ev.inconsistent);
    }

    #[test]
    fn test_from_terminal_event_filters_to_termination_events_only() {
        let prompt_ev = TerminalEvent {
            id: "ev-prompt".to_string(),
            kind: TerminalEventKind::PromptStart,
            terminal_id: "term-1".to_string(),
            session_id: "sess-1".to_string(),
            pane_id: "pane-1".to_string(),
            command_id: None,
            timestamp_ms: 100,
            exit_code: None,
            cwd: Some("/tmp".to_string()),
            trust: TrustLevel::Confirmed,
            detail: None,
        };
        assert!(WatchdogCommandEvent::from_terminal_event(&prompt_ev).is_none());

        let cmd_end = TerminalEvent {
            id: "ev-end".to_string(),
            kind: TerminalEventKind::CommandEnd,
            terminal_id: "term-1".to_string(),
            session_id: "sess-1".to_string(),
            pane_id: "pane-1".to_string(),
            command_id: Some("cmd-1".to_string()),
            timestamp_ms: 200,
            exit_code: Some(0),
            cwd: Some("/tmp".to_string()),
            trust: TrustLevel::Confirmed,
            detail: Some("completed".to_string()),
        };
        let mapped_end = WatchdogCommandEvent::from_terminal_event(&cmd_end).unwrap();
        assert_eq!(mapped_end.pane_id.as_deref(), Some("pane-1"));
        assert_eq!(
            mapped_end.source_kind,
            WatchdogEventSourceKind::PtyCommandLifecycle
        );
        assert_eq!(
            mapped_end.termination,
            WatchdogTerminationKind::CompletedZero
        );

        let proc_exit = TerminalEvent {
            id: "ev-exit".to_string(),
            kind: TerminalEventKind::ProcessExit,
            terminal_id: "term-1".to_string(),
            session_id: "sess-1".to_string(),
            pane_id: "pane-1".to_string(),
            command_id: Some("cmd-2".to_string()),
            timestamp_ms: 300,
            exit_code: None,
            cwd: Some("/tmp".to_string()),
            trust: TrustLevel::Unknown,
            detail: Some("pty_process_exit".to_string()),
        };
        let mapped_exit = WatchdogCommandEvent::from_terminal_event(&proc_exit).unwrap();
        assert_eq!(mapped_exit.pane_id.as_deref(), Some("pane-1"));
        assert_eq!(
            mapped_exit.source_kind,
            WatchdogEventSourceKind::PtyProcessExit
        );
        assert_eq!(
            mapped_exit.termination,
            WatchdogTerminationKind::ProcessAborted
        );
    }

    #[test]
    fn test_phase7_execution_engine_boundary_and_sink_isolation() {
        let fake_api_key = ["sk", "secret1234567890abcd"].join("-");
        let req = CommandRequest {
            request_id: "req-99".to_string(),
            source: ExecutionSource::Agent,
            session_id: "sess-1".to_string(),
            pane_id: Some("pane-1".to_string()),
            run_id: Some("run-7".to_string()),
            step_index: Some(2),
            raw_command: format!("OPENAI_API_KEY={} cargo test", fake_api_key),
            cwd: "/home/user/repo".to_string(),
            approval_ticket_id: Some("ticket-1".to_string()),
            policy_decision: None,
            approval_request_id: None,
            pipeline_segments: None,
        };
        let res = CommandResult {
            request_id: "req-99".to_string(),
            status: CommandState::Failed,
            exit_code: Some(139),
            trust: TrustLevel::Confirmed,
            provenance: MeasurementProvenance::OsExit,
            output_masked: "Segmentation fault (core dumped)".to_string(),
            output_truncated: false,
            duration_ms: Some(45),
            started_at_ms: None,
            finished_at_ms: None,
            termination_reason: None,
        };

        let event = WatchdogCommandEvent::from_execution_engine(&req, &res, 5000);
        assert_eq!(event.pane_id.as_deref(), Some("pane-1"));
        assert_eq!(event.source_kind, WatchdogEventSourceKind::ExecutionEngine);
        assert_eq!(event.request_id.as_deref(), Some("req-99"));
        assert_eq!(event.run_id.as_deref(), Some("run-7"));
        assert_eq!(event.provenance, Some(MeasurementProvenance::OsExit));
        assert_eq!(
            event.termination,
            WatchdogTerminationKind::SignalExit {
                signal: 11,
                raw_exit_code: Some(139)
            }
        );
        assert!(!event
            .command_masked
            .as_deref()
            .unwrap()
            .contains(&fake_api_key));

        let disabled_sink = RecordingBoundarySink::new(false);
        assert_eq!(
            disabled_sink.ingest_command_event(event.clone()),
            WatchdogIngressStatus::Disabled
        );
        assert!(disabled_sink.events.lock().is_empty());

        let enabled_sink = RecordingBoundarySink::new(true);
        assert_eq!(
            enabled_sink.ingest_command_event(event.clone()),
            WatchdogIngressStatus::Accepted
        );
        assert_eq!(enabled_sink.events.lock().len(), 1);

        // Serde roundtrip check
        let json = serde_json::to_string(&event).unwrap();
        let back: WatchdogCommandEvent = serde_json::from_str(&json).unwrap();
        assert_eq!(back, event);
    }

    #[test]
    fn test_server_health_evidence_and_exclusion_slot_defaults() {
        assert!(!WatchdogServerHealthEvidence::Unverified.permits_server_stopped_claim());
        assert!(!WatchdogServerHealthEvidence::VerifiedByConnectionCheck {
            backend: BackendKind::Ollama,
            state: ConnectionState::Connected,
        }
        .permits_server_stopped_claim());
        assert!(WatchdogServerHealthEvidence::VerifiedByConnectionCheck {
            backend: BackendKind::Ollama,
            state: ConnectionState::Disconnected,
        }
        .permits_server_stopped_claim());
        assert!(WatchdogServerHealthEvidence::VerifiedByConnectionCheck {
            backend: BackendKind::OpenAiCompatible,
            state: ConnectionState::Error,
        }
        .permits_server_stopped_claim());

        let slot = WatchdogExclusionConfigSlot::default();
        assert_eq!(slot.mode, WatchdogExclusionMode::FixedDefault);
        assert!(slot.extra_excluded_commands.is_empty());
        let json = serde_json::to_string(&slot).unwrap();
        let back: WatchdogExclusionConfigSlot = serde_json::from_str(&json).unwrap();
        assert_eq!(back, slot);
    }

    #[test]
    fn test_step9_6_from_execution_engine_preserves_none_pane_id() {
        let req = CommandRequest {
            request_id: "req-no-pane".to_string(),
            source: ExecutionSource::Agent,
            session_id: "sess-agent-only".to_string(),
            pane_id: None,
            run_id: Some("run-96".to_string()),
            step_index: Some(1),
            raw_command: "pwd".to_string(),
            cwd: "/tmp".to_string(),
            approval_ticket_id: None,
            policy_decision: None,
            approval_request_id: None,
            pipeline_segments: None,
        };
        let res = CommandResult {
            request_id: "req-no-pane".to_string(),
            status: CommandState::Completed,
            exit_code: Some(0),
            trust: TrustLevel::Confirmed,
            provenance: MeasurementProvenance::Osc,
            output_masked: "/tmp".to_string(),
            output_truncated: false,
            duration_ms: Some(10),
            started_at_ms: Some(100),
            finished_at_ms: Some(110),
            termination_reason: None,
        };

        let event = WatchdogCommandEvent::from_execution_engine(&req, &res, 110);
        assert_eq!(event.pane_id, None);
        assert_eq!(event.terminal_id, "");
        assert_eq!(event.session_id, "sess-agent-only");
        assert_eq!(event.source_kind, WatchdogEventSourceKind::ExecutionEngine);
        assert_eq!(event.execution_source, ExecutionSource::Agent);
        assert_eq!(event.run_id.as_deref(), Some("run-96"));
    }
}
