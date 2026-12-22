pub mod agent;
pub mod agent_review;
pub mod ai_backend;
pub mod clipboard_ops;
pub mod command_policy;
pub mod config;
pub mod editor_ops;
pub mod execution_adapter;
pub mod execution_types;
pub mod fs_ops;
pub mod git_ops;
pub mod history_store;
pub mod kitty;
pub mod project_rules;
pub mod pty;
pub mod secret_masker;
pub mod shell_integration;
pub mod system;
pub mod watchdog;

use agent::{
    analyze_request, create_task_plan, AgentCancelRunResponse, AgentModelRouting, AgentRun,
    AgentRunEventPayload, AgentRunRegistry, AgentRunSnapshot, AgentStartRunRequest,
    AgentStartRunResponse, DelegationConfig, MilestoneEventSink, RequestAnalysisInput,
    RunDriverSource, TaskPlannerInput,
};
use agent_review::{
    record_pipeline_auto_audit, AgentApprovalSnapshot, AgentApprovalSubmitResult,
    AgentNormalizationContext, ApprovalDisplayInfo, ApprovalRegistry, ApprovalRequestParams,
};
use ai_backend::service::{
    check_ollama_status_for_config, edit_code_with_mode_and_backend, explain_error_with_backend,
    generate_command_with_backend, resolve_configured_backend, resolve_effective_model,
    stream_chat_with_backend, AiEditMode, CommandSuggestion, ErrorExplanation, LegacyChatMessage,
    OllamaStatus, TerminalContext,
};
use command_policy::{
    AgentPolicyAction, CommandPolicy, CommandPolicyEvaluation, PipelinePolicyEvaluation,
    PolicyAction,
};
use config::ConfigManager;
use execution_adapter::{
    build_pipeline_approved_command_request, build_pipeline_safe_command_request, ExecutionAdapter,
};
use execution_types::{CommandResult, ExecutionRecord, TerminalEvent};
use history_store::{
    AgentAuditEntry, AiHistoryContext, HistoryQuery, HistoryQueryResult, HistoryStats,
    HistoryStore, LegacySessionHistoryEntry, PruneReport, WatchdogAuditEntry,
};
use project_rules::{load_project_rules_info, ProjectRulesInfo};
use pty::{PtyCreateOptions, PtyManager, PtySessionInfo};
use shell_integration::{ShellIntegrationManager, ShellIntegrationStatus};
use std::sync::Arc;
use tauri::{AppHandle, Emitter, State};
use watchdog::{
    record_watchdog_diagnosis_failure_audit, WatchdogDiagnosisFailure,
    WatchdogDiagnosisRequestOptions, WatchdogDiagnosisResult, WatchdogDiagnosisTrigger,
    WatchdogIngestResponse, WatchdogServerHealthEvidence, WatchdogService,
    WatchdogSuppressionMetrics,
};

pub use clipboard_ops::*;
pub use editor_ops::*;

pub use fs_ops::{
    create_directory, create_file, delete_entry, delete_file, read_directory, read_file,
    rename_entry, rename_file, reveal_in_file_manager, write_file, DirectoryListing, FileEntry,
};
pub use git_ops::*;
pub use system::*;

pub struct AppState {
    pub pty_manager: Arc<PtyManager>,
    pub config_manager: ConfigManager,
    pub ai_credential_store: ai_backend::AiCredentialStore,
    pub ai_capability_registry: Arc<ai_backend::CapabilityRegistry>,
    pub shell_integration_manager: ShellIntegrationManager,
    pub history_store: Arc<HistoryStore>,
    pub watchdog_service: WatchdogService,
    pub approval_registry: Arc<tokio::sync::Mutex<ApprovalRegistry>>,
    pub agent_run_registry: AgentRunRegistry,
}

// --- PTY Commands ---

fn resolve_effective_pty_shell(
    explicit: Option<String>,
    configured: Option<String>,
) -> Option<String> {
    normalize_opt_string(explicit).or_else(|| normalize_opt_string(configured))
}

#[tauri::command]
async fn create_pty(
    app: AppHandle,
    state: State<'_, AppState>,
    rows: u16,
    cols: u16,
    cwd: Option<String>,
    shell: Option<String>,
) -> Result<PtySessionInfo, String> {
    let terminal_cfg = state.config_manager.load().terminal;
    let effective_shell = resolve_effective_pty_shell(shell, terminal_cfg.shell);
    state
        .pty_manager
        .create_pty(
            app,
            PtyCreateOptions {
                rows,
                cols,
                cwd,
                shell: effective_shell,
            },
            &state.shell_integration_manager,
            terminal_cfg.shell_integration,
        )
        .await
}

#[tauri::command]
async fn get_shell_integration_status(
    state: State<'_, AppState>,
    session_id: Option<String>,
) -> Result<ShellIntegrationStatus, String> {
    if let Some(sid) = session_id {
        if let Ok(status) = state.pty_manager.get_shell_integration_status(&sid).await {
            return Ok(status);
        }
    }
    let terminal_cfg = state.config_manager.load().terminal;
    let default_shell = terminal_cfg
        .shell
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_else(|| std::env::var("SHELL").unwrap_or_else(|_| "/bin/bash".to_string()));
    Ok(state
        .shell_integration_manager
        .effective_status(&default_shell, terminal_cfg.shell_integration))
}

#[tauri::command]
async fn get_shell_integration_nonce(
    state: State<'_, AppState>,
    session_id: String,
) -> Result<Option<String>, String> {
    state
        .pty_manager
        .get_shell_integration_nonce(&session_id)
        .await
}

#[tauri::command]
async fn mark_shell_integration_fallback(
    state: State<'_, AppState>,
    session_id: String,
    reason: String,
) -> Result<ShellIntegrationStatus, String> {
    state
        .pty_manager
        .mark_shell_integration_fallback(&session_id, reason)
        .await
}

#[tauri::command]
async fn start_pty(state: State<'_, AppState>, session_id: String) -> Result<(), String> {
    state.pty_manager.start_pty(&session_id).await
}

#[tauri::command]
async fn pause_pty(state: State<'_, AppState>, session_id: String) -> Result<(), String> {
    state.pty_manager.pause_pty(&session_id).await
}

#[tauri::command]
async fn resume_pty(state: State<'_, AppState>, session_id: String) -> Result<(), String> {
    state.pty_manager.resume_pty(&session_id).await
}

pub(crate) fn enforce_pty_write_policy(data: &str, confirmed: Option<bool>) -> Result<(), String> {
    let eval = CommandPolicy::evaluate(data);
    match eval.action {
        PolicyAction::Block => {
            eprintln!(
                "[CommandPolicy::Block] Blocked execution of destructive command: {}",
                eval.reason
            );
            Err(format!(
                "Command blocked by Rust security policy: {}",
                eval.reason
            ))
        }
        PolicyAction::Review => {
            if confirmed != Some(true) {
                eprintln!(
                    "[CommandPolicy::Review] Execution requires user confirmation: {}",
                    eval.reason
                );
                return Err(format!(
                    "Command requires explicit user confirmation: {}",
                    eval.reason
                ));
            }
            Ok(())
        }
        PolicyAction::Safe => Ok(()),
    }
}

#[tauri::command]
async fn write_pty(
    state: State<'_, AppState>,
    session_id: String,
    data: String,
    confirmed: Option<bool>,
) -> Result<(), String> {
    enforce_pty_write_policy(&data, confirmed)?;
    state.pty_manager.write(&session_id, &data).await
}

#[tauri::command]
fn evaluate_command_policy(command: String) -> Result<CommandPolicyEvaluation, String> {
    Ok(CommandPolicy::evaluate(&command))
}

#[tauri::command]
async fn resize_pty(
    state: State<'_, AppState>,
    session_id: String,
    rows: u16,
    cols: u16,
    pixel_width: Option<u16>,
    pixel_height: Option<u16>,
) -> Result<(), String> {
    state
        .pty_manager
        .resize(&session_id, rows, cols, pixel_width, pixel_height)
        .await
}

#[tauri::command]
async fn close_pty(state: State<'_, AppState>, session_id: String) -> Result<(), String> {
    state.pty_manager.close(&session_id).await
}

#[tauri::command]
async fn get_session_cwd(state: State<'_, AppState>, session_id: String) -> Result<String, String> {
    state.pty_manager.get_cwd(&session_id).await
}

#[tauri::command]
async fn update_session_cwd(
    state: State<'_, AppState>,
    session_id: String,
    cwd: String,
) -> Result<String, String> {
    state.pty_manager.update_cwd(&session_id, &cwd).await
}

// --- AI Commands (Unified on ai_backend Pipeline; Step 4.0) ---

async fn resolve_active_ai_backend_raw(
    state: &AppState,
    ai_cfg: &config::AiConfig,
) -> ai_backend::AiResult<(Box<dyn ai_backend::AiBackend>, String)> {
    let (backend, configured_model) =
        resolve_configured_backend(ai_cfg, &state.ai_credential_store)?;
    let model = resolve_effective_model(backend.as_ref(), &configured_model).await?;
    Ok((backend, model))
}

async fn resolve_active_ai_backend(
    state: &AppState,
    ai_cfg: &config::AiConfig,
) -> Result<(Box<dyn ai_backend::AiBackend>, String), String> {
    resolve_active_ai_backend_raw(state, ai_cfg)
        .await
        .map_err(|err| ai_backend::to_user_error(&err).message)
}

