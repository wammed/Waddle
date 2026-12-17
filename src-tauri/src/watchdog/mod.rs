//! Phase 5: Watchdog module.
//!
//! Step 5.1 establishes the normalized event source types and Phase 7 Execution Engine
//! ingestion boundaries. Step 5.2 adds deterministic rule-based classification
//! (`RecordOnly` / `ExplicitDiagnosis` / `FatalPattern`), fixed command exclusions,
//! and the false-positive regression corpus without implementing deduplication windows
//! (Step 5.3), AI diagnosis requests (Step 5.4), UI notifications (Phase 8), or
//! audit-log wiring (Phase 6/7).

pub mod classifier;
pub mod corpus;
pub mod events;

pub use classifier::{
    classify_command_event, classify_command_event_default, is_fatal_signal,
    match_fixed_excluded_command, WatchdogClassification, WatchdogClassificationContext,
    WatchdogClassificationReason, WatchdogClassificationTier, WatchdogFatalPattern,
    BENIGN_SIGNAL_SIGINT, BENIGN_SIGNAL_SIGPIPE, FATAL_SIGNAL_NUMBERS, FIXED_EXCLUDED_COMMANDS,
    FIXED_EXCLUDED_TWO_WORD_COMMANDS,
};
pub use corpus::{
    build_false_positive_regression_corpus, verify_regression_corpus, WatchdogCorpusCase,
    WatchdogCorpusPolarity,
};
pub use events::{
    NoopWatchdogEventSink, WatchdogCommandEvent, WatchdogEventSink, WatchdogEventSourceKind,
    WatchdogExclusionConfigSlot, WatchdogExclusionMode, WatchdogIngressStatus,
    WatchdogServerHealthEvidence, WatchdogTerminationKind,
};
