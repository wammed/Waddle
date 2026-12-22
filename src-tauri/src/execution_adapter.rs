//! 共通実行アダプター境界（Step 9.3）。
//!
//! 本モジュールは `execution_types::CommandRequest` / `CommandResult` と実実行エンジン
//! （現行実装：`ProcessSupervisor`）の間に置く型付き 2 入口の境界を定義する。
//!
//! ## 責務と権限の不変条件
//!
//! - **権限の正本は型付きゲートであり、`CommandRequest` は記録・対応付け専用である。**
//!   - Safe 入口（`execute_agent_safe_request`）：Step 1.8 / 9.2 で検証済みの
//!     `&AgentSafeCommand` を必須とする。
//!   - 承認済み入口（`execute_approved_step_request`）：Phase 6 の単回承認チケット消費と
//!     `Phase7ApprovedExecutionPermit` を経由する。
//! - **`CommandRequest` 単体から実行できるメソッドは設けない**（`raw_command` 文字列や
//!   `policy_decision` の自己申告を実行可否の根拠にしない。D-P9 判断メモ論点 2 案 A）。
//! - どちらの入口でも `CommandRequest.raw_command` 等と型付き証明が一致しない場合は
//!   fail-closed でエラーにし、コマンドを実行しない（承認済み経路ではチケット消費前に拒否する）。
//! - 戻り値の `CommandResult.request_id` は、受け取った `CommandRequest.request_id` と一致する。
//! - `CommandRequest` の永続化は行わない（DB スキーマ変更禁止）。
//!
//! ## Step 9.3 決定 1〜4 の反映箇所
//!
//! - 決定 1（`pane_id`）：Agent 経路では `None`（推測で `session_id` や空文字を埋めない）。
//! - 決定 2（`cwd`）：Safe 経路で呼び出し側の `cwd` が `None` の場合のみ `resolve_safe_cwd` が
//!   `pty.get_cwd(session_id)` でライブ cwd を取得する（失敗時は fail-closed。`Some` なら呼ばない）。
//! - 決定 3（`policy_decision`）：Safe は `AgentSafeCommand::policy_decision()`、承認済みは
//!   `ApprovalRequest.evaluation.to_policy_decision()` を読み出して写す（二重評価しない）。
//! - 決定 4（`termination_reason`）：実装側（`ProcessSupervisor`）にて、タイムアウト割り込み後の
//!   grace 期間超過（`status = Unknown` / `exit_code = None`）も原因ベースで `StepTimeout` とする。

use crate::agent::approval_gate::ApprovalGate;
use crate::agent::process_supervisor::SupervisorError;
use crate::agent::run_state::{AgentRun, AgentRunState};
use crate::agent::types::AgentSafeCommand;
use crate::agent_review::approval::{ApprovalModelError, ApprovalRegistry};
use crate::agent_review::normalization::AgentNormalizationContext;
use crate::execution_types::{CommandRequest, CommandResult, ExecutionSource};
use crate::history_store::HistoryStore;
use crate::pty::PtyManager;
use futures_util::future::BoxFuture;

/// 共通実行アダプター境界（2 入口）。
///
/// 封印ラッパー型は採らず、`AgentSafe` 用と承認済み用の 2 メソッドのみを公開する。
/// `CommandRequest` 単体を受け取って実行するメソッドは絶対に設けない。
pub trait ExecutionAdapter: Send + Sync {
    /// 検証済み `&AgentSafeCommand` を伴う Safe 実行入口。
    ///
    /// `request.raw_command` は `command.normalized_as_str()` と一致している必要があり、
    /// 不一致や必須フィールド不備は fail-closed でエラーにする。
    fn execute_agent_safe_request<'a>(
        &'a self,
        pty: &'a PtyManager,
        command: &'a AgentSafeCommand,
        request: &'a CommandRequest,
        expected_cwd: Option<&'a str>,
    ) -> BoxFuture<'a, Result<CommandResult, SupervisorError>>;

    /// Phase 6 単回承認チケットの消費を伴う承認済みステップ実行入口。
    ///
    /// バインド検証（呼び出し側）→ 要求照合 → チケット消費 → `permit` 照合 → 実行 →
    /// `run` / `registry` 監査への結果反映の順序を維持する。
    #[allow(clippy::too_many_arguments)]
    fn execute_approved_step_request<'a>(
        &'a self,
        pty: &'a PtyManager,
        run: &'a mut AgentRun,
        approval_gate: &'a ApprovalGate,
        registry: &'a tokio::sync::Mutex<ApprovalRegistry>,
        history_store: &'a HistoryStore,
        ctx: &'a AgentNormalizationContext<'a>,
        step_index: u32,
        request: &'a CommandRequest,
        now_ms: i64,
    ) -> BoxFuture<'a, Result<CommandResult, SupervisorError>>;
}

