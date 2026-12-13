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
use std::time::{SystemTime, UNIX_EPOCH};

const DEFAULT_QUERY_LIMIT: usize = 50;
const MAX_QUERY_LIMIT: usize = 500;
const DEFAULT_AUDIT_LIMIT: usize = 200;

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
        PRAGMA journal_mode = WAL;
        PRAGMA synchronous = NORMAL;
        PRAGMA foreign_keys = ON;
        PRAGMA busy_timeout = 5000;
        PRAGMA auto_vacuum = INCREMENTAL;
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
                approval_status IN ('auto', 'approved', 'denied', 'timeout', 'blocked')
            ),
            exit_code INTEGER,
            created_at INTEGER NOT NULL
        );

        CREATE INDEX IF NOT EXISTS idx_agent_audit_log_run
            ON agent_audit_log (run_id, step_index ASC);
        CREATE INDEX IF NOT EXISTS idx_agent_audit_log_created
            ON agent_audit_log (created_at DESC);

        PRAGMA user_version = 1;
        ",
    )
    .map_err(|e| format!("Failed to initialize SQLite history schema: {}", e))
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

/// Persistent SQLite WAL-backed store for command history and agent audit logs (`D-P0-07`).
pub struct HistoryStore {
    conn: Mutex<Connection>,
    db_path: Option<PathBuf>,
    recovered_from_corruption: bool,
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
        })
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

    /// Inserts an agent policy/approval/execution audit row (`D-P0-07`).
    /// Kept `pub(crate)` so untrusted UI callers cannot fabricate audit rows via IPC.
    #[allow(dead_code)]
    pub(crate) fn insert_audit_entry(&self, entry: &AgentAuditEntry) -> Result<(), String> {
        let sanitized_cmd = secret_masker::sanitize_command_for_history(&entry.command_masked);
        let conn = self.conn.lock();
        conn.execute(
            "
            INSERT INTO agent_audit_log (
                id, run_id, step_index, command_masked,
                policy_action, policy_reason, approval_status,
                exit_code, created_at
            ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)
            ",
            params![
                entry.id,
                entry.run_id,
                entry.step_index,
                sanitized_cmd.text,
                entry.policy_action,
                entry.policy_reason,
                entry.approval_status,
                entry.exit_code,
                entry.created_at,
            ],
        )
        .map_err(|_| "Failed to insert agent audit log entry".to_string())?;
        Ok(())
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

    pub fn clear_audit_log(&self) -> Result<usize, String> {
        let deleted = {
            let conn = self.conn.lock();
            let count = conn
                .execute("DELETE FROM agent_audit_log", [])
                .map_err(|e| format!("Failed to clear agent_audit_log: {}", e))?;
            if self.db_path.is_some() {
                conn.execute_batch("VACUUM;")
                    .map_err(|e| format!("Failed to VACUUM after clearing audit log: {}", e))?;
            }
            count
        };
        if let Some(ref path) = self.db_path {
            ensure_db_files_0600(path);
        }
        Ok(deleted)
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

        // Audit log can still be cleared explicitly
        assert_eq!(store.clear_audit_log().unwrap(), 1);
        assert_eq!(store.get_stats().unwrap().audit_records, 0);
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
}
