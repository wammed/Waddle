//! Phase 5 Step 5.3: Deterministic Watchdog deduplication and event correlation.
//!
//! Design invariants (Phase 5 decisions, 2026-12-17):
//! - Passive & observational only (`D-C4`): never executes commands or mutates files.
//! - Never fabricates missing exit codes (`Unknown` stays `Unknown`).
//! - Default window is fixed at 10 minutes (`DEFAULT_DEDUP_WINDOW_MS = 600_000`,
//!   `DEFAULT_CORRELATION_WINDOW_MS = 600_000`) scoped strictly per `session_id`.
//!   `WatchdogDeduplicationConfigSlot` reserves type space only (`FixedDefault` enforced).
//! - Deduplication retains `total_count`, `suppressed_count`, `first_seen_at_ms`,
//!   `last_seen_at_ms`, and `event_ids` without discarding event history.
//! - Correlation bundles related same-session failures with structured
//!   `WatchdogCorrelationEvidence` ready for Step 5.4 diagnosis request generation.

use crate::watchdog::classifier::{
    classify_command_event, WatchdogClassification, WatchdogClassificationContext,
    WatchdogClassificationReason, WatchdogClassificationTier, WatchdogFatalPattern,
};
use crate::watchdog::events::{WatchdogCommandEvent, WatchdogEventSink, WatchdogIngressStatus};
use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};

/// Fixed Phase 5 deduplication window: 10 minutes in milliseconds.
pub const DEFAULT_DEDUP_WINDOW_MS: i64 = 10 * 60 * 1000;

/// Fixed Phase 5 correlation window: 10 minutes in milliseconds.
pub const DEFAULT_CORRELATION_WINDOW_MS: i64 = 10 * 60 * 1000;

const MAX_CLUSTER_OUTPUT_SNIPPETS: usize = 5;
const MAX_OUTPUT_SNIPPET_CHARS: usize = 16_384;

/// Type-level mode for Watchdog deduplication/correlation windows.
///
/// Phase 5 uses `FixedDefault` only (10 minutes); user-configurable tuning is deferred.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WatchdogWindowMode {
    #[default]
    FixedDefault,
}

/// Type placeholder reserving configuration schema room for future window customization
/// while enforcing fixed 10-minute defaults in Phase 5.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct WatchdogDeduplicationConfigSlot {
    #[serde(default)]
    pub mode: WatchdogWindowMode,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub custom_dedup_window_ms: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub custom_correlation_window_ms: Option<i64>,
}

impl WatchdogDeduplicationConfigSlot {
    /// Returns the effective deduplication window in milliseconds (`600_000` ms in Phase 5).
    pub const fn effective_dedup_window_ms(&self) -> i64 {
        let _ = self.mode;
        DEFAULT_DEDUP_WINDOW_MS
    }

    /// Returns the effective correlation window in milliseconds (`600_000` ms in Phase 5).
    pub const fn effective_correlation_window_ms(&self) -> i64 {
        let _ = self.mode;
        DEFAULT_CORRELATION_WINDOW_MS
    }
}

/// Deterministic deduplication key: same session + normalized command + exit code + reason.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct WatchdogDedupKey {
    pub session_id: String,
    pub command_normalized: Option<String>,
    pub exit_code: Option<i32>,
    pub classification_reason: WatchdogClassificationReason,
}

impl WatchdogDedupKey {
    /// Builds a deduplication key from an event and its Step 5.2 classification.
    pub fn from_event(
        event: &WatchdogCommandEvent,
        classification: &WatchdogClassification,
    ) -> Self {
        Self {
            session_id: event.session_id.clone(),
            command_normalized: normalize_command_for_dedup(event.command_masked.as_deref()),
            exit_code: event.exit_code,
            classification_reason: classification.reason,
        }
    }
}

/// Notification emission decision produced by deduplication.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WatchdogNotificationDecision {
    /// No automatic alert (`RecordOnly` or `ExplicitDiagnosis`).
    None,
    /// First `FatalPattern` occurrence in the active 10-minute window.
    InitialAlert,
    /// Duplicate `FatalPattern` occurrence suppressed within the active 10-minute window.
    SuppressedDuplicate,
}

/// Aggregated state for a deduplicated group of matching events within a 10-minute window.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WatchdogDedupGroup {
    pub group_id: String,
    pub key: WatchdogDedupKey,
    pub tier: WatchdogClassificationTier,
    pub fatal_pattern: Option<WatchdogFatalPattern>,
    pub pane_id: Option<String>,
    pub run_id: Option<String>,
    pub first_seen_at_ms: i64,
    pub last_seen_at_ms: i64,
    pub total_count: usize,
    pub suppressed_count: usize,
    pub event_ids: Vec<String>,
    pub representative_output_masked: String,
}

/// Basis on which events in the same session were grouped into a correlation cluster.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WatchdogCorrelationKind {
    /// Repeated occurrences of the exact same deduplication key within the window.
    RepeatedIdenticalFailure,
    /// Multiple failures matching the same `WatchdogFatalPattern` within the session window.
    RepeatedFatalPattern,
    /// Consecutive non-normal failures of the same command (unbroken by `CompletedZero`).
    SameCommandFailureStreak,
    /// Multiple failures belonging to the same Agent/Pipeline `run_id` within the session window.
    SameRunFailureCascade,
    /// Consecutive non-normal failures in the same pane (unbroken by `CompletedZero`).
    SamePaneFailureCascade,
    /// Single standalone failure group not yet linked with other events.
    Standalone,
}

/// Structured evidence explaining why events were bundled for Step 5.4 diagnosis.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WatchdogCorrelationEvidence {
    pub kind: WatchdogCorrelationKind,
    pub session_id: String,
    pub pane_id: Option<String>,
    pub run_id: Option<String>,
    pub command_normalized: Option<String>,
    pub fatal_pattern: Option<WatchdogFatalPattern>,
    pub window_ms: i64,
    pub window_elapsed_ms: i64,
    pub linked_group_ids: Vec<String>,
    pub linked_event_ids: Vec<String>,
    pub summary: String,
}

/// Correlated failure bundle handed off from Step 5.3 to Step 5.4 (diagnosis request generation).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WatchdogCorrelationCluster {
    pub cluster_id: String,
    pub session_id: String,
    pub primary_pane_id: String,
    pub run_id: Option<String>,
    pub highest_tier: WatchdogClassificationTier,
    pub primary_group_id: String,
    pub group_ids: Vec<String>,
    pub event_ids: Vec<String>,
    pub total_event_count: usize,
    pub suppressed_event_count: usize,
    pub first_seen_at_ms: i64,
    pub last_seen_at_ms: i64,
    pub distinct_commands: Vec<String>,
    pub fatal_patterns: Vec<WatchdogFatalPattern>,
    pub evidences: Vec<WatchdogCorrelationEvidence>,
    pub representative_outputs_masked: Vec<String>,
    pub diagnosis_eligible: bool,
}

/// Step 5.7 evaluation counters for measuring duplicate suppression and notification rate.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct WatchdogSuppressionMetrics {
    pub total_events: usize,
    pub record_only_events: usize,
    pub explicit_diagnosis_events: usize,
    pub fatal_events: usize,
    pub unique_dedup_groups: usize,
    pub suppressed_events_total: usize,
    pub emitted_fatal_notifications: usize,
    pub suppressed_fatal_notifications: usize,
    /// Number of duplicate fatal alerts emitted within an active dedup window (invariant: `0`).
    pub duplicate_fatal_notifications_leaked: usize,
}