#[tauri::command]
async fn check_ollama_status(
    state: State<'_, AppState>,
    endpoint: Option<String>,
) -> Result<OllamaStatus, String> {
    let config = state.config_manager.load();
    let status =
        check_ollama_status_for_config(endpoint.as_deref(), &config.ai, &state.ai_credential_store)
            .await;
    state.watchdog_service.record_server_health(
        WatchdogServerHealthEvidence::VerifiedByConnectionCheck {
            backend: ai_backend::BackendKind::Ollama,
            state: if status.available {
                ai_backend::ConnectionState::Connected
            } else {
                ai_backend::ConnectionState::Disconnected
            },
        },
    );
    Ok(status)
}

// --- AI Backend Commands (Phase 3 Step 3.6) ---

#[tauri::command]
async fn ai_backend_check_connection(
    state: State<'_, AppState>,
    backend: ai_backend::BackendKind,
    endpoint: String,
) -> Result<ai_backend::AiBackendStatusPayload, String> {
    let payload = ai_backend::check_backend_connection_for_settings(
        backend,
        &endpoint,
        &state.ai_credential_store,
    )
    .await;
    state.watchdog_service.record_server_health(
        WatchdogServerHealthEvidence::VerifiedByConnectionCheck {
            backend: payload.backend,
            state: payload.state,
        },
    );
    Ok(payload)
}

#[tauri::command]
fn ai_backend_get_auth_status(
    state: State<'_, AppState>,
    backend: ai_backend::BackendKind,
) -> ai_backend::AuthStatus {
    state.ai_credential_store.auth_status(backend)
}

#[tauri::command]
fn ai_backend_set_auth(
    state: State<'_, AppState>,
    backend: ai_backend::BackendKind,
    token: String,
) -> Result<ai_backend::AuthStatus, String> {
    state
        .ai_credential_store
        .set_bearer_token(backend, ai_backend::SecretString::new(token))
}

#[tauri::command]
fn ai_backend_clear_auth(
    state: State<'_, AppState>,
    backend: ai_backend::BackendKind,
) -> Result<ai_backend::AuthStatus, String> {
    state.ai_credential_store.clear_auth(backend)
}

#[tauri::command]
fn ai_backend_migrate_localhost_endpoint(
    backend: ai_backend::BackendKind,
    endpoint: String,
) -> Result<String, ai_backend::AiBackendErrorInfo> {
    ai_backend::migrate_legacy_localhost_endpoint(&endpoint, backend)
}

#[tauri::command]
fn ai_backend_validate_endpoint(
    endpoint: String,
) -> Result<String, ai_backend::AiBackendErrorInfo> {
    ai_backend::LocalAiEndpoint::parse(&endpoint)
        .map(|ep| ep.normalized_base_url())
        .map_err(|err| ai_backend::to_user_error(&err))
}

#[tauri::command]
async fn generate_command(
    state: State<'_, AppState>,
    prompt: String,
    mut context: TerminalContext,
) -> Result<CommandSuggestion, String> {
    let config = state.config_manager.load();
    if context.language.is_none() {
        context.language = Some(config.general.language.clone());
    }
    let (backend, model) = resolve_active_ai_backend(&state, &config.ai).await?;
    generate_command_with_backend(
        backend.as_ref(),
        &state.ai_capability_registry,
        &model,
        &prompt,
        &context,
        &config.ai,
    )
    .await
    .map_err(|err| ai_backend::to_user_error(&err).message)
}

#[tauri::command]
async fn explain_error(
    state: State<'_, AppState>,
    command: String,
    output: String,
    exit_code: i32,
    mut context: TerminalContext,
) -> Result<ErrorExplanation, String> {
    let config = state.config_manager.load();
    if context.language.is_none() {
        context.language = Some(config.general.language.clone());
    }
    let (backend, model) = resolve_active_ai_backend(&state, &config.ai).await?;
    explain_error_with_backend(
        backend.as_ref(),
        &state.ai_capability_registry,
        &model,
        &command,
        &output,
        exit_code,
        &context,
        &config.ai,
    )
    .await
    .map_err(|err| ai_backend::to_user_error(&err).message)
}

#[tauri::command]
async fn stream_ai_chat(
    app: AppHandle,
    state: State<'_, AppState>,
    chat_id: String,
    messages: Vec<LegacyChatMessage>,
    mut context: TerminalContext,
) -> Result<(), String> {
    let config = state.config_manager.load();
    if context.language.is_none() {
        context.language = Some(config.general.language.clone());
    }
    let (backend, model) = resolve_active_ai_backend(&state, &config.ai).await?;
    let chunk_event = format!("ai-chat-chunk-{chat_id}");
    let done_event = format!("ai-chat-done-{chat_id}");
    stream_chat_with_backend(
        backend.as_ref(),
        &state.ai_capability_registry,
        &model,
        &messages,
        &context,
        &config.ai,
        |delta| {
            let _ = app.emit(&chunk_event, delta);
        },
        || {
            let _ = app.emit(&done_event, ());
        },
    )
    .await
    .map_err(|err| ai_backend::to_user_error(&err).message)
}

#[tauri::command]
async fn ai_edit_code(
    state: State<'_, AppState>,
    instruction: String,
    code: String,
    file_name: Option<String>,
    mut context: TerminalContext,
    edit_mode: Option<String>,
    selected_code: Option<String>,
) -> Result<String, String> {
    let parsed_mode = AiEditMode::parse(edit_mode.as_deref())
        .map_err(|err| ai_backend::to_user_error(&err).message)?;
    let config = state.config_manager.load();
    if context.language.is_none() {
        context.language = Some(config.general.language.clone());
    }
    let (backend, model) = resolve_active_ai_backend(&state, &config.ai).await?;
    edit_code_with_mode_and_backend(
        backend.as_ref(),
        &state.ai_capability_registry,
        &model,
        &instruction,
        &code,
        file_name.as_deref(),
        &context,
        &config.ai,
        parsed_mode,
        selected_code.as_deref(),
    )
    .await
    .map_err(|err| ai_backend::to_user_error(&err).message)
}

#[tauri::command]
fn get_project_rules(
    state: State<'_, AppState>,
    cwd: String,
    lang: Option<String>,
) -> Result<Option<ProjectRulesInfo>, String> {
    let effective_lang = lang.unwrap_or_else(|| {
        let config = state.config_manager.load();
        config.general.language
    });
    Ok(load_project_rules_info(&cwd, Some(&effective_lang)))
}

// --- Command History Commands ---

#[tauri::command]
fn history_upsert_record(
    state: State<'_, AppState>,
    record: ExecutionRecord,
) -> Result<(), String> {
    state.history_store.upsert_record(&record)
}

#[tauri::command]
fn history_get_record(
    state: State<'_, AppState>,
    id: String,
) -> Result<Option<ExecutionRecord>, String> {
    state.history_store.get_record(&id)
}

#[tauri::command]
fn history_query_records(
    state: State<'_, AppState>,
    query: HistoryQuery,
) -> Result<HistoryQueryResult, String> {
    state.history_store.query_records(&query)
}

#[tauri::command]
fn history_delete_record(state: State<'_, AppState>, id: String) -> Result<bool, String> {
    state.history_store.delete_record(&id)
}

#[tauri::command]
fn history_delete_session_records(
    state: State<'_, AppState>,
    session_id: String,
) -> Result<usize, String> {
    state.history_store.delete_session_records(&session_id)
}

#[tauri::command]
fn history_clear_records(state: State<'_, AppState>) -> Result<usize, String> {
    state.history_store.clear_all_records()
}

#[tauri::command]
fn history_get_stats(state: State<'_, AppState>) -> Result<HistoryStats, String> {
    state.history_store.get_stats()
}

#[tauri::command]
fn history_query_audit_log(
    state: State<'_, AppState>,
    run_id: Option<String>,
    limit: Option<usize>,
) -> Result<Vec<AgentAuditEntry>, String> {
    state
        .history_store
        .query_audit_entries(run_id.as_deref(), limit)
}

#[tauri::command]
fn history_query_watchdog_audit_log(
    state: State<'_, AppState>,
    session_id: Option<String>,
    limit: Option<usize>,
) -> Result<Vec<WatchdogAuditEntry>, String> {
    state
        .history_store
        .query_watchdog_audit_entries(session_id.as_deref(), limit)
}

#[tauri::command]
fn history_delete_before(state: State<'_, AppState>, before_ms: i64) -> Result<usize, String> {
    state.history_store.delete_records_before(before_ms)
}

#[tauri::command]
fn history_prune_now(state: State<'_, AppState>) -> Result<PruneReport, String> {
    state.history_store.prune_expired_and_oversized()
}

#[tauri::command]
fn history_migrate_legacy(
    state: State<'_, AppState>,
    entries: Vec<LegacySessionHistoryEntry>,
) -> Result<usize, String> {
    state.history_store.migrate_legacy_records(entries)
}

#[tauri::command]
fn history_query_ai_context(
    state: State<'_, AppState>,
    session_id: String,
    pane_id: Option<String>,
) -> Result<AiHistoryContext, String> {
    state
        .history_store
        .query_ai_context(&session_id, pane_id.as_deref())
}

// --- Watchdog Commands (Phase 5 Step 5.5) ---

fn current_epoch_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

