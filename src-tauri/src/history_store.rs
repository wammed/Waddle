use crate::config::{HistoryConfig, HISTORY_RETENTION_DAYS_MAX, HISTORY_RETENTION_DAYS_MIN};
use crate::execution_types::{
    CommandOrigin, CommandState, ExecutionRecord, ExecutionSource, TrustLevel,
};
use crate::secret_masker;
use parking_lot::Mutex;
use rusqlite::{params, params_from_iter, types::Value, Connection, OptionalExtension};
use serde::{Deserialize, Serialize};
use std::fs;
#[cfg(unix)]
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

const DEFAULT_QUERY_LIMIT: usize = 50;
const MAX_QUERY_LIMIT: usize = 500;
const DEFAULT_AUDIT_LIMIT: usize = 200;
const PERIODIC_PRUNE_WRITE_CADENCE: usize = 25;
const MS_PER_DAY: i64 = 86_400_000;

pub const AI_CONTEXT_METADATA_LIMIT: usize = 5;
pub const AI_CONTEXT_OUTPUT_LIMIT: usize = 2;
pub const AI_CONTEXT_COMPRESSED_OUTPUT_MAX_CHARS: usize = 2048;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct HistoryRetentionPolicy {
    pub retention_days: u32,
    pub max_size_bytes: u64,
    pub max_records: usize,
}

impl Default for HistoryRetentionPolicy {
    fn default() -> Self {
        Self::from(&HistoryConfig::default())
    }
}

