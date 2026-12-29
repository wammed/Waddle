use crate::agent::context::{
    assemble_agent_context, resolve_model_context_info_or_fallback, AgentContextInput,
    AgentStepLogContext, AgentStepSummaryContext, DEFAULT_AGENT_SAFETY_POLICY_PROMPT,
};
use crate::agent::request_analysis::{RequestAnalysisResult, RequestIntent};
use crate::agent::types::{
    AgentModelRouting, AgentSafeCommand, EvaluatedAgentCommand, ModelTarget, OrchestratorStage,
    Phase4ExecutionGate, SubagentInput, SubagentRole, UntrustedDataEnvelope,
    DEFAULT_MAX_STEPS_PER_RUN,
};
use crate::ai_backend::budget::BudgetAllocation;
use crate::ai_backend::capabilities::{
    execute_structured_with_capabilities_and_validator, PipelineExecutionMode, ToolExpectation,
};
use crate::ai_backend::error::{AiBackendError, AiResult};
use crate::ai_backend::types::{BackendCapabilities, ChatCompletionRequest, ResponseFormat};
use crate::ai_backend::{AiBackend, CapabilityRegistry, MODEL_SWITCH_HINT};
use crate::history_store::AiHistoryContext;
use crate::secret_masker::mask_all;
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

/// Hard upper bound for configurable per-run step limits (§7.3 forbids unlimited runs).
pub const MAX_CONFIGURABLE_STEPS_PER_RUN: u32 = 50;

/// Lifecycle state of a task plan or individual plan step (§7.3, Step 4.2).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PlanStatus {
    Pending,
    Running,
    Completed,
    Failed,
    Stopped,
}

/// Lifecycle state of an individual step within a `TaskPlan`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PlanStepStatus {
    Pending,
    Running,
    Completed,
    Failed,
    Stopped,
}

/// Pre-execution Step 1.8 safety gate summary for a planned step (§19).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PlannedStepGate {
    /// Step proposes no shell commands.
    NoCommandExecution,
    /// All candidate commands passed Step 1.8 `AgentSafe` (read-only). Not executed in Step 4.2.
    AllowedAgentSafe,
    /// At least one command requires `AgentReview` approval (and none are `AgentBlock`).
    RequiresApprovalNotExecuted,
    /// At least one command is `AgentBlock`; step cannot be executed.
    BlockedByPolicy,
}

/// Explicit reason when a `TaskPlan` enters `PlanStatus::Stopped` (§7.3).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum PlanStopReason {
    StepLimitExceeded {
        actual_steps: usize,
        max_steps: u32,
    },
    StepTimeout {
        step_index: u32,
        timeout_secs: u64,
        started_at_ms: i64,
        via: String,
    },
    ApprovalRequired {
        step_index: u32,
    },
    BlockedByPolicy {
        step_index: u32,
        reason: String,
    },
    ReplanLimitExceeded {
        replans: u32,
        max_replans: u32,
    },
    Failed {
        reason: String,
    },
    UserCancelled,
}

/// §7.3 Autopilot basic-loop decision representation for Step 4.6 / 4.7 connection.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "decision", rename_all = "snake_case")]
pub enum PlanLoopDecision {
    Continue,
    Replan { reason: String },
    Stop { reason: PlanStopReason },
}

/// Step-limit enforcement metadata attached to every `TaskPlan` (§7.3).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StepLimitCheck {
    pub max_steps: u32,
    pub actual_steps: usize,
    pub exceeded: bool,
}

/// Single step in a structured `TaskPlan`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PlannedStep {
    pub step_index: u32,
    pub role: SubagentRole,
    pub objective: String,
    #[serde(default)]
    pub inputs: Vec<String>,
    pub expected_output: String,
    #[serde(default)]
    pub evaluated_commands: Vec<EvaluatedAgentCommand>,
    pub gate: PlannedStepGate,
    pub status: PlanStepStatus,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub gate_note: Option<String>,
}

