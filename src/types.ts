export type AiBackendKind = 'ollama' | 'openai_compatible';

export type AiBackendConnectionState =
  | 'connected'
  | 'disconnected'
  | 'unauthorized'
  | 'policy_blocked'
  | 'error';

export type AiAuthStatus =
  | { status: 'not_required' }
  | { status: 'configured'; scheme: 'none' | 'bearer' | 'api_key_header' }
  | { status: 'missing_required' }
  | { status: 'rejected'; reason: string };

export interface AiBackendModelInfo {
  id: string;
  display_name?: string | null;
  context_length?: number | null;
  parameter_size?: string | null;
  quantization?: string | null;
  owned_by?: string | null;
}

export interface AiBackendErrorInfo {
  code: string;
  message: string;
  retryable: boolean;
}

export interface AiBackendStatusPayload {
  backend: AiBackendKind;
  endpoint: string;
  state: AiBackendConnectionState;
  latency_ms?: number | null;
  server_version?: string | null;
  models: AiBackendModelInfo[];
  auth_status: AiAuthStatus;
  error?: AiBackendErrorInfo | null;
  legacy_localhost_detected: boolean;
}

export interface AiConfig {
  provider: AiBackendKind;
  ollama_endpoint: string;
  ollama_model: string;
  openai_compat_endpoint?: string;
  openai_compat_model?: string;
  temperature: number;
  custom_system_prompt?: string;
  enable_project_rules?: boolean;
  agent_reset_approvals_on_run_start?: boolean;
  agent_allow_file_creation?: boolean;
  agent_allow_tee?: boolean;
  pipeline_allow_file_creation?: boolean;
  pipeline_allow_tee?: boolean;
}

export type ShellIntegrationMode = 'auto' | 'off';

export type ShellKind = 'bash' | 'zsh' | 'fish' | 'unsupported';

export type ShellIntegrationState = 'active' | 'disabled' | 'unsupported' | 'fallback';

export interface ShellIntegrationStatus {
  mode: ShellIntegrationMode;
  shell_kind: ShellKind;
  state: ShellIntegrationState;
  script_dir?: string | null;
  reason?: string | null;
}

export interface TerminalConfig {
  font_family: string;
  font_size: number;
  theme: string;
  cursor_style: 'block' | 'underline' | 'bar';
  cursor_blink: boolean;
  opacity: number;
  shell?: string;
  scrollback: number;
  background_image?: string;
  background_opacity?: number;
  background_blur?: number;
  mask_secrets?: boolean;
  watchdog_enabled?: boolean;
  watchdog_auto_analyze?: boolean;
  shell_integration?: ShellIntegrationMode;
}

export interface SessionCommandRecord {
  id: string;
  command: string;
  cwd: string;
  timestamp: number;
  durationMs?: number;
  exitCode?: number;
  outputSnippet?: string;
  paneId?: string;
}

export type Language = 'en-US' | 'en-GB' | 'ja';

export interface GeneralConfig {
  language: Language;
}

export interface GitConfig {
  enabled: boolean;
  restrict_to_github: boolean;
}

export interface KittyGraphicsConfig {
  enabled: boolean;
  max_dimension: number;
  max_payload_mb: number;
  cache_limit_mb: number;
  allowed_dir: string;
}

export interface EditorConfig {
  autosave: boolean;
}

export interface HistoryConfig {
  retention_days: number;
  max_size_mb: number;
  max_records: number;
}

export interface AppConfig {
  general?: GeneralConfig;
  ai: AiConfig;
  terminal: TerminalConfig;
  git?: GitConfig;
  kitty_graphics?: KittyGraphicsConfig;
  editor?: EditorConfig;
  history?: HistoryConfig;
}

export interface EditorOpenResult {
  content: string;
  original_path: string;
  canonical_path: string;
  is_symlink: boolean;
  is_readonly: boolean;
  readonly_reason?: string | null;
  warning_message?: string | null;
  has_autosave: boolean;
  autosave_content?: string | null;
  autosave_timestamp?: number | null;
}