#[tauri::command]
fn watchdog_ingest_execution_record(
    state: State<'_, AppState>,
    record: ExecutionRecord,
    cwd: Option<String>,
    shell: Option<String>,
) -> Result<WatchdogIngestResponse, String> {
    let cfg = state.config_manager.load();
    let enabled = cfg.terminal.watchdog_enabled;
    if !enabled {
        return Ok(WatchdogIngestResponse::disabled());
    }
    let occurred_at_ms = record.finished_at.unwrap_or_else(current_epoch_ms);
    let history_context = state
        .history_store
        .query_ai_context(&record.session_id, Some(&record.pane_id))
        .ok();
    let options = WatchdogDiagnosisRequestOptions {
        server_health: WatchdogServerHealthEvidence::Unverified,
        history_context,
        cwd: cwd.or_else(|| Some(record.cwd.clone())),
        shell,
        user_note: None,
    };
    Ok(state.watchdog_service.ingest_execution_record_with_audit(
        true,
        &record,
        occurred_at_ms,
        options,
        Some(&state.history_store),
    ))
}

#[tauri::command]
fn watchdog_ingest_terminal_event(
    state: State<'_, AppState>,
    event: TerminalEvent,
    cwd: Option<String>,
    shell: Option<String>,
) -> Result<WatchdogIngestResponse, String> {
    let cfg = state.config_manager.load();
    if !cfg.terminal.watchdog_enabled {
        return Ok(WatchdogIngestResponse::disabled());
    }
    let history_context = state
        .history_store
        .query_ai_context(&event.session_id, Some(&event.pane_id))
        .ok();
    let options = WatchdogDiagnosisRequestOptions {
        server_health: WatchdogServerHealthEvidence::Unverified,
        history_context,
        cwd: cwd.or_else(|| event.cwd.clone()),
        shell,
        user_note: None,
    };
    Ok(state.watchdog_service.ingest_terminal_event_with_audit(
        true,
        &event,
        options,
        Some(&state.history_store),
    ))
}

#[tauri::command]
async fn watchdog_run_diagnosis(
    state: State<'_, AppState>,
    cluster_id: Option<String>,
    record: Option<ExecutionRecord>,
    trigger: WatchdogDiagnosisTrigger,
    cwd: Option<String>,
    shell: Option<String>,
    user_note: Option<String>,
) -> Result<WatchdogDiagnosisResult, String> {
    let cfg = state.config_manager.load();
    let enabled = cfg.terminal.watchdog_enabled;
    let occurred_at_ms = record
        .as_ref()
        .and_then(|r| r.finished_at)
        .unwrap_or_else(current_epoch_ms);
    let history_context = record.as_ref().and_then(|r| {
        state
            .history_store
            .query_ai_context(&r.session_id, Some(&r.pane_id))
            .ok()
    });
    let options = WatchdogDiagnosisRequestOptions {
        server_health: WatchdogServerHealthEvidence::Unverified,
        history_context,
        cwd: cwd.or_else(|| record.as_ref().map(|r| r.cwd.clone())),
        shell,
        user_note,
    };

    let (req, req_audit_error) = match state.watchdog_service.prepare_diagnosis_request_with_audit(
        enabled,
        cluster_id.as_deref(),
        record.as_ref(),
        occurred_at_ms,
        trigger,
        options,
        Some(&state.history_store),
    ) {
        Ok(pair) => pair,
        Err(failure) => {
            return Ok(WatchdogDiagnosisResult::Failed {
                failure,
                audit_error: None,
            });
        }
    };

    let (backend, model) = match resolve_active_ai_backend_raw(&state, &cfg.ai).await {
        Ok(pair) => pair,
        Err(ai_err) => {
            let failure = WatchdogDiagnosisFailure::from_ai_error(&req, ai_err);
            let fail_audit_err = record_watchdog_diagnosis_failure_audit(
                Some(&state.history_store),
                &req,
                &failure,
                current_epoch_ms(),
            );
            let mut result = WatchdogDiagnosisResult::Failed {
                failure,
                audit_error: fail_audit_err,
            };
            result.merge_audit_error(req_audit_error);
            return Ok(result);
        }
    };

    let mut result = state
        .watchdog_service
        .execute_diagnosis_with_audit(
            backend.as_ref(),
            &state.ai_capability_registry,
            &model,
            &req,
            Some(&state.history_store),
            current_epoch_ms(),
        )
        .await;
    result.merge_audit_error(req_audit_error);
    Ok(result)
}

#[tauri::command]
fn watchdog_get_metrics(state: State<'_, AppState>) -> WatchdogSuppressionMetrics {
    state.watchdog_service.metrics()
}

// --- Phase 6 (Step 6.1 / 6.6): Strict Per-Step Agent Approval Commands ---

#[allow(clippy::too_many_arguments)]
#[tauri::command]
async fn agent_create_approval_request(
    state: State<'_, AppState>,
    approval_id: String,
    run_id: String,
    step_index: u32,
    session_id: String,
    pane_id: Option<String>,
    workspace_root: Option<String>,
    cwd: String,
    raw_command: String,
    timeout_ms: Option<i64>,
) -> Result<AgentApprovalSubmitResult, String> {
    let now_ms = current_epoch_ms();
    let ws_path = workspace_root
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(std::path::PathBuf::from);
    let cwd_path = std::path::Path::new(&cwd);
    let ctx = AgentNormalizationContext::with_workspace_and_cwd_paths(
        ws_path.as_deref(),
        Some(cwd_path),
        false,
    );
    let mut registry = state.approval_registry.lock().await;
    registry
        .submit_step_command_with_audit(
            ApprovalRequestParams {
                approval_id,
                run_id,
                step_index,
                session_id,
                pane_id,
                workspace_root,
                cwd: cwd.clone(),
                raw_command,
                created_at_ms: now_ms,
                timeout_ms,
            },
            &ctx,
            Some(&state.history_store),
        )
        .map_err(|e| format!("{:?}", e))
}

#[tauri::command]
async fn agent_list_approval_items(
    state: State<'_, AppState>,
    run_id: Option<String>,
) -> Result<AgentApprovalSnapshot, String> {
    let now_ms = current_epoch_ms();
    let mut registry = state.approval_registry.lock().await;
    registry
        .list_snapshot_with_audit(now_ms, run_id.as_deref(), Some(&state.history_store))
        .map_err(|e| format!("{:?}", e))
}

#[tauri::command]
async fn agent_approve_approval_request(
    state: State<'_, AppState>,
    approval_id: String,
    note: Option<String>,
    workspace_root: Option<String>,
) -> Result<ApprovalDisplayInfo, String> {
    let now_ms = current_epoch_ms();
    let ws_path = workspace_root
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(std::path::PathBuf::from);
    let mut registry = state.approval_registry.lock().await;
    let cwd_owned = registry
        .get(&approval_id)
        .map(|r| r.cwd.clone())
        .unwrap_or_default();
    let cwd_opt = (!cwd_owned.is_empty()).then(|| std::path::Path::new(&cwd_owned));
    let ctx =
        AgentNormalizationContext::with_workspace_and_cwd_paths(ws_path.as_deref(), cwd_opt, false);
    registry
        .approve_single_step_display_with_audit(
            &approval_id,
            now_ms,
            note,
            &ctx,
            Some(&state.history_store),
        )
        .map_err(|e| format!("{:?}", e))
}

#[tauri::command]
async fn agent_deny_approval_request(
    state: State<'_, AppState>,
    approval_id: String,
    note: Option<String>,
) -> Result<ApprovalDisplayInfo, String> {
    let now_ms = current_epoch_ms();
    let mut registry = state.approval_registry.lock().await;
    registry
        .deny_single_step_display_with_audit(&approval_id, now_ms, note, Some(&state.history_store))
        .map_err(|e| format!("{:?}", e))
}

// --- Phase 8 (Step 8.0 / D-P8-02): Agent Run IPC Commands ---

fn agent_milestone_sink(app: AppHandle) -> MilestoneEventSink {
    Arc::new(move |event_name: &str, run_id: &str| {
        let _ = app.emit(
            event_name,
            AgentRunEventPayload {
                run_id: run_id.to_string(),
            },
        );
    })
}

fn normalize_opt_string(raw: Option<String>) -> Option<String> {
    raw.map(|s| s.trim().to_string()).filter(|s| !s.is_empty())
}

