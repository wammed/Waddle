//! Phase 7 Step 7.4: Process Supervisor (unified interactive-shell execution engine).
//!
//! Unifies both execution routes through a single Supervisor (`D-P7-02`):
//! - **AgentSafe** (unattended): `SupervisorAgentSafeExecutor` implements Phase 4's
//!   `AgentSafeCommandExecutor`, accepting only verified `&AgentSafeCommand`.
//! - **AgentReview** (approved): `ProcessSupervisor::execute_approved_step` consumes
//!   the Phase 6 single-use ticket via `consume_issued_ticket_for_phase7_with_audit`
//!   immediately before executing `permit.raw_command()` in `permit.cwd()`.
//!
//! Security & runtime invariants:
//! - **No direct process spawning**: commands are written verbatim (plus `\n`, no
//!   re-serialization per `D-P0-06`) into the interactive shell managed by `PtyManager`.
//! - **OSC 133 v1 limitation**: completion is determined by the first `OSC 133;D`
//!   observed after `OSC 133;C`. Forged `D` sequences emitted inside command output
//!   are NOT verified against a nonce in v1 (nonce verification is deferred).
//! - **Interrupt semantics (`D-P7-04`)**: when the Supervisor sends `\x03` (timeout or
//!   external interrupt request via `request_interrupt`), a subsequent `D;130` is
//!   classified as `CommandState::Interrupted` (never `Failed`). An un-interrupted
//!   `D;130` remains `CommandState::Failed`. If `D` does not arrive after interrupt,
//!   the step ends as `CommandState::Unknown` and the shell process is NOT killed.
//! - **Serialization**: at most one active command executes per `session_id`; concurrent
//!   submissions fail immediately with `SupervisorError::SessionBusy`.
//! - **Output limit & masking**: raw capture is capped at `secret_masker::HISTORY_OUTPUT_MAX_BYTES`
//!   (64 KiB) and finalized through `secret_masker::sanitize_output_for_history`.

use crate::agent::approval_gate::ApprovalGate;
use crate::agent::investigation::AgentSafeCommandExecutor;
use crate::agent::run_state::{AgentRun, AgentRunState, RunStateError, RunTransitionReason};
use crate::agent::types::{AgentSafeCommand, DEFAULT_STEP_TIMEOUT_SECS};
use crate::agent_review::approval::{
    ApprovalModelError, ApprovalRegistry, Phase7ApprovedExecutionPermit,
};
use crate::agent_review::normalization::AgentNormalizationContext;
use crate::command_policy::PipelineSafeCommand;
use crate::execution_adapter::{
    build_agent_safe_command_request, build_approved_command_request, resolve_safe_cwd,
    validate_agent_safe_request, validate_approved_request, validate_pipeline_approved_request,
    validate_pipeline_safe_request, ExecutionAdapter, ExecutionEventSink,
};
use crate::execution_types::{
    CommandRequest, CommandResult, CommandState, ExecutionRecord, MeasurementProvenance,
    TerminationReason, TrustLevel,
};
use crate::history_store::HistoryStore;
use crate::pty::{PtyManager, SessionLockError};
use crate::secret_masker::{sanitize_output_for_history, HISTORY_OUTPUT_MAX_BYTES};
use futures_util::future::BoxFuture;
use parking_lot::Mutex;
use std::collections::{HashMap, HashSet};
use std::fmt;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

/// Maximum buffered characters inside a single unterminated OSC sequence before falling back to text.
const MAX_OSC_PAYLOAD_CHARS: usize = 4096;

/// Default grace period to wait for `OSC 133;D` after sending `\x03` on step timeout (`D-P7-04`).
pub const DEFAULT_INTERRUPT_GRACE_SECS: u64 = 5;

/// Parsed OSC 133 lifecycle marker (`C` and `D`; `A`/`B` are ignored as execution events).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Osc133Event {
    /// `OSC 133;C[;...]` — command execution started.
    CommandStart,
    /// `OSC 133;D[;<exit_code>[;...]]` — command finished (`None` when exit code is missing/invalid).
    CommandEnd { exit_code: Option<i32> },
}

/// Output segment produced by `Osc133Parser::push`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Osc133Segment {
    Text(String),
    Event(Osc133Event),
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum OscState {
    Normal,
    SawEsc,
    InOsc { buf: String },
    InOscSawEsc { buf: String },
}

/// Streaming state-machine parser for OSC 133 `C`/`D` across arbitrary chunk boundaries.
///
/// Supports both `BEL` (`\x07`) and `ST` (`\x1b\\`) terminators as well as optional
/// `;key=value` parameters (e.g., Fish 4.0+ `133;C;cmdline_url=...`). Non-`C`/`D` OSC
/// sequences (including `133;A`, `133;B`, `7;...`, `633;E;...`) pass through as text.
#[derive(Debug, Clone)]
pub struct Osc133Parser {
    state: OscState,
}

impl Default for Osc133Parser {
    fn default() -> Self {
        Self::new()
    }
}

impl Osc133Parser {
    pub fn new() -> Self {
        Self {
            state: OscState::Normal,
        }
    }

    pub fn push(&mut self, chunk: &str) -> Vec<Osc133Segment> {
        let mut segments = Vec::new();
        let mut text_buf = String::new();

        let flush_text = |segments: &mut Vec<Osc133Segment>, buf: &mut String| {
            if !buf.is_empty() {
                segments.push(Osc133Segment::Text(std::mem::take(buf)));
            }
        };

        for ch in chunk.chars() {
            match std::mem::replace(&mut self.state, OscState::Normal) {
                OscState::Normal => {
                    if ch == '\x1b' {
                        self.state = OscState::SawEsc;
                    } else {
                        text_buf.push(ch);
                        self.state = OscState::Normal;
                    }
                }
                OscState::SawEsc => {
                    if ch == ']' {
                        self.state = OscState::InOsc { buf: String::new() };
                    } else if ch == '\x1b' {
                        text_buf.push('\x1b');
                        self.state = OscState::SawEsc;
                    } else {
                        text_buf.push('\x1b');
                        text_buf.push(ch);
                        self.state = OscState::Normal;
                    }
                }
                OscState::InOsc { mut buf } => {
                    if ch == '\x07' {
                        if let Some(event) = parse_osc133_event(&buf) {
                            flush_text(&mut segments, &mut text_buf);
                            segments.push(Osc133Segment::Event(event));
                        } else {
                            text_buf.push_str("\x1b]");
                            text_buf.push_str(&buf);
                            text_buf.push('\x07');
                        }
                        self.state = OscState::Normal;
                    } else if ch == '\x1b' {
                        self.state = OscState::InOscSawEsc { buf };
                    } else if buf.len() >= MAX_OSC_PAYLOAD_CHARS {
                        // Bail out on runaway unterminated OSC sequence to bound memory.
                        text_buf.push_str("\x1b]");
                        text_buf.push_str(&buf);
                        text_buf.push(ch);
                        self.state = OscState::Normal;
                    } else {
                        buf.push(ch);
                        self.state = OscState::InOsc { buf };
                    }
                }
                OscState::InOscSawEsc { mut buf } => {
                    if ch == '\\' {
                        if let Some(event) = parse_osc133_event(&buf) {
                            flush_text(&mut segments, &mut text_buf);
                            segments.push(Osc133Segment::Event(event));
                        } else {
                            text_buf.push_str("\x1b]");
                            text_buf.push_str(&buf);
                            text_buf.push_str("\x1b\\");
                        }
                        self.state = OscState::Normal;
                    } else if ch == '\x07' {
                        text_buf.push_str("\x1b]");
                        text_buf.push_str(&buf);
                        text_buf.push('\x1b');
                        text_buf.push('\x07');
                        self.state = OscState::Normal;
                    } else if ch == '\x1b' {
                        buf.push('\x1b');
                        self.state = OscState::InOscSawEsc { buf };
                    } else {
                        buf.push('\x1b');
                        buf.push(ch);
                        self.state = OscState::InOsc { buf };
                    }
                }
            }
        }

        flush_text(&mut segments, &mut text_buf);
        segments
    }
}

fn parse_osc133_event(payload: &str) -> Option<Osc133Event> {
    if payload == "133;C" || payload.starts_with("133;C;") {
        return Some(Osc133Event::CommandStart);
    }
    if payload == "133;D" {
        return Some(Osc133Event::CommandEnd { exit_code: None });
    }
    if let Some(rest) = payload.strip_prefix("133;D;") {
        let code_token = rest.split(';').next().unwrap_or("");
        let exit_code = code_token.parse::<i32>().ok();
        return Some(Osc133Event::CommandEnd { exit_code });
    }
    None
}

/// Maps `(exit_code, interrupt_sent)` to canonical `CommandState` (`D-P7-04`).
///
/// - When `interrupt_sent == true` and `exit_code == Some(130)`, returns `CommandState::Interrupted`.
/// - When `interrupt_sent == false` and `exit_code == Some(130)`, returns `CommandState::Failed`.
/// - When `exit_code == None`, returns `CommandState::Unknown`.
pub fn classify_command_end(exit_code: Option<i32>, interrupt_sent: bool) -> CommandState {
    if interrupt_sent && exit_code == Some(130) {
        return CommandState::Interrupted;
    }
    CommandState::from_exit_code(exit_code, false)
}

/// Strongly typed error returned by `ProcessSupervisor`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SupervisorError {
    /// Another command is already executing on `session_id` (serialization guard).
    SessionBusy { session_id: String },
    /// Underlying PTY error (missing session, write error, dead shell).
    Pty(String),
    /// Session lock rejection on `PtyManager::write_for_agent` (Step 7.6).
    SessionLock(SessionLockError),
    /// Waiting for shell prompt timed out before command injection.
    PromptTimeout { session_id: String },
    /// Approved command's pinned `cwd` did not match the session's live cwd.
    CwdMismatch {
        session_id: String,
        expected_cwd: String,
        actual_cwd: String,
    },
    /// Run is not in `AgentRunState::Running` when executing an approved step.
    RunNotRunning { current: AgentRunState },
    /// No Step 7.3 approval binding was found for `(run_id, plan_revision, step_index)`.
    MissingApprovalBinding {
        run_id: String,
        plan_revision: u32,
        step_index: u32,
    },
    /// Phase 6 single-use ticket consumption failed; command was NOT executed.
    ApprovalConsume(ApprovalModelError),
    /// Post-execution ticket/audit outcome recording failed after the approved command ran.
    ExecutionResultRecord(ApprovalModelError),
    /// Updating `AgentRun` step state failed.
    RunState(RunStateError),
    /// `CommandRequest` failed closed against the typed proof (Step 9.3).
    RequestMismatch { detail: String },
}

impl From<SessionLockError> for SupervisorError {
    fn from(value: SessionLockError) -> Self {
        Self::SessionLock(value)
    }
}

impl From<ApprovalModelError> for SupervisorError {
    fn from(value: ApprovalModelError) -> Self {
        Self::ApprovalConsume(value)
    }
}

impl From<RunStateError> for SupervisorError {
    fn from(value: RunStateError) -> Self {
        Self::RunState(value)
    }
}

impl fmt::Display for SupervisorError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::SessionBusy { session_id } => {
                write!(f, "session '{}' already has an active command", session_id)
            }
            Self::Pty(err) => write!(f, "PTY error: {}", err),
            Self::SessionLock(err) => write!(f, "{}", err),
            Self::PromptTimeout { session_id } => {
                write!(f, "timed out waiting for shell prompt on '{}'", session_id)
            }
            Self::CwdMismatch {
                session_id,
                expected_cwd,
                actual_cwd,
            } => write!(
                f,
                "cwd mismatch on session '{}': expected '{}', got '{}'",
                session_id, expected_cwd, actual_cwd
            ),
            Self::RunNotRunning { current } => {
                write!(
                    f,
                    "approved execution requires Running state, got {:?}",
                    current
                )
            }
            Self::MissingApprovalBinding {
                run_id,
                plan_revision,
                step_index,
            } => write!(
                f,
                "missing approval binding for ({}, rev={}, step={})",
                run_id, plan_revision, step_index
            ),
            Self::ApprovalConsume(err) => write!(f, "approval ticket consume failed: {:?}", err),
            Self::ExecutionResultRecord(err) => {
                write!(f, "approved execution result record failed: {:?}", err)
            }
            Self::RunState(err) => write!(f, "{}", err),
            Self::RequestMismatch { detail } => {
                write!(f, "execution request mismatch (fail-closed): {}", detail)
            }
        }
    }
}

impl std::error::Error for SupervisorError {}

/// Reflects a Supervisor `CommandResult` into `AgentRun` (`CommandState` + cumulative step counter).
pub fn apply_command_result_to_run(
    run: &mut AgentRun,
    step_index: u32,
    result: &CommandResult,
) -> Result<(), RunStateError> {
    run.record_step_state(step_index, result.status)?;
    run.record_step_executed()?;
    Ok(())
}

struct ActiveSessionGuard {
    session_id: String,
    active_sessions: Arc<Mutex<HashSet<String>>>,
    active_pipeline_sessions: Arc<Mutex<HashSet<String>>>,
    active_interrupts: Arc<Mutex<HashMap<String, Arc<AtomicBool>>>>,
}

impl Drop for ActiveSessionGuard {
    fn drop(&mut self) {
        self.active_sessions.lock().remove(&self.session_id);
        self.active_pipeline_sessions
            .lock()
            .remove(&self.session_id);
        self.active_interrupts.lock().remove(&self.session_id);
    }
}

/// Unified Process Supervisor driving an interactive PTY shell via OSC 133 `C`/`D`.
pub struct ProcessSupervisor {
    step_timeout: Duration,
    interrupt_grace: Duration,
    active_sessions: Arc<Mutex<HashSet<String>>>,
    active_pipeline_sessions: Arc<Mutex<HashSet<String>>>,
    active_interrupts: Arc<Mutex<HashMap<String, Arc<AtomicBool>>>>,
    history_store: Arc<Mutex<Option<Arc<HistoryStore>>>>,
    event_sink: Arc<Mutex<Option<Arc<dyn ExecutionEventSink>>>>,
}

impl Default for ProcessSupervisor {
    fn default() -> Self {
        Self::new()
    }
}

impl ProcessSupervisor {
    /// Creates a Supervisor using the §7.3 default 120-second per-step timeout.
    pub fn new() -> Self {
        Self::with_timeouts(
            Duration::from_secs(DEFAULT_STEP_TIMEOUT_SECS),
            Duration::from_secs(DEFAULT_INTERRUPT_GRACE_SECS),
        )
    }

    pub fn with_timeouts(step_timeout: Duration, interrupt_grace: Duration) -> Self {
        Self {
            step_timeout,
            interrupt_grace,
            active_sessions: Arc::new(Mutex::new(HashSet::new())),
            active_pipeline_sessions: Arc::new(Mutex::new(HashSet::new())),
            active_interrupts: Arc::new(Mutex::new(HashMap::new())),
            history_store: Arc::new(Mutex::new(None)),
            event_sink: Arc::new(Mutex::new(None)),
        }
    }

    /// Attaches a `HistoryStore` (Step 9.7) used to record every executed Engine result across
    /// all 4 `ExecutionAdapter` entries (independent of `watchdog_enabled`).
    pub fn with_history_store(self, store: Arc<HistoryStore>) -> Self {
        *self.history_store.lock() = Some(store);
        self
    }

    /// Replaces or clears the `HistoryStore` on an existing supervisor.
    pub fn set_history_store(&self, store: Option<Arc<HistoryStore>>) {
        *self.history_store.lock() = store;
    }

    /// Attaches a passive `ExecutionEventSink` (Step 9.6 / `D-C4`) shared by all 4 adapter entries.
    pub fn with_event_sink(self, sink: Arc<dyn ExecutionEventSink>) -> Self {
        *self.event_sink.lock() = Some(sink);
        self
    }