export interface EditorSaveResult {
  saved_path: string;
  is_symlink: boolean;
  message?: string | null;
}

export interface AutosaveEntry {
  id: string;
  timestamp: number;
  size_bytes: number;
}

export interface EditorTab {
  id: string;
  filePath: string;
  canonicalPath: string;
  fileName: string;
  content: string;
  savedContent: string;
  isDirty: boolean;
  isReadOnly: boolean;
  readOnlyReason?: string | null;
  warningMessage?: string | null;
  isSymlink: boolean;
  undoStack: string[];
  redoStack: string[];
  cursorPosition: number;
  scrollTop: number;
  scrollLeft: number;
}

export interface OllamaStatus {
  available: boolean;
  version?: string;
  models: string[];
  error?: string;
}

export interface PtySessionInfo {
  id: string;
  pid: number;
  shell: string;
  cwd: string;
  shell_integration?: ShellIntegrationStatus;
}

export interface GitFileEntry {
  path: string;
  status_code: string;
  staged: boolean;
  unstaged: boolean;
  is_untracked: boolean;
  is_conflicted: boolean;
}

export interface GitStatus {
  is_repo: boolean;
  branch?: string;
  ahead?: number;
  behind?: number;
  modified_count: number;
  untracked_count: number;
  staged_count?: number;
  conflicted_count?: number;
  is_github_repo?: boolean;
  blocked_remote?: string;
  files?: GitFileEntry[];
}

export interface TerminalContext {
  os: string;
  shell: string;
  cwd: string;
  git_branch?: string;
  recent_command?: string;
  recent_output?: string;
  language?: string;
}

export interface ProjectRulesInfo {
  content: string;
  filename: string;
  relative_path: string;
}

export interface CommandSuggestion {
  command: string;
  explanation: string;
  is_dangerous: boolean;
  alternatives: string[];
}

export interface ErrorExplanation {
  summary: string;
  cause: string;
  fix_command?: string;
  explanation: string;
}

export interface ChatMessage {
  id?: string;
  role: 'user' | 'assistant' | 'system';
  content: string;
  timestamp?: number;
  commandSuggestion?: CommandSuggestion;
}

export interface SystemInfo {
  os: string;
  kernel: string;
  hostname: string;
  default_shell: string;
  user: string;
}

export type PaneLayout =
  | 'single'
  // 2 panes
  | 'split-2-h'
  | 'split-2-v'
  // 3 panes
  | 'split-3-left-main'
  | 'split-3-top-main'
  | 'split-3-h'
  | 'split-3-v'
  // 4 panes
  | 'grid-4'
  | 'split-4-left-main'
  | 'split-4-h';

export interface TerminalPaneInfo {
  id: string;
  sessionId: string;
  cwd: string;
  title: string;
  gitStatus: GitStatus;
  shellIntegration?: ShellIntegrationStatus;
  lastCommand?: string;
  lastExitCode?: number;
  lastOutput?: string;
}

export interface TerminalTab {
  id: string;
  title: string;
  layout: PaneLayout;
  panes: TerminalPaneInfo[];
  activePaneId: string;
  isZoomed?: boolean;

  // Active pane mirror properties for backward compatibility
  sessionId: string;
  cwd: string;
  gitStatus: GitStatus;
  lastCommand?: string;
  lastExitCode?: number;
  lastOutput?: string;
  hasErrorAlert?: boolean;
  splitRatios?: Record<string, number>;
}

export interface SavedPaneInfo {
  id: string;
  cwd: string;
  title: string;
}

export interface SavedSessionTab {
  id: string;
  title: string;
  layout: PaneLayout;
  panes: SavedPaneInfo[];
  activePaneId: string;
  splitRatios?: Record<string, number>;
}

