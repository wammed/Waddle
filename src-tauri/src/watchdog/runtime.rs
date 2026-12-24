//! Phase 5 Step 5.5: Stateful Watchdog runtime service bridging PTY lifecycle events,
//! ON/OFF configuration gating, Step 5.2-5.4 pipelines, and Tauri IPC boundaries.
//!
//! Design invariants (`D-C4`):
//! - Strictly passive/observational: never executes commands or modifies files.
//! - When `enabled == false` (`TerminalConfig::watchdog_enabled == false`), detection,
//!   pipeline recording, banner notification (`should_notify == false`), and diagnosis
//!   execution are completely stopped.

use crate::ai_backend::{AiBackend, CapabilityRegistry};
use crate::execution_adapter::ExecutionEventSink;
use crate::execution_types::{CommandRequest, CommandResult, ExecutionRecord, TerminalEvent};
use crate::history_store::{HistoryStore, WatchdogAuditEntry};
use crate::watchdog::classifier::{WatchdogClassificationContext, WatchdogClassificationTier};
use crate::watchdog::correlation::{
    WatchdogNotificationDecision, WatchdogPipeline, WatchdogPipelineOutcome,
    WatchdogSuppressionMetrics,
};
use crate::watchdog::diagnosis::{
    build_diagnosis_request, build_diagnosis_request_from_outcome, run_watchdog_diagnosis,
    WatchdogDiagnosisFailure, WatchdogDiagnosisFailureKind, WatchdogDiagnosisReport,
    WatchdogDiagnosisRequest, WatchdogDiagnosisRequestError, WatchdogDiagnosisRequestOptions,
    WatchdogDiagnosisTrigger,
};
use crate::watchdog::events::{
    WatchdogCommandEvent, WatchdogExclusionConfigSlot, WatchdogIngressStatus,
    WatchdogServerHealthEvidence,
};
use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use std::sync::Arc;

/// Response returned when a command/terminal event is evaluated by Watchdog.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WatchdogIngestResponse {
    pub status: WatchdogIngressStatus,
    pub should_notify: bool,
    pub outcome: Option<WatchdogPipelineOutcome>,
    pub diagnosis_request: Option<WatchdogDiagnosisRequest>,
    /// Populated when best-effort `watchdog_audit_log` persistence failed (`D-P7-05`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub audit_error: Option<String>,
}

impl WatchdogIngestResponse {
    pub fn disabled() -> Self {
        Self {
            status: WatchdogIngressStatus::Disabled,
            should_notify: false,
            outcome: None,
            diagnosis_request: None,
            audit_error: None,
        }
    }

    pub fn accepted_noop() -> Self {
        Self {
            status: WatchdogIngressStatus::Accepted,
            should_notify: false,
            outcome: None,
            diagnosis_request: None,
            audit_error: None,
        }
    }
}

/// Structured diagnosis execution response returned over Tauri IPC.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "status", rename_all = "snake_case")]
pub enum WatchdogDiagnosisResult {
    Succeeded {
        report: Box<WatchdogDiagnosisReport>,
        /// Populated when best-effort `watchdog_audit_log` persistence failed (`D-P7-05`).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        audit_error: Option<String>,
    },
    Failed {
        failure: WatchdogDiagnosisFailure,
        /// Populated when best-effort `watchdog_audit_log` persistence failed (`D-P7-05`).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        audit_error: Option<String>,
    },
}

impl WatchdogDiagnosisResult {
    /// Returns the surfaced audit persistence error, if any (`D-P7-05`).
    pub fn audit_error(&self) -> Option<&str> {
        match self {
            Self::Succeeded { audit_error, .. } | Self::Failed { audit_error, .. } => {
                audit_error.as_deref()
            }
        }
    }

    /// Merges an earlier audit error (e.g., from `prepare_diagnosis_request_with_audit`)
    /// into this diagnosis result without masking either failure.
    pub fn merge_audit_error(&mut self, extra: Option<String>) {
        let Some(extra_msg) = extra else {
            return;
        };
        let slot = match self {
            Self::Succeeded { audit_error, .. } | Self::Failed { audit_error, .. } => audit_error,
        };
        *slot = merge_audit_errors(slot.take(), Some(extra_msg));
    }
}

/// Thread-safe Watchdog service held in Tauri `AppState`.
pub struct WatchdogService {
    pipeline: Mutex<WatchdogPipeline>,
    server_health: Mutex<WatchdogServerHealthEvidence>,
}

impl Default for WatchdogService {
    fn default() -> Self {
        Self::new()
    }
}

impl WatchdogService {
    pub fn new() -> Self {
        Self {
            pipeline: Mutex::new(WatchdogPipeline::default()),
            server_health: Mutex::new(WatchdogServerHealthEvidence::Unverified),
        }
    }

    /// Updates cached `WatchdogServerHealthEvidence` from an explicit connection check.
    pub fn record_server_health(&self, evidence: WatchdogServerHealthEvidence) {
        *self.server_health.lock() = evidence;
    }

    pub fn current_server_health(&self) -> WatchdogServerHealthEvidence {
        self.server_health.lock().clone()
    }

    pub fn metrics(&self) -> WatchdogSuppressionMetrics {
        self.pipeline.lock().metrics().clone()
    }

    /// Ingests a finalized `ExecutionRecord` when `enabled == true`.
    /// When `enabled == false`, immediately returns `Disabled` with zero pipeline mutation.
    pub fn ingest_execution_record(
        &self,
        enabled: bool,
        record: &ExecutionRecord,
        occurred_at_ms: i64,
        options: WatchdogDiagnosisRequestOptions,
    ) -> WatchdogIngestResponse {
        self.ingest_execution_record_with_audit(enabled, record, occurred_at_ms, options, None)
    }

