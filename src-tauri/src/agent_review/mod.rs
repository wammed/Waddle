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
pub mod argv_schema;
pub mod block_policy;
pub mod git_isolation;
pub mod normalization;

pub use approval::{
    assess_command_side_effects, extract_approval_requests_from_aggregated_run,
    extract_approval_requests_from_delegation, record_phase4_outcome_audit,
    record_pipeline_auto_audit, sha256_hex, AgentApprovalSnapshot, AgentApprovalSubmitResult,
    AgentBlockedDisplayNotice, ApprovalDisplayInfo, ApprovalModelError, ApprovalRegistry,
    ApprovalRequest, ApprovalRequestParams, ApprovalState, ApprovalTicket, AuditApprovalVocabulary,
    Phase4ApprovalExtraction, Phase4BlockedCommandNotice, Phase7ApprovedExecutionPermit,
    SideEffectCategory, SideEffectRiskLevel, SideEffectSummary, DEFAULT_APPROVAL_TIMEOUT_MS,
    MAX_APPROVAL_TIMEOUT_MS,
};
pub use argv_schema::{validate_command_argv_schema, CommandArgvSchemaDoc, ALLOWLIST_ARGV_SCHEMAS};
pub use block_policy::{
    classify_block_pattern, inspect_build_or_test_command, is_safe_build_artifact_target,
    AgentBlockCategory, AgentBlockClassification, BuildTestArtifactInspection,
};
pub use git_isolation::{
    build_isolated_git_env_for_workspace, inspect_git_config_text, is_dangerous_git_config_key,
    verify_git_repo_isolation, AGENT_GIT_ISOLATION_ENV,
};
pub use normalization::{
    args_contain_path_candidates, build_normalized_command_string, check_cwd_lexical_boundary,
    check_lexical_d_p0_08_block_targets, check_workspace_paths_d_p0_08,
    check_workspace_paths_d_p0_08_with_cwd, evaluate_workspace_boundary, is_virtual_fs_path,
    matches_sensitive_credential_path, normalize_allowlisted_executable, pin_any_executable,
    read_verified_workspace_directory_nofollow, read_verified_workspace_file_nofollow,
    verify_any_executable_unchanged, verify_executable_unchanged, verify_path_records_unchanged,
    verify_workspace_boundary_unchanged, AgentNormalizationContext, BoundaryDecision, CwdAnchor,
    EntityIdentity, ExecutableIntegrityPin, ExecutableNormalizationError,
    ExecutableResolutionConfig, NormalizedExecutable, PathNormalizationError, VerifiedDirEntry,
    VerifiedPathRecord, WorkspaceAnchor, WorkspaceBoundaryVerdict, SHELL_BUILTINS_EXCLUDED,
    TRUSTED_SYSTEM_BIN_DIRS,
};