export interface SavedSessionState {
  version: number;
  activeTabId: string;
  tabs: SavedSessionTab[];
}

export interface FileEntry {
  name: string;
  path: string;
  is_dir: boolean;
  is_symlink: boolean;
  size: number;
  readonly: boolean;
  modified?: number;
}

export interface DirectoryListing {
  entries: FileEntry[];
  total_count: number;
  has_more: boolean;
}

// Phase 2 (Step 2.1): Common execution, history, and terminal event contract types
export type ExecutionSource = 'user' | 'pipeline' | 'agent';

export type ExecutionCommandOrigin =
  | 'osc633'
  | 'osc133_cmdline_url'
  | 'input_tracking'
  | 'agent';

export type CommandState =
  | 'pending'
  | 'running'
  | 'completed'
  | 'failed'
  | 'interrupted'
  | 'unknown';

export type TrustLevel = 'confirmed' | 'inferred' | 'unknown';

export type MeasurementProvenance = 'osc' | 'manual' | 'os_exit';

export type TerminalEventKind =
  | 'prompt_start'
  | 'command_input'
  | 'command_start'
  | 'command_end'
  | 'cwd_changed'
  | 'osc_inconsistency'
  | 'shell_fallback'
  | 'process_exit';

export interface PolicyDecision {
  action: AgentPolicyAction;
  reason: string;
}

export type TerminationReason =
  | 'approval_denied'
  | 'approval_expired'
  | 'blocked_by_policy'
  | 'cancelled_by_user'
  | 'step_timeout'
  | 'limit_reached'
  | 'shell_exited_unexpectedly'
  | 'non_zero_exit'
  | 'execution_error'
  | 'measurement_unknown';

export interface CommandRequest {
  request_id: string;
  source: ExecutionSource;
  session_id: string;
  pane_id?: string | null;
  run_id?: string | null;
  step_index?: number | null;
  raw_command: string;
  cwd: string;
  approval_ticket_id?: string | null;
  policy_decision?: PolicyDecision | null;
  approval_request_id?: string | null;
  pipeline_segments?: string[] | null;
}

export interface CommandResult {
  request_id: string;
  status: CommandState;
  exit_code?: number | null;
  trust: TrustLevel;
  provenance: MeasurementProvenance;
  output_masked: string;
  output_truncated: boolean;
  duration_ms?: number | null;
  started_at_ms?: number | null;
  finished_at_ms?: number | null;
  termination_reason?: TerminationReason | null;
}

export interface ExecutionRecord {
  id: string;
  pane_id: string;
  terminal_id: string;
  session_id: string;
  source: ExecutionSource;
  agent_run_id?: string | null;
  command?: string | null;
  masked_command?: string | null;
  command_origin: ExecutionCommandOrigin;
  status: CommandState;
  trust: TrustLevel;
  related_events: string[];
  cwd: string;
  started_at?: number | null;
  finished_at?: number | null;
  exit_code?: number | null;
  output: string;
  truncated: boolean;
  osc133: boolean;
  inconsistent: boolean;
  inconsistency_reason?: string | null;
}

export interface TerminalEvent {
  id: string;
  kind: TerminalEventKind;
  terminal_id: string;
  session_id: string;
  pane_id: string;
  command_id?: string | null;
  timestamp_ms: number;
  exit_code?: number | null;
  cwd?: string | null;
  trust: TrustLevel;
  detail?: string | null;
}

// Phase 2 (Step 2.3): SQLite command history & agent audit log IPC contract types
export interface HistoryQuery {
  session_id?: string | null;
  pane_id?: string | null;
  source?: ExecutionSource | null;
  status?: CommandState | null;
  search?: string | null;
  limit?: number | null;
  offset?: number | null;
}

export interface HistoryQueryResult {
  records: ExecutionRecord[];
  total_count: number;
  has_more: boolean;
}

export interface HistoryStats {
  total_records: number;
  audit_records: number;
  db_size_bytes: number;
  recovered_from_corruption: boolean;
}