#[tauri::command]
async fn agent_start_run(
    app: AppHandle,
    state: State<'_, AppState>,
    request: AgentStartRunRequest,
) -> Result<AgentStartRunResponse, String> {
    let trimmed_request = request.user_request.trim().to_string();
    if trimmed_request.is_empty() {
        return Err("user_request must not be empty".to_string());
    }

    let cfg = state.config_manager.load();
    let (backend_box, model) = resolve_active_ai_backend_raw(&state, &cfg.ai)
        .await
        .map_err(|err| ai_backend::to_user_error(&err).message)?;
    let routing = AgentModelRouting::single_model(backend_box.kind(), model);
    let backend: Arc<dyn ai_backend::AiBackend> = Arc::from(backend_box);

    let run_id = format!("run_{}", uuid::Uuid::new_v4().simple());
    let now_ms = current_epoch_ms();
    let workspace_root = normalize_opt_string(request.workspace_root);
    let cwd = normalize_opt_string(request.cwd).or_else(|| workspace_root.clone());
    let shell = normalize_opt_string(request.shell)
        .or_else(|| normalize_opt_string(cfg.terminal.shell.clone()));

    // D-B3: provision a dedicated PTY pane bound uniquely to this run via AppHandle.
    let temp_run = AgentRun::new_default(run_id.clone(), "pending").map_err(|e| e.to_string())?;
    let provisioned = {
        let mut ctx_snapshot = state.agent_run_registry.contexts().lock().clone();
        let res = ctx_snapshot
            .provision_for_run(
                state.pty_manager.as_ref(),
                app.clone(),
                &temp_run,
                PtyCreateOptions {
                    rows: 24,
                    cols: 80,
                    cwd: cwd.clone(),
                    shell: shell.clone(),
                },
                &state.shell_integration_manager,
                cfg.terminal.shell_integration,
                now_ms,
            )
            .await
            .map_err(|e| e.to_string())?;
        *state.agent_run_registry.contexts().lock() = ctx_snapshot;
        res
    };
    let session_id = provisioned.session_id;

    let mut analysis_input = RequestAnalysisInput::new(trimmed_request.clone(), session_id.clone());
    analysis_input.workspace_root = workspace_root.clone();
    analysis_input.cwd = cwd.clone();
    analysis_input.shell = shell.clone();
    analysis_input.history_context = state.history_store.query_ai_context(&session_id, None).ok();

    let request_analysis = match analyze_request(
        backend.as_ref(),
        state.ai_capability_registry.as_ref(),
        &routing,
        &analysis_input,
    )
    .await
    {
        Ok(res) => res,
        Err(err) => {
            let _ = state.pty_manager.close(&session_id).await;
            return Err(ai_backend::to_user_error(&err).message);
        }
    };

    let mut planner_input = TaskPlannerInput::from_analysis(
        trimmed_request.clone(),
        request_analysis.clone(),
        session_id.clone(),
    );
    planner_input.workspace_root = workspace_root.clone();
    planner_input.cwd = cwd.clone();
    planner_input.shell = shell.clone();
    planner_input.history_context = analysis_input.history_context.clone();

    let plan_result = match create_task_plan(
        backend.as_ref(),
        state.ai_capability_registry.as_ref(),
        &routing,
        &planner_input,
    )
    .await
    {
        Ok(res) => res,
        Err(err) => {
            let _ = state.pty_manager.close(&session_id).await;
            return Err(ai_backend::to_user_error(&err).message);
        }
    };

    let approval_cwd = cwd.clone().unwrap_or_else(|| ".".to_string());
    let approval_specs = AgentRunRegistry::build_approval_specs(
        &run_id,
        &plan_result.plan,
        workspace_root.as_deref(),
        &approval_cwd,
    );
    let driver_source = RunDriverSource::LiveBackend {
        backend,
        capability_registry: Arc::clone(&state.ai_capability_registry),
        routing,
        history_store: Arc::clone(&state.history_store),
    };

    state
        .agent_run_registry
        .start_registered_run(
            run_id,
            session_id,
            request_analysis,
            plan_result.plan,
            trimmed_request,
            workspace_root,
            cwd,
            shell,
            approval_specs,
            DelegationConfig::default(),
            driver_source,
            Arc::clone(&state.pty_manager),
            Arc::clone(&state.approval_registry),
            Arc::clone(&state.history_store),
            Some(agent_milestone_sink(app)),
            now_ms,
        )
        .await
        .map_err(|e| e.to_string())
}

#[tauri::command]
async fn agent_resume_run(
    app: AppHandle,
    state: State<'_, AppState>,
    run_id: String,
) -> Result<AgentRunSnapshot, String> {
    let cfg = state.config_manager.load();
    let (backend_box, model) = resolve_active_ai_backend_raw(&state, &cfg.ai)
        .await
        .map_err(|err| ai_backend::to_user_error(&err).message)?;
    let routing = AgentModelRouting::single_model(backend_box.kind(), model);
    let driver_source = RunDriverSource::LiveBackend {
        backend: Arc::from(backend_box),
        capability_registry: Arc::clone(&state.ai_capability_registry),
        routing,
        history_store: Arc::clone(&state.history_store),
    };
    state
        .agent_run_registry
        .resume_run(
            &run_id,
            driver_source,
            Arc::clone(&state.pty_manager),
            Arc::clone(&state.approval_registry),
            Arc::clone(&state.history_store),
            Some(agent_milestone_sink(app)),
            current_epoch_ms(),
        )
        .await
        .map_err(|e| e.to_string())
}

#[tauri::command]
async fn agent_cancel_run(
    state: State<'_, AppState>,
    run_id: String,
) -> Result<AgentCancelRunResponse, String> {
    state
        .agent_run_registry
        .request_cancel(&run_id, state.pty_manager.as_ref(), current_epoch_ms())
        .await
        .map_err(|e| e.to_string())
}

#[tauri::command]
fn agent_get_run_snapshot(
    state: State<'_, AppState>,
    run_id: String,
) -> Result<AgentRunSnapshot, String> {
    state
        .agent_run_registry
        .get_snapshot(&run_id)
        .map_err(|e| e.to_string())
}

// --- Phase 9 (Step 9.4): Pipeline Evaluation, Approval, and Unified Execution Commands ---

#[derive(Debug, Clone, serde::Serialize)]
pub(crate) struct PipelineSafeExecuteResponse {
    pub executed: bool,
    pub evaluation: PipelinePolicyEvaluation,
    pub pipeline_run_id: Option<String>,
    pub result: Option<CommandResult>,
}

#[derive(Debug, Clone, serde::Serialize)]
pub(crate) struct PipelineApprovalSubmitResponse {
    pub submitted: bool,
    pub evaluation: PipelinePolicyEvaluation,
    pub pipeline_run_id: Option<String>,
    pub approval_id: Option<String>,
    pub display: Option<ApprovalDisplayInfo>,
}

async fn resolve_pipeline_live_cwd(pty: &PtyManager, session_id: &str) -> Result<String, String> {
    let cwd = pty
        .get_cwd(session_id)
        .await
        .map_err(|e| format!("Failed to resolve live cwd for session '{session_id}': {e}"))?;
    if cwd.trim().is_empty() {
        return Err(format!(
            "Live cwd for session '{session_id}' is empty; refusing to run pipeline"
        ));
    }
    Ok(cwd)
}

pub(crate) async fn pipeline_evaluate_impl(
    pty: &PtyManager,
    session_id: &str,
    segments: &[String],
) -> Result<PipelinePolicyEvaluation, String> {
    let live_cwd = resolve_pipeline_live_cwd(pty, session_id).await?;
    let cwd_path = std::path::Path::new(&live_cwd);
    let ctx = AgentNormalizationContext::with_workspace_and_cwd_paths(
        Some(cwd_path),
        Some(cwd_path),
        false,
    );
    CommandPolicy::evaluate_pipeline_policy(segments, &ctx)
}

pub(crate) async fn pipeline_execute_safe_impl(
    pty: &PtyManager,
    supervisor: &agent::ProcessSupervisor,
    history_store: &HistoryStore,
    session_id: &str,
    pane_id: Option<String>,
    segments: &[String],
    now_ms: i64,
) -> Result<PipelineSafeExecuteResponse, String> {
    let live_cwd = resolve_pipeline_live_cwd(pty, session_id).await?;
    let cwd_path = std::path::Path::new(&live_cwd);
    let ctx = AgentNormalizationContext::with_workspace_and_cwd_paths(
        Some(cwd_path),
        Some(cwd_path),
        false,
    );
    // Always re-evaluate server-side; never trust a client-supplied evaluation result.
    let evaluation = CommandPolicy::evaluate_pipeline_policy(segments, &ctx)?;
    if evaluation.action != AgentPolicyAction::AgentSafe {
        return Ok(PipelineSafeExecuteResponse {
            executed: false,
            evaluation,
            pipeline_run_id: None,
            result: None,
        });
    }
    let Some(safe_cmd) = evaluation.safe_command() else {
        return Err("Pipeline evaluation returned AgentSafe without a typed witness".to_string());
    };
    let pipeline_run_id = format!("pipe_{}", uuid::Uuid::new_v4().simple());
    let request = build_pipeline_safe_command_request(
        format!("{}:0:safe", pipeline_run_id),
        safe_cmd,
        session_id,
        pane_id,
        &pipeline_run_id,
        live_cwd,
    );
    let result = supervisor
        .execute_pipeline_safe_request(pty, safe_cmd, &request)
        .await
        .map_err(|e| e.to_string())?;
    record_pipeline_auto_audit(
        &pipeline_run_id,
        safe_cmd.raw_composed_command(),
        &evaluation.reason,
        result.exit_code,
        history_store,
        now_ms,
    )
    .map_err(|e| format!("{e:?}"))?;

    Ok(PipelineSafeExecuteResponse {
        executed: true,
        evaluation,
        pipeline_run_id: Some(pipeline_run_id),
        result: Some(result),
    })
}