impl PlannedStep {
    /// Returns only commands verified as `AgentSafe` by Step 1.8 for `workspace_root`, returning
    /// empty if the step itself requires approval or is blocked.
    pub fn agent_safe_commands_for_workspace(
        &self,
        workspace_root: Option<&Path>,
    ) -> Vec<AgentSafeCommand> {
        if self.requires_approval() || self.is_blocked() {
            return Vec::new();
        }
        self.evaluated_commands
            .iter()
            .cloned()
            .filter_map(|cmd| cmd.into_agent_safe_for_workspace(workspace_root))
            .collect()
    }

    /// Returns only commands verified as `AgentSafe` by Step 1.8 without a workspace exemption.
    pub fn agent_safe_commands(&self) -> Vec<AgentSafeCommand> {
        self.agent_safe_commands_for_workspace(None)
    }

    pub fn requires_approval(&self) -> bool {
        self.gate == PlannedStepGate::RequiresApprovalNotExecuted
    }

    pub fn is_blocked(&self) -> bool {
        self.gate == PlannedStepGate::BlockedByPolicy
    }

    /// Converts this step into a `SubagentInput` contract for Step 4.3–4.6 delegation.
    pub fn to_subagent_input(
        &self,
        delegation_id: impl Into<String>,
        run_id: impl Into<String>,
        session_id: impl Into<String>,
        pane_id: Option<String>,
        workspace_root: Option<String>,
        untrusted_context: Option<UntrustedDataEnvelope>,
    ) -> SubagentInput {
        let mut constraints = self.inputs.clone();
        constraints.push(format!("expected_output: {}", self.expected_output));
        if let Some(note) = &self.gate_note {
            constraints.push(format!("policy_gate: {note}"));
        }

        SubagentInput {
            delegation_id: delegation_id.into(),
            run_id: run_id.into(),
            step_index: self.step_index,
            role: self.role,
            objective: self.objective.clone(),
            session_id: session_id.into(),
            pane_id,
            workspace_root,
            constraints,
            untrusted_context,
        }
    }
}

/// Full multi-step execution plan created by Step 4.2 Task Planner.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TaskPlan {
    pub revision: u32,
    pub goal_summary: String,
    pub status: PlanStatus,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stop_reason: Option<PlanStopReason>,
    pub step_limit: StepLimitCheck,
    /// Full sequence of steps emitted by the planner (never truncated even when `step_limit.exceeded`).
    pub steps: Vec<PlannedStep>,
}

impl TaskPlan {
    /// Returns true only if the plan is `Pending`, non-empty, and respects bounded step limits.
    pub fn can_start_delegation(&self) -> bool {
        self.status == PlanStatus::Pending
            && !self.step_limit.exceeded
            && self.step_limit.max_steps > 0
            && self.step_limit.max_steps <= MAX_CONFIGURABLE_STEPS_PER_RUN
            && !self.steps.is_empty()
            && self.steps.len() <= self.step_limit.max_steps as usize
    }

    pub fn has_review_required_steps(&self) -> bool {
        self.steps.iter().any(PlannedStep::requires_approval)
    }

    pub fn has_blocked_steps(&self) -> bool {
        self.steps.iter().any(PlannedStep::is_blocked)
    }

    pub fn mark_running(&mut self) -> Result<(), String> {
        if !self.can_start_delegation() {
            return Err(
                "cannot start a plan that is not Pending or exceeds step limit".to_string(),
            );
        }
        self.status = PlanStatus::Running;
        Ok(())
    }

    pub fn mark_completed(&mut self) {
        self.status = PlanStatus::Completed;
        self.stop_reason = None;
    }

    pub fn mark_failed(&mut self, reason: impl Into<String>) {
        self.status = PlanStatus::Failed;
        self.stop_reason = Some(PlanStopReason::Failed {
            reason: reason.into(),
        });
    }

    pub fn mark_stopped(&mut self, reason: PlanStopReason) {
        self.status = PlanStatus::Stopped;
        self.stop_reason = Some(reason);
    }
}

