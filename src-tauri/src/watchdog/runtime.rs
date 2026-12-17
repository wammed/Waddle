//! Phase 5 Step 5.5: Stateful Watchdog runtime service bridging PTY lifecycle events,
//! ON/OFF configuration gating, Step 5.2-5.4 pipelines, and Tauri IPC boundaries.
//!
//! Design invariants (`D-C4`):
//! - Strictly passive/observational: never executes commands or modifies files.
//! - When `enabled == false` (`TerminalConfig::watchdog_enabled == false`), detection,
//!   pipeline recording, banner notification (`should_notify == false`), and diagnosis
//!   execution are completely stopped.

use crate::ai_backend::{AiBackend, CapabilityRegistry};
use crate::execution_types::{ExecutionRecord, TerminalEvent};
use crate::watchdog::classifier::WatchdogClassificationContext;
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

/// Response returned when a command/terminal event is evaluated by Watchdog.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WatchdogIngestResponse {
    pub status: WatchdogIngressStatus,
    pub should_notify: bool,
    pub outcome: Option<WatchdogPipelineOutcome>,
    pub diagnosis_request: Option<WatchdogDiagnosisRequest>,
}

impl WatchdogIngestResponse {
    pub fn disabled() -> Self {
        Self {
            status: WatchdogIngressStatus::Disabled,
            should_notify: false,
            outcome: None,
            diagnosis_request: None,
        }
    }

    pub fn accepted_noop() -> Self {
        Self {
            status: WatchdogIngressStatus::Accepted,
            should_notify: false,
            outcome: None,
            diagnosis_request: None,
        }
    }
}

/// Structured diagnosis execution response returned over Tauri IPC.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "status", rename_all = "snake_case")]
pub enum WatchdogDiagnosisResult {
    Succeeded {
        report: Box<WatchdogDiagnosisReport>,
    },
    Failed {
        failure: WatchdogDiagnosisFailure,
    },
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
        if !enabled {
            return WatchdogIngestResponse::disabled();
        }
        let event = WatchdogCommandEvent::from_execution_record(record, occurred_at_ms);
        self.process_command_event(&event, options)
    }

    /// Ingests a `TerminalEvent` (`CommandEnd` / `ProcessExit`) when `enabled == true`.
    pub fn ingest_terminal_event(
        &self,
        enabled: bool,
        event: &TerminalEvent,
        options: WatchdogDiagnosisRequestOptions,
    ) -> WatchdogIngestResponse {
        if !enabled {
            return WatchdogIngestResponse::disabled();
        }
        let Some(cmd_event) = WatchdogCommandEvent::from_terminal_event(event) else {
            return WatchdogIngestResponse::accepted_noop();
        };
        self.process_command_event(&cmd_event, options)
    }

    fn process_command_event(
        &self,
        event: &WatchdogCommandEvent,
        mut options: WatchdogDiagnosisRequestOptions,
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

        WatchdogIngestResponse {
            status: WatchdogIngressStatus::Accepted,
            should_notify,
            outcome: Some(outcome),
            diagnosis_request,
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
        mut options: WatchdogDiagnosisRequestOptions,
    ) -> Result<WatchdogDiagnosisRequest, WatchdogDiagnosisFailure> {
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
                return build_diagnosis_request(&cluster, trigger, &options)
                    .map_err(|err| request_error_to_failure(cid, err, permitted));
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
            return build_diagnosis_request_from_outcome(&outcome, trigger, &options)
                .map_err(|err| request_error_to_failure(&cid, err, permitted));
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
        match run_watchdog_diagnosis(backend, registry, model, request).await {
            Ok(report) => WatchdogDiagnosisResult::Succeeded {
                report: Box::new(report),
            },
            Err(failure) => WatchdogDiagnosisResult::Failed { failure },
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
}
