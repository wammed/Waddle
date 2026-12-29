use crate::agent::context::{
    assemble_agent_context, resolve_model_context_info_or_fallback, AgentContextInput,
    AgentStepLogContext, AgentStepSummaryContext, DEFAULT_AGENT_SAFETY_POLICY_PROMPT,
};
use crate::agent::types::{
    AgentModelRouting, AgentSafeCommand, EvaluatedAgentCommand, ModelTarget, OrchestratorStage,
    Phase4ExecutionGate, SubagentRole,
};
use crate::ai_backend::budget::BudgetAllocation;
use crate::ai_backend::capabilities::{
    execute_structured_with_capabilities_and_validator, PipelineExecutionMode, ToolExpectation,
};
use crate::ai_backend::error::{AiBackendError, AiResult};
use crate::ai_backend::types::{BackendCapabilities, ChatCompletionRequest, ResponseFormat};
use crate::ai_backend::{AiBackend, CapabilityRegistry};
use crate::history_store::AiHistoryContext;
use crate::secret_masker::mask_all;
use serde::{Deserialize, Serialize};
use std::path::PathBuf;

/// High-level intent classification produced by Request Analysis (§7.1, §19 Step 4.1).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RequestIntent {
    /// Gather workspace/environment information via read-only inspection.
    Investigate,
    /// Analyze existing terminal output, logs, or errors without running commands.
    Analyze,
    /// Task that may require command execution (subject to Step 1.8 / AgentReview gates).
    ExecuteTask,
    /// Verify results, configuration, or safety status.
    Review,
    /// Direct question/explanation requiring no Subagent tool/command delegation.
    DirectAnswer,
    /// Ambiguous or incomplete request requiring user clarification before planning.
    ClarificationNeeded,
}

/// Estimated planning complexity extracted during Request Analysis.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TaskComplexity {
    SingleStep,
    MultiStep,
}

/// Structured entities and constraints extracted from the user request for Task Planning (Step 4.2).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ExtractedRequestInfo {
    #[serde(default)]
    pub target_paths: Vec<String>,
    #[serde(default)]
    pub target_commands: Vec<String>,
    #[serde(default)]
    pub search_queries: Vec<String>,
    #[serde(default)]
    pub constraints: Vec<String>,
    #[serde(default)]
    pub missing_information: Vec<String>,
}

/// Strictly schema-validated structured output returned by the AI model for Step 4.1.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RequestAnalysisOutput {
    pub intent: RequestIntent,
    pub complexity: TaskComplexity,
    pub summary: String,
    pub extracted_entities: ExtractedRequestInfo,
    #[serde(default)]
    pub recommended_subagents: Vec<SubagentRole>,
    pub requires_command_execution: bool,
    pub can_proceed_to_planning: bool,
}

/// Input to Step 4.1 Request Analysis.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RequestAnalysisInput {
    pub user_request: String,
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
    pub allow_file_creation: bool,
    pub allow_tee: bool,
    pub locale: crate::messages::Locale,
}

impl RequestAnalysisInput {
    pub fn new(user_request: impl Into<String>, session_id: impl Into<String>) -> Self {
        Self {
            user_request: user_request.into(),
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
            allow_file_creation: false,
            allow_tee: false,
            locale: crate::messages::Locale::En,
        }
    }
}

/// Validated Step 4.1 Request Analysis outcome passed to Step 4.2 Task Planning.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RequestAnalysisResult {
    pub stage: OrchestratorStage,
    pub model_used: ModelTarget,
    pub analysis: RequestAnalysisOutput,
    /// Candidate commands extracted by Request Analysis, pre-evaluated by Step 1.8 `evaluate_for_agent`.
    /// No command is executed in Step 4.1; non-`AgentSafe` commands remain blocked/review-required.
    pub evaluated_commands: Vec<EvaluatedAgentCommand>,
    pub execution_mode: PipelineExecutionMode,
    pub effective_capabilities: BackendCapabilities,
    pub budget_allocation: BudgetAllocation,
}