/// Raw structured step schema deserialized from AI model output before Step 1.8 gate enrichment.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TaskPlanModelStep {
    pub role: SubagentRole,
    pub objective: String,
    #[serde(default)]
    pub inputs: Vec<String>,
    pub expected_output: String,
    #[serde(default)]
    pub candidate_commands: Vec<String>,
}

/// Raw structured plan schema deserialized from AI model output.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TaskPlanModelOutput {
    pub goal_summary: String,
    pub steps: Vec<TaskPlanModelStep>,
}

/// Input to Step 4.2 Task Planner.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TaskPlannerInput {
    pub user_request: String,
    pub analysis: RequestAnalysisResult,
    pub session_id: String,
    pub pane_id: Option<String>,
    pub workspace_root: Option<String>,
    pub cwd: Option<String>,
    pub shell: Option<String>,
    pub git_branch: Option<String>,
    pub project_rules: Option<String>,
    pub history_context: Option<AiHistoryContext>,
    pub recent_step_logs: Vec<AgentStepLogContext>,
    pub older_step_summaries: Vec<AgentStepSummaryContext>,
    /// Maximum steps permitted per run (§7.3 default: 20; cannot be 0 / unlimited).
    pub max_steps_per_run: u32,
    pub revision: u32,
    pub allow_file_creation: bool,
    pub allow_tee: bool,
    pub locale: crate::messages::Locale,
}

impl TaskPlannerInput {
    pub fn from_analysis(
        user_request: impl Into<String>,
        analysis: RequestAnalysisResult,
        session_id: impl Into<String>,
    ) -> Self {
        Self {
            user_request: user_request.into(),
            analysis,
            session_id: session_id.into(),
            pane_id: None,
            workspace_root: None,
            cwd: None,
            shell: None,
            git_branch: None,
            project_rules: None,
            history_context: None,
            recent_step_logs: Vec::new(),
            older_step_summaries: Vec::new(),
            max_steps_per_run: DEFAULT_MAX_STEPS_PER_RUN,
            revision: 1,
            allow_file_creation: false,
            allow_tee: false,
            locale: crate::messages::Locale::En,
        }
    }
}

/// Result returned by Step 4.2 Task Planner.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TaskPlanResult {
    pub stage: OrchestratorStage,
    pub model_used: ModelTarget,
    pub plan: TaskPlan,
    pub execution_mode: PipelineExecutionMode,
    pub effective_capabilities: BackendCapabilities,
    pub budget_allocation: BudgetAllocation,
}

/// Validates schema and semantic invariants on `TaskPlanModelOutput`.
/// Note: step counts > `max_steps_per_run` are NOT rejected as malformed here so they can be
/// preserved without truncation and explicitly flagged as `StepLimitExceeded` per Step 4.2.
pub fn validate_task_plan_model_output(output: &TaskPlanModelOutput) -> Result<(), String> {
    let summary = output.goal_summary.trim();
    if summary.is_empty() {
        return Err("goal_summary must not be empty".to_string());
    }
    if summary.len() > 2000 {
        return Err("goal_summary exceeds 2000 bytes limit".to_string());
    }
    if output.steps.is_empty() {
        return Err("task plan must contain at least one step".to_string());
    }

    for (idx, step) in output.steps.iter().enumerate() {
        let step_num = idx + 1;
        if step.objective.trim().is_empty() {
            return Err(format!("step {step_num} objective must not be empty"));
        }
        if step.expected_output.trim().is_empty() {
            return Err(format!("step {step_num} expected_output must not be empty"));
        }
        if step.inputs.iter().any(|item| item.trim().is_empty()) {
            return Err(format!(
                "step {step_num} inputs must not contain empty items"
            ));
        }
        if step
            .candidate_commands
            .iter()
            .any(|cmd| cmd.trim().is_empty())
        {
            return Err(format!(
                "step {step_num} candidate_commands must not contain empty items"
            ));
        }
    }

    Ok(())
}