impl WatchdogSuppressionMetrics {
    /// Duplicate notification rate among fatal events (`leaked / fatal_events`), in `0.0..=1.0`.
    pub fn duplicate_notification_rate(&self) -> f64 {
        if self.fatal_events == 0 {
            0.0
        } else {
            self.duplicate_fatal_notifications_leaked as f64 / self.fatal_events as f64
        }
    }

    /// Fraction of fatal events suppressed by deduplication (`suppressed_fatal / fatal_events`).
    pub fn fatal_suppression_rate(&self) -> f64 {
        if self.fatal_events == 0 {
            0.0
        } else {
            self.suppressed_fatal_notifications as f64 / self.fatal_events as f64
        }
    }

    /// Fraction of all events suppressed by deduplication (`suppressed_events_total / total_events`).
    pub fn overall_suppression_rate(&self) -> f64 {
        if self.total_events == 0 {
            0.0
        } else {
            self.suppressed_events_total as f64 / self.total_events as f64
        }
    }
}

/// Result of running one `WatchdogCommandEvent` through Step 5.2 -> Step 5.3.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WatchdogPipelineOutcome {
    pub event_id: String,
    pub session_id: String,
    pub classification: WatchdogClassification,
    pub dedup_key: WatchdogDedupKey,
    pub dedup_group: WatchdogDedupGroup,
    pub is_duplicate_suppressed: bool,
    pub notification_decision: WatchdogNotificationDecision,
    pub correlation_cluster: Option<WatchdogCorrelationCluster>,
}

/// Deterministic stateful processor implementing Step 5.2 -> Step 5.3 (dedup + correlation).
#[derive(Debug, Clone)]
pub struct WatchdogPipeline {
    window_config: WatchdogDeduplicationConfigSlot,
    next_seq: u64,
    active_group_idx: HashMap<WatchdogDedupKey, usize>,
    groups: Vec<WatchdogDedupGroup>,
    clusters: Vec<WatchdogCorrelationCluster>,
    group_to_cluster: HashMap<String, usize>,
    /// Tracks consecutive non-zero failure streak per `(session_id, normalized_command)`.
    command_failure_streaks: HashMap<(String, String), String>,
    /// Tracks whether the most recent event in `(session_id, pane_id)` was a non-normal failure.
    /// `None` forms an independent bucket (never substituted with `session_id`, Step 9.6).
    pane_last_failure_cluster: HashMap<(String, Option<String>), String>,
    metrics: WatchdogSuppressionMetrics,
}

impl Default for WatchdogPipeline {
    fn default() -> Self {
        Self::new(WatchdogDeduplicationConfigSlot::default())
    }
}

impl WatchdogPipeline {
    /// Creates a new pipeline using fixed 10-minute phase defaults.
    pub fn new(window_config: WatchdogDeduplicationConfigSlot) -> Self {
        Self {
            window_config,
            next_seq: 0,
            active_group_idx: HashMap::new(),
            groups: Vec::new(),
            clusters: Vec::new(),
            group_to_cluster: HashMap::new(),
            command_failure_streaks: HashMap::new(),
            pane_last_failure_cluster: HashMap::new(),
            metrics: WatchdogSuppressionMetrics::default(),
        }
    }

    pub fn dedup_window_ms(&self) -> i64 {
        self.window_config.effective_dedup_window_ms()
    }

    pub fn correlation_window_ms(&self) -> i64 {
        self.window_config.effective_correlation_window_ms()
    }

    pub fn metrics(&self) -> &WatchdogSuppressionMetrics {
        &self.metrics
    }

    pub fn groups(&self) -> &[WatchdogDedupGroup] {
        &self.groups
    }

    pub fn clusters(&self) -> &[WatchdogCorrelationCluster] {
        &self.clusters
    }

    /// Processes an event deterministically through classification (Step 5.2),
    /// deduplication (Step 5.3.1), and correlation (Step 5.3.2).
    pub fn process(
        &mut self,
        event: &WatchdogCommandEvent,
        context: &WatchdogClassificationContext,
    ) -> WatchdogPipelineOutcome {
        let classification = classify_command_event(event, context);
        self.record_tier_metrics(classification.tier);

        let dedup_key = WatchdogDedupKey::from_event(event, &classification);
        let dedup_window_ms = self.dedup_window_ms();

        let (group_idx, is_duplicate_suppressed) =
            self.apply_dedup(event, &classification, &dedup_key, dedup_window_ms);

        let notification_decision = match (classification.tier, is_duplicate_suppressed) {
            (WatchdogClassificationTier::FatalPattern, false) => {
                self.metrics.emitted_fatal_notifications += 1;
                WatchdogNotificationDecision::InitialAlert
            }
            (WatchdogClassificationTier::FatalPattern, true) => {
                self.metrics.suppressed_fatal_notifications += 1;
                WatchdogNotificationDecision::SuppressedDuplicate
            }
            (WatchdogClassificationTier::RecordOnly, _)
            | (WatchdogClassificationTier::ExplicitDiagnosis, _) => {
                WatchdogNotificationDecision::None
            }
        };

        let dedup_group = self.groups[group_idx].clone();
        let correlation_cluster = self.apply_correlation(
            event,
            &classification,
            &dedup_group,
            is_duplicate_suppressed,
        );

        WatchdogPipelineOutcome {
            event_id: event.event_id.clone(),
            session_id: event.session_id.clone(),
            classification,
            dedup_key,
            dedup_group,
            is_duplicate_suppressed,
            notification_decision,
            correlation_cluster,
        }
    }

    fn record_tier_metrics(&mut self, tier: WatchdogClassificationTier) {
        self.metrics.total_events += 1;
        match tier {
            WatchdogClassificationTier::RecordOnly => self.metrics.record_only_events += 1,
            WatchdogClassificationTier::ExplicitDiagnosis => {
                self.metrics.explicit_diagnosis_events += 1;
            }
            WatchdogClassificationTier::FatalPattern => self.metrics.fatal_events += 1,
        }
    }

    fn apply_dedup(
        &mut self,
        event: &WatchdogCommandEvent,
        classification: &WatchdogClassification,
        dedup_key: &WatchdogDedupKey,
        window_ms: i64,
    ) -> (usize, bool) {
        if let Some(&existing_idx) = self.active_group_idx.get(dedup_key) {
            let existing = &mut self.groups[existing_idx];
            if is_within_window(existing.first_seen_at_ms, event.occurred_at_ms, window_ms) {
                existing.last_seen_at_ms = existing.last_seen_at_ms.max(event.occurred_at_ms);
                existing.total_count += 1;
                existing.suppressed_count += 1;
                existing.event_ids.push(event.event_id.clone());
                if existing.representative_output_masked.is_empty()
                    && !event.output_masked.is_empty()
                {
                    existing.representative_output_masked =
                        truncate_snippet(&event.output_masked, MAX_OUTPUT_SNIPPET_CHARS);
                }
                self.metrics.suppressed_events_total += 1;
                return (existing_idx, true);
            }
        }

        self.next_seq += 1;
        let group_id = format!("wd_grp_{}", self.next_seq);
        let group = WatchdogDedupGroup {
            group_id,
            key: dedup_key.clone(),
            tier: classification.tier,
            fatal_pattern: classification.fatal_pattern,
            pane_id: event.pane_id.clone(),
            run_id: event.run_id.clone(),
            first_seen_at_ms: event.occurred_at_ms,
            last_seen_at_ms: event.occurred_at_ms,
            total_count: 1,
            suppressed_count: 0,
            event_ids: vec![event.event_id.clone()],
            representative_output_masked: truncate_snippet(
                &event.output_masked,
                MAX_OUTPUT_SNIPPET_CHARS,
            ),
        };
        let idx = self.groups.len();
        self.groups.push(group);
        self.active_group_idx.insert(dedup_key.clone(), idx);
        self.metrics.unique_dedup_groups += 1;
        (idx, false)
    }

