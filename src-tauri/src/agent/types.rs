use crate::agent_review::normalization::{
    AgentNormalizationContext, CwdAnchor, NormalizedExecutable, VerifiedPathRecord, WorkspaceAnchor,
};
use crate::ai_backend::BackendKind;
use crate::command_policy::{AgentPolicyAction, AgentPolicyEvaluation, CommandPolicy};
use crate::execution_types::PolicyDecision;
use serde::{Deserialize, Serialize};
use std::path::Path;

/// Default maximum steps per Autopilot run (§7.3).
pub const DEFAULT_MAX_STEPS_PER_RUN: u32 = 20;

/// Default per-step execution timeout in seconds (§7.3).
pub const DEFAULT_STEP_TIMEOUT_SECS: u64 = 120;

/// Fixed sliding window size for raw step logs passed to the model (§7.4).
pub const AGENT_SLIDING_WINDOW_RAW_STEPS: usize = 2;

/// Processing stages executed by the Orchestrator (§7.1).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum OrchestratorStage {
    RequestAnalysis,
    TaskPlanning,
    SubagentSelection,
    Delegation,
    ResultAggregation,
    FinalResponse,
}

impl OrchestratorStage {
    /// Returns all Orchestrator stages in canonical §7.1 execution order.
    pub const fn all_in_order() -> [Self; 6] {
        [
            Self::RequestAnalysis,
            Self::TaskPlanning,
            Self::SubagentSelection,
            Self::Delegation,
            Self::ResultAggregation,
            Self::FinalResponse,
        ]
    }
}

/// Subagent specialization roles (§7.2).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SubagentRole {
    /// Information gathering and read-only inspection (Step 4.3).
    Investigation,
    /// Analysis of gathered evidence and command outputs (Step 4.4).
    Analysis,
    /// Permitted command execution via Execution Engine / AgentReview (Phase 7/9).
    Execution,
    /// Verification of result validity and safety (Step 4.5).
    Review,
}

impl SubagentRole {
    /// Returns true if the role is strictly read-only / non-mutating by design.
    pub const fn is_read_only_role(self) -> bool {
        !matches!(self, Self::Execution)
    }
}

/// Target AI backend and model identifier for Orchestrator or Subagent routing.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct ModelTarget {
    pub backend: BackendKind,
    pub model: String,
}

impl ModelTarget {
    pub fn new(backend: BackendKind, model: impl Into<String>) -> Self {
        Self {
            backend,
            model: model.into(),
        }
    }
}

/// Type-level placeholder for per-Subagent model overrides (Phase 4 Start Decision 1: Option A).
///
/// UI and config fields are deferred; in Phase 4 all roles default to `AgentModelRouting::default_model`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SubagentModelOverrides {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub investigation: Option<ModelTarget>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub analysis: Option<ModelTarget>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub execution: Option<ModelTarget>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub review: Option<ModelTarget>,
}

impl SubagentModelOverrides {
    pub fn for_role(&self, role: SubagentRole) -> Option<&ModelTarget> {
        match role {
            SubagentRole::Investigation => self.investigation.as_ref(),
            SubagentRole::Analysis => self.analysis.as_ref(),
            SubagentRole::Execution => self.execution.as_ref(),
            SubagentRole::Review => self.review.as_ref(),
        }
    }

    pub fn is_empty(&self) -> bool {
        self.investigation.is_none()
            && self.analysis.is_none()
            && self.execution.is_none()
            && self.review.is_none()
    }
}

/// Model routing configuration across Orchestrator and Subagents (§7.2, Start Decision 1: Option A).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AgentModelRouting {
    pub default_model: ModelTarget,
    #[serde(default)]
    pub role_overrides: SubagentModelOverrides,
}

impl AgentModelRouting {
    /// Creates a single-model routing configuration with no per-role overrides (Start Decision 1 default).
    pub fn single_model(backend: BackendKind, model: impl Into<String>) -> Self {
        Self {
            default_model: ModelTarget::new(backend, model),
            role_overrides: SubagentModelOverrides::default(),
        }
    }

    /// Resolves the model used by the Orchestrator stages.
    pub fn resolve_for_orchestrator(&self) -> &ModelTarget {
        &self.default_model
    }

    /// Resolves the model used for a specific Subagent role, falling back to `default_model`.
    pub fn resolve_for_role(&self, role: SubagentRole) -> &ModelTarget {
        self.role_overrides
            .for_role(role)
            .unwrap_or(&self.default_model)
    }

    /// Returns true if any per-role override is configured.
    pub fn has_role_overrides(&self) -> bool {
        !self.role_overrides.is_empty()
    }
}