    /// Replaces or clears the passive `ExecutionEventSink` on an existing supervisor.
    pub fn set_event_sink(&self, sink: Option<Arc<dyn ExecutionEventSink>>) {
        *self.event_sink.lock() = sink;
    }

    /// Single completion point invoked after any of the 4 `ExecutionAdapter` entries finishes
    /// an actual execution:
    /// 1. Converts `(request, result)` via `ExecutionRecord::from_execution_engine` and calls
    ///    `HistoryStore::upsert_record` (Step 9.7; runs regardless of `watchdog_enabled`).
    /// 2. Delivers `(request, result)` to `ExecutionEventSink` (Step 9.6 / Watchdog).
    ///
    /// Pre-execution rejections (`Err(SupervisorError)`) and Step 9.5 non-executed outcomes never
    /// pass through this point. Write/delivery failures are logged without altering the command
    /// result, run state, or Agent audit.
    fn notify_command_executed(&self, request: &CommandRequest, result: &CommandResult) {
        let history_store = self.history_store.lock().clone();
        if let Some(store) = history_store {
            let record = ExecutionRecord::from_execution_engine(request, result);
            if let Err(err) = store.upsert_record(&record) {
                eprintln!(
                    "[history] failed to record execution history for request_id={}: {}",
                    request.request_id, err
                );
            }
        }
        let sink = self.event_sink.lock().clone();
        let Some(sink) = sink else {
            return;
        };
        let occurred_at_ms = result.finished_at_ms.unwrap_or_else(current_epoch_ms);
        if let Err(err) = sink.on_command_executed(request, result, occurred_at_ms) {
            eprintln!(
                "[watchdog] failed to deliver execution event for request_id={}: {}",
                request.request_id, err
            );
        }
    }

    pub fn step_timeout(&self) -> Duration {
        self.step_timeout
    }

    pub fn interrupt_grace(&self) -> Duration {
        self.interrupt_grace
    }

    /// Returns `true` if a command is currently active on `session_id`.
    pub async fn is_session_busy(&self, session_id: &str) -> bool {
        self.active_sessions.lock().contains(session_id)
    }

    /// Interrupt primitive (used by timeout handling and Step 7.7 cancellation wiring).
    ///
    /// Marks the active step's interrupt flag so a subsequent `OSC 133;D;130` resolves to
    /// `CommandState::Interrupted` rather than `Failed`, and sends `\x03` (ETX) without
    /// killing the interactive shell (`D-P7-04`).
    pub async fn request_interrupt(
        &self,
        pty: &PtyManager,
        session_id: &str,
        run_id: &str,
    ) -> Result<bool, SupervisorError> {
        let maybe_flag = self.active_interrupts.lock().get(session_id).cloned();
        if let Some(flag) = maybe_flag {
            flag.store(true, Ordering::SeqCst);
            pty.write_for_agent(session_id, run_id, "\x03").await?;
            Ok(true)
        } else {
            Ok(false)
        }
    }

    /// Waits for an initial OSC 133 prompt marker (`133;B` or `133;A`) on `session_id`.
    ///
    /// Useful after spawning a headless interactive shell to confirm shell integration hooks
    /// are loaded before injecting the first command.
    pub async fn wait_for_shell_prompt(
        &self,
        pty: &PtyManager,
        session_id: &str,
        timeout: Duration,
    ) -> Result<(), SupervisorError> {
        let mut rx = pty
            .subscribe_output(session_id)
            .await
            .map_err(SupervisorError::Pty)?;
        pty.start_pty(session_id)
            .await
            .map_err(SupervisorError::Pty)?;

        let deadline = tokio::time::Instant::now() + timeout;
        let mut acc = String::new();
        loop {
            match tokio::time::timeout_at(deadline, rx.recv()).await {
                Ok(Some(chunk)) => {
                    acc.push_str(&chunk);
                    if acc.contains("133;B\x07")
                        || acc.contains("133;B\x1b\\")
                        || acc.contains("133;A\x07")
                        || acc.contains("133;A\x1b\\")
                    {
                        return Ok(());
                    }
                    if acc.len() > MAX_OSC_PAYLOAD_CHARS * 4 {
                        let keep_from = floor_char_boundary(&acc, acc.len() - 256);
                        acc.drain(..keep_from);
                    }
                }
                Ok(None) => {
                    return Err(SupervisorError::Pty(
                        "shell exited before prompt became ready".to_string(),
                    ));
                }
                Err(_) => {
                    return Err(SupervisorError::PromptTimeout {
                        session_id: session_id.to_string(),
                    });
                }
            }
        }
    }

    /// Core unified execution path for both AgentSafe and approved commands (`D-P7-02`).
    ///
    /// Writes `command + "\n"` verbatim to the interactive shell via `PtyManager::write_for_agent`
    /// (requiring `session_id` to be locked by `run_id`, Step 7.6) and observes OSC 133 `C`/`D`.
    #[allow(clippy::too_many_arguments)]
    pub async fn execute_in_session(
        &self,
        pty: &PtyManager,
        session_id: &str,
        run_id: &str,
        request_id: &str,
        command: &str,
        expected_cwd: Option<&str>,
    ) -> Result<CommandResult, SupervisorError> {
        self.execute_in_session_with_timeout(
            pty,
            session_id,
            run_id,
            request_id,
            command,
            expected_cwd,
            self.step_timeout,
            false,
        )
        .await
    }

    /// Pipeline-scoped variant of `execute_in_session` (Step 9.7).
    ///
    /// Tracks `session_id` in `active_pipeline_sessions` for the lifetime of the execution so
    /// `OSC 133;D;130` (Ctrl+C / SIGINT) classifies as `Interrupted` / `CancelledByUser` without
    /// altering Agent-path `D-P7-04` semantics (`is_pipeline = false`).
    #[allow(clippy::too_many_arguments)]
    async fn execute_pipeline_in_session(
        &self,
        pty: &PtyManager,
        session_id: &str,
        run_id: &str,
        request_id: &str,
        command: &str,
        expected_cwd: Option<&str>,
    ) -> Result<CommandResult, SupervisorError> {
        self.execute_in_session_with_timeout(
            pty,
            session_id,
            run_id,
            request_id,
            command,
            expected_cwd,
            self.step_timeout,
            true,
        )
        .await
    }

    #[allow(clippy::too_many_arguments)]
    async fn execute_in_session_with_timeout(
        &self,
        pty: &PtyManager,
        session_id: &str,
        run_id: &str,
        request_id: &str,
        command: &str,
        expected_cwd: Option<&str>,
        step_timeout: Duration,
        is_pipeline: bool,
    ) -> Result<CommandResult, SupervisorError> {
        // 1. Check optional expected cwd without injecting extra shell commands.
        if let Some(expected) = expected_cwd {
            let actual = pty
                .get_cwd(session_id)
                .await
                .map_err(SupervisorError::Pty)?;
            if !paths_match(expected, &actual) {
                return Err(SupervisorError::CwdMismatch {
                    session_id: session_id.to_string(),
                    expected_cwd: expected.to_string(),
                    actual_cwd: actual,
                });
            }
        }

        // 2. Acquire per-session serialization lock (reject concurrent execution immediately).
        let interrupt_flag = Arc::new(AtomicBool::new(false));
        {
            let mut active = self.active_sessions.lock();
            if !active.insert(session_id.to_string()) {
                return Err(SupervisorError::SessionBusy {
                    session_id: session_id.to_string(),
                });
            }
            if is_pipeline {
                self.active_pipeline_sessions
                    .lock()
                    .insert(session_id.to_string());
            }
            self.active_interrupts
                .lock()
                .insert(session_id.to_string(), Arc::clone(&interrupt_flag));
        }
        let _guard = ActiveSessionGuard {
            session_id: session_id.to_string(),
            active_sessions: Arc::clone(&self.active_sessions),
            active_pipeline_sessions: Arc::clone(&self.active_pipeline_sessions),
            active_interrupts: Arc::clone(&self.active_interrupts),
        };

        // 3. Subscribe BEFORE writing so fast commands cannot finish before observation starts.
        // Snapshot the user `\x03` counter baseline (Step 7.7) before sending the command.
        let baseline_user_interrupts = pty.user_interrupt_count(session_id).await.unwrap_or(0);
        let mut rx = pty
            .subscribe_output(session_id)
            .await
            .map_err(SupervisorError::Pty)?;

        // Measurement window starts immediately before injecting `command + "\n"` and ends
        // immediately before building `CommandResult`. Wall-clock end is clamped to >= start
        // so NTP slew cannot invert `started_at_ms <= finished_at_ms`.
        let started = Instant::now();
        let started_at_ms = current_epoch_ms();
        let payload = format!("{command}\n");
        pty.write_for_agent(session_id, run_id, &payload).await?;

        // 4. Observe OSC 133 C -> output -> D (first D after C completes in v1).
        let mut parser = Osc133Parser::new();
        let mut saw_start = false;
        let mut raw_output = String::new();
        let mut capture_truncated = false;
        let mut deadline = tokio::time::Instant::now() + step_timeout;
        let mut timed_out_and_interrupted = false;

        loop {
            match tokio::time::timeout_at(deadline, rx.recv()).await {
                Ok(Some(chunk)) => {
                    for seg in parser.push(&chunk) {
                        match seg {
                            Osc133Segment::Event(Osc133Event::CommandStart) => {
                                saw_start = true;
                                raw_output.clear();
                                capture_truncated = false;
                            }
                            Osc133Segment::Event(Osc133Event::CommandEnd { exit_code }) => {
                                if saw_start {
                                    let user_interrupted = pty
                                        .user_interrupt_count(session_id)
                                        .await
                                        .is_ok_and(|c| c > baseline_user_interrupts);
                                    let pipeline_sigint = is_pipeline
                                        && exit_code == Some(130)
                                        && self
                                            .active_pipeline_sessions
                                            .lock()
                                            .contains(session_id);
                                    let interrupted = interrupt_flag.load(Ordering::SeqCst)
                                        || user_interrupted
                                        || pipeline_sigint;
                                    let status = classify_command_end(exit_code, interrupted);
                                    let trust = if exit_code.is_some() {
                                        TrustLevel::Confirmed
                                    } else {
                                        TrustLevel::Unknown
                                    };
                                    let termination_reason = match status {
                                        CommandState::Completed => None,
                                        CommandState::Failed => {
                                            Some(TerminationReason::NonZeroExit)
                                        }
                                        CommandState::Interrupted => {
                                            if timed_out_and_interrupted {
                                                Some(TerminationReason::StepTimeout)
                                            } else {
                                                Some(TerminationReason::CancelledByUser)
                                            }
                                        }
                                        CommandState::Unknown => {
                                            Some(TerminationReason::MeasurementUnknown)
                                        }
                                        CommandState::Pending | CommandState::Running => {
                                            Some(TerminationReason::ExecutionError)
                                        }
                                    };
                                    let finished_at_ms = current_epoch_ms().max(started_at_ms);
                                    return Ok(build_command_result(
                                        request_id,
                                        status,
                                        exit_code,
                                        trust,
                                        MeasurementProvenance::Osc,
                                        &raw_output,
                                        capture_truncated,
                                        started.elapsed(),
                                        started_at_ms,
                                        finished_at_ms,
                                        termination_reason,
                                    ));
                                }
                            }
                            Osc133Segment::Text(text) => {
                                if saw_start {
                                    append_capped(
                                        &mut raw_output,
                                        &text,
                                        HISTORY_OUTPUT_MAX_BYTES,
                                        &mut capture_truncated,
                                    );
                                }
                            }
                        }
                    }
                }
                Ok(None) => {
                    // Channel closed unexpectedly (shell exited before D, §22 Step 7.4).
                    let finished_at_ms = current_epoch_ms().max(started_at_ms);
                    return Ok(build_command_result(
                        request_id,
                        CommandState::Interrupted,
                        None,
                        TrustLevel::Unknown,
                        MeasurementProvenance::OsExit,
                        &raw_output,
                        capture_truncated,
                        started.elapsed(),
                        started_at_ms,
                        finished_at_ms,
                        Some(TerminationReason::ShellExitedUnexpectedly),
                    ));
                }
                Err(_) => {
                    if !timed_out_and_interrupted {
                        timed_out_and_interrupted = true;
                        interrupt_flag.store(true, Ordering::SeqCst);
                        // Send Ctrl+C (ETX) via write_for_agent without killing the shell (D-P7-04).
                        let _ = pty.write_for_agent(session_id, run_id, "\x03").await;
                        deadline = tokio::time::Instant::now() + self.interrupt_grace;
                    } else {
                        // D did not arrive within grace window after timeout interrupt -> Unknown,
                        // keep shell alive. Root-cause termination reason is StepTimeout (Decision 4).
                        let finished_at_ms = current_epoch_ms().max(started_at_ms);
                        return Ok(build_command_result(
                            request_id,
                            CommandState::Unknown,
                            None,
                            TrustLevel::Unknown,
                            MeasurementProvenance::Osc,
                            &raw_output,
                            capture_truncated,
                            started.elapsed(),
                            started_at_ms,
                            finished_at_ms,
                            Some(TerminationReason::StepTimeout),
                        ));
                    }
                }
            }
        }
    }

    /// Consumes a Phase 6 single-use approval ticket via `consume_issued_ticket_for_phase7_with_audit`
    /// immediately before execution, then executes `permit.raw_command()` verbatim in `permit.cwd()`
    /// through the unified Supervisor path and updates `run` (`CommandState`).
    ///
    /// Step 9.3: constructs `CommandRequest` and delegates to `ExecutionAdapter::execute_approved_step_request`.
    #[allow(clippy::too_many_arguments)]
    pub async fn execute_approved_step(
        &self,
        pty: &PtyManager,
        run: &mut AgentRun,
        approval_gate: &ApprovalGate,
        registry: &tokio::sync::Mutex<ApprovalRegistry>,
        history_store: &HistoryStore,
        ctx: &AgentNormalizationContext<'_>,
        step_index: u32,
        now_ms: i64,
    ) -> Result<CommandResult, SupervisorError> {
        if run.state() != AgentRunState::Running {
            return Err(SupervisorError::RunNotRunning {
                current: run.state(),
            });
        }
        // Fail before burning a single-use ticket if the session is already busy.
        if self.is_session_busy(run.session_id()).await {
            return Err(SupervisorError::SessionBusy {
                session_id: run.session_id().to_string(),
            });
        }
        let request =
            build_approved_command_request(run, approval_gate, registry, step_index).await?;
        self.execute_approved_step_request(
            pty,
            run,
            approval_gate,
            registry,
            history_store,
            ctx,
            step_index,
            &request,
            now_ms,
        )
        .await
    }
}