    fn apply_correlation(
        &mut self,
        event: &WatchdogCommandEvent,
        classification: &WatchdogClassification,
        group: &WatchdogDedupGroup,
        is_duplicate_suppressed: bool,
    ) -> Option<WatchdogCorrelationCluster> {
        let cmd_norm = group.key.command_normalized.clone();

        // Normal completion resets consecutive streaks without forming a failure cluster.
        if classification.tier == WatchdogClassificationTier::RecordOnly {
            if classification.reason == WatchdogClassificationReason::CompletedZero {
                if let Some(cmd) = cmd_norm {
                    self.command_failure_streaks
                        .remove(&(event.session_id.clone(), cmd));
                }
                self.pane_last_failure_cluster
                    .remove(&(event.session_id.clone(), event.pane_id.clone()));
            }
            return None;
        }

        let corr_window_ms = self.correlation_window_ms();

        // Case 1: Event belongs to an already-clustered dedup group (repeated identical failure).
        if is_duplicate_suppressed {
            if let Some(&cluster_idx) = self.group_to_cluster.get(&group.group_id) {
                let cluster = &mut self.clusters[cluster_idx];
                cluster.total_event_count += 1;
                cluster.suppressed_event_count += 1;
                cluster.last_seen_at_ms = cluster.last_seen_at_ms.max(event.occurred_at_ms);
                cluster.event_ids.push(event.event_id.clone());
                push_unique_snippet(
                    &mut cluster.representative_outputs_masked,
                    &event.output_masked,
                );
                let elapsed = (event.occurred_at_ms - cluster.first_seen_at_ms).max(0);
                let evidence = WatchdogCorrelationEvidence {
                    kind: WatchdogCorrelationKind::RepeatedIdenticalFailure,
                    session_id: event.session_id.clone(),
                    pane_id: event.pane_id.clone(),
                    run_id: event.run_id.clone(),
                    command_normalized: cmd_norm.clone(),
                    fatal_pattern: classification.fatal_pattern,
                    window_ms: corr_window_ms,
                    window_elapsed_ms: elapsed,
                    linked_group_ids: vec![group.group_id.clone()],
                    linked_event_ids: group.event_ids.clone(),
                    summary: format!(
                        "Repeated identical {} (total={}, suppressed={}) within {}ms",
                        cmd_norm.as_deref().unwrap_or("<unobserved>"),
                        group.total_count,
                        group.suppressed_count,
                        elapsed
                    ),
                };
                upsert_evidence(&mut cluster.evidences, evidence);
                if let Some(cmd) = cmd_norm {
                    self.command_failure_streaks
                        .insert((event.session_id.clone(), cmd), cluster.cluster_id.clone());
                }
                self.pane_last_failure_cluster.insert(
                    (event.session_id.clone(), event.pane_id.clone()),
                    cluster.cluster_id.clone(),
                );
                return Some(cluster.clone());
            }
        }

        // Case 2: New dedup group — look for an active cluster in the same session to merge into.
        if let Some((cluster_idx, mut evidences)) =
            self.find_matching_cluster(event, classification, group, &cmd_norm, corr_window_ms)
        {
            let cluster = &mut self.clusters[cluster_idx];
            if tier_rank(classification.tier) > tier_rank(cluster.highest_tier) {
                cluster.highest_tier = classification.tier;
                cluster.primary_group_id = group.group_id.clone();
            }
            cluster.group_ids.push(group.group_id.clone());
            cluster.event_ids.push(event.event_id.clone());
            cluster.total_event_count += 1;
            cluster.last_seen_at_ms = cluster.last_seen_at_ms.max(event.occurred_at_ms);
            if let Some(cmd) = &cmd_norm {
                if !cluster.distinct_commands.contains(cmd) {
                    cluster.distinct_commands.push(cmd.clone());
                }
            }
            if let Some(pattern) = classification.fatal_pattern {
                if !cluster.fatal_patterns.contains(&pattern) {
                    cluster.fatal_patterns.push(pattern);
                }
            }
            push_unique_snippet(
                &mut cluster.representative_outputs_masked,
                &event.output_masked,
            );
            for ev in evidences.drain(..) {
                upsert_evidence(&mut cluster.evidences, ev);
            }
            let cluster_id = cluster.cluster_id.clone();
            let snapshot = cluster.clone();
            self.group_to_cluster
                .insert(group.group_id.clone(), cluster_idx);
            if let Some(cmd) = cmd_norm {
                self.command_failure_streaks
                    .insert((event.session_id.clone(), cmd), cluster_id.clone());
            }
            self.pane_last_failure_cluster.insert(
                (event.session_id.clone(), event.pane_id.clone()),
                cluster_id,
            );
            return Some(snapshot);
        }

        // Case 3: Start a new standalone cluster for this failure group.
        self.next_seq += 1;
        let cluster_id = format!("wd_clu_{}", self.next_seq);
        let mut distinct_commands = Vec::new();
        if let Some(cmd) = &cmd_norm {
            distinct_commands.push(cmd.clone());
        }
        let mut fatal_patterns = Vec::new();
        if let Some(pattern) = classification.fatal_pattern {
            fatal_patterns.push(pattern);
        }
        let mut representative_outputs_masked = Vec::new();
        push_unique_snippet(&mut representative_outputs_masked, &event.output_masked);

        let standalone_evidence = WatchdogCorrelationEvidence {
            kind: WatchdogCorrelationKind::Standalone,
            session_id: event.session_id.clone(),
            pane_id: event.pane_id.clone(),
            run_id: event.run_id.clone(),
            command_normalized: cmd_norm.clone(),
            fatal_pattern: classification.fatal_pattern,
            window_ms: corr_window_ms,
            window_elapsed_ms: 0,
            linked_group_ids: vec![group.group_id.clone()],
            linked_event_ids: vec![event.event_id.clone()],
            summary: format!(
                "Initial {:?} event for {}",
                classification.tier,
                cmd_norm.as_deref().unwrap_or("<unobserved>")
            ),
        };

        let cluster = WatchdogCorrelationCluster {
            cluster_id: cluster_id.clone(),
            session_id: event.session_id.clone(),
            primary_pane_id: event.pane_id.clone().unwrap_or_default(),
            run_id: event.run_id.clone(),
            highest_tier: classification.tier,
            primary_group_id: group.group_id.clone(),
            group_ids: vec![group.group_id.clone()],
            event_ids: vec![event.event_id.clone()],
            total_event_count: 1,
            suppressed_event_count: 0,
            first_seen_at_ms: event.occurred_at_ms,
            last_seen_at_ms: event.occurred_at_ms,
            distinct_commands,
            fatal_patterns,
            evidences: vec![standalone_evidence],
            representative_outputs_masked,
            diagnosis_eligible: true,
        };

        let idx = self.clusters.len();
        self.clusters.push(cluster.clone());
        self.group_to_cluster.insert(group.group_id.clone(), idx);
        if let Some(cmd) = cmd_norm {
            self.command_failure_streaks
                .insert((event.session_id.clone(), cmd), cluster_id.clone());
        }
        self.pane_last_failure_cluster.insert(
            (event.session_id.clone(), event.pane_id.clone()),
            cluster_id,
        );
        Some(cluster)
    }

