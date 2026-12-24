//! 共通実行要求・結果・履歴契約（Step 2.1 / Step 9.1 確定）。
//!
//! 本 Step（9.1）では `CommandRequest` / `CommandResult` の最終形式のみを確定し、
//! 実行経路への配線変更は Step 9.3 / 9.5 で行う。既存名・`CommandState`・監査語彙 8 値・
//! DB スキーマはいずれも変更しない。
//!
//! ## 1. `CommandRequest` フィールド充足規則（経路 × フィールド）
//!
//! | フィールド | `User` | `Pipeline` | `Agent` | 備考 |
//! | --- | --- | --- | --- | --- |
//! | `request_id` | 必須 | 必須 | 必須 | 要求単位の一意 ID |
//! | `source` | `user` | `pipeline` | `agent` | `ExecutionSource` |
//! | `session_id` | 必須 | 必須 | 必須 | PTY セッション ID |
//! | `pane_id` | 必須 | 任意（`Some(pane_id)` / 未指定時 `None`） | `None` 可（Step 9.3 決定1） | 実行対象ペイン ID（Pipeline は呼び出し側指定時のみ設定、Agent 専用 PTY は実値がないため `None`） |
//! | `run_id` | `None` | 必須（Pipeline 実行 ID、`pipe_` 接頭辞） | 必須 | Agent Run ID または Pipeline 実行 ID（Step 9.4 実装） |
//! | `step_index` | `None` | 必須（固定 `0`） | 必須 | Agent Run のステップ番号（Pipeline は Step 9.4 実装で固定 `0`） |
//! | `raw_command` | 必須 | 必須（合成後） | 必須 | 実行対象の生コマンド文字列 |
//! | `cwd` | 必須 | 必須 | 必須 | 実行ディレクトリ |
//! | `policy_decision` | 任意（`None` 可） | 必須（Step 9.4 全体評価後） | 必須（Step 9.2 評価後） | `AgentPolicyAction`（3値）＋理由 |
//! | `approval_request_id` | `None` | `AgentReview` 時必須 | `AgentReview` 時必須 | 承認リクエスト自体の ID（`ApprovalRequest::approval_id`） |
//! | `approval_ticket_id` | `None` | 現行は常に `None` | 現行は常に `None` | 予約フィールド（将来チケットに独立 ID が生まれた場合の置き場） |
//! | `pipeline_segments` | `None` | 必須 | `None` | 合成前の segment 文字列列 |
//!
//! **`approval_request_id` と `approval_ticket_id` の役割差**:
//! - `approval_request_id`: 現行の承認ライフサイクル識別子一本（承認待ち・拒否・期限切れ・承認済み実行のすべてで使用）。
//! - `approval_ticket_id`: 現行実装では Agent / Pipeline とも常に `None`（独立したチケット ID は型に存在しない）。
//!   将来チケットに独立 ID が導入された場合の予約フィールドとして後方互換のため残している。
//!
//! ## 2. `CommandResult` フィールド充足規則（経路 × フィールド）
//!
//! | フィールド | `User` | `Pipeline` | `Agent` | 備考 |
//! | --- | --- | --- | --- | --- |
//! | `request_id` | 必須 | 必須 | 必須 | 対応する `CommandRequest::request_id` |
//! | `status` | 必須 | 必須 | 必須 | `CommandState`（不整合・未取得時は `unknown`） |
//! | `exit_code` | 実値 / `None` | 実値 / `None` | 実値 / `None` | 捏造しない（`None` 許容） |
//! | `trust` | 必須 | 必須 | 必須 | `TrustLevel` |
//! | `provenance` | 必須 | 必須 | 必須 | `MeasurementProvenance` |
//! | `output_masked` | 必須 | 必須 | 必須 | マスク済み出力（未実行時は空文字） |
//! | `output_truncated` | 必須 | 必須 | 必須 | 出力切り詰めフラグ |
//! | `duration_ms` | 実値 / `None` | 実値 / `None` | 実値 / `None` | 未実行時は `None` |
//! | `started_at_ms` | 実値 / `None` | 実値 / `None` | 実値 / `None` | 実行開始 epoch ms（未実行時は `None`） |
//! | `finished_at_ms` | 実値 / `None` | 実値 / `None` | 実値 / `None` | 実行終了 epoch ms（未実行時は `None`） |
//! | `termination_reason` | 通常完了は `None` | 通常完了は `None` | 通常完了は `None` | 異常終了・キャンセル・未実行理由 |
//!
//! ## 3. `TerminationReason` と既存語彙の対応表
//!
//! | `TerminationReason` (wire) | 監査語彙 8 値 (`AuditApprovalVocabulary`) | `RunTransitionReason` / 既存状態 | `CommandState`（未実行時） | 備考 |
//! | --- | --- | --- | --- | --- |
//! | `None`（`status = completed`） | `auto` / `approved` | `NormalCompletion` | `completed` | 通常完了時は省略 |
//! | `approval_denied` | `denied` | `ApprovalDenied` | `unknown` | 承認拒否（未実行・アダプター未到達。Agent: Step 9.5 実装済み／Pipeline: 本 Step では未生成） |
//! | `approval_expired` | `timeout` | `Timeout(ApprovalExpired)` | `unknown` | 承認期限切れ（未実行・アダプター未到達。Agent: Step 9.5 実装済み／Pipeline: 本 Step では未生成） |
//! | `blocked_by_policy` | `blocked` | `BlockedByPolicy` | `unknown` | `AgentBlock` 遮断（未実行・アダプター未到達。Agent: Step 9.5 実装済み／Pipeline: 本 Step では未生成） |
//! | `cancelled_by_user` | `denied`（※） | `UserCancelled` / `StoppedUserCancelled` | `interrupted` | ※ `from_aggregated_outcome` と整合。Agent 未実行結末: Step 9.5 実装済み（実行中キャンセルは supervisor 生成で対象外）／Pipeline: 本 Step では未生成 |
//! | `step_timeout` | `timeout` | `Timeout(StepExecution)` / `StoppedStepTimeout` | `interrupted` / `unknown` | 実行タイムアウト（grace 超過で終了コード未着時も原因ベースで本値。Step 9.3 決定4） |
//! | `limit_reached` | `limit_stopped` | `LimitReached` | `unknown` | ステップ上限・リプラン上限到達（未実行・アダプター未到達。Agent: Step 9.5 実装済み、ステップ不特定の上限到達は結果を生成しない／Pipeline: 本 Step では未生成） |
//! | `shell_exited_unexpectedly` | `approved` / `auto`（実行結果） | `ShellExitedUnexpectedly` | `interrupted` | 実行中の予期せぬシェル終了 |
//! | `non_zero_exit` | `approved` / `auto`（実行結果） | `StepFailed`（`CommandState::Failed`） | `failed` | 非ゼロ終了コード |
//! | `execution_error` | —（監査行は別記録） | `ExecutionError` / `InternalInconsistency` | — | 基盤・IPC・内部不整合エラー |
//! | `measurement_unknown` | `approved` / `auto`（実行結果） | `CommandState::Unknown` | `unknown` | 計測不整合または終了コード未取得 |
//!
//! 未実行結末（Step 9.5）の共通規則（Agent 経路・アダプター外 `run_wiring::build_non_executed_step_outcome`）：
//! - `exit_code` / `started_at_ms` / `finished_at_ms` / `duration_ms` は常に `None`、`trust = unknown`、`provenance = manual`、`output_masked = ""`、`output_truncated = false`。
//! - `LimitReached` や run 全体のキャンセルのように対象ステップを特定できない結末では `CommandResult` を生成しない。
//! - run 全体の停止に伴って未確定のまま残る後続ステップには `CommandResult` を生成しない。
//! - Pipeline の未実行結末は Step 9.5 の範囲外であり、現時点では生成しない。
//!
//! 実行前拒否と履歴記録の線引き（Step 9.7）：
//! - 実行アダプターの 4 入口で実行まで到達した結果のみを `ExecutionRecord::from_execution_engine` で
//!   `command_history` へ記録し（`HistoryStore::upsert_record`）、Watchdog へ通知する。
//! - 実行に至らなかった拒否（評価エラー、セッション busy、`cwd` 不一致、チケット消費前エラー等）は
//!   現行どおり `Err(String)` を返し、`command_history` にも Watchdog にも記録しない。
//! - 未実行結末（Step 9.5）もアダプターを通らないため `command_history` / Watchdog へは書かない。
//!
//! 監査語彙の残り 2 値（`awaiting_approval` / `deferred`）は終端結果ではなく進行中／委譲前の状態を表すため、
//! `TerminationReason` には対応 variant を設けない。
//!
//! ## 4. 実行ポリシー 2 層の役割分担（Step 9.2 / D-P9-01）
//!
//! | 層 | 入口 | 戻り値 | 対象経路 | 備考 |
//! | --- | --- | --- | --- | --- |
//! | 厳格評価（共通実行ポリシー） | `CommandPolicy::evaluate_execution_policy(cmd, ctx)` | `AgentPolicyEvaluation`（`to_policy_decision()` で `PolicyDecision` へ射影） | Agent（Step 9.5）・Pipeline（Step 9.4） | `evaluate_for_agent*` は本入口への後方互換委譲。正規化・TOCTOU ピン留め込み |
//! | 軽量評価 | `CommandPolicy::evaluate(cmd)` | `CommandPolicyEvaluation`（`PolicyAction`） | PTY 書き込みガード・History パネル再実行確認 | 対話入力向け。厳格評価の最低防御線としても内部利用 |
//!
//! ## 5. 実行アダプター配線範囲（Step 9.3 / Step 9.4）
//!
//! | 経路 | 入口（`execution_adapter::ExecutionAdapter`） | 権限の正本 | 状態 |
//! | --- | --- | --- | --- |
//! | Agent（Safe） | `execute_agent_safe_request` | `&AgentSafeCommand`（Step 1.8 / 9.2 検証済み証人） | 配線済み（Step 9.3） |
//! | Agent（承認済み） | `execute_approved_step_request` | 承認チケット消費＋`Phase7ApprovedExecutionPermit` | 配線済み（Step 9.3） |
//! | Pipeline（評価） | `CommandPolicy::evaluate_pipeline_policy` | 合成規則＋既存厳格評価（無変更） | 配線済み（Step 9.4・IPC `pipeline_evaluate`） |
//! | Pipeline（Safe） | `execute_pipeline_safe_request` | `&PipelineSafeCommand`（全体評価器発行の証人） | 配線済み（Step 9.4・IPC `pipeline_execute_safe`、監査 `auto`） |
//! | Pipeline（承認提出・承認後実行） | `execute_pipeline_approved_request` | 承認チケット消費（`step_index = 0`）＋`Phase7ApprovedExecutionPermit` | 配線済み（Step 9.4・IPC `pipeline_submit_approval` / `pipeline_execute_approved`） |
//! | User | — | — | 対象外（対話 PTY 書き込み） |
//!
//! いずれの入口でも `CommandRequest` は記録・対応付け専用であり、権限判断の根拠にしない。
//! `CommandRequest` 単体で実行できる入口は設けない。