impl RequestAnalysisResult {
    /// Returns true only when analysis succeeded and no clarification is required before Step 4.2.
    pub fn can_proceed_to_task_planning(&self) -> bool {
        self.analysis.can_proceed_to_planning
            && self.analysis.intent != RequestIntent::ClarificationNeeded
    }

    /// Returns true if any extracted command requires `AgentReview` (not executed in Phase 4).
    pub fn has_review_required_commands(&self) -> bool {
        self.evaluated_commands
            .iter()
            .any(|cmd| cmd.gate == Phase4ExecutionGate::RequiresApprovalNotExecuted)
    }

    /// Returns true if any extracted command is `AgentBlock`.
    pub fn has_blocked_commands(&self) -> bool {
        self.evaluated_commands
            .iter()
            .any(|cmd| cmd.gate == Phase4ExecutionGate::Blocked)
    }

    /// Returns only commands that passed Step 1.8 `AgentSafe` verification.
    pub fn agent_safe_commands(&self) -> Vec<AgentSafeCommand> {
        self.evaluated_commands
            .iter()
            .cloned()
            .filter_map(EvaluatedAgentCommand::into_agent_safe)
            .collect()
    }
}

/// Validates semantic invariants on deserialized `RequestAnalysisOutput`.
/// Returning `Err` causes `execute_structured_with_capabilities_and_validator` to emit `MalformedModelOutput`.
pub fn validate_request_analysis_output(output: &RequestAnalysisOutput) -> Result<(), String> {
    let summary = output.summary.trim();
    if summary.is_empty() {
        return Err("summary must not be empty".to_string());
    }
    if summary.len() > 2000 {
        return Err("summary exceeds 2000 bytes limit".to_string());
    }

    validate_non_empty_items("target_paths", &output.extracted_entities.target_paths)?;
    validate_non_empty_items(
        "target_commands",
        &output.extracted_entities.target_commands,
    )?;
    validate_non_empty_items("search_queries", &output.extracted_entities.search_queries)?;
    validate_non_empty_items("constraints", &output.extracted_entities.constraints)?;
    validate_non_empty_items(
        "missing_information",
        &output.extracted_entities.missing_information,
    )?;

    if output.intent == RequestIntent::ClarificationNeeded {
        if output.extracted_entities.missing_information.is_empty() {
            return Err(
                "clarification_needed intent requires non-empty missing_information".to_string(),
            );
        }
        if output.can_proceed_to_planning {
            return Err(
                "clarification_needed intent cannot set can_proceed_to_planning=true".to_string(),
            );
        }
    }

    if output.intent == RequestIntent::DirectAnswer && output.requires_command_execution {
        return Err("direct_answer intent cannot set requires_command_execution=true".to_string());
    }

    if matches!(
        output.intent,
        RequestIntent::Investigate
            | RequestIntent::Analyze
            | RequestIntent::ExecuteTask
            | RequestIntent::Review
    ) && output.recommended_subagents.is_empty()
    {
        return Err(
            "actionable intent requires at least one recommended_subagent role".to_string(),
        );
    }

    Ok(())
}

fn validate_non_empty_items(field: &str, items: &[String]) -> Result<(), String> {
    if items.iter().any(|item| item.trim().is_empty()) {
        return Err(format!("{field} must not contain empty items"));
    }
    Ok(())
}