    fn find_matching_cluster(
        &self,
        event: &WatchdogCommandEvent,
        classification: &WatchdogClassification,
        group: &WatchdogDedupGroup,
        cmd_norm: &Option<String>,
        window_ms: i64,
    ) -> Option<(usize, Vec<WatchdogCorrelationEvidence>)> {
        let streak_cluster_id = cmd_norm
            .as_ref()
            .and_then(|cmd| {
                self.command_failure_streaks
                    .get(&(event.session_id.clone(), cmd.clone()))
            })
            .map(String::as_str);

        let pane_cluster_id = self
            .pane_last_failure_cluster
            .get(&(event.session_id.clone(), event.pane_id.clone()))
            .map(String::as_str);

        // Scan most recent clusters first so the freshest in-window session cluster matches.
        for (idx, cluster) in self.clusters.iter().enumerate().rev() {
            if cluster.session_id != event.session_id {
                continue;
            }
            if !is_within_window(cluster.first_seen_at_ms, event.occurred_at_ms, window_ms) {
                continue;
            }

            let elapsed = (event.occurred_at_ms - cluster.first_seen_at_ms).max(0);
            let mut matched_evidences = Vec::new();

            if let Some(pattern) = classification.fatal_pattern {
                if cluster.fatal_patterns.contains(&pattern) {
                    matched_evidences.push(WatchdogCorrelationEvidence {
                        kind: WatchdogCorrelationKind::RepeatedFatalPattern,
                        session_id: event.session_id.clone(),
                        pane_id: event.pane_id.clone(),
                        run_id: event.run_id.clone(),
                        command_normalized: cmd_norm.clone(),
                        fatal_pattern: Some(pattern),
                        window_ms,
                        window_elapsed_ms: elapsed,
                        linked_group_ids: merge_group_ids(&cluster.group_ids, &group.group_id),
                        linked_event_ids: merge_event_ids(&cluster.event_ids, &event.event_id),
                        summary: format!(
                            "Repeated fatal pattern {:?} across {} event(s) in session",
                            pattern,
                            cluster.total_event_count + 1
                        ),
                    });
                }
            }

            if streak_cluster_id == Some(cluster.cluster_id.as_str()) {
                matched_evidences.push(WatchdogCorrelationEvidence {
                    kind: WatchdogCorrelationKind::SameCommandFailureStreak,
                    session_id: event.session_id.clone(),
                    pane_id: event.pane_id.clone(),
                    run_id: event.run_id.clone(),
                    command_normalized: cmd_norm.clone(),
                    fatal_pattern: classification.fatal_pattern,
                    window_ms,
                    window_elapsed_ms: elapsed,
                    linked_group_ids: merge_group_ids(&cluster.group_ids, &group.group_id),
                    linked_event_ids: merge_event_ids(&cluster.event_ids, &event.event_id),
                    summary: format!(
                        "Consecutive failure streak for command {}",
                        cmd_norm.as_deref().unwrap_or("<unobserved>")
                    ),
                });
            }

            if let (Some(ev_run), Some(cl_run)) = (&event.run_id, &cluster.run_id) {
                if ev_run == cl_run {
                    matched_evidences.push(WatchdogCorrelationEvidence {
                        kind: WatchdogCorrelationKind::SameRunFailureCascade,
                        session_id: event.session_id.clone(),
                        pane_id: event.pane_id.clone(),
                        run_id: Some(ev_run.clone()),
                        command_normalized: cmd_norm.clone(),
                        fatal_pattern: classification.fatal_pattern,
                        window_ms,
                        window_elapsed_ms: elapsed,
                        linked_group_ids: merge_group_ids(&cluster.group_ids, &group.group_id),
                        linked_event_ids: merge_event_ids(&cluster.event_ids, &event.event_id),
                        summary: format!("Multiple failures within run {}", ev_run),
                    });
                }
            }

            if pane_cluster_id == Some(cluster.cluster_id.as_str()) {
                matched_evidences.push(WatchdogCorrelationEvidence {
                    kind: WatchdogCorrelationKind::SamePaneFailureCascade,
                    session_id: event.session_id.clone(),
                    pane_id: event.pane_id.clone(),
                    run_id: event.run_id.clone(),
                    command_normalized: cmd_norm.clone(),
                    fatal_pattern: classification.fatal_pattern,
                    window_ms,
                    window_elapsed_ms: elapsed,
                    linked_group_ids: merge_group_ids(&cluster.group_ids, &group.group_id),
                    linked_event_ids: merge_event_ids(&cluster.event_ids, &event.event_id),
                    summary: format!(
                        "Consecutive failures in pane {} within {}ms",
                        event.pane_id.as_deref().unwrap_or("<none>"),
                        elapsed
                    ),
                });
            }

            if !matched_evidences.is_empty() {
                return Some((idx, matched_evidences));
            }
        }

        None
    }
}

/// Thread-safe `WatchdogEventSink` adapter backed by `WatchdogPipeline`.
///
/// Connects Step 5.1 ingestion boundaries directly to Step 5.2 classification and
/// Step 5.3 deduplication/correlation while remaining passive (`D-C4`).
pub struct WatchdogPipelineSink {
    enabled: bool,
    context: Mutex<WatchdogClassificationContext>,
    pipeline: Mutex<WatchdogPipeline>,
    outcomes: Mutex<Vec<WatchdogPipelineOutcome>>,
}

impl WatchdogPipelineSink {
    pub fn new(enabled: bool, context: WatchdogClassificationContext) -> Self {
        Self {
            enabled,
            context: Mutex::new(context),
            pipeline: Mutex::new(WatchdogPipeline::default()),
            outcomes: Mutex::new(Vec::new()),
        }
    }

    pub fn set_context(&self, context: WatchdogClassificationContext) {
        *self.context.lock() = context;
    }

    pub fn metrics(&self) -> WatchdogSuppressionMetrics {
        self.pipeline.lock().metrics().clone()
    }

    pub fn outcomes(&self) -> Vec<WatchdogPipelineOutcome> {
        self.outcomes.lock().clone()
    }

    pub fn clusters(&self) -> Vec<WatchdogCorrelationCluster> {
        self.pipeline.lock().clusters().to_vec()
    }
}

impl WatchdogEventSink for WatchdogPipelineSink {
    fn ingest_command_event(&self, event: WatchdogCommandEvent) -> WatchdogIngressStatus {
        if !self.enabled {
            return WatchdogIngressStatus::Disabled;
        }
        let ctx = self.context.lock().clone();
        let outcome = self.pipeline.lock().process(&event, &ctx);
        self.outcomes.lock().push(outcome);
        WatchdogIngressStatus::Accepted
    }
}

/// Normalizes command text for deduplication by trimming and collapsing ASCII whitespace.
pub fn normalize_command_for_dedup(command_masked: Option<&str>) -> Option<String> {
    let raw = command_masked?.trim();
    if raw.is_empty() {
        return None;
    }
    let normalized: String = raw.split_whitespace().collect::<Vec<_>>().join(" ");
    if normalized.is_empty() {
        None
    } else {
        Some(normalized)
    }
}