    /// Ingests a finalized `ExecutionRecord` and persists eligible events (`diagnosis_requested`,
    /// `duplicates_suppressed`; never `RecordOnly`) into `watchdog_audit_log` (`D-P7-05`).
    pub fn ingest_execution_record_with_audit(
        &self,
        enabled: bool,
        record: &ExecutionRecord,
        occurred_at_ms: i64,
        options: WatchdogDiagnosisRequestOptions,
        history_store: Option<&HistoryStore>,
    ) -> WatchdogIngestResponse {
        if !enabled {
            return WatchdogIngestResponse::disabled();
        }
        let event = WatchdogCommandEvent::from_execution_record(record, occurred_at_ms);
        self.process_command_event(&event, options, history_store)
    }

    /// Ingests a `TerminalEvent` (`CommandEnd` / `ProcessExit`) when `enabled == true`.
    pub fn ingest_terminal_event(
        &self,
        enabled: bool,
        event: &TerminalEvent,
        options: WatchdogDiagnosisRequestOptions,
    ) -> WatchdogIngestResponse {
        self.ingest_terminal_event_with_audit(enabled, event, options, None)
    }

    /// Ingests a `TerminalEvent` and persists eligible events into `watchdog_audit_log` (`D-P7-05`).
    pub fn ingest_terminal_event_with_audit(
        &self,
        enabled: bool,
        event: &TerminalEvent,
        options: WatchdogDiagnosisRequestOptions,
        history_store: Option<&HistoryStore>,
    ) -> WatchdogIngestResponse {
        if !enabled {
            return WatchdogIngestResponse::disabled();
        }
        let Some(cmd_event) = WatchdogCommandEvent::from_terminal_event(event) else {
            return WatchdogIngestResponse::accepted_noop();
        };
        self.process_command_event(&cmd_event, options, history_store)
    }

    /// Ingests an executed `(CommandRequest, CommandResult)` from the unified Execution Engine
    /// and persists eligible events (`diagnosis_requested`, `duplicates_suppressed`; never
    /// `RecordOnly`) into `watchdog_audit_log` (Step 9.6 / `D-P7-05`).
    pub fn ingest_execution_engine_with_audit(
        &self,
        enabled: bool,
        request: &CommandRequest,
        result: &CommandResult,
        occurred_at_ms: i64,
        options: WatchdogDiagnosisRequestOptions,
        history_store: Option<&HistoryStore>,
    ) -> WatchdogIngestResponse {
        if !enabled {
            return WatchdogIngestResponse::disabled();
        }
        let event = WatchdogCommandEvent::from_execution_engine(request, result, occurred_at_ms);
        self.process_command_event(&event, options, history_store)
    }

    fn process_command_event(
        &self,
        event: &WatchdogCommandEvent,
        mut options: WatchdogDiagnosisRequestOptions,
        history_store: Option<&HistoryStore>,
    ) -> WatchdogIngestResponse {
        let server_health = self.resolve_effective_server_health(&options.server_health);
        options.server_health = server_health.clone();

        let ctx = WatchdogClassificationContext {
            exclusion_config: WatchdogExclusionConfigSlot::default(),
            server_health,
        };

        let outcome = self.pipeline.lock().process(event, &ctx);
        let should_notify =
            outcome.notification_decision == WatchdogNotificationDecision::InitialAlert;

        let diagnosis_request = if should_notify {
            build_diagnosis_request_from_outcome(
                &outcome,
                WatchdogDiagnosisTrigger::FatalPattern,
                &options,
            )
            .ok()
        } else {
            None
        };

        // D-P7-05: RecordOnly events are intentionally omitted from watchdog_audit_log.
        let audit_error = if outcome.classification.tier == WatchdogClassificationTier::RecordOnly {
            None
        } else if let Some(req) = diagnosis_request.as_ref() {
            record_diagnosis_requested_audit(
                history_store,
                req,
                event.exit_code,
                event.occurred_at_ms,
            )
        } else if outcome.is_duplicate_suppressed {
            record_duplicate_suppressed_audit(history_store, &outcome, event)
        } else {
            None
        };

        WatchdogIngestResponse {
            status: WatchdogIngressStatus::Accepted,
            should_notify,
            outcome: Some(outcome),
            diagnosis_request,
            audit_error,
        }
    }

    /// Prepares a `WatchdogDiagnosisRequest` for either an existing `cluster_id` or a
    /// supplied `ExecutionRecord` (supporting explicit user diagnosis on failed records).
    pub fn prepare_diagnosis_request(
        &self,
        enabled: bool,
        cluster_id: Option<&str>,
        record: Option<&ExecutionRecord>,
        occurred_at_ms: i64,
        trigger: WatchdogDiagnosisTrigger,
        options: WatchdogDiagnosisRequestOptions,
    ) -> Result<WatchdogDiagnosisRequest, WatchdogDiagnosisFailure> {
        self.prepare_diagnosis_request_with_audit(
            enabled,
            cluster_id,
            record,
            occurred_at_ms,
            trigger,
            options,
            None,
        )
        .map(|(req, _)| req)
    }