export interface AgentAuditEntry {
  id: string;
  run_id: string;
  step_index: number;
  command_masked: string;
  policy_action: string;
  policy_reason: string;
  approval_status: string;
  exit_code?: number | null;
  created_at: number;
}

// Phase 8 (Step 8.4 / D-P8-07): Append-only watchdog_audit_log read DTO (D-P7-05)
export type WatchdogAuditEventKind =
  | 'diagnosis_requested'
  | 'diagnosis_completed'
  | 'diagnosis_failed'
  | 'duplicates_suppressed';

export interface WatchdogAuditEntry {
  id: string;
  session_id: string;
  event_kind: string;
  classification: string;
  trigger?: string | null;
  request_id?: string | null;
  cluster_id?: string | null;
  command_masked: string;
  exit_code?: number | null;
  suppressed_count: number;
  first_seen_at?: number | null;
  last_seen_at?: number | null;
  detail: string;
  created_at: number;
}

// Phase 2 (Step 2.5): History retention, pruning, legacy migration, and scoped AI context
export interface PruneReport {
  expired_deleted: number;
  fifo_deleted: number;
  vacuumed: boolean;
}

export interface LegacySessionHistoryEntry {
  id: string;
  command: string;
  cwd: string;
  timestamp: number;
  duration_ms?: number | null;
  exit_code?: number | null;
  output_snippet?: string | null;
  pane_id?: string | null;
}

export interface AiHistoryMetadataItem {
  id: string;
  session_id: string;
  pane_id: string;
  command_masked: string;
  cwd: string;
  status: CommandState;
  exit_code?: number | null;
  trust: TrustLevel;
  started_at?: number | null;
  finished_at?: number | null;
  duration_ms?: number | null;
}

export interface AiHistoryOutputItem {
  command_id: string;
  command_masked: string;
  status: CommandState;
  exit_code?: number | null;
  trust: TrustLevel;
  output_compressed: string;
  output_truncated: boolean;
}

export interface AiHistoryContext {
  session_id: string;
  pane_id?: string | null;
  recent_commands: AiHistoryMetadataItem[];
  recent_outputs: AiHistoryOutputItem[];
}

// Phase 5 (Step 5.5): Watchdog types matching Rust watchdog module serde contracts
export type WatchdogIngressStatus = 'accepted' | 'disabled';

export type WatchdogClassificationTier =
  | 'record_only'
  | 'explicit_diagnosis'
  | 'fatal_pattern';

export type WatchdogNotificationDecision =
  | 'none'
  | 'initial_alert'
  | 'suppressed_duplicate';

export type WatchdogDiagnosisTrigger = 'fatal_pattern' | 'explicit_user_request';

export type WatchdogDiagnosisFailureKind =
  | 'invalid_request'
  | 'connection_failed'
  | 'timeout'
  | 'model_not_found'
  | 'authentication_failed'
  | 'unsupported_feature'
  | 'malformed_model_output'
  | 'cancelled'
  | 'backend_error';

export interface WatchdogFatalPattern {
  kind:
    | 'fatal_signal'
    | 'process_crash_signature'
    | 'out_of_memory'
    | 'disk_full'
    | 'runtime_fatal_panic'
    | 'ai_server_stopped';
  signal?: number;
}

export interface WatchdogClassification {
  tier: WatchdogClassificationTier;
  reason: { kind: string; [key: string]: unknown };
  fatal_pattern?: WatchdogFatalPattern | null;
  matched_signature?: string | null;
  excluded_command?: string | null;
  server_stopped_claim_permitted: boolean;
}

