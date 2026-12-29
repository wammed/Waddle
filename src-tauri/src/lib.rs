pub mod agent;
pub mod agent_review;
pub mod ai_backend;
pub mod build_info;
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
pub mod messages;
pub mod policy_messages;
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
    ExecutionEventSink,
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
    WatchdogExecutionEventSink, WatchdogIngestResponse, WatchdogServerHealthEvidence,
    WatchdogService, WatchdogSuppressionMetrics,
};

pub use build_info::*;
pub use clipboard_ops::*;
pub use editor_ops::*;

pub use fs_ops::{
    create_directory, create_file, delete_entry, delete_file, open_external_url, read_directory,
    read_file, rename_entry, rename_file, reveal_in_file_manager, write_file, DirectoryListing,
    FileEntry,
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
    pub watchdog_service: Arc<WatchdogService>,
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

#[cfg(test)]
pub(crate) fn enforce_pty_write_policy(data: &str, confirmed: Option<bool>) -> Result<(), String> {
    enforce_pty_write_policy_for_locale(data, confirmed, messages::Locale::En)
}

pub(crate) fn enforce_pty_write_policy_for_locale(
    data: &str,
    confirmed: Option<bool>,
    locale: messages::Locale,
) -> Result<(), String> {
    let eval = CommandPolicy::evaluate_for_locale(data, locale);
    match eval.action {
        PolicyAction::Block => {
            eprintln!(
                "[CommandPolicy::Block] Blocked execution of destructive command: {}",
                eval.reason
            );
            Err(match locale {
                messages::Locale::En => {
                    format!("Command blocked by Rust security policy: {}", eval.reason)
                }
                messages::Locale::Ja => format!(
                    "Rust セキュリティポリシーによりコマンドがブロックされました: {}",
                    eval.reason
                ),
            })
        }
        PolicyAction::Review => {
            if confirmed != Some(true) {
                eprintln!(
                    "[CommandPolicy::Review] Execution requires user confirmation: {}",
                    eval.reason
                );
                return Err(match locale {
                    messages::Locale::En => format!(
                        "Command requires explicit user confirmation: {}",
                        eval.reason
                    ),
                    messages::Locale::Ja => format!(
                        "このコマンドは明示的なユーザー確認が必要です: {}",
                        eval.reason
                    ),
                });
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
    let locale = messages::current_locale(&state.config_manager);
    enforce_pty_write_policy_for_locale(&data, confirmed, locale)?;
    state.pty_manager.write(&session_id, &data).await
}

#[tauri::command]
fn evaluate_command_policy(
    state: State<'_, AppState>,
    command: String,
) -> Result<CommandPolicyEvaluation, String> {
    let locale = messages::current_locale(&state.config_manager);
    Ok(CommandPolicy::evaluate_for_locale(&command, locale))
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
        .map_err(|err| {
            ai_backend::to_user_error_for_locale(
                &err,
                messages::current_locale(&state.config_manager),
            )
            .message
        })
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
    state: State<'_, AppState>,
    endpoint: String,
) -> Result<String, ai_backend::AiBackendErrorInfo> {
    let locale = messages::current_locale(&state.config_manager);
    ai_backend::LocalAiEndpoint::parse(&endpoint)
        .map(|ep| ep.normalized_base_url())
        .map_err(|err| ai_backend::to_user_error_for_locale(&err, locale))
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
    let locale = messages::Locale::from_language_tag(&config.general.language);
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
    .map_err(|err| ai_backend::to_user_error_for_locale(&err, locale).message)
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
    let locale = messages::Locale::from_language_tag(&config.general.language);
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
    .map_err(|err| ai_backend::to_user_error_for_locale(&err, locale).message)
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
    let locale = messages::Locale::from_language_tag(&config.general.language);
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
    .map_err(|err| ai_backend::to_user_error_for_locale(&err, locale).message)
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
    let locale = messages::current_locale(&state.config_manager);
    let parsed_mode = AiEditMode::parse(edit_mode.as_deref())
        .map_err(|err| ai_backend::to_user_error_for_locale(&err, locale).message)?;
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
    .map_err(|err| ai_backend::to_user_error_for_locale(&err, locale).message)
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
            let locale = messages::Locale::from_language_tag(&cfg.general.language);
            let failure = WatchdogDiagnosisFailure::from_ai_error_for_locale(&req, ai_err, locale);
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
    let cfg = state.config_manager.load();
    let locale = messages::Locale::from_language_tag(&cfg.general.language);
    let cwd_path = std::path::Path::new(&cwd);
    let ctx = AgentNormalizationContext::with_workspace_and_cwd_paths(
        ws_path.as_deref(),
        Some(cwd_path),
        false,
    )
    .with_file_write_policy(cfg.ai.agent_allow_file_creation, cfg.ai.agent_allow_tee)
    .with_home_dir(dirs::home_dir())
    .with_locale(locale);
    let mut registry = state.approval_registry.lock().await;
    let res = registry
        .submit_step_command_with_audit(
            ApprovalRequestParams {
                approval_id: approval_id.clone(),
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
        .map_err(|e| format!("{:?}", e))?;
    Ok(match res {
        AgentApprovalSubmitResult::Pending { display } => AgentApprovalSubmitResult::Pending {
            display: registry.localize_display_for_locale(&approval_id, display, locale),
        },
        AgentApprovalSubmitResult::Safe { command_masked, .. } => AgentApprovalSubmitResult::Safe {
            command_masked,
            reason: agent_review::approval::safe_no_approval_reason(locale).to_string(),
        },
        other => other,
    })
}

#[tauri::command]
async fn agent_list_approval_items(
    state: State<'_, AppState>,
    run_id: Option<String>,
) -> Result<AgentApprovalSnapshot, String> {
    let now_ms = current_epoch_ms();
    let locale = messages::current_locale(&state.config_manager);
    let mut registry = state.approval_registry.lock().await;
    let mut snap = registry
        .list_snapshot_with_audit(now_ms, run_id.as_deref(), Some(&state.history_store))
        .map_err(|e| format!("{:?}", e))?;
    registry.localize_snapshot_for_locale(&mut snap, locale);
    Ok(snap)
}

#[tauri::command]
async fn agent_approve_approval_request(
    state: State<'_, AppState>,
    approval_id: String,
    note: Option<String>,
    workspace_root: Option<String>,
    overwrite_acknowledged: Option<bool>,
) -> Result<ApprovalDisplayInfo, String> {
    let now_ms = current_epoch_ms();
    let cfg = state.config_manager.load();
    let locale = messages::Locale::from_language_tag(&cfg.general.language);
    let ws_path = workspace_root
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(std::path::PathBuf::from);
    let mut registry = state.approval_registry.lock().await;
    let (cwd_owned, is_pipeline) = registry
        .get(&approval_id)
        .map(|r| (r.cwd.clone(), r.run_id.starts_with("pipe_")))
        .unwrap_or_default();
    let cwd_opt = (!cwd_owned.is_empty()).then(|| std::path::Path::new(&cwd_owned));
    let (allow_create, allow_tee) = if is_pipeline {
        (
            cfg.ai.pipeline_allow_file_creation,
            cfg.ai.pipeline_allow_tee,
        )
    } else {
        (cfg.ai.agent_allow_file_creation, cfg.ai.agent_allow_tee)
    };
    let ctx =
        AgentNormalizationContext::with_workspace_and_cwd_paths(ws_path.as_deref(), cwd_opt, false)
            .with_file_write_policy(allow_create, allow_tee)
            .with_home_dir(dirs::home_dir())
            .with_locale(locale);
    let display = registry
        .approve_single_step_display_with_ack_and_audit(
            &approval_id,
            now_ms,
            note,
            overwrite_acknowledged.unwrap_or(false),
            &ctx,
            Some(&state.history_store),
        )
        .map_err(|e| format!("{:?}", e))?;
    Ok(registry.localize_display_for_locale(&approval_id, display, locale))
}

#[tauri::command]
async fn agent_deny_approval_request(
    state: State<'_, AppState>,
    approval_id: String,
    note: Option<String>,
) -> Result<ApprovalDisplayInfo, String> {
    let now_ms = current_epoch_ms();
    let locale = messages::current_locale(&state.config_manager);
    let mut registry = state.approval_registry.lock().await;
    let display = registry
        .deny_single_step_display_with_audit(&approval_id, now_ms, note, Some(&state.history_store))
        .map_err(|e| format!("{:?}", e))?;
    Ok(registry.localize_display_for_locale(&approval_id, display, locale))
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
    let locale = messages::Locale::from_language_tag(&cfg.general.language);
    let (backend_box, model) = resolve_active_ai_backend_raw(&state, &cfg.ai)
        .await
        .map_err(|err| ai_backend::to_user_error_for_locale(&err, locale).message)?;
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
    analysis_input.allow_file_creation = cfg.ai.agent_allow_file_creation;
    analysis_input.allow_tee = cfg.ai.agent_allow_tee;
    analysis_input.locale = locale;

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
            return Err(ai_backend::to_user_error_for_locale(&err, locale).message);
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
    planner_input.allow_file_creation = cfg.ai.agent_allow_file_creation;
    planner_input.allow_tee = cfg.ai.agent_allow_tee;
    planner_input.locale = locale;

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
            return Err(ai_backend::to_user_error_for_locale(&err, locale).message);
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

    if cfg.ai.agent_reset_approvals_on_run_start {
        state
            .agent_run_registry
            .reset_inactive_approvals(
                &run_id,
                &state.approval_registry,
                &state.history_store,
                now_ms,
            )
            .await
            .map_err(|e| e.to_string())?;
    }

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
    let locale = messages::Locale::from_language_tag(&cfg.general.language);
    let (backend_box, model) = resolve_active_ai_backend_raw(&state, &cfg.ai)
        .await
        .map_err(|err| ai_backend::to_user_error_for_locale(&err, locale).message)?;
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
        .request_cancel(
            &run_id,
            state.pty_manager.as_ref(),
            state.history_store.as_ref(),
            current_epoch_ms(),
        )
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

#[cfg(test)]
pub(crate) async fn pipeline_evaluate_impl(
    pty: &PtyManager,
    session_id: &str,
    segments: &[String],
) -> Result<PipelinePolicyEvaluation, String> {
    pipeline_evaluate_impl_with_policy(pty, session_id, segments, false, false).await
}

#[cfg(test)]
pub(crate) async fn pipeline_evaluate_impl_with_policy(
    pty: &PtyManager,
    session_id: &str,
    segments: &[String],
    allow_file_creation: bool,
    allow_tee: bool,
) -> Result<PipelinePolicyEvaluation, String> {
    pipeline_evaluate_impl_with_policy_and_locale(
        pty,
        session_id,
        segments,
        allow_file_creation,
        allow_tee,
        messages::Locale::En,
    )
    .await
}

pub(crate) async fn pipeline_evaluate_impl_with_policy_and_locale(
    pty: &PtyManager,
    session_id: &str,
    segments: &[String],
    allow_file_creation: bool,
    allow_tee: bool,
    locale: messages::Locale,
) -> Result<PipelinePolicyEvaluation, String> {
    let live_cwd = resolve_pipeline_live_cwd(pty, session_id).await?;
    let cwd_path = std::path::Path::new(&live_cwd);
    let ctx = AgentNormalizationContext::with_workspace_and_cwd_paths(
        Some(cwd_path),
        Some(cwd_path),
        false,
    )
    .with_file_write_policy(allow_file_creation, allow_tee)
    .with_home_dir(dirs::home_dir())
    .with_locale(locale);
    CommandPolicy::evaluate_pipeline_policy(segments, &ctx)
}

#[cfg(test)]
pub(crate) async fn pipeline_execute_safe_impl(
    pty: &PtyManager,
    supervisor: &agent::ProcessSupervisor,
    history_store: &HistoryStore,
    session_id: &str,
    pane_id: Option<String>,
    segments: &[String],
    now_ms: i64,
) -> Result<PipelineSafeExecuteResponse, String> {
    pipeline_execute_safe_impl_with_policy(
        pty,
        supervisor,
        history_store,
        session_id,
        pane_id,
        segments,
        now_ms,
        false,
        false,
    )
    .await
}

#[cfg(test)]
#[allow(clippy::too_many_arguments)]
pub(crate) async fn pipeline_execute_safe_impl_with_policy(
    pty: &PtyManager,
    supervisor: &agent::ProcessSupervisor,
    history_store: &HistoryStore,
    session_id: &str,
    pane_id: Option<String>,
    segments: &[String],
    now_ms: i64,
    allow_file_creation: bool,
    allow_tee: bool,
) -> Result<PipelineSafeExecuteResponse, String> {
    pipeline_execute_safe_impl_with_policy_and_locale(
        pty,
        supervisor,
        history_store,
        session_id,
        pane_id,
        segments,
        now_ms,
        allow_file_creation,
        allow_tee,
        messages::Locale::En,
    )
    .await
}

#[allow(clippy::too_many_arguments)]
pub(crate) async fn pipeline_execute_safe_impl_with_policy_and_locale(
    pty: &PtyManager,
    supervisor: &agent::ProcessSupervisor,
    history_store: &HistoryStore,
    session_id: &str,
    pane_id: Option<String>,
    segments: &[String],
    now_ms: i64,
    allow_file_creation: bool,
    allow_tee: bool,
    locale: messages::Locale,
) -> Result<PipelineSafeExecuteResponse, String> {
    let live_cwd = resolve_pipeline_live_cwd(pty, session_id).await?;
    let cwd_path = std::path::Path::new(&live_cwd);
    let ctx = AgentNormalizationContext::with_workspace_and_cwd_paths(
        Some(cwd_path),
        Some(cwd_path),
        false,
    )
    .with_file_write_policy(allow_file_creation, allow_tee)
    .with_home_dir(dirs::home_dir())
    .with_locale(locale);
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

#[cfg(test)]
pub(crate) async fn pipeline_submit_approval_impl(
    pty: &PtyManager,
    approval_registry: &tokio::sync::Mutex<ApprovalRegistry>,
    history_store: &HistoryStore,
    session_id: &str,
    pane_id: Option<String>,
    segments: &[String],
    now_ms: i64,
) -> Result<PipelineApprovalSubmitResponse, String> {
    pipeline_submit_approval_impl_with_policy(
        pty,
        approval_registry,
        history_store,
        session_id,
        pane_id,
        segments,
        now_ms,
        false,
        false,
    )
    .await
}

#[cfg(test)]
#[allow(clippy::too_many_arguments)]
pub(crate) async fn pipeline_submit_approval_impl_with_policy(
    pty: &PtyManager,
    approval_registry: &tokio::sync::Mutex<ApprovalRegistry>,
    history_store: &HistoryStore,
    session_id: &str,
    pane_id: Option<String>,
    segments: &[String],
    now_ms: i64,
    allow_file_creation: bool,
    allow_tee: bool,
) -> Result<PipelineApprovalSubmitResponse, String> {
    pipeline_submit_approval_impl_with_policy_and_locale(
        pty,
        approval_registry,
        history_store,
        session_id,
        pane_id,
        segments,
        now_ms,
        allow_file_creation,
        allow_tee,
        messages::Locale::En,
    )
    .await
}

#[allow(clippy::too_many_arguments)]
pub(crate) async fn pipeline_submit_approval_impl_with_policy_and_locale(
    pty: &PtyManager,
    approval_registry: &tokio::sync::Mutex<ApprovalRegistry>,
    history_store: &HistoryStore,
    session_id: &str,
    pane_id: Option<String>,
    segments: &[String],
    now_ms: i64,
    allow_file_creation: bool,
    allow_tee: bool,
    locale: messages::Locale,
) -> Result<PipelineApprovalSubmitResponse, String> {
    let live_cwd = resolve_pipeline_live_cwd(pty, session_id).await?;
    let cwd_path = std::path::Path::new(&live_cwd);
    let ctx = AgentNormalizationContext::with_workspace_and_cwd_paths(
        Some(cwd_path),
        Some(cwd_path),
        false,
    )
    .with_file_write_policy(allow_file_creation, allow_tee)
    .with_home_dir(dirs::home_dir())
    .with_locale(locale);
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

pub(crate) struct PipelineApprovedExecParams<'a> {
    pub session_id: &'a str,
    pub pane_id: Option<String>,
    pub pipeline_run_id: &'a str,
    pub segments: Vec<String>,
    pub now_ms: i64,
}

#[cfg(test)]
pub(crate) async fn pipeline_execute_approved_impl(
    pty: &PtyManager,
    supervisor: &agent::ProcessSupervisor,
    approval_registry: &tokio::sync::Mutex<ApprovalRegistry>,
    history_store: &HistoryStore,
    params: PipelineApprovedExecParams<'_>,
) -> Result<CommandResult, String> {
    pipeline_execute_approved_impl_with_policy(
        pty,
        supervisor,
        approval_registry,
        history_store,
        params,
        false,
        false,
    )
    .await
}

#[cfg(test)]
pub(crate) async fn pipeline_execute_approved_impl_with_policy(
    pty: &PtyManager,
    supervisor: &agent::ProcessSupervisor,
    approval_registry: &tokio::sync::Mutex<ApprovalRegistry>,
    history_store: &HistoryStore,
    params: PipelineApprovedExecParams<'_>,
    allow_file_creation: bool,
    allow_tee: bool,
) -> Result<CommandResult, String> {
    pipeline_execute_approved_impl_with_policy_and_locale(
        pty,
        supervisor,
        approval_registry,
        history_store,
        params,
        allow_file_creation,
        allow_tee,
        messages::Locale::En,
    )
    .await
}

#[allow(clippy::too_many_arguments)]
pub(crate) async fn pipeline_execute_approved_impl_with_policy_and_locale(
    pty: &PtyManager,
    supervisor: &agent::ProcessSupervisor,
    approval_registry: &tokio::sync::Mutex<ApprovalRegistry>,
    history_store: &HistoryStore,
    params: PipelineApprovedExecParams<'_>,
    allow_file_creation: bool,
    allow_tee: bool,
    locale: messages::Locale,
) -> Result<CommandResult, String> {
    let PipelineApprovedExecParams {
        session_id,
        pane_id,
        pipeline_run_id,
        segments,
        now_ms,
    } = params;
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
    )
    .with_file_write_policy(allow_file_creation, allow_tee)
    .with_home_dir(dirs::home_dir())
    .with_locale(locale);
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
    let cfg = state.config_manager.load();
    let locale = messages::Locale::from_language_tag(&cfg.general.language);
    pipeline_evaluate_impl_with_policy_and_locale(
        &state.pty_manager,
        &session_id,
        &segments,
        cfg.ai.pipeline_allow_file_creation,
        cfg.ai.pipeline_allow_tee,
        locale,
    )
    .await
}

#[tauri::command]
async fn pipeline_execute_safe(
    state: State<'_, AppState>,
    session_id: String,
    pane_id: Option<String>,
    segments: Vec<String>,
) -> Result<PipelineSafeExecuteResponse, String> {
    let cfg = state.config_manager.load();
    let locale = messages::Locale::from_language_tag(&cfg.general.language);
    let supervisor = state.agent_run_registry.supervisor();
    pipeline_execute_safe_impl_with_policy_and_locale(
        &state.pty_manager,
        supervisor.as_ref(),
        &state.history_store,
        &session_id,
        pane_id,
        &segments,
        current_epoch_ms(),
        cfg.ai.pipeline_allow_file_creation,
        cfg.ai.pipeline_allow_tee,
        locale,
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
    let cfg = state.config_manager.load();
    let locale = messages::Locale::from_language_tag(&cfg.general.language);
    let mut res = pipeline_submit_approval_impl_with_policy_and_locale(
        &state.pty_manager,
        &state.approval_registry,
        &state.history_store,
        &session_id,
        pane_id,
        &segments,
        current_epoch_ms(),
        cfg.ai.pipeline_allow_file_creation,
        cfg.ai.pipeline_allow_tee,
        locale,
    )
    .await?;
    if let (Some(approval_id), Some(display)) = (res.approval_id.clone(), res.display.take()) {
        let reg = state.approval_registry.lock().await;
        res.display = Some(reg.localize_display_for_locale(&approval_id, display, locale));
    }
    Ok(res)
}

#[tauri::command]
async fn pipeline_execute_approved(
    state: State<'_, AppState>,
    session_id: String,
    pane_id: Option<String>,
    pipeline_run_id: String,
    segments: Vec<String>,
) -> Result<CommandResult, String> {
    let cfg = state.config_manager.load();
    let locale = messages::Locale::from_language_tag(&cfg.general.language);
    let supervisor = state.agent_run_registry.supervisor();
    pipeline_execute_approved_impl_with_policy_and_locale(
        &state.pty_manager,
        supervisor.as_ref(),
        &state.approval_registry,
        &state.history_store,
        PipelineApprovedExecParams {
            session_id: &session_id,
            pane_id,
            pipeline_run_id: &pipeline_run_id,
            segments,
            now_ms: current_epoch_ms(),
        },
        cfg.ai.pipeline_allow_file_creation,
        cfg.ai.pipeline_allow_tee,
        locale,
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
    eprintln!("{}", build_info::current_build_info().format_log_line());
    let pty_manager = Arc::new(PtyManager::new());
    let config_manager = ConfigManager::new();
    let ai_credential_store = ai_backend::AiCredentialStore::new();
    let ai_capability_registry = Arc::new(ai_backend::CapabilityRegistry::new());
    let shell_integration_manager = ShellIntegrationManager::new();
    let history_store = Arc::new(HistoryStore::open_default());
    let watchdog_service = Arc::new(WatchdogService::new());
    let approval_registry = Arc::new(tokio::sync::Mutex::new(ApprovalRegistry::new()));
    let config_for_watchdog = config_manager.clone();
    let watchdog_sink: Arc<dyn ExecutionEventSink> = Arc::new(WatchdogExecutionEventSink::new(
        Arc::clone(&watchdog_service),
        Arc::clone(&history_store),
        Arc::new(move || config_for_watchdog.load().terminal.watchdog_enabled),
    ));
    let supervisor = Arc::new(
        agent::ProcessSupervisor::new()
            .with_history_store(Arc::clone(&history_store))
            .with_event_sink(watchdog_sink),
    );
    let config_for_agent_policy = config_manager.clone();
    let config_for_agent_locale = config_manager.clone();
    let agent_run_registry = AgentRunRegistry::with_components(
        supervisor,
        Arc::new(parking_lot::Mutex::new(
            agent::ExecutionContextRegistry::new(),
        )),
    )
    .with_file_write_policy_provider(Arc::new(move || {
        let ai = config_for_agent_policy.load().ai;
        (ai.agent_allow_file_creation, ai.agent_allow_tee)
    }))
    .with_locale_provider(Arc::new(move || {
        messages::current_locale(&config_for_agent_locale)
    }));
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
        .plugin(tauri_plugin_clipboard_manager::init())
        .plugin(tauri_plugin_dialog::init())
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
            open_external_url,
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
            get_build_info,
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

    async fn setup_bash_pty(ws: &TempDir) -> (PtyManager, String, ProcessSupervisor) {
        let pty = PtyManager::new();
        let si_mgr = ShellIntegrationManager::with_base_dir(ws.0.join("shell-integration"));
        let info = pty
            .create_pty_internal(
                None,
                PtyCreateOptions {
                    rows: 24,
                    cols: 80,
                    cwd: Some(ws.0.to_string_lossy().into_owned()),
                    shell: Some("/bin/bash".to_string()),
                },
                &si_mgr,
                shell_integration::ShellIntegrationMode::Auto,
            )
            .await
            .unwrap();
        let supervisor =
            ProcessSupervisor::with_timeouts(Duration::from_secs(10), Duration::from_secs(3));
        supervisor
            .wait_for_shell_prompt(&pty, &info.id, Duration::from_secs(5))
            .await
            .unwrap();
        (pty, info.id, supervisor)
    }

    #[tokio::test]
    async fn pipeline_safe_executes_without_approval_and_writes_auto_audit() {
        let ws = TempDir::new("safe");
        let (pty, session_id, supervisor) = setup_bash_pty(&ws).await;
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
    async fn pipeline_filter_safe_executes_without_approval_and_writes_auto_audit() {
        let ws = TempDir::new("filter_safe");
        std::fs::write(
            ws.0.join("Cargo.toml"),
            "[package]\nname = \"waddle\"\nversion = \"0.1.0\"\n# name comment\n",
        )
        .unwrap();
        let (pty, session_id, supervisor) = setup_bash_pty(&ws).await;
        let store = HistoryStore::open_in_memory().unwrap();
        let segments = vec![
            "cat Cargo.toml".to_string(),
            "grep -i \"name\"".to_string(),
            "wc -l".to_string(),
        ];

        let eval = pipeline_evaluate_impl(&pty, &session_id, &segments)
            .await
            .unwrap();
        assert_eq!(eval.action, AgentPolicyAction::AgentSafe);

        let safe_res = pipeline_execute_safe_impl(
            &pty,
            &supervisor,
            &store,
            &session_id,
            Some("pane-pipe-filter".to_string()),
            &segments,
            1_500,
        )
        .await
        .unwrap();
        assert!(safe_res.executed);
        let run_id = safe_res.pipeline_run_id.unwrap();
        assert!(run_id.starts_with("pipe_"));
        let result = safe_res.result.unwrap();
        assert_eq!(result.status, CommandState::Completed);
        assert_eq!(result.exit_code, Some(0));
        assert!(result.output_masked.contains('2'));
        assert!(result.started_at_ms.is_some());
        assert!(result.finished_at_ms.is_some());
        assert_eq!(result.termination_reason, None);

        let audit = store.query_audit_entries(Some(&run_id), None).unwrap();
        assert_eq!(audit.len(), 1);
        assert_eq!(audit[0].approval_status, "auto");
        assert_eq!(audit[0].step_index, 0);
        assert_eq!(audit[0].exit_code, Some(0));

        assert_eq!(pty.session_lock_holder(&session_id).await.unwrap(), None);
        let _ = pty.close(&session_id).await;
    }

    #[tokio::test]
    async fn pipeline_review_requires_approval_consumes_ticket_once_and_blocks_double_run() {
        let ws = TempDir::new("review");
        std::fs::write(ws.0.join("app.log"), "ok\nerror one\nerror two\n").unwrap();
        let (pty, session_id, supervisor) = setup_bash_pty(&ws).await;
        let store = HistoryStore::open_in_memory().unwrap();
        let registry = tokio::sync::Mutex::new(ApprovalRegistry::new());
        let segments = vec![
            "cat app.log".to_string(),
            "awk '/error/'".to_string(),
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
            PipelineApprovedExecParams {
                session_id: &session_id,
                pane_id: Some("pane-pipe-2".to_string()),
                pipeline_run_id: &run_id,
                segments: segments.clone(),
                now_ms: 2_100,
            },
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
            PipelineApprovedExecParams {
                session_id: &session_id,
                pane_id: Some("pane-pipe-2".to_string()),
                pipeline_run_id: &run_id,
                segments: segments.clone(),
                now_ms: 2_300,
            },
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
            PipelineApprovedExecParams {
                session_id: &session_id,
                pane_id: Some("pane-pipe-2".to_string()),
                pipeline_run_id: &run_id,
                segments,
                now_ms: 2_400,
            },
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
        let (pty, session_id, supervisor) = setup_bash_pty(&ws).await;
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

    #[tokio::test]
    async fn step9_8_pipeline_review_full_triad_and_watchdog_disabled() {
        use std::sync::atomic::{AtomicBool, Ordering};

        let ws = TempDir::new("step9_8_pipe_triad");
        std::fs::write(ws.0.join("app.log"), "ok\nerror one\nerror two\n").unwrap();
        let (pty, session_id, base_supervisor) = setup_bash_pty(&ws).await;
        let store = Arc::new(HistoryStore::open_in_memory().unwrap());
        let wd_service = Arc::new(WatchdogService::new());
        let wd_enabled = Arc::new(AtomicBool::new(true));
        let wd_enabled_cb = Arc::clone(&wd_enabled);
        let wd_sink: Arc<dyn ExecutionEventSink> = Arc::new(WatchdogExecutionEventSink::new(
            Arc::clone(&wd_service),
            Arc::clone(&store),
            Arc::new(move || wd_enabled_cb.load(Ordering::SeqCst)),
        ));
        let supervisor = base_supervisor
            .with_history_store(Arc::clone(&store))
            .with_event_sink(wd_sink);
        let registry = tokio::sync::Mutex::new(ApprovalRegistry::new());
        let segments = vec![
            "cat app.log".to_string(),
            "awk '/error/'".to_string(),
            "wc -l".to_string(),
        ];

        let query_session_history = |sid: &str| {
            store
                .query_records(&HistoryQuery {
                    session_id: Some(sid.to_string()),
                    limit: Some(50),
                    ..Default::default()
                })
                .unwrap()
                .records
        };

        // Part 1: watchdog_enabled = true -> audit + 1 pipeline history row + 1 Watchdog event
        let eval = pipeline_evaluate_impl(&pty, &session_id, &segments)
            .await
            .unwrap();
        assert_eq!(eval.action, AgentPolicyAction::AgentReview);

        let submit1 = pipeline_submit_approval_impl(
            &pty,
            &registry,
            store.as_ref(),
            &session_id,
            Some("pane-98-p".to_string()),
            &segments,
            3_000,
        )
        .await
        .unwrap();
        assert!(submit1.submitted);
        let run_id_1 = submit1.pipeline_run_id.unwrap();
        let approval_id_1 = submit1.approval_id.unwrap();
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
                    &approval_id_1,
                    3_100,
                    None,
                    &ctx,
                    Some(store.as_ref()),
                )
                .unwrap();
        }
        let res1 = pipeline_execute_approved_impl(
            &pty,
            &supervisor,
            &registry,
            store.as_ref(),
            PipelineApprovedExecParams {
                session_id: &session_id,
                pane_id: Some("pane-98-p".to_string()),
                pipeline_run_id: &run_id_1,
                segments: segments.clone(),
                now_ms: 3_200,
            },
        )
        .await
        .unwrap();
        assert_eq!(res1.status, CommandState::Completed);

        // (1) agent_audit_log
        let audit1 = store.query_audit_entries(Some(&run_id_1), None).unwrap();
        assert!(audit1
            .iter()
            .any(|e| e.approval_status == "awaiting_approval"));
        assert!(audit1
            .iter()
            .any(|e| e.approval_status == "approved" && e.exit_code == Some(0)));
        // (2) command_history: exactly 1 pipeline row
        let rows1 = query_session_history(&session_id);
        assert_eq!(rows1.len(), 1);
        assert_eq!(
            rows1[0].id,
            format!("eng_{run_id_1}:0:approved:{approval_id_1}")
        );
        assert_eq!(rows1[0].source, execution_types::ExecutionSource::Pipeline);
        assert_eq!(rows1[0].agent_run_id, None);
        assert_eq!(rows1[0].pane_id, "pane-98-p");
        // (3) Watchdog: exactly 1 Engine event
        assert_eq!(wd_service.metrics().total_events, 1);

        // Part 2: watchdog_enabled = false -> audit + 1 new pipeline history row, 0 new Watchdog events
        wd_enabled.store(false, Ordering::SeqCst);
        let submit2 = pipeline_submit_approval_impl(
            &pty,
            &registry,
            store.as_ref(),
            &session_id,
            Some("pane-98-p".to_string()),
            &segments,
            4_000,
        )
        .await
        .unwrap();
        assert!(submit2.submitted);
        let run_id_2 = submit2.pipeline_run_id.unwrap();
        let approval_id_2 = submit2.approval_id.unwrap();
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
                    &approval_id_2,
                    4_100,
                    None,
                    &ctx,
                    Some(store.as_ref()),
                )
                .unwrap();
        }
        let res2 = pipeline_execute_approved_impl(
            &pty,
            &supervisor,
            &registry,
            store.as_ref(),
            PipelineApprovedExecParams {
                session_id: &session_id,
                pane_id: Some("pane-98-p".to_string()),
                pipeline_run_id: &run_id_2,
                segments,
                now_ms: 4_200,
            },
        )
        .await
        .unwrap();
        assert_eq!(res2.status, CommandState::Completed);

        let audit2 = store.query_audit_entries(Some(&run_id_2), None).unwrap();
        assert!(audit2
            .iter()
            .any(|e| e.approval_status == "awaiting_approval"));
        assert!(audit2
            .iter()
            .any(|e| e.approval_status == "approved" && e.exit_code == Some(0)));
        let rows2 = query_session_history(&session_id);
        assert_eq!(rows2.len(), 2);
        let row2 = rows2
            .iter()
            .find(|r| r.id == format!("eng_{run_id_2}:0:approved:{approval_id_2}"))
            .expect("second pipeline execution must still be written to command_history");
        assert_eq!(row2.source, execution_types::ExecutionSource::Pipeline);
        assert_eq!(row2.agent_run_id, None);
        // Watchdog count MUST remain unchanged when watchdog_enabled = false
        assert_eq!(wd_service.metrics().total_events, 1);

        let _ = pty.close(&session_id).await;
    }

    #[tokio::test]
    async fn pipeline_db4_relaxation_execute_and_revalidate() {
        let ws = TempDir::new("pipe_db4");
        let existing = ws.0.join("existing.txt");
        std::fs::write(&existing, b"12345").unwrap(); // 5 bytes
        let (pty, session_id, supervisor) = setup_bash_pty(&ws).await;
        let registry = tokio::sync::Mutex::new(ApprovalRegistry::new());
        let store = HistoryStore::open_at(ws.0.join("history.db")).unwrap();
        let cwd_path = ws.0.as_path();

        // 1. Pipeline flags OFF -> tee & redir remain Blocked
        let blk_tee = pipeline_evaluate_impl_with_policy(
            &pty,
            &session_id,
            &["echo hi".to_string(), "tee pipe_out.txt".to_string()],
            false,
            false,
        )
        .await
        .unwrap();
        assert_eq!(blk_tee.action, AgentPolicyAction::AgentBlock);

        // 2. Pipeline creation ON: redir to new file -> Review -> approve -> execute creates file
        let redir_segs = vec!["echo hello > created_by_pipe.txt".to_string()];
        let sub_redir = pipeline_submit_approval_impl_with_policy(
            &pty,
            &registry,
            &store,
            &session_id,
            None,
            &redir_segs,
            5_000,
            true,
            false,
        )
        .await
        .unwrap();
        assert!(sub_redir.submitted);
        assert_eq!(sub_redir.evaluation.action, AgentPolicyAction::AgentReview);
        assert!(sub_redir.evaluation.safe_command().is_none());
        let pipe_run_1 = sub_redir.pipeline_run_id.unwrap();
        let apr_1 = sub_redir.approval_id.unwrap();
        let ctx_create = AgentNormalizationContext::with_workspace_and_cwd_paths(
            Some(cwd_path),
            Some(cwd_path),
            false,
        )
        .with_file_write_policy(true, false);
        registry
            .lock()
            .await
            .approve_single_step_display_with_ack_and_audit(
                &apr_1,
                5_050,
                None,
                false,
                &ctx_create,
                Some(&store),
            )
            .unwrap();
        let res_1 = pipeline_execute_approved_impl_with_policy(
            &pty,
            &supervisor,
            &registry,
            &store,
            PipelineApprovedExecParams {
                session_id: &session_id,
                pane_id: None,
                pipeline_run_id: &pipe_run_1,
                segments: redir_segs,
                now_ms: 5_100,
            },
            true,
            false,
        )
        .await
        .unwrap();
        assert_eq!(res_1.status, CommandState::Completed);
        assert!(ws.0.join("created_by_pipe.txt").exists());

        // 3. Pipeline tee ON: overwrite rejects approval without ack, append includes size
        let ov_segs = vec![
            "echo overwritten".to_string(),
            "tee existing.txt".to_string(),
        ];
        let sub_ov = pipeline_submit_approval_impl_with_policy(
            &pty,
            &registry,
            &store,
            &session_id,
            None,
            &ov_segs,
            5_200,
            false,
            true,
        )
        .await
        .unwrap();
        assert!(sub_ov.submitted);
        let apr_ov = sub_ov.approval_id.unwrap();
        let ctx_tee = AgentNormalizationContext::with_workspace_and_cwd_paths(
            Some(cwd_path),
            Some(cwd_path),
            false,
        )
        .with_file_write_policy(false, true);
        let no_ack = registry
            .lock()
            .await
            .approve_single_step_display_with_ack_and_audit(
                &apr_ov,
                5_250,
                None,
                false,
                &ctx_tee,
                Some(&store),
            )
            .unwrap_err();
        assert!(matches!(
            no_ack,
            agent_review::ApprovalModelError::OverwriteAcknowledgementRequired { .. }
        ));
        assert!(sub_ov.display.unwrap().requires_overwrite_ack);

        let app_eval = pipeline_evaluate_impl_with_policy(
            &pty,
            &session_id,
            &["echo more".to_string(), "tee -a existing.txt".to_string()],
            false,
            true,
        )
        .await
        .unwrap();
        assert_eq!(app_eval.action, AgentPolicyAction::AgentReview);
        assert!(app_eval.reason.contains("5 bytes"));

        // 4. Pipeline revalidation: destination created after approval -> execute refused!
        let race_segs = vec!["echo hi".to_string(), "tee race_pipe.txt".to_string()];
        let sub_race = pipeline_submit_approval_impl_with_policy(
            &pty,
            &registry,
            &store,
            &session_id,
            None,
            &race_segs,
            5_300,
            false,
            true,
        )
        .await
        .unwrap();
        let run_race = sub_race.pipeline_run_id.unwrap();
        let apr_race = sub_race.approval_id.unwrap();
        registry
            .lock()
            .await
            .approve_single_step_display_with_ack_and_audit(
                &apr_race,
                5_350,
                None,
                false,
                &ctx_tee,
                Some(&store),
            )
            .unwrap();
        std::fs::write(ws.0.join("race_pipe.txt"), b"race").unwrap();
        let race_err = pipeline_execute_approved_impl_with_policy(
            &pty,
            &supervisor,
            &registry,
            &store,
            PipelineApprovedExecParams {
                session_id: &session_id,
                pane_id: None,
                pipeline_run_id: &run_race,
                segments: race_segs,
                now_ms: 5_400,
            },
            false,
            true,
        )
        .await
        .unwrap_err();
        assert!(race_err.contains("FileWriteStateChanged"));

        let _ = pty.close(&session_id).await;
    }
}