    /// Prepares a `WatchdogDiagnosisRequest` and appends `diagnosis_requested` into
    /// `watchdog_audit_log` without failing request preparation on audit DB errors (`D-P7-05`).
    #[allow(clippy::too_many_arguments)]
    pub fn prepare_diagnosis_request_with_audit(
        &self,
        enabled: bool,
        cluster_id: Option<&str>,
        record: Option<&ExecutionRecord>,
        occurred_at_ms: i64,
        trigger: WatchdogDiagnosisTrigger,
        mut options: WatchdogDiagnosisRequestOptions,
        history_store: Option<&HistoryStore>,
    ) -> Result<(WatchdogDiagnosisRequest, Option<String>), WatchdogDiagnosisFailure> {
        let server_health = self.resolve_effective_server_health(&options.server_health);
        options.server_health = server_health.clone();
        let permitted = server_health.permits_server_stopped_claim();

        if !enabled {
            return Err(WatchdogDiagnosisFailure {
                request_id: String::new(),
                cluster_id: cluster_id.unwrap_or_default().to_string(),
                kind: WatchdogDiagnosisFailureKind::InvalidRequest,
                message: "Watchdog is disabled in terminal settings".to_string(),
                ai_error: None,
                claims_server_stopped: false,
                server_stopped_claim_permitted: permitted,
            });
        }

        if let Some(cid) = cluster_id {
            let found = {
                let guard = self.pipeline.lock();
                guard
                    .clusters()
                    .iter()
                    .find(|c| c.cluster_id == cid)
                    .cloned()
            };
            if let Some(cluster) = found {
                let req = build_diagnosis_request(&cluster, trigger, &options)
                    .map_err(|err| request_error_to_failure(cid, err, permitted))?;
                let audit_err = record_diagnosis_requested_audit(
                    history_store,
                    &req,
                    record.and_then(|r| r.exit_code),
                    occurred_at_ms,
                );
                return Ok((req, audit_err));
            }
        }

        if let Some(rec) = record {
            let event = WatchdogCommandEvent::from_execution_record(rec, occurred_at_ms);
            let ctx = WatchdogClassificationContext {
                exclusion_config: WatchdogExclusionConfigSlot::default(),
                server_health,
            };
            let outcome = self.pipeline.lock().process(&event, &ctx);
            let cid = outcome
                .correlation_cluster
                .as_ref()
                .map(|c| c.cluster_id.clone())
                .unwrap_or_default();
            let req = build_diagnosis_request_from_outcome(&outcome, trigger, &options)
                .map_err(|err| request_error_to_failure(&cid, err, permitted))?;
            let audit_err = record_diagnosis_requested_audit(
                history_store,
                &req,
                event.exit_code,
                occurred_at_ms,
            );
            return Ok((req, audit_err));
        }

        Err(WatchdogDiagnosisFailure {
            request_id: String::new(),
            cluster_id: cluster_id.unwrap_or_default().to_string(),
            kind: WatchdogDiagnosisFailureKind::InvalidRequest,
            message: "No Watchdog correlation cluster or execution record provided for diagnosis"
                .to_string(),
            ai_error: None,
            claims_server_stopped: false,
            server_stopped_claim_permitted: permitted,
        })
    }

    /// Runs AI diagnosis end-to-end against `backend` and returns `WatchdogDiagnosisResult`
    /// without converting failures into unverified server-stopped assertions.
    pub async fn execute_diagnosis(
        &self,
        backend: &dyn AiBackend,
        registry: &CapabilityRegistry,
        model: &str,
        request: &WatchdogDiagnosisRequest,
    ) -> WatchdogDiagnosisResult {
        self.execute_diagnosis_with_audit(backend, registry, model, request, None, 0)
            .await
    }

    /// Runs AI diagnosis end-to-end and appends `diagnosis_completed` or `diagnosis_failed`
    /// into `watchdog_audit_log`. Audit write failures are surfaced via `audit_error` and
    /// stderr logging without aborting or masking the diagnosis result (`D-P7-05`).
    pub async fn execute_diagnosis_with_audit(
        &self,
        backend: &dyn AiBackend,
        registry: &CapabilityRegistry,
        model: &str,
        request: &WatchdogDiagnosisRequest,
        history_store: Option<&HistoryStore>,
        now_ms: i64,
    ) -> WatchdogDiagnosisResult {
        match run_watchdog_diagnosis(backend, registry, model, request).await {
            Ok(report) => {
                let audit_error =
                    record_diagnosis_completed_audit(history_store, request, &report, now_ms);
                WatchdogDiagnosisResult::Succeeded {
                    report: Box::new(report),
                    audit_error,
                }
            }
            Err(failure) => {
                let audit_error = record_watchdog_diagnosis_failure_audit(
                    history_store,
                    request,
                    &failure,
                    now_ms,
                );
                WatchdogDiagnosisResult::Failed {
                    failure,
                    audit_error,
                }
            }
        }
    }

    fn resolve_effective_server_health(
        &self,
        explicit: &WatchdogServerHealthEvidence,
    ) -> WatchdogServerHealthEvidence {
        match explicit {
            WatchdogServerHealthEvidence::Unverified => self.current_server_health(),
            verified @ WatchdogServerHealthEvidence::VerifiedByConnectionCheck { .. } => {
                verified.clone()
            }
        }
    }
}

impl ExecutionEventSink for WatchdogService {
    fn on_command_executed(
        &self,
        request: &CommandRequest,
        result: &CommandResult,
        occurred_at_ms: i64,
    ) -> Result<(), String> {
        let options = WatchdogDiagnosisRequestOptions {
            server_health: WatchdogServerHealthEvidence::Unverified,
            history_context: None,
            cwd: Some(request.cwd.clone()).filter(|c| !c.is_empty()),
            shell: None,
            user_note: None,
        };
        let resp = self.ingest_execution_engine_with_audit(
            true,
            request,
            result,
            occurred_at_ms,
            options,
            None,
        );
        if let Some(err) = resp.audit_error {
            return Err(err);
        }
        Ok(())
    }
}

/// Passive `ExecutionEventSink` adapter wiring the shared `ProcessSupervisor` to
/// `WatchdogService` with live `watchdog_enabled` gating and `watchdog_audit_log`
/// persistence (Step 9.6 / `D-C4` / `D-P7-05`).
pub struct WatchdogExecutionEventSink {
    watchdog_service: Arc<WatchdogService>,
    history_store: Arc<HistoryStore>,
    enabled_fn: Arc<dyn Fn() -> bool + Send + Sync>,
}