export interface WatchdogCorrelationCluster {
  cluster_id: string;
  session_id: string;
  primary_pane_id: string;
  run_id?: string | null;
  highest_tier: WatchdogClassificationTier;
  primary_group_id: string;
  group_ids: string[];
  event_ids: string[];
  total_event_count: number;
  suppressed_event_count: number;
  first_seen_at_ms: number;
  last_seen_at_ms: number;
  distinct_commands: string[];
  fatal_patterns: WatchdogFatalPattern[];
  representative_outputs_masked: string[];
  diagnosis_eligible: boolean;
}

export interface WatchdogPipelineOutcome {
  event_id: string;
  session_id: string;
  classification: WatchdogClassification;
  is_duplicate_suppressed: boolean;
  notification_decision: WatchdogNotificationDecision;
  correlation_cluster?: WatchdogCorrelationCluster | null;
}

export interface WatchdogDiagnosisRequest {
  request_id: string;
  session_id: string;
  primary_pane_id: string;
  run_id?: string | null;
  cluster_id: string;
  trigger: WatchdogDiagnosisTrigger;
  highest_tier: WatchdogClassificationTier;
  total_event_count: number;
  suppressed_event_count: number;
  first_seen_at_ms: number;
  last_seen_at_ms: number;
  distinct_commands_masked: string[];
  fatal_patterns: WatchdogFatalPattern[];
  cwd?: string | null;
  shell?: string | null;
  user_note_masked?: string | null;
  server_stopped_claim_permitted: boolean;
  execution_authorized: boolean;
}

export interface WatchdogIngestResponse {
  status: WatchdogIngressStatus;
  should_notify: boolean;
  outcome?: WatchdogPipelineOutcome | null;
  diagnosis_request?: WatchdogDiagnosisRequest | null;
}

export interface WatchdogSuggestedAction {
  title: string;
  command_suggestion?: string | null;
  rationale: string;
  requires_user_execution: boolean;
}

export interface WatchdogDiagnosisReport {
  request_id: string;
  cluster_id: string;
  session_id: string;
  trigger: WatchdogDiagnosisTrigger;
  model_used: string;
  backend_kind: AiBackendKind;
  any_truncated: boolean;
  probable_cause: string;
  evidence_facts: string[];
  suggested_actions: WatchdogSuggestedAction[];
  uncertainties: string[];
  confidence_sufficient: boolean;
  claims_server_stopped: boolean;
  server_stopped_claim_permitted: boolean;
  grants_execution_authority: boolean;
}

export interface WatchdogDiagnosisFailure {
  request_id: string;
  cluster_id: string;
  kind: WatchdogDiagnosisFailureKind;
  message: string;
  claims_server_stopped: boolean;
  server_stopped_claim_permitted: boolean;
}

export type WatchdogDiagnosisResult =
  | { status: 'succeeded'; report: WatchdogDiagnosisReport }
  | { status: 'failed'; failure: WatchdogDiagnosisFailure };

export interface WatchdogSuppressionMetrics {
  total_events: number;
  record_only_events: number;
  explicit_diagnosis_events: number;
  fatal_events: number;
  unique_dedup_groups: number;
  suppressed_events_total: number;
  emitted_fatal_notifications: number;
  suppressed_fatal_notifications: number;
  duplicate_fatal_notifications_leaked: number;
}

export interface WatchdogAlert {
  clusterId: string | null;
  command: string;
  output: string;
  exitCode: number | null;
  trigger: WatchdogDiagnosisTrigger;
  record?: ExecutionRecord | null;
  initialResult?: WatchdogDiagnosisResult | null;
}

// Phase 6 (Step 6.1 / 6.5 / 6.6): Strict per-step Agent Approval UI contracts
export type AgentPolicyAction = 'AgentSafe' | 'AgentReview' | 'AgentBlock';

export type ApprovalState =
  | 'pending'
  | 'approved_not_executed'
  | 'consumed'
  | 'denied'
  | 'timed_out';

export type SideEffectCategory =
  | 'file_mutation'
  | 'build_or_test_mutation'
  | 'package_or_system_change'
  | 'network_or_remote_access'
  | 'git_state_change'
  | 'process_or_shell_control'
  | 'read_only_or_unknown';