/// JSON Schema describing `TaskPlanModelOutput` for native Structured Output and text fallback.
pub fn task_plan_json_schema() -> serde_json::Value {
    serde_json::json!({
        "type": "object",
        "additionalProperties": false,
        "required": ["goal_summary", "steps"],
        "properties": {
            "goal_summary": {
                "type": "string",
                "minLength": 1
            },
            "steps": {
                "type": "array",
                "minItems": 1,
                "items": {
                    "type": "object",
                    "additionalProperties": false,
                    "required": [
                        "role",
                        "objective",
                        "inputs",
                        "expected_output",
                        "candidate_commands"
                    ],
                    "properties": {
                        "role": {
                            "type": "string",
                            "enum": ["investigation", "analysis", "execution", "review"]
                        },
                        "objective": { "type": "string", "minLength": 1 },
                        "inputs": { "type": "array", "items": { "type": "string" } },
                        "expected_output": { "type": "string", "minLength": 1 },
                        "candidate_commands": { "type": "array", "items": { "type": "string" } }
                    }
                }
            }
        }
    })
}

const MAX_ANALYSIS_SUMMARY_CHARS: usize = 240;
const MAX_MISSING_ITEM_CHARS: usize = 80;
const MAX_MISSING_ITEMS_SHOWN: usize = 8;

fn truncate_chars_with_ellipsis(input: &str, max_chars: usize) -> String {
    let mut chars = input.chars();
    let collected: String = chars.by_ref().take(max_chars).collect();
    if chars.next().is_some() {
        format!("{collected}...")
    } else {
        collected
    }
}

fn format_request_intent(intent: RequestIntent) -> &'static str {
    match intent {
        RequestIntent::Investigate => "investigate",
        RequestIntent::Analyze => "analyze",
        RequestIntent::ExecuteTask => "execute_task",
        RequestIntent::Review => "review",
        RequestIntent::DirectAnswer => "direct_answer",
        RequestIntent::ClarificationNeeded => "clarification_needed",
    }
}

fn format_missing_information(items: &[String]) -> String {
    if items.is_empty() {
        return "(none)".to_string();
    }
    let mut formatted: Vec<String> = items
        .iter()
        .take(MAX_MISSING_ITEMS_SHOWN)
        .map(|item| {
            format!(
                "\"{}\"",
                truncate_chars_with_ellipsis(item, MAX_MISSING_ITEM_CHARS)
            )
        })
        .collect();
    if items.len() > MAX_MISSING_ITEMS_SHOWN {
        formatted.push(format!(
            "... (+{} more)",
            items.len() - MAX_MISSING_ITEMS_SHOWN
        ));
    }
    formatted.join(", ")
}

fn format_non_plannable_analysis_reason(analysis: &RequestAnalysisResult) -> String {
    let out = &analysis.analysis;
    let summary = truncate_chars_with_ellipsis(&out.summary, MAX_ANALYSIS_SUMMARY_CHARS);
    let missing = format_missing_information(&out.extracted_entities.missing_information);

    if out.intent == RequestIntent::ClarificationNeeded {
        format!(
            "request analysis indicates clarification is required before planning. \
             Model summary: \"{summary}\" Missing information: {missing}"
        )
    } else {
        let intent_str = format_request_intent(out.intent);
        let can_proceed = out.can_proceed_to_planning;
        format!(
            "request analysis did not approve proceeding to planning \
             (intent: {intent_str}, can_proceed_to_planning: {can_proceed}). \
             Model summary: \"{summary}\" Missing information: {missing} — {MODEL_SWITCH_HINT}"
        )
    }
}