use crate::command_policy::AgentPolicyAction;
use crate::secret_masker::mask_all;
use serde::{Deserialize, Serialize};

/// 実行要求・実行履歴の投入元（`D-C4` により Watchdog は自律実行を行わないため除外）
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ExecutionSource {
    User,
    Pipeline,
    Agent,
}

/// コマンド文字列の取得経路（§4.6 / §5.3）
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CommandOrigin {
    Osc633,
    Osc133CmdlineUrl,
    InputTracking,
    Agent,
}

/// コマンドの実行状態（§5.2 / 付録 A）
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum CommandState {
    Pending,
    Running,
    Completed,
    Failed,
    Interrupted,
    Unknown,
}

impl CommandState {
    /// 終了コードと OSC 整合性フラグから確定状態を算出する。
    /// `inconsistent == true` または `exit_code == None` の場合は `0`/`1` を捏造せず `Unknown` を返す。
    pub fn from_exit_code(exit_code: Option<i32>, inconsistent: bool) -> Self {
        if inconsistent {
            return Self::Unknown;
        }
        match exit_code {
            Some(0) => Self::Completed,
            Some(_) => Self::Failed,
            None => Self::Unknown,
        }
    }

    /// 終了済みの終端状態かどうかを返す。
    pub fn is_terminal(&self) -> bool {
        matches!(
            self,
            Self::Completed | Self::Failed | Self::Interrupted | Self::Unknown
        )
    }
}