pub(crate) async fn pipeline_submit_approval_impl(
    pty: &PtyManager,
    approval_registry: &tokio::sync::Mutex<ApprovalRegistry>,
    history_store: &HistoryStore,
    session_id: &str,
    pane_id: Option<String>,
    segments: &[String],
    now_ms: i64,
) -> Result<PipelineApprovalSubmitResponse, String> {
    let live_cwd = resolve_pipeline_live_cwd(pty, session_id).await?;
    let cwd_path = std::path::Path::new(&live_cwd);
    let ctx = AgentNormalizationContext::with_workspace_and_cwd_paths(
        Some(cwd_path),
        Some(cwd_path),
        false,
    );
    // Always re-evaluate server-side; only AgentReview pipelines may be submitted.
    let evaluation = CommandPolicy::evaluate_pipeline_policy(segments, &ctx)?;
    if evaluation.action != AgentPolicyAction::AgentReview {
        return Ok(PipelineApprovalSubmitResponse {
            submitted: false,
            evaluation,
            pipeline_run_id: None,
            approval_id: None,
            display: None,
        });
    }
    let pipeline_run_id = format!("pipe_{}", uuid::Uuid::new_v4().simple());
    let approval_id = format!("apr_{}_0", pipeline_run_id);
    let submit_res = {
        let mut reg_guard = approval_registry.lock().await;
        reg_guard
            .submit_step_command_with_audit(
                ApprovalRequestParams {
                    approval_id: approval_id.clone(),
                    run_id: pipeline_run_id.clone(),
                    step_index: 0,
                    session_id: session_id.to_string(),
                    pane_id,
                    workspace_root: Some(live_cwd.clone()),
                    cwd: live_cwd.clone(),
                    raw_command: evaluation.composed_command.clone(),
                    created_at_ms: now_ms,
                    timeout_ms: None,
                },
                &ctx,
                Some(history_store),
            )
            .map_err(|e| format!("{e:?}"))?
    };

    match submit_res {
        AgentApprovalSubmitResult::Pending { display } => Ok(PipelineApprovalSubmitResponse {
            submitted: true,
            evaluation,
            pipeline_run_id: Some(pipeline_run_id),
            approval_id: Some(approval_id),
            display: Some(display),
        }),
        AgentApprovalSubmitResult::Blocked { blocked } => Err(format!(
            "Pipeline blocked and cannot be submitted for approval: {}",
            blocked.reason
        )),
        AgentApprovalSubmitResult::Safe { reason, .. } => Err(format!(
            "Pipeline unexpectedly classified as AgentSafe during approval submit: {reason}"
        )),
    }
}

pub(crate) async fn pipeline_execute_approved_impl(
    pty: &PtyManager,
    supervisor: &agent::ProcessSupervisor,
    approval_registry: &tokio::sync::Mutex<ApprovalRegistry>,
    history_store: &HistoryStore,
    session_id: &str,
    pane_id: Option<String>,
    pipeline_run_id: &str,
    segments: Vec<String>,
    now_ms: i64,
) -> Result<CommandResult, String> {
    if !pipeline_run_id.starts_with("pipe_") {
        return Err(format!(
            "Invalid pipeline_run_id '{}': must start with 'pipe_'",
            pipeline_run_id
        ));
    }
    let approval_id = format!("apr_{}_0", pipeline_run_id);
    let stored_cwd = {
        let reg_guard = approval_registry.lock().await;
        reg_guard
            .get(&approval_id)
            .ok_or_else(|| format!("Unknown approval_id '{approval_id}' for pipeline run"))?
            .cwd
            .clone()
    };
    let request = build_pipeline_approved_command_request(
        pipeline_run_id,
        &approval_id,
        session_id,
        pane_id,
        segments,
        approval_registry,
    )
    .await
    .map_err(|e| e.to_string())?;
    let cwd_path = std::path::Path::new(&stored_cwd);
    let ctx = AgentNormalizationContext::with_workspace_and_cwd_paths(
        Some(cwd_path),
        Some(cwd_path),
        false,
    );
    supervisor
        .execute_pipeline_approved_request(
            pty,
            approval_registry,
            history_store,
            &ctx,
            pipeline_run_id,
            &approval_id,
            &request,
            now_ms,
        )
        .await
        .map_err(|e| e.to_string())
}

#[tauri::command]
async fn pipeline_evaluate(
    state: State<'_, AppState>,
    session_id: String,
    segments: Vec<String>,
) -> Result<PipelinePolicyEvaluation, String> {
    pipeline_evaluate_impl(&state.pty_manager, &session_id, &segments).await
}

#[tauri::command]
async fn pipeline_execute_safe(
    state: State<'_, AppState>,
    session_id: String,
    pane_id: Option<String>,
    segments: Vec<String>,
) -> Result<PipelineSafeExecuteResponse, String> {
    let supervisor = state.agent_run_registry.supervisor();
    pipeline_execute_safe_impl(
        &state.pty_manager,
        supervisor.as_ref(),
        &state.history_store,
        &session_id,
        pane_id,
        &segments,
        current_epoch_ms(),
    )
    .await
}

#[tauri::command]
async fn pipeline_submit_approval(
    state: State<'_, AppState>,
    session_id: String,
    pane_id: Option<String>,
    segments: Vec<String>,
) -> Result<PipelineApprovalSubmitResponse, String> {
    pipeline_submit_approval_impl(
        &state.pty_manager,
        &state.approval_registry,
        &state.history_store,
        &session_id,
        pane_id,
        &segments,
        current_epoch_ms(),
    )
    .await
}

#[tauri::command]
async fn pipeline_execute_approved(
    state: State<'_, AppState>,
    session_id: String,
    pane_id: Option<String>,
    pipeline_run_id: String,
    segments: Vec<String>,
) -> Result<CommandResult, String> {
    let supervisor = state.agent_run_registry.supervisor();
    pipeline_execute_approved_impl(
        &state.pty_manager,
        supervisor.as_ref(),
        &state.approval_registry,
        &state.history_store,
        &session_id,
        pane_id,
        &pipeline_run_id,
        segments,
        current_epoch_ms(),
    )
    .await
}

// --- Kitty Graphics Commands ---

#[tauri::command]
fn kitty_read_file(
    path: String,
    allowed_dir: Option<String>,
    max_bytes: Option<usize>,
    max_dimension: Option<u32>,
    is_temp: Option<bool>,
) -> Result<kitty::KittyFileData, String> {
    let limit_bytes = max_bytes.unwrap_or(16 * 1024 * 1024);
    let limit_dim = max_dimension.unwrap_or(4096);
    kitty::read_kitty_file(
        &path,
        allowed_dir.as_deref(),
        limit_bytes,
        limit_dim,
        is_temp.unwrap_or(false),
    )
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    let pty_manager = Arc::new(PtyManager::new());
    let config_manager = ConfigManager::new();
    let ai_credential_store = ai_backend::AiCredentialStore::new();
    let ai_capability_registry = Arc::new(ai_backend::CapabilityRegistry::new());
    let shell_integration_manager = ShellIntegrationManager::new();
    let history_store = Arc::new(HistoryStore::open_default());
    let watchdog_service = WatchdogService::new();
    let approval_registry = Arc::new(tokio::sync::Mutex::new(ApprovalRegistry::new()));
    let agent_run_registry = AgentRunRegistry::new();
    let startup_cfg = config_manager.load();
    history_store.set_retention_policy((&startup_cfg.history).into());
    let _ = history_store.prune_expired_and_oversized();

    // Clean up stale autosaves (> 7 days) on startup
    let _ = clean_stale_autosaves(AUTOSAVE_STALE_SECS);

    let state = AppState {
        pty_manager,
        config_manager,
        ai_credential_store,
        ai_capability_registry,
        shell_integration_manager,
        history_store,
        watchdog_service,
        approval_registry,
        agent_run_registry,
    };

    tauri::Builder::default()
        .plugin(tauri_plugin_opener::init())
        .plugin(tauri_plugin_clipboard_manager::init())
        .manage(state)
        .invoke_handler(tauri::generate_handler![
            create_pty,
            start_pty,
            pause_pty,
            resume_pty,
            write_pty,
            resize_pty,
            close_pty,
            get_session_cwd,
            update_session_cwd,
            get_shell_integration_status,
            get_shell_integration_nonce,
            mark_shell_integration_fallback,
            get_git_status,
            git_stage_file,
            git_unstage_file,
            git_stage_all,
            git_unstage_all,
            git_discard_file,
            git_commit,
            git_get_branches,
            git_checkout_branch,
            git_get_diff,
            git_push,
            git_pull,
            git_generate_commit_message,
            read_file,
            write_file,
            read_directory,
            create_file,
            create_directory,
            delete_entry,
            delete_file,
            rename_entry,
            rename_file,
            reveal_in_file_manager,
            check_ollama_status,
            ai_backend_check_connection,
            ai_backend_get_auth_status,
            ai_backend_set_auth,
            ai_backend_clear_auth,
            ai_backend_migrate_localhost_endpoint,
            ai_backend_validate_endpoint,
            evaluate_command_policy,
            generate_command,
            explain_error,
            stream_ai_chat,
            ai_edit_code,
            get_project_rules,
            get_config,
            save_config,
            save_wallpaper_file,
            pick_wallpaper_file,
            validate_wallpaper_path,
            get_system_info,
            kitty_read_file,
            log_kitty_debug,
            history_upsert_record,
            history_get_record,
            history_query_records,
            history_delete_record,
            history_delete_session_records,
            history_clear_records,
            history_get_stats,
            history_query_audit_log,
            history_query_watchdog_audit_log,
            history_delete_before,
            history_prune_now,
            history_migrate_legacy,
            history_query_ai_context,
            watchdog_ingest_execution_record,
            watchdog_ingest_terminal_event,
            watchdog_run_diagnosis,
            watchdog_get_metrics,
            agent_create_approval_request,
            agent_list_approval_items,
            agent_approve_approval_request,
            agent_deny_approval_request,
            agent_start_run,
            agent_resume_run,
            agent_cancel_run,
            agent_get_run_snapshot,
            pipeline_evaluate,
            pipeline_execute_safe,
            pipeline_submit_approval,
            pipeline_execute_approved,
            editor_open_file,
            editor_save_file,
            editor_save_autosave,
            editor_save_autosave_snapshot,
            editor_get_autosave_history,
            editor_load_autosave_content,
            editor_remove_autosave,
            native_clipboard_write,
            native_clipboard_read,
        ])
        .run(tauri::generate_context!())
        .expect("error while running Waddle terminal application");
}

#[cfg(test)]
mod step6_7_tests {
    use super::enforce_pty_write_policy;