export type SideEffectRiskLevel = 'low' | 'medium' | 'high' | 'prohibited';

export interface SideEffectSummary {
  categories: SideEffectCategory[];
  risk_level: SideEffectRiskLevel;
  may_modify_workspace: boolean;
  may_access_network: boolean;
  may_spawn_external_process: boolean;
  summary_text: string;
  warnings: string[];
  artifact_destinations: string[];
}

export type AgentBlockCategory =
  | 'PermanentDestructive'
  | 'FileModification'
  | 'InteractiveOrTtyBlocking'
  | 'ShellInjectionOrControlSyntax'
  | 'SensitiveOrVirtualFsBoundary'
  | 'BuildArtifactEscapeOrUserWrite';

export interface AgentBlockClassification {
  category: AgentBlockCategory;
  rule_id: string;
  policy_ref: string;
  permanent: boolean;
  summary: string;
}

export type RelaxedFileWriteKind =
  | { kind: 'new_file' }
  | { kind: 'new_dir' }
  | { kind: 'tee_append_existing'; size_bytes: number }
  | { kind: 'tee_overwrite_existing'; size_bytes: number };

export interface RelaxedFileWriteTarget {
  raw_target: string;
  resolved_path: string;
  kind: RelaxedFileWriteKind;
  expected_exists: boolean;
  is_tee_overwrite?: boolean;
}

export interface ApprovalDisplayInfo {
  approval_id: string;
  run_id: string;
  step_index: number;
  cwd: string;
  full_command: string;
  command_masked: string;
  policy_action: AgentPolicyAction;
  policy_reason: string;
  matched_pattern?: string | null;
  side_effects: SideEffectSummary;
  state: ApprovalState;
  state_notice: string;
  can_execute_phase7_handoff: boolean;
  was_executed: boolean;
  expires_at_ms?: number;
  file_write_targets?: RelaxedFileWriteTarget[];
  requires_overwrite_ack?: boolean;
}

export interface AgentBlockedDisplayNotice {
  notice_id: string;
  run_id: string;
  step_index: number;
  cwd: string;
  command_masked: string;
  reason: string;
  matched_pattern?: string | null;
  block_classification?: AgentBlockClassification | null;
  created_at_ms: number;
}

export type AgentApprovalSubmitResult =
  | { status: 'pending'; display: ApprovalDisplayInfo }
  | { status: 'blocked'; blocked: AgentBlockedDisplayNotice }
  | { status: 'safe'; command_masked: string; reason: string };

export interface AgentApprovalSnapshot {
  items: ApprovalDisplayInfo[];
  blocked_notices: AgentBlockedDisplayNotice[];
  allows_batch_approval: boolean;
  allows_preapproval_list: boolean;
}

// Phase 9 (Step 9.4): Pipeline whole-evaluation, approval, and unified execution IPC DTOs
export interface PipelineSegmentEvaluation {
  index: number;
  segment: string;
  action: AgentPolicyAction;
  reason: string;
  matched_pattern?: string | null;
  file_write_targets?: RelaxedFileWriteTarget[];
}

export interface PipelinePolicyEvaluation {
  action: AgentPolicyAction;
  reason: string;
  matched_pattern?: string | null;
  composed_command: string;
  segments: PipelineSegmentEvaluation[];
  block_classification?: AgentBlockClassification | null;
  file_write_targets?: RelaxedFileWriteTarget[];
}

export interface PipelineSafeExecuteResponse {
  executed: boolean;
  evaluation: PipelinePolicyEvaluation;
  pipeline_run_id?: string | null;
  result?: CommandResult | null;
}

export interface PipelineApprovalSubmitResponse {
  submitted: boolean;
  evaluation: PipelinePolicyEvaluation;
  pipeline_run_id?: string | null;
  approval_id?: string | null;
  display?: ApprovalDisplayInfo | null;
}