/// Pre-Phase 6 execution gate outcome enforced by Step 1.8 `CommandPolicy::evaluate_for_agent` (§19).
///
/// Before Phase 6 (`AgentReview`) is completed, ONLY `AllowedAgentSafe` commands may proceed
/// toward read-only execution; `AgentReview` commands must NOT be executed and are returned
/// to the caller as approval-required outcomes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Phase4ExecutionGate {
    /// Verified `AgentSafe` (read-only within Step 1.8 strict grammar and allowlist).
    AllowedAgentSafe,
    /// Requires `AgentReview`; NOT executed in Phase 4 (§19 safety constraint).
    RequiresApprovalNotExecuted,
    /// Prohibited (`AgentBlock`); never executed.
    Blocked,
}

/// Type-safe witness that a command passed Step 1.8 `CommandPolicy::evaluate_for_agent` as `AgentSafe`.
///
/// Private fields and omission of `Deserialize` guarantee that non-`AgentSafe` commands or raw
/// JSON payloads can never be forged into `AgentSafeCommand` without passing Step 1.8 verification.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct AgentSafeCommand {
    raw_command: String,
    parsed_argv: Vec<String>,
    normalized_command: String,
    normalized_executable: Option<NormalizedExecutable>,
    workspace_anchor: Option<WorkspaceAnchor>,
    cwd_anchor: Option<CwdAnchor>,
    verified_paths: Vec<VerifiedPathRecord>,
    /// Policy decision projected once during verification (Step 9.3 Decision 3; avoids re-evaluation).
    policy_decision: PolicyDecision,
}

impl AgentSafeCommand {
    /// Evaluates `cmd` via Step 1.8 `CommandPolicy::evaluate_for_agent` and constructs
    /// `AgentSafeCommand` ONLY if the policy returns `AgentSafe` with valid `parsed_argv`.
    pub fn try_new(
        cmd: &str,
        workspace_root: Option<&Path>,
    ) -> Result<Self, Box<EvaluatedAgentCommand>> {
        let evaluated = evaluate_phase4_command_gate(cmd, workspace_root);
        evaluated
            .clone()
            .into_agent_safe_for_workspace(workspace_root)
            .ok_or_else(|| Box::new(evaluated))
    }

    /// Evaluates `cmd` against an explicit Step 6.2–6.4 `AgentNormalizationContext` (including
    /// pinned `WorkspaceAnchor` and `CwdAnchor`).
    pub fn try_new_with_context(
        cmd: &str,
        ctx: &AgentNormalizationContext<'_>,
    ) -> Result<Self, Box<EvaluatedAgentCommand>> {
        let evaluation = CommandPolicy::evaluate_execution_policy(cmd, ctx);
        let gate = match evaluation.action {
            AgentPolicyAction::AgentSafe => Phase4ExecutionGate::AllowedAgentSafe,
            AgentPolicyAction::AgentReview => Phase4ExecutionGate::RequiresApprovalNotExecuted,
            AgentPolicyAction::AgentBlock => Phase4ExecutionGate::Blocked,
        };
        let evaluated = EvaluatedAgentCommand {
            raw_command: cmd.to_string(),
            gate,
            evaluation,
        };
        evaluated
            .clone()
            .into_agent_safe_with_context(ctx)
            .ok_or_else(|| Box::new(evaluated))
    }

    pub fn as_str(&self) -> &str {
        &self.raw_command
    }

    pub fn normalized_as_str(&self) -> &str {
        &self.normalized_command
    }

    pub fn parsed_argv(&self) -> &[String] {
        &self.parsed_argv
    }

    pub fn normalized_executable(&self) -> Option<&NormalizedExecutable> {
        self.normalized_executable.as_ref()
    }

    pub fn workspace_anchor(&self) -> Option<&WorkspaceAnchor> {
        self.workspace_anchor.as_ref()
    }

    pub fn cwd_anchor(&self) -> Option<&CwdAnchor> {
        self.cwd_anchor.as_ref()
    }

    pub fn verified_paths(&self) -> &[VerifiedPathRecord] {
        &self.verified_paths
    }

    pub fn policy_decision(&self) -> &PolicyDecision {
        &self.policy_decision
    }
}

/// Command candidate paired with its Step 1.8 `AgentPolicyEvaluation` and Phase 4 gate outcome.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EvaluatedAgentCommand {
    pub raw_command: String,
    pub gate: Phase4ExecutionGate,
    pub evaluation: AgentPolicyEvaluation,
}

impl EvaluatedAgentCommand {
    /// Returns `Some(AgentSafeCommand)` strictly when BOTH stored gate/action AND a fresh
    /// Step 1.8 / Step 6.2–6.4 check pass with non-empty `parsed_argv`.
    pub fn into_agent_safe_for_workspace(
        self,
        workspace_root: Option<&Path>,
    ) -> Option<AgentSafeCommand> {
        let ctx = AgentNormalizationContext::from_workspace_path_opt(workspace_root, false);
        self.into_agent_safe_with_context(&ctx)
    }