impl ExecutionAdapter for ProcessSupervisor {
    fn execute_agent_safe_request<'a>(
        &'a self,
        pty: &'a PtyManager,
        command: &'a AgentSafeCommand,
        request: &'a CommandRequest,
        expected_cwd: Option<&'a str>,
    ) -> BoxFuture<'a, Result<CommandResult, SupervisorError>> {
        Box::pin(async move {
            validate_agent_safe_request(command, request, expected_cwd)?;
            let run_id =
                request
                    .run_id
                    .as_deref()
                    .ok_or_else(|| SupervisorError::RequestMismatch {
                        detail: "Agent Safe CommandRequest.run_id is missing".to_string(),
                    })?;
            // Execute the verified, absolute-path-normalized command verbatim (D-P0-06).
            let result = self
                .execute_in_session(
                    pty,
                    &request.session_id,
                    run_id,
                    &request.request_id,
                    command.normalized_as_str(),
                    expected_cwd,
                )
                .await?;
            self.notify_command_executed(request, &result);
            Ok(result)
        })
    }

    fn execute_approved_step_request<'a>(
        &'a self,
        pty: &'a PtyManager,
        run: &'a mut AgentRun,
        approval_gate: &'a ApprovalGate,
        registry: &'a tokio::sync::Mutex<ApprovalRegistry>,
        history_store: &'a HistoryStore,
        ctx: &'a AgentNormalizationContext<'a>,
        step_index: u32,
        request: &'a CommandRequest,
        now_ms: i64,
    ) -> BoxFuture<'a, Result<CommandResult, SupervisorError>> {
        Box::pin(async move {
            if run.state() != AgentRunState::Running {
                return Err(SupervisorError::RunNotRunning {
                    current: run.state(),
                });
            }
            // Fail before burning a single-use ticket if the session is already busy.
            if self.is_session_busy(run.session_id()).await {
                return Err(SupervisorError::SessionBusy {
                    session_id: run.session_id().to_string(),
                });
            }

            let binding = approval_gate
                .find_binding(run.run_id(), run.plan_revision(), step_index)
                .ok_or_else(|| SupervisorError::MissingApprovalBinding {
                    run_id: run.run_id().to_string(),
                    plan_revision: run.plan_revision(),
                    step_index,
                })?;
            let approval_id = binding.approval_id.clone();

            // Validate CommandRequest against stored ApprovalRequest BEFORE consuming the ticket
            // so a mismatch fails closed without burning a single-use approval.
            let permit: Phase7ApprovedExecutionPermit = {
                let mut reg_guard = registry.lock().await;
                let (expected_raw_command, expected_cwd) = {
                    let approval_req = reg_guard.get(&approval_id).ok_or_else(|| {
                        ApprovalModelError::UnknownApprovalId {
                            approval_id: approval_id.clone(),
                        }
                    })?;
                    (approval_req.raw_command.clone(), approval_req.cwd.clone())
                };
                validate_approved_request(
                    run.run_id(),
                    run.session_id(),
                    step_index,
                    &approval_id,
                    &expected_raw_command,
                    &expected_cwd,
                    request,
                )?;
                reg_guard.consume_issued_ticket_for_phase7_with_audit(
                    &approval_id,
                    run.run_id(),
                    step_index,
                    &expected_raw_command,
                    now_ms,
                    ctx,
                    Some(history_store),
                )?
            };

            // Second fail-closed verification against the consumed permit itself.
            validate_approved_request(
                run.run_id(),
                run.session_id(),
                step_index,
                &approval_id,
                permit.raw_command(),
                permit.cwd(),
                request,
            )?;

            let result = self
                .execute_in_session(
                    pty,
                    run.session_id(),
                    run.run_id(),
                    &request.request_id,
                    permit.raw_command(),
                    Some(permit.cwd()),
                )
                .await?;

            apply_command_result_to_run(run, step_index, &result)?;
            // §9.3: if the shell process itself exited unexpectedly during step execution,
            // stop the run as Failed(ShellExitedUnexpectedly) with the step recorded Interrupted.
            if result.status == CommandState::Interrupted
                && result.provenance == MeasurementProvenance::OsExit
                && !run.state().is_terminal()
            {
                run.transition(
                    AgentRunState::Failed,
                    RunTransitionReason::ShellExitedUnexpectedly {
                        active_step_index: Some(step_index),
                        step_state: Some(CommandState::Interrupted),
                        exit_status: result.exit_code,
                    },
                    now_ms,
                )?;
            }
            {
                let mut reg_guard = registry.lock().await;
                if let Err(err) = reg_guard.record_approved_execution_result_with_audit(
                    &approval_id,
                    run.run_id(),
                    step_index,
                    result.status,
                    result.exit_code,
                    result.provenance,
                    now_ms,
                    Some(history_store),
                ) {
                    eprintln!(
                        "[audit] failed to record approved execution result for approval_id={} run_id={} step_index={}: {:?}",
                        approval_id,
                        run.run_id(),
                        step_index,
                        err
                    );
                }
            }
            self.notify_command_executed(request, &result);
            Ok(result)
        })
    }

    fn execute_pipeline_safe_request<'a>(
        &'a self,
        pty: &'a PtyManager,
        safe_cmd: &'a PipelineSafeCommand,
        request: &'a CommandRequest,
    ) -> BoxFuture<'a, Result<CommandResult, SupervisorError>> {
        Box::pin(async move {
            validate_pipeline_safe_request(safe_cmd, request)?;
            let pipeline_run_id =
                request
                    .run_id
                    .as_deref()
                    .ok_or_else(|| SupervisorError::RequestMismatch {
                        detail: "Pipeline Safe CommandRequest.run_id is missing".to_string(),
                    })?;
            if self.is_session_busy(&request.session_id).await {
                return Err(SupervisorError::SessionBusy {
                    session_id: request.session_id.clone(),
                });
            }
            pty.lock_session_for_run(&request.session_id, pipeline_run_id)
                .await?;
            let exec_res = self
                .execute_pipeline_in_session(
                    pty,
                    &request.session_id,
                    pipeline_run_id,
                    &request.request_id,
                    safe_cmd.normalized_composed_command(),
                    Some(&request.cwd),
                )
                .await;
            let _ = pty
                .unlock_session_for_run(&request.session_id, pipeline_run_id)
                .await;
            let result = exec_res?;
            self.notify_command_executed(request, &result);
            Ok(result)
        })
    }

    fn execute_pipeline_approved_request<'a>(
        &'a self,
        pty: &'a PtyManager,
        registry: &'a tokio::sync::Mutex<ApprovalRegistry>,
        history_store: &'a HistoryStore,
        ctx: &'a AgentNormalizationContext<'a>,
        pipeline_run_id: &'a str,
        approval_id: &'a str,
        request: &'a CommandRequest,
        now_ms: i64,
    ) -> BoxFuture<'a, Result<CommandResult, SupervisorError>> {
        Box::pin(async move {
            if self.is_session_busy(&request.session_id).await {
                return Err(SupervisorError::SessionBusy {
                    session_id: request.session_id.clone(),
                });
            }

            // 1. Validate CommandRequest against stored ApprovalRequest BEFORE locking or
            //    consuming the single-use ticket (REV-01).
            let (expected_session_id, expected_raw_command, expected_cwd) = {
                let reg_guard = registry.lock().await;
                let approval_req = reg_guard.get(approval_id).ok_or_else(|| {
                    ApprovalModelError::UnknownApprovalId {
                        approval_id: approval_id.to_string(),
                    }
                })?;
                (
                    approval_req.session_id.clone(),
                    approval_req.raw_command.clone(),
                    approval_req.cwd.clone(),
                )
            };
            validate_pipeline_approved_request(
                pipeline_run_id,
                &expected_session_id,
                approval_id,
                &expected_raw_command,
                &expected_cwd,
                request,
            )?;

            // 2. Acquire PTY session lock BEFORE consuming the ticket so contention or a
            //    missing session never burns a single-use approval (REV-02).
            pty.lock_session_for_run(&request.session_id, pipeline_run_id)
                .await?;

            // 3. Consume single-use ticket; unlock on any failure before returning.
            let consume_res = {
                let mut reg_guard = registry.lock().await;
                reg_guard.consume_issued_ticket_for_phase7_with_audit(
                    approval_id,
                    pipeline_run_id,
                    0,
                    &expected_raw_command,
                    now_ms,
                    ctx,
                    Some(history_store),
                )
            };
            let permit: Phase7ApprovedExecutionPermit = match consume_res {
                Ok(permit) => permit,
                Err(err) => {
                    if let Err(unlock_err) = pty
                        .unlock_session_for_run(&request.session_id, pipeline_run_id)
                        .await
                    {
                        eprintln!(
                            "[pipeline] failed to unlock session '{}' for run '{}' after ticket consume failure: {}",
                            request.session_id, pipeline_run_id, unlock_err
                        );
                    }
                    return Err(err.into());
                }
            };

            // 4. Second fail-closed check against the consumed permit itself (reusing
            //    expected_session_id read from ApprovalRequest; permit does not store it).
            if let Err(err) = validate_pipeline_approved_request(
                pipeline_run_id,
                &expected_session_id,
                approval_id,
                permit.raw_command(),
                permit.cwd(),
                request,
            ) {
                if let Err(unlock_err) = pty
                    .unlock_session_for_run(&request.session_id, pipeline_run_id)
                    .await
                {
                    eprintln!(
                        "[pipeline] failed to unlock session '{}' for run '{}' after permit validation failure: {}",
                        request.session_id, pipeline_run_id, unlock_err
                    );
                }
                return Err(err);
            }

            let exec_res = self
                .execute_pipeline_in_session(
                    pty,
                    &request.session_id,
                    pipeline_run_id,
                    &request.request_id,
                    permit.raw_command(),
                    Some(permit.cwd()),
                )
                .await;
            if let Err(unlock_err) = pty
                .unlock_session_for_run(&request.session_id, pipeline_run_id)
                .await
            {
                eprintln!(
                    "[pipeline] failed to unlock session '{}' for run '{}' after execution: {}",
                    request.session_id, pipeline_run_id, unlock_err
                );
            }
            let result = exec_res?;

            {
                let mut reg_guard = registry.lock().await;
                if let Err(err) = reg_guard.record_approved_execution_result_with_audit(
                    approval_id,
                    pipeline_run_id,
                    0,
                    result.status,
                    result.exit_code,
                    result.provenance,
                    now_ms,
                    Some(history_store),
                ) {
                    eprintln!(
                        "[audit] failed to record approved execution result for approval_id={} run_id={} step_index=0: {:?}",
                        approval_id, pipeline_run_id, err
                    );
                }
            }
            self.notify_command_executed(request, &result);
            Ok(result)
        })
    }
}

/// Phase 4 `AgentSafeCommandExecutor` adapter backed by `ProcessSupervisor` (`D-P7-02`).
///
/// Accepts strictly `&AgentSafeCommand` (no raw-string execution path exists).
/// Step 9.3: builds `CommandRequest` and delegates to `ExecutionAdapter::execute_agent_safe_request`.
pub struct SupervisorAgentSafeExecutor {
    supervisor: Arc<ProcessSupervisor>,
    pty: Arc<PtyManager>,
}

impl SupervisorAgentSafeExecutor {
    pub fn new(supervisor: Arc<ProcessSupervisor>, pty: Arc<PtyManager>) -> Self {
        Self { supervisor, pty }
    }
}

impl AgentSafeCommandExecutor for SupervisorAgentSafeExecutor {
    fn execute_agent_safe<'a>(
        &'a self,
        command: &'a AgentSafeCommand,
        session_id: &'a str,
        run_id: &'a str,
        step_index: u32,
        cwd: Option<&'a str>,
    ) -> BoxFuture<'a, Result<CommandResult, String>> {
        Box::pin(async move {
            let resolved_cwd = resolve_safe_cwd(&self.pty, session_id, cwd)
                .await
                .map_err(|e| e.to_string())?;
            let request_id = format!("{}:{}:safe", run_id, step_index);
            let request = build_agent_safe_command_request(
                request_id,
                command,
                session_id,
                run_id,
                step_index,
                resolved_cwd,
            );
            self.supervisor
                .execute_agent_safe_request(&self.pty, command, &request, cwd)
                .await
                .map_err(|e| e.to_string())
        })
    }
}

fn current_epoch_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

#[allow(clippy::too_many_arguments)]
fn build_command_result(
    request_id: &str,
    status: CommandState,
    exit_code: Option<i32>,
    trust: TrustLevel,
    provenance: MeasurementProvenance,
    raw_output: &str,
    capture_truncated: bool,
    elapsed: Duration,
    started_at_ms: i64,
    finished_at_ms: i64,
    termination_reason: Option<TerminationReason>,
) -> CommandResult {
    let sanitized = sanitize_output_for_history(raw_output);
    let duration_ms = u64::try_from(elapsed.as_millis()).ok();
    CommandResult {
        request_id: request_id.to_string(),
        status,
        exit_code,
        trust,
        provenance,
        output_masked: sanitized.text,
        output_truncated: sanitized.truncated || capture_truncated,
        duration_ms,
        started_at_ms: Some(started_at_ms),
        finished_at_ms: Some(finished_at_ms),
        termination_reason,
    }
}

fn append_capped(dst: &mut String, src: &str, max_bytes: usize, truncated: &mut bool) {
    if dst.len() >= max_bytes {
        if !src.is_empty() {
            *truncated = true;
        }
        return;
    }
    let remaining = max_bytes - dst.len();
    if src.len() <= remaining {
        dst.push_str(src);
    } else {
        let cut = floor_char_boundary(src, remaining);
        dst.push_str(&src[..cut]);
        *truncated = true;
    }
}

fn floor_char_boundary(s: &str, mut index: usize) -> usize {
    if index >= s.len() {
        return s.len();
    }
    while index > 0 && !s.is_char_boundary(index) {
        index -= 1;
    }
    index
}