    #[test]
    fn test_step6_7_write_pty_enforces_rust_policy_even_when_ui_bypassed() {
        // PolicyAction::Block MUST fail even if caller passes confirmed: Some(true)
        let err_block = enforce_pty_write_policy("rm -rf /\n", Some(true)).unwrap_err();
        assert!(err_block.contains("blocked by Rust security policy"));

        let err_mkfs = enforce_pty_write_policy("mkfs.ext4 /dev/sda1\n", Some(true)).unwrap_err();
        assert!(err_mkfs.contains("blocked by Rust security policy"));

        // PolicyAction::Review MUST fail if UI modal confirmation is omitted or false
        assert!(enforce_pty_write_policy("sudo systemctl restart nginx\n", None).is_err());
        assert!(enforce_pty_write_policy("sudo systemctl restart nginx\n", Some(false)).is_err());

        // PolicyAction::Review succeeds ONLY when confirmed == Some(true)
        assert!(enforce_pty_write_policy("sudo systemctl restart nginx\n", Some(true)).is_ok());

        // PolicyAction::Safe is allowed directly
        assert!(enforce_pty_write_policy("git status\n", None).is_ok());
    }
}

#[cfg(test)]
mod pty_shell_tests {
    use super::resolve_effective_pty_shell;

    #[test]
    fn test_resolve_effective_pty_shell_precedence_and_blanks() {
        // Explicit argument wins over configured terminal.shell
        assert_eq!(
            resolve_effective_pty_shell(
                Some("/bin/bash".to_string()),
                Some("/usr/bin/zsh".to_string())
            ),
            Some("/bin/bash".to_string())
        );
        // Configured terminal.shell applies when argument is omitted
        assert_eq!(
            resolve_effective_pty_shell(None, Some("/usr/bin/zsh".to_string())),
            Some("/usr/bin/zsh".to_string())
        );
        // Whitespace-only or empty argument falls back to configured terminal.shell
        assert_eq!(
            resolve_effective_pty_shell(
                Some("   ".to_string()),
                Some(" /usr/bin/zsh ".to_string())
            ),
            Some("/usr/bin/zsh".to_string())
        );
        // Whitespace-only or empty config returns None ($SHELL fallback in PtyManager)
        assert_eq!(
            resolve_effective_pty_shell(None, Some("".to_string())),
            None
        );
        assert_eq!(
            resolve_effective_pty_shell(None, Some("  \t  ".to_string())),
            None
        );
        assert_eq!(resolve_effective_pty_shell(None, None), None);
        // Nonexistent paths are passed through unmodified (PtyManager handles errors)
        assert_eq!(
            resolve_effective_pty_shell(None, Some("/nonexistent/shell".to_string())),
            Some("/nonexistent/shell".to_string())
        );
    }
}

#[cfg(test)]
mod step9_4_pipeline_tests {
    use super::*;
    use crate::agent::ProcessSupervisor;
    use crate::agent_review::ApprovalState;
    use crate::execution_types::CommandState;
    use std::time::Duration;