/// 計測情報の信頼度区分（§5.3）
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum TrustLevel {
    Confirmed,
    Inferred,
    Unknown,
}

/// 終了状態・計測値の取得経路
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MeasurementProvenance {
    Osc,
    Manual,
    OsExit,
}

/// ターミナルライフサイクルおよび OSC 観測イベント種別
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TerminalEventKind {
    PromptStart,
    CommandInput,
    CommandStart,
    CommandEnd,
    CwdChanged,
    OscInconsistency,
    ShellFallback,
    ProcessExit,
}

/// 共通実行要求に保持するポリシー判定結果（Step 9.1 / D-P9-01）。
/// 判定区分は既存の `AgentPolicyAction`（`AgentSafe` / `AgentReview` / `AgentBlock`）をそのまま利用する。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PolicyDecision {
    pub action: AgentPolicyAction,
    pub reason: String,
}

/// コマンド単位の終了・未実行理由（Step 9.1）。
/// `CommandState`（実行状態）は変更せず、未実行の結末・キャンセル・失敗・中断理由をここで表現する。
/// 通常完了（`CommandState::Completed`）の場合は `None` とする。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TerminationReason {
    ApprovalDenied,
    ApprovalExpired,
    BlockedByPolicy,
    CancelledByUser,
    StepTimeout,
    LimitReached,
    ShellExitedUnexpectedly,
    NonZeroExit,
    ExecutionError,
    MeasurementUnknown,
}