fn is_within_window(anchor_ms: i64, current_ms: i64, window_ms: i64) -> bool {
    current_ms >= anchor_ms && (current_ms - anchor_ms) <= window_ms
}

fn tier_rank(tier: WatchdogClassificationTier) -> u8 {
    match tier {
        WatchdogClassificationTier::RecordOnly => 0,
        WatchdogClassificationTier::ExplicitDiagnosis => 1,
        WatchdogClassificationTier::FatalPattern => 2,
    }
}

fn truncate_snippet(text: &str, max_chars: usize) -> String {
    if text.chars().count() <= max_chars {
        return text.to_string();
    }
    text.chars().take(max_chars).collect()
}

fn push_unique_snippet(snippets: &mut Vec<String>, candidate: &str) {
    let trimmed = candidate.trim();
    if trimmed.is_empty() || snippets.len() >= MAX_CLUSTER_OUTPUT_SNIPPETS {
        return;
    }
    let bounded = truncate_snippet(trimmed, MAX_OUTPUT_SNIPPET_CHARS);
    if !snippets.contains(&bounded) {
        snippets.push(bounded);
    }
}

fn merge_group_ids(existing: &[String], new_id: &str) -> Vec<String> {
    let mut out = existing.to_vec();
    if !out.iter().any(|id| id == new_id) {
        out.push(new_id.to_string());
    }
    out
}

fn merge_event_ids(existing: &[String], new_id: &str) -> Vec<String> {
    let mut seen: HashSet<&str> = HashSet::new();
    let mut out = Vec::with_capacity(existing.len() + 1);
    for id in existing {
        if seen.insert(id.as_str()) {
            out.push(id.clone());
        }
    }
    if seen.insert(new_id) {
        out.push(new_id.to_string());
    }
    out
}