impl WatchdogExecutionEventSink {
    pub fn new(
        watchdog_service: Arc<WatchdogService>,
        history_store: Arc<HistoryStore>,
        enabled_fn: Arc<dyn Fn() -> bool + Send + Sync>,
    ) -> Self {
        Self {
            watchdog_service,
            history_store,
            enabled_fn,
        }
    }
}

impl ExecutionEventSink for WatchdogExecutionEventSink {
    fn on_command_executed(
        &self,
        request: &CommandRequest,
        result: &CommandResult,
        occurred_at_ms: i64,
    ) -> Result<(), String> {
        if !(self.enabled_fn)() {
            return Ok(());
        }
        let history_context = self
            .history_store
            .query_ai_context(&request.session_id, request.pane_id.as_deref())
            .ok();
        let options = WatchdogDiagnosisRequestOptions {
            server_health: WatchdogServerHealthEvidence::Unverified,
            history_context,
            cwd: Some(request.cwd.clone()).filter(|c| !c.is_empty()),
            shell: None,
            user_note: None,
        };
        let resp = self.watchdog_service.ingest_execution_engine_with_audit(
            true,
            request,
            result,
            occurred_at_ms,
            options,
            Some(&self.history_store),
        );
        if let Some(err) = resp.audit_error {
            return Err(err);
        }
        Ok(())
    }
}

fn tier_as_db_str(tier: WatchdogClassificationTier) -> &'static str {
    match tier {
        WatchdogClassificationTier::RecordOnly => "record_only",
        WatchdogClassificationTier::ExplicitDiagnosis => "explicit_diagnosis",
        WatchdogClassificationTier::FatalPattern => "fatal_pattern",
    }
}

fn trigger_as_db_str(trigger: WatchdogDiagnosisTrigger) -> &'static str {
    match trigger {
        WatchdogDiagnosisTrigger::FatalPattern => "fatal_pattern",
        WatchdogDiagnosisTrigger::ExplicitUserRequest => "explicit_user_request",
    }
}

fn merge_audit_errors(first: Option<String>, second: Option<String>) -> Option<String> {
    match (first, second) {
        (None, None) => None,
        (Some(a), None) => Some(a),
        (None, Some(b)) => Some(b),
        (Some(a), Some(b)) => Some(format!("{a}; {b}")),
    }
}

fn record_audit_best_effort(
    history_store: Option<&HistoryStore>,
    entry: WatchdogAuditEntry,
) -> Option<String> {
    let store = history_store?;
    match store.insert_watchdog_audit_entry(&entry) {
        Ok(()) => None,
        Err(err) => {
            eprintln!(
                "[watchdog-audit] failed to persist {} for session {}: {}",
                entry.event_kind, entry.session_id, err
            );
            Some(err)
        }
    }
}

fn record_diagnosis_requested_audit(
    history_store: Option<&HistoryStore>,
    req: &WatchdogDiagnosisRequest,
    exit_code: Option<i32>,
    created_at_ms: i64,
) -> Option<String> {
    let command_masked = req
        .distinct_commands_masked
        .first()
        .cloned()
        .unwrap_or_default();
    let detail = format!(
        "trigger={:?}, total_events={}, suppressed={}, patterns={:?}",
        req.trigger, req.total_event_count, req.suppressed_event_count, req.fatal_patterns
    );
    record_audit_best_effort(
        history_store,
        WatchdogAuditEntry {
            id: format!("wd_aud_req_{}", uuid::Uuid::new_v4().simple()),
            session_id: req.session_id.clone(),
            event_kind: "diagnosis_requested".to_string(),
            classification: tier_as_db_str(req.highest_tier).to_string(),
            trigger: Some(trigger_as_db_str(req.trigger).to_string()),
            request_id: Some(req.request_id.clone()),
            cluster_id: Some(req.cluster_id.clone()),
            command_masked,
            exit_code,
            suppressed_count: u64::try_from(req.suppressed_event_count).unwrap_or(0),
            first_seen_at: Some(req.first_seen_at_ms),
            last_seen_at: Some(req.last_seen_at_ms),
            detail,
            created_at: created_at_ms,
        },
    )
}

fn record_duplicate_suppressed_audit(
    history_store: Option<&HistoryStore>,
    outcome: &WatchdogPipelineOutcome,
    event: &WatchdogCommandEvent,
) -> Option<String> {
    let group = &outcome.dedup_group;
    let command_masked = event
        .command_masked
        .clone()
        .or_else(|| group.key.command_normalized.clone())
        .unwrap_or_default();
    let detail = format!(
        "group_id={}, total_count={}, suppressed_count={}, first_seen_at_ms={}, last_seen_at_ms={}",
        group.group_id,
        group.total_count,
        group.suppressed_count,
        group.first_seen_at_ms,
        group.last_seen_at_ms
    );
    record_audit_best_effort(
        history_store,
        WatchdogAuditEntry {
            id: format!("wd_aud_sup_{}", uuid::Uuid::new_v4().simple()),
            session_id: outcome.session_id.clone(),
            event_kind: "duplicates_suppressed".to_string(),
            classification: tier_as_db_str(outcome.classification.tier).to_string(),
            trigger: None,
            request_id: None,
            cluster_id: outcome
                .correlation_cluster
                .as_ref()
                .map(|c| c.cluster_id.clone()),
            command_masked,
            exit_code: event.exit_code,
            suppressed_count: u64::try_from(group.suppressed_count).unwrap_or(0),
            first_seen_at: Some(group.first_seen_at_ms),
            last_seen_at: Some(group.last_seen_at_ms),
            detail,
            created_at: event.occurred_at_ms,
        },
    )
}

