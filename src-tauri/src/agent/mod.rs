pub mod analysis;
pub mod approval_gate;
pub mod cancellation;
pub mod context;
pub mod delegation;
pub mod execution_context;
pub mod investigation;
pub mod plan_manager;
pub mod process_supervisor;
pub mod request_analysis;
pub mod result_aggregation;
pub mod review;
pub mod run_registry;
pub mod run_state;
pub mod run_wiring;
pub mod task_planner;
pub mod types;

#[cfg(test)]
mod runtime_tests;
#[cfg(test)]
mod tests;

pub use analysis::{
    analysis_json_schema, clean_and_mask_terminal_output, compress_head_tail_for_budget,
    run_analysis, serialize_untrusted_json_escaped, validate_analysis_output, AnalysisEvidenceItem,
    AnalysisInput, AnalysisModelOutput, AnalysisResult, CompressedArtifactReport,
    CompressionMetadata, TerminalOutputEntry,
};

pub use approval_gate::{
    ApprovalGate, ApprovalGateError, ApprovalGateReadiness, ApprovalStepBinding,
    ApprovalSubmissionSpec,
};
pub use cancellation::{
    cancel_run, finalize_user_interrupt_cancel, CancelRunError, CancelRunOutcome,
};
pub use context::{
    assemble_agent_context, load_history_context_for_agent, resolve_model_context_info_or_fallback,
    AgentContextInput, AgentStepLogContext, AgentStepSummaryContext, AssembledAgentContext,
    DEFAULT_AGENT_SAFETY_POLICY_PROMPT,
};
pub use delegation::{
    run_delegation, AiBackendDelegationDriver, DelegatedStepRecord, DelegatedSubagentOutcome,
    DelegationConfig, DelegationDriver, DelegationInput, DelegationResult, DelegationRunContext,
    DEFAULT_MAX_REPLANS_PER_RUN, MAX_CONFIGURABLE_REPLANS_PER_RUN,
    MAX_CONFIGURABLE_STEP_TIMEOUT_SECS,
};
pub use execution_context::{
    apply_result_with_shell_exit, is_unexpected_shell_exit, wait_for_shell_exit,
    AgentExecutionContext, BoundAgentSafeExecutor, ExecutionContextError, ExecutionContextRegistry,
    ExecutionContextState, HandedOffSession, HandoffOutcome,
};
pub use investigation::{
    investigation_json_schema, run_investigation, validate_investigation_output,
    AgentSafeCommandExecutor, CollectedReadOnlyArtifact, InvestigationEvidenceItem,
    InvestigationInput, InvestigationModelOutput, InvestigationResult,
    MAX_INVESTIGATION_DIR_ENTRIES, MAX_INVESTIGATION_EXCERPT_CHARS, MAX_INVESTIGATION_FILE_BYTES,
};
pub use plan_manager::{
    approval_required_step_indices, blocked_step_indices, derive_planning_transition,
    map_command_state_to_plan_step_status, map_plan_step_status_to_command_state,
    validate_plan_for_run, ManagedTaskPlan, NextStepResolution, PlanApprovalRequirement,
    PlanBindingError,
};
pub use process_supervisor::{
    apply_command_result_to_run, classify_command_end, Osc133Event, Osc133Parser, Osc133Segment,
    ProcessSupervisor, SupervisorAgentSafeExecutor, SupervisorError, DEFAULT_INTERRUPT_GRACE_SECS,
};
pub use request_analysis::{
    analyze_request, request_analysis_json_schema, validate_request_analysis_output,
    ExtractedRequestInfo, RequestAnalysisInput, RequestAnalysisOutput, RequestAnalysisResult,
    RequestIntent, TaskComplexity,
};
pub use result_aggregation::{
    aggregate_delegation_result, AggregatedAnalysisSnapshot, AggregatedEvidenceItem,
    AggregatedExecutionStatus, AggregatedInvestigationSnapshot, AggregatedOutcomeStatus,
    AggregatedPlanRevision, AggregatedReviewSnapshot, AggregatedRunResult,
    AggregatedSlidingWindowHistory, AggregatedStepRecord, AggregatedTruncationSummary,
    AggregatedUncertaintyItem, SlidingWindowAuthorityRule, SlidingWindowCompressedSummaryEntry,
    SlidingWindowRawLogEntry, SlidingWindowStepView, SlidingWindowSummaryOrigin,
    TruncatedArtifactNotice, UNTRUSTED_TRUST_LEVEL,
};
pub use review::{
    map_verdict_to_loop_decision, review_json_schema, run_review, validate_review_output,
    DiscrepancyCategory, ReviewDiscrepancy, ReviewEvidenceItem, ReviewInput, ReviewModelOutput,
    ReviewResult, ReviewVerdict,
};
pub use run_registry::{
    AgentCancelRunResponse, AgentRunEventPayload, AgentRunHandle, AgentRunRegistry,
    AgentRunSnapshot, AgentRunStepSnapshot, AgentStartRunRequest, AgentStartRunResponse,
    MilestoneEventSink, RunDriverSource, RunRegistryError, EVENT_AGENT_RUN_AWAITING_APPROVAL,
    EVENT_AGENT_RUN_COMPLETED, EVENT_AGENT_RUN_FAILED, MAX_RETAINED_AGENT_RUNS,
};
pub use run_state::{
    check_approvals_ready, map_aggregated_outcome, map_delegation_result, map_plan_stop_reason,
    AgentRun, AgentRunState, RunInconsistencyKind, RunLimitKind, RunStateError, RunStopMapping,
    RunTimeoutKind, RunTransitionReason, RunTransitionRecord,
};
pub use run_wiring::{
    build_non_executed_step_outcome, cancel_wired_run, handoff_wired_run,
    offset_replan_step_indices, resume_wired_run_after_approvals, start_wired_run,
    NonExecutedCommandOutcome, NonExecutedStepInput, RunExecutionOutcome, RunRuntimeHandles,
    RunStartOutcome, RunWiringError,
};
pub use task_planner::{
    create_task_plan, task_plan_json_schema, validate_task_plan_model_output, PlanLoopDecision,
    PlanStatus, PlanStepStatus, PlanStopReason, PlannedStep, PlannedStepGate, StepLimitCheck,
    TaskPlan, TaskPlanModelOutput, TaskPlanModelStep, TaskPlanResult, TaskPlannerInput,
    MAX_CONFIGURABLE_STEPS_PER_RUN,
};
pub use types::{
    evaluate_phase4_command_gate, AgentModelRouting, AgentSafeCommand, EvaluatedAgentCommand,
    ModelTarget, OrchestratorStage, Phase4ExecutionGate, SubagentInput, SubagentModelOverrides,
    SubagentOutput, SubagentRole, SubagentStatus, UntrustedDataEnvelope, UntrustedDataSource,
    AGENT_SLIDING_WINDOW_RAW_STEPS, DEFAULT_MAX_STEPS_PER_RUN, DEFAULT_STEP_TIMEOUT_SECS,
};