/// Creates a structured multi-step `TaskPlan` from Step 4.1 `RequestAnalysisResult` (§7.1, §7.3, §19):
/// - Rejects non-plannable requests (`ClarificationNeeded` / empty request) and invalid step limits (0 or > hard cap)
/// - Applies Decision 2 context entry point (5 metadata + 2 outputs, 2 raw steps, 65% / 8192 token budget)
/// - Enforces Step 3.5 capability three-state + text fallback and Step 3.1 sanitization + schema validation
/// - Pre-evaluates all candidate commands via Step 1.8 `evaluate_phase4_command_gate` without executing any command
/// - Enforces §7.3 step limit (default 20) without truncating oversized plans (`PlanStatus::Stopped` + `StepLimitExceeded`).
pub async fn create_task_plan(
    backend: &dyn AiBackend,
    registry: &CapabilityRegistry,
    routing: &AgentModelRouting,
    input: &TaskPlannerInput,
) -> AiResult<TaskPlanResult> {
    let trimmed_request = input.user_request.trim();
    if trimmed_request.is_empty() {
        return Err(AiBackendError::InvalidRequest {
            reason: "user request must not be empty".to_string(),
        });
    }
    if !input.analysis.can_proceed_to_task_planning() {
        return Err(AiBackendError::InvalidRequest {
            reason: format_non_plannable_analysis_reason(&input.analysis),
        });
    }
    if input.max_steps_per_run == 0 || input.max_steps_per_run > MAX_CONFIGURABLE_STEPS_PER_RUN {
        return Err(AiBackendError::InvalidRequest {
            reason: format!(
                "max_steps_per_run must be within 1..={MAX_CONFIGURABLE_STEPS_PER_RUN} (unlimited runs are forbidden)"
            ),
        });
    }

    let model_target = routing.resolve_for_orchestrator().clone();
    if model_target.backend != backend.kind() {
        return Err(AiBackendError::InvalidRequest {
            reason: format!(
                "model routing backend '{}' does not match supplied backend '{}'",
                model_target.backend,
                backend.kind()
            ),
        });
    }
    if model_target.model.trim().is_empty() {
        return Err(AiBackendError::InvalidRequest {
            reason: "orchestrator model name must not be empty".to_string(),
        });
    }

    let context_info =
        resolve_model_context_info_or_fallback(backend, registry, &model_target.model).await?;

    let masked_request = mask_all(trimmed_request).masked_text;
    let analysis_summary = serde_json::json!({
        "user_request": masked_request,
        "intent": input.analysis.analysis.intent,
        "complexity": input.analysis.analysis.complexity,
        "summary": input.analysis.analysis.summary,
        "extracted_entities": input.analysis.analysis.extracted_entities,
        "recommended_subagents": input.analysis.analysis.recommended_subagents,
        "requires_command_execution": input.analysis.analysis.requires_command_execution,
    });

    let task_instruction = format!(
        "Task: Create a structured multi-step Task Plan (Phase 4 Step 4.2) within a strict limit of {} steps.\n\
         Assign each step a Subagent role (investigation, analysis, execution, review), clear objective, \
         inputs, expected_output, and any candidate_commands (do NOT execute commands).\n\
         Return ONLY a single JSON object matching the 'task_plan' schema.\n\n\
         Request Analysis JSON:\n{}",
        input.max_steps_per_run,
        serde_json::to_string(&analysis_summary).unwrap_or_else(|_| "{}".to_string())
    );

    let ctx_input = AgentContextInput {
        safety_policy_prompt: DEFAULT_AGENT_SAFETY_POLICY_PROMPT.to_string(),
        task_instruction,
        session_id: input.session_id.clone(),
        pane_id: input.pane_id.clone(),
        workspace_root: input.workspace_root.clone(),
        cwd: input.cwd.clone(),
        shell: input.shell.clone(),
        git_branch: input.git_branch.clone(),
        project_rules: input.project_rules.clone(),
        history_context: input.history_context.clone(),
        recent_step_logs: input.recent_step_logs.clone(),
        older_step_summaries: input.older_step_summaries.clone(),
    };

    let assembled = assemble_agent_context(&ctx_input, &context_info);

    let mut req = ChatCompletionRequest::new(model_target.model.clone(), assembled.messages);
    req.temperature = Some(0.1);
    req.response_format = Some(ResponseFormat::JsonSchema {
        name: "task_plan".to_string(),
        description: Some(
            "Structured multi-step execution plan for Waddle Orchestrator Step 4.2".to_string(),
        ),
        schema: task_plan_json_schema(),
        strict: true,
    });

    let pipeline_result = execute_structured_with_capabilities_and_validator(
        backend,
        registry,
        req,
        ToolExpectation::Optional,
        validate_task_plan_model_output,
    )
    .await?;

    let model_plan = pipeline_result.validated.value;
    let workspace_path = input
        .workspace_root
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(PathBuf::from);

    let cwd_path = input
        .cwd
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(PathBuf::from);
    let norm_ctx = crate::agent_review::normalization::AgentNormalizationContext::with_workspace_and_cwd_paths(
        workspace_path.as_deref(),
        cwd_path.as_deref().or(workspace_path.as_deref()),
        false,
    )
    .with_file_write_policy(input.allow_file_creation, input.allow_tee)
    .with_home_dir(dirs::home_dir())
    .with_locale(input.locale);

    let actual_steps = model_plan.steps.len();
    let exceeded = actual_steps > input.max_steps_per_run as usize;

    let steps: Vec<PlannedStep> = model_plan
        .steps
        .into_iter()
        .enumerate()
        .map(|(idx, raw_step)| {
            let evaluated_commands: Vec<EvaluatedAgentCommand> = raw_step
                .candidate_commands
                .iter()
                .map(|cmd| {
                    crate::agent::types::evaluate_phase4_command_gate_with_context(cmd, &norm_ctx)
                })
                .collect();

            let (gate, gate_note) = classify_step_gate(&evaluated_commands);
            let status = if exceeded {
                PlanStepStatus::Stopped
            } else {
                PlanStepStatus::Pending
            };

            PlannedStep {
                step_index: (idx + 1) as u32,
                role: raw_step.role,
                objective: raw_step.objective.trim().to_string(),
                inputs: raw_step.inputs,
                expected_output: raw_step.expected_output.trim().to_string(),
                evaluated_commands,
                gate,
                status,
                gate_note,
            }
        })
        .collect();

    let (status, stop_reason) = if exceeded {
        (
            PlanStatus::Stopped,
            Some(PlanStopReason::StepLimitExceeded {
                actual_steps,
                max_steps: input.max_steps_per_run,
            }),
        )
    } else {
        (PlanStatus::Pending, None)
    };

    let plan = TaskPlan {
        revision: input.revision.max(1),
        goal_summary: model_plan.goal_summary.trim().to_string(),
        status,
        stop_reason,
        step_limit: StepLimitCheck {
            max_steps: input.max_steps_per_run,
            actual_steps,
            exceeded,
        },
        steps,
    };

    Ok(TaskPlanResult {
        stage: OrchestratorStage::TaskPlanning,
        model_used: model_target,
        plan,
        execution_mode: pipeline_result.execution_mode,
        effective_capabilities: pipeline_result.effective_capabilities,
        budget_allocation: assembled.budget_allocation,
    })
}

pub(crate) fn classify_step_gate(
    evaluated: &[EvaluatedAgentCommand],
) -> (PlannedStepGate, Option<String>) {
    if evaluated.is_empty() {
        return (PlannedStepGate::NoCommandExecution, None);
    }

    if let Some(blocked) = evaluated
        .iter()
        .find(|c| c.gate == Phase4ExecutionGate::Blocked)
    {
        return (
            PlannedStepGate::BlockedByPolicy,
            Some(format!(
                "Execution forbidden (AgentBlock): {}",
                blocked.evaluation.reason
            )),
        );
    }

    if let Some(review) = evaluated
        .iter()
        .find(|c| c.gate == Phase4ExecutionGate::RequiresApprovalNotExecuted)
    {
        return (
            PlannedStepGate::RequiresApprovalNotExecuted,
            Some(format!(
                "User approval required (AgentReview; not executed before Phase 6): {}",
                review.evaluation.reason
            )),
        );
    }

    (
        PlannedStepGate::AllowedAgentSafe,
        Some("All candidate commands verified AgentSafe (read-only)".to_string()),
    )
}