fn paths_match(expected: &str, actual: &str) -> bool {
    let norm = |p: &str| p.trim_end_matches('/').to_string();
    match (
        std::fs::canonicalize(Path::new(expected)),
        std::fs::canonicalize(Path::new(actual)),
    ) {
        (Ok(a), Ok(b)) => a == b,
        _ => norm(expected) == norm(actual),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::agent::approval_gate::ApprovalSubmissionSpec;
    use crate::agent::plan_manager::ManagedTaskPlan;
    use crate::agent::run_state::RunTransitionReason;
    use crate::agent::task_planner::{
        PlanStatus, PlanStepStatus, PlannedStep, PlannedStepGate, StepLimitCheck, TaskPlan,
    };
    use crate::agent::types::SubagentRole;
    use crate::agent_review::approval::ApprovalState;
    use std::path::PathBuf;
    use std::sync::atomic::AtomicU64;

    struct TempWorkspace(PathBuf);

    impl TempWorkspace {
        fn new(label: &str) -> Self {
            static COUNTER: AtomicU64 = AtomicU64::new(0);
            let id = COUNTER.fetch_add(1, Ordering::Relaxed);
            let dir = std::env::temp_dir().join(format!(
                "waddle_step7_4_{}_{}_{}",
                label,
                std::process::id(),
                id
            ));
            let _ = std::fs::remove_dir_all(&dir);
            std::fs::create_dir_all(&dir).unwrap();
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o755)).unwrap();
            }
            Self(dir)
        }

        fn path(&self) -> &Path {
            &self.0
        }

        fn path_str(&self) -> String {
            self.0.to_string_lossy().into_owned()
        }
    }

    impl Drop for TempWorkspace {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn make_step(step_index: u32, gate: PlannedStepGate) -> PlannedStep {
        PlannedStep {
            step_index,
            role: SubagentRole::Execution,
            objective: format!("step {}", step_index),
            inputs: Vec::new(),
            expected_output: "ok".to_string(),
            evaluated_commands: Vec::new(),
            gate,
            status: PlanStepStatus::Pending,
            gate_note: None,
        }
    }

    fn make_plan(steps: Vec<PlannedStep>) -> TaskPlan {
        let actual_steps = steps.len();
        TaskPlan {
            revision: 1,
            goal_summary: "step 7.4 test".to_string(),
            status: PlanStatus::Pending,
            stop_reason: None,
            step_limit: StepLimitCheck {
                max_steps: 20,
                actual_steps,
                exceeded: false,
            },
            steps,
        }
    }

    #[test]
    fn osc133_parser_handles_split_chunks_exit_codes_missing_code_and_mixed_text() {
        let mut p = Osc133Parser::new();

        // Split OSC 133;C across chunks, preceded by OSC 133;A/B (ignored as events)
        let s1 = p.push("prompt \x1b]133;A\x07\x1b]133;B\x07\x1b]13");
        assert!(s1.iter().all(|seg| !matches!(seg, Osc133Segment::Event(_))));
        let s2 = p.push("3;C\x07hel");
        assert_eq!(
            s2,
            vec![
                Osc133Segment::Event(Osc133Event::CommandStart),
                Osc133Segment::Text("hel".to_string()),
            ]
        );

        // Split OSC 133;D;42 terminated with ST (\x1b\\)
        let s3 = p.push("lo\r\n\x1b]133;D;4");
        assert_eq!(s3, vec![Osc133Segment::Text("lo\r\n".to_string())]);
        let s4 = p.push("2\x1b\\after");
        assert_eq!(
            s4,
            vec![
                Osc133Segment::Event(Osc133Event::CommandEnd {
                    exit_code: Some(42)
                }),
                Osc133Segment::Text("after".to_string()),
            ]
        );

        // Fish-style C with parameters and D with missing exit code
        let s5 = p.push("\x1b]133;C;cmdline_url=echo%20hi\x07ok\x1b]133;D\x07");
        assert_eq!(
            s5,
            vec![
                Osc133Segment::Event(Osc133Event::CommandStart),
                Osc133Segment::Text("ok".to_string()),
                Osc133Segment::Event(Osc133Event::CommandEnd { exit_code: None }),
            ]
        );

        // D; without numeric code -> exit_code: None
        let s6 = p.push("\x1b]133;D;\x07\x1b]133;D;abc\x07");
        assert_eq!(
            s6,
            vec![
                Osc133Segment::Event(Osc133Event::CommandEnd { exit_code: None }),
                Osc133Segment::Event(Osc133Event::CommandEnd { exit_code: None }),
            ]
        );
    }

    #[test]
    fn classify_command_end_distinguishes_interrupted_from_failed_130() {
        assert_eq!(
            classify_command_end(Some(0), false),
            CommandState::Completed
        );
        assert_eq!(classify_command_end(Some(1), false), CommandState::Failed);
        // D;130 WITHOUT interrupt_sent stays Failed
        assert_eq!(classify_command_end(Some(130), false), CommandState::Failed);
        // D;130 WITH interrupt_sent becomes Interrupted (D-P7-04)
        assert_eq!(
            classify_command_end(Some(130), true),
            CommandState::Interrupted
        );
        // Missing exit code is always Unknown
        assert_eq!(classify_command_end(None, false), CommandState::Unknown);
        assert_eq!(classify_command_end(None, true), CommandState::Unknown);
    }

    #[tokio::test]
    async fn real_pty_agent_safe_exit0_nonzero_serialization_and_timeout_survival() {
        let ws = TempWorkspace::new("pty_safe");
        let pty = Arc::new(PtyManager::new());
        let si_mgr = crate::shell_integration::ShellIntegrationManager::with_base_dir(
            ws.path().join("shell-integration"),
        );
        let info = pty
            .create_pty_internal(
                None,
                crate::pty::PtyCreateOptions {
                    rows: 24,
                    cols: 80,
                    cwd: Some(ws.path_str()),
                    shell: Some("/bin/bash".to_string()),
                },
                &si_mgr,
                crate::shell_integration::ShellIntegrationMode::Auto,
            )
            .await
            .unwrap();
        assert_eq!(
            info.shell_integration.state,
            crate::shell_integration::ShellIntegrationState::Active,
            "expected Active shell integration, got {:?}",
            info.shell_integration
        );
        let supervisor = Arc::new(ProcessSupervisor::with_timeouts(
            Duration::from_secs(10),
            Duration::from_secs(3),
        ));
        supervisor
            .wait_for_shell_prompt(&pty, &info.id, Duration::from_secs(5))
            .await
            .unwrap();

        // 1. AgentSafe command exits 0 -> Completed and reflected into AgentRun
        let safe_cmd = AgentSafeCommand::try_new("pwd", Some(ws.path())).unwrap();
        let executor = SupervisorAgentSafeExecutor::new(Arc::clone(&supervisor), Arc::clone(&pty));
        let mut run = AgentRun::new_default("run-74-safe", &info.id).unwrap();
        run.transition(
            AgentRunState::Planning,
            RunTransitionReason::PlanningStarted,
            1,
        )
        .unwrap();
        run.transition(
            AgentRunState::Running,
            RunTransitionReason::AgentSafePlanReady,
            2,
        )
        .unwrap();
        // Step 7.6: Agent writes require the session lock held by the run.
        pty.lock_session_for_run(&info.id, run.run_id())
            .await
            .unwrap();

        let res0 = executor
            .execute_agent_safe(&safe_cmd, &info.id, run.run_id(), 1, Some(&ws.path_str()))
            .await
            .unwrap();
        assert_eq!(res0.status, CommandState::Completed);
        assert_eq!(res0.exit_code, Some(0));
        assert_eq!(res0.trust, TrustLevel::Confirmed);
        assert_eq!(res0.provenance, MeasurementProvenance::Osc);
        assert!(res0.output_masked.contains(&ws.path_str()));
        apply_command_result_to_run(&mut run, 1, &res0).unwrap();
        assert_eq!(run.step_states().get(&1), Some(&CommandState::Completed));
        assert_eq!(run.total_steps_executed(), 1);

        // 2. Non-zero exit (exit 1) -> Failed
        let res1 = supervisor
            .execute_in_session(
                &pty,
                &info.id,
                run.run_id(),
                "req-nonzero",
                "false",
                Some(&ws.path_str()),
            )
            .await
            .unwrap();
        assert_eq!(res1.status, CommandState::Failed);
        assert_eq!(res1.exit_code, Some(1));

        // 3. Concurrency serialization: concurrent submission while busy fails with SessionBusy
        let sup_timeout =
            ProcessSupervisor::with_timeouts(Duration::from_millis(600), Duration::from_secs(3));
        let pty_bg = Arc::clone(&pty);
        let sup_bg = Arc::new(sup_timeout);
        let sup_bg_task = Arc::clone(&sup_bg);
        let sid_bg = info.id.clone();
        let rid_bg = run.run_id().to_string();
        let handle = tokio::spawn(async move {
            sup_bg_task
                .execute_in_session(&pty_bg, &sid_bg, &rid_bg, "req-slow", "sleep 10", None)
                .await
        });

        // Give the background task a moment to acquire the session lock.
        tokio::time::sleep(Duration::from_millis(120)).await;
        let busy_err = sup_bg
            .execute_in_session(&pty, &info.id, run.run_id(), "req-concurrent", "pwd", None)
            .await
            .unwrap_err();
        assert!(matches!(busy_err, SupervisorError::SessionBusy { .. }));

        // Step 7.7: D;130 coalesced with interrupt chunk is now forwarded to observers, so
        // timeout interrupt must strictly resolve to Interrupted (exit 130), never Unknown.
        let slow_res = handle.await.unwrap().unwrap();
        assert_eq!(slow_res.status, CommandState::Interrupted);
        assert_eq!(slow_res.exit_code, Some(130));

        let after = supervisor
            .execute_in_session(
                &pty,
                &info.id,
                run.run_id(),
                "req-after",
                "echo ALIVE",
                None,
            )
            .await
            .unwrap();
        assert_eq!(after.status, CommandState::Completed);
        assert_eq!(after.exit_code, Some(0));
        assert!(after.output_masked.contains("ALIVE"));

        let _ = pty.close(&info.id).await;
    }

    #[tokio::test]
    async fn approved_route_consumes_ticket_once_executes_and_blocks_double_consume() {
        let ws = TempWorkspace::new("pty_approved");
        let ctx = AgentNormalizationContext::from_workspace_path_opt(Some(ws.path()), true);
        let pty = PtyManager::new();
        let si_mgr = crate::shell_integration::ShellIntegrationManager::with_base_dir(
            ws.path().join("shell-integration"),
        );
        let info = pty
            .create_pty_internal(
                None,
                crate::pty::PtyCreateOptions {
                    rows: 24,
                    cols: 80,
                    cwd: Some(ws.path_str()),
                    shell: Some("/bin/bash".to_string()),
                },
                &si_mgr,
                crate::shell_integration::ShellIntegrationMode::Auto,
            )
            .await
            .unwrap();
        assert_eq!(
            info.shell_integration.state,
            crate::shell_integration::ShellIntegrationState::Active,
            "expected Active shell integration, got {:?}",
            info.shell_integration
        );
        let supervisor =
            ProcessSupervisor::with_timeouts(Duration::from_secs(10), Duration::from_secs(3));
        supervisor
            .wait_for_shell_prompt(&pty, &info.id, Duration::from_secs(5))
            .await
            .unwrap();

        let mut run = AgentRun::new_default("run-74-approved", &info.id).unwrap();
        run.transition(
            AgentRunState::Planning,
            RunTransitionReason::PlanningStarted,
            10,
        )
        .unwrap();
        let mut mgr = ManagedTaskPlan::new();
        mgr.adopt_plan(
            &run,
            make_plan(vec![make_step(
                1,
                PlannedStepGate::RequiresApprovalNotExecuted,
            )]),
        )
        .unwrap();
        mgr.apply_planning_transition(&mut run, 20).unwrap();

        let mut registry = ApprovalRegistry::new();
        let store = HistoryStore::open_in_memory().unwrap();
        let mut gate = ApprovalGate::new();

        gate.submit_step_approval(
            &run,
            &mgr,
            &mut registry,
            &store,
            &ctx,
            ApprovalSubmissionSpec {
                step_index: 1,
                approval_id: "apr-74-1".to_string(),
                pane_id: None,
                workspace_root: Some(ws.path_str()),
                cwd: ws.path_str(),
                raw_command: "printf APPROVED_OK".to_string(),
                timeout_ms: Some(60_000),
            },
            1_000,
        )
        .unwrap();
        registry
            .approve_single_step_display_with_audit("apr-74-1", 1_100, None, &ctx, Some(&store))
            .unwrap();
        gate.apply_approval_outcome(&mut run, &mgr, &registry, 1_200)
            .unwrap();
        assert_eq!(run.state(), AgentRunState::Running);
        // Step 7.6: acquire lock before Agent execution.
        pty.lock_session_for_run(&info.id, run.run_id())
            .await
            .unwrap();

        let registry = tokio::sync::Mutex::new(registry);

        // Consume once -> execute -> Consumed state recorded in Phase 6 + Completed in AgentRun
        let res = supervisor
            .execute_approved_step(&pty, &mut run, &gate, &registry, &store, &ctx, 1, 1_300)
            .await
            .unwrap();
        assert_eq!(res.status, CommandState::Completed);
        assert_eq!(res.exit_code, Some(0));
        assert!(res.output_masked.contains("APPROVED_OK"));
        assert_eq!(run.step_states().get(&1), Some(&CommandState::Completed));
        assert_eq!(
            registry.lock().await.get("apr-74-1").unwrap().state,
            ApprovalState::Consumed
        );

        // Second attempt must fail without executing (Phase 6 prevents double consumption)
        let err = supervisor
            .execute_approved_step(&pty, &mut run, &gate, &registry, &store, &ctx, 1, 1_400)
            .await
            .unwrap_err();
        assert!(matches!(err, SupervisorError::ApprovalConsume(_)));

        let _ = pty.close(&info.id).await;
    }

    fn assert_timestamp_contract(res: &CommandResult) {
        let start = res
            .started_at_ms
            .expect("started_at_ms must be populated on executed result");
        let finish = res
            .finished_at_ms
            .expect("finished_at_ms must be populated on executed result");
        let duration = res
            .duration_ms
            .expect("duration_ms must be populated on executed result");
        assert!(
            start <= finish,
            "expected started_at_ms ({start}) <= finished_at_ms ({finish})"
        );
        let wall_diff = (finish - start) as u64;
        let delta = wall_diff.abs_diff(duration);
        assert!(
            delta <= 100,
            "wall diff ({wall_diff}ms) diverged too far from duration_ms ({duration}ms)"
        );
    }

    #[tokio::test]
    async fn adapter_contract_safe_and_approved_request_id_timestamps_and_policy_decision() {
        let ws = TempWorkspace::new("step93_contract");
        let ctx = AgentNormalizationContext::from_workspace_path_opt(Some(ws.path()), true);
        let pty = Arc::new(PtyManager::new());
        let si_mgr = crate::shell_integration::ShellIntegrationManager::with_base_dir(
            ws.path().join("shell-integration"),
        );
        let info = pty
            .create_pty_internal(
                None,
                crate::pty::PtyCreateOptions {
                    rows: 24,
                    cols: 80,
                    cwd: Some(ws.path_str()),
                    shell: Some("/bin/bash".to_string()),
                },
                &si_mgr,
                crate::shell_integration::ShellIntegrationMode::Auto,
            )
            .await
            .unwrap();
        let supervisor =
            ProcessSupervisor::with_timeouts(Duration::from_secs(10), Duration::from_secs(3));
        supervisor
            .wait_for_shell_prompt(&pty, &info.id, Duration::from_secs(5))
            .await
            .unwrap();

        let mut run = AgentRun::new_default("run-93-contract", &info.id).unwrap();
        run.transition(
            AgentRunState::Planning,
            RunTransitionReason::PlanningStarted,
            10,
        )
        .unwrap();
        let mut mgr = ManagedTaskPlan::new();
        mgr.adopt_plan(
            &run,
            make_plan(vec![make_step(
                1,
                PlannedStepGate::RequiresApprovalNotExecuted,
            )]),
        )
        .unwrap();
        mgr.apply_planning_transition(&mut run, 20).unwrap();

        let mut registry = ApprovalRegistry::new();
        let store = HistoryStore::open_in_memory().unwrap();
        let mut gate = ApprovalGate::new();
        gate.submit_step_approval(
            &run,
            &mgr,
            &mut registry,
            &store,
            &ctx,
            ApprovalSubmissionSpec {
                step_index: 1,
                approval_id: "apr-93-ok".to_string(),
                pane_id: None,
                workspace_root: Some(ws.path_str()),
                cwd: ws.path_str(),
                raw_command: "printf APPROVED_CONTRACT".to_string(),
                timeout_ms: Some(60_000),
            },
            1_000,
        )
        .unwrap();
        registry
            .approve_single_step_display_with_audit("apr-93-ok", 1_100, None, &ctx, Some(&store))
            .unwrap();
        gate.apply_approval_outcome(&mut run, &mgr, &registry, 1_200)
            .unwrap();
        pty.lock_session_for_run(&info.id, run.run_id())
            .await
            .unwrap();

        // 1. Safe route via ExecutionAdapter with cwd=None (Decision 2: live cwd resolved)
        let safe_cmd = AgentSafeCommand::try_new("pwd", Some(ws.path())).unwrap();
        let resolved_cwd = resolve_safe_cwd(&pty, &info.id, None).await.unwrap();
        assert!(paths_match(&ws.path_str(), &resolved_cwd));
        let safe_req = build_agent_safe_command_request(
            "req-93-safe-1".to_string(),
            &safe_cmd,
            &info.id,
            run.run_id(),
            0,
            resolved_cwd,
        );
        assert_eq!(
            safe_req.source,
            crate::execution_types::ExecutionSource::Agent
        );
        assert_eq!(safe_req.pane_id, None);
        assert_eq!(safe_req.approval_request_id, None);
        assert_eq!(safe_req.approval_ticket_id, None);
        assert_eq!(safe_req.pipeline_segments, None);
        assert_eq!(
            safe_req.policy_decision.as_ref().map(|d| d.action),
            Some(crate::command_policy::AgentPolicyAction::AgentSafe)
        );
        let safe_res = supervisor
            .execute_agent_safe_request(&pty, &safe_cmd, &safe_req, None)
            .await
            .unwrap();
        assert_eq!(safe_res.request_id, safe_req.request_id);
        assert_eq!(safe_res.status, CommandState::Completed);
        assert_eq!(safe_res.termination_reason, None);
        assert_timestamp_contract(&safe_res);

        // 2. Approved route via ExecutionAdapter
        let registry = tokio::sync::Mutex::new(registry);
        let approved_req = build_approved_command_request(&run, &gate, &registry, 1)
            .await
            .unwrap();
        assert_eq!(
            approved_req.source,
            crate::execution_types::ExecutionSource::Agent
        );
        assert_eq!(approved_req.pane_id, None);
        assert_eq!(
            approved_req.approval_request_id.as_deref(),
            Some("apr-93-ok")
        );
        assert_eq!(approved_req.approval_ticket_id, None);
        assert_eq!(approved_req.pipeline_segments, None);
        assert_eq!(approved_req.raw_command, "printf APPROVED_CONTRACT");
        assert_eq!(
            approved_req.policy_decision.as_ref().map(|d| d.action),
            Some(crate::command_policy::AgentPolicyAction::AgentReview)
        );
        let approved_res = supervisor
            .execute_approved_step_request(
                &pty,
                &mut run,
                &gate,
                &registry,
                &store,
                &ctx,
                1,
                &approved_req,
                1_300,
            )
            .await
            .unwrap();
        assert_eq!(approved_res.request_id, approved_req.request_id);
        assert_eq!(approved_res.status, CommandState::Completed);
        assert_eq!(approved_res.termination_reason, None);
        assert_timestamp_contract(&approved_res);
        assert!(approved_res.output_masked.contains("APPROVED_CONTRACT"));

        let _ = pty.close(&info.id).await;
    }

    #[tokio::test]
    async fn adapter_contract_termination_reasons_cover_nonzero_cancel_timeout_grace_and_shell_exit(
    ) {
        let ws = TempWorkspace::new("step93_reasons");
        let pty = Arc::new(PtyManager::new());
        let si_mgr = crate::shell_integration::ShellIntegrationManager::with_base_dir(
            ws.path().join("shell-integration"),
        );
        let info = pty
            .create_pty_internal(
                None,
                crate::pty::PtyCreateOptions {
                    rows: 24,
                    cols: 80,
                    cwd: Some(ws.path_str()),
                    shell: Some("/bin/bash".to_string()),
                },
                &si_mgr,
                crate::shell_integration::ShellIntegrationMode::Auto,
            )
            .await
            .unwrap();
        let supervisor = Arc::new(ProcessSupervisor::with_timeouts(
            Duration::from_secs(10),
            Duration::from_secs(3),
        ));
        supervisor
            .wait_for_shell_prompt(&pty, &info.id, Duration::from_secs(5))
            .await
            .unwrap();
        pty.lock_session_for_run(&info.id, "run-93-reasons")
            .await
            .unwrap();

        // 1. Non-zero exit -> NonZeroExit
        let res_nz = supervisor
            .execute_in_session(&pty, &info.id, "run-93-reasons", "req-nz", "false", None)
            .await
            .unwrap();
        assert_eq!(res_nz.request_id, "req-nz");
        assert_eq!(res_nz.status, CommandState::Failed);
        assert_eq!(
            res_nz.termination_reason,
            Some(TerminationReason::NonZeroExit)
        );
        assert_timestamp_contract(&res_nz);

        // 2. External interrupt (user stop) -> CancelledByUser
        let pty_cancel = Arc::clone(&pty);
        let sup_cancel = Arc::clone(&supervisor);
        let sid_cancel = info.id.clone();
        let cancel_task = tokio::spawn(async move {
            sup_cancel
                .execute_in_session(
                    &pty_cancel,
                    &sid_cancel,
                    "run-93-reasons",
                    "req-cancel",
                    "sleep 10",
                    None,
                )
                .await
        });
        tokio::time::sleep(Duration::from_millis(150)).await;
        assert!(supervisor
            .request_interrupt(&pty, &info.id, "run-93-reasons")
            .await
            .unwrap());
        let res_cancel = cancel_task.await.unwrap().unwrap();
        assert_eq!(res_cancel.request_id, "req-cancel");
        assert_eq!(res_cancel.status, CommandState::Interrupted);
        assert_eq!(
            res_cancel.termination_reason,
            Some(TerminationReason::CancelledByUser)
        );
        assert_timestamp_contract(&res_cancel);

        // 3. Step timeout with D;130 -> StepTimeout
        let sup_to =
            ProcessSupervisor::with_timeouts(Duration::from_millis(350), Duration::from_secs(3));
        let res_to = sup_to
            .execute_in_session(&pty, &info.id, "run-93-reasons", "req-to", "sleep 10", None)
            .await
            .unwrap();
        assert_eq!(res_to.request_id, "req-to");
        assert_eq!(res_to.status, CommandState::Interrupted);
        assert_eq!(res_to.exit_code, Some(130));
        assert_eq!(
            res_to.termination_reason,
            Some(TerminationReason::StepTimeout)
        );
        assert_timestamp_contract(&res_to);

        // 4. Grace-window expiry (SIGINT ignored, D never arrives -> Unknown + StepTimeout, Decision 4)
        let sup_grace = ProcessSupervisor::with_timeouts(
            Duration::from_millis(250),
            Duration::from_millis(300),
        );
        let res_grace = sup_grace
            .execute_in_session(
                &pty,
                &info.id,
                "run-93-reasons",
                "req-grace",
                "trap '' INT; sleep 3",
                None,
            )
            .await
            .unwrap();
        assert_eq!(res_grace.request_id, "req-grace");
        assert_eq!(res_grace.status, CommandState::Unknown);
        assert_eq!(res_grace.exit_code, None);
        assert_eq!(
            res_grace.termination_reason,
            Some(TerminationReason::StepTimeout)
        );
        assert_timestamp_contract(&res_grace);

        // 5. Unexpected shell exit -> ShellExitedUnexpectedly
        let _ = pty.close(&info.id).await;
        let info2 = pty
            .create_pty_internal(
                None,
                crate::pty::PtyCreateOptions {
                    rows: 24,
                    cols: 80,
                    cwd: Some(ws.path_str()),
                    shell: Some("/bin/bash".to_string()),
                },
                &si_mgr,
                crate::shell_integration::ShellIntegrationMode::Auto,
            )
            .await
            .unwrap();
        supervisor
            .wait_for_shell_prompt(&pty, &info2.id, Duration::from_secs(5))
            .await
            .unwrap();
        pty.lock_session_for_run(&info2.id, "run-93-exit")
            .await
            .unwrap();
        let res_exit = supervisor
            .execute_in_session(
                &pty,
                &info2.id,
                "run-93-exit",
                "req-exit",
                "kill -9 $$",
                None,
            )
            .await
            .unwrap();
        assert_eq!(res_exit.request_id, "req-exit");
        assert_eq!(res_exit.status, CommandState::Interrupted);
        assert_eq!(res_exit.provenance, MeasurementProvenance::OsExit);
        assert_eq!(
            res_exit.termination_reason,
            Some(TerminationReason::ShellExitedUnexpectedly)
        );
        assert_timestamp_contract(&res_exit);

        let _ = pty.close(&info2.id).await;
    }

    #[tokio::test]
    async fn adapter_fail_closed_rejects_mismatched_raw_command_without_executing_or_burning_ticket(
    ) {
        let ws = TempWorkspace::new("step93_fail_closed");
        let ctx = AgentNormalizationContext::from_workspace_path_opt(Some(ws.path()), true);
        let pty = Arc::new(PtyManager::new());
        let si_mgr = crate::shell_integration::ShellIntegrationManager::with_base_dir(
            ws.path().join("shell-integration"),
        );
        let info = pty
            .create_pty_internal(
                None,
                crate::pty::PtyCreateOptions {
                    rows: 24,
                    cols: 80,
                    cwd: Some(ws.path_str()),
                    shell: Some("/bin/bash".to_string()),
                },
                &si_mgr,
                crate::shell_integration::ShellIntegrationMode::Auto,
            )
            .await
            .unwrap();
        let supervisor =
            ProcessSupervisor::with_timeouts(Duration::from_secs(10), Duration::from_secs(3));
        supervisor
            .wait_for_shell_prompt(&pty, &info.id, Duration::from_secs(5))
            .await
            .unwrap();

        let mut run = AgentRun::new_default("run-93-fc", &info.id).unwrap();
        run.transition(
            AgentRunState::Planning,
            RunTransitionReason::PlanningStarted,
            10,
        )
        .unwrap();
        let mut mgr = ManagedTaskPlan::new();
        mgr.adopt_plan(
            &run,
            make_plan(vec![make_step(
                1,
                PlannedStepGate::RequiresApprovalNotExecuted,
            )]),
        )
        .unwrap();
        mgr.apply_planning_transition(&mut run, 20).unwrap();

        let mut registry = ApprovalRegistry::new();
        let store = HistoryStore::open_in_memory().unwrap();
        let mut gate = ApprovalGate::new();
        let approved_cmd = "printf APPROVED_FC_OK".to_string();
        gate.submit_step_approval(
            &run,
            &mgr,
            &mut registry,
            &store,
            &ctx,
            ApprovalSubmissionSpec {
                step_index: 1,
                approval_id: "apr-93-fc".to_string(),
                pane_id: None,
                workspace_root: Some(ws.path_str()),
                cwd: ws.path_str(),
                raw_command: approved_cmd,
                timeout_ms: Some(60_000),
            },
            1_000,
        )
        .unwrap();
        registry
            .approve_single_step_display_with_audit("apr-93-fc", 1_100, None, &ctx, Some(&store))
            .unwrap();
        gate.apply_approval_outcome(&mut run, &mgr, &registry, 1_200)
            .unwrap();
        pty.lock_session_for_run(&info.id, run.run_id())
            .await
            .unwrap();

        // 1. Safe empty cwd fails closed
        let empty_cwd_err = resolve_safe_cwd(&pty, &info.id, Some("   "))
            .await
            .unwrap_err();
        assert!(matches!(
            empty_cwd_err,
            SupervisorError::RequestMismatch { .. }
        ));

        // 2. Safe raw_command mismatch fails closed without executing
        let safe_cmd = AgentSafeCommand::try_new("pwd", Some(ws.path())).unwrap();
        let mut tampered_safe_req = build_agent_safe_command_request(
            "req-93-safe-tampered".to_string(),
            &safe_cmd,
            &info.id,
            run.run_id(),
            0,
            ws.path_str(),
        );
        tampered_safe_req.raw_command = "echo TAMPERED_SAFE".to_string();
        let safe_err = supervisor
            .execute_agent_safe_request(&pty, &safe_cmd, &tampered_safe_req, Some(&ws.path_str()))
            .await
            .unwrap_err();
        assert!(matches!(safe_err, SupervisorError::RequestMismatch { .. }));

        // 3. Approved raw_command mismatch fails closed WITHOUT burning single-use ticket
        let registry = tokio::sync::Mutex::new(registry);
        let valid_approved_req = build_approved_command_request(&run, &gate, &registry, 1)
            .await
            .unwrap();
        let mut tampered_approved_req = valid_approved_req.clone();
        tampered_approved_req.raw_command = "echo TAMPERED".to_string();
        let approved_err = supervisor
            .execute_approved_step_request(
                &pty,
                &mut run,
                &gate,
                &registry,
                &store,
                &ctx,
                1,
                &tampered_approved_req,
                1_300,
            )
            .await
            .unwrap_err();
        assert!(matches!(
            approved_err,
            SupervisorError::RequestMismatch { .. }
        ));
        assert_eq!(
            registry.lock().await.get("apr-93-fc").unwrap().state,
            ApprovalState::ApprovedNotExecuted,
            "mismatched CommandRequest must NOT consume single-use approval ticket"
        );

        // 4. Subsequent valid request still succeeds once (proving ticket was unburned)
        let ok_res = supervisor
            .execute_approved_step_request(
                &pty,
                &mut run,
                &gate,
                &registry,
                &store,
                &ctx,
                1,
                &valid_approved_req,
                1_400,
            )
            .await
            .unwrap();
        assert_eq!(ok_res.request_id, valid_approved_req.request_id);
        assert_eq!(ok_res.status, CommandState::Completed);
        assert!(ok_res.output_masked.contains("APPROVED_FC_OK"));
        assert_eq!(
            registry.lock().await.get("apr-93-fc").unwrap().state,
            ApprovalState::Consumed
        );

        let _ = pty.close(&info.id).await;
    }

    #[tokio::test]
    async fn step9_6_adapter_notifies_watchdog_once_fatal_139_and_tolerates_sink_failure() {
        use crate::agent_review::approval::ApprovalRequestParams;
        use crate::command_policy::CommandPolicy;
        use crate::execution_adapter::{
            build_pipeline_approved_command_request, build_pipeline_safe_command_request,
        };
        use crate::execution_types::ExecutionSource;
        use crate::pty::PtyCreateOptions;
        use crate::shell_integration::{ShellIntegrationManager, ShellIntegrationMode};
        use crate::watchdog::{
            WatchdogCommandEvent, WatchdogEventSourceKind, WatchdogExecutionEventSink,
            WatchdogService,
        };

        struct RecordingSink {
            events: Arc<Mutex<Vec<WatchdogCommandEvent>>>,
            fail_with: Option<String>,
        }

        impl ExecutionEventSink for RecordingSink {
            fn on_command_executed(
                &self,
                request: &CommandRequest,
                result: &CommandResult,
                occurred_at_ms: i64,
            ) -> Result<(), String> {
                if let Some(err) = &self.fail_with {
                    return Err(err.clone());
                }
                self.events
                    .lock()
                    .push(WatchdogCommandEvent::from_execution_engine(
                        request,
                        result,
                        occurred_at_ms,
                    ));
                Ok(())
            }
        }

        let ws = TempWorkspace::new("step9_6_wd");
        let pty = PtyManager::new();
        let si_mgr = ShellIntegrationManager::with_base_dir(ws.path().join("si"));
        let opts = PtyCreateOptions {
            rows: 24,
            cols: 80,
            cwd: Some(ws.path_str()),
            shell: Some("/bin/bash".to_string()),
        };
        let info = pty
            .create_pty_internal(None, opts, &si_mgr, ShellIntegrationMode::Auto)
            .await
            .unwrap();

        let recorded = Arc::new(Mutex::new(Vec::new()));
        let rec_sink = Arc::new(RecordingSink {
            events: Arc::clone(&recorded),
            fail_with: None,
        });
        let supervisor =
            ProcessSupervisor::with_timeouts(Duration::from_secs(10), Duration::from_secs(3))
                .with_event_sink(rec_sink);
        supervisor
            .wait_for_shell_prompt(&pty, &info.id, Duration::from_secs(5))
            .await
            .unwrap();

        let ctx = AgentNormalizationContext::from_workspace_path_opt(Some(ws.path()), true);
        let store = HistoryStore::open_in_memory().unwrap();

        // 1. Agent Safe entry -> exactly 1 event (source_kind=ExecutionEngine, source=Agent, pane_id=None)
        pty.lock_session_for_run(&info.id, "run-96-safe")
            .await
            .unwrap();
        let safe_cmd = crate::agent::types::evaluate_phase4_command_gate("pwd", Some(ws.path()))
            .into_agent_safe_for_workspace(Some(ws.path()))
            .unwrap();
        let safe_req = build_agent_safe_command_request(
            "run-96-safe:1:safe".to_string(),
            &safe_cmd,
            &info.id,
            "run-96-safe",
            1,
            ws.path_str(),
        );
        let safe_res = supervisor
            .execute_agent_safe_request(&pty, &safe_cmd, &safe_req, Some(&ws.path_str()))
            .await
            .unwrap();
        pty.unlock_session_for_run(&info.id, "run-96-safe")
            .await
            .unwrap();
        assert_eq!(safe_res.status, CommandState::Completed);
        {
            let evs = recorded.lock();
            assert_eq!(evs.len(), 1);
            assert_eq!(evs[0].source_kind, WatchdogEventSourceKind::ExecutionEngine);
            assert_eq!(evs[0].execution_source, ExecutionSource::Agent);
            assert_eq!(evs[0].run_id.as_deref(), Some("run-96-safe"));
            assert_eq!(evs[0].pane_id, None);
        }

        // 2. Pipeline Safe entry -> exactly 1 event (source=Pipeline, run_id=pipe_96_safe)
        let pipe_ctx = AgentNormalizationContext::with_workspace_and_cwd_paths(
            Some(ws.path()),
            Some(ws.path()),
            false,
        );
        let pipe_eval =
            CommandPolicy::evaluate_pipeline_policy(&["pwd".to_string()], &pipe_ctx).unwrap();
        let pipe_safe = pipe_eval.safe_command().unwrap();
        let pipe_req = build_pipeline_safe_command_request(
            "pipe_96_safe:0:safe".to_string(),
            pipe_safe,
            &info.id,
            Some("pane-pipe-96".to_string()),
            "pipe_96_safe",
            ws.path_str(),
        );
        let pipe_res = supervisor
            .execute_pipeline_safe_request(&pty, pipe_safe, &pipe_req)
            .await
            .unwrap();
        assert_eq!(pipe_res.status, CommandState::Completed);
        {
            let evs = recorded.lock();
            assert_eq!(evs.len(), 2);
            assert_eq!(evs[1].source_kind, WatchdogEventSourceKind::ExecutionEngine);
            assert_eq!(evs[1].execution_source, ExecutionSource::Pipeline);
            assert_eq!(evs[1].run_id.as_deref(), Some("pipe_96_safe"));
            assert_eq!(evs[1].pane_id.as_deref(), Some("pane-pipe-96"));
        }

        // 3. Pipeline Approved entry -> exactly 1 event (source=Pipeline, run_id=pipe_96_apr)
        let apr_registry = tokio::sync::Mutex::new(ApprovalRegistry::new());
        {
            let mut reg = apr_registry.lock().await;
            reg.submit_step_command_with_audit(
                ApprovalRequestParams {
                    approval_id: "apr_pipe_96_0".to_string(),
                    run_id: "pipe_96_apr".to_string(),
                    step_index: 0,
                    session_id: info.id.clone(),
                    pane_id: Some("pane-pipe-96-apr".to_string()),
                    workspace_root: Some(ws.path_str()),
                    cwd: ws.path_str(),
                    raw_command: "printf PIPE_96_OK".to_string(),
                    created_at_ms: 1_000,
                    timeout_ms: Some(60_000),
                },
                &ctx,
                Some(&store),
            )
            .unwrap();
            reg.approve_single_step_display_with_audit(
                "apr_pipe_96_0",
                1_100,
                None,
                &ctx,
                Some(&store),
            )
            .unwrap();
        }
        let pipe_apr_req = build_pipeline_approved_command_request(
            "pipe_96_apr",
            "apr_pipe_96_0",
            &info.id,
            Some("pane-pipe-96-apr".to_string()),
            vec!["printf PIPE_96_OK".to_string()],
            &apr_registry,
        )
        .await
        .unwrap();
        let pipe_apr_res = supervisor
            .execute_pipeline_approved_request(
                &pty,
                &apr_registry,
                &store,
                &ctx,
                "pipe_96_apr",
                "apr_pipe_96_0",
                &pipe_apr_req,
                1_200,
            )
            .await
            .unwrap();
        assert_eq!(pipe_apr_res.status, CommandState::Completed);
        {
            let evs = recorded.lock();
            assert_eq!(evs.len(), 3);
            assert_eq!(evs[2].source_kind, WatchdogEventSourceKind::ExecutionEngine);
            assert_eq!(evs[2].execution_source, ExecutionSource::Pipeline);
            assert_eq!(evs[2].run_id.as_deref(), Some("pipe_96_apr"));
            assert_eq!(evs[2].pane_id.as_deref(), Some("pane-pipe-96-apr"));
        }

        // 4. Agent Approved entry wired to real WatchdogService via WatchdogExecutionEventSink:
        //    fatal exit 139 reaches FatalPattern + correlation cluster + watchdog_audit_log.
        let wd_service = Arc::new(WatchdogService::new());
        let wd_store = Arc::new(HistoryStore::open_in_memory().unwrap());
        let wd_sink: Arc<dyn ExecutionEventSink> = Arc::new(WatchdogExecutionEventSink::new(
            Arc::clone(&wd_service),
            Arc::clone(&wd_store),
            Arc::new(|| true),
        ));
        supervisor.set_event_sink(Some(wd_sink));

        let mut run = AgentRun::new_default("run-96-apr", &info.id).unwrap();
        run.transition(
            AgentRunState::Planning,
            RunTransitionReason::PlanningStarted,
            1_000,
        )
        .unwrap();
        let mut gate = ApprovalGate::new();
        let plan = make_plan(vec![make_step(
            1,
            PlannedStepGate::RequiresApprovalNotExecuted,
        )]);
        let mut pm = ManagedTaskPlan::new();
        pm.adopt_plan(&run, plan).unwrap();
        pm.apply_planning_transition(&mut run, 1_010).unwrap();
        {
            let mut reg = apr_registry.lock().await;
            gate.submit_step_approval(
                &run,
                &pm,
                &mut reg,
                &store,
                &ctx,
                ApprovalSubmissionSpec {
                    step_index: 1,
                    approval_id: "apr-96-139".to_string(),
                    pane_id: None,
                    workspace_root: Some(ws.path_str()),
                    cwd: ws.path_str(),
                    raw_command: "sh -c 'exit 139'".to_string(),
                    timeout_ms: Some(60_000),
                },
                1_020,
            )
            .unwrap();
            reg.approve_single_step_display_with_audit(
                "apr-96-139",
                1_030,
                None,
                &ctx,
                Some(&store),
            )
            .unwrap();
        }
        run.transition(
            AgentRunState::Running,
            RunTransitionReason::ApprovalsSatisfied {
                approval_ids: vec!["apr-96-139".to_string()],
            },
            1_040,
        )
        .unwrap();
        pty.lock_session_for_run(&info.id, run.run_id())
            .await
            .unwrap();
        let apr_req = build_approved_command_request(&run, &gate, &apr_registry, 1)
            .await
            .unwrap();
        let apr_res = supervisor
            .execute_approved_step_request(
                &pty,
                &mut run,
                &gate,
                &apr_registry,
                &store,
                &ctx,
                1,
                &apr_req,
                1_050,
            )
            .await
            .unwrap();
        pty.unlock_session_for_run(&info.id, run.run_id())
            .await
            .unwrap();
        assert_eq!(apr_res.status, CommandState::Failed);
        assert_eq!(apr_res.exit_code, Some(139));

        let m = wd_service.metrics();
        assert_eq!(m.total_events, 1);
        assert_eq!(m.fatal_events, 1);
        assert_eq!(m.emitted_fatal_notifications, 1);
        let audit_rows = wd_store
            .query_watchdog_audit_entries(Some(&info.id), None)
            .unwrap();
        assert_eq!(audit_rows.len(), 1);
        assert_eq!(audit_rows[0].event_kind, "diagnosis_requested");
        assert_eq!(audit_rows[0].classification, "fatal_pattern");
        assert_eq!(audit_rows[0].exit_code, Some(139));

        // 5. Failing sink must NOT fail execution or alter CommandResult.
        let failing_sink = Arc::new(RecordingSink {
            events: Arc::new(Mutex::new(Vec::new())),
            fail_with: Some("simulated watchdog failure".to_string()),
        });
        supervisor.set_event_sink(Some(failing_sink));
        pty.lock_session_for_run(&info.id, "run-96-safe")
            .await
            .unwrap();
        let ok_after_sink_err = supervisor
            .execute_agent_safe_request(&pty, &safe_cmd, &safe_req, Some(&ws.path_str()))
            .await
            .unwrap();
        pty.unlock_session_for_run(&info.id, "run-96-safe")
            .await
            .unwrap();
        assert_eq!(ok_after_sink_err.status, CommandState::Completed);
        assert_eq!(ok_after_sink_err.exit_code, Some(0));
        assert!(ok_after_sink_err.output_masked.contains(&ws.path_str()));

        let _ = pty.close(&info.id).await;
    }

    #[tokio::test]
    async fn step9_7_history_recording_pipeline_sigint_and_history_failure_isolation() {
        use crate::agent_review::approval::ApprovalRequestParams;
        use crate::command_policy::CommandPolicy;
        use crate::execution_adapter::{
            build_pipeline_approved_command_request, build_pipeline_safe_command_request,
        };
        use crate::execution_types::ExecutionSource;
        use crate::history_store::HistoryQuery;
        use crate::pty::PtyCreateOptions;
        use crate::shell_integration::{ShellIntegrationManager, ShellIntegrationMode};
        use crate::watchdog::{WatchdogCommandEvent, WatchdogEventSourceKind};

        struct CountingSink(Arc<Mutex<Vec<WatchdogCommandEvent>>>);
        impl ExecutionEventSink for CountingSink {
            fn on_command_executed(
                &self,
                request: &CommandRequest,
                result: &CommandResult,
                occurred_at_ms: i64,
            ) -> Result<(), String> {
                self.0
                    .lock()
                    .push(WatchdogCommandEvent::from_execution_engine(
                        request,
                        result,
                        occurred_at_ms,
                    ));
                Ok(())
            }
        }

        let ws = TempWorkspace::new("step9_7_hist");
        let pty = PtyManager::new();
        let si_mgr = ShellIntegrationManager::with_base_dir(ws.path().join("si"));
        let info = pty
            .create_pty_internal(
                None,
                PtyCreateOptions {
                    rows: 24,
                    cols: 80,
                    cwd: Some(ws.path_str()),
                    shell: Some("/bin/bash".to_string()),
                },
                &si_mgr,
                ShellIntegrationMode::Auto,
            )
            .await
            .unwrap();

        let store = Arc::new(HistoryStore::open_in_memory().unwrap());
        let wd_events = Arc::new(Mutex::new(Vec::new()));
        let supervisor =
            ProcessSupervisor::with_timeouts(Duration::from_secs(10), Duration::from_secs(3))
                .with_history_store(Arc::clone(&store))
                .with_event_sink(Arc::new(CountingSink(Arc::clone(&wd_events))));
        supervisor
            .wait_for_shell_prompt(&pty, &info.id, Duration::from_secs(5))
            .await
            .unwrap();

        let ctx = AgentNormalizationContext::from_workspace_path_opt(Some(ws.path()), true);
        let pipe_ctx = AgentNormalizationContext::with_workspace_and_cwd_paths(
            Some(ws.path()),
            Some(ws.path()),
            false,
        );

        let query_session = |sid: &str| {
            store
                .query_records(&HistoryQuery {
                    session_id: Some(sid.to_string()),
                    limit: Some(50),
                    ..Default::default()
                })
                .unwrap()
                .records
        };

        // 1. Agent Safe -> exactly 1 record in command_history
        pty.lock_session_for_run(&info.id, "run-97-safe")
            .await
            .unwrap();
        let safe_cmd = crate::agent::types::evaluate_phase4_command_gate("pwd", Some(ws.path()))
            .into_agent_safe_for_workspace(Some(ws.path()))
            .unwrap();
        let safe_req = build_agent_safe_command_request(
            "run-97-safe:1:safe".to_string(),
            &safe_cmd,
            &info.id,
            "run-97-safe",
            1,
            ws.path_str(),
        );
        supervisor
            .execute_agent_safe_request(&pty, &safe_cmd, &safe_req, Some(&ws.path_str()))
            .await
            .unwrap();
        pty.unlock_session_for_run(&info.id, "run-97-safe")
            .await
            .unwrap();
        let rows = query_session(&info.id);
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].id, "eng_run-97-safe:1:safe");
        assert_eq!(rows[0].source, ExecutionSource::Agent);
        assert_eq!(rows[0].agent_run_id.as_deref(), Some("run-97-safe"));
        assert_eq!(rows[0].pane_id, "");
        assert!(rows[0].osc133);

        // 2. Pipeline Safe -> exactly 1 record added (agent_run_id = None)
        let pipe_eval =
            CommandPolicy::evaluate_pipeline_policy(&["pwd".to_string()], &pipe_ctx).unwrap();
        let pipe_safe = pipe_eval.safe_command().unwrap();
        let pipe_req = build_pipeline_safe_command_request(
            "pipe_97_safe:0:safe".to_string(),
            pipe_safe,
            &info.id,
            Some("pane-pipe-97".to_string()),
            "pipe_97_safe",
            ws.path_str(),
        );
        supervisor
            .execute_pipeline_safe_request(&pty, pipe_safe, &pipe_req)
            .await
            .unwrap();
        let rows = query_session(&info.id);
        assert_eq!(rows.len(), 2);
        let pipe_row = rows
            .iter()
            .find(|r| r.id == "eng_pipe_97_safe:0:safe")
            .unwrap();
        assert_eq!(pipe_row.source, ExecutionSource::Pipeline);
        assert_eq!(pipe_row.agent_run_id, None);
        assert_eq!(pipe_row.pane_id, "pane-pipe-97");

        // 3. Pipeline Approved with exit 130 (SIGINT/Ctrl+C) -> Interrupted + CancelledByUser
        let apr_registry = tokio::sync::Mutex::new(ApprovalRegistry::new());
        {
            let mut reg = apr_registry.lock().await;
            reg.submit_step_command_with_audit(
                ApprovalRequestParams {
                    approval_id: "apr_pipe_97_130".to_string(),
                    run_id: "pipe_97_130".to_string(),
                    step_index: 0,
                    session_id: info.id.clone(),
                    pane_id: Some("pane-pipe-97-apr".to_string()),
                    workspace_root: Some(ws.path_str()),
                    cwd: ws.path_str(),
                    raw_command: "sh -c 'exit 130'".to_string(),
                    created_at_ms: 1_000,
                    timeout_ms: Some(60_000),
                },
                &pipe_ctx,
                Some(store.as_ref()),
            )
            .unwrap();
            reg.approve_single_step_display_with_audit(
                "apr_pipe_97_130",
                1_100,
                None,
                &pipe_ctx,
                Some(store.as_ref()),
            )
            .unwrap();
        }
        let pipe_130_req = build_pipeline_approved_command_request(
            "pipe_97_130",
            "apr_pipe_97_130",
            &info.id,
            Some("pane-pipe-97-apr".to_string()),
            vec!["sh -c 'exit 130'".to_string()],
            &apr_registry,
        )
        .await
        .unwrap();
        let pipe_130_res = supervisor
            .execute_pipeline_approved_request(
                &pty,
                &apr_registry,
                store.as_ref(),
                &pipe_ctx,
                "pipe_97_130",
                "apr_pipe_97_130",
                &pipe_130_req,
                1_200,
            )
            .await
            .unwrap();
        assert_eq!(pipe_130_res.status, CommandState::Interrupted);
        assert_eq!(pipe_130_res.exit_code, Some(130));
        assert_eq!(
            pipe_130_res.termination_reason,
            Some(TerminationReason::CancelledByUser)
        );
        let rows = query_session(&info.id);
        assert_eq!(rows.len(), 3);
        let p130_row = rows
            .iter()
            .find(|r| r.id == format!("eng_{}", pipe_130_req.request_id))
            .unwrap();
        assert_eq!(p130_row.status, CommandState::Interrupted);
        assert_eq!(p130_row.exit_code, Some(130));
        assert_eq!(p130_row.source, ExecutionSource::Pipeline);
        assert_eq!(p130_row.agent_run_id, None);

        // 4. Agent Approved with un-interrupted exit 130 MUST stay Failed (D-P7-04 preserved)
        let mut run = AgentRun::new_default("run-97-apr-130", &info.id).unwrap();
        run.transition(
            AgentRunState::Planning,
            RunTransitionReason::PlanningStarted,
            1_000,
        )
        .unwrap();
        let mut gate = ApprovalGate::new();
        let plan = make_plan(vec![make_step(
            1,
            PlannedStepGate::RequiresApprovalNotExecuted,
        )]);
        let mut pm = ManagedTaskPlan::new();
        pm.adopt_plan(&run, plan).unwrap();
        pm.apply_planning_transition(&mut run, 1_010).unwrap();
        {
            let mut reg = apr_registry.lock().await;
            gate.submit_step_approval(
                &run,
                &pm,
                &mut reg,
                store.as_ref(),
                &ctx,
                ApprovalSubmissionSpec {
                    step_index: 1,
                    approval_id: "apr-97-agent-130".to_string(),
                    pane_id: None,
                    workspace_root: Some(ws.path_str()),
                    cwd: ws.path_str(),
                    raw_command: "sh -c 'exit 130'".to_string(),
                    timeout_ms: Some(60_000),
                },
                1_020,
            )
            .unwrap();
            reg.approve_single_step_display_with_audit(
                "apr-97-agent-130",
                1_030,
                None,
                &ctx,
                Some(store.as_ref()),
            )
            .unwrap();
        }
        run.transition(
            AgentRunState::Running,
            RunTransitionReason::ApprovalsSatisfied {
                approval_ids: vec!["apr-97-agent-130".to_string()],
            },
            1_040,
        )
        .unwrap();
        pty.lock_session_for_run(&info.id, run.run_id())
            .await
            .unwrap();
        let agent_130_req = build_approved_command_request(&run, &gate, &apr_registry, 1)
            .await
            .unwrap();
        let agent_130_res = supervisor
            .execute_approved_step_request(
                &pty,
                &mut run,
                &gate,
                &apr_registry,
                store.as_ref(),
                &ctx,
                1,
                &agent_130_req,
                1_050,
            )
            .await
            .unwrap();
        pty.unlock_session_for_run(&info.id, run.run_id())
            .await
            .unwrap();
        assert_eq!(agent_130_res.status, CommandState::Failed);
        assert_eq!(agent_130_res.exit_code, Some(130));
        assert_eq!(
            agent_130_res.termination_reason,
            Some(TerminationReason::NonZeroExit)
        );
        let rows = query_session(&info.id);
        assert_eq!(rows.len(), 4);
        let a130_row = rows
            .iter()
            .find(|r| r.id == format!("eng_{}", agent_130_req.request_id))
            .unwrap();
        assert_eq!(a130_row.status, CommandState::Failed);
        assert_eq!(a130_row.agent_run_id.as_deref(), Some("run-97-apr-130"));

        // 5. History write failure must NOT fail execution, alter CommandResult, or drop Watchdog.
        let wd_count_before = wd_events.lock().len();
        store.debug_set_fail_record_upserts(true);
        pty.lock_session_for_run(&info.id, "run-97-safe")
            .await
            .unwrap();
        let fail_req = build_agent_safe_command_request(
            "run-97-safe:2:safe".to_string(),
            &safe_cmd,
            &info.id,
            "run-97-safe",
            2,
            ws.path_str(),
        );
        let res_after_db_err = supervisor
            .execute_agent_safe_request(&pty, &safe_cmd, &fail_req, Some(&ws.path_str()))
            .await
            .unwrap();
        pty.unlock_session_for_run(&info.id, "run-97-safe")
            .await
            .unwrap();
        store.debug_set_fail_record_upserts(false);

        assert_eq!(res_after_db_err.status, CommandState::Completed);
        assert_eq!(res_after_db_err.exit_code, Some(0));
        assert_eq!(wd_events.lock().len(), wd_count_before + 1);
        assert_eq!(
            wd_events.lock().last().unwrap().source_kind,
            WatchdogEventSourceKind::ExecutionEngine
        );
        // Failed insert must not have added a 5th row.
        assert_eq!(query_session(&info.id).len(), 4);

        let _ = pty.close(&info.id).await;
    }

    #[tokio::test]
    async fn rev01_pipeline_approved_rejects_session_mismatch_without_consuming_or_executing() {
        use crate::agent_review::approval::{ApprovalRequestParams, ApprovalState};
        use crate::execution_adapter::build_pipeline_approved_command_request;
        use crate::pty::PtyCreateOptions;
        use crate::shell_integration::{ShellIntegrationManager, ShellIntegrationMode};

        let ws = TempWorkspace::new("rev01_session_mismatch");
        let marker = ws.path().join("should_not_exist.marker");
        let cmd = format!("sh -c 'echo RAN > {}'", marker.display());
        let pty = PtyManager::new();
        let si_mgr = ShellIntegrationManager::with_base_dir(ws.path().join("si"));
        let opts_a = PtyCreateOptions {
            rows: 24,
            cols: 80,
            cwd: Some(ws.path_str()),
            shell: Some("/bin/bash".to_string()),
        };
        let opts_b = PtyCreateOptions {
            rows: 24,
            cols: 80,
            cwd: Some(ws.path_str()),
            shell: Some("/bin/bash".to_string()),
        };
        let session_a = pty
            .create_pty_internal(None, opts_a, &si_mgr, ShellIntegrationMode::Auto)
            .await
            .unwrap();
        let session_b = pty
            .create_pty_internal(None, opts_b, &si_mgr, ShellIntegrationMode::Auto)
            .await
            .unwrap();

        let supervisor =
            ProcessSupervisor::with_timeouts(Duration::from_secs(10), Duration::from_secs(3));
        supervisor
            .wait_for_shell_prompt(&pty, &session_a.id, Duration::from_secs(5))
            .await
            .unwrap();
        supervisor
            .wait_for_shell_prompt(&pty, &session_b.id, Duration::from_secs(5))
            .await
            .unwrap();

        let ctx = AgentNormalizationContext::with_workspace_and_cwd_paths(
            Some(ws.path()),
            Some(ws.path()),
            false,
        );
        let store = HistoryStore::open_in_memory().unwrap();
        let apr_registry = tokio::sync::Mutex::new(ApprovalRegistry::new());
        {
            let mut reg = apr_registry.lock().await;
            reg.submit_step_command_with_audit(
                ApprovalRequestParams {
                    approval_id: "apr_pipe_rev01_0".to_string(),
                    run_id: "pipe_rev01".to_string(),
                    step_index: 0,
                    session_id: session_a.id.clone(),
                    pane_id: Some("pane-a".to_string()),
                    workspace_root: Some(ws.path_str()),
                    cwd: ws.path_str(),
                    raw_command: cmd.clone(),
                    created_at_ms: 1_000,
                    timeout_ms: Some(60_000),
                },
                &ctx,
                Some(&store),
            )
            .unwrap();
            reg.approve_single_step_display_with_audit(
                "apr_pipe_rev01_0",
                1_100,
                None,
                &ctx,
                Some(&store),
            )
            .unwrap();
        }

        // Attempt to execute approval issued for session_a on session_b.
        let mismatched_req = build_pipeline_approved_command_request(
            "pipe_rev01",
            "apr_pipe_rev01_0",
            &session_b.id,
            Some("pane-b".to_string()),
            vec![cmd],
            &apr_registry,
        )
        .await
        .unwrap();
        let err = supervisor
            .execute_pipeline_approved_request(
                &pty,
                &apr_registry,
                &store,
                &ctx,
                "pipe_rev01",
                "apr_pipe_rev01_0",
                &mismatched_req,
                1_200,
            )
            .await
            .unwrap_err();
        match err {
            SupervisorError::RequestMismatch { detail } => {
                assert!(
                    detail.contains(&session_b.id) && detail.contains(&session_a.id),
                    "expected both session ids in detail, got: {detail}"
                );
            }
            other => panic!("expected RequestMismatch, got: {other:?}"),
        }

        // (a) Command must NOT have been executed.
        assert!(!marker.exists());
        // (b) Ticket must NOT have been consumed.
        {
            let reg = apr_registry.lock().await;
            let req = reg.get("apr_pipe_rev01_0").unwrap();
            assert_eq!(req.state, ApprovalState::ApprovedNotExecuted);
            assert!(!req.executed);
        }
        // Neither session should hold a lingering lock.
        assert_eq!(pty.session_lock_holder(&session_a.id).await.unwrap(), None);
        assert_eq!(pty.session_lock_holder(&session_b.id).await.unwrap(), None);

        let _ = pty.close(&session_a.id).await;
        let _ = pty.close(&session_b.id).await;
    }

    #[tokio::test]
    async fn rev02_pipeline_approved_rejects_locked_session_without_consuming_ticket() {
        use crate::agent_review::approval::{ApprovalRequestParams, ApprovalState};
        use crate::execution_adapter::build_pipeline_approved_command_request;
        use crate::pty::PtyCreateOptions;
        use crate::shell_integration::{ShellIntegrationManager, ShellIntegrationMode};

        let ws = TempWorkspace::new("rev02_locked");
        let marker = ws.path().join("should_not_exist.marker");
        let cmd = format!("sh -c 'echo RAN > {}'", marker.display());
        let pty = PtyManager::new();
        let si_mgr = ShellIntegrationManager::with_base_dir(ws.path().join("si"));
        let opts = PtyCreateOptions {
            rows: 24,
            cols: 80,
            cwd: Some(ws.path_str()),
            shell: Some("/bin/bash".to_string()),
        };
        let info = pty
            .create_pty_internal(None, opts, &si_mgr, ShellIntegrationMode::Auto)
            .await
            .unwrap();
        let supervisor =
            ProcessSupervisor::with_timeouts(Duration::from_secs(10), Duration::from_secs(3));
        supervisor
            .wait_for_shell_prompt(&pty, &info.id, Duration::from_secs(5))
            .await
            .unwrap();

        let ctx = AgentNormalizationContext::with_workspace_and_cwd_paths(
            Some(ws.path()),
            Some(ws.path()),
            false,
        );
        let store = HistoryStore::open_in_memory().unwrap();
        let apr_registry = tokio::sync::Mutex::new(ApprovalRegistry::new());
        {
            let mut reg = apr_registry.lock().await;
            reg.submit_step_command_with_audit(
                ApprovalRequestParams {
                    approval_id: "apr_pipe_rev02_lock_0".to_string(),
                    run_id: "pipe_rev02_lock".to_string(),
                    step_index: 0,
                    session_id: info.id.clone(),
                    pane_id: Some("pane-lock".to_string()),
                    workspace_root: Some(ws.path_str()),
                    cwd: ws.path_str(),
                    raw_command: cmd.clone(),
                    created_at_ms: 1_000,
                    timeout_ms: Some(60_000),
                },
                &ctx,
                Some(&store),
            )
            .unwrap();
            reg.approve_single_step_display_with_audit(
                "apr_pipe_rev02_lock_0",
                1_100,
                None,
                &ctx,
                Some(&store),
            )
            .unwrap();
        }

        // Another run holds the session lock.
        pty.lock_session_for_run(&info.id, "other-holder-run")
            .await
            .unwrap();
        let req = build_pipeline_approved_command_request(
            "pipe_rev02_lock",
            "apr_pipe_rev02_lock_0",
            &info.id,
            Some("pane-lock".to_string()),
            vec![cmd],
            &apr_registry,
        )
        .await
        .unwrap();
        let err = supervisor
            .execute_pipeline_approved_request(
                &pty,
                &apr_registry,
                &store,
                &ctx,
                "pipe_rev02_lock",
                "apr_pipe_rev02_lock_0",
                &req,
                1_200,
            )
            .await
            .unwrap_err();
        assert!(matches!(
            err,
            SupervisorError::SessionLock(SessionLockError::AlreadyLocked { .. })
        ));
        assert!(!marker.exists());
        {
            let reg = apr_registry.lock().await;
            let saved = reg.get("apr_pipe_rev02_lock_0").unwrap();
            assert_eq!(saved.state, ApprovalState::ApprovedNotExecuted);
            assert!(!saved.executed);
        }
        assert_eq!(
            pty.session_lock_holder(&info.id).await.unwrap().as_deref(),
            Some("other-holder-run")
        );

        pty.unlock_session_for_run(&info.id, "other-holder-run")
            .await
            .unwrap();
        let _ = pty.close(&info.id).await;
    }

    #[tokio::test]
    async fn rev02_pipeline_approved_releases_lock_when_ticket_consume_fails() {
        use crate::agent_review::approval::{ApprovalRequestParams, ApprovalState};
        use crate::execution_adapter::build_pipeline_approved_command_request;
        use crate::pty::PtyCreateOptions;
        use crate::shell_integration::{ShellIntegrationManager, ShellIntegrationMode};

        let ws = TempWorkspace::new("rev02_consume_fail");
        let marker = ws.path().join("should_not_exist.marker");
        let cmd = format!("sh -c 'echo RAN > {}'", marker.display());
        let pty = PtyManager::new();
        let si_mgr = ShellIntegrationManager::with_base_dir(ws.path().join("si"));
        let opts = PtyCreateOptions {
            rows: 24,
            cols: 80,
            cwd: Some(ws.path_str()),
            shell: Some("/bin/bash".to_string()),
        };
        let info = pty
            .create_pty_internal(None, opts, &si_mgr, ShellIntegrationMode::Auto)
            .await
            .unwrap();
        let supervisor =
            ProcessSupervisor::with_timeouts(Duration::from_secs(10), Duration::from_secs(3));
        supervisor
            .wait_for_shell_prompt(&pty, &info.id, Duration::from_secs(5))
            .await
            .unwrap();

        let ctx = AgentNormalizationContext::with_workspace_and_cwd_paths(
            Some(ws.path()),
            Some(ws.path()),
            false,
        );
        let store = HistoryStore::open_in_memory().unwrap();
        let apr_registry = tokio::sync::Mutex::new(ApprovalRegistry::new());
        {
            let mut reg = apr_registry.lock().await;
            // Intentionally leave ticket in Pending state so pre-validation passes,
            // lock_session_for_run succeeds, and consume_issued_ticket_for_phase7_with_audit fails.
            reg.submit_step_command_with_audit(
                ApprovalRequestParams {
                    approval_id: "apr_pipe_rev02_fail_0".to_string(),
                    run_id: "pipe_rev02_fail".to_string(),
                    step_index: 0,
                    session_id: info.id.clone(),
                    pane_id: Some("pane-fail".to_string()),
                    workspace_root: Some(ws.path_str()),
                    cwd: ws.path_str(),
                    raw_command: cmd.clone(),
                    created_at_ms: 1_000,
                    timeout_ms: Some(60_000),
                },
                &ctx,
                Some(&store),
            )
            .unwrap();
        }
        let req = build_pipeline_approved_command_request(
            "pipe_rev02_fail",
            "apr_pipe_rev02_fail_0",
            &info.id,
            Some("pane-fail".to_string()),
            vec![cmd],
            &apr_registry,
        )
        .await
        .unwrap();
        let err = supervisor
            .execute_pipeline_approved_request(
                &pty,
                &apr_registry,
                &store,
                &ctx,
                "pipe_rev02_fail",
                "apr_pipe_rev02_fail_0",
                &req,
                1_200,
            )
            .await
            .unwrap_err();
        assert!(matches!(
            err,
            SupervisorError::ApprovalConsume(ApprovalModelError::InvalidStateTransition {
                current_state: ApprovalState::Pending,
                ..
            })
        ));
        assert!(!marker.exists());
        assert_eq!(pty.session_lock_holder(&info.id).await.unwrap(), None);

        let _ = pty.close(&info.id).await;
    }

    #[tokio::test]
    async fn rev03_pipeline_approved_notifies_and_returns_result_on_audit_insert_failure() {
        use crate::agent_review::approval::{ApprovalRequestParams, ApprovalState};
        use crate::execution_adapter::build_pipeline_approved_command_request;
        use crate::execution_types::ExecutionSource;
        use crate::history_store::HistoryQuery;
        use crate::pty::PtyCreateOptions;
        use crate::shell_integration::{ShellIntegrationManager, ShellIntegrationMode};

        struct CountingSink {
            events: Arc<Mutex<Vec<(String, CommandState, ExecutionSource)>>>,
        }
        impl ExecutionEventSink for CountingSink {
            fn on_command_executed(
                &self,
                request: &CommandRequest,
                result: &CommandResult,
                _occurred_at_ms: i64,
            ) -> Result<(), String> {
                self.events.lock().push((
                    request.request_id.clone(),
                    result.status,
                    request.source,
                ));
                Ok(())
            }
        }

        let ws = TempWorkspace::new("rev03_pipeline_audit_fail");
        let counter = ws.path().join("ran.count");
        let go_flag = ws.path().join("go.flag");
        let cmd = format!(
            "sh -c 'echo RUN >> {}; n=0; while [ ! -f {} ] && [ $n -lt 250 ]; do sleep 0.02; n=$((n+1)); done'",
            counter.display(),
            go_flag.display()
        );
        let pty = PtyManager::new();
        let si_mgr = ShellIntegrationManager::with_base_dir(ws.path().join("si"));
        let opts = PtyCreateOptions {
            rows: 24,
            cols: 80,
            cwd: Some(ws.path_str()),
            shell: Some("/bin/bash".to_string()),
        };
        let info = pty
            .create_pty_internal(None, opts, &si_mgr, ShellIntegrationMode::Auto)
            .await
            .unwrap();

        let store = Arc::new(HistoryStore::open_in_memory().unwrap());
        let wd_events = Arc::new(Mutex::new(Vec::new()));
        let sink: Arc<dyn ExecutionEventSink> = Arc::new(CountingSink {
            events: Arc::clone(&wd_events),
        });
        let supervisor =
            ProcessSupervisor::with_timeouts(Duration::from_secs(10), Duration::from_secs(3))
                .with_history_store(Arc::clone(&store))
                .with_event_sink(sink);
        supervisor
            .wait_for_shell_prompt(&pty, &info.id, Duration::from_secs(5))
            .await
            .unwrap();

        let ctx = AgentNormalizationContext::with_workspace_and_cwd_paths(
            Some(ws.path()),
            Some(ws.path()),
            false,
        );
        let apr_registry = Arc::new(tokio::sync::Mutex::new(ApprovalRegistry::new()));
        {
            let mut reg = apr_registry.lock().await;
            reg.submit_step_command_with_audit(
                ApprovalRequestParams {
                    approval_id: "apr_pipe_rev03_0".to_string(),
                    run_id: "pipe_rev03".to_string(),
                    step_index: 0,
                    session_id: info.id.clone(),
                    pane_id: Some("pane-rev03".to_string()),
                    workspace_root: Some(ws.path_str()),
                    cwd: ws.path_str(),
                    raw_command: cmd.clone(),
                    created_at_ms: 1_000,
                    timeout_ms: Some(60_000),
                },
                &ctx,
                Some(store.as_ref()),
            )
            .unwrap();
            reg.approve_single_step_display_with_audit(
                "apr_pipe_rev03_0",
                1_100,
                None,
                &ctx,
                Some(store.as_ref()),
            )
            .unwrap();
        }
        let req = build_pipeline_approved_command_request(
            "pipe_rev03",
            "apr_pipe_rev03_0",
            &info.id,
            Some("pane-rev03".to_string()),
            vec![cmd],
            &apr_registry,
        )
        .await
        .unwrap();

        // Inject audit insert failure strictly AFTER ticket consumption (aud_consume)
        // succeeds and while the command is running, before aud_exec is recorded.
        let watcher_reg = Arc::clone(&apr_registry);
        let watcher_store = Arc::clone(&store);
        let watcher_counter = counter.clone();
        let watcher_go = go_flag.clone();
        let watcher = tokio::spawn(async move {
            for _ in 0..250 {
                let consumed = watcher_reg
                    .lock()
                    .await
                    .get("apr_pipe_rev03_0")
                    .is_some_and(|r| r.state == ApprovalState::Consumed);
                if consumed && watcher_counter.exists() {
                    watcher_store.debug_set_fail_audit_inserts(true);
                    std::fs::write(&watcher_go, "go").unwrap();
                    return;
                }
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
            panic!("timed out waiting for ticket consume and command start");
        });

        let exec_res = supervisor
            .execute_pipeline_approved_request(
                &pty,
                &apr_registry,
                store.as_ref(),
                &ctx,
                "pipe_rev03",
                "apr_pipe_rev03_0",
                &req,
                1_200,
            )
            .await;
        watcher.await.unwrap();

        // (b) Return value reflects command execution success despite audit DB failure.
        let result = exec_res.expect("audit insert failure must not turn execution into Err");
        assert_eq!(result.status, CommandState::Completed);
        assert_eq!(result.exit_code, Some(0));

        // (a) Command executed once.
        let lines = std::fs::read_to_string(&counter).unwrap();
        assert_eq!(lines.lines().count(), 1);

        // (c) ExecutionRecord was written to command_history.
        let rows = store
            .query_records(&HistoryQuery {
                session_id: Some(info.id.clone()),
                limit: Some(10),
                ..Default::default()
            })
            .unwrap()
            .records;
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].id, format!("eng_{}", req.request_id));
        assert_eq!(rows[0].source, ExecutionSource::Pipeline);
        assert_eq!(rows[0].status, CommandState::Completed);

        // (d) Watchdog sink received exactly 1 event.
        {
            let evs = wd_events.lock();
            assert_eq!(evs.len(), 1);
            assert_eq!(evs[0].0, req.request_id);
            assert_eq!(evs[0].1, CommandState::Completed);
            assert_eq!(evs[0].2, ExecutionSource::Pipeline);
        }

        // Proof that audit insert actually failed (registry two-phase invariant preserved).
        {
            let reg = apr_registry.lock().await;
            let saved = reg.get("apr_pipe_rev03_0").unwrap();
            assert_eq!(saved.state, ApprovalState::Consumed);
            assert!(!saved.executed);
        }

        // (e) Retry must fail closed and NOT re-execute the command.
        store.debug_set_fail_audit_inserts(false);
        let retry_err = supervisor
            .execute_pipeline_approved_request(
                &pty,
                &apr_registry,
                store.as_ref(),
                &ctx,
                "pipe_rev03",
                "apr_pipe_rev03_0",
                &req,
                1_300,
            )
            .await
            .unwrap_err();
        assert!(matches!(
            retry_err,
            SupervisorError::ApprovalConsume(ApprovalModelError::TicketAlreadyConsumed { .. })
        ));
        assert_eq!(
            std::fs::read_to_string(&counter).unwrap().lines().count(),
            1
        );

        // Confirm re-recordability after fault clears (registry semantics unchanged).
        apr_registry
            .lock()
            .await
            .record_approved_execution_result_with_audit(
                "apr_pipe_rev03_0",
                "pipe_rev03",
                0,
                result.status,
                result.exit_code,
                result.provenance,
                1_400,
                Some(store.as_ref()),
            )
            .unwrap();
        assert!(
            apr_registry
                .lock()
                .await
                .get("apr_pipe_rev03_0")
                .unwrap()
                .executed
        );

        let _ = pty.close(&info.id).await;
    }

    #[tokio::test]
    async fn rev03_agent_approved_notifies_and_advances_run_on_audit_insert_failure() {
        use crate::agent_review::approval::ApprovalState;
        use crate::execution_types::ExecutionSource;
        use crate::history_store::HistoryQuery;
        use crate::pty::PtyCreateOptions;
        use crate::shell_integration::{ShellIntegrationManager, ShellIntegrationMode};

        struct CountingSink {
            events: Arc<Mutex<Vec<(String, CommandState, ExecutionSource)>>>,
        }
        impl ExecutionEventSink for CountingSink {
            fn on_command_executed(
                &self,
                request: &CommandRequest,
                result: &CommandResult,
                _occurred_at_ms: i64,
            ) -> Result<(), String> {
                self.events.lock().push((
                    request.request_id.clone(),
                    result.status,
                    request.source,
                ));
                Ok(())
            }
        }

        let ws = TempWorkspace::new("rev03_agent_audit_fail");
        let counter = ws.path().join("ran.count");
        let go_flag = ws.path().join("go.flag");
        let cmd = format!(
            "sh -c 'echo RUN >> {}; n=0; while [ ! -f {} ] && [ $n -lt 250 ]; do sleep 0.02; n=$((n+1)); done'",
            counter.display(),
            go_flag.display()
        );
        let pty = PtyManager::new();
        let si_mgr = ShellIntegrationManager::with_base_dir(ws.path().join("si"));
        let opts = PtyCreateOptions {
            rows: 24,
            cols: 80,
            cwd: Some(ws.path_str()),
            shell: Some("/bin/bash".to_string()),
        };
        let info = pty
            .create_pty_internal(None, opts, &si_mgr, ShellIntegrationMode::Auto)
            .await
            .unwrap();

        let store = Arc::new(HistoryStore::open_in_memory().unwrap());
        let wd_events = Arc::new(Mutex::new(Vec::new()));
        let sink: Arc<dyn ExecutionEventSink> = Arc::new(CountingSink {
            events: Arc::clone(&wd_events),
        });
        let supervisor =
            ProcessSupervisor::with_timeouts(Duration::from_secs(10), Duration::from_secs(3))
                .with_history_store(Arc::clone(&store))
                .with_event_sink(sink);
        supervisor
            .wait_for_shell_prompt(&pty, &info.id, Duration::from_secs(5))
            .await
            .unwrap();

        let ctx = AgentNormalizationContext::from_workspace_path_opt(Some(ws.path()), true);
        let apr_registry = Arc::new(tokio::sync::Mutex::new(ApprovalRegistry::new()));
        let mut run = AgentRun::new_default("run-rev03-agent", &info.id).unwrap();
        run.transition(
            AgentRunState::Planning,
            RunTransitionReason::PlanningStarted,
            1_000,
        )
        .unwrap();
        let mut gate = ApprovalGate::new();
        let plan = make_plan(vec![make_step(
            1,
            PlannedStepGate::RequiresApprovalNotExecuted,
        )]);
        let mut pm = ManagedTaskPlan::new();
        pm.adopt_plan(&run, plan).unwrap();
        pm.apply_planning_transition(&mut run, 1_010).unwrap();
        {
            let mut reg = apr_registry.lock().await;
            gate.submit_step_approval(
                &run,
                &pm,
                &mut reg,
                store.as_ref(),
                &ctx,
                ApprovalSubmissionSpec {
                    step_index: 1,
                    approval_id: "apr-rev03-agent-1".to_string(),
                    pane_id: None,
                    workspace_root: Some(ws.path_str()),
                    cwd: ws.path_str(),
                    raw_command: cmd,
                    timeout_ms: Some(60_000),
                },
                1_020,
            )
            .unwrap();
            reg.approve_single_step_display_with_audit(
                "apr-rev03-agent-1",
                1_030,
                None,
                &ctx,
                Some(store.as_ref()),
            )
            .unwrap();
        }
        run.transition(
            AgentRunState::Running,
            RunTransitionReason::ApprovalsSatisfied {
                approval_ids: vec!["apr-rev03-agent-1".to_string()],
            },
            1_040,
        )
        .unwrap();
        pty.lock_session_for_run(&info.id, run.run_id())
            .await
            .unwrap();
        let req = build_approved_command_request(&run, &gate, &apr_registry, 1)
            .await
            .unwrap();

        let watcher_reg = Arc::clone(&apr_registry);
        let watcher_store = Arc::clone(&store);
        let watcher_counter = counter.clone();
        let watcher_go = go_flag.clone();
        let watcher = tokio::spawn(async move {
            for _ in 0..250 {
                let consumed = watcher_reg
                    .lock()
                    .await
                    .get("apr-rev03-agent-1")
                    .is_some_and(|r| r.state == ApprovalState::Consumed);
                if consumed && watcher_counter.exists() {
                    watcher_store.debug_set_fail_audit_inserts(true);
                    std::fs::write(&watcher_go, "go").unwrap();
                    return;
                }
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
            panic!("timed out waiting for ticket consume and command start");
        });

        let exec_res = supervisor
            .execute_approved_step_request(
                &pty,
                &mut run,
                &gate,
                &apr_registry,
                store.as_ref(),
                &ctx,
                1,
                &req,
                1_050,
            )
            .await;
        watcher.await.unwrap();
        pty.unlock_session_for_run(&info.id, run.run_id())
            .await
            .unwrap();

        // (b) Return value reflects command execution success despite audit DB failure.
        let result = exec_res.expect("audit insert failure must not turn execution into Err");
        assert_eq!(result.status, CommandState::Completed);
        assert_eq!(result.exit_code, Some(0));

        // Run step state advanced as Completed (not rolled back or failed).
        assert_eq!(run.step_states().get(&1), Some(&CommandState::Completed));
        assert_eq!(run.state(), AgentRunState::Running);

        // (a) Command executed once.
        assert_eq!(
            std::fs::read_to_string(&counter).unwrap().lines().count(),
            1
        );

        // (c) ExecutionRecord was written to command_history.
        let rows = store
            .query_records(&HistoryQuery {
                session_id: Some(info.id.clone()),
                limit: Some(10),
                ..Default::default()
            })
            .unwrap()
            .records;
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].id, format!("eng_{}", req.request_id));
        assert_eq!(rows[0].source, ExecutionSource::Agent);
        assert_eq!(rows[0].agent_run_id.as_deref(), Some("run-rev03-agent"));
        assert_eq!(rows[0].status, CommandState::Completed);

        // (d) Watchdog sink received exactly 1 event.
        {
            let evs = wd_events.lock();
            assert_eq!(evs.len(), 1);
            assert_eq!(evs[0].0, req.request_id);
            assert_eq!(evs[0].1, CommandState::Completed);
            assert_eq!(evs[0].2, ExecutionSource::Agent);
        }

        // Proof that audit insert actually failed (registry two-phase invariant preserved).
        {
            let reg = apr_registry.lock().await;
            let saved = reg.get("apr-rev03-agent-1").unwrap();
            assert_eq!(saved.state, ApprovalState::Consumed);
            assert!(!saved.executed);
        }

        // (e) Retry must fail closed and NOT re-execute the command.
        store.debug_set_fail_audit_inserts(false);
        pty.lock_session_for_run(&info.id, run.run_id())
            .await
            .unwrap();
        let retry_err = supervisor
            .execute_approved_step_request(
                &pty,
                &mut run,
                &gate,
                &apr_registry,
                store.as_ref(),
                &ctx,
                1,
                &req,
                1_100,
            )
            .await
            .unwrap_err();
        pty.unlock_session_for_run(&info.id, run.run_id())
            .await
            .unwrap();
        assert!(matches!(
            retry_err,
            SupervisorError::ApprovalConsume(ApprovalModelError::TicketAlreadyConsumed { .. })
        ));
        assert_eq!(
            std::fs::read_to_string(&counter).unwrap().lines().count(),
            1
        );

        let _ = pty.close(&info.id).await;
    }
}