    /// Context-aware witness construction checking `WorkspaceAnchor`, `CwdAnchor`, and `PATH`.
    pub fn into_agent_safe_with_context(
        self,
        ctx: &AgentNormalizationContext<'_>,
    ) -> Option<AgentSafeCommand> {
        if self.gate != Phase4ExecutionGate::AllowedAgentSafe
            || self.evaluation.action != AgentPolicyAction::AgentSafe
        {
            return None;
        }
        let re_evaluated = CommandPolicy::evaluate_execution_policy(&self.raw_command, ctx);
        if re_evaluated.action != AgentPolicyAction::AgentSafe {
            return None;
        }
        let policy_decision = re_evaluated.to_policy_decision();
        let parsed_argv = re_evaluated.parsed_argv?;
        if parsed_argv.is_empty() {
            return None;
        }
        let normalized_command = re_evaluated
            .normalized_command
            .unwrap_or_else(|| self.raw_command.clone());
        Some(AgentSafeCommand {
            raw_command: self.raw_command,
            parsed_argv,
            normalized_command,
            normalized_executable: re_evaluated.normalized_executable,
            workspace_anchor: re_evaluated.workspace_anchor,
            cwd_anchor: re_evaluated.cwd_anchor,
            verified_paths: re_evaluated.verified_paths,
            policy_decision,
        })
    }

    /// Returns `Some(AgentSafeCommand)` strictly when verified by Step 1.8 without a workspace exemption.
    pub fn into_agent_safe(self) -> Option<AgentSafeCommand> {
        self.into_agent_safe_for_workspace(None)
    }

    pub fn is_agent_safe(&self) -> bool {
        self.gate == Phase4ExecutionGate::AllowedAgentSafe
            && self.evaluation.action == AgentPolicyAction::AgentSafe
    }
}

/// Evaluates a candidate command through Step 1.8 `CommandPolicy::evaluate_for_agent`
/// and maps it to the Phase 4 non-escalation gate (§19).
pub fn evaluate_phase4_command_gate(
    cmd: &str,
    workspace_root: Option<&Path>,
) -> EvaluatedAgentCommand {
    let ctx = AgentNormalizationContext::from_workspace_path_opt(workspace_root, false);
    evaluate_phase4_command_gate_with_context(cmd, &ctx)
}

/// Evaluates a candidate command with an explicit `AgentNormalizationContext` (carrying
/// optional D-P10-16 Agent file-creation / `tee` flags) and maps it to Phase 4 gate.
pub fn evaluate_phase4_command_gate_with_context(
    cmd: &str,
    ctx: &AgentNormalizationContext<'_>,
) -> EvaluatedAgentCommand {
    let evaluation = CommandPolicy::evaluate_execution_policy(cmd, ctx);
    let gate = match evaluation.action {
        AgentPolicyAction::AgentSafe => Phase4ExecutionGate::AllowedAgentSafe,
        AgentPolicyAction::AgentReview => Phase4ExecutionGate::RequiresApprovalNotExecuted,
        AgentPolicyAction::AgentBlock => Phase4ExecutionGate::Blocked,
    };
    EvaluatedAgentCommand {
        raw_command: cmd.to_string(),
        gate,
        evaluation,
    }
}

/// Origin tag for untrusted structured data passed to AI models (D-C10, §7.4).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum UntrustedDataSource {
    TerminalHistory,
    AgentStepLog,
    AgentStepSummary,
    ProjectRules,
    SubagentEvidence,
}

/// JSON-serializable envelope tagging terminal/history/summary content as untrusted data (D-C10, §7.4).
///
/// Serializing via `serde_json` escapes control characters, quotes, and XML-like tags so raw text
/// cannot break out into system instructions, and summaries never elevate trust level.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct UntrustedDataEnvelope<T = serde_json::Value> {
    pub trust_level: String,
    pub source: UntrustedDataSource,
    pub data: T,
}

impl<T> UntrustedDataEnvelope<T> {
    pub fn new(source: UntrustedDataSource, data: T) -> Self {
        Self {
            trust_level: "untrusted".to_string(),
            source,
            data,
        }
    }
}

/// Boundary input passed from the Orchestrator when delegating work to a Subagent (Step 4.6 contract).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SubagentInput {
    pub delegation_id: String,
    pub run_id: String,
    pub step_index: u32,
    pub role: SubagentRole,
    pub objective: String,
    pub session_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pane_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub workspace_root: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub constraints: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub untrusted_context: Option<UntrustedDataEnvelope>,
}

/// Outcome status returned by a Subagent invocation (Step 4.3–4.6 contract).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SubagentStatus {
    Completed,
    /// One or more required actions are `AgentReview` and cannot be executed in Phase 4.
    RequiresApprovalNotExecuted,
    /// Blocked by `AgentBlock` or safety policy constraints.
    BlockedByPolicy,
    /// Model output failed Step 3.1 sanitization or schema validation (`MalformedModelOutput`).
    MalformedOutput,
    Failed,
}

/// Boundary output returned from a Subagent to the Orchestrator (Step 4.6–4.7 contract).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SubagentOutput {
    pub delegation_id: String,
    pub role: SubagentRole,
    pub status: SubagentStatus,
    pub summary: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub findings: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub evaluated_commands: Vec<EvaluatedAgentCommand>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub blocking_reason: Option<String>,
}