impl From<&HistoryConfig> for HistoryRetentionPolicy {
    fn from(cfg: &HistoryConfig) -> Self {
        let norm = cfg.normalized();
        Self {
            retention_days: norm.retention_days,
            max_size_bytes: u64::from(norm.max_size_mb).saturating_mul(1024 * 1024),
            max_records: norm.max_records,
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct PruneReport {
    pub expired_deleted: usize,
    pub fifo_deleted: usize,
    pub vacuumed: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LegacySessionHistoryEntry {
    pub id: String,
    pub command: String,
    pub cwd: String,
    pub timestamp: i64,
    #[serde(default, alias = "durationMs")]
    pub duration_ms: Option<u64>,
    #[serde(default, alias = "exitCode")]
    pub exit_code: Option<i32>,
    #[serde(default, alias = "outputSnippet")]
    pub output_snippet: Option<String>,
    #[serde(default, alias = "paneId")]
    pub pane_id: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AiHistoryMetadataItem {
    pub id: String,
    pub session_id: String,
    pub pane_id: String,
    pub command_masked: String,
    pub cwd: String,
    pub status: CommandState,
    pub exit_code: Option<i32>,
    pub trust: TrustLevel,
    pub started_at: Option<i64>,
    pub finished_at: Option<i64>,
    pub duration_ms: Option<i64>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AiHistoryOutputItem {
    pub command_id: String,
    pub command_masked: String,
    pub status: CommandState,
    pub exit_code: Option<i32>,
    pub trust: TrustLevel,
    pub output_compressed: String,
    pub output_truncated: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AiHistoryContext {
    pub session_id: String,
    pub pane_id: Option<String>,
    pub recent_commands: Vec<AiHistoryMetadataItem>,
    pub recent_outputs: Vec<AiHistoryOutputItem>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct HistoryQuery {
    pub session_id: Option<String>,
    pub pane_id: Option<String>,
    pub source: Option<ExecutionSource>,
    pub status: Option<CommandState>,
    pub search: Option<String>,
    pub limit: Option<usize>,
    pub offset: Option<usize>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HistoryQueryResult {
    pub records: Vec<ExecutionRecord>,
    pub total_count: usize,
    pub has_more: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HistoryStats {
    pub total_records: usize,
    pub audit_records: usize,
    pub db_size_bytes: u64,
    pub recovered_from_corruption: bool,
}

/// Maximum UTF-8 byte length persisted in `watchdog_audit_log.detail` (D-P7-05).
pub const WATCHDOG_AUDIT_DETAIL_MAX_BYTES: usize = 4 * 1024;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AgentAuditEntry {
    pub id: String,
    pub run_id: String,
    pub step_index: u32,
    pub command_masked: String,
    pub policy_action: String,
    pub policy_reason: String,
    pub approval_status: String,
    pub exit_code: Option<i32>,
    pub created_at: i64,
}

/// Append-only record capturing the terminal state and reason of an Agent Run (`agent_run_outcomes`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AgentRunOutcomeRecord {
    pub run_id: String,
    pub session_id: String,
    /// One of `"completed"`, `"failed"`, `"cancelled"`.
    pub terminal_state: String,
    /// Serialized snapshot `RunTransitionReason`.
    pub terminal_reason: String,
    pub terminal_error: Option<String>,
    pub created_at: i64,
}

/// Append-only audit entry stored in the dedicated `watchdog_audit_log` table (`D-P7-05`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WatchdogAuditEntry {
    pub id: String,
    pub session_id: String,
    pub event_kind: String,
    pub classification: String,
    pub trigger: Option<String>,
    pub request_id: Option<String>,
    pub cluster_id: Option<String>,
    pub command_masked: String,
    pub exit_code: Option<i32>,
    pub suppressed_count: u64,
    pub first_seen_at: Option<i64>,
    pub last_seen_at: Option<i64>,
    pub detail: String,
    pub created_at: i64,
}

fn now_millis() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as i64
}

fn source_to_str(source: ExecutionSource) -> &'static str {
    match source {
        ExecutionSource::User => "user",
        ExecutionSource::Pipeline => "pipeline",
        ExecutionSource::Agent => "agent",
    }
}

fn str_to_source(s: &str) -> rusqlite::Result<ExecutionSource> {
    match s {
        "user" => Ok(ExecutionSource::User),
        "pipeline" => Ok(ExecutionSource::Pipeline),
        "agent" => Ok(ExecutionSource::Agent),
        other => Err(rusqlite::Error::FromSqlConversionFailure(
            0,
            rusqlite::types::Type::Text,
            format!("Invalid ExecutionSource: {}", other).into(),
        )),
    }
}

fn origin_to_str(origin: CommandOrigin) -> &'static str {
    match origin {
        CommandOrigin::Osc633 => "osc633",
        CommandOrigin::Osc133CmdlineUrl => "osc133_cmdline_url",
        CommandOrigin::InputTracking => "input_tracking",
        CommandOrigin::Agent => "agent",
    }
}

fn str_to_origin(s: &str) -> rusqlite::Result<CommandOrigin> {
    match s {
        "osc633" => Ok(CommandOrigin::Osc633),
        "osc133_cmdline_url" => Ok(CommandOrigin::Osc133CmdlineUrl),
        "input_tracking" => Ok(CommandOrigin::InputTracking),
        "agent" => Ok(CommandOrigin::Agent),
        other => Err(rusqlite::Error::FromSqlConversionFailure(
            0,
            rusqlite::types::Type::Text,
            format!("Invalid CommandOrigin: {}", other).into(),
        )),
    }
}

fn state_to_str(state: CommandState) -> &'static str {
    match state {
        CommandState::Pending => "pending",
        CommandState::Running => "running",
        CommandState::Completed => "completed",
        CommandState::Failed => "failed",
        CommandState::Interrupted => "interrupted",
        CommandState::Unknown => "unknown",
    }
}

fn str_to_state(s: &str) -> rusqlite::Result<CommandState> {
    match s {
        "pending" => Ok(CommandState::Pending),
        "running" => Ok(CommandState::Running),
        "completed" => Ok(CommandState::Completed),
        "failed" => Ok(CommandState::Failed),
        "interrupted" => Ok(CommandState::Interrupted),
        "unknown" => Ok(CommandState::Unknown),
        other => Err(rusqlite::Error::FromSqlConversionFailure(
            0,
            rusqlite::types::Type::Text,
            format!("Invalid CommandState: {}", other).into(),
        )),
    }
}

fn trust_to_str(trust: TrustLevel) -> &'static str {
    match trust {
        TrustLevel::Confirmed => "confirmed",
        TrustLevel::Inferred => "inferred",
        TrustLevel::Unknown => "unknown",
    }
}

fn str_to_trust(s: &str) -> rusqlite::Result<TrustLevel> {
    match s {
        "confirmed" => Ok(TrustLevel::Confirmed),
        "inferred" => Ok(TrustLevel::Inferred),
        "unknown" => Ok(TrustLevel::Unknown),
        other => Err(rusqlite::Error::FromSqlConversionFailure(
            0,
            rusqlite::types::Type::Text,
            format!("Invalid TrustLevel: {}", other).into(),
        )),
    }
}

fn escape_like_pattern(raw: &str) -> String {
    let mut escaped = String::with_capacity(raw.len());
    for ch in raw.chars() {
        match ch {
            '\\' | '%' | '_' => {
                escaped.push('\\');
                escaped.push(ch);
            }
            _ => escaped.push(ch),
        }
    }
    escaped
}

pub fn default_history_db_path() -> Result<PathBuf, String> {
    if let Ok(xdg_data) = std::env::var("XDG_DATA_HOME") {
        let trimmed = xdg_data.trim();
        if !trimmed.is_empty() {
            return Ok(PathBuf::from(trimmed).join("waddle").join("history.db"));
        }
    }
    let base = dirs::data_local_dir()
        .or_else(|| dirs::home_dir().map(|h| h.join(".local").join("share")))
        .ok_or_else(|| "Failed to resolve local data directory".to_string())?;
    Ok(base.join("waddle").join("history.db"))
}

fn ensure_dir_0700(dir: &Path) -> Result<(), String> {
    if !dir.exists() {
        fs::create_dir_all(dir)
            .map_err(|e| format!("Failed to create history directory {:?}: {}", dir, e))?;
    }
    #[cfg(unix)]
    {
        fs::set_permissions(dir, fs::Permissions::from_mode(0o700)).map_err(|e| {
            format!(
                "Failed to set 0700 permissions on history directory {:?}: {}",
                dir, e
            )
        })?;
    }
    Ok(())
}

fn ensure_file_0600(file_path: &Path) {
    if file_path.exists() {
        #[cfg(unix)]
        {
            let _ = fs::set_permissions(file_path, fs::Permissions::from_mode(0o600));
        }
    }
}

fn ensure_db_files_0600(db_path: &Path) {
    ensure_file_0600(db_path);
    let base = db_path.to_string_lossy();
    ensure_file_0600(&PathBuf::from(format!("{}-wal", base)));
    ensure_file_0600(&PathBuf::from(format!("{}-shm", base)));
}

fn quarantine_corrupt_db(db_path: &Path) {
    let ts = now_millis();
    let base = db_path.to_string_lossy();
    let candidates = [
        db_path.to_path_buf(),
        PathBuf::from(format!("{}-wal", base)),
        PathBuf::from(format!("{}-shm", base)),
    ];
    for candidate in candidates {
        if candidate.exists() {
            let quarantined = PathBuf::from(format!("{}.corrupt.{}", candidate.display(), ts));
            if fs::rename(&candidate, &quarantined).is_ok() {
                ensure_file_0600(&quarantined);
            } else {
                let _ = fs::remove_file(&candidate);
            }
        }
    }
}

fn configure_connection(conn: &Connection) -> Result<(), String> {
    conn.execute_batch(
        "
        PRAGMA auto_vacuum = INCREMENTAL;
        PRAGMA journal_mode = WAL;
        PRAGMA synchronous = NORMAL;
        PRAGMA foreign_keys = ON;
        PRAGMA busy_timeout = 5000;
        ",
    )
    .map_err(|e| format!("Failed to configure SQLite PRAGMAs: {}", e))
}

fn check_integrity_inner(conn: &Connection) -> Result<bool, String> {
    let mut stmt = conn
        .prepare("PRAGMA quick_check;")
        .map_err(|e| format!("Failed to prepare quick_check: {}", e))?;
    let rows = stmt
        .query_map([], |row| row.get::<_, String>(0))
        .map_err(|e| format!("Failed to run quick_check: {}", e))?;
    let mut ok = false;
    for row in rows {
        let msg = row.map_err(|e| format!("Failed reading quick_check result: {}", e))?;
        if msg == "ok" {
            ok = true;
        } else {
            return Ok(false);
        }
    }
    Ok(ok)
}

fn init_schema(conn: &Connection) -> Result<(), String> {
    let user_version: i64 = conn
        .query_row("PRAGMA user_version;", [], |row| row.get(0))
        .map_err(|e| format!("Failed to read SQLite user_version: {}", e))?;
    let has_audit_table: i64 = conn
        .query_row(
            "SELECT COUNT(*) FROM sqlite_master WHERE type = 'table' AND name = 'agent_audit_log'",
            [],
            |row| row.get(0),
        )
        .map_err(|e| format!("Failed to inspect SQLite tables: {}", e))?;

    if has_audit_table == 0 {
        conn.execute_batch(
            "
            CREATE TABLE IF NOT EXISTS command_history (
                id TEXT PRIMARY KEY,
                pane_id TEXT NOT NULL,
                terminal_id TEXT NOT NULL,
                session_id TEXT NOT NULL,
                source TEXT NOT NULL CHECK (source IN ('user', 'pipeline', 'agent')),
                agent_run_id TEXT,
                command_masked TEXT NOT NULL,
                command_origin TEXT NOT NULL CHECK (
                    command_origin IN ('osc633', 'osc133_cmdline_url', 'input_tracking', 'agent')
                ),
                status TEXT NOT NULL CHECK (
                    status IN ('pending', 'running', 'completed', 'failed', 'interrupted', 'unknown')
                ),
                trust TEXT NOT NULL CHECK (trust IN ('confirmed', 'inferred', 'unknown')),
                related_events_json TEXT NOT NULL DEFAULT '[]',
                cwd TEXT NOT NULL,
                started_at INTEGER,
                finished_at INTEGER,
                duration_ms INTEGER,
                exit_code INTEGER,
                output_masked TEXT NOT NULL DEFAULT '',
                output_truncated INTEGER NOT NULL DEFAULT 0,
                osc133 INTEGER NOT NULL DEFAULT 0,
                inconsistent INTEGER NOT NULL DEFAULT 0,
                inconsistency_reason TEXT,
                redaction_count INTEGER NOT NULL DEFAULT 0,
                created_at INTEGER NOT NULL,
                updated_at INTEGER NOT NULL
            );

            CREATE INDEX IF NOT EXISTS idx_command_history_started
                ON command_history (started_at DESC, created_at DESC);
            CREATE INDEX IF NOT EXISTS idx_command_history_session
                ON command_history (session_id, started_at DESC);
            CREATE INDEX IF NOT EXISTS idx_command_history_status
                ON command_history (status);
            CREATE INDEX IF NOT EXISTS idx_command_history_source
                ON command_history (source);

            CREATE TABLE IF NOT EXISTS agent_audit_log (
                id TEXT PRIMARY KEY,
                run_id TEXT NOT NULL,
                step_index INTEGER NOT NULL,
                command_masked TEXT NOT NULL,
                policy_action TEXT NOT NULL CHECK (
                    policy_action IN ('AgentSafe', 'AgentReview', 'AgentBlock')
                ),
                policy_reason TEXT NOT NULL,
                approval_status TEXT NOT NULL CHECK (
                    approval_status IN (
                        'auto',
                        'awaiting_approval',
                        'approved',
                        'denied',
                        'timeout',
                        'blocked',
                        'deferred',
                        'limit_stopped'
                    )
                ),
                exit_code INTEGER,
                created_at INTEGER NOT NULL
            );

            CREATE INDEX IF NOT EXISTS idx_agent_audit_log_run
                ON agent_audit_log (run_id, step_index ASC);
            CREATE INDEX IF NOT EXISTS idx_agent_audit_log_created
                ON agent_audit_log (created_at DESC);

            CREATE TRIGGER IF NOT EXISTS prevent_agent_audit_log_delete
                BEFORE DELETE ON agent_audit_log
            BEGIN
                SELECT RAISE(ABORT, 'agent_audit_log cannot be deleted (D-P2-03)');
            END;

            CREATE TABLE IF NOT EXISTS watchdog_audit_log (
                id TEXT PRIMARY KEY,
                session_id TEXT NOT NULL,
                event_kind TEXT NOT NULL CHECK (
                    event_kind IN (
                        'diagnosis_requested',
                        'diagnosis_completed',
                        'diagnosis_failed',
                        'duplicates_suppressed'
                    )
                ),
                classification TEXT NOT NULL CHECK (
                    classification IN ('record_only', 'explicit_diagnosis', 'fatal_pattern')
                ),
                trigger TEXT CHECK (
                    trigger IS NULL OR trigger IN ('fatal_pattern', 'explicit_user_request')
                ),
                request_id TEXT,
                cluster_id TEXT,
                command_masked TEXT NOT NULL DEFAULT '',
                exit_code INTEGER,
                suppressed_count INTEGER NOT NULL DEFAULT 0,
                first_seen_at INTEGER,
                last_seen_at INTEGER,
                detail TEXT NOT NULL DEFAULT '',
                created_at INTEGER NOT NULL
            );

            CREATE INDEX IF NOT EXISTS idx_watchdog_audit_log_session
                ON watchdog_audit_log (session_id, created_at DESC);
            CREATE INDEX IF NOT EXISTS idx_watchdog_audit_log_created
                ON watchdog_audit_log (created_at DESC);

            CREATE TRIGGER IF NOT EXISTS prevent_watchdog_audit_log_delete
                BEFORE DELETE ON watchdog_audit_log
            BEGIN
                SELECT RAISE(ABORT, 'watchdog_audit_log cannot be deleted (D-P7-05)');
            END;

            CREATE TABLE IF NOT EXISTS agent_run_outcomes (
                run_id TEXT PRIMARY KEY,
                session_id TEXT NOT NULL,
                terminal_state TEXT NOT NULL CHECK (
                    terminal_state IN ('completed', 'failed', 'cancelled')
                ),
                terminal_reason TEXT NOT NULL,
                terminal_error TEXT,
                created_at INTEGER NOT NULL
            );

            CREATE INDEX IF NOT EXISTS idx_agent_run_outcomes_created
                ON agent_run_outcomes (created_at DESC);

            CREATE TABLE IF NOT EXISTS history_meta (
                key TEXT PRIMARY KEY,
                value TEXT NOT NULL
            );

            PRAGMA user_version = 4;
            ",
        )
        .map_err(|e| format!("Failed to initialize SQLite history schema: {}", e))?;
        return Ok(());
    }

    if user_version < 2 {
        migrate_audit_log_v1_to_v2(conn)?;
    }

    if user_version < 3 {
        migrate_watchdog_audit_v2_to_v3(conn)?;
    }

    if user_version < 4 {
        migrate_run_outcomes_v3_to_v4(conn)?;
    }

    Ok(())
}

fn migrate_audit_log_v1_to_v2(conn: &Connection) -> Result<(), String> {
    let tx = conn
        .unchecked_transaction()
        .map_err(|e| format!("Failed to begin v1->v2 audit migration transaction: {}", e))?;

    let pre_count: i64 = tx
        .query_row("SELECT COUNT(*) FROM agent_audit_log", [], |row| row.get(0))
        .map_err(|e| format!("Failed to count pre-migration agent_audit_log rows: {}", e))?;

    tx.execute_batch(
        "
        DROP TRIGGER IF EXISTS prevent_agent_audit_log_delete;
        DROP TABLE IF EXISTS agent_audit_log_v2;

        CREATE TABLE agent_audit_log_v2 (
            id TEXT PRIMARY KEY,
            run_id TEXT NOT NULL,
            step_index INTEGER NOT NULL,
            command_masked TEXT NOT NULL,
            policy_action TEXT NOT NULL CHECK (
                policy_action IN ('AgentSafe', 'AgentReview', 'AgentBlock')
            ),
            policy_reason TEXT NOT NULL,
            approval_status TEXT NOT NULL CHECK (
                approval_status IN (
                    'auto',
                    'awaiting_approval',
                    'approved',
                    'denied',
                    'timeout',
                    'blocked',
                    'deferred',
                    'limit_stopped'
                )
            ),
            exit_code INTEGER,
            created_at INTEGER NOT NULL
        );

        INSERT INTO agent_audit_log_v2 (
            id, run_id, step_index, command_masked,
            policy_action, policy_reason, approval_status,
            exit_code, created_at
        )
        SELECT
            id, run_id, step_index, command_masked,
            policy_action, policy_reason, approval_status,
            exit_code, created_at
        FROM agent_audit_log;
        ",
    )
    .map_err(|e| format!("Failed to recreate v2 agent_audit_log table: {}", e))?;

    let copied_count: i64 = tx
        .query_row("SELECT COUNT(*) FROM agent_audit_log_v2", [], |row| {
            row.get(0)
        })
        .map_err(|e| format!("Failed to verify copied agent_audit_log_v2 count: {}", e))?;

    if copied_count != pre_count {
        return Err(format!(
            "Audit log v1->v2 migration row count mismatch before swap (expected {}, got {})",
            pre_count, copied_count
        ));
    }

    tx.execute_batch(
        "
        DROP TABLE agent_audit_log;
        ALTER TABLE agent_audit_log_v2 RENAME TO agent_audit_log;

        CREATE INDEX IF NOT EXISTS idx_agent_audit_log_run
            ON agent_audit_log (run_id, step_index ASC);
        CREATE INDEX IF NOT EXISTS idx_agent_audit_log_created
            ON agent_audit_log (created_at DESC);

        CREATE TRIGGER IF NOT EXISTS prevent_agent_audit_log_delete
            BEFORE DELETE ON agent_audit_log
        BEGIN
            SELECT RAISE(ABORT, 'agent_audit_log cannot be deleted (D-P2-03)');
        END;

        PRAGMA user_version = 2;
        ",
    )
    .map_err(|e| format!("Failed to swap v2 agent_audit_log table: {}", e))?;

    let post_count: i64 = tx
        .query_row("SELECT COUNT(*) FROM agent_audit_log", [], |row| row.get(0))
        .map_err(|e| format!("Failed to count post-migration agent_audit_log rows: {}", e))?;

    if post_count != pre_count {
        return Err(format!(
            "Audit log v1->v2 migration row count mismatch after swap (expected {}, got {})",
            pre_count, post_count
        ));
    }

    tx.commit()
        .map_err(|e| format!("Failed to commit v1->v2 audit migration transaction: {}", e))?;
    Ok(())
}

/// Migrates schema `user_version` 2 -> 3 by adding the dedicated `watchdog_audit_log` table
/// without touching `agent_audit_log` data (verified via pre/post row-count equality, `D-P7-05`).
fn migrate_watchdog_audit_v2_to_v3(conn: &Connection) -> Result<(), String> {
    let tx = conn
        .unchecked_transaction()
        .map_err(|e| format!("Failed to begin v2->v3 watchdog audit migration: {}", e))?;

    let pre_agent_count: i64 = tx
        .query_row("SELECT COUNT(*) FROM agent_audit_log", [], |row| row.get(0))
        .map_err(|e| format!("Failed to count pre-migration agent_audit_log rows: {}", e))?;

    tx.execute_batch(
        "
        CREATE TABLE IF NOT EXISTS watchdog_audit_log (
            id TEXT PRIMARY KEY,
            session_id TEXT NOT NULL,
            event_kind TEXT NOT NULL CHECK (
                event_kind IN (
                    'diagnosis_requested',
                    'diagnosis_completed',
                    'diagnosis_failed',
                    'duplicates_suppressed'
                )
            ),
            classification TEXT NOT NULL CHECK (
                classification IN ('record_only', 'explicit_diagnosis', 'fatal_pattern')
            ),
            trigger TEXT CHECK (
                trigger IS NULL OR trigger IN ('fatal_pattern', 'explicit_user_request')
            ),
            request_id TEXT,
            cluster_id TEXT,
            command_masked TEXT NOT NULL DEFAULT '',
            exit_code INTEGER,
            suppressed_count INTEGER NOT NULL DEFAULT 0,
            first_seen_at INTEGER,
            last_seen_at INTEGER,
            detail TEXT NOT NULL DEFAULT '',
            created_at INTEGER NOT NULL
        );

        CREATE INDEX IF NOT EXISTS idx_watchdog_audit_log_session
            ON watchdog_audit_log (session_id, created_at DESC);
        CREATE INDEX IF NOT EXISTS idx_watchdog_audit_log_created
            ON watchdog_audit_log (created_at DESC);

        CREATE TRIGGER IF NOT EXISTS prevent_watchdog_audit_log_delete
            BEFORE DELETE ON watchdog_audit_log
        BEGIN
            SELECT RAISE(ABORT, 'watchdog_audit_log cannot be deleted (D-P7-05)');
        END;

        PRAGMA user_version = 3;
        ",
    )
    .map_err(|e| format!("Failed to create v3 watchdog_audit_log table: {}", e))?;

    let post_agent_count: i64 = tx
        .query_row("SELECT COUNT(*) FROM agent_audit_log", [], |row| row.get(0))
        .map_err(|e| format!("Failed to count post-migration agent_audit_log rows: {}", e))?;

    if post_agent_count != pre_agent_count {
        return Err(format!(
            "Watchdog audit v2->v3 migration altered agent_audit_log row count (expected {}, got {})",
            pre_agent_count, post_agent_count
        ));
    }

    tx.commit()
        .map_err(|e| format!("Failed to commit v2->v3 watchdog audit migration: {}", e))?;
    Ok(())
}

/// Migrates schema `user_version` 3 -> 4 by adding the dedicated `agent_run_outcomes` table
/// without touching `agent_audit_log` or any existing table.
fn migrate_run_outcomes_v3_to_v4(conn: &Connection) -> Result<(), String> {
    let tx = conn
        .unchecked_transaction()
        .map_err(|e| format!("Failed to begin v3->v4 run outcomes migration: {}", e))?;

    let pre_agent_count: i64 = tx
        .query_row("SELECT COUNT(*) FROM agent_audit_log", [], |row| row.get(0))
        .map_err(|e| format!("Failed to count pre-migration agent_audit_log rows: {}", e))?;

    tx.execute_batch(
        "
        CREATE TABLE IF NOT EXISTS agent_run_outcomes (
            run_id TEXT PRIMARY KEY,
            session_id TEXT NOT NULL,
            terminal_state TEXT NOT NULL CHECK (
                terminal_state IN ('completed', 'failed', 'cancelled')
            ),
            terminal_reason TEXT NOT NULL,
            terminal_error TEXT,
            created_at INTEGER NOT NULL
        );

        CREATE INDEX IF NOT EXISTS idx_agent_run_outcomes_created
            ON agent_run_outcomes (created_at DESC);

        PRAGMA user_version = 4;
        ",
    )
    .map_err(|e| format!("Failed to create v4 agent_run_outcomes table: {}", e))?;

    let post_agent_count: i64 = tx
        .query_row("SELECT COUNT(*) FROM agent_audit_log", [], |row| row.get(0))
        .map_err(|e| format!("Failed to count post-migration agent_audit_log rows: {}", e))?;

    if post_agent_count != pre_agent_count {
        return Err(format!(
            "Run outcomes v3->v4 migration altered agent_audit_log row count (expected {}, got {})",
            pre_agent_count, post_agent_count
        ));
    }

    tx.commit()
        .map_err(|e| format!("Failed to commit v3->v4 run outcomes migration: {}", e))?;
    Ok(())
}

/// Masks secrets and enforces the UTF-8-safe `WATCHDOG_AUDIT_DETAIL_MAX_BYTES` cap (4 KiB).
fn sanitize_watchdog_audit_detail(raw: &str) -> String {
    let masked = secret_masker::mask_all(raw).masked_text;
    if masked.len() <= WATCHDOG_AUDIT_DETAIL_MAX_BYTES {
        return masked;
    }
    const MARKER: &str = " [truncated]";
    let limit = WATCHDOG_AUDIT_DETAIL_MAX_BYTES.saturating_sub(MARKER.len());
    let mut end = limit.min(masked.len());
    while end > 0 && !masked.is_char_boundary(end) {
        end -= 1;
    }
    let mut out = String::with_capacity(end + MARKER.len());
    out.push_str(&masked[..end]);
    out.push_str(MARKER);
    out
}

fn reconcile_interrupted_records_inner(conn: &Connection) -> Result<usize, String> {
    let now = now_millis();
    conn.execute(
        "
        UPDATE command_history
        SET status = 'unknown',
            exit_code = NULL,
            trust = 'unknown',
            inconsistent = 1,
            inconsistency_reason = COALESCE(inconsistency_reason, 'process_crashed_before_completion'),
            updated_at = ?1
        WHERE status IN ('running', 'pending')
        ",
        params![now],
    )
    .map_err(|e| format!("Failed to reconcile interrupted history records: {}", e))
}

fn open_and_initialize_file(path: &Path, existing: bool) -> Result<Connection, String> {
    let conn = Connection::open(path)
        .map_err(|e| format!("Failed to open history DB {:?}: {}", path, e))?;
    if existing && !check_integrity_inner(&conn)? {
        return Err("PRAGMA quick_check failed for existing history DB".to_string());
    }
    configure_connection(&conn)?;
    init_schema(&conn)?;
    reconcile_interrupted_records_inner(&conn)?;
    Ok(conn)
}

fn row_to_execution_record(row: &rusqlite::Row<'_>) -> rusqlite::Result<ExecutionRecord> {
    let source_str: String = row.get(4)?;
    let masked_command_raw: String = row.get(6)?;
    let origin_str: String = row.get(7)?;
    let status_str: String = row.get(8)?;
    let trust_str: String = row.get(9)?;
    let related_events_json: String = row.get(10)?;
    let truncated_int: i64 = row.get(16)?;
    let osc133_int: i64 = row.get(17)?;
    let inconsistent_int: i64 = row.get(18)?;

    let related_events: Vec<String> =
        serde_json::from_str(&related_events_json).unwrap_or_default();
    let masked_opt = if masked_command_raw.is_empty() {
        None
    } else {
        Some(masked_command_raw.clone())
    };

    Ok(ExecutionRecord {
        id: row.get(0)?,
        pane_id: row.get(1)?,
        terminal_id: row.get(2)?,
        session_id: row.get(3)?,
        source: str_to_source(&source_str)?,
        agent_run_id: row.get(5)?,
        // Never persist/return unmasked raw commands; reflect only masked command
        command: masked_opt.clone(),
        masked_command: masked_opt,
        command_origin: str_to_origin(&origin_str)?,
        status: str_to_state(&status_str)?,
        trust: str_to_trust(&trust_str)?,
        related_events,
        cwd: row.get(11)?,
        started_at: row.get(12)?,
        finished_at: row.get(13)?,
        exit_code: row.get(14)?,
        output: row.get(15)?,
        truncated: truncated_int != 0,
        osc133: osc133_int != 0,
        inconsistent: inconsistent_int != 0,
        inconsistency_reason: row.get(19)?,
    })
}

fn compress_output_head_tail(masked: &str, max_chars: usize) -> (String, bool) {
    let char_count = masked.chars().count();
    if char_count <= max_chars {
        return (masked.to_string(), false);
    }
    if max_chars < 64 {
        let head: String = masked.chars().take(max_chars).collect();
        return (head, true);
    }

    let head_len = (max_chars * 40) / 100;
    let tail_len = (max_chars * 48) / 100;
    let omitted = char_count.saturating_sub(head_len + tail_len);
    let marker = format!("\n... [TRUNCATED {} CHARS] ...\n", omitted);
    let marker_len = marker.chars().count();
    let adjusted_tail = tail_len.min(max_chars.saturating_sub(head_len + marker_len));

    let head: String = masked.chars().take(head_len).collect();
    let skip_to_tail = char_count.saturating_sub(adjusted_tail);
    let tail: String = masked.chars().skip(skip_to_tail).collect();
    (format!("{}{}{}", head, marker, tail), true)
}

fn measure_disk_or_logical_bytes(conn: &Connection, db_path: Option<&Path>) -> u64 {
    if let Some(path) = db_path {
        let main_len = fs::metadata(path).map(|m| m.len()).unwrap_or(0);
        let wal_len = fs::metadata(format!("{}-wal", path.display()))
            .map(|m| m.len())
            .unwrap_or(0);
        return main_len.saturating_add(wal_len);
    }
    let page_count: u64 = conn
        .query_row("PRAGMA page_count;", [], |r| r.get::<_, i64>(0))
        .ok()
        .and_then(|v| u64::try_from(v).ok())
        .unwrap_or(0);
    let page_size: u64 = conn
        .query_row("PRAGMA page_size;", [], |r| r.get::<_, i64>(0))
        .ok()
        .and_then(|v| u64::try_from(v).ok())
        .unwrap_or(4096);
    let freelist_count: u64 = conn
        .query_row("PRAGMA freelist_count;", [], |r| r.get::<_, i64>(0))
        .ok()
        .and_then(|v| u64::try_from(v).ok())
        .unwrap_or(0);
    page_count
        .saturating_sub(freelist_count)
        .saturating_mul(page_size)
}

fn delete_oldest_terminal_rows(conn: &Connection, count: usize) -> Result<usize, String> {
    if count == 0 {
        return Ok(0);
    }
    conn.execute(
        "
        DELETE FROM command_history
        WHERE id IN (
            SELECT id FROM command_history
            WHERE status NOT IN ('pending', 'running')
            ORDER BY COALESCE(started_at, created_at) ASC, created_at ASC, id ASC
            LIMIT ?1
        )
        ",
        params![count as i64],
    )
    .map_err(|e| format!("Failed to FIFO delete oldest history rows: {}", e))
}

fn prune_inner(
    conn: &mut Connection,
    db_path: Option<&Path>,
    policy: &HistoryRetentionPolicy,
    now_ms: i64,
    enforce_expiry: bool,
) -> Result<PruneReport, String> {
    let mut report = PruneReport::default();

    if enforce_expiry {
        let clamped_days = policy
            .retention_days
            .clamp(HISTORY_RETENTION_DAYS_MIN, HISTORY_RETENTION_DAYS_MAX);
        let cutoff_ms = now_ms.saturating_sub(i64::from(clamped_days).saturating_mul(MS_PER_DAY));
        report.expired_deleted = conn
            .execute(
                "
                DELETE FROM command_history
                WHERE COALESCE(started_at, created_at) < ?1
                  AND status NOT IN ('pending', 'running')
                ",
                params![cutoff_ms],
            )
            .map_err(|e| format!("Failed to delete expired history rows: {}", e))?;
    }

    let total_rows: usize = conn
        .query_row("SELECT COUNT(*) FROM command_history", [], |row| {
            row.get::<_, i64>(0)
        })
        .map(|v| usize::try_from(v).unwrap_or(0))
        .map_err(|e| format!("Failed to count command_history rows: {}", e))?;

    if total_rows > policy.max_records {
        let excess = total_rows - policy.max_records;
        report.fifo_deleted += delete_oldest_terminal_rows(conn, excess)?;
    }

    if report.expired_deleted > 0 || report.fifo_deleted > 0 {
        let _ = conn.execute_batch("PRAGMA incremental_vacuum;");
        if db_path.is_some() {
            let _ = conn.execute_batch("PRAGMA wal_checkpoint(TRUNCATE);");
        }
        report.vacuumed = true;
    }

    if policy.max_size_bytes > 0 {
        let mut current_bytes = measure_disk_or_logical_bytes(conn, db_path);
        if current_bytes > policy.max_size_bytes && !report.vacuumed {
            let _ = conn.execute_batch("PRAGMA incremental_vacuum;");
            if db_path.is_some() {
                let _ = conn.execute_batch("PRAGMA wal_checkpoint(TRUNCATE);");
            }
            report.vacuumed = true;
            current_bytes = measure_disk_or_logical_bytes(conn, db_path);
        }

        let mut size_iterations = 0usize;
        while current_bytes > policy.max_size_bytes && size_iterations < 64 {
            size_iterations += 1;
            let deletable: usize = conn
                .query_row(
                    "SELECT COUNT(*) FROM command_history WHERE status NOT IN ('pending', 'running')",
                    [],
                    |row| row.get::<_, i64>(0),
                )
                .map(|v| usize::try_from(v).unwrap_or(0))
                .unwrap_or(0);
            if deletable <= 1 {
                if db_path.is_some() {
                    let _ = conn.execute_batch("VACUUM; PRAGMA wal_checkpoint(TRUNCATE);");
                    report.vacuumed = true;
                }
                break;
            }
            let max_evictable = deletable - 1;
            let batch = (deletable / 4).max(1).min(max_evictable);
            let removed = delete_oldest_terminal_rows(conn, batch)?;
            if removed == 0 {
                break;
            }
            report.fifo_deleted += removed;
            let _ = conn.execute_batch("PRAGMA incremental_vacuum;");
            if db_path.is_some() {
                let _ = conn.execute_batch("PRAGMA wal_checkpoint(TRUNCATE);");
            }
            report.vacuumed = true;
            current_bytes = measure_disk_or_logical_bytes(conn, db_path);
        }

        if current_bytes > policy.max_size_bytes && db_path.is_some() && report.fifo_deleted > 0 {
            let _ = conn.execute_batch("VACUUM; PRAGMA wal_checkpoint(TRUNCATE);");
            report.vacuumed = true;
        }
    }

    Ok(report)
}

/// Persistent SQLite WAL-backed store for command history and agent audit logs (`D-P0-07`).
pub struct HistoryStore {
    conn: Mutex<Connection>,
    db_path: Option<PathBuf>,
    recovered_from_corruption: bool,
    retention_policy: Mutex<HistoryRetentionPolicy>,
    writes_since_prune: AtomicUsize,
}

impl HistoryStore {
    /// Opens the default `$XDG_DATA_HOME/waddle/history.db` store, falling back to an
    /// in-memory DB if filesystem setup fails so startup cannot crash.
    pub fn open_default() -> Self {
        match default_history_db_path().and_then(Self::open_at) {
            Ok(store) => store,
            Err(err) => {
                eprintln!(
                    "[HistoryStore] Failed to open persistent SQLite history store ({}); falling back to in-memory store",
                    err
                );
                Self::open_in_memory()
                    .expect("in-memory SQLite history store initialization must succeed")
            }
        }
    }

    /// Opens or initializes the SQLite WAL history database at `path` with `0700`/`0600` permissions
    /// and automatic corruption quarantine/recovery.
    pub fn open_at(path: PathBuf) -> Result<Self, String> {
        if let Some(parent) = path.parent() {
            ensure_dir_0700(parent)?;
        }

        let existing = path.exists();
        let (conn, recovered_from_corruption) = match open_and_initialize_file(&path, existing) {
            Ok(conn) => (conn, false),
            Err(first_err) if existing => {
                eprintln!(
                    "[HistoryStore] Corrupt history DB detected at {:?} ({}); quarantining and rebuilding",
                    path, first_err
                );
                quarantine_corrupt_db(&path);
                let rebuilt = open_and_initialize_file(&path, false)?;
                (rebuilt, true)
            }
            Err(err) => return Err(err),
        };

        ensure_db_files_0600(&path);

        Ok(Self {
            conn: Mutex::new(conn),
            db_path: Some(path),
            recovered_from_corruption,
            retention_policy: Mutex::new(HistoryRetentionPolicy::default()),
            writes_since_prune: AtomicUsize::new(0),
        })
    }

    /// Opens an isolated in-memory SQLite store (for unit tests and emergency fallback).
    pub fn open_in_memory() -> Result<Self, String> {
        let conn = Connection::open_in_memory()
            .map_err(|e| format!("Failed to open in-memory history DB: {}", e))?;
        configure_connection(&conn)?;
        init_schema(&conn)?;
        Ok(Self {
            conn: Mutex::new(conn),
            db_path: None,
            recovered_from_corruption: false,
            retention_policy: Mutex::new(HistoryRetentionPolicy::default()),
            writes_since_prune: AtomicUsize::new(0),
        })
    }

    pub fn set_retention_policy(&self, policy: HistoryRetentionPolicy) {
        let clamped = HistoryRetentionPolicy {
            retention_days: policy
                .retention_days
                .clamp(HISTORY_RETENTION_DAYS_MIN, HISTORY_RETENTION_DAYS_MAX),
            max_size_bytes: policy.max_size_bytes.max(64 * 1024),
            max_records: policy.max_records.max(1),
        };
        *self.retention_policy.lock() = clamped;
    }

    pub fn retention_policy(&self) -> HistoryRetentionPolicy {
        *self.retention_policy.lock()
    }

    pub fn journal_mode(&self) -> Result<String, String> {
        let conn = self.conn.lock();
        conn.query_row("PRAGMA journal_mode;", [], |row| row.get::<_, String>(0))
            .map_err(|e| format!("Failed to query SQLite journal_mode: {}", e))
    }

    pub fn check_integrity(&self) -> Result<bool, String> {
        let conn = self.conn.lock();
        check_integrity_inner(&conn)
    }

    /// Inserts or atomically updates an `ExecutionRecord`, enforcing non-fabrication of exit codes
    /// and preventing stale non-terminal updates from overwriting finalized terminal records.
    pub fn upsert_record(&self, record: &ExecutionRecord) -> Result<(), String> {
        let mut conn = self.conn.lock();
        let tx = conn
            .transaction()
            .map_err(|e| format!("Failed to start history upsert transaction: {}", e))?;

        let existing_status: Option<String> = tx
            .query_row(
                "SELECT status FROM command_history WHERE id = ?1",
                params![record.id],
                |row| row.get(0),
            )
            .optional()
            .map_err(|e| format!("Failed to inspect existing history record: {}", e))?;

        if let Some(ref existing_str) = existing_status {
            if let Ok(existing_state) = str_to_state(existing_str) {
                if existing_state.is_terminal() && !record.status.is_terminal() {
                    return Ok(());
                }
            }
        }

        let raw_cmd_candidate = record
            .masked_command
            .as_deref()
            .filter(|s| !s.is_empty())
            .or_else(|| record.command.as_deref().filter(|s| !s.is_empty()))
            .unwrap_or("");
        let sanitized_cmd = secret_masker::sanitize_command_for_history(raw_cmd_candidate);
        let sanitized_output = secret_masker::sanitize_output_for_history(&record.output);
        let output_truncated = record.truncated || sanitized_output.truncated;
        let redaction_count = sanitized_cmd
            .redaction_count
            .saturating_add(sanitized_output.redaction_count) as i64;

        let (normalized_status, normalized_trust, normalized_exit_code) = if record.inconsistent {
            let st = if record.status == CommandState::Interrupted {
                CommandState::Interrupted
            } else {
                CommandState::Unknown
            };
            (st, TrustLevel::Unknown, None)
        } else {
            (record.status, record.trust, record.exit_code)
        };

        let duration_ms = match (record.started_at, record.finished_at) {
            (Some(s), Some(f)) if f >= s => Some(f - s),
            _ => None,
        };

        let related_events_json = serde_json::to_string(&record.related_events)
            .map_err(|e| format!("Failed to serialize related_events: {}", e))?;
        let now = now_millis();

        const INFERRED_DEDUP_LOOKBACK_MS: i64 = 15_000;
        const INFERRED_DEDUP_LOOKAHEAD_MS: i64 = 5_000;
        if !sanitized_cmd.text.is_empty() {
            let ref_ts = record.started_at.unwrap_or(now);
            let min_ts = ref_ts.saturating_sub(INFERRED_DEDUP_LOOKBACK_MS);
            let max_ts = ref_ts.saturating_add(INFERRED_DEDUP_LOOKAHEAD_MS);

            let is_osc_authoritative = record.osc133
                || (normalized_trust == TrustLevel::Confirmed
                    && record.command_origin != CommandOrigin::InputTracking);
            let is_inferred_fallback = !record.osc133
                && record.command_origin == CommandOrigin::InputTracking
                && normalized_trust == TrustLevel::Inferred;

            if is_osc_authoritative {
                // Supersede matching earlier inferred fallback record in the same pane/session
                let _ = tx.execute(
                    "
                    DELETE FROM command_history
                    WHERE id != ?1
                      AND session_id = ?2
                      AND pane_id = ?3
                      AND command_masked = ?4
                      AND command_origin = 'input_tracking'
                      AND trust = 'inferred'
                      AND osc133 = 0
                      AND COALESCE(started_at, created_at) BETWEEN ?5 AND ?6
                    ",
                    params![
                        record.id,
                        record.session_id,
                        record.pane_id,
                        sanitized_cmd.text,
                        min_ts,
                        max_ts,
                    ],
                );
            } else if is_inferred_fallback {
                // Skip inserting inferred fallback if an authoritative OSC record already exists
                let has_confirmed: Option<i64> = tx
                    .query_row(
                        "
                        SELECT 1 FROM command_history
                        WHERE id != ?1
                          AND session_id = ?2
                          AND pane_id = ?3
                          AND command_masked = ?4
                          AND (osc133 = 1 OR (trust = 'confirmed' AND command_origin != 'input_tracking'))
                          AND COALESCE(started_at, created_at) BETWEEN ?5 AND ?6
                        LIMIT 1
                        ",
                        params![
                            record.id,
                            record.session_id,
                            record.pane_id,
                            sanitized_cmd.text,
                            min_ts,
                            max_ts,
                        ],
                        |row| row.get(0),
                    )
                    .optional()
                    .unwrap_or(None);
                if has_confirmed.is_some() {
                    tx.commit().map_err(|e| {
                        format!("Failed to commit history dedup transaction: {}", e)
                    })?;
                    return Ok(());
                }
            }
        }

        tx.execute(
            "
            INSERT INTO command_history (
                id, pane_id, terminal_id, session_id, source, agent_run_id,
                command_masked, command_origin, status, trust, related_events_json,
                cwd, started_at, finished_at, duration_ms, exit_code,
                output_masked, output_truncated, osc133, inconsistent, inconsistency_reason,
                redaction_count, created_at, updated_at
            ) VALUES (
                ?1, ?2, ?3, ?4, ?5, ?6,
                ?7, ?8, ?9, ?10, ?11,
                ?12, ?13, ?14, ?15, ?16,
                ?17, ?18, ?19, ?20, ?21,
                ?22, ?23, ?23
            )
            ON CONFLICT(id) DO UPDATE SET
                pane_id = excluded.pane_id,
                terminal_id = excluded.terminal_id,
                session_id = excluded.session_id,
                source = excluded.source,
                agent_run_id = excluded.agent_run_id,
                command_masked = excluded.command_masked,
                command_origin = excluded.command_origin,
                status = excluded.status,
                trust = excluded.trust,
                related_events_json = excluded.related_events_json,
                cwd = excluded.cwd,
                started_at = COALESCE(excluded.started_at, command_history.started_at),
                finished_at = excluded.finished_at,
                duration_ms = excluded.duration_ms,
                exit_code = excluded.exit_code,
                output_masked = excluded.output_masked,
                output_truncated = excluded.output_truncated,
                osc133 = excluded.osc133,
                inconsistent = excluded.inconsistent,
                inconsistency_reason = excluded.inconsistency_reason,
                redaction_count = excluded.redaction_count,
                updated_at = excluded.updated_at
            ",
            params![
                record.id,
                record.pane_id,
                record.terminal_id,
                record.session_id,
                source_to_str(record.source),
                record.agent_run_id,
                sanitized_cmd.text,
                origin_to_str(record.command_origin),
                state_to_str(normalized_status),
                trust_to_str(normalized_trust),
                related_events_json,
                record.cwd,
                record.started_at,
                record.finished_at,
                duration_ms,
                normalized_exit_code,
                sanitized_output.text,
                i64::from(output_truncated),
                i64::from(record.osc133),
                i64::from(record.inconsistent),
                record.inconsistency_reason,
                redaction_count,
                now,
            ],
        )
        .map_err(|_| "Failed to upsert command history record".to_string())?;

        tx.commit()
            .map_err(|e| format!("Failed to commit history upsert transaction: {}", e))?;

        let write_n = self.writes_since_prune.fetch_add(1, Ordering::Relaxed) + 1;
        let policy = *self.retention_policy.lock();
        let needs_expiry = write_n.is_multiple_of(PERIODIC_PRUNE_WRITE_CADENCE);
        let total_rows: usize = conn
            .query_row("SELECT COUNT(*) FROM command_history", [], |r| {
                r.get::<_, i64>(0)
            })
            .map(|v| usize::try_from(v).unwrap_or(0))
            .unwrap_or(0);
        let needs_size = policy.max_size_bytes > 0
            && measure_disk_or_logical_bytes(&conn, self.db_path.as_deref())
                > policy.max_size_bytes;

        if needs_expiry || total_rows > policy.max_records || needs_size {
            let _ = prune_inner(
                &mut conn,
                self.db_path.as_deref(),
                &policy,
                now_millis(),
                needs_expiry,
            );
        }

        drop(conn);
        if let Some(ref path) = self.db_path {
            ensure_db_files_0600(path);
        }
        Ok(())
    }

    pub fn get_record(&self, id: &str) -> Result<Option<ExecutionRecord>, String> {
        let conn = self.conn.lock();
        conn.query_row(
            "
            SELECT
                id, pane_id, terminal_id, session_id, source, agent_run_id,
                command_masked, command_origin, status, trust, related_events_json,
                cwd, started_at, finished_at, exit_code, output_masked,
                output_truncated, osc133, inconsistent, inconsistency_reason
            FROM command_history
            WHERE id = ?1
            ",
            params![id],
            row_to_execution_record,
        )
        .optional()
        .map_err(|e| format!("Failed to read history record {}: {}", id, e))
    }

    pub fn query_records(&self, query: &HistoryQuery) -> Result<HistoryQueryResult, String> {
        let mut conditions: Vec<String> = Vec::new();
        let mut filter_values: Vec<Value> = Vec::new();

        if let Some(ref session_id) = query.session_id {
            filter_values.push(Value::Text(session_id.clone()));
            conditions.push(format!("session_id = ?{}", filter_values.len()));
        }
        if let Some(ref pane_id) = query.pane_id {
            filter_values.push(Value::Text(pane_id.clone()));
            conditions.push(format!("pane_id = ?{}", filter_values.len()));
        }
        if let Some(source) = query.source {
            filter_values.push(Value::Text(source_to_str(source).to_string()));
            conditions.push(format!("source = ?{}", filter_values.len()));
        }
        if let Some(status) = query.status {
            filter_values.push(Value::Text(state_to_str(status).to_string()));
            conditions.push(format!("status = ?{}", filter_values.len()));
        }
        if let Some(ref search) = query.search {
            let trimmed = search.trim();
            if !trimmed.is_empty() {
                let pattern = format!("%{}%", escape_like_pattern(trimmed));
                filter_values.push(Value::Text(pattern));
                let idx = filter_values.len();
                conditions.push(format!(
                    "(LOWER(command_masked) LIKE LOWER(?{0}) ESCAPE '\\' OR LOWER(cwd) LIKE LOWER(?{0}) ESCAPE '\\')",
                    idx
                ));
            }
        }

        let where_clause = if conditions.is_empty() {
            String::new()
        } else {
            format!("WHERE {}", conditions.join(" AND "))
        };

        let limit = query
            .limit
            .unwrap_or(DEFAULT_QUERY_LIMIT)
            .min(MAX_QUERY_LIMIT);
        let offset = query.offset.unwrap_or(0);

        let conn = self.conn.lock();

        let count_sql = format!("SELECT COUNT(*) FROM command_history {}", where_clause);
        let total_count_i64: i64 = conn
            .query_row(&count_sql, params_from_iter(filter_values.iter()), |row| {
                row.get(0)
            })
            .map_err(|e| format!("Failed to count history records: {}", e))?;
        let total_count = usize::try_from(total_count_i64).unwrap_or(0);

        let mut select_values = filter_values;
        select_values.push(Value::Integer(limit as i64));
        let limit_idx = select_values.len();
        select_values.push(Value::Integer(offset as i64));
        let offset_idx = select_values.len();

        let select_sql = format!(
            "
            SELECT
                id, pane_id, terminal_id, session_id, source, agent_run_id,
                command_masked, command_origin, status, trust, related_events_json,
                cwd, started_at, finished_at, exit_code, output_masked,
                output_truncated, osc133, inconsistent, inconsistency_reason
            FROM command_history
            {}
            ORDER BY COALESCE(started_at, created_at) DESC, created_at DESC, id DESC
            LIMIT ?{} OFFSET ?{}
            ",
            where_clause, limit_idx, offset_idx
        );

        let mut stmt = conn
            .prepare(&select_sql)
            .map_err(|e| format!("Failed to prepare history query: {}", e))?;
        let rows = stmt
            .query_map(
                params_from_iter(select_values.iter()),
                row_to_execution_record,
            )
            .map_err(|e| format!("Failed to execute history query: {}", e))?;

        let mut records = Vec::new();
        for row in rows {
            records.push(row.map_err(|e| format!("Failed to decode history record: {}", e))?);
        }

        let has_more = offset.saturating_add(records.len()) < total_count;
        Ok(HistoryQueryResult {
            records,
            total_count,
            has_more,
        })
    }

    pub fn delete_record(&self, id: &str) -> Result<bool, String> {
        let conn = self.conn.lock();
        let affected = conn
            .execute("DELETE FROM command_history WHERE id = ?1", params![id])
            .map_err(|e| format!("Failed to delete history record {}: {}", id, e))?;
        Ok(affected > 0)
    }

    pub fn delete_session_records(&self, session_id: &str) -> Result<usize, String> {
        let conn = self.conn.lock();
        conn.execute(
            "DELETE FROM command_history WHERE session_id = ?1",
            params![session_id],
        )
        .map_err(|e| format!("Failed to delete session history {}: {}", session_id, e))
    }

    /// Clears `command_history` while preserving `agent_audit_log`, and runs `VACUUM` for
    /// file-backed DBs to minimize residual deleted data on disk (`D-P0-07`).
    pub fn clear_all_records(&self) -> Result<usize, String> {
        let deleted = {
            let conn = self.conn.lock();
            let count = conn
                .execute("DELETE FROM command_history", [])
                .map_err(|e| format!("Failed to clear command_history: {}", e))?;
            if self.db_path.is_some() {
                conn.execute_batch("VACUUM;")
                    .map_err(|e| format!("Failed to VACUUM history DB after clear: {}", e))?;
            }
            count
        };
        if let Some(ref path) = self.db_path {
            ensure_db_files_0600(path);
        }
        Ok(deleted)
    }

    /// Returns current SQLite `PRAGMA user_version`.
    pub fn user_version(&self) -> Result<i64, String> {
        let conn = self.conn.lock();
        conn.query_row("PRAGMA user_version;", [], |row| row.get(0))
            .map_err(|e| format!("Failed to query SQLite user_version: {}", e))
    }

    /// Persists the terminal outcome of an Agent Run once (`ON CONFLICT(run_id) DO NOTHING`).
    ///
    /// Returns `Ok(true)` if inserted, `Ok(false)` if an outcome already existed for `run_id`
    /// (preserving the first recorded terminal reason). Masks secrets in `terminal_reason` and
    /// `terminal_error` and caps both to `WATCHDOG_AUDIT_DETAIL_MAX_BYTES`.
    pub fn record_agent_run_outcome(&self, entry: &AgentRunOutcomeRecord) -> Result<bool, String> {
        let masked_reason = sanitize_watchdog_audit_detail(&entry.terminal_reason);
        let masked_error = entry
            .terminal_error
            .as_deref()
            .map(sanitize_watchdog_audit_detail);
        let conn = self.conn.lock();
        let changed = conn
            .execute(
                "
                INSERT INTO agent_run_outcomes (
                    run_id, session_id, terminal_state, terminal_reason, terminal_error, created_at
                ) VALUES (?1, ?2, ?3, ?4, ?5, ?6)
                ON CONFLICT(run_id) DO NOTHING
                ",
                params![
                    entry.run_id,
                    entry.session_id,
                    entry.terminal_state,
                    masked_reason,
                    masked_error,
                    entry.created_at,
                ],
            )
            .map_err(|e| format!("Failed to insert agent_run_outcomes row: {}", e))?;
        if let Some(ref path) = self.db_path {
            ensure_db_files_0600(path);
        }
        Ok(changed > 0)
    }

    /// Retrieves the persisted terminal outcome for `run_id`, if present.
    pub fn get_agent_run_outcome(
        &self,
        run_id: &str,
    ) -> Result<Option<AgentRunOutcomeRecord>, String> {
        let conn = self.conn.lock();
        conn.query_row(
            "
            SELECT run_id, session_id, terminal_state, terminal_reason, terminal_error, created_at
            FROM agent_run_outcomes
            WHERE run_id = ?1
            ",
            params![run_id],
            |row| {
                Ok(AgentRunOutcomeRecord {
                    run_id: row.get(0)?,
                    session_id: row.get(1)?,
                    terminal_state: row.get(2)?,
                    terminal_reason: row.get(3)?,
                    terminal_error: row.get(4)?,
                    created_at: row.get(5)?,
                })
            },
        )
        .optional()
        .map_err(|e| format!("Failed to query agent_run_outcomes row: {}", e))
    }

    /// Inserts an agent policy/approval/execution audit row (`D-P0-07`).
    /// Kept `pub(crate)` so untrusted UI callers cannot fabricate audit rows via IPC.
    pub(crate) fn insert_audit_entry(&self, entry: &AgentAuditEntry) -> Result<(), String> {
        self.insert_audit_entries_atomic(std::slice::from_ref(entry))
    }

    /// Atomically inserts a batch of agent audit log rows inside one SQLite transaction,
    /// enforcing Rust `SecretMasker` on both `command_masked` and `policy_reason` (`D-P0-07`).
    pub(crate) fn insert_audit_entries_atomic(
        &self,
        entries: &[AgentAuditEntry],
    ) -> Result<(), String> {
        if entries.is_empty() {
            return Ok(());
        }
        let conn = self.conn.lock();
        let tx = conn
            .unchecked_transaction()
            .map_err(|e| format!("Failed to begin agent_audit_log transaction: {}", e))?;
        {
            let mut stmt = tx
                .prepare(
                    "
                    INSERT INTO agent_audit_log (
                        id, run_id, step_index, command_masked,
                        policy_action, policy_reason, approval_status,
                        exit_code, created_at
                    ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)
                    ",
                )
                .map_err(|e| format!("Failed to prepare agent_audit_log insert: {}", e))?;

            for entry in entries {
                let sanitized_cmd =
                    secret_masker::sanitize_command_for_history(&entry.command_masked);
                let masked_reason = secret_masker::mask_all(&entry.policy_reason).masked_text;
                stmt.execute(params![
                    entry.id,
                    entry.run_id,
                    entry.step_index,
                    sanitized_cmd.text,
                    entry.policy_action,
                    masked_reason,
                    entry.approval_status,
                    entry.exit_code,
                    entry.created_at,
                ])
                .map_err(|_| "Failed to insert agent audit log entry".to_string())?;
            }
        }
        tx.commit()
            .map_err(|e| format!("Failed to commit agent_audit_log transaction: {}", e))?;
        Ok(())
    }

    #[cfg(test)]
    pub(crate) fn debug_set_fail_audit_inserts(&self, fail: bool) {
        let conn = self.conn.lock();
        if fail {
            conn.execute_batch(
                "
                CREATE TRIGGER IF NOT EXISTS test_abort_audit_insert
                    BEFORE INSERT ON agent_audit_log
                BEGIN
                    SELECT RAISE(ABORT, 'injected audit write failure');
                END;
                ",
            )
            .unwrap();
        } else {
            conn.execute_batch("DROP TRIGGER IF EXISTS test_abort_audit_insert;")
                .unwrap();
        }
    }

    /// Inserts an append-only Watchdog audit row into `watchdog_audit_log` (`D-P7-05`).
    ///
    /// Enforces `secret_masker` on `command_masked` (16 KiB cap) and `detail`
    /// (`WATCHDOG_AUDIT_DETAIL_MAX_BYTES` = 4 KiB cap). Kept `pub(crate)` so untrusted UI
    /// callers cannot fabricate audit rows via IPC.
    pub(crate) fn insert_watchdog_audit_entry(
        &self,
        entry: &WatchdogAuditEntry,
    ) -> Result<(), String> {
        let sanitized_cmd = secret_masker::sanitize_command_for_history(&entry.command_masked);
        let sanitized_detail = sanitize_watchdog_audit_detail(&entry.detail);
        let suppressed_i64 = i64::try_from(entry.suppressed_count).unwrap_or(i64::MAX);

        let conn = self.conn.lock();
        conn.execute(
            "
            INSERT INTO watchdog_audit_log (
                id, session_id, event_kind, classification, trigger,
                request_id, cluster_id, command_masked, exit_code,
                suppressed_count, first_seen_at, last_seen_at, detail, created_at
            ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14)
            ",
            params![
                entry.id,
                entry.session_id,
                entry.event_kind,
                entry.classification,
                entry.trigger,
                entry.request_id,
                entry.cluster_id,
                sanitized_cmd.text,
                entry.exit_code,
                suppressed_i64,
                entry.first_seen_at,
                entry.last_seen_at,
                sanitized_detail,
                entry.created_at,
            ],
        )
        .map_err(|e| format!("Failed to insert watchdog_audit_log entry: {}", e))?;
        Ok(())
    }

    /// Queries rows from `watchdog_audit_log` ordered chronologically by `(created_at ASC, id ASC)`
    /// (for a specific session) or `(created_at DESC, id DESC)` (across all sessions).
    pub fn query_watchdog_audit_entries(
        &self,
        session_id: Option<&str>,
        limit: Option<usize>,
    ) -> Result<Vec<WatchdogAuditEntry>, String> {
        let effective_limit = limit.unwrap_or(DEFAULT_AUDIT_LIMIT).min(MAX_QUERY_LIMIT);
        let conn = self.conn.lock();

        let (sql, query_params): (&str, Vec<Value>) = match session_id {
            Some(sid) => (
                "
                SELECT
                    id, session_id, event_kind, classification, trigger,
                    request_id, cluster_id, command_masked, exit_code,
                    suppressed_count, first_seen_at, last_seen_at, detail, created_at
                FROM watchdog_audit_log
                WHERE session_id = ?1
                ORDER BY created_at ASC, id ASC
                LIMIT ?2
                ",
                vec![
                    Value::Text(sid.to_string()),
                    Value::Integer(effective_limit as i64),
                ],
            ),
            None => (
                "
                SELECT
                    id, session_id, event_kind, classification, trigger,
                    request_id, cluster_id, command_masked, exit_code,
                    suppressed_count, first_seen_at, last_seen_at, detail, created_at
                FROM watchdog_audit_log
                ORDER BY created_at DESC, id DESC
                LIMIT ?1
                ",
                vec![Value::Integer(effective_limit as i64)],
            ),
        };

        let mut stmt = conn
            .prepare(sql)
            .map_err(|e| format!("Failed to prepare watchdog_audit_log query: {}", e))?;
        let rows = stmt
            .query_map(rusqlite::params_from_iter(query_params), |row| {
                let suppressed_raw: i64 = row.get(9)?;
                Ok(WatchdogAuditEntry {
                    id: row.get(0)?,
                    session_id: row.get(1)?,
                    event_kind: row.get(2)?,
                    classification: row.get(3)?,
                    trigger: row.get(4)?,
                    request_id: row.get(5)?,
                    cluster_id: row.get(6)?,
                    command_masked: row.get(7)?,
                    exit_code: row.get(8)?,
                    suppressed_count: u64::try_from(suppressed_raw).unwrap_or(0),
                    first_seen_at: row.get(10)?,
                    last_seen_at: row.get(11)?,
                    detail: row.get(12)?,
                    created_at: row.get(13)?,
                })
            })
            .map_err(|e| format!("Failed to query watchdog_audit_log: {}", e))?;

        let mut out = Vec::new();
        for row in rows {
            out.push(row.map_err(|e| format!("Failed to decode watchdog_audit_log row: {}", e))?);
        }
        Ok(out)
    }

    #[cfg(test)]
    pub(crate) fn debug_set_fail_record_upserts(&self, fail: bool) {
        let conn = self.conn.lock();
        if fail {
            conn.execute_batch(
                "
                CREATE TRIGGER IF NOT EXISTS test_abort_command_history_insert
                    BEFORE INSERT ON command_history
                BEGIN
                    SELECT RAISE(ABORT, 'injected command_history write failure');
                END;
                ",
            )
            .unwrap();
        } else {
            conn.execute_batch("DROP TRIGGER IF EXISTS test_abort_command_history_insert;")
                .unwrap();
        }
    }

    #[cfg(test)]
    pub(crate) fn debug_set_fail_watchdog_audit_inserts(&self, fail: bool) {
        let conn = self.conn.lock();
        if fail {
            conn.execute_batch(
                "
                CREATE TRIGGER IF NOT EXISTS test_abort_watchdog_audit_insert
                    BEFORE INSERT ON watchdog_audit_log
                BEGIN
                    SELECT RAISE(ABORT, 'injected watchdog audit write failure');
                END;
                ",
            )
            .unwrap();
        } else {
            conn.execute_batch("DROP TRIGGER IF EXISTS test_abort_watchdog_audit_insert;")
                .unwrap();
        }
    }

    pub fn get_redaction_count(&self, id: &str) -> Result<Option<usize>, String> {
        let conn = self.conn.lock();
        let count_opt: Option<i64> = conn
            .query_row(
                "SELECT redaction_count FROM command_history WHERE id = ?1",
                params![id],
                |row| row.get(0),
            )
            .optional()
            .map_err(|e| format!("Failed to read redaction_count for {}: {}", id, e))?;
        Ok(count_opt.map(|v| usize::try_from(v).unwrap_or(0)))
    }

    pub fn query_audit_entries(
        &self,
        run_id: Option<&str>,
        limit: Option<usize>,
    ) -> Result<Vec<AgentAuditEntry>, String> {
        let effective_limit = limit.unwrap_or(DEFAULT_AUDIT_LIMIT).min(MAX_QUERY_LIMIT);
        let conn = self.conn.lock();

        let (sql, query_params): (&str, Vec<Value>) = match run_id {
            Some(rid) => (
                "
                SELECT
                    id, run_id, step_index, command_masked,
                    policy_action, policy_reason, approval_status,
                    exit_code, created_at
                FROM agent_audit_log
                WHERE run_id = ?1
                ORDER BY step_index ASC, created_at ASC
                LIMIT ?2
                ",
                vec![
                    Value::Text(rid.to_string()),
                    Value::Integer(effective_limit as i64),
                ],
            ),
            None => (
                "
                SELECT
                    id, run_id, step_index, command_masked,
                    policy_action, policy_reason, approval_status,
                    exit_code, created_at
                FROM agent_audit_log
                ORDER BY created_at DESC, id DESC
                LIMIT ?1
                ",
                vec![Value::Integer(effective_limit as i64)],
            ),
        };

        let mut stmt = conn
            .prepare(sql)
            .map_err(|e| format!("Failed to prepare agent_audit_log query: {}", e))?;
        let rows = stmt
            .query_map(params_from_iter(query_params.iter()), |row| {
                let step_index_i64: i64 = row.get(2)?;
                Ok(AgentAuditEntry {
                    id: row.get(0)?,
                    run_id: row.get(1)?,
                    step_index: u32::try_from(step_index_i64).unwrap_or(0),
                    command_masked: row.get(3)?,
                    policy_action: row.get(4)?,
                    policy_reason: row.get(5)?,
                    approval_status: row.get(6)?,
                    exit_code: row.get(7)?,
                    created_at: row.get(8)?,
                })
            })
            .map_err(|e| format!("Failed to query agent_audit_log: {}", e))?;

        let mut entries = Vec::new();
        for row in rows {
            entries.push(row.map_err(|e| format!("Failed to decode audit entry: {}", e))?);
        }
        Ok(entries)
    }

    pub fn get_stats(&self) -> Result<HistoryStats, String> {
        let conn = self.conn.lock();
        let total_i64: i64 = conn
            .query_row("SELECT COUNT(*) FROM command_history", [], |row| row.get(0))
            .map_err(|e| format!("Failed to count command_history: {}", e))?;
        let audit_i64: i64 = conn
            .query_row("SELECT COUNT(*) FROM agent_audit_log", [], |row| row.get(0))
            .map_err(|e| format!("Failed to count agent_audit_log: {}", e))?;
        drop(conn);

        let db_size_bytes = match self.db_path {
            Some(ref path) => {
                let main_len = fs::metadata(path).map(|m| m.len()).unwrap_or(0);
                let wal_len = fs::metadata(format!("{}-wal", path.display()))
                    .map(|m| m.len())
                    .unwrap_or(0);
                main_len.saturating_add(wal_len)
            }
            None => 0,
        };

        Ok(HistoryStats {
            total_records: usize::try_from(total_i64).unwrap_or(0),
            audit_records: usize::try_from(audit_i64).unwrap_or(0),
            db_size_bytes,
            recovered_from_corruption: self.recovered_from_corruption,
        })
    }

    pub fn prune_expired_and_oversized(&self) -> Result<PruneReport, String> {
        self.prune_with_now(now_millis())
    }

    pub fn prune_with_now(&self, now_ms: i64) -> Result<PruneReport, String> {
        let policy = *self.retention_policy.lock();
        let report = {
            let mut conn = self.conn.lock();
            prune_inner(&mut conn, self.db_path.as_deref(), &policy, now_ms, true)?
        };
        if let Some(ref path) = self.db_path {
            ensure_db_files_0600(path);
        }
        Ok(report)
    }

    pub fn delete_records_before(&self, before_ms: i64) -> Result<usize, String> {
        let deleted = {
            let conn = self.conn.lock();
            let count = conn
                .execute(
                    "DELETE FROM command_history WHERE COALESCE(started_at, created_at) < ?1",
                    params![before_ms],
                )
                .map_err(|e| {
                    format!(
                        "Failed to delete history records before {}: {}",
                        before_ms, e
                    )
                })?;
            if count > 0 {
                let _ = conn.execute_batch("PRAGMA incremental_vacuum;");
                if self.db_path.is_some() {
                    let _ = conn.execute_batch("PRAGMA wal_checkpoint(TRUNCATE);");
                }
            }
            count
        };
        if let Some(ref path) = self.db_path {
            ensure_db_files_0600(path);
        }
        Ok(deleted)
    }

    pub fn is_legacy_migrated(&self) -> Result<bool, String> {
        let conn = self.conn.lock();
        let val: Option<String> = conn
            .query_row(
                "SELECT value FROM history_meta WHERE key = 'legacy_local_storage_migrated_at'",
                [],
                |row| row.get(0),
            )
            .optional()
            .map_err(|e| format!("Failed to query history_meta: {}", e))?;
        Ok(val.is_some())
    }

    /// Migrates legacy `localStorage` session history records (`waddle_session_history_records`)
    /// into SQLite after re-applying Rust `SecretMasker`, tagging `provenance='manual'` (`InputTracking`)
    /// and `trust='inferred'`. Never fabricates missing exit codes and deduplicates deterministically.
    pub fn migrate_legacy_records(
        &self,
        entries: Vec<LegacySessionHistoryEntry>,
    ) -> Result<usize, String> {
        let now = now_millis();
        let mut migrated = 0usize;

        let policy = *self.retention_policy.lock();
        {
            let mut conn = self.conn.lock();
            let tx = conn
                .transaction()
                .map_err(|e| format!("Failed to start legacy migration transaction: {}", e))?;

            for entry in entries {
                let cmd_trimmed = entry.command.trim();
                let id_trimmed = entry.id.trim();
                if cmd_trimmed.is_empty() || id_trimmed.is_empty() {
                    continue;
                }

                let row_id = format!("legacy:{}", id_trimmed);
                let sanitized_cmd = secret_masker::sanitize_command_for_history(cmd_trimmed);
                let raw_out = entry.output_snippet.as_deref().unwrap_or("");
                let sanitized_out = secret_masker::sanitize_output_for_history(raw_out);
                let redaction_count = sanitized_cmd
                    .redaction_count
                    .saturating_add(sanitized_out.redaction_count)
                    as i64;

                let status = match entry.exit_code {
                    Some(code) => CommandState::from_exit_code(Some(code), false),
                    None => CommandState::Unknown,
                };
                let duration_i64 = entry.duration_ms.and_then(|d| i64::try_from(d).ok());
                let finished_at = duration_i64.map(|d| entry.timestamp.saturating_add(d));
                let session_id = entry
                    .pane_id
                    .as_deref()
                    .filter(|s| !s.trim().is_empty())
                    .map(|p| format!("legacy-pane-{}", p.trim()))
                    .unwrap_or_else(|| "legacy-session".to_string());
                let pane_id = entry
                    .pane_id
                    .as_deref()
                    .filter(|s| !s.trim().is_empty())
                    .unwrap_or("legacy-pane")
                    .to_string();

                let inserted = tx
                    .execute(
                        "
                        INSERT OR IGNORE INTO command_history (
                            id, pane_id, terminal_id, session_id, source, agent_run_id,
                            command_masked, command_origin, status, trust, related_events_json,
                            cwd, started_at, finished_at, duration_ms, exit_code,
                            output_masked, output_truncated, osc133, inconsistent, inconsistency_reason,
                            redaction_count, created_at, updated_at
                        ) VALUES (
                            ?1, ?2, ?2, ?3, 'user', NULL,
                            ?4, 'input_tracking', ?5, 'inferred', '[]',
                            ?6, ?7, ?8, ?9, ?10,
                            ?11, ?12, 0, 0, NULL,
                            ?13, ?14, ?14
                        )
                        ",
                        params![
                            row_id,
                            pane_id,
                            session_id,
                            sanitized_cmd.text,
                            state_to_str(status),
                            entry.cwd,
                            entry.timestamp,
                            finished_at,
                            duration_i64,
                            entry.exit_code,
                            sanitized_out.text,
                            i64::from(sanitized_out.truncated),
                            redaction_count,
                            now,
                        ],
                    )
                    .map_err(|_| "Failed to migrate legacy history entry".to_string())?;
                migrated += inserted;
            }

            tx.execute(
                "
                INSERT INTO history_meta (key, value)
                VALUES ('legacy_local_storage_migrated_at', ?1)
                ON CONFLICT(key) DO UPDATE SET value = excluded.value
                ",
                params![now.to_string()],
            )
            .map_err(|e| format!("Failed to update legacy migration metadata: {}", e))?;

            tx.commit()
                .map_err(|e| format!("Failed to commit legacy history migration: {}", e))?;

            let _ = prune_inner(&mut conn, self.db_path.as_deref(), &policy, now, true);
        }

        if let Some(ref path) = self.db_path {
            ensure_db_files_0600(path);
        }
        Ok(migrated)
    }

    /// Queries the fixed AI context window scoped strictly to the active `session_id`
    /// (and optional `pane_id`): latest **5** command metadata entries + latest **2**
    /// (fixed ceiling per Step 2.5 confirmation) Head+Tail compressed outputs (`D-P0-07`).
    pub fn query_ai_context(
        &self,
        session_id: &str,
        pane_id: Option<&str>,
    ) -> Result<AiHistoryContext, String> {
        let trimmed_session = session_id.trim();
        let normalized_pane = pane_id
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToString::to_string);

        if trimmed_session.is_empty() {
            return Ok(AiHistoryContext {
                session_id: String::new(),
                pane_id: normalized_pane,
                recent_commands: Vec::new(),
                recent_outputs: Vec::new(),
            });
        }

        let conn = self.conn.lock();
        let (sql, query_params): (&str, Vec<Value>) = match normalized_pane {
            Some(ref pid) => (
                "
                SELECT
                    id, session_id, pane_id, command_masked, cwd,
                    status, exit_code, trust, started_at, finished_at, duration_ms,
                    output_masked
                FROM command_history
                WHERE session_id = ?1 AND pane_id = ?2
                ORDER BY COALESCE(started_at, created_at) DESC, created_at DESC, id DESC
                LIMIT ?3
                ",
                vec![
                    Value::Text(trimmed_session.to_string()),
                    Value::Text(pid.clone()),
                    Value::Integer(AI_CONTEXT_METADATA_LIMIT as i64),
                ],
            ),
            None => (
                "
                SELECT
                    id, session_id, pane_id, command_masked, cwd,
                    status, exit_code, trust, started_at, finished_at, duration_ms,
                    output_masked
                FROM command_history
                WHERE session_id = ?1
                ORDER BY COALESCE(started_at, created_at) DESC, created_at DESC, id DESC
                LIMIT ?2
                ",
                vec![
                    Value::Text(trimmed_session.to_string()),
                    Value::Integer(AI_CONTEXT_METADATA_LIMIT as i64),
                ],
            ),
        };

        let mut stmt = conn
            .prepare(sql)
            .map_err(|e| format!("Failed to prepare AI history context query: {}", e))?;
        let rows = stmt
            .query_map(params_from_iter(query_params.iter()), |row| {
                let status_str: String = row.get(5)?;
                let trust_str: String = row.get(7)?;
                let output_masked: String = row.get(11)?;
                let item = AiHistoryMetadataItem {
                    id: row.get(0)?,
                    session_id: row.get(1)?,
                    pane_id: row.get(2)?,
                    command_masked: row.get(3)?,
                    cwd: row.get(4)?,
                    status: str_to_state(&status_str)?,
                    exit_code: row.get(6)?,
                    trust: str_to_trust(&trust_str)?,
                    started_at: row.get(8)?,
                    finished_at: row.get(9)?,
                    duration_ms: row.get(10)?,
                };
                Ok((item, output_masked))
            })
            .map_err(|e| format!("Failed to execute AI history context query: {}", e))?;

        let mut recent_commands = Vec::with_capacity(AI_CONTEXT_METADATA_LIMIT);
        let mut recent_outputs = Vec::with_capacity(AI_CONTEXT_OUTPUT_LIMIT);

        for row in rows {
            let (meta, raw_masked_output) =
                row.map_err(|e| format!("Failed to decode AI history row: {}", e))?;

            if recent_outputs.len() < AI_CONTEXT_OUTPUT_LIMIT && !raw_masked_output.is_empty() {
                let (compressed, truncated) = compress_output_head_tail(
                    &raw_masked_output,
                    AI_CONTEXT_COMPRESSED_OUTPUT_MAX_CHARS,
                );
                recent_outputs.push(AiHistoryOutputItem {
                    command_id: meta.id.clone(),
                    command_masked: meta.command_masked.clone(),
                    status: meta.status,
                    exit_code: meta.exit_code,
                    trust: meta.trust,
                    output_compressed: compressed,
                    output_truncated: truncated,
                });
            }

            recent_commands.push(meta);
        }

        Ok(AiHistoryContext {
            session_id: trimmed_session.to_string(),
            pane_id: normalized_pane,
            recent_commands,
            recent_outputs,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use uuid::Uuid;

    struct TempDirGuard {
        path: PathBuf,
    }

    impl TempDirGuard {
        fn new() -> Self {
            let path = std::env::temp_dir().join(format!("waddle-history-test-{}", Uuid::new_v4()));
            fs::create_dir_all(&path).expect("create temp test dir");
            Self { path }
        }

        fn db_path(&self) -> PathBuf {
            self.path.join("waddle").join("history.db")
        }
    }

    impl Drop for TempDirGuard {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.path);
        }
    }

    fn sample_running_record(id: &str, session_id: &str) -> ExecutionRecord {
        ExecutionRecord {
            id: id.to_string(),
            pane_id: "pane-1".to_string(),
            terminal_id: "pane-1".to_string(),
            session_id: session_id.to_string(),
            source: ExecutionSource::User,
            agent_run_id: None,
            command: Some("cargo test".to_string()),
            masked_command: Some("cargo test".to_string()),
            command_origin: CommandOrigin::Osc633,
            status: CommandState::Running,
            trust: TrustLevel::Confirmed,
            related_events: vec!["evt_1".to_string(), "evt_2".to_string()],
            cwd: "/home/user/repo".to_string(),
            started_at: Some(1_000),
            finished_at: None,
            exit_code: None,
            output: String::new(),
            truncated: false,
            osc133: true,
            inconsistent: false,
            inconsistency_reason: None,
        }
    }

    #[test]
    fn test_open_creates_wal_mode_and_unix_permissions() {
        let dir = TempDirGuard::new();
        let db_path = dir.db_path();
        let store = HistoryStore::open_at(db_path.clone()).expect("open_at");

        assert_eq!(
            store.journal_mode().expect("journal_mode").to_lowercase(),
            "wal"
        );
        assert!(store.check_integrity().expect("check_integrity"));

        #[cfg(unix)]
        {
            let parent_mode = fs::metadata(db_path.parent().unwrap())
                .unwrap()
                .permissions()
                .mode()
                & 0o777;
            let file_mode = fs::metadata(&db_path).unwrap().permissions().mode() & 0o777;
            assert_eq!(parent_mode, 0o700);
            assert_eq!(file_mode, 0o600);
        }
    }

    #[test]
    fn test_upsert_running_then_complete_and_guard_against_stale_running() {
        let dir = TempDirGuard::new();
        let store = HistoryStore::open_at(dir.db_path()).expect("open_at");

        let running = sample_running_record("rec-1", "sess-1");
        store.upsert_record(&running).expect("upsert running");

        let loaded = store.get_record("rec-1").unwrap().expect("record exists");
        assert_eq!(loaded.status, CommandState::Running);
        assert_eq!(loaded.exit_code, None);

        let mut completed = running.clone();
        completed.status = CommandState::Completed;
        completed.finished_at = Some(1_550);
        completed.exit_code = Some(0);
        completed.output = "ok\n".to_string();
        completed.related_events.push("evt_end".to_string());
        store.upsert_record(&completed).expect("upsert completed");

        let after_complete = store.get_record("rec-1").unwrap().unwrap();
        assert_eq!(after_complete.status, CommandState::Completed);
        assert_eq!(after_complete.exit_code, Some(0));
        assert_eq!(after_complete.finished_at, Some(1_550));
        assert_eq!(
            after_complete.related_events,
            vec!["evt_1", "evt_2", "evt_end"]
        );

        // Stale non-terminal update must not regress finalized record
        store.upsert_record(&running).expect("ignore stale running");
        let after_stale = store.get_record("rec-1").unwrap().unwrap();
        assert_eq!(after_stale.status, CommandState::Completed);
        assert_eq!(after_stale.exit_code, Some(0));

        // Terminal -> terminal downgrade (e.g., duplicate 133;D spoofing) must still apply
        let mut downgraded = after_stale;
        downgraded.status = CommandState::Unknown;
        downgraded.trust = TrustLevel::Unknown;
        downgraded.inconsistent = true;
        downgraded.inconsistency_reason = Some("isolated_or_duplicate_osc_133_d".to_string());
        downgraded.exit_code = None;
        store.upsert_record(&downgraded).expect("apply downgrade");

        let final_rec = store.get_record("rec-1").unwrap().unwrap();
        assert_eq!(final_rec.status, CommandState::Unknown);
        assert_eq!(final_rec.exit_code, None);
        assert!(final_rec.inconsistent);
    }

    #[test]
    fn test_inconsistent_record_never_persists_fabricated_exit_code_and_stores_masked_command_only()
    {
        let store = HistoryStore::open_in_memory().expect("open_in_memory");

        let mut rec = sample_running_record("rec-inc", "sess-1");
        rec.command = Some("echo raw_unmasked_value".to_string());
        rec.masked_command = Some("echo [REDACTED]".to_string());
        rec.status = CommandState::Completed;
        rec.exit_code = Some(0);
        rec.trust = TrustLevel::Confirmed;
        rec.inconsistent = true;
        rec.inconsistency_reason = Some("osc_133_a_before_d".to_string());

        store.upsert_record(&rec).expect("upsert");

        let loaded = store.get_record("rec-inc").unwrap().unwrap();
        assert_eq!(loaded.status, CommandState::Unknown);
        assert_eq!(loaded.exit_code, None);
        assert_eq!(loaded.trust, TrustLevel::Unknown);
        assert!(loaded.inconsistent);
        assert_eq!(loaded.masked_command.as_deref(), Some("echo [REDACTED]"));
        // Raw command must never survive persistence
        assert_eq!(loaded.command, loaded.masked_command);
        assert!(!loaded
            .command
            .as_deref()
            .unwrap()
            .contains("raw_unmasked_value"));
    }

    #[test]
    fn test_query_filters_pagination_and_like_escape() {
        let store = HistoryStore::open_in_memory().expect("open_in_memory");

        for (idx, (sess, source, status, cmd, started)) in [
            (
                "s1",
                ExecutionSource::User,
                CommandState::Completed,
                "echo 100%_done",
                100,
            ),
            (
                "s1",
                ExecutionSource::Agent,
                CommandState::Failed,
                "cat README.md",
                200,
            ),
            (
                "s2",
                ExecutionSource::Pipeline,
                CommandState::Completed,
                "ls -la /tmp",
                300,
            ),
            (
                "s1",
                ExecutionSource::User,
                CommandState::Completed,
                "git status",
                400,
            ),
        ]
        .into_iter()
        .enumerate()
        {
            let mut r = sample_running_record(&format!("q-{}", idx), sess);
            r.source = source;
            r.status = status;
            r.command = Some(cmd.to_string());
            r.masked_command = Some(cmd.to_string());
            r.started_at = Some(started);
            r.finished_at = Some(started + 10);
            r.exit_code = match status {
                CommandState::Completed => Some(0),
                CommandState::Failed => Some(1),
                _ => None,
            };
            store.upsert_record(&r).expect("upsert");
        }

        // Literal %_ must not match unrelated commands
        let literal_like = store
            .query_records(&HistoryQuery {
                search: Some("100%_".to_string()),
                ..Default::default()
            })
            .expect("query literal %_");
        assert_eq!(literal_like.total_count, 1);
        assert_eq!(literal_like.records[0].id, "q-0");

        // Pagination ordering (newest started_at first) for s1
        let page1 = store
            .query_records(&HistoryQuery {
                session_id: Some("s1".to_string()),
                limit: Some(2),
                offset: Some(0),
                ..Default::default()
            })
            .expect("page1");
        assert_eq!(page1.total_count, 3);
        assert!(page1.has_more);
        assert_eq!(
            page1
                .records
                .iter()
                .map(|r| r.id.as_str())
                .collect::<Vec<_>>(),
            vec!["q-3", "q-1"]
        );

        let page2 = store
            .query_records(&HistoryQuery {
                session_id: Some("s1".to_string()),
                limit: Some(2),
                offset: Some(2),
                ..Default::default()
            })
            .expect("page2");
        assert_eq!(page2.total_count, 3);
        assert!(!page2.has_more);
        assert_eq!(
            page2
                .records
                .iter()
                .map(|r| r.id.as_str())
                .collect::<Vec<_>>(),
            vec!["q-0"]
        );

        // Source + Status filter
        let agent_failed = store
            .query_records(&HistoryQuery {
                source: Some(ExecutionSource::Agent),
                status: Some(CommandState::Failed),
                ..Default::default()
            })
            .expect("agent_failed");
        assert_eq!(agent_failed.total_count, 1);
        assert_eq!(agent_failed.records[0].id, "q-1");
    }

    #[test]
    fn test_delete_single_session_and_clear_all_preserves_audit_log() {
        let dir = TempDirGuard::new();
        let store = HistoryStore::open_at(dir.db_path()).expect("open_at");

        for (id, sess) in [("d1", "s1"), ("d2", "s1"), ("d3", "s2")] {
            let mut r = sample_running_record(id, sess);
            r.status = CommandState::Completed;
            r.exit_code = Some(0);
            store.upsert_record(&r).unwrap();
        }

        store
            .insert_audit_entry(&AgentAuditEntry {
                id: "aud-1".to_string(),
                run_id: "run-1".to_string(),
                step_index: 0,
                command_masked: "/usr/bin/git status".to_string(),
                policy_action: "AgentSafe".to_string(),
                policy_reason: "allowlisted read-only".to_string(),
                approval_status: "auto".to_string(),
                exit_code: Some(0),
                created_at: 500,
            })
            .unwrap();

        assert!(store.delete_record("d1").unwrap());
        assert!(!store.delete_record("nonexistent").unwrap());
        assert_eq!(store.delete_session_records("s1").unwrap(), 1);
        assert_eq!(store.get_stats().unwrap().total_records, 1);

        // clear_all_records empties command_history but preserves agent_audit_log
        assert_eq!(store.clear_all_records().unwrap(), 1);
        let stats = store.get_stats().unwrap();
        assert_eq!(stats.total_records, 0);
        assert_eq!(stats.audit_records, 1);

        let audits = store.query_audit_entries(Some("run-1"), None).unwrap();
        assert_eq!(audits.len(), 1);
        assert_eq!(audits[0].id, "aud-1");
    }

    #[test]
    fn test_reopen_reconciles_crashed_running_and_pending_records() {
        let dir = TempDirGuard::new();
        let db_path = dir.db_path();

        {
            let store = HistoryStore::open_at(db_path.clone()).expect("open_at");
            let running = sample_running_record("crash-run", "sess-c");
            let mut pending = sample_running_record("crash-pend", "sess-c");
            pending.status = CommandState::Pending;
            store.upsert_record(&running).unwrap();
            store.upsert_record(&pending).unwrap();
        }

        let reopened = HistoryStore::open_at(db_path).expect("reopen");
        for id in ["crash-run", "crash-pend"] {
            let rec = reopened.get_record(id).unwrap().unwrap();
            assert_eq!(rec.status, CommandState::Unknown);
            assert_eq!(rec.exit_code, None);
            assert_eq!(rec.trust, TrustLevel::Unknown);
            assert!(rec.inconsistent);
            assert_eq!(
                rec.inconsistency_reason.as_deref(),
                Some("process_crashed_before_completion")
            );
        }
    }

    #[test]
    fn test_corrupted_db_quarantined_and_rebuilt_cleanly() {
        let dir = TempDirGuard::new();
        let db_path = dir.db_path();
        fs::create_dir_all(db_path.parent().unwrap()).unwrap();
        fs::write(
            &db_path,
            b"this is definitely not a valid sqlite database header!!",
        )
        .unwrap();

        let store = HistoryStore::open_at(db_path.clone()).expect("recover from corruption");
        let stats = store.get_stats().unwrap();
        assert!(stats.recovered_from_corruption);
        assert!(store.check_integrity().unwrap());

        // Quarantined file must exist next to history.db
        let parent_entries: Vec<String> = fs::read_dir(db_path.parent().unwrap())
            .unwrap()
            .filter_map(|e| e.ok())
            .map(|e| e.file_name().to_string_lossy().to_string())
            .collect();
        assert!(parent_entries
            .iter()
            .any(|n| n.starts_with("history.db.corrupt.")));

        // Rebuilt DB accepts writes normally
        let mut rec = sample_running_record("after-recover", "sess-r");
        rec.status = CommandState::Completed;
        rec.exit_code = Some(0);
        store.upsert_record(&rec).unwrap();
        assert_eq!(
            store
                .get_record("after-recover")
                .unwrap()
                .unwrap()
                .exit_code,
            Some(0)
        );
    }

    #[test]
    fn test_upsert_enforces_rust_secret_masker_64kb_limit_on_error_output_and_audit_log() {
        let store = HistoryStore::open_in_memory().expect("open_in_memory");
        let gh_token = format!("ghp_{}", "XyZ0123456789".repeat(3));
        let db_pass = format!("{}{}", "pg", "_secret_pw_987654");

        let mut rec = sample_running_record("rec-mask-limit", "sess-m");
        rec.command = Some(format!("psql postgres://admin:{}@db.local/app", db_pass));
        rec.masked_command = None;
        rec.status = CommandState::Failed;
        rec.exit_code = Some(1);
        rec.output = format!(
            "HEAD {}\n{}\n\x1b[31merror: auth failed token={}\x1b[0m\n",
            gh_token,
            "error line padding 1234567890\n".repeat(3000),
            db_pass
        );

        store.upsert_record(&rec).expect("upsert_record");

        let loaded = store.get_record("rec-mask-limit").unwrap().unwrap();
        assert_eq!(loaded.status, CommandState::Failed);
        assert_eq!(loaded.exit_code, Some(1));
        assert!(loaded.truncated);
        assert!(loaded.output.len() <= secret_masker::HISTORY_OUTPUT_MAX_BYTES);
        assert!(!loaded.output.contains(&gh_token));
        assert!(!loaded.output.contains(&db_pass));
        assert!(!loaded.output.contains('\x1b'));
        assert!(!loaded.masked_command.as_deref().unwrap().contains(&db_pass));
        assert!(loaded
            .masked_command
            .as_deref()
            .unwrap()
            .contains("[REDACTED_URL_CREDENTIAL]"));

        let redactions = store
            .get_redaction_count("rec-mask-limit")
            .unwrap()
            .unwrap();
        assert!(redactions >= 2);

        // Audit entry command_masked is also sanitized on insert
        store
            .insert_audit_entry(&AgentAuditEntry {
                id: "aud-secret".to_string(),
                run_id: "run-s".to_string(),
                step_index: 0,
                command_masked: format!("curl https://u:{}@api.local/v1", db_pass),
                policy_action: "AgentBlock".to_string(),
                policy_reason: "blocked".to_string(),
                approval_status: "blocked".to_string(),
                exit_code: None,
                created_at: 900,
            })
            .unwrap();
        let audits = store.query_audit_entries(Some("run-s"), None).unwrap();
        assert_eq!(audits.len(), 1);
        assert!(!audits[0].command_masked.contains(&db_pass));
        assert!(audits[0]
            .command_masked
            .contains("[REDACTED_URL_CREDENTIAL]"));
    }

    #[test]
    fn test_retention_policy_clamps_bounds() {
        let store = HistoryStore::open_in_memory().expect("open_in_memory");
        store.set_retention_policy(HistoryRetentionPolicy {
            retention_days: 0,
            max_size_bytes: 1024,
            max_records: 0,
        });
        let p_low = store.retention_policy();
        assert_eq!(p_low.retention_days, HISTORY_RETENTION_DAYS_MIN);
        assert!(p_low.max_size_bytes >= 64 * 1024);
        assert!(p_low.max_records >= 1);

        store.set_retention_policy(HistoryRetentionPolicy {
            retention_days: 9999,
            max_size_bytes: 50 * 1024 * 1024,
            max_records: 10_000,
        });
        let p_high = store.retention_policy();
        assert_eq!(p_high.retention_days, HISTORY_RETENTION_DAYS_MAX);
    }

    #[test]
    fn test_prune_expired_records_respects_retention_days_and_active_running() {
        let store = HistoryStore::open_in_memory().expect("open_in_memory");
        store.set_retention_policy(HistoryRetentionPolicy {
            retention_days: 30,
            max_size_bytes: 50 * 1024 * 1024,
            max_records: 10_000,
        });

        let now_ms = 100 * MS_PER_DAY;
        let old_expired_ts = now_ms - (31 * MS_PER_DAY);
        let fresh_ts = now_ms - (5 * MS_PER_DAY);

        let mut old_completed = sample_running_record("old-done", "s1");
        old_completed.status = CommandState::Completed;
        old_completed.exit_code = Some(0);
        old_completed.started_at = Some(old_expired_ts);
        old_completed.finished_at = Some(old_expired_ts + 50);
        store.upsert_record(&old_completed).unwrap();

        let mut old_running = sample_running_record("old-active", "s1");
        old_running.started_at = Some(old_expired_ts);
        store.upsert_record(&old_running).unwrap();

        let mut recent_done = sample_running_record("recent-done", "s1");
        recent_done.status = CommandState::Completed;
        recent_done.exit_code = Some(0);
        recent_done.started_at = Some(fresh_ts);
        recent_done.finished_at = Some(fresh_ts + 20);
        store.upsert_record(&recent_done).unwrap();

        let report = store.prune_with_now(now_ms).unwrap();
        assert_eq!(report.expired_deleted, 1);
        assert!(report.vacuumed);
        assert!(store.get_record("old-done").unwrap().is_none());
        assert!(store.get_record("old-active").unwrap().is_some());
        assert!(store.get_record("recent-done").unwrap().is_some());
    }

    #[test]
    fn test_fifo_eviction_by_max_records_and_max_size_bytes() {
        let dir = TempDirGuard::new();
        let store = HistoryStore::open_at(dir.db_path()).expect("open_at");
        store.set_retention_policy(HistoryRetentionPolicy {
            retention_days: 30,
            max_size_bytes: 50 * 1024 * 1024,
            max_records: 3,
        });

        let now = now_millis();
        for i in 0..5 {
            let mut r = sample_running_record(&format!("fifo-{}", i), "s1");
            r.status = CommandState::Completed;
            r.exit_code = Some(0);
            r.started_at = Some(now + (i as i64) * 1000);
            r.finished_at = Some(now + (i as i64) * 1000 + 10);
            store.upsert_record(&r).unwrap();
        }

        // Only latest 3 survive
        assert_eq!(store.get_stats().unwrap().total_records, 3);
        assert!(store.get_record("fifo-0").unwrap().is_none());
        assert!(store.get_record("fifo-1").unwrap().is_none());
        assert!(store.get_record("fifo-2").unwrap().is_some());
        assert!(store.get_record("fifo-4").unwrap().is_some());

        // Now enforce tight DB byte cap (256 KB) and insert ~400 KB -> FIFO shrinks DB within budget
        store.set_retention_policy(HistoryRetentionPolicy {
            retention_days: 30,
            max_size_bytes: 256 * 1024,
            max_records: 10_000,
        });
        for i in 0..16 {
            let mut r = sample_running_record(&format!("big-{}", i), "s-big");
            r.status = CommandState::Completed;
            r.exit_code = Some(0);
            r.started_at = Some(now + 10_000 + (i as i64) * 1000);
            r.finished_at = Some(now + 10_000 + (i as i64) * 1000 + 10);
            r.output = format!("chunk-{} {}\n", i, "x".repeat(25_000));
            store.upsert_record(&r).unwrap();
        }

        let _report = store.prune_expired_and_oversized().unwrap();
        let stats = store.get_stats().unwrap();
        assert!(
            stats.total_records >= 1 && stats.total_records < 16,
            "expected FIFO byte cap eviction to retain subset of 16 records, got {}",
            stats.total_records
        );
        assert!(
            stats.db_size_bytes <= 256 * 1024,
            "db_size_bytes {} exceeded 256KB limit",
            stats.db_size_bytes
        );
        assert!(store.get_record("big-15").unwrap().is_some());
        assert!(store.get_record("big-0").unwrap().is_none());
    }

    #[test]
    fn test_delete_records_before_preserves_recent_and_audit_log() {
        let store = HistoryStore::open_in_memory().expect("open_in_memory");
        for (id, ts) in [
            ("old-1", 1_000),
            ("old-2", 2_000),
            ("boundary-eq", 3_000),
            ("new-1", 5_000),
        ] {
            let mut r = sample_running_record(id, "s1");
            r.status = CommandState::Completed;
            r.exit_code = Some(0);
            r.started_at = Some(ts);
            r.finished_at = Some(ts + 5);
            store.upsert_record(&r).unwrap();
        }
        store
            .insert_audit_entry(&AgentAuditEntry {
                id: "aud-keep".to_string(),
                run_id: "r1".to_string(),
                step_index: 0,
                command_masked: "/usr/bin/ls".to_string(),
                policy_action: "AgentSafe".to_string(),
                policy_reason: "safe".to_string(),
                approval_status: "auto".to_string(),
                exit_code: Some(0),
                created_at: 500,
            })
            .unwrap();

        let deleted = store.delete_records_before(3_000).unwrap();
        assert_eq!(deleted, 2);
        assert!(store.get_record("old-1").unwrap().is_none());
        assert!(store.get_record("old-2").unwrap().is_none());
        assert!(store.get_record("boundary-eq").unwrap().is_some());
        assert!(store.get_record("new-1").unwrap().is_some());
        let remaining = store.query_records(&HistoryQuery::default()).unwrap();
        assert_eq!(remaining.total_count, 2);
        let stats = store.get_stats().unwrap();
        assert_eq!(stats.total_records, 2);
        assert_eq!(stats.audit_records, 1);
    }

    #[test]
    fn test_migrate_legacy_records_remasks_deduplicates_and_preserves_inferred_unknown_exit() {
        let store = HistoryStore::open_in_memory().expect("open_in_memory");
        assert!(!store.is_legacy_migrated().unwrap());

        let now = now_millis();
        let legacy_pass = format!("legacy_{}", "secret_pw_998877");
        let entries = vec![
            LegacySessionHistoryEntry {
                id: "leg-1".to_string(),
                command: format!("psql {}://u:{}@db.local/app", "postgres", legacy_pass),
                cwd: "/home/user/proj".to_string(),
                timestamp: now - 10_000,
                duration_ms: None,
                exit_code: None,
                output_snippet: Some(format!("token={}", legacy_pass)),
                pane_id: Some("p1".to_string()),
            },
            LegacySessionHistoryEntry {
                id: "leg-2".to_string(),
                command: "cargo test".to_string(),
                cwd: "/home/user/proj".to_string(),
                timestamp: now - 5_000,
                duration_ms: Some(120),
                exit_code: Some(0),
                output_snippet: Some("ok".to_string()),
                pane_id: None,
            },
        ];

        let count1 = store.migrate_legacy_records(entries.clone()).unwrap();
        assert_eq!(count1, 2);
        assert!(store.is_legacy_migrated().unwrap());

        let rec1 = store.get_record("legacy:leg-1").unwrap().unwrap();
        assert_eq!(rec1.command_origin, CommandOrigin::InputTracking);
        assert_eq!(rec1.trust, TrustLevel::Inferred);
        assert_eq!(rec1.status, CommandState::Unknown);
        assert_eq!(rec1.exit_code, None);
        assert!(!rec1.osc133);
        assert!(!rec1
            .masked_command
            .as_deref()
            .unwrap()
            .contains(&legacy_pass));
        assert!(rec1
            .masked_command
            .as_deref()
            .unwrap()
            .contains("[REDACTED_URL_CREDENTIAL]"));
        assert!(!rec1.output.contains(&legacy_pass));

        let rec2 = store.get_record("legacy:leg-2").unwrap().unwrap();
        assert_eq!(rec2.status, CommandState::Completed);
        assert_eq!(rec2.exit_code, Some(0));
        assert_eq!(rec2.trust, TrustLevel::Inferred);

        // Re-running with same IDs deduplicates cleanly
        let count2 = store.migrate_legacy_records(entries).unwrap();
        assert_eq!(count2, 0);
        assert_eq!(store.get_stats().unwrap().total_records, 2);
    }

    #[test]
    fn test_query_ai_context_strict_session_scope_5_metadata_and_2_compressed_outputs() {
        let store = HistoryStore::open_in_memory().expect("open_in_memory");
        let now = now_millis();

        // Populate 7 commands in session A / pane-1
        for i in 0..7 {
            let mut r = sample_running_record(&format!("a-{}", i), "sess-A");
            r.pane_id = "pane-1".to_string();
            r.command = Some(format!("cmd_{}", i));
            r.masked_command = Some(format!("cmd_{}", i));
            r.status = CommandState::Completed;
            r.exit_code = Some(0);
            r.started_at = Some(now + (i as i64) * 100);
            r.finished_at = Some(now + (i as i64) * 100 + 10);
            r.output = format!("HEAD_{}\n{}\nTAIL_{}", i, "line\n".repeat(700), i);
            store.upsert_record(&r).unwrap();
        }

        // Different pane within session A must be excluded when filtering by pane_id
        let mut other_pane = sample_running_record("a-pane2", "sess-A");
        other_pane.pane_id = "pane-2".to_string();
        other_pane.status = CommandState::Completed;
        other_pane.exit_code = Some(0);
        other_pane.started_at = Some(now + 50_000);
        other_pane.output = "pane 2 output".to_string();
        store.upsert_record(&other_pane).unwrap();

        // Populate another session B (must never leak into session A AI context)
        let mut other = sample_running_record("b-0", "sess-B");
        other.command = Some("secret_cross_session_cmd".to_string());
        other.masked_command = Some("secret_cross_session_cmd".to_string());
        other.status = CommandState::Completed;
        other.exit_code = Some(0);
        other.started_at = Some(now + 99_000);
        other.output = "other session secret output".to_string();
        store.upsert_record(&other).unwrap();

        let ctx = store.query_ai_context("sess-A", Some("pane-1")).unwrap();
        assert_eq!(ctx.session_id, "sess-A");
        assert_eq!(ctx.recent_commands.len(), 5);
        assert_eq!(
            ctx.recent_commands
                .iter()
                .map(|c| c.id.as_str())
                .collect::<Vec<_>>(),
            vec!["a-6", "a-5", "a-4", "a-3", "a-2"]
        );
        assert!(ctx
            .recent_commands
            .iter()
            .all(|c| c.session_id == "sess-A" && !c.command_masked.contains("cross_session")));

        // Fixed 2 compressed outputs
        assert_eq!(ctx.recent_outputs.len(), 2);
        assert_eq!(ctx.recent_outputs[0].command_id, "a-6");
        assert_eq!(ctx.recent_outputs[1].command_id, "a-5");
        assert!(ctx.recent_outputs[0].output_truncated);
        assert!(ctx.recent_outputs[0].output_compressed.contains("HEAD_6"));
        assert!(ctx.recent_outputs[0].output_compressed.contains("TAIL_6"));
        assert!(
            ctx.recent_outputs[0].output_compressed.chars().count()
                <= AI_CONTEXT_COMPRESSED_OUTPUT_MAX_CHARS
        );
    }

    #[test]
    fn test_save_and_restore_persists_records_and_audit_log_across_reopen() {
        let dir = TempDirGuard::new();
        let db_path = dir.db_path();

        {
            let store = HistoryStore::open_at(db_path.clone()).expect("open_at initial");
            let mut rec = sample_running_record("persist-1", "sess-persist");
            rec.command = Some("cargo check --all-targets".to_string());
            rec.masked_command = Some("cargo check --all-targets".to_string());
            rec.status = CommandState::Completed;
            rec.exit_code = Some(0);
            rec.finished_at = Some(rec.started_at.unwrap_or(0) + 1250);
            rec.output = "Finished `dev` profile".to_string();
            store.upsert_record(&rec).expect("upsert persisted record");

            store
                .insert_audit_entry(&AgentAuditEntry {
                    id: "aud-persist-1".to_string(),
                    run_id: "run-persist".to_string(),
                    step_index: 0,
                    command_masked: "git status -s".to_string(),
                    policy_action: "AgentSafe".to_string(),
                    policy_reason: "Read-only inspection".to_string(),
                    approval_status: "auto".to_string(),
                    exit_code: Some(0),
                    created_at: 1_700_000_000_500,
                })
                .expect("insert persisted audit entry");
        }

        let reopened = HistoryStore::open_at(db_path).expect("reopen persisted");
        let loaded = reopened
            .get_record("persist-1")
            .expect("get_record")
            .expect("record must survive reopen");
        assert_eq!(loaded.status, CommandState::Completed);
        assert_eq!(loaded.exit_code, Some(0));
        assert_eq!(loaded.trust, TrustLevel::Confirmed);
        assert_eq!(
            loaded.masked_command.as_deref(),
            Some("cargo check --all-targets")
        );
        assert!(loaded.output.contains("Finished `dev` profile"));

        let queried = reopened
            .query_records(&HistoryQuery::default())
            .expect("query_records after reopen");
        assert_eq!(queried.total_count, 1);
        assert_eq!(queried.records[0].id, "persist-1");

        let audits = reopened
            .query_audit_entries(Some("run-persist"), None)
            .expect("query_audit_entries");
        assert_eq!(audits.len(), 1);
        assert_eq!(audits[0].id, "aud-persist-1");
        assert_eq!(audits[0].command_masked, "git status -s");
    }

    #[test]
    fn test_uncheckpointed_wal_crash_recovery_preserves_committed_and_reconciles_running() {
        let src_dir = TempDirGuard::new();
        let src_db = src_dir.db_path();
        {
            let store = HistoryStore::open_at(src_db.clone()).expect("open_at base");
            let mut base = sample_running_record("wal-base", "sess-wal");
            base.status = CommandState::Completed;
            base.exit_code = Some(0);
            store.upsert_record(&base).unwrap();
        }

        // Simulate abrupt crash while committed records live uncheckpointed in -wal
        let crash_dir = TempDirGuard::new();
        let crash_db = crash_dir.db_path();
        fs::create_dir_all(crash_db.parent().unwrap()).unwrap();
        {
            let live_store = HistoryStore::open_at(src_db.clone()).expect("open live WAL store");
            live_store
                .conn
                .lock()
                .execute_batch("PRAGMA wal_autocheckpoint = 0;")
                .unwrap();

            let mut done = sample_running_record("wal-done", "sess-wal");
            done.command = Some("ls -la".to_string());
            done.masked_command = Some("ls -la".to_string());
            done.status = CommandState::Completed;
            done.exit_code = Some(0);
            done.finished_at = Some(done.started_at.unwrap_or(0) + 15);
            done.output = "ok".to_string();
            live_store.upsert_record(&done).unwrap();

            let inflight = sample_running_record("wal-inflight", "sess-wal");
            live_store.upsert_record(&inflight).unwrap();

            let wal_src = PathBuf::from(format!("{}-wal", src_db.display()));
            assert!(
                wal_src.exists() && fs::metadata(&wal_src).unwrap().len() > 0,
                "expected non-empty uncheckpointed -wal file before crash snapshot"
            );
            fs::copy(&src_db, &crash_db).unwrap();
            fs::copy(
                &wal_src,
                PathBuf::from(format!("{}-wal", crash_db.display())),
            )
            .unwrap();
        }

        let recovered =
            HistoryStore::open_at(crash_db).expect("reopen uncheckpointed WAL snapshot");
        assert!(recovered.check_integrity().unwrap());
        assert!(!recovered.get_stats().unwrap().recovered_from_corruption);

        let done = recovered.get_record("wal-done").unwrap().unwrap();
        assert_eq!(done.status, CommandState::Completed);
        assert_eq!(done.exit_code, Some(0));

        let inflight = recovered.get_record("wal-inflight").unwrap().unwrap();
        assert_eq!(inflight.status, CommandState::Unknown);
        assert_eq!(inflight.exit_code, None);
        assert!(inflight.inconsistent);
    }

    #[test]
    fn test_truncated_db_quarantined_and_rebuilt_cleanly() {
        let dir = TempDirGuard::new();
        let db_path = dir.db_path();

        {
            let store = HistoryStore::open_at(db_path.clone()).expect("open_at populate");
            let mut rec = sample_running_record("trunc-1", "sess-trunc");
            rec.status = CommandState::Completed;
            rec.exit_code = Some(0);
            rec.output = "payload ".repeat(200);
            store.upsert_record(&rec).unwrap();
        }

        // Truncate populated SQLite file mid-header/page (keep first 512 bytes only)
        let bytes = fs::read(&db_path).expect("read populated db");
        assert!(bytes.len() > 1024);
        fs::write(&db_path, &bytes[..512]).expect("write truncated db");

        let rebuilt = HistoryStore::open_at(db_path.clone()).expect("quarantine & rebuild");
        assert!(rebuilt.check_integrity().unwrap());
        assert!(rebuilt.get_stats().unwrap().recovered_from_corruption);

        let parent_entries: Vec<String> = fs::read_dir(db_path.parent().unwrap())
            .unwrap()
            .filter_map(|e| e.ok())
            .map(|e| e.file_name().to_string_lossy().to_string())
            .collect();
        assert!(parent_entries
            .iter()
            .any(|n| n.starts_with("history.db.corrupt.")));
    }

    #[test]
    fn test_confirmed_osc_replaces_inferred_fallback_and_keeps_standalone_fallback() {
        let store = HistoryStore::open_in_memory().expect("open_in_memory");
        let base_ts = now_millis();

        // 1. Early inferred fallback arrives first, followed 250ms later by confirmed OSC record
        let early_fallback = ExecutionRecord {
            id: "fallback_cmd_1".to_string(),
            pane_id: "pane-1".to_string(),
            terminal_id: "pane-1".to_string(),
            session_id: "sess-dup".to_string(),
            source: ExecutionSource::User,
            agent_run_id: None,
            command: Some("echo hello".to_string()),
            masked_command: Some("echo hello".to_string()),
            command_origin: CommandOrigin::InputTracking,
            status: CommandState::Unknown,
            trust: TrustLevel::Inferred,
            related_events: vec![],
            cwd: "/tmp".to_string(),
            started_at: Some(base_ts),
            finished_at: None,
            exit_code: None,
            output: String::new(),
            truncated: false,
            osc133: false,
            inconsistent: false,
            inconsistency_reason: None,
        };
        store.upsert_record(&early_fallback).unwrap();
        assert_eq!(store.get_stats().unwrap().total_records, 1);

        let delayed_confirmed = ExecutionRecord {
            id: "osc_cmd_1".to_string(),
            pane_id: "pane-1".to_string(),
            terminal_id: "pane-1".to_string(),
            session_id: "sess-dup".to_string(),
            source: ExecutionSource::User,
            agent_run_id: None,
            command: Some("echo hello".to_string()),
            masked_command: Some("echo hello".to_string()),
            command_origin: CommandOrigin::Osc633,
            status: CommandState::Completed,
            trust: TrustLevel::Confirmed,
            related_events: vec![],
            cwd: "/tmp".to_string(),
            started_at: Some(base_ts + 250),
            finished_at: Some(base_ts + 300),
            exit_code: Some(0),
            output: "hello\n".to_string(),
            truncated: false,
            osc133: true,
            inconsistent: false,
            inconsistency_reason: None,
        };
        store.upsert_record(&delayed_confirmed).unwrap();

        // Early fallback must be superseded by confirmed OSC record
        assert!(store.get_record("fallback_cmd_1").unwrap().is_none());
        let loaded = store.get_record("osc_cmd_1").unwrap().unwrap();
        assert_eq!(loaded.trust, TrustLevel::Confirmed);
        assert_eq!(loaded.command_origin, CommandOrigin::Osc633);
        assert_eq!(store.get_stats().unwrap().total_records, 1);

        // 2. Late inferred fallback arriving after confirmed OSC must be ignored
        let mut late_fallback = early_fallback.clone();
        late_fallback.id = "fallback_cmd_late".to_string();
        late_fallback.started_at = Some(base_ts + 400);
        store.upsert_record(&late_fallback).unwrap();
        assert!(store.get_record("fallback_cmd_late").unwrap().is_none());
        assert_eq!(store.get_stats().unwrap().total_records, 1);

        // 3. Standalone inferred fallback without matching OSC (e.g. bash Beta) is retained
        let mut standalone_fallback = early_fallback;
        standalone_fallback.id = "fallback_cmd_solo".to_string();
        standalone_fallback.command = Some("pwd".to_string());
        standalone_fallback.masked_command = Some("pwd".to_string());
        standalone_fallback.started_at = Some(base_ts + 5000);
        store.upsert_record(&standalone_fallback).unwrap();
        assert!(store.get_record("fallback_cmd_solo").unwrap().is_some());
        assert_eq!(store.get_stats().unwrap().total_records, 2);
    }

    fn create_v1_audit_db(path: &Path, seed_rows: &[(&str, &str, u32, &str, &str, &str, &str)]) {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).unwrap();
        }
        let conn = Connection::open(path).unwrap();
        conn.execute_batch(
            "
            CREATE TABLE command_history (
                id TEXT PRIMARY KEY,
                pane_id TEXT NOT NULL,
                terminal_id TEXT NOT NULL,
                session_id TEXT NOT NULL,
                source TEXT NOT NULL CHECK (source IN ('user', 'pipeline', 'agent')),
                agent_run_id TEXT,
                command_masked TEXT NOT NULL,
                command_origin TEXT NOT NULL CHECK (
                    command_origin IN ('osc633', 'osc133_cmdline_url', 'input_tracking', 'agent')
                ),
                status TEXT NOT NULL CHECK (
                    status IN ('pending', 'running', 'completed', 'failed', 'interrupted', 'unknown')
                ),
                trust TEXT NOT NULL CHECK (trust IN ('confirmed', 'inferred', 'unknown')),
                related_events_json TEXT NOT NULL DEFAULT '[]',
                cwd TEXT NOT NULL,
                started_at INTEGER,
                finished_at INTEGER,
                duration_ms INTEGER,
                exit_code INTEGER,
                output_masked TEXT NOT NULL DEFAULT '',
                output_truncated INTEGER NOT NULL DEFAULT 0,
                osc133 INTEGER NOT NULL DEFAULT 0,
                inconsistent INTEGER NOT NULL DEFAULT 0,
                inconsistency_reason TEXT,
                redaction_count INTEGER NOT NULL DEFAULT 0,
                created_at INTEGER NOT NULL,
                updated_at INTEGER NOT NULL
            );

            CREATE TABLE agent_audit_log (
                id TEXT PRIMARY KEY,
                run_id TEXT NOT NULL,
                step_index INTEGER NOT NULL,
                command_masked TEXT NOT NULL,
                policy_action TEXT NOT NULL CHECK (
                    policy_action IN ('AgentSafe', 'AgentReview', 'AgentBlock')
                ),
                policy_reason TEXT NOT NULL,
                approval_status TEXT NOT NULL CHECK (
                    approval_status IN ('auto', 'approved', 'denied', 'timeout', 'blocked')
                ),
                exit_code INTEGER,
                created_at INTEGER NOT NULL
            );

            PRAGMA user_version = 1;
            ",
        )
        .unwrap();

        for (idx, row) in seed_rows.iter().enumerate() {
            conn.execute(
                "INSERT INTO agent_audit_log (id, run_id, step_index, command_masked, policy_action, policy_reason, approval_status, exit_code, created_at) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, NULL, ?8)",
                params![row.0, row.1, row.2, row.3, row.4, row.5, row.6, 1_766_000_000_000i64 + idx as i64],
            )
            .unwrap();
        }

        // Confirm v1 schema rejects 'awaiting_approval', 'deferred', and 'limit_stopped'
        for new_status in ["awaiting_approval", "deferred", "limit_stopped"] {
            assert!(
                conn.execute(
                    "INSERT INTO agent_audit_log (id, run_id, step_index, command_masked, policy_action, policy_reason, approval_status, exit_code, created_at) VALUES ('v1_reject', 'r', 0, 'ls', 'AgentSafe', 'r', ?1, NULL, 1)",
                    params![new_status],
                )
                .is_err(),
                "v1 DB must reject '{}'",
                new_status
            );
        }
    }

    #[test]
    fn test_step6_8_schema_v1_to_v2_migration_zero_rows_and_existing_rows() {
        // Case A: Existing v1 DB with 0 rows
        let dir_zero = TempDirGuard::new();
        let path_zero = dir_zero.db_path();
        create_v1_audit_db(&path_zero, &[]);

        let store_zero = HistoryStore::open_at(path_zero).unwrap();
        assert_eq!(store_zero.user_version().unwrap(), 4);
        assert_eq!(store_zero.get_stats().unwrap().audit_records, 0);
        assert!(!store_zero.recovered_from_corruption);

        // All 8 AuditApprovalVocabulary values are accepted after v1 -> v2 migration
        let all_8_statuses = [
            ("AgentSafe", "auto"),
            ("AgentReview", "awaiting_approval"),
            ("AgentReview", "approved"),
            ("AgentReview", "denied"),
            ("AgentReview", "timeout"),
            ("AgentBlock", "blocked"),
            ("AgentSafe", "deferred"),
            ("AgentReview", "limit_stopped"),
        ];
        for (i, &(action, status)) in all_8_statuses.iter().enumerate() {
            store_zero
                .insert_audit_entry(&AgentAuditEntry {
                    id: format!("aud_v2_{i}"),
                    run_id: "run_v2".to_string(),
                    step_index: i as u32,
                    command_masked: "git status".to_string(),
                    policy_action: action.to_string(),
                    policy_reason: format!("status={status}"),
                    approval_status: status.to_string(),
                    exit_code: None,
                    created_at: 1_766_000_000_000 + i as i64,
                })
                .unwrap();
        }
        assert_eq!(store_zero.get_stats().unwrap().audit_records, 8);

        // Case B: Existing v1 DB with pre-existing rows preserves exact row count & data
        let dir_rows = TempDirGuard::new();
        let path_rows = dir_rows.db_path();
        let seeds = [
            (
                "v1_1",
                "run_old",
                1,
                "/usr/bin/ls -la",
                "AgentSafe",
                "read-only",
                "auto",
            ),
            (
                "v1_2",
                "run_old",
                2,
                "cargo test",
                "AgentReview",
                "build/test",
                "approved",
            ),
            (
                "v1_3",
                "run_old",
                3,
                "rm -rf /",
                "AgentBlock",
                "destructive",
                "blocked",
            ),
        ];
        create_v1_audit_db(&path_rows, &seeds);

        let store_rows = HistoryStore::open_at(path_rows.clone()).unwrap();
        assert_eq!(store_rows.user_version().unwrap(), 4);
        assert_eq!(store_rows.get_stats().unwrap().audit_records, seeds.len());
        let migrated = store_rows
            .query_audit_entries(Some("run_old"), None)
            .unwrap();
        assert_eq!(migrated.len(), 3);
        assert_eq!(migrated[0].id, "v1_1");
        assert_eq!(migrated[1].approval_status, "approved");
        assert_eq!(migrated[2].approval_status, "blocked");

        // Inserting new v2 statuses into the migrated DB succeeds cleanly
        store_rows
            .insert_audit_entry(&AgentAuditEntry {
                id: "v2_added_def".to_string(),
                run_id: "run_old".to_string(),
                step_index: 4,
                command_masked: "/usr/bin/git status".to_string(),
                policy_action: "AgentSafe".to_string(),
                policy_reason: "deferred".to_string(),
                approval_status: "deferred".to_string(),
                exit_code: None,
                created_at: 1_766_000_000_100,
            })
            .unwrap();
        assert_eq!(store_rows.get_stats().unwrap().audit_records, 4);

        // Case C: Step 2.7 corruption quarantine + rebuild produces clean v2 DB
        drop(store_rows);
        let dir_corrupt = TempDirGuard::new();
        let path_corrupt = dir_corrupt.db_path();
        if let Some(parent) = path_corrupt.parent() {
            fs::create_dir_all(parent).unwrap();
        }
        fs::write(&path_corrupt, b"corrupt-sqlite-header-data").unwrap();
        let recovered = HistoryStore::open_at(path_corrupt).unwrap();
        assert!(recovered.recovered_from_corruption);
        assert_eq!(recovered.user_version().unwrap(), 4);
    }

    #[test]
    fn test_step6_8_audit_log_secret_masking_and_append_only_no_deletion() {
        let dir = TempDirGuard::new();
        let store = HistoryStore::open_at(dir.db_path()).expect("open_at");
        assert_eq!(store.user_version().unwrap(), 4);

        let fake_gh = format!("ghp_{}", "A1B2C3D4E5F6".repeat(3));
        let fake_bearer = format!("Bearer tok_{}", "z9y8x7w6v5".repeat(2));

        store
            .insert_audit_entry(&AgentAuditEntry {
                id: "aud_sec_1".to_string(),
                run_id: "run_sec".to_string(),
                step_index: 1,
                command_masked: format!(
                    "curl -H '{fake_bearer}' https://example.com --token {fake_gh}"
                ),
                policy_action: "AgentReview".to_string(),
                policy_reason: format!("Matched token {fake_gh} in argument"),
                approval_status: "awaiting_approval".to_string(),
                exit_code: None,
                created_at: 1_766_000_000_000,
            })
            .unwrap();

        let rows = store.query_audit_entries(Some("run_sec"), None).unwrap();
        assert_eq!(rows.len(), 1);
        assert!(!rows[0].command_masked.contains(&fake_gh));
        assert!(!rows[0].command_masked.contains(&fake_bearer));
        assert!(!rows[0].policy_reason.contains(&fake_gh));
        assert!(rows[0].command_masked.contains("[REDACTED"));
        assert!(rows[0].policy_reason.contains("[REDACTED"));

        // Neither history delete/clear/prune nor raw SQL DELETE may delete agent_audit_log (D-P2-03)
        store.clear_all_records().unwrap();
        store.delete_records_before(i64::MAX).unwrap();
        store.prune_expired_and_oversized().unwrap();
        {
            let conn = store.conn.lock();
            let del_err = conn.execute("DELETE FROM agent_audit_log", []).unwrap_err();
            assert!(
                del_err.to_string().contains("D-P2-03"),
                "Expected append-only trigger rejection, got: {}",
                del_err
            );
        }
        assert_eq!(store.get_stats().unwrap().audit_records, 1);
    }

    fn create_v2_audit_db(path: &Path) {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).unwrap();
        }
        let conn = Connection::open(path).unwrap();
        conn.execute_batch(
            "
            CREATE TABLE command_history (
                id TEXT PRIMARY KEY,
                pane_id TEXT NOT NULL,
                terminal_id TEXT NOT NULL,
                session_id TEXT NOT NULL,
                source TEXT NOT NULL CHECK (source IN ('user', 'pipeline', 'agent')),
                agent_run_id TEXT,
                command_masked TEXT NOT NULL,
                command_origin TEXT NOT NULL CHECK (
                    command_origin IN ('osc633', 'osc133_cmdline_url', 'input_tracking', 'agent')
                ),
                status TEXT NOT NULL CHECK (
                    status IN ('pending', 'running', 'completed', 'failed', 'interrupted', 'unknown')
                ),
                trust TEXT NOT NULL CHECK (trust IN ('confirmed', 'inferred', 'unknown')),
                related_events_json TEXT NOT NULL DEFAULT '[]',
                cwd TEXT NOT NULL,
                started_at INTEGER,
                finished_at INTEGER,
                duration_ms INTEGER,
                exit_code INTEGER,
                output_masked TEXT NOT NULL DEFAULT '',
                output_truncated INTEGER NOT NULL DEFAULT 0,
                osc133 INTEGER NOT NULL DEFAULT 0,
                inconsistent INTEGER NOT NULL DEFAULT 0,
                inconsistency_reason TEXT,
                redaction_count INTEGER NOT NULL DEFAULT 0,
                created_at INTEGER NOT NULL,
                updated_at INTEGER NOT NULL
            );

            CREATE TABLE agent_audit_log (
                id TEXT PRIMARY KEY,
                run_id TEXT NOT NULL,
                step_index INTEGER NOT NULL,
                command_masked TEXT NOT NULL,
                policy_action TEXT NOT NULL CHECK (
                    policy_action IN ('AgentSafe', 'AgentReview', 'AgentBlock')
                ),
                policy_reason TEXT NOT NULL,
                approval_status TEXT NOT NULL CHECK (
                    approval_status IN (
                        'auto', 'awaiting_approval', 'approved', 'denied',
                        'timeout', 'blocked', 'deferred', 'limit_stopped'
                    )
                ),
                exit_code INTEGER,
                created_at INTEGER NOT NULL
            );

            CREATE TRIGGER prevent_agent_audit_log_delete
                BEFORE DELETE ON agent_audit_log
            BEGIN
                SELECT RAISE(ABORT, 'agent_audit_log cannot be deleted (D-P2-03)');
            END;

            INSERT INTO agent_audit_log VALUES (
                'v2_seed_1', 'run_v2_seed', 1, 'pwd', 'AgentSafe', 'read-only', 'auto', 0, 1766000000000
            );

            PRAGMA user_version = 2;
            ",
        )
        .unwrap();
    }

    #[test]
    fn test_dp7_05_schema_v2_to_v3_migration_preserves_agent_audit_and_enables_watchdog_audit() {
        // Fresh DB starts directly at v4
        let fresh = HistoryStore::open_in_memory().unwrap();
        assert_eq!(fresh.user_version().unwrap(), 4);
        assert!(fresh
            .query_watchdog_audit_entries(None, None)
            .unwrap()
            .is_empty());

        // Existing v2 DB with agent_audit_log row migrates cleanly to v4 preserving existing rows
        let dir = TempDirGuard::new();
        let path = dir.db_path();
        create_v2_audit_db(&path);

        let store = HistoryStore::open_at(path).unwrap();
        assert_eq!(store.user_version().unwrap(), 4);
        assert!(!store.recovered_from_corruption);
        let agent_rows = store
            .query_audit_entries(Some("run_v2_seed"), None)
            .unwrap();
        assert_eq!(agent_rows.len(), 1);
        assert_eq!(agent_rows[0].id, "v2_seed_1");
        assert_eq!(agent_rows[0].exit_code, Some(0));

        // All 4 event_kind vocabulary values succeed
        for (i, kind) in [
            "diagnosis_requested",
            "diagnosis_completed",
            "diagnosis_failed",
            "duplicates_suppressed",
        ]
        .iter()
        .enumerate()
        {
            store
                .insert_watchdog_audit_entry(&WatchdogAuditEntry {
                    id: format!("wd_mig_{i}"),
                    session_id: "sess-wd".to_string(),
                    event_kind: (*kind).to_string(),
                    classification: "fatal_pattern".to_string(),
                    trigger: if *kind == "duplicates_suppressed" {
                        None
                    } else {
                        Some("fatal_pattern".to_string())
                    },
                    request_id: Some("req-1".to_string()),
                    cluster_id: Some("clu-1".to_string()),
                    command_masked: "./worker".to_string(),
                    exit_code: Some(139),
                    suppressed_count: u64::from(*kind == "duplicates_suppressed"),
                    first_seen_at: Some(1_766_000_000_000),
                    last_seen_at: Some(1_766_000_005_000),
                    detail: format!("kind={kind}"),
                    created_at: 1_766_000_000_000 + i as i64,
                })
                .unwrap();
        }
        assert_eq!(
            store
                .query_watchdog_audit_entries(Some("sess-wd"), None)
                .unwrap()
                .len(),
            4
        );

        // Unknown event_kind is rejected by CHECK constraint
        let bad_kind = store.insert_watchdog_audit_entry(&WatchdogAuditEntry {
            id: "wd_bad_kind".to_string(),
            session_id: "sess-wd".to_string(),
            event_kind: "record_only_spam".to_string(),
            classification: "fatal_pattern".to_string(),
            trigger: None,
            request_id: None,
            cluster_id: None,
            command_masked: "ls".to_string(),
            exit_code: Some(1),
            suppressed_count: 0,
            first_seen_at: None,
            last_seen_at: None,
            detail: String::new(),
            created_at: 1_766_000_000_010,
        });
        assert!(bad_kind.is_err(), "expected CHECK constraint rejection");
    }

    #[test]
    fn test_dp7_05_watchdog_audit_masking_truncation_and_append_only_no_delete() {
        let store = HistoryStore::open_in_memory().unwrap();
        let fake_gh = format!("ghp_{}", "A1B2C3D4E5F6".repeat(3));
        let long_detail = format!(
            "tok={} {}",
            fake_gh,
            "x".repeat(WATCHDOG_AUDIT_DETAIL_MAX_BYTES + 2048)
        );

        store
            .insert_watchdog_audit_entry(&WatchdogAuditEntry {
                id: "wd_sec_1".to_string(),
                session_id: "sess-sec".to_string(),
                event_kind: "diagnosis_requested".to_string(),
                classification: "fatal_pattern".to_string(),
                trigger: Some("fatal_pattern".to_string()),
                request_id: Some("req-sec".to_string()),
                cluster_id: Some("clu-sec".to_string()),
                command_masked: format!("curl --token {fake_gh} https://example.com"),
                exit_code: Some(139),
                suppressed_count: 0,
                first_seen_at: Some(100),
                last_seen_at: Some(100),
                detail: long_detail,
                created_at: 100,
            })
            .unwrap();

        let rows = store
            .query_watchdog_audit_entries(Some("sess-sec"), None)
            .unwrap();
        assert_eq!(rows.len(), 1);
        assert!(!rows[0].command_masked.contains(&fake_gh));
        assert!(rows[0].command_masked.contains("[REDACTED"));
        assert!(!rows[0].detail.contains(&fake_gh));
        assert!(rows[0].detail.contains("[REDACTED"));
        assert!(rows[0].detail.len() <= WATCHDOG_AUDIT_DETAIL_MAX_BYTES);
        assert!(rows[0].detail.ends_with(" [truncated]"));

        // Neither history clear/delete/prune nor raw DELETE may remove watchdog_audit_log rows
        store.clear_all_records().unwrap();
        store.delete_records_before(i64::MAX).unwrap();
        store.prune_expired_and_oversized().unwrap();
        {
            let conn = store.conn.lock();
            let del_err = conn
                .execute("DELETE FROM watchdog_audit_log", [])
                .unwrap_err();
            assert!(
                del_err.to_string().contains("D-P7-05"),
                "Expected D-P7-05 append-only trigger rejection, got: {}",
                del_err
            );
        }
        assert_eq!(
            store
                .query_watchdog_audit_entries(Some("sess-sec"), None)
                .unwrap()
                .len(),
            1
        );
    }

    #[test]
    fn test_step3_agent_run_outcomes_migration_idempotency_and_masking() {
        let dir = TempDirGuard::new();
        let path = dir.db_path();
        {
            let store_v4 = HistoryStore::open_at(path.clone()).unwrap();
            store_v4
                .insert_audit_entry(&AgentAuditEntry {
                    id: "v3_seed_1".to_string(),
                    run_id: "run_v3_seed".to_string(),
                    step_index: 1,
                    command_masked: "pwd".to_string(),
                    policy_action: "AgentSafe".to_string(),
                    policy_reason: "read-only".to_string(),
                    approval_status: "auto".to_string(),
                    exit_code: Some(0),
                    created_at: 1_766_000_000_000,
                })
                .unwrap();
            let conn = store_v4.conn.lock();
            conn.execute_batch("DROP TABLE agent_run_outcomes; PRAGMA user_version = 3;")
                .unwrap();
        }

        // Re-opening migrates v3 -> v4 without losing agent_audit_log rows
        let store = HistoryStore::open_at(path).unwrap();
        assert_eq!(store.user_version().unwrap(), 4);
        assert_eq!(
            store
                .query_audit_entries(Some("run_v3_seed"), None)
                .unwrap()
                .len(),
            1
        );

        let fake_gh = format!("ghp_{}", "A1B2C3D4E5F6".repeat(3));
        let first = AgentRunOutcomeRecord {
            run_id: "run-idemp".to_string(),
            session_id: "sess-1".to_string(),
            terminal_state: "failed".to_string(),
            terminal_reason: r#"{"reason":"execution_error","detail":"first"}"#.to_string(),
            terminal_error: Some(format!("boom {fake_gh}")),
            created_at: 100,
        };
        assert!(store.record_agent_run_outcome(&first).unwrap());

        // Second insert for same run_id is ignored and preserves the first terminal reason
        let second = AgentRunOutcomeRecord {
            run_id: "run-idemp".to_string(),
            session_id: "sess-1".to_string(),
            terminal_state: "cancelled".to_string(),
            terminal_reason: r#"{"reason":"user_cancelled"}"#.to_string(),
            terminal_error: Some("later overwrite attempt".to_string()),
            created_at: 200,
        };
        assert!(!store.record_agent_run_outcome(&second).unwrap());

        let loaded = store.get_agent_run_outcome("run-idemp").unwrap().unwrap();
        assert_eq!(loaded.terminal_state, "failed");
        assert_eq!(loaded.terminal_reason, first.terminal_reason);
        assert_eq!(loaded.created_at, 100);
        let err_text = loaded.terminal_error.unwrap();
        assert!(!err_text.contains(&fake_gh));
        assert!(err_text.contains("[REDACTED"));

        // Invalid terminal_state rejected by CHECK constraint
        let bad = AgentRunOutcomeRecord {
            run_id: "run-bad".to_string(),
            session_id: "sess-1".to_string(),
            terminal_state: "running".to_string(),
            terminal_reason: "invalid".to_string(),
            terminal_error: None,
            created_at: 300,
        };
        assert!(store.record_agent_run_outcome(&bad).is_err());
    }
}
