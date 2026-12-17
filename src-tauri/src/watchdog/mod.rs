//! Phase 5: Watchdog module.
//!
//! Step 5.1 establishes the normalized event source types and Phase 7 Execution Engine
//! ingestion boundaries without implementing detection rules (Step 5.2), deduplication
//! windows (Step 5.3), AI diagnosis requests (Step 5.4), UI notifications (Phase 8),
//! or audit-log wiring (Phase 6/7).

pub mod events;

pub use events::{
    NoopWatchdogEventSink, WatchdogCommandEvent, WatchdogEventSink, WatchdogEventSourceKind,
    WatchdogExclusionConfigSlot, WatchdogExclusionMode, WatchdogIngressStatus,
    WatchdogServerHealthEvidence, WatchdogTerminationKind,
};