/// Execution Engine / Agent / Pipeline 間で共有する実行要求型（Step 0.8 §2.1 / Step 9.1）
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CommandRequest {
    pub request_id: String,
    pub source: ExecutionSource,
    pub session_id: String,
    /// 実行対象ペイン ID。Agent 経路は専用 PTY に `pane_id` が存在しないため `None`（Step 9.3 決定1）。
    #[serde(default)]
    pub pane_id: Option<String>,
    pub run_id: Option<String>,
    pub step_index: Option<u32>,
    pub raw_command: String,
    pub cwd: String,
    /// 予約フィールド（現行は Agent / Pipeline とも常に `None`。識別子は `approval_request_id` 一本）。
    /// 将来チケットに独立 ID が導入された場合の置き場として後方互換のため保持する。
    pub approval_ticket_id: Option<String>,
    /// ポリシー評価結果（区分＋理由）。後方互換のため既定 `None`。
    #[serde(default)]
    pub policy_decision: Option<PolicyDecision>,
    /// 承認リクエスト自体の ID（`ApprovalRequest::approval_id`）。現行の承認識別子一本。
    #[serde(default)]
    pub approval_request_id: Option<String>,
    /// Pipeline 経路における合成前の segment 文字列列。Pipeline 経路以外では `None`。
    #[serde(default)]
    pub pipeline_segments: Option<Vec<String>>,
}

/// Execution Engine / Agent / Pipeline / Watchdog 間で共有する実行結果型（Step 0.8 §2.1 / Step 9.1）
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CommandResult {
    pub request_id: String,
    pub status: CommandState,
    pub exit_code: Option<i32>,
    pub trust: TrustLevel,
    pub provenance: MeasurementProvenance,
    pub output_masked: String,
    pub output_truncated: bool,
    pub duration_ms: Option<u64>,
    /// 実行開始時刻（epoch ms）。未実行・未計測時は `None`。
    #[serde(default)]
    pub started_at_ms: Option<i64>,
    /// 実行終了時刻（epoch ms）。未実行・未計測時は `None`。
    #[serde(default)]
    pub finished_at_ms: Option<i64>,
    /// 終了・未実行理由。通常完了（`CommandState::Completed`）時は `None`。
    #[serde(default)]
    pub termination_reason: Option<TerminationReason>,
}

/// `ExecutionRecord::finalize` へ渡す確定情報
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FinalizeExecution {
    pub exit_code: Option<i32>,
    pub finished_at: i64,
    pub masked_output: String,
    pub truncated: bool,
    pub interrupted: bool,
    pub inconsistent: bool,
    pub inconsistency_reason: Option<String>,
}

/// コマンド実行履歴の共通永続化・共有レコード（§5.1 / 付録 A）
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ExecutionRecord {
    pub id: String,
    pub pane_id: String,
    pub terminal_id: String,
    pub session_id: String,
    pub source: ExecutionSource,
    pub agent_run_id: Option<String>,
    pub command: Option<String>,
    pub masked_command: Option<String>,
    pub command_origin: CommandOrigin,
    pub status: CommandState,
    pub trust: TrustLevel,
    pub related_events: Vec<String>,
    pub cwd: String,
    pub started_at: Option<i64>,
    pub finished_at: Option<i64>,
    pub exit_code: Option<i32>,
    pub output: String,
    pub truncated: bool,
    pub osc133: bool,
    pub inconsistent: bool,
    pub inconsistency_reason: Option<String>,
}

impl ExecutionRecord {
    /// `Pending` 状態の初期レコードを生成する（`C` 受信前／登録直後）。
    pub fn new_pending(
        id: String,
        pane_id: String,
        terminal_id: String,
        session_id: String,
        source: ExecutionSource,
        command_origin: CommandOrigin,
        cwd: String,
    ) -> Self {
        Self {
            id,
            pane_id,
            terminal_id,
            session_id,
            source,
            agent_run_id: None,
            command: None,
            masked_command: None,
            command_origin,
            status: CommandState::Pending,
            trust: TrustLevel::Unknown,
            related_events: Vec::new(),
            cwd,
            started_at: None,
            finished_at: None,
            exit_code: None,
            output: String::new(),
            truncated: false,
            osc133: false,
            inconsistent: false,
            inconsistency_reason: None,
        }
    }

    /// 実行終了時にレコードを確定する。
    /// 不整合または終了コード未取得時に固定値 `0`/`1` を捏造しない（§4.6 / §9.3 / 付録 A）。
    pub fn finalize(&mut self, params: FinalizeExecution) {
        self.finished_at = Some(params.finished_at);
        self.output = params.masked_output;
        self.truncated = params.truncated;

        if params.inconsistent {
            self.exit_code = None;
            self.status = CommandState::Unknown;
            self.trust = TrustLevel::Unknown;
            self.inconsistent = true;
            self.inconsistency_reason = params.inconsistency_reason;
            return;
        }

        self.inconsistent = false;
        self.inconsistency_reason = params.inconsistency_reason;
        self.exit_code = params.exit_code;

        if params.interrupted {
            self.status = CommandState::Interrupted;
        } else {
            self.status = CommandState::from_exit_code(params.exit_code, false);
        }
    }