    struct TempDir(std::path::PathBuf);
    impl TempDir {
        fn new(label: &str) -> Self {
            let dir = std::env::temp_dir().join(format!(
                "waddle_step9_4_{}_{}",
                label,
                uuid::Uuid::new_v4().simple()
            ));
            let _ = std::fs::remove_dir_all(&dir);
            std::fs::create_dir_all(&dir).unwrap();
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o755)).unwrap();
            }
            Self(dir)
        }
    }
    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    #[cfg(target_os = "linux")]
    fn collect_proc_diagnostics(pid: u32) -> String {
        let stat_raw = std::fs::read_to_string(format!("/proc/{pid}/stat"));
        let stat_summary = match stat_raw {
            Ok(ref s) => {
                if let (Some(lp), Some(rp)) = (s.find('('), s.rfind(')')) {
                    let comm = &s[lp + 1..rp];
                    let fields: Vec<&str> = s[rp + 2..].split_whitespace().collect();
                    let state = fields.first().copied().unwrap_or("?");
                    let ppid = fields.get(1).copied().unwrap_or("?");
                    let pgrp = fields.get(2).copied().unwrap_or("?");
                    let session = fields.get(3).copied().unwrap_or("?");
                    let tty_nr = fields.get(4).copied().unwrap_or("?");
                    let tpgid = fields.get(5).copied().unwrap_or("?");
                    let fg_match = if pgrp != "?" && tpgid != "?" {
                        (pgrp == tpgid).to_string()
                    } else {
                        "unknown".to_string()
                    };
                    format!(
                        "comm={comm} state={state} ppid={ppid} pgrp={pgrp} session={session} tty_nr={tty_nr} tpgid={tpgid} fg_match={fg_match}"
                    )
                } else {
                    format!("unparseable_stat={s:?}")
                }
            }
            Err(e) => format!("stat_err={e}"),
        };

        let status_summary = match std::fs::read_to_string(format!("/proc/{pid}/status")) {
            Ok(status) => status
                .lines()
                .filter(|line| {
                    matches!(
                        line.split(':').next(),
                        Some(
                            "State"
                                | "SigPnd"
                                | "ShdPnd"
                                | "SigBlk"
                                | "SigIgn"
                                | "SigCgt"
                                | "TracerPid"
                        )
                    )
                })
                .collect::<Vec<_>>()
                .join(" | "),
            Err(e) => format!("status_err={e}"),
        };

        let wchan = match std::fs::read_to_string(format!("/proc/{pid}/wchan")) {
            Ok(w) => w.trim().to_string(),
            Err(e) => format!("unavailable({e})"),
        };

        // Scan /proc/*/stat for direct children (works even without CONFIG_PROC_CHILDREN).
        let mut children = Vec::new();
        if let Ok(entries) = std::fs::read_dir("/proc") {
            for entry in entries.flatten() {
                let name = entry.file_name();
                let Ok(cpid) = name.to_string_lossy().parse::<u32>() else {
                    continue;
                };
                if cpid == pid {
                    continue;
                }
                let Ok(cs) = std::fs::read_to_string(format!("/proc/{cpid}/stat")) else {
                    continue;
                };
                if let (Some(lp), Some(rp)) = (cs.find('('), cs.rfind(')')) {
                    let ccomm = &cs[lp + 1..rp];
                    let fields: Vec<&str> = cs[rp + 2..].split_whitespace().collect();
                    let cstate = fields.first().copied().unwrap_or("?");
                    let cppid = fields.get(1).and_then(|v| v.parse::<u32>().ok());
                    if cppid == Some(pid) {
                        let cwchan = std::fs::read_to_string(format!("/proc/{cpid}/wchan"))
                            .map(|w| w.trim().to_string())
                            .unwrap_or_else(|e| format!("err({e})"));
                        children.push(format!("{cpid}:{cstate}:{ccomm}:wchan={cwchan}"));
                    }
                }
            }
        }
        let children_summary = if children.is_empty() {
            "none".to_string()
        } else {
            children.join(", ")
        };

        let syscall_summary = match std::fs::read_to_string(format!("/proc/{pid}/syscall")) {
            Ok(raw) => {
                let trimmed = raw.trim();
                let parts: Vec<&str> = trimmed.split_whitespace().collect();
                let decoded = match parts.first().copied() {
                    Some("7") => {
                        let nfds = parts.get(2).copied().unwrap_or("?");
                        let timeout = parts.get(3).copied().unwrap_or("?");
                        format!(" (x86_64 poll nfds={nfds} timeout_ms={timeout})")
                    }
                    Some("271") => {
                        let nfds = parts.get(2).copied().unwrap_or("?");
                        let tsp = parts.get(3).copied().unwrap_or("?");
                        format!(" (x86_64 ppoll nfds={nfds} tsp_ptr={tsp})")
                    }
                    Some("270") => {
                        let nfds = parts.get(1).copied().unwrap_or("?");
                        let tsp = parts.get(5).copied().unwrap_or("?");
                        format!(" (x86_64 pselect6 nfds={nfds} tsp_ptr={tsp})")
                    }
                    Some("0") => {
                        let fd = parts.get(1).copied().unwrap_or("?");
                        let count = parts.get(3).copied().unwrap_or("?");
                        format!(" (x86_64 read fd={fd} count={count})")
                    }
                    _ => String::new(),
                };
                format!("{trimmed}{decoded}")
            }
            Err(e) => format!("unavailable({e})"),
        };

        let mut fds: Vec<(u32, String)> = Vec::new();
        if let Ok(entries) = std::fs::read_dir(format!("/proc/{pid}/fd")) {
            for entry in entries.flatten() {
                let Ok(fd_num) = entry.file_name().to_string_lossy().parse::<u32>() else {
                    continue;
                };
                let target = std::fs::read_link(entry.path())
                    .map(|p| p.to_string_lossy().into_owned())
                    .unwrap_or_else(|e| format!("err({e})"));
                fds.push((fd_num, target));
            }
        }
        fds.sort_by_key(|(n, _)| *n);
        let fd_summary = if fds.is_empty() {
            "none_or_unreadable".to_string()
        } else {
            fds.iter()
                .map(|(n, t)| format!("{n}->{t}"))
                .collect::<Vec<_>>()
                .join(", ")
        };

        let io_summary = match std::fs::read_to_string(format!("/proc/{pid}/io")) {
            Ok(io) => io
                .lines()
                .filter(|line| {
                    matches!(
                        line.split(':').next(),
                        Some("rchar" | "wchar" | "syscr" | "syscw" | "read_bytes" | "write_bytes")
                    )
                })
                .collect::<Vec<_>>()
                .join(" | "),
            Err(e) => format!("unavailable({e})"),
        };

        let environ_summary = match std::fs::read(format!("/proc/{pid}/environ")) {
            Ok(bytes) => bytes
                .split(|b| *b == 0)
                .filter(|entry| !entry.is_empty())
                .filter_map(|entry| std::str::from_utf8(entry).ok())
                .filter(|kv| {
                    let key = kv.split('=').next().unwrap_or("");
                    matches!(
                        key,
                        "TERM"
                            | "COLORTERM"
                            | "PROMPT_COMMAND"
                            | "PS1"
                            | "PS0"
                            | "SHELL"
                            | "HOME"
                            | "PWD"
                            | "ENV"
                    ) || key.starts_with("WADDLE_")
                        || key.starts_with("BASH")
                        || key.starts_with("KITTY_")
                })
                .collect::<Vec<_>>()
                .join(" | "),
            Err(e) => format!("unavailable({e})"),
        };

        format!(
            "proc=[{stat_summary}] status=[{status_summary}] wchan=[{wchan}] \
             children=[{children_summary}] syscall=[{syscall_summary}] \
             fds=[{fd_summary}] io=[{io_summary}] environ=[{environ_summary}]"
        )
    }

    #[cfg(not(target_os = "linux"))]
    fn collect_proc_diagnostics(_pid: u32) -> String {
        "proc_diagnostics=unsupported_non_linux".to_string()
    }

    async fn probe_shell_vars(
        pty: &PtyManager,
        session_id: &str,
        rx: &mut tokio::sync::mpsc::UnboundedReceiver<String>,
    ) -> String {
        let mut init_buf = String::new();
        while let Ok(chunk) = rx.try_recv() {
            if init_buf.len() < 512 {
                let rem = 512 - init_buf.len();
                let take = chunk
                    .char_indices()
                    .take_while(|(i, c)| i + c.len_utf8() <= rem)
                    .last()
                    .map(|(i, c)| i + c.len_utf8())
                    .unwrap_or(0);
                init_buf.push_str(&chunk[..take]);
            }
        }

        // Send a sacrificial warmup line to absorb first-byte corruption observed in round #4.
        let warmup_write = pty.write(session_id, "echo __DIAG_WARMUP__\n").await;
        let warmup_deadline = tokio::time::Instant::now() + Duration::from_millis(400);
        let mut warmup_buf = String::new();
        while let Ok(Some(chunk)) = tokio::time::timeout_at(warmup_deadline, rx.recv()).await {
            if warmup_buf.len() < 512 {
                let rem = 512 - warmup_buf.len();
                let take = chunk
                    .char_indices()
                    .take_while(|(i, c)| i + c.len_utf8() <= rem)
                    .last()
                    .map(|(i, c)| i + c.len_utf8())
                    .unwrap_or(0);
                warmup_buf.push_str(&chunk[..take]);
            }
        }

        let cmd = "printf '__D_START__\\n'; declare -p PS1 PROMPT_COMMAND PS0 2>&1; printf '__D_HAS_A='; [[ \"${PS1:-}\" == *\"133;A\"* ]] && echo yes || echo no; printf '__D_HAS_B='; [[ \"${PS1:-}\" == *\"133;B\"* ]] && echo yes || echo no; printf '__D_END__\\n'\n";
        let cmd_write = pty.write(session_id, cmd).await;
        let deadline = tokio::time::Instant::now() + Duration::from_secs(3);
        let mut out = String::new();
        while let Ok(Some(chunk)) = tokio::time::timeout_at(deadline, rx.recv()).await {
            if out.len() < 4096 {
                let rem = 4096 - out.len();
                let take = chunk
                    .char_indices()
                    .take_while(|(i, c)| i + c.len_utf8() <= rem)
                    .last()
                    .map(|(i, c)| i + c.len_utf8())
                    .unwrap_or(0);
                out.push_str(&chunk[..take]);
            }
            if out.contains("__D_END__\r\n") || out.contains("__D_END__\n") {
                break;
            }
        }
        format!(
            "warmup_write={warmup_write:?} cmd_write={cmd_write:?} init={init_buf:?} warmup={warmup_buf:?} out={out:?}"
        )
    }

    async fn setup_bash_pty(ws: &TempDir, label: &str) -> (PtyManager, String, ProcessSupervisor) {
        let pty = PtyManager::new();
        let si_mgr = ShellIntegrationManager::with_base_dir(ws.0.join("shell-integration"));
        let spawn_started = std::time::Instant::now();
        let info = pty
            .create_pty_internal(
                None,
                PtyCreateOptions {
                    rows: 24,
                    cols: 200,
                    cwd: Some(ws.0.to_string_lossy().into_owned()),
                    shell: Some("/bin/bash".to_string()),
                },
                &si_mgr,
                shell_integration::ShellIntegrationMode::Auto,
            )
            .await
            .unwrap();
        let spawn_elapsed = spawn_started.elapsed();
        let bash_script = si_mgr.bash_script_path();
        if info.shell_integration.state != shell_integration::ShellIntegrationState::Active {
            panic!(
                "[diag:{label}] shell integration not Active: state={:?}, status={:?}, \
                 spawn_ms={}, script_exists={}, pid={}",
                info.shell_integration.state,
                info.shell_integration,
                spawn_elapsed.as_millis(),
                bash_script.exists(),
                info.pid
            );
        }

        // Independent observer to capture bytes received during wait_for_shell_prompt
        // without changing product code.
        let mut diag_rx = pty.subscribe_output(&info.id).await.unwrap();
        let supervisor =
            ProcessSupervisor::with_timeouts(Duration::from_secs(10), Duration::from_secs(3));
        let wait_started = std::time::Instant::now();
        // Diagnostic run #3 (Step 9.4 CI PromptTimeout investigation): keep 60s wait for
        // comparability and collect /proc state + children + observer channel state before closing.
        let wait_res = supervisor
            .wait_for_shell_prompt(&pty, &info.id, Duration::from_secs(60))
            .await;
        let wait_elapsed = wait_started.elapsed();
        let total_elapsed = spawn_started.elapsed();

        if let Err(err) = wait_res {
            let mut captured = String::new();
            let mut chunk_count = 0usize;
            let mut total_bytes = 0usize;
            while let Ok(chunk) = diag_rx.try_recv() {
                chunk_count += 1;
                total_bytes += chunk.len();
                if captured.len() < 1024 {
                    let rem = 1024 - captured.len();
                    let take = chunk
                        .char_indices()
                        .take_while(|(i, c)| i + c.len_utf8() <= rem)
                        .last()
                        .map(|(i, c)| i + c.len_utf8())
                        .unwrap_or(0);
                    captured.push_str(&chunk[..take]);
                }
            }
            let rx_closed = diag_rx.is_closed();
            let rx_empty = diag_rx.is_empty();
            let alive = pty.is_session_alive(&info.id).await;
            let lock_holder = pty.session_lock_holder(&info.id).await.ok().flatten();
            let script_exists = bash_script.exists();
            // Collect /proc diagnostics BEFORE writing probe or closing the PTY session.
            let proc_diag = collect_proc_diagnostics(info.pid);

            // Diagnostic run #5: send warmup line (absorbs first-byte corruption) then dump
            // PS1 / PROMPT_COMMAND / PS0 + explicit 133;A / 133;B substring checks on BOTH
            // the failing session and a control session created via provision_headless_with_shell_integration.
            let fail_probe = probe_shell_vars(&pty, &info.id, &mut diag_rx).await;

            // Control session using the passing ExecutionContextRegistry provision path.
            let ctrl_ws = TempDir::new(&format!("{label}_ctrl"));
            let ctrl_pty = PtyManager::new();
            let ctrl_sup =
                ProcessSupervisor::with_timeouts(Duration::from_secs(10), Duration::from_secs(3));
            let mut ctrl_contexts = crate::agent::ExecutionContextRegistry::new();
            let ctrl_run = AgentRun::new_default(format!("run_diag_ctrl_{label}"), "init").unwrap();
            let ctrl_si_mgr = ShellIntegrationManager::with_base_dir(ctrl_ws.0.join("si"));
            let ctrl_spawn_started = std::time::Instant::now();
            let ctrl_ctx = ctrl_contexts
                .provision_headless_with_shell_integration(
                    &ctrl_pty,
                    &ctrl_run,
                    PtyCreateOptions {
                        rows: 24,
                        cols: 80,
                        cwd: Some(ctrl_ws.0.to_string_lossy().into_owned()),
                        shell: Some("/bin/bash".to_string()),
                    },
                    &ctrl_si_mgr,
                    shell_integration::ShellIntegrationMode::Auto,
                    100,
                )
                .await
                .unwrap();
            let ctrl_spawn_ms = ctrl_spawn_started.elapsed().as_millis();
            let mut ctrl_rx = ctrl_pty
                .subscribe_output(&ctrl_ctx.session_id)
                .await
                .unwrap();
            let ctrl_wait_started = std::time::Instant::now();
            let ctrl_wait_res = ctrl_sup
                .wait_for_shell_prompt(&ctrl_pty, &ctrl_ctx.session_id, Duration::from_secs(5))
                .await;
            let ctrl_wait_ms = ctrl_wait_started.elapsed().as_millis();
            let ctrl_probe = probe_shell_vars(&ctrl_pty, &ctrl_ctx.session_id, &mut ctrl_rx).await;
            let _ = ctrl_pty.close(&ctrl_ctx.session_id).await;

            let _ = pty.close(&info.id).await;
            panic!(
                "[diag:{label}] wait_for_shell_prompt failed: err={err:?}, \
                 si_state={:?}, pid={pid}, alive={alive}, lock_holder={lock_holder:?}, \
                 rx_closed={rx_closed}, rx_empty={rx_empty}, script_exists={script_exists}, \
                 spawn_ms={spawn_ms}, wait_ms={wait_ms}, total_ms={total_ms}, \
                 chunks={chunk_count}, total_bytes={total_bytes}, preview={captured:?}, {proc_diag}, \
                 fail_probe=[{fail_probe}], \
                 ctrl=[spawn_ms={ctrl_spawn_ms} wait_ms={ctrl_wait_ms} wait_res={ctrl_wait_res:?} probe=[{ctrl_probe}]]",
                info.shell_integration.state,
                pid = info.pid,
                spawn_ms = spawn_elapsed.as_millis(),
                wait_ms = wait_elapsed.as_millis(),
                total_ms = total_elapsed.as_millis(),
            );
        }
        eprintln!(
            "[diag:{label}] ok: si_state={:?}, pid={}, spawn_ms={}, wait_ms={}, total_ms={}",
            info.shell_integration.state,
            info.pid,
            spawn_elapsed.as_millis(),
            wait_elapsed.as_millis(),
            total_elapsed.as_millis(),
        );
        (pty, info.id, supervisor)
    }

    #[tokio::test]
    async fn pipeline_safe_executes_without_approval_and_writes_auto_audit() {
        let ws = TempDir::new("safe");
        let (pty, session_id, supervisor) = setup_bash_pty(&ws, "safe").await;
        let store = HistoryStore::open_in_memory().unwrap();
        let segments = vec!["pwd".to_string()];

        let eval = pipeline_evaluate_impl(&pty, &session_id, &segments)
            .await
            .unwrap();
        assert_eq!(eval.action, AgentPolicyAction::AgentSafe);

        let safe_res = pipeline_execute_safe_impl(
            &pty,
            &supervisor,
            &store,
            &session_id,
            Some("pane-pipe-1".to_string()),
            &segments,
            1_000,
        )
        .await
        .unwrap();
        assert!(safe_res.executed);
        let run_id = safe_res.pipeline_run_id.unwrap();
        assert!(run_id.starts_with("pipe_"));
        let result = safe_res.result.unwrap();
        assert_eq!(result.status, CommandState::Completed);
        assert_eq!(result.exit_code, Some(0));
        assert!(result.started_at_ms.is_some());
        assert!(result.finished_at_ms.is_some());
        assert_eq!(result.termination_reason, None);

        let audit = store.query_audit_entries(Some(&run_id), None).unwrap();
        assert_eq!(audit.len(), 1);
        assert_eq!(audit[0].approval_status, "auto");
        assert_eq!(audit[0].step_index, 0);
        assert_eq!(audit[0].exit_code, Some(0));

        // Session must be unlocked after completion.
        assert_eq!(pty.session_lock_holder(&session_id).await.unwrap(), None);

        // Busy/locked session (held by an Agent run) must fail closed.
        pty.lock_session_for_run(&session_id, "run_other_agent")
            .await
            .unwrap();
        let busy_err = pipeline_execute_safe_impl(
            &pty,
            &supervisor,
            &store,
            &session_id,
            Some("pane-pipe-1".to_string()),
            &segments,
            1_100,
        )
        .await
        .unwrap_err();
        assert!(busy_err.contains("already locked"));

        let _ = pty
            .unlock_session_for_run(&session_id, "run_other_agent")
            .await;
        let _ = pty.close(&session_id).await;
    }

    #[tokio::test]
    async fn pipeline_review_requires_approval_consumes_ticket_once_and_blocks_double_run() {
        let ws = TempDir::new("review");
        std::fs::write(ws.0.join("app.log"), "ok\nerror one\nerror two\n").unwrap();
        let (pty, session_id, supervisor) = setup_bash_pty(&ws, "review").await;
        let store = HistoryStore::open_in_memory().unwrap();
        let registry = tokio::sync::Mutex::new(ApprovalRegistry::new());
        let segments = vec![
            "cat app.log".to_string(),
            "grep -i \"error\"".to_string(),
            "wc -l".to_string(),
        ];

        // 1. Evaluate -> AgentReview
        let eval = pipeline_evaluate_impl(&pty, &session_id, &segments)
            .await
            .unwrap();
        assert_eq!(eval.action, AgentPolicyAction::AgentReview);

        // 2. Submit approval -> Pending (no command executed yet)
        let submit = pipeline_submit_approval_impl(
            &pty,
            &registry,
            &store,
            &session_id,
            Some("pane-pipe-2".to_string()),
            &segments,
            2_000,
        )
        .await
        .unwrap();
        assert!(submit.submitted);
        let run_id = submit.pipeline_run_id.unwrap();
        let approval_id = submit.approval_id.unwrap();
        assert!(run_id.starts_with("pipe_"));
        assert_eq!(approval_id, format!("apr_{}_0", run_id));
        assert_eq!(
            registry.lock().await.get(&approval_id).unwrap().state,
            ApprovalState::Pending
        );

        // 3. Unapproved execution MUST fail closed
        let unapproved_err = pipeline_execute_approved_impl(
            &pty,
            &supervisor,
            &registry,
            &store,
            &session_id,
            Some("pane-pipe-2".to_string()),
            &run_id,
            segments.clone(),
            2_100,
        )
        .await
        .unwrap_err();
        assert!(!unapproved_err.is_empty());

        // 4. Approve via existing ApprovalRegistry flow
        {
            let cwd_path = ws.0.as_path();
            let ctx = AgentNormalizationContext::with_workspace_and_cwd_paths(
                Some(cwd_path),
                Some(cwd_path),
                false,
            );
            registry
                .lock()
                .await
                .approve_single_step_display_with_audit(
                    &approval_id,
                    2_200,
                    None,
                    &ctx,
                    Some(&store),
                )
                .unwrap();
        }
        assert_eq!(
            registry.lock().await.get(&approval_id).unwrap().state,
            ApprovalState::ApprovedNotExecuted
        );

        // 5. Execute after approval -> ticket consumed once, result recorded, session unlocked
        let res = pipeline_execute_approved_impl(
            &pty,
            &supervisor,
            &registry,
            &store,
            &session_id,
            Some("pane-pipe-2".to_string()),
            &run_id,
            segments.clone(),
            2_300,
        )
        .await
        .unwrap();
        assert_eq!(res.status, CommandState::Completed);
        assert_eq!(res.exit_code, Some(0));
        assert!(res.output_masked.contains('2'));
        assert!(res.started_at_ms.is_some());
        assert!(res.finished_at_ms.is_some());
        assert_eq!(res.termination_reason, None);
        assert_eq!(
            registry.lock().await.get(&approval_id).unwrap().state,
            ApprovalState::Consumed
        );
        assert_eq!(pty.session_lock_holder(&session_id).await.unwrap(), None);

        // 6. Audit rows include awaiting_approval and approved entries for run_id
        let audit = store.query_audit_entries(Some(&run_id), None).unwrap();
        assert!(audit
            .iter()
            .any(|e| e.approval_status == "awaiting_approval"));
        assert!(audit.iter().any(|e| e.approval_status == "approved"));
        assert!(audit
            .iter()
            .any(|e| e.approval_status == "approved" && e.exit_code == Some(0)));

        // 7. Double consume MUST fail closed
        let double_err = pipeline_execute_approved_impl(
            &pty,
            &supervisor,
            &registry,
            &store,
            &session_id,
            Some("pane-pipe-2".to_string()),
            &run_id,
            segments,
            2_400,
        )
        .await
        .unwrap_err();
        assert!(!double_err.is_empty());

        // 8. Block pipeline MUST NOT submit approval
        let block_submit = pipeline_submit_approval_impl(
            &pty,
            &registry,
            &store,
            &session_id,
            Some("pane-pipe-2".to_string()),
            &["cat app.log".to_string(), "rm -f app.log".to_string()],
            2_500,
        )
        .await
        .unwrap();
        assert!(!block_submit.submitted);
        assert_eq!(
            block_submit.evaluation.action,
            AgentPolicyAction::AgentBlock
        );
        assert!(block_submit.approval_id.is_none());

        let _ = pty.close(&session_id).await;
    }

    #[tokio::test]
    async fn pipeline_safe_adapter_rejects_mismatched_command_request() {
        let ws = TempDir::new("safe_mismatch");
        let (pty, session_id, supervisor) = setup_bash_pty(&ws, "safe_mismatch").await;
        let cwd_str = ws.0.to_string_lossy().into_owned();
        let cwd_path = ws.0.as_path();
        let ctx = AgentNormalizationContext::with_workspace_and_cwd_paths(
            Some(cwd_path),
            Some(cwd_path),
            false,
        );
        let eval = CommandPolicy::evaluate_pipeline_policy(&["pwd".to_string()], &ctx).unwrap();
        let safe_cmd = eval.safe_command().unwrap();
        let mut req = build_pipeline_safe_command_request(
            "req-pipe-fc".to_string(),
            safe_cmd,
            &session_id,
            Some("pane-1".to_string()),
            "pipe_test_fc",
            cwd_str,
        );
        req.raw_command = "echo TAMPERED".to_string();
        let err = supervisor
            .execute_pipeline_safe_request(&pty, safe_cmd, &req)
            .await
            .unwrap_err();
        assert!(matches!(
            err,
            agent::SupervisorError::RequestMismatch { .. }
        ));
        assert_eq!(pty.session_lock_holder(&session_id).await.unwrap(), None);
        let _ = pty.close(&session_id).await;
    }
}