/// Safe 入口の `cwd` を解決する（Step 9.3 決定 2）。
///
/// - `Some(c)` の場合は `pty.get_cwd` を呼ばずに `c` をそのまま返す（空白のみは fail-closed）。
/// - `None` の場合は `pty.get_cwd(session_id)` でライブ cwd を取得する（失敗・空文字は fail-closed）。
pub async fn resolve_safe_cwd(
    pty: &PtyManager,
    session_id: &str,
    cwd: Option<&str>,
) -> Result<String, SupervisorError> {
    match cwd {
        Some(explicit) => {
            if explicit.trim().is_empty() {
                return Err(SupervisorError::RequestMismatch {
                    detail: "Safe execution cwd must not be empty".to_string(),
                });
            }
            Ok(explicit.to_string())
        }
        None => {
            let live = pty
                .get_cwd(session_id)
                .await
                .map_err(SupervisorError::Pty)?;
            if live.trim().is_empty() {
                return Err(SupervisorError::RequestMismatch {
                    detail: format!(
                        "Live cwd for session '{}' is empty; refusing to fabricate cwd",
                        session_id
                    ),
                });
            }
            Ok(live)
        }
    }
}

/// Agent Safe 経路の `CommandRequest` を構築する。
///
/// 権限の正本は引数の `&AgentSafeCommand` であり、`policy_decision` は構築時に射影済みの値を
/// 再評価なしで写す（決定 3）。`pane_id` は `None`（決定 1）。
pub fn build_agent_safe_command_request(
    request_id: String,
    command: &AgentSafeCommand,
    session_id: &str,
    run_id: &str,
    step_index: u32,
    cwd: String,
) -> CommandRequest {
    CommandRequest {
        request_id,
        source: ExecutionSource::Agent,
        session_id: session_id.to_string(),
        pane_id: None,
        run_id: Some(run_id.to_string()),
        step_index: Some(step_index),
        raw_command: command.normalized_as_str().to_string(),
        cwd,
        approval_ticket_id: None,
        policy_decision: Some(command.policy_decision().clone()),
        approval_request_id: None,
        pipeline_segments: None,
    }
}

/// 承認済み経路の `CommandRequest` を、チケット消費前に読み取り専用で構築する。
///
/// `ApprovalRegistry` のロック下で `raw_command` / `cwd` / `evaluation.to_policy_decision()` を
/// 読み出すのみであり、再評価やチケット消費は行わない（決定 3）。
/// 独立した `approval_ticket_id` は既存型に存在しないため `None` とする。
pub async fn build_approved_command_request(
    run: &AgentRun,
    approval_gate: &ApprovalGate,
    registry: &tokio::sync::Mutex<ApprovalRegistry>,
    step_index: u32,
) -> Result<CommandRequest, SupervisorError> {
    if run.state() != AgentRunState::Running {
        return Err(SupervisorError::RunNotRunning {
            current: run.state(),
        });
    }
    let binding = approval_gate
        .find_binding(run.run_id(), run.plan_revision(), step_index)
        .ok_or_else(|| SupervisorError::MissingApprovalBinding {
            run_id: run.run_id().to_string(),
            plan_revision: run.plan_revision(),
            step_index,
        })?;
    let approval_id = binding.approval_id.clone();

    let (raw_command, cwd, policy_decision) = {
        let reg_guard = registry.lock().await;
        let approval_req =
            reg_guard
                .get(&approval_id)
                .ok_or_else(|| ApprovalModelError::UnknownApprovalId {
                    approval_id: approval_id.clone(),
                })?;
        (
            approval_req.raw_command.clone(),
            approval_req.cwd.clone(),
            approval_req.evaluation.to_policy_decision(),
        )
    };

    Ok(CommandRequest {
        request_id: format!("{}:{}:approved:{}", run.run_id(), step_index, approval_id),
        source: ExecutionSource::Agent,
        session_id: run.session_id().to_string(),
        pane_id: None,
        run_id: Some(run.run_id().to_string()),
        step_index: Some(step_index),
        raw_command,
        cwd,
        approval_ticket_id: None,
        policy_decision: Some(policy_decision),
        approval_request_id: Some(approval_id),
        pipeline_segments: None,
    })
}