fn record_diagnosis_completed_audit(
    history_store: Option<&HistoryStore>,
    request: &WatchdogDiagnosisRequest,
    report: &WatchdogDiagnosisReport,
    created_at_ms: i64,
) -> Option<String> {
    let command_masked = request
        .distinct_commands_masked
        .first()
        .cloned()
        .unwrap_or_default();
    let detail = format!(
        "model={}, truncated={}, claims_server_stopped={}, probable_cause={}",
        report.model_used,
        report.any_truncated,
        report.claims_server_stopped,
        report.probable_cause
    );
    record_audit_best_effort(
        history_store,
        WatchdogAuditEntry {
            id: format!("wd_aud_ok_{}", uuid::Uuid::new_v4().simple()),
            session_id: request.session_id.clone(),
            event_kind: "diagnosis_completed".to_string(),
            classification: tier_as_db_str(request.highest_tier).to_string(),
            trigger: Some(trigger_as_db_str(request.trigger).to_string()),
            request_id: Some(report.request_id.clone()),
            cluster_id: Some(report.cluster_id.clone()),
            command_masked,
            exit_code: None,
            suppressed_count: u64::try_from(request.suppressed_event_count).unwrap_or(0),
            first_seen_at: Some(request.first_seen_at_ms),
            last_seen_at: Some(request.last_seen_at_ms),
            detail,
            created_at: created_at_ms,
        },
    )
}

/// Appends a `diagnosis_failed` row into `watchdog_audit_log` without hiding the failure (`D-P7-05`).
pub fn record_watchdog_diagnosis_failure_audit(
    history_store: Option<&HistoryStore>,
    request: &WatchdogDiagnosisRequest,
    failure: &WatchdogDiagnosisFailure,
    created_at_ms: i64,
) -> Option<String> {
    let command_masked = request
        .distinct_commands_masked
        .first()
        .cloned()
        .unwrap_or_default();
    let detail = format!("kind={:?}, message={}", failure.kind, failure.message);
    record_audit_best_effort(
        history_store,
        WatchdogAuditEntry {
            id: format!("wd_aud_fail_{}", uuid::Uuid::new_v4().simple()),
            session_id: request.session_id.clone(),
            event_kind: "diagnosis_failed".to_string(),
            classification: tier_as_db_str(request.highest_tier).to_string(),
            trigger: Some(trigger_as_db_str(request.trigger).to_string()),
            request_id: Some(failure.request_id.clone()),
            cluster_id: Some(failure.cluster_id.clone()),
            command_masked,
            exit_code: None,
            suppressed_count: u64::try_from(request.suppressed_event_count).unwrap_or(0),
            first_seen_at: Some(request.first_seen_at_ms),
            last_seen_at: Some(request.last_seen_at_ms),
            detail,
            created_at: created_at_ms,
        },
    )
}