/// JSON Schema describing `RequestAnalysisOutput` for native Structured Output and text fallback.
pub fn request_analysis_json_schema() -> serde_json::Value {
    serde_json::json!({
        "type": "object",
        "additionalProperties": false,
        "required": [
            "intent",
            "complexity",
            "summary",
            "extracted_entities",
            "recommended_subagents",
            "requires_command_execution",
            "can_proceed_to_planning"
        ],
        "properties": {
            "intent": {
                "type": "string",
                "enum": [
                    "investigate",
                    "analyze",
                    "execute_task",
                    "review",
                    "direct_answer",
                    "clarification_needed"
                ]
            },
            "complexity": {
                "type": "string",
                "enum": ["single_step", "multi_step"]
            },
            "summary": {
                "type": "string",
                "minLength": 1
            },
            "extracted_entities": {
                "type": "object",
                "additionalProperties": false,
                "required": [
                    "target_paths",
                    "target_commands",
                    "search_queries",
                    "constraints",
                    "missing_information"
                ],
                "properties": {
                    "target_paths": { "type": "array", "items": { "type": "string" } },
                    "target_commands": { "type": "array", "items": { "type": "string" } },
                    "search_queries": { "type": "array", "items": { "type": "string" } },
                    "constraints": { "type": "array", "items": { "type": "string" } },
                    "missing_information": { "type": "array", "items": { "type": "string" } }
                }
            },
            "recommended_subagents": {
                "type": "array",
                "items": {
                    "type": "string",
                    "enum": ["investigation", "analysis", "execution", "review"]
                }
            },
            "requires_command_execution": { "type": "boolean" },
            "can_proceed_to_planning": { "type": "boolean" }
        }
    })
}

/// Executes Step 4.1 Request Analysis through the common AI Backend I/O pipeline (§6.4, §7.1, §19):
/// - Applies Phase 2 history scope (5 metadata + 2 outputs) and §6.4 token budget (65% / 8192)
/// - Enforces Step 3.5 capability three-state + text-based fallback
/// - Enforces Step 3.1 output sanitization + strict schema validation (fails closed as `MalformedModelOutput`)
/// - Evaluates any extracted candidate commands against Step 1.8 `CommandPolicy::evaluate_for_agent`
///   without executing any OS command.
pub async fn analyze_request(
    backend: &dyn AiBackend,
    registry: &CapabilityRegistry,
    routing: &AgentModelRouting,
    input: &RequestAnalysisInput,
) -> AiResult<RequestAnalysisResult> {
    let trimmed_request = input.user_request.trim();
    if trimmed_request.is_empty() {
        return Err(AiBackendError::InvalidRequest {
            reason: "user request must not be empty".to_string(),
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
    let request_payload = serde_json::json!({ "user_request": masked_request });
    let task_instruction = format!(
        "Task: Perform Request Analysis (Phase 4 Step 4.1) on the user request below.\n\
         Classify intent and complexity, extract planning entities (target_paths, target_commands, \
         search_queries, constraints, missing_information), recommend Subagent roles, and return ONLY \
         a single JSON object matching the 'request_analysis' schema. Do not execute commands.\n\n\
         User request JSON:\n{}",
        serde_json::to_string(&request_payload).unwrap_or_else(|_| "{}".to_string())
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
        name: "request_analysis".to_string(),
        description: Some(
            "Structured classification and entity extraction for Waddle Orchestrator Step 4.1"
                .to_string(),
        ),
        schema: request_analysis_json_schema(),
        strict: true,
    });

    let pipeline_result = execute_structured_with_capabilities_and_validator(
        backend,
        registry,
        req,
        ToolExpectation::Optional,
        validate_request_analysis_output,
    )
    .await?;

    let analysis = pipeline_result.validated.value;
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

    let evaluated_commands = analysis
        .extracted_entities
        .target_commands
        .iter()
        .map(|cmd| crate::agent::types::evaluate_phase4_command_gate_with_context(cmd, &norm_ctx))
        .collect();

    Ok(RequestAnalysisResult {
        stage: OrchestratorStage::RequestAnalysis,
        model_used: model_target,
        analysis,
        evaluated_commands,
        execution_mode: pipeline_result.execution_mode,
        effective_capabilities: pipeline_result.effective_capabilities,
        budget_allocation: assembled.budget_allocation,
    })
}