/// Safe 入口の fail-closed 照合。型付き証人 `&AgentSafeCommand` と `CommandRequest` を突き合わせる。
pub(crate) fn validate_agent_safe_request(
    command: &AgentSafeCommand,
    request: &CommandRequest,
    expected_cwd: Option<&str>,
) -> Result<(), SupervisorError> {
    if request.source != ExecutionSource::Agent {
        return Err(SupervisorError::RequestMismatch {
            detail: format!("expected ExecutionSource::Agent, got {:?}", request.source),
        });
    }
    if request.request_id.trim().is_empty() {
        return Err(SupervisorError::RequestMismatch {
            detail: "CommandRequest.request_id must not be empty".to_string(),
        });
    }
    if request.session_id.trim().is_empty() {
        return Err(SupervisorError::RequestMismatch {
            detail: "CommandRequest.session_id must not be empty".to_string(),
        });
    }
    if request
        .run_id
        .as_deref()
        .is_none_or(|id| id.trim().is_empty())
    {
        return Err(SupervisorError::RequestMismatch {
            detail: "Agent Safe CommandRequest.run_id must be non-empty".to_string(),
        });
    }
    if request.cwd.trim().is_empty() {
        return Err(SupervisorError::RequestMismatch {
            detail: "CommandRequest.cwd must not be empty".to_string(),
        });
    }
    if let Some(expected) = expected_cwd {
        if request.cwd != expected {
            return Err(SupervisorError::RequestMismatch {
                detail: format!(
                    "CommandRequest.cwd '{}' does not match expected_cwd '{}'",
                    request.cwd, expected
                ),
            });
        }
    }
    if request.raw_command != command.normalized_as_str() {
        return Err(SupervisorError::RequestMismatch {
            detail: "CommandRequest.raw_command does not match verified AgentSafeCommand"
                .to_string(),
        });
    }
    Ok(())
}

/// 承認済み入口の fail-closed 照合（チケット消費前・permit 取得後の両方で利用）。
#[allow(clippy::too_many_arguments)]
pub(crate) fn validate_approved_request(
    run_id: &str,
    session_id: &str,
    step_index: u32,
    approval_id: &str,
    expected_raw_command: &str,
    expected_cwd: &str,
    request: &CommandRequest,
) -> Result<(), SupervisorError> {
    if request.source != ExecutionSource::Agent {
        return Err(SupervisorError::RequestMismatch {
            detail: format!("expected ExecutionSource::Agent, got {:?}", request.source),
        });
    }
    if request.request_id.trim().is_empty() {
        return Err(SupervisorError::RequestMismatch {
            detail: "CommandRequest.request_id must not be empty".to_string(),
        });
    }
    if request.session_id != session_id {
        return Err(SupervisorError::RequestMismatch {
            detail: format!(
                "CommandRequest.session_id '{}' does not match run session '{}'",
                request.session_id, session_id
            ),
        });
    }
    if request.run_id.as_deref() != Some(run_id) {
        return Err(SupervisorError::RequestMismatch {
            detail: format!(
                "CommandRequest.run_id {:?} does not match run '{}'",
                request.run_id, run_id
            ),
        });
    }
    if request.step_index != Some(step_index) {
        return Err(SupervisorError::RequestMismatch {
            detail: format!(
                "CommandRequest.step_index {:?} does not match step {}",
                request.step_index, step_index
            ),
        });
    }
    if request.approval_request_id.as_deref() != Some(approval_id) {
        return Err(SupervisorError::RequestMismatch {
            detail: format!(
                "CommandRequest.approval_request_id {:?} does not match binding '{}'",
                request.approval_request_id, approval_id
            ),
        });
    }
    if request.raw_command != expected_raw_command {
        return Err(SupervisorError::RequestMismatch {
            detail: "CommandRequest.raw_command does not match approved command".to_string(),
        });
    }
    if request.cwd != expected_cwd {
        return Err(SupervisorError::RequestMismatch {
            detail: "CommandRequest.cwd does not match approved cwd".to_string(),
        });
    }
    Ok(())
}