fn request_error_to_failure(
    cluster_id: &str,
    err: WatchdogDiagnosisRequestError,
    server_stopped_claim_permitted: bool,
) -> WatchdogDiagnosisFailure {
    let message = match &err {
        WatchdogDiagnosisRequestError::RecordOnlyRejected { cluster_id } => format!(
            "Cluster {cluster_id} is classified as RecordOnly and is not eligible for AI diagnosis"
        ),
        WatchdogDiagnosisRequestError::TriggerTierMismatch {
            cluster_id,
            trigger,
            highest_tier,
        } => format!(
            "Cluster {cluster_id} tier ({highest_tier:?}) is not eligible for trigger {trigger:?}"
        ),
        WatchdogDiagnosisRequestError::DuplicateSuppressed { event_id, group_id } => format!(
            "Event {event_id} was deduplicated into group {group_id}; automatic diagnosis skipped"
        ),
        WatchdogDiagnosisRequestError::MissingCorrelationCluster { event_id } => {
            format!("Event {event_id} did not produce a diagnosis-eligible correlation cluster")
        }
    };

    WatchdogDiagnosisFailure {
        request_id: String::new(),
        cluster_id: cluster_id.to_string(),
        kind: WatchdogDiagnosisFailureKind::InvalidRequest,
        message,
        ai_error: None,
        claims_server_stopped: false,
        server_stopped_claim_permitted,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::execution_types::{CommandOrigin, ExecutionSource, FinalizeExecution, TrustLevel};

    fn finalized_record(
        id: &str,
        command: &str,
        exit_code: Option<i32>,
        output: &str,
        finished_at: i64,
    ) -> ExecutionRecord {
        let mut record = ExecutionRecord::new_pending(
            id.to_string(),
            "pane-rt".to_string(),
            "term-rt".to_string(),
            "sess-rt".to_string(),
            ExecutionSource::User,
            CommandOrigin::Osc633,
            "/tmp".to_string(),
        );
        record.started_at = Some(finished_at - 10);
        record.osc133 = true;
        record.trust = TrustLevel::Confirmed;
        record.command = Some(command.to_string());
        record.masked_command = Some(command.to_string());
        record.finalize(FinalizeExecution {
            exit_code,
            finished_at,
            masked_output: output.to_string(),
            truncated: false,
            interrupted: exit_code == Some(130),
            inconsistent: false,
            inconsistency_reason: None,
        });
        record
    }

    #[test]
    fn test_disabled_watchdog_stops_detection_and_recording() {
        let service = WatchdogService::new();
        let crash = finalized_record(
            "rec_crash",
            "./app",
            Some(139),
            "Segmentation fault (core dumped)",
            1_765_900_000_000,
        );

        let res = service.ingest_execution_record(
            false,
            &crash,
            1_765_900_000_000,
            WatchdogDiagnosisRequestOptions::default(),
        );
        assert_eq!(res.status, WatchdogIngressStatus::Disabled);
        assert!(!res.should_notify);
        assert!(res.outcome.is_none());
        assert!(res.diagnosis_request.is_none());
        assert_eq!(service.metrics().total_events, 0);

        let explicit_err = service
            .prepare_diagnosis_request(
                false,
                None,
                Some(&crash),
                1_765_900_000_000,
                WatchdogDiagnosisTrigger::ExplicitUserRequest,
                WatchdogDiagnosisRequestOptions::default(),
            )
            .unwrap_err();
        assert_eq!(
            explicit_err.kind,
            WatchdogDiagnosisFailureKind::InvalidRequest
        );
        assert!(!explicit_err.claims_server_stopped);
    }

    #[test]
    fn test_normal_zero_with_error_strings_and_explicit_diagnosis_do_not_notify_while_fatal_first_does(
    ) {
        let service = WatchdogService::new();
        let t0 = 1_765_900_000_000;

        // 1. CompletedZero containing error:/fatal: -> never notifies
        let zero = finalized_record(
            "rec_zero",
            "echo 'error: fatal: panic:'",
            Some(0),
            "error: fatal: panic:",
            t0,
        );
        let r_zero = service.ingest_execution_record(
            true,
            &zero,
            t0,
            WatchdogDiagnosisRequestOptions::default(),
        );
        assert_eq!(r_zero.status, WatchdogIngressStatus::Accepted);
        assert!(!r_zero.should_notify);
        assert!(r_zero.diagnosis_request.is_none());

        // 2. ExplicitDiagnosis (127) -> does NOT auto-notify, but explicit request works
        let not_found = finalized_record(
            "rec_127",
            "cargoo build",
            Some(127),
            "bash: cargoo: command not found",
            t0 + 1_000,
        );
        let r_127 = service.ingest_execution_record(
            true,
            &not_found,
            t0 + 1_000,
            WatchdogDiagnosisRequestOptions::default(),
        );
        assert!(!r_127.should_notify);
        assert!(r_127.diagnosis_request.is_none());
        let cid_127 = r_127
            .outcome
            .as_ref()
            .and_then(|o| o.correlation_cluster.as_ref())
            .map(|c| c.cluster_id.clone())
            .unwrap();
        let explicit_req = service
            .prepare_diagnosis_request(
                true,
                Some(&cid_127),
                None,
                t0 + 1_000,
                WatchdogDiagnosisTrigger::ExplicitUserRequest,
                WatchdogDiagnosisRequestOptions::default(),
            )
            .expect("ExplicitUserRequest succeeds for ExplicitDiagnosis cluster");
        assert!(!explicit_req.execution_authorized);

        // 3. FatalPattern 1st occurrence -> notifies & prepares FatalPattern request
        let fatal1 = finalized_record(
            "rec_fat1",
            "./worker",
            Some(139),
            "Segmentation fault (core dumped)",
            t0 + 2_000,
        );
        let r_fat1 = service.ingest_execution_record(
            true,
            &fatal1,
            t0 + 2_000,
            WatchdogDiagnosisRequestOptions::default(),
        );
        assert!(r_fat1.should_notify);
        assert!(r_fat1.diagnosis_request.is_some());

        // 4. FatalPattern 2nd occurrence within 10m -> suppressed, should_notify=false
        let fatal2 = finalized_record(
            "rec_fat2",
            "./worker",
            Some(139),
            "Segmentation fault (core dumped)",
            t0 + 5_000,
        );
        let r_fat2 = service.ingest_execution_record(
            true,
            &fatal2,
            t0 + 5_000,
            WatchdogDiagnosisRequestOptions::default(),
        );
        assert!(!r_fat2.should_notify);
        assert!(r_fat2.diagnosis_request.is_none());
    }

    struct MockDiagnosisBackend {
        endpoint: crate::ai_backend::LocalAiEndpoint,
        caps: crate::ai_backend::BackendCapabilities,
        response: Result<String, crate::ai_backend::AiBackendError>,
    }

    impl MockDiagnosisBackend {
        fn new(response: Result<String, crate::ai_backend::AiBackendError>) -> Self {
            Self {
                endpoint: crate::ai_backend::LocalAiEndpoint::default_ollama(),
                caps: crate::ai_backend::BackendCapabilities {
                    chat_completion: crate::ai_backend::CapabilitySupport::Supported,
                    streaming: crate::ai_backend::CapabilitySupport::Unsupported,
                    model_listing: crate::ai_backend::CapabilitySupport::Supported,
                    tool_calling: crate::ai_backend::CapabilitySupport::Unsupported,
                    structured_output: crate::ai_backend::CapabilitySupport::Supported,
                    model_context_info: crate::ai_backend::CapabilitySupport::Supported,
                    api_authentication: crate::ai_backend::CapabilitySupport::Unsupported,
                    connection_status: crate::ai_backend::CapabilitySupport::Supported,
                },
                response,
            }
        }
    }

    impl crate::ai_backend::AiBackend for MockDiagnosisBackend {
        fn kind(&self) -> crate::ai_backend::BackendKind {
            crate::ai_backend::BackendKind::Ollama
        }

        fn endpoint(&self) -> &crate::ai_backend::LocalAiEndpoint {
            &self.endpoint
        }

        fn auth_status(&self) -> crate::ai_backend::AuthStatus {
            crate::ai_backend::ApiAuth::None.to_status()
        }

        fn capabilities(&self, _model: Option<&str>) -> crate::ai_backend::BackendCapabilities {
            self.caps.clone()
        }

        fn check_connection(
            &self,
        ) -> futures_util::future::BoxFuture<
            '_,
            crate::ai_backend::AiResult<crate::ai_backend::ConnectionStatus>,
        > {
            Box::pin(async { unreachable!("unused in runtime audit test") })
        }

        fn list_models(
            &self,
        ) -> futures_util::future::BoxFuture<
            '_,
            crate::ai_backend::AiResult<Vec<crate::ai_backend::ModelInfo>>,
        > {
            Box::pin(async { Ok(Vec::new()) })
        }

        fn model_context_info<'a>(
            &'a self,
            model: &'a str,
        ) -> futures_util::future::BoxFuture<
            'a,
            crate::ai_backend::AiResult<crate::ai_backend::ModelContextInfo>,
        > {
            let model_owned = model.to_string();
            Box::pin(async move {
                Ok(crate::ai_backend::ModelContextInfo {
                    model: model_owned,
                    context_length: Some(8192),
                    max_output_tokens: Some(1024),
                    source: crate::ai_backend::ContextInfoSource::BackendApi,
                })
            })
        }

        fn chat_completion(
            &self,
            request: crate::ai_backend::ChatCompletionRequest,
        ) -> futures_util::future::BoxFuture<
            '_,
            crate::ai_backend::AiResult<crate::ai_backend::ChatCompletionResponse>,
        > {
            let res = self.response.clone();
            Box::pin(async move {
                let text = res?;
                Ok(crate::ai_backend::ChatCompletionResponse {
                    id: Some("mock-wd-resp".to_string()),
                    model: request.model,
                    message: crate::ai_backend::ChatMessage::assistant(text),
                    reasoning_content: None,
                    finish_reason: crate::ai_backend::FinishReason::Stop,
                    usage: None,
                })
            })
        }

        fn stream_chat(
            &self,
            _request: crate::ai_backend::ChatCompletionRequest,
        ) -> futures_util::future::BoxFuture<
            '_,
            crate::ai_backend::AiResult<crate::ai_backend::ChatStream>,
        > {
            Box::pin(async {
                Err(crate::ai_backend::AiBackendError::unsupported(
                    crate::ai_backend::BackendKind::Ollama,
                    crate::ai_backend::BackendFeature::Streaming,
                    "not needed in D-P7-05 test",
                ))
            })
        }
    }

    #[tokio::test]
    async fn test_dp7_05_runtime_audit_lifecycle_suppression_record_only_and_failure_surfacing() {
        let store = HistoryStore::open_in_memory().unwrap();
        let service = WatchdogService::new();
        let registry = CapabilityRegistry::new();
        let t0 = 1_766_000_000_000;

        // 1. Disabled Watchdog writes zero audit rows
        let crash = finalized_record(
            "rec_aud_off",
            "./worker",
            Some(139),
            "Segmentation fault (core dumped)",
            t0,
        );
        let disabled = service.ingest_execution_record_with_audit(
            false,
            &crash,
            t0,
            WatchdogDiagnosisRequestOptions::default(),
            Some(&store),
        );
        assert_eq!(disabled.status, WatchdogIngressStatus::Disabled);
        assert!(disabled.audit_error.is_none());
        assert!(store
            .query_watchdog_audit_entries(None, None)
            .unwrap()
            .is_empty());

        // 2. RecordOnly event writes zero audit rows (D-P7-05 decision #2)
        let normal_fail = finalized_record("rec_aud_ro", "grep foo bar", Some(1), "", t0 + 100);
        let ro_res = service.ingest_execution_record_with_audit(
            true,
            &normal_fail,
            t0 + 100,
            WatchdogDiagnosisRequestOptions::default(),
            Some(&store),
        );
        assert_eq!(ro_res.status, WatchdogIngressStatus::Accepted);
        assert!(ro_res.audit_error.is_none());
        assert!(store
            .query_watchdog_audit_entries(None, None)
            .unwrap()
            .is_empty());

        // 3. FatalPattern 1st -> diagnosis_requested; 2nd -> duplicates_suppressed with count & range
        let crash_on = finalized_record(
            "rec_aud_on",
            "./worker",
            Some(139),
            "Segmentation fault (core dumped)",
            t0 + 1_000,
        );
        let r1 = service.ingest_execution_record_with_audit(
            true,
            &crash_on,
            t0 + 1_000,
            WatchdogDiagnosisRequestOptions::default(),
            Some(&store),
        );
        assert!(r1.should_notify);
        assert!(r1.audit_error.is_none());
        let req = r1.diagnosis_request.unwrap();

        let crash_dup = finalized_record(
            "rec_aud_dup",
            "./worker",
            Some(139),
            "Segmentation fault (core dumped)",
            t0 + 4_000,
        );
        let r2 = service.ingest_execution_record_with_audit(
            true,
            &crash_dup,
            t0 + 4_000,
            WatchdogDiagnosisRequestOptions::default(),
            Some(&store),
        );
        assert!(!r2.should_notify);
        assert!(r2.audit_error.is_none());

        // 4. Mock diagnosis success -> diagnosis_completed paired with requested
        let ok_json = serde_json::json!({
            "probable_cause": "Null pointer dereference caused SIGSEGV",
            "evidence_facts": ["exit_code=139"],
            "suggested_actions": [{
                "title": "Inspect backtrace",
                "command": "bt",
                "rationale": "Identify crashing frame",
                "requires_user_execution": true
            }],
            "uncertainties": [],
            "confidence_sufficient": true,
            "claims_server_stopped": false
        })
        .to_string();
        let ok_backend = MockDiagnosisBackend::new(Ok(ok_json));
        let ok_res = service
            .execute_diagnosis_with_audit(
                &ok_backend,
                &registry,
                "qwen2.5-coder:7b",
                &req,
                Some(&store),
                t0 + 5_000,
            )
            .await;
        assert!(matches!(
            ok_res,
            WatchdogDiagnosisResult::Succeeded {
                audit_error: None,
                ..
            }
        ));

        let rows = store
            .query_watchdog_audit_entries(Some("sess-rt"), None)
            .unwrap();
        assert_eq!(rows.len(), 3);
        assert_eq!(rows[0].event_kind, "diagnosis_requested");
        assert_eq!(rows[0].trigger.as_deref(), Some("fatal_pattern"));
        assert_eq!(rows[0].exit_code, Some(139));
        assert_eq!(rows[1].event_kind, "duplicates_suppressed");
        assert_eq!(rows[1].suppressed_count, 1);
        assert_eq!(rows[1].first_seen_at, Some(t0 + 1_000));
        assert_eq!(rows[1].last_seen_at, Some(t0 + 4_000));
        assert_eq!(rows[2].event_kind, "diagnosis_completed");
        assert_eq!(rows[2].request_id.as_deref(), Some(req.request_id.as_str()));

        // 5. Mock diagnosis failure -> diagnosis_failed recorded
        let fail_backend =
            MockDiagnosisBackend::new(Err(crate::ai_backend::AiBackendError::ConnectionFailed {
                reason: "connection refused".to_string(),
            }));
        let fail_res = service
            .execute_diagnosis_with_audit(
                &fail_backend,
                &registry,
                "qwen2.5-coder:7b",
                &req,
                Some(&store),
                t0 + 6_000,
            )
            .await;
        assert!(matches!(
            fail_res,
            WatchdogDiagnosisResult::Failed {
                audit_error: None,
                ..
            }
        ));
        let rows_after_fail = store
            .query_watchdog_audit_entries(Some("sess-rt"), None)
            .unwrap();
        assert_eq!(rows_after_fail.len(), 4);
        assert_eq!(rows_after_fail[3].event_kind, "diagnosis_failed");
        assert!(rows_after_fail[3].detail.contains("connection refused"));

        // 6. Audit write failure must NOT stop diagnosis and must surface in audit_error (decision #3)
        store.debug_set_fail_watchdog_audit_inserts(true);
        let ok_res_audit_err = service
            .execute_diagnosis_with_audit(
                &ok_backend,
                &registry,
                "qwen2.5-coder:7b",
                &req,
                Some(&store),
                t0 + 7_000,
            )
            .await;
        match ok_res_audit_err {
            WatchdogDiagnosisResult::Succeeded { audit_error, .. } => {
                assert!(
                    audit_error.is_some(),
                    "expected audit_error to be surfaced on DB write failure"
                );
            }
            other => panic!(
                "diagnosis should still succeed when audit DB fails: {:?}",
                other
            ),
        }
        store.debug_set_fail_watchdog_audit_inserts(false);
    }

    #[test]
    fn test_step9_6_engine_fatal_139_matches_user_path_and_respects_disabled() {
        use crate::execution_types::{
            CommandRequest, CommandResult, CommandState, ExecutionSource,
        };

        let store = HistoryStore::open_in_memory().unwrap();
        let service = WatchdogService::new();
        let t0 = 1_766_200_000_000;

        let req = CommandRequest {
            request_id: "run-96:1:safe".to_string(),
            source: ExecutionSource::Agent,
            session_id: "sess-eng-139".to_string(),
            pane_id: None,
            run_id: Some("run-96".to_string()),
            step_index: Some(1),
            raw_command: "/bin/sh -c 'exit 139'".to_string(),
            cwd: "/tmp".to_string(),
            approval_ticket_id: None,
            policy_decision: None,
            approval_request_id: None,
            pipeline_segments: None,
        };
        let res = CommandResult {
            request_id: req.request_id.clone(),
            status: CommandState::Failed,
            exit_code: Some(139),
            trust: TrustLevel::Confirmed,
            provenance: crate::execution_types::MeasurementProvenance::Osc,
            output_masked: String::new(),
            output_truncated: false,
            duration_ms: Some(15),
            started_at_ms: Some(t0 - 15),
            finished_at_ms: Some(t0),
            termination_reason: Some(crate::execution_types::TerminationReason::NonZeroExit),
        };

        // Disabled -> no recording, no audit row.
        let disabled = service.ingest_execution_engine_with_audit(
            false,
            &req,
            &res,
            t0,
            WatchdogDiagnosisRequestOptions::default(),
            Some(&store),
        );
        assert_eq!(disabled.status, WatchdogIngressStatus::Disabled);
        assert_eq!(service.metrics().total_events, 0);

        // Enabled -> FatalPattern + InitialAlert + diagnosis_requested audit row.
        let eng_resp = service.ingest_execution_engine_with_audit(
            true,
            &req,
            &res,
            t0,
            WatchdogDiagnosisRequestOptions::default(),
            Some(&store),
        );
        assert_eq!(eng_resp.status, WatchdogIngressStatus::Accepted);
        assert!(eng_resp.should_notify);
        let outcome = eng_resp.outcome.unwrap();
        assert_eq!(
            outcome.classification.tier,
            WatchdogClassificationTier::FatalPattern
        );
        assert_eq!(
            outcome.notification_decision,
            WatchdogNotificationDecision::InitialAlert
        );
        let cluster = outcome.correlation_cluster.unwrap();
        assert_eq!(cluster.run_id.as_deref(), Some("run-96"));
        assert_eq!(cluster.primary_pane_id, "");

        let rows = store
            .query_watchdog_audit_entries(Some("sess-eng-139"), None)
            .unwrap();
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].event_kind, "diagnosis_requested");
        assert_eq!(rows[0].exit_code, Some(139));
        assert_eq!(rows[0].classification, "fatal_pattern");
    }
}