    /// Execution Engine の実行済み `(CommandRequest, CommandResult)` を `ExecutionRecord` へ変換する
    /// （Step 9.7。`WatchdogCommandEvent::from_execution_engine` の姉妹変換）。
    ///
    /// - `id` は `eng_{request_id}` の決定的な値とし、`HistoryStore::upsert_record` を冪等にする。
    /// - `agent_run_id` は Agent のみ `request.run_id`、Pipeline は `None`（実行 ID は `id` 側で担う）。
    /// - `pane_id` / `terminal_id` は実値がない場合空文字（`session_id` で代替しない。Step 9.6 揃え）。
    /// - 生コマンドは保持せず `command = None` / `masked_command = Some(mask_all(...))` のみ保存する。
    /// - `osc133` は `ProcessSupervisor` が OSC 133 境界で計測するため常に `true`。
    /// - `inconsistent` は `status == Unknown && exit_code.is_some()`（`from_execution_engine` と同一規則）。
    pub fn from_execution_engine(request: &CommandRequest, result: &CommandResult) -> Self {
        let inconsistent = result.status == CommandState::Unknown && result.exit_code.is_some();
        let effective_exit_code = if inconsistent { None } else { result.exit_code };
        let effective_trust = if inconsistent {
            TrustLevel::Unknown
        } else {
            result.trust
        };
        // Step 9.6 / 9.7: empty string explicitly denotes "no frontend pane"; never substitute session_id.
        let pane_id = request.pane_id.clone().unwrap_or_default();
        let terminal_id = pane_id.clone();
        let agent_run_id = match request.source {
            ExecutionSource::Agent => request.run_id.clone(),
            ExecutionSource::Pipeline | ExecutionSource::User => None,
        };
        let command_origin = match request.source {
            ExecutionSource::Agent => CommandOrigin::Agent,
            ExecutionSource::User | ExecutionSource::Pipeline => CommandOrigin::InputTracking,
        };

        Self {
            id: format!("eng_{}", request.request_id),
            pane_id,
            terminal_id,
            session_id: request.session_id.clone(),
            source: request.source,
            agent_run_id,
            command: None,
            masked_command: Some(mask_all(&request.raw_command).masked_text),
            command_origin,
            status: result.status,
            trust: effective_trust,
            related_events: Vec::new(),
            cwd: request.cwd.clone(),
            started_at: result.started_at_ms,
            finished_at: result.finished_at_ms,
            exit_code: effective_exit_code,
            output: result.output_masked.clone(),
            truncated: result.output_truncated,
            osc133: true,
            inconsistent,
            inconsistency_reason: None,
        }
    }
}

