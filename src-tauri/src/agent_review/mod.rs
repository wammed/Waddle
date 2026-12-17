//! Phase 6: AgentReview & Execution Policy module.
//!
//! Step 6.1 establishes the strict step-scoped approval model, deterministic
//! state machine (`Pending -> ApprovedNotExecuted -> Consumed | Denied | TimedOut`),
//! single-use non-deserializable `ApprovalTicket`, structured side-effect summary
//! for future Step 6.6 UI, Phase 4 `RequiresApprovalNotExecuted` extraction boundary,
//! and audit-log vocabulary mapping (`D-A3`, `D-B4`).
//!
//! No real command execution or approval UI is implemented in Step 6.1.

pub mod approval;

pub use approval::{
    assess_command_side_effects, extract_approval_requests_from_aggregated_run,
    extract_approval_requests_from_delegation, sha256_hex, ApprovalDisplayInfo, ApprovalModelError,
    ApprovalRegistry, ApprovalRequest, ApprovalRequestParams, ApprovalState, ApprovalTicket,
    AuditApprovalVocabulary, Phase4ApprovalExtraction, Phase4BlockedCommandNotice,
    SideEffectCategory, SideEffectRiskLevel, SideEffectSummary, DEFAULT_APPROVAL_TIMEOUT_MS,
    MAX_APPROVAL_TIMEOUT_MS,
};