fn upsert_evidence(
    evidences: &mut Vec<WatchdogCorrelationEvidence>,
    incoming: WatchdogCorrelationEvidence,
) {
    if let Some(existing) = evidences.iter_mut().find(|ev| {
        ev.kind == incoming.kind
            && ev.command_normalized == incoming.command_normalized
            && ev.fatal_pattern == incoming.fatal_pattern
            && ev.run_id == incoming.run_id
    }) {
        *existing = incoming;
    } else {
        evidences.push(incoming);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ai_backend::{BackendKind, ConnectionState};
    use crate::execution_types::{
        CommandOrigin, ExecutionSource, MeasurementProvenance, TrustLevel,
    };
    use crate::watchdog::corpus::build_false_positive_regression_corpus;
    use crate::watchdog::events::{
        WatchdogEventSourceKind, WatchdogServerHealthEvidence, WatchdogTerminationKind,
    };

    fn make_event(
        id: &str,
        session_id: &str,
        pane_id: &str,
        command: Option<&str>,
        termination: WatchdogTerminationKind,
        output: &str,
        occurred_at_ms: i64,
    ) -> WatchdogCommandEvent {
        let exit_code = match termination {
            WatchdogTerminationKind::CompletedZero => Some(0),
            WatchdogTerminationKind::NonZeroExit { code } => Some(code),
            WatchdogTerminationKind::SignalExit { raw_exit_code, .. } => raw_exit_code,
            WatchdogTerminationKind::ProcessAborted | WatchdogTerminationKind::Unknown => None,
        };
        WatchdogCommandEvent {
            event_id: id.to_string(),
            session_id: session_id.to_string(),
            pane_id: Some(pane_id.to_string()),
            terminal_id: format!("term-{pane_id}"),
            command_id: Some(format!("cmd-{id}")),
            request_id: None,
            run_id: None,
            source_kind: WatchdogEventSourceKind::PtyCommandLifecycle,
            execution_source: ExecutionSource::User,
            command_origin: Some(CommandOrigin::Osc633),
            command_masked: command.map(str::to_string),
            cwd: Some("/workspace/waddle".to_string()),
            termination,
            exit_code,
            trust: TrustLevel::Confirmed,
            provenance: Some(MeasurementProvenance::Osc),
            inconsistent: false,
            inconsistency_reason: None,
            output_masked: output.to_string(),
            output_truncated: false,
            occurred_at_ms,
            duration_ms: Some(10),
        }
    }

    fn with_run_id(mut event: WatchdogCommandEvent, run_id: &str) -> WatchdogCommandEvent {
        event.run_id = Some(run_id.to_string());
        event
    }

    #[test]
    fn test_dedup_within_and_outside_10_min_window_preserves_counts_and_timestamps() {
        let mut pipeline = WatchdogPipeline::default();
        assert_eq!(pipeline.dedup_window_ms(), 600_000);
        assert_eq!(pipeline.correlation_window_ms(), 600_000);

        let ctx = WatchdogClassificationContext::default();
        let t0 = 1_765_900_000_000;

        // 1st crash at t0 -> InitialAlert
        let e1 = make_event(
            "e1",
            "sess-1",
            "pane-1",
            Some("./worker  --fast"),
            WatchdogTerminationKind::SignalExit {
                signal: 11,
                raw_exit_code: Some(139),
            },
            "Segmentation fault (core dumped)",
            t0,
        );
        let r1 = pipeline.process(&e1, &ctx);
        assert!(!r1.is_duplicate_suppressed);
        assert_eq!(
            r1.notification_decision,
            WatchdogNotificationDecision::InitialAlert
        );
        assert_eq!(r1.dedup_group.total_count, 1);
        assert_eq!(r1.dedup_group.suppressed_count, 0);
        assert_eq!(r1.dedup_group.first_seen_at_ms, t0);
        assert_eq!(r1.dedup_group.last_seen_at_ms, t0);

        // 2nd crash at t0 + 5m (whitespace variant) -> SuppressedDuplicate
        let e2 = make_event(
            "e2",
            "sess-1",
            "pane-1",
            Some("  ./worker --fast "),
            WatchdogTerminationKind::SignalExit {
                signal: 11,
                raw_exit_code: Some(139),
            },
            "Segmentation fault (core dumped)",
            t0 + 300_000,
        );
        let r2 = pipeline.process(&e2, &ctx);
        assert!(r2.is_duplicate_suppressed);
        assert_eq!(
            r2.notification_decision,
            WatchdogNotificationDecision::SuppressedDuplicate
        );
        assert_eq!(r2.dedup_group.group_id, r1.dedup_group.group_id);
        assert_eq!(r2.dedup_group.total_count, 2);
        assert_eq!(r2.dedup_group.suppressed_count, 1);
        assert_eq!(r2.dedup_group.first_seen_at_ms, t0);
        assert_eq!(r2.dedup_group.last_seen_at_ms, t0 + 300_000);

        // 3rd crash at exact boundary t0 + 10m (600_000 ms) -> still inside window
        let e3 = make_event(
            "e3",
            "sess-1",
            "pane-1",
            Some("./worker --fast"),
            WatchdogTerminationKind::SignalExit {
                signal: 11,
                raw_exit_code: Some(139),
            },
            "Segmentation fault (core dumped)",
            t0 + DEFAULT_DEDUP_WINDOW_MS,
        );
        let r3 = pipeline.process(&e3, &ctx);
        assert!(r3.is_duplicate_suppressed);
        assert_eq!(r3.dedup_group.total_count, 3);
        assert_eq!(r3.dedup_group.suppressed_count, 2);
        assert_eq!(r3.dedup_group.event_ids, vec!["e1", "e2", "e3"]);
        let clu3 = r3.correlation_cluster.expect("fatal cluster exists");
        assert_eq!(clu3.total_event_count, 3);
        assert_eq!(clu3.suppressed_event_count, 2);
        assert_eq!(clu3.first_seen_at_ms, t0);
        assert_eq!(clu3.last_seen_at_ms, t0 + DEFAULT_DEDUP_WINDOW_MS);
        assert!(clu3
            .evidences
            .iter()
            .any(|ev| ev.kind == WatchdogCorrelationKind::RepeatedIdenticalFailure));

        // 4th crash outside 10m window (t0 + 600_001 ms) -> opens fresh group and emits InitialAlert
        let e4 = make_event(
            "e4",
            "sess-1",
            "pane-1",
            Some("./worker --fast"),
            WatchdogTerminationKind::SignalExit {
                signal: 11,
                raw_exit_code: Some(139),
            },
            "Segmentation fault (core dumped)",
            t0 + DEFAULT_DEDUP_WINDOW_MS + 1,
        );
        let r4 = pipeline.process(&e4, &ctx);
        assert!(!r4.is_duplicate_suppressed);
        assert_eq!(
            r4.notification_decision,
            WatchdogNotificationDecision::InitialAlert
        );
        assert_ne!(r4.dedup_group.group_id, r1.dedup_group.group_id);
        assert_eq!(r4.dedup_group.total_count, 1);
        assert_eq!(r4.dedup_group.suppressed_count, 0);
        assert_eq!(
            r4.dedup_group.first_seen_at_ms,
            t0 + DEFAULT_DEDUP_WINDOW_MS + 1
        );

        let metrics = pipeline.metrics();
        assert_eq!(metrics.total_events, 4);
        assert_eq!(metrics.fatal_events, 4);
        assert_eq!(metrics.unique_dedup_groups, 2);
        assert_eq!(metrics.emitted_fatal_notifications, 2);
        assert_eq!(metrics.suppressed_fatal_notifications, 2);
        assert_eq!(metrics.duplicate_fatal_notifications_leaked, 0);
        assert_eq!(metrics.duplicate_notification_rate(), 0.0);
        assert!((metrics.fatal_suppression_rate() - 0.5).abs() < f64::EPSILON);
    }

    #[test]
    fn test_cross_session_events_are_never_suppressed_or_correlated() {
        let mut pipeline = WatchdogPipeline::default();
        let ctx = WatchdogClassificationContext::default();
        let t0 = 1_765_900_000_000;

        let e_s1 = make_event(
            "s1_e1",
            "sess-A",
            "pane-1",
            Some("./app"),
            WatchdogTerminationKind::SignalExit {
                signal: 11,
                raw_exit_code: Some(139),
            },
            "Segmentation fault (core dumped)",
            t0,
        );
        let e_s2 = make_event(
            "s2_e1",
            "sess-B",
            "pane-1",
            Some("./app"),
            WatchdogTerminationKind::SignalExit {
                signal: 11,
                raw_exit_code: Some(139),
            },
            "Segmentation fault (core dumped)",
            t0 + 1_000,
        );

        let r1 = pipeline.process(&e_s1, &ctx);
        let r2 = pipeline.process(&e_s2, &ctx);

        assert!(!r1.is_duplicate_suppressed);
        assert!(!r2.is_duplicate_suppressed);
        assert_ne!(r1.dedup_group.group_id, r2.dedup_group.group_id);
        let c1 = r1.correlation_cluster.unwrap();
        let c2 = r2.correlation_cluster.unwrap();
        assert_ne!(c1.cluster_id, c2.cluster_id);
        assert_eq!(c1.session_id, "sess-A");
        assert_eq!(c2.session_id, "sess-B");
        assert_eq!(pipeline.metrics().emitted_fatal_notifications, 2);
        assert_eq!(pipeline.metrics().suppressed_fatal_notifications, 0);
    }

    #[test]
    fn test_different_exit_codes_or_commands_separate_dedup_groups_but_correlate_with_evidence() {
        let mut pipeline = WatchdogPipeline::default();
        let ctx = WatchdogClassificationContext::default();
        let t0 = 1_765_900_000_000;

        // 1. `cargo build` fails with DiskFull (101)
        let e1 = with_run_id(
            make_event(
                "d1",
                "sess-1",
                "pane-1",
                Some("cargo build"),
                WatchdogTerminationKind::NonZeroExit { code: 101 },
                "error: No space left on device (os error 28)",
                t0,
            ),
            "run-9",
        );
        // 2. `npm install` in the same session also hits DiskFull (1)
        let e2 = with_run_id(
            make_event(
                "d2",
                "sess-1",
                "pane-2",
                Some("npm install"),
                WatchdogTerminationKind::NonZeroExit { code: 1 },
                "npm ERR! nospc No space left on device",
                t0 + 20_000,
            ),
            "run-9",
        );

        let r1 = pipeline.process(&e1, &ctx);
        let r2 = pipeline.process(&e2, &ctx);

        assert!(!r2.is_duplicate_suppressed);
        assert_ne!(r1.dedup_group.group_id, r2.dedup_group.group_id);
        let clu = r2.correlation_cluster.unwrap();
        assert_eq!(clu.group_ids.len(), 2);
        assert_eq!(clu.distinct_commands, vec!["cargo build", "npm install"]);
        assert_eq!(clu.fatal_patterns, vec![WatchdogFatalPattern::DiskFull]);
        assert!(clu
            .evidences
            .iter()
            .any(|ev| ev.kind == WatchdogCorrelationKind::RepeatedFatalPattern));
        assert!(clu
            .evidences
            .iter()
            .any(|ev| ev.kind == WatchdogCorrelationKind::SameRunFailureCascade));
    }

    #[test]
    fn test_completed_zero_breaks_same_command_and_pane_streaks() {
        let mut pipeline = WatchdogPipeline::default();
        let ctx = WatchdogClassificationContext::default();
        let t0 = 1_765_900_000_000;

        // Failure 1 on cargo test (ExplicitDiagnosis 101)
        let f1 = make_event(
            "f1",
            "sess-1",
            "pane-1",
            Some("cargo test"),
            WatchdogTerminationKind::NonZeroExit { code: 101 },
            "test failed",
            t0,
        );
        let r_f1 = pipeline.process(&f1, &ctx);
        let c_f1 = r_f1.correlation_cluster.unwrap();

        // Recovery: CompletedZero on cargo test
        let ok = make_event(
            "ok",
            "sess-1",
            "pane-1",
            Some("cargo test"),
            WatchdogTerminationKind::CompletedZero,
            "test result: ok",
            t0 + 10_000,
        );
        let r_ok = pipeline.process(&ok, &ctx);
        assert!(r_ok.correlation_cluster.is_none());
        assert_eq!(
            r_ok.notification_decision,
            WatchdogNotificationDecision::None
        );

        // Later failure with a different exit code (2) -> must NOT merge as SameCommandFailureStreak
        // or SamePaneFailureCascade because CompletedZero intervened
        let f2 = make_event(
            "f2",
            "sess-1",
            "pane-1",
            Some("cargo test"),
            WatchdogTerminationKind::NonZeroExit { code: 2 },
            "invalid flag",
            t0 + 20_000,
        );
        let r_f2 = pipeline.process(&f2, &ctx);
        let c_f2 = r_f2.correlation_cluster.unwrap();
        assert_ne!(c_f1.cluster_id, c_f2.cluster_id);
        assert_eq!(c_f2.evidences[0].kind, WatchdogCorrelationKind::Standalone);
    }

    #[test]
    fn test_window_config_slot_enforces_fixed_10_minute_defaults() {
        let slot = WatchdogDeduplicationConfigSlot {
            mode: WatchdogWindowMode::FixedDefault,
            custom_dedup_window_ms: Some(1_000),
            custom_correlation_window_ms: Some(5_000),
        };
        let pipeline = WatchdogPipeline::new(slot);
        assert_eq!(pipeline.dedup_window_ms(), DEFAULT_DEDUP_WINDOW_MS);
        assert_eq!(
            pipeline.correlation_window_ms(),
            DEFAULT_CORRELATION_WINDOW_MS
        );
    }

    #[test]
    fn test_corpus_end_to_end_pipeline_suppresses_repeats_and_never_alerts_on_normal_cases() {
        let mut pipeline = WatchdogPipeline::default();
        let corpus = build_false_positive_regression_corpus();

        let mut normal_seen = 0usize;
        let mut fatal_seen = 0usize;

        // Feed every NormalOrRecordOnly corpus case 3 times within 10 minutes:
        // must never emit an alert or create a diagnosis cluster.
        for case in &corpus {
            if case.expected_tier == WatchdogClassificationTier::RecordOnly {
                normal_seen += 1;
                for repeat in 0..3_i64 {
                    let mut ev = case.event.clone();
                    ev.event_id = format!("{}_r{}", ev.event_id, repeat);
                    ev.occurred_at_ms += repeat * 60_000;
                    let out = pipeline.process(&ev, &case.context);
                    assert_eq!(
                        out.notification_decision,
                        WatchdogNotificationDecision::None,
                        "normal case {} emitted alert on repeat {}",
                        case.id,
                        repeat
                    );
                    assert!(out.correlation_cluster.is_none());
                    assert_eq!(out.is_duplicate_suppressed, repeat > 0);
                }
            }
        }

        // Feed FatalPattern cases twice within 10 minutes:
        // 1st emits InitialAlert, 2nd is SuppressedDuplicate -> 0 leaked duplicates.
        for case in &corpus {
            if case.expected_tier == WatchdogClassificationTier::FatalPattern {
                fatal_seen += 1;
                let mut ev1 = case.event.clone();
                ev1.event_id = format!("{}_1", ev1.event_id);
                let out1 = pipeline.process(&ev1, &case.context);
                assert_eq!(
                    out1.notification_decision,
                    WatchdogNotificationDecision::InitialAlert
                );

                let mut ev2 = case.event.clone();
                ev2.event_id = format!("{}_2", ev2.event_id);
                ev2.occurred_at_ms += 30_000;
                let out2 = pipeline.process(&ev2, &case.context);
                assert_eq!(
                    out2.notification_decision,
                    WatchdogNotificationDecision::SuppressedDuplicate
                );
                assert!(out2.is_duplicate_suppressed);
            }
        }

        assert!(normal_seen >= 15);
        assert!(fatal_seen >= 15);
        let metrics = pipeline.metrics();
        assert_eq!(metrics.duplicate_fatal_notifications_leaked, 0);
        assert_eq!(metrics.duplicate_notification_rate(), 0.0);
        assert_eq!(metrics.emitted_fatal_notifications, fatal_seen);
        assert_eq!(metrics.suppressed_fatal_notifications, fatal_seen);
        assert!((metrics.fatal_suppression_rate() - 0.5).abs() < f64::EPSILON);
    }

    #[test]
    fn test_pipeline_sink_respects_enabled_flag_and_tracks_server_health_context() {
        let disabled = WatchdogPipelineSink::new(false, WatchdogClassificationContext::default());
        let ev = make_event(
            "sink_1",
            "sess-1",
            "pane-1",
            Some("curl -sf http://127.0.0.1:11434/api/tags"),
            WatchdogTerminationKind::NonZeroExit { code: 7 },
            "Failed to connect to 127.0.0.1 port 11434: Connection refused",
            1_765_900_000_000,
        );
        assert_eq!(
            disabled.ingest_command_event(ev.clone()),
            WatchdogIngressStatus::Disabled
        );
        assert!(disabled.outcomes().is_empty());

        let enabled = WatchdogPipelineSink::new(
            true,
            WatchdogClassificationContext {
                server_health: WatchdogServerHealthEvidence::VerifiedByConnectionCheck {
                    backend: BackendKind::Ollama,
                    state: ConnectionState::Disconnected,
                },
                ..Default::default()
            },
        );
        assert_eq!(
            enabled.ingest_command_event(ev.clone()),
            WatchdogIngressStatus::Accepted
        );
        let mut ev2 = ev;
        ev2.event_id = "sink_2".to_string();
        ev2.occurred_at_ms += 15_000;
        assert_eq!(
            enabled.ingest_command_event(ev2),
            WatchdogIngressStatus::Accepted
        );

        let metrics = enabled.metrics();
        assert_eq!(metrics.fatal_events, 2);
        assert_eq!(metrics.emitted_fatal_notifications, 1);
        assert_eq!(metrics.suppressed_fatal_notifications, 1);
        assert_eq!(enabled.clusters().len(), 1);
        assert_eq!(enabled.clusters()[0].total_event_count, 2);
        assert_eq!(enabled.clusters()[0].suppressed_event_count, 1);
    }

    #[test]
    fn test_same_command_different_exit_and_same_pane_cascade_correlation() {
        let mut pipeline = WatchdogPipeline::default();
        let ctx = WatchdogClassificationContext::default();
        let t0 = 1_765_900_000_000;

        // 1. Same command fails with exit 127 then exit 126 -> different dedup groups, correlated via SameCommandFailureStreak & SamePaneFailureCascade
        let a1 = make_event(
            "sc_1",
            "sess-1",
            "pane-1",
            Some("./deploy.sh"),
            WatchdogTerminationKind::NonZeroExit { code: 127 },
            "command not found",
            t0,
        );
        let a2 = make_event(
            "sc_2",
            "sess-1",
            "pane-1",
            Some("./deploy.sh"),
            WatchdogTerminationKind::NonZeroExit { code: 126 },
            "permission denied",
            t0 + 5_000,
        );
        // 2. Different command crashes immediately in the same pane -> escalates cluster highest_tier to FatalPattern via SamePaneFailureCascade
        let b1 = make_event(
            "sc_3",
            "sess-1",
            "pane-1",
            Some("./verify_bin"),
            WatchdogTerminationKind::SignalExit {
                signal: 6,
                raw_exit_code: Some(134),
            },
            "Aborted (core dumped)",
            t0 + 10_000,
        );

        let r1 = pipeline.process(&a1, &ctx);
        let r2 = pipeline.process(&a2, &ctx);
        let r3 = pipeline.process(&b1, &ctx);

        assert!(!r2.is_duplicate_suppressed);
        assert_ne!(r1.dedup_group.group_id, r2.dedup_group.group_id);
        let c2 = r2.correlation_cluster.unwrap();
        assert!(c2
            .evidences
            .iter()
            .any(|ev| ev.kind == WatchdogCorrelationKind::SameCommandFailureStreak));
        assert!(c2
            .evidences
            .iter()
            .any(|ev| ev.kind == WatchdogCorrelationKind::SamePaneFailureCascade));

        let c3 = r3.correlation_cluster.as_ref().unwrap();
        assert_eq!(c3.cluster_id, c2.cluster_id);
        assert_eq!(c3.highest_tier, WatchdogClassificationTier::FatalPattern);
        assert_eq!(c3.group_ids.len(), 3);
        assert_eq!(c3.distinct_commands, vec!["./deploy.sh", "./verify_bin"]);
        assert_eq!(
            c3.fatal_patterns,
            vec![WatchdogFatalPattern::FatalSignal { signal: 6 }]
        );

        // Serde roundtrip of outcome and metrics
        let json = serde_json::to_string(&r3).unwrap();
        let back: WatchdogPipelineOutcome = serde_json::from_str(&json).unwrap();
        assert_eq!(back, r3);
        let m_json = serde_json::to_string(pipeline.metrics()).unwrap();
        let m_back: WatchdogSuppressionMetrics = serde_json::from_str(&m_json).unwrap();
        assert_eq!(&m_back, pipeline.metrics());
    }

    #[test]
    fn test_step5_7_corpus_evaluation_metrics_and_explicit_diagnosis_coverage() {
        use crate::watchdog::diagnosis::{
            build_diagnosis_request_from_outcome, WatchdogDiagnosisRequestError,
            WatchdogDiagnosisRequestOptions, WatchdogDiagnosisTrigger,
        };

        let mut pipeline = WatchdogPipeline::default();
        let corpus = build_false_positive_regression_corpus();
        assert_eq!(corpus.len(), 44);

        let mut normal_cases = 0usize;
        let mut normal_false_alerts = 0usize;
        let mut explicit_cases = 0usize;
        let mut explicit_auto_alerts = 0usize;
        let mut explicit_requests_built = 0usize;
        let mut fatal_cases = 0usize;

        for case in &corpus {
            let repeats: i64 = match case.expected_tier {
                WatchdogClassificationTier::RecordOnly => {
                    normal_cases += 1;
                    3
                }
                WatchdogClassificationTier::ExplicitDiagnosis => {
                    explicit_cases += 1;
                    2
                }
                WatchdogClassificationTier::FatalPattern => {
                    fatal_cases += 1;
                    3
                }
            };

            for r in 0..repeats {
                let mut ev = case.event.clone();
                ev.event_id = format!("{}_eval_r{}", ev.event_id, r);
                ev.session_id = format!("eval_sess_{}", case.id);
                ev.occurred_at_ms += r * 60_000;
                let out = pipeline.process(&ev, &case.context);

                match case.expected_tier {
                    WatchdogClassificationTier::RecordOnly => {
                        if out.notification_decision != WatchdogNotificationDecision::None {
                            normal_false_alerts += 1;
                        }
                    }
                    WatchdogClassificationTier::ExplicitDiagnosis => {
                        if out.notification_decision != WatchdogNotificationDecision::None {
                            explicit_auto_alerts += 1;
                        }
                        if r == 0 {
                            let opts = WatchdogDiagnosisRequestOptions {
                                server_health: case.context.server_health.clone(),
                                ..Default::default()
                            };
                            assert!(matches!(
                                build_diagnosis_request_from_outcome(
                                    &out,
                                    WatchdogDiagnosisTrigger::FatalPattern,
                                    &opts,
                                ),
                                Err(WatchdogDiagnosisRequestError::TriggerTierMismatch { .. })
                            ));
                            let req = build_diagnosis_request_from_outcome(
                                &out,
                                WatchdogDiagnosisTrigger::ExplicitUserRequest,
                                &opts,
                            )
                            .expect("explicit diagnosis request must build for ExplicitDiagnosis");
                            assert!(!req.execution_authorized);
                            explicit_requests_built += 1;
                        }
                    }
                    WatchdogClassificationTier::FatalPattern => {
                        let expected_decision = if r == 0 {
                            WatchdogNotificationDecision::InitialAlert
                        } else {
                            WatchdogNotificationDecision::SuppressedDuplicate
                        };
                        assert_eq!(out.notification_decision, expected_decision);
                    }
                }
            }
        }

        let m = pipeline.metrics();
        assert_eq!(normal_cases, 16);
        assert_eq!(explicit_cases, 8);
        assert_eq!(fatal_cases, 20);
        assert_eq!(explicit_requests_built, 8);
        assert_eq!(normal_false_alerts, 0);
        assert_eq!(explicit_auto_alerts, 0);
        assert_eq!(m.total_events, 124);
        assert_eq!(m.record_only_events, 48);
        assert_eq!(m.explicit_diagnosis_events, 16);
        assert_eq!(m.fatal_events, 60);
        assert_eq!(m.emitted_fatal_notifications, 20);
        assert_eq!(m.suppressed_fatal_notifications, 40);
        assert_eq!(m.duplicate_fatal_notifications_leaked, 0);
        assert_eq!(m.duplicate_notification_rate(), 0.0);
        assert!((m.fatal_suppression_rate() - (40.0 / 60.0)).abs() < 1e-12);
    }

    #[test]
    fn test_step9_6_none_pane_id_uses_independent_correlation_bucket() {
        let mut pipeline = WatchdogPipeline::default();
        let ctx = WatchdogClassificationContext::default();
        let t0 = 1_766_100_000_000;

        let mut ev_none_1 = make_event(
            "e-none-1",
            "sess-96",
            "ignored",
            Some("cmd_alpha"),
            WatchdogTerminationKind::NonZeroExit { code: 2 },
            "alpha failed",
            t0,
        );
        ev_none_1.pane_id = None;
        ev_none_1.terminal_id = String::new();

        let mut ev_pane_empty = make_event(
            "e-empty",
            "sess-96",
            "",
            Some("cmd_beta"),
            WatchdogTerminationKind::NonZeroExit { code: 3 },
            "beta failed",
            t0 + 1_000,
        );
        ev_pane_empty.pane_id = Some(String::new());

        let mut ev_pane_named = make_event(
            "e-named",
            "sess-96",
            "pane-1",
            Some("cmd_gamma"),
            WatchdogTerminationKind::NonZeroExit { code: 4 },
            "gamma failed",
            t0 + 2_000,
        );
        ev_pane_named.pane_id = Some("pane-1".to_string());

        let mut ev_none_2 = make_event(
            "e-none-2",
            "sess-96",
            "ignored",
            Some("cmd_delta"),
            WatchdogTerminationKind::NonZeroExit { code: 5 },
            "delta failed",
            t0 + 3_000,
        );
        ev_none_2.pane_id = None;
        ev_none_2.terminal_id = String::new();

        let o1 = pipeline.process(&ev_none_1, &ctx);
        let o_empty = pipeline.process(&ev_pane_empty, &ctx);
        let o_named = pipeline.process(&ev_pane_named, &ctx);
        let o2 = pipeline.process(&ev_none_2, &ctx);

        let c1 = o1.correlation_cluster.unwrap();
        let c_empty = o_empty.correlation_cluster.unwrap();
        let c_named = o_named.correlation_cluster.unwrap();
        let c2 = o2.correlation_cluster.unwrap();

        // None, Some(""), and Some("pane-1") are strictly separate buckets.
        assert_ne!(c_empty.cluster_id, c1.cluster_id);
        assert_ne!(c_named.cluster_id, c1.cluster_id);
        assert_ne!(c_named.cluster_id, c_empty.cluster_id);
        // Second None event correlates with first None event via SamePaneFailureCascade.
        assert_eq!(c2.cluster_id, c1.cluster_id);
        assert!(c2.evidences.iter().any(|e| e.kind
            == WatchdogCorrelationKind::SamePaneFailureCascade
            && e.pane_id.is_none()));
    }
}