/// ターミナルイベントの構造化表現（Watchdog / 履歴相関用）
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TerminalEvent {
    pub id: String,
    pub kind: TerminalEventKind,
    pub terminal_id: String,
    pub session_id: String,
    pub pane_id: String,
    pub command_id: Option<String>,
    pub timestamp_ms: i64,
    pub exit_code: Option<i32>,
    pub cwd: Option<String>,
    pub trust: TrustLevel,
    pub detail: Option<String>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_command_state_from_exit_code_never_fabricates() {
        assert_eq!(
            CommandState::from_exit_code(Some(0), false),
            CommandState::Completed
        );
        assert_eq!(
            CommandState::from_exit_code(Some(1), false),
            CommandState::Failed
        );
        assert_eq!(
            CommandState::from_exit_code(Some(130), false),
            CommandState::Failed
        );
        assert_eq!(
            CommandState::from_exit_code(None, false),
            CommandState::Unknown
        );
        assert_eq!(
            CommandState::from_exit_code(Some(0), true),
            CommandState::Unknown
        );
    }

    #[test]
    fn test_command_state_is_terminal_variants() {
        assert!(!CommandState::Pending.is_terminal());
        assert!(!CommandState::Running.is_terminal());
        assert!(CommandState::Completed.is_terminal());
        assert!(CommandState::Failed.is_terminal());
        assert!(CommandState::Interrupted.is_terminal());
        assert!(CommandState::Unknown.is_terminal());
    }

    #[test]
    fn test_execution_record_finalize_preserves_unknown_on_missing_or_inconsistent() {
        let mut rec = ExecutionRecord::new_pending(
            "rec-1".to_string(),
            "pane-1".to_string(),
            "term-1".to_string(),
            "sess-1".to_string(),
            ExecutionSource::User,
            CommandOrigin::Osc633,
            "/tmp".to_string(),
        );
        rec.trust = TrustLevel::Confirmed;
        rec.finalize(FinalizeExecution {
            exit_code: Some(0),
            finished_at: 1700000001000,
            masked_output: "out".to_string(),
            truncated: false,
            interrupted: false,
            inconsistent: true,
            inconsistency_reason: Some("duplicate_osc_133_d".to_string()),
        });

        assert_eq!(rec.status, CommandState::Unknown);
        assert_eq!(rec.exit_code, None);
        assert_eq!(rec.trust, TrustLevel::Unknown);
        assert!(rec.inconsistent);
        assert_eq!(
            rec.inconsistency_reason.as_deref(),
            Some("duplicate_osc_133_d")
        );

        let mut rec2 = ExecutionRecord::new_pending(
            "rec-2".to_string(),
            "pane-1".to_string(),
            "term-1".to_string(),
            "sess-1".to_string(),
            ExecutionSource::User,
            CommandOrigin::InputTracking,
            "/tmp".to_string(),
        );
        rec2.trust = TrustLevel::Inferred;
        rec2.finalize(FinalizeExecution {
            exit_code: None,
            finished_at: 1700000002000,
            masked_output: String::new(),
            truncated: false,
            interrupted: false,
            inconsistent: false,
            inconsistency_reason: None,
        });

        assert_eq!(rec2.status, CommandState::Unknown);
        assert_eq!(rec2.exit_code, None);
        assert!(!rec2.inconsistent);
    }

    #[test]
    fn test_serde_wire_format_roundtrips_match_ts_contract() {
        assert_eq!(
            serde_json::to_string(&ExecutionSource::Pipeline).unwrap(),
            "\"pipeline\""
        );
        assert_eq!(
            serde_json::to_string(&CommandOrigin::Osc133CmdlineUrl).unwrap(),
            "\"osc133_cmdline_url\""
        );
        assert_eq!(
            serde_json::to_string(&MeasurementProvenance::OsExit).unwrap(),
            "\"os_exit\""
        );
        assert_eq!(
            serde_json::to_string(&TerminalEventKind::OscInconsistency).unwrap(),
            "\"osc_inconsistency\""
        );

        let req = CommandRequest {
            request_id: "req-1".to_string(),
            source: ExecutionSource::Agent,
            session_id: "sess-1".to_string(),
            pane_id: Some("pane-1".to_string()),
            run_id: Some("run-1".to_string()),
            step_index: Some(0),
            raw_command: "/usr/bin/ls -la".to_string(),
            cwd: "/tmp".to_string(),
            approval_ticket_id: None,
            policy_decision: None,
            approval_request_id: None,
            pipeline_segments: None,
        };
        let req_json = serde_json::to_string(&req).unwrap();
        let req_back: CommandRequest = serde_json::from_str(&req_json).unwrap();
        assert_eq!(req_back, req);

        let res = CommandResult {
            request_id: "req-1".to_string(),
            status: CommandState::Completed,
            exit_code: Some(0),
            trust: TrustLevel::Confirmed,
            provenance: MeasurementProvenance::Osc,
            output_masked: "ok".to_string(),
            output_truncated: false,
            duration_ms: Some(12),
            started_at_ms: None,
            finished_at_ms: None,
            termination_reason: None,
        };
        let res_json = serde_json::to_string(&res).unwrap();
        let res_back: CommandResult = serde_json::from_str(&res_json).unwrap();
        assert_eq!(res_back, res);

        let ev = TerminalEvent {
            id: "ev-1".to_string(),
            kind: TerminalEventKind::CommandEnd,
            terminal_id: "term-1".to_string(),
            session_id: "sess-1".to_string(),
            pane_id: "pane-1".to_string(),
            command_id: Some("rec-1".to_string()),
            timestamp_ms: 1700000003000,
            exit_code: Some(0),
            cwd: Some("/tmp".to_string()),
            trust: TrustLevel::Confirmed,
            detail: None,
        };
        let ev_json = serde_json::to_string(&ev).unwrap();
        let ev_back: TerminalEvent = serde_json::from_str(&ev_json).unwrap();
        assert_eq!(ev_back, ev);
    }

    #[test]
    fn test_step9_1_request_result_roundtrip_and_legacy_json_compat() {
        // 1. Populated Step 9.1 fields roundtrip faithfully
        let req_full = CommandRequest {
            request_id: "req-p9-1".to_string(),
            source: ExecutionSource::Pipeline,
            session_id: "sess-p9".to_string(),
            pane_id: Some("pane-p9".to_string()),
            run_id: None,
            step_index: None,
            raw_command: "cat a.txt | grep foo".to_string(),
            cwd: "/workspace".to_string(),
            approval_ticket_id: Some("tkt-1".to_string()),
            policy_decision: Some(PolicyDecision {
                action: AgentPolicyAction::AgentReview,
                reason: "pipeline requires review".to_string(),
            }),
            approval_request_id: Some("apr-1".to_string()),
            pipeline_segments: Some(vec!["cat a.txt".to_string(), "grep foo".to_string()]),
        };
        let req_full_json = serde_json::to_string(&req_full).unwrap();
        assert!(req_full_json.contains("\"action\":\"AgentReview\""));
        assert!(req_full_json.contains("\"approval_request_id\":\"apr-1\""));
        assert!(req_full_json.contains("\"pipeline_segments\":[\"cat a.txt\",\"grep foo\"]"));
        let req_full_back: CommandRequest = serde_json::from_str(&req_full_json).unwrap();
        assert_eq!(req_full_back, req_full);

        let res_full = CommandResult {
            request_id: "req-p9-1".to_string(),
            status: CommandState::Failed,
            exit_code: None,
            trust: TrustLevel::Confirmed,
            provenance: MeasurementProvenance::Manual,
            output_masked: String::new(),
            output_truncated: false,
            duration_ms: None,
            started_at_ms: Some(1_766_000_000_000),
            finished_at_ms: Some(1_766_000_000_500),
            termination_reason: Some(TerminationReason::ApprovalExpired),
        };
        let res_full_json = serde_json::to_string(&res_full).unwrap();
        assert!(res_full_json.contains("\"started_at_ms\":1766000000000"));
        assert!(res_full_json.contains("\"finished_at_ms\":1766000000500"));
        assert!(res_full_json.contains("\"termination_reason\":\"approval_expired\""));
        let res_full_back: CommandResult = serde_json::from_str(&res_full_json).unwrap();
        assert_eq!(res_full_back, res_full);

        // 2. Legacy JSON without Step 9.1 fields deserializes cleanly with None defaults
        let legacy_req_json = r#"{
            "request_id": "req-legacy",
            "source": "agent",
            "session_id": "sess-1",
            "pane_id": "pane-1",
            "run_id": "run-1",
            "step_index": 0,
            "raw_command": "/usr/bin/pwd",
            "cwd": "/tmp",
            "approval_ticket_id": null
        }"#;
        let legacy_req: CommandRequest = serde_json::from_str(legacy_req_json).unwrap();
        assert_eq!(legacy_req.policy_decision, None);
        assert_eq!(legacy_req.approval_request_id, None);
        assert_eq!(legacy_req.pipeline_segments, None);
        assert_eq!(legacy_req.pane_id.as_deref(), Some("pane-1"));

        // 2b. Agent JSON with omitted or null pane_id deserializes cleanly to None (Step 9.3 Decision 1)
        let no_pane_req_json = r#"{
            "request_id": "req-agent-no-pane",
            "source": "agent",
            "session_id": "sess-1",
            "run_id": "run-1",
            "step_index": 0,
            "raw_command": "/usr/bin/pwd",
            "cwd": "/tmp",
            "approval_ticket_id": null
        }"#;
        let no_pane_req: CommandRequest = serde_json::from_str(no_pane_req_json).unwrap();
        assert_eq!(no_pane_req.pane_id, None);

        let legacy_res_json = r#"{
            "request_id": "req-legacy",
            "status": "completed",
            "exit_code": 0,
            "trust": "confirmed",
            "provenance": "osc",
            "output_masked": "/tmp",
            "output_truncated": false,
            "duration_ms": 5
        }"#;
        let legacy_res: CommandResult = serde_json::from_str(legacy_res_json).unwrap();
        assert_eq!(legacy_res.started_at_ms, None);
        assert_eq!(legacy_res.finished_at_ms, None);
        assert_eq!(legacy_res.termination_reason, None);

        // 3. Wire format matches TS union strings for every TerminationReason variant
        let cases = [
            (TerminationReason::ApprovalDenied, "\"approval_denied\""),
            (TerminationReason::ApprovalExpired, "\"approval_expired\""),
            (TerminationReason::BlockedByPolicy, "\"blocked_by_policy\""),
            (TerminationReason::CancelledByUser, "\"cancelled_by_user\""),
            (TerminationReason::StepTimeout, "\"step_timeout\""),
            (TerminationReason::LimitReached, "\"limit_reached\""),
            (
                TerminationReason::ShellExitedUnexpectedly,
                "\"shell_exited_unexpectedly\"",
            ),
            (TerminationReason::NonZeroExit, "\"non_zero_exit\""),
            (TerminationReason::ExecutionError, "\"execution_error\""),
            (
                TerminationReason::MeasurementUnknown,
                "\"measurement_unknown\"",
            ),
        ];
        for (variant, expected_json) in cases {
            assert_eq!(serde_json::to_string(&variant).unwrap(), expected_json);
            let parsed: TerminationReason = serde_json::from_str(expected_json).unwrap();
            assert_eq!(parsed, variant);
        }
    }

    #[test]
    fn test_step9_7_execution_record_from_execution_engine_contract() {
        let fake_secret = ["sk", "supersecret971234567890"].join("-");

        // 1. Agent request without pane_id: preserves agent_run_id, masks secret, empty pane/terminal.
        let agent_req = CommandRequest {
            request_id: "run-97:1:safe".to_string(),
            source: ExecutionSource::Agent,
            session_id: "sess-97".to_string(),
            pane_id: None,
            run_id: Some("run-97".to_string()),
            step_index: Some(1),
            raw_command: format!("OPENAI_API_KEY={} pwd", fake_secret),
            cwd: "/tmp/ws".to_string(),
            approval_ticket_id: None,
            policy_decision: None,
            approval_request_id: None,
            pipeline_segments: None,
        };
        let agent_res = CommandResult {
            request_id: agent_req.request_id.clone(),
            status: CommandState::Completed,
            exit_code: Some(0),
            trust: TrustLevel::Confirmed,
            provenance: MeasurementProvenance::Osc,
            output_masked: "/tmp/ws".to_string(),
            output_truncated: false,
            duration_ms: Some(12),
            started_at_ms: Some(1_000),
            finished_at_ms: Some(1_012),
            termination_reason: None,
        };
        let agent_rec = ExecutionRecord::from_execution_engine(&agent_req, &agent_res);
        assert_eq!(agent_rec.id, "eng_run-97:1:safe");
        assert_eq!(agent_rec.source, ExecutionSource::Agent);
        assert_eq!(agent_rec.agent_run_id.as_deref(), Some("run-97"));
        assert_eq!(agent_rec.pane_id, "");
        assert_eq!(agent_rec.terminal_id, "");
        assert_eq!(agent_rec.session_id, "sess-97");
        assert_eq!(agent_rec.command, None);
        assert!(!agent_rec
            .masked_command
            .as_deref()
            .unwrap()
            .contains(&fake_secret));
        assert_eq!(agent_rec.command_origin, CommandOrigin::Agent);
        assert_eq!(agent_rec.status, CommandState::Completed);
        assert_eq!(agent_rec.trust, TrustLevel::Confirmed);
        assert_eq!(agent_rec.exit_code, Some(0));
        assert_eq!(agent_rec.started_at, Some(1_000));
        assert_eq!(agent_rec.finished_at, Some(1_012));
        assert_eq!(agent_rec.output, "/tmp/ws");
        assert!(!agent_rec.truncated);
        assert!(agent_rec.osc133);
        assert!(!agent_rec.inconsistent);

        // 2. Pipeline request: agent_run_id is None, origin is InputTracking, preserves real pane_id.
        let pipe_req = CommandRequest {
            request_id: "pipe_97:0:safe".to_string(),
            source: ExecutionSource::Pipeline,
            session_id: "sess-97-p".to_string(),
            pane_id: Some("pane-97".to_string()),
            run_id: Some("pipe_97".to_string()),
            step_index: Some(0),
            raw_command: "cat a | wc -l".to_string(),
            cwd: "/tmp/ws".to_string(),
            approval_ticket_id: None,
            policy_decision: None,
            approval_request_id: None,
            pipeline_segments: Some(vec!["cat a".to_string(), "wc -l".to_string()]),
        };
        let pipe_res = CommandResult {
            request_id: pipe_req.request_id.clone(),
            status: CommandState::Unknown,
            exit_code: Some(7), // inconsistent: Unknown with exit_code
            trust: TrustLevel::Confirmed,
            provenance: MeasurementProvenance::Osc,
            output_masked: String::new(),
            output_truncated: true,
            duration_ms: None,
            started_at_ms: None,
            finished_at_ms: None,
            termination_reason: Some(TerminationReason::MeasurementUnknown),
        };
        let pipe_rec = ExecutionRecord::from_execution_engine(&pipe_req, &pipe_res);
        assert_eq!(pipe_rec.id, "eng_pipe_97:0:safe");
        assert_eq!(pipe_rec.source, ExecutionSource::Pipeline);
        assert_eq!(pipe_rec.agent_run_id, None);
        assert_eq!(pipe_rec.pane_id, "pane-97");
        assert_eq!(pipe_rec.terminal_id, "pane-97");
        assert_eq!(pipe_rec.command_origin, CommandOrigin::InputTracking);
        assert_eq!(pipe_rec.started_at, None);
        assert_eq!(pipe_rec.finished_at, None);
        assert!(pipe_rec.truncated);
        assert!(pipe_rec.osc133);
        assert!(pipe_rec.inconsistent);
        assert_eq!(pipe_rec.exit_code, None);
        assert_eq!(pipe_rec.trust, TrustLevel::Unknown);
    }
}
