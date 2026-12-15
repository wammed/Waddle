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

/// Execution Engine / Agent / Pipeline 間で共有する実行要求型（Step 0.8 §2.1）
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CommandRequest {
    pub request_id: String,
    pub source: ExecutionSource,
    pub session_id: String,
    pub pane_id: String,
    pub run_id: Option<String>,
    pub step_index: Option<u32>,
    pub raw_command: String,
    pub cwd: String,
    pub approval_ticket_id: Option<String>,
}

/// Execution Engine / Agent / Pipeline / Watchdog 間で共有する実行結果型（Step 0.8 §2.1）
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
            pane_id: "pane-1".to_string(),
            run_id: Some("run-1".to_string()),
            step_index: Some(0),
            raw_command: "/usr/bin/ls -la".to_string(),
            cwd: "/tmp".to_string(),
            approval_ticket_id: None,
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
}
