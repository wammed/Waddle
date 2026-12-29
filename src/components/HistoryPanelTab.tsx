import React, { useCallback, useEffect, useMemo, useRef, useState } from 'react';
import {
  Search,
  RefreshCw,
  Trash2,
  ShieldCheck,
  ShieldAlert,
  ShieldBan,
  Info,
  Database,
  ChevronLeft,
  ChevronRight,
  ChevronDown,
  AlertTriangle,
  Activity,
  FileCode,
  History as HistoryIcon,
} from 'lucide-react';
import { TauriApi, type CommandPolicyEvaluation } from '../services/tauriApi';
import { useI18n } from '../i18n';
import type {
  AgentAuditEntry,
  CommandState,
  ExecutionRecord,
  HistoryStats,
  WatchdogAuditEntry,
} from '../types';
import { CollapsibleStepRow, formatExecutionTimestamp } from './CollapsibleStepRow';
import { extractFileLineReferences } from '../services/editorLineJump';

export type HistorySubView = 'commands' | 'audit' | 'watchdog';
export type HistoryStatusFilter = 'all' | 'completed' | 'failed' | 'interrupted' | 'unknown';

export const HISTORY_PAGE_SIZE = 50;

// Authoritative event_kind values from watchdog_audit_log SQLite CHECK constraint
// (src-tauri/src/history_store.rs) and runtime emitters (src-tauri/src/watchdog/runtime.rs).
export const WATCHDOG_DIAGNOSIS_EVENT_KINDS = new Set<string>([
  'diagnosis_requested',
  'diagnosis_completed',
  'diagnosis_failed',
]);

export function isWatchdogDiagnosisEvent(eventKind: string): boolean {
  return WATCHDOG_DIAGNOSIS_EVENT_KINDS.has(eventKind);
}

export function getWatchdogEventTone(
  eventKind: string
): 'active' | 'safe' | 'block' | 'review' | 'neutral' {
  switch (eventKind) {
    case 'diagnosis_requested':
      return 'active';
    case 'diagnosis_completed':
      return 'safe';
    case 'diagnosis_failed':
      return 'block';
    case 'duplicates_suppressed':
      return 'review';
    default:
      return 'neutral';
  }
}

export interface WatchdogAuditEntryViewLabels {
  diagnosisCardBadge: string;
  suppressedCount: (count: number) => string;
  firstSeen: string;
  lastSeen: string;
  detail: string;
  requestId: string;
  clusterId: string;
  sessionId: string;
  openInEditor?: (target: string) => string;
}

export const WatchdogAuditEntryView: React.FC<{
  entry: WatchdogAuditEntry;
  isExpanded: boolean;
  onToggleExpand: (id: string) => void;
  labels: WatchdogAuditEntryViewLabels;
  cwd?: string;
  onOpenFile?: (filePath: string, line?: number) => void;
}> = ({ entry, isExpanded, onToggleExpand, labels, cwd, onOpenFile }) => {
  const tone = getWatchdogEventTone(entry.event_kind);
  const isDiagnosis = isWatchdogDiagnosisEvent(entry.event_kind);
  const isSuppressed = entry.event_kind === 'duplicates_suppressed';
  const exitText =
    entry.exit_code !== null && entry.exit_code !== undefined ? `exit ${entry.exit_code}` : null;

  if (isDiagnosis) {
    return (
      <div
        className={`watchdog-diagnosis-card tone-${tone}`}
        data-testid="watchdog-diagnosis-card"
        data-watchdog-audit-id={entry.id}
        data-event-kind={entry.event_kind}
      >
        <div className="watchdog-card-header">
          <div className="watchdog-card-badges">
            <span className={`watchdog-event-badge tone-${tone}`}>
              <Activity size={11} />
              <span>{labels.diagnosisCardBadge}</span>
            </span>
            <span className="history-meta-chip">{entry.event_kind}</span>
            <span className="history-meta-chip">{entry.classification}</span>
            {entry.trigger && <span className="history-meta-chip">{entry.trigger}</span>}
          </div>
          <span className="history-step-time">
            {exitText ? `${exitText} · ` : ''}
            {formatExecutionTimestamp(entry.created_at)}
          </span>
        </div>

        {entry.command_masked && (
          <pre className="history-step-full-cmd">{entry.command_masked}</pre>
        )}

        {entry.detail && (
          <div className="watchdog-card-detail">
            <strong>{labels.detail}:</strong> {entry.detail}
          </div>
        )}

        {onOpenFile && labels.openInEditor && (() => {
          const refs = extractFileLineReferences(entry.detail, cwd);
          if (refs.length === 0) return null;
          return (
            <div className="editor-line-jump-links" data-testid="watchdog-jump-links">
              {refs.map((ref) => (
                <button
                  key={`${ref.resolvedPath}:${ref.line}`}
                  type="button"
                  className="editor-line-jump-btn"
                  data-testid="editor-line-jump-btn"
                  title={`${ref.resolvedPath}:${ref.line}`}
                  onClick={() => onOpenFile(ref.resolvedPath, ref.line)}
                >
                  <FileCode size={11} />
                  <span>{labels.openInEditor!(ref.displayLabel)}</span>
                </button>
              ))}
            </div>
          );
        })()}

        <button
          type="button"
          className="watchdog-expand-btn"
          aria-expanded={isExpanded}
          onClick={() => onToggleExpand(entry.id)}
        >
          {isExpanded ? <ChevronDown size={12} /> : <ChevronRight size={12} />}
          <span>
            {labels.requestId} / {labels.clusterId} / {labels.sessionId}
          </span>
        </button>

        {isExpanded && (
          <div className="watchdog-entry-meta-grid">
            <div>
              <strong>{labels.sessionId}:</strong> <code>{entry.session_id}</code>
            </div>
            {entry.request_id && (
              <div>
                <strong>{labels.requestId}:</strong> <code>{entry.request_id}</code>
              </div>
            )}
            {entry.cluster_id && (
              <div>
                <strong>{labels.clusterId}:</strong> <code>{entry.cluster_id}</code>
              </div>
            )}
          </div>
        )}
      </div>
    );
  }

  return (
    <div
      className="history-step-row watchdog-audit-row"
      data-testid="watchdog-audit-row"
      data-watchdog-audit-id={entry.id}
      data-event-kind={entry.event_kind}
    >
      <button
        type="button"
        className="history-step-summary watchdog-row-summary"
        aria-expanded={isExpanded}
        onClick={() => onToggleExpand(entry.id)}
      >
        {isExpanded ? <ChevronDown size={12} /> : <ChevronRight size={12} />}
        <span className={`watchdog-event-badge tone-${tone}`}>{entry.event_kind}</span>
        <span className="history-meta-chip">{entry.classification}</span>
        {entry.trigger && <span className="history-meta-chip">{entry.trigger}</span>}
        {exitText && <span className="history-meta-chip">{exitText}</span>}
        <span className="watchdog-row-cmd">{entry.command_masked || '—'}</span>
        <span className="history-step-time">{formatExecutionTimestamp(entry.created_at)}</span>
      </button>

      {isSuppressed && (
        <div className="watchdog-suppressed-meta" data-testid="watchdog-suppressed-meta">
          <span className="watchdog-suppressed-count">
            {labels.suppressedCount(entry.suppressed_count)}
          </span>
          {entry.first_seen_at !== null && entry.first_seen_at !== undefined && (
            <span>
              {labels.firstSeen}: {formatExecutionTimestamp(entry.first_seen_at)}
            </span>
          )}
          {entry.last_seen_at !== null && entry.last_seen_at !== undefined && (
            <span>
              {labels.lastSeen}: {formatExecutionTimestamp(entry.last_seen_at)}
            </span>
          )}
        </div>
      )}

      {isExpanded && (
        <div className="watchdog-entry-detail">
          {entry.command_masked && (
            <pre className="history-step-full-cmd">{entry.command_masked}</pre>
          )}
          {entry.detail && (
            <div className="watchdog-card-detail">
              <strong>{labels.detail}:</strong> {entry.detail}
            </div>
          )}
          <div className="watchdog-entry-meta-grid">
            <div>
              <strong>{labels.sessionId}:</strong> <code>{entry.session_id}</code>
            </div>
            {entry.request_id && (
              <div>
                <strong>{labels.requestId}:</strong> <code>{entry.request_id}</code>
              </div>
            )}
            {entry.cluster_id && (
              <div>
                <strong>{labels.clusterId}:</strong> <code>{entry.cluster_id}</code>
              </div>
            )}
          </div>
        </div>
      )}
    </div>
  );
};

export interface HistoryPanelTabProps {
  activeSessionId?: string;
  cwd?: string;
  onInsertCommand: (command: string) => void;
  onDiagnoseRecord?: (record: ExecutionRecord) => void;
  onOpenFile?: (filePath: string, line?: number) => void;
  initialSubView?: HistorySubView;
  initialRecords?: ExecutionRecord[];
  initialAuditEntries?: AgentAuditEntry[];
  initialWatchdogEntries?: WatchdogAuditEntry[];
}

type ConfirmAction =
  | { type: 'before'; ageMs: number; label: string }
  | { type: 'clearAll' }
  | null;

export type StatusNoticeTone = 'safe' | 'review' | 'block' | 'neutral';

export interface HistoryStatusNotice {
  tone: StatusNoticeTone;
  title?: string;
  message: string;
}

export const HistoryStatusNoticeBanner: React.FC<{
  notice: HistoryStatusNotice;
  onDismiss: () => void;
}> = ({ notice, onDismiss }) => {
  const { t } = useI18n();
  const Icon =
    notice.tone === 'review'
      ? ShieldAlert
      : notice.tone === 'block'
        ? ShieldBan
        : notice.tone === 'safe'
          ? ShieldCheck
          : Info;

  return (
    <div
      className={`policy-tier-banner history-status-notice ${notice.tone}`}
      data-policy-action={notice.tone}
      role="status"
    >
      <div className="history-status-notice-body">
        <Icon size={15} className="history-status-notice-icon" />
        <span className="history-status-notice-text">
          {notice.title && (
            <>
              <strong className="history-status-notice-title">{notice.title}</strong>{' '}
            </>
          )}
          {notice.message}
        </span>
      </div>
      <button
        type="button"
        className="history-status-notice-close"
        onClick={onDismiss}
        aria-label={t.copilot.history.dismissNotification}
      >
        ×
      </button>
    </div>
  );
};

export function formatDbSize(bytes: number): string {
  if (!Number.isFinite(bytes) || bytes <= 0) return '0 B';
  if (bytes < 1024) return `${bytes} B`;
  if (bytes < 1024 * 1024) return `${(bytes / 1024).toFixed(1)} KB`;
  return `${(bytes / (1024 * 1024)).toFixed(2)} MB`;
}

/**
 * Derive up to 2 neighboring intra-session records strictly from already-loaded rows
 * (no extra queries or re-execution).
 */
export function getIntraSessionRelated(
  target: ExecutionRecord,
  loadedRecords: ExecutionRecord[]
): ExecutionRecord[] {
  if (!target.session_id) return [];
  const sameSession = loadedRecords.filter((r) => r.session_id === target.session_id);
  const idx = sameSession.findIndex((r) => r.id === target.id);
  if (idx === -1) return [];
  const neighbors: ExecutionRecord[] = [];
  if (idx > 0) neighbors.push(sameSession[idx - 1]);
  if (idx + 1 < sameSession.length) neighbors.push(sameSession[idx + 1]);
  return neighbors;
}

/**
 * Strip embedded CR/LF from historical command strings so inserting into PTY
 * input never triggers accidental execution before the user presses Enter.
 */
export function sanitizeCommandForInput(command: string): string {
  return command.replace(/[\r\n]+/g, ' ').trim();
}

/**
 * Evaluate CommandPolicy strictly before calling onInsertCommand.
 * Never allows direct execution; blocks insertion when action === 'Block' or evaluation throws.
 */
export async function evaluateBeforeInsert(
  command: string,
  evaluateFn: (cmd: string) => Promise<CommandPolicyEvaluation> = TauriApi.evaluateCommandPolicy
): Promise<{ allowed: boolean; sanitizedCommand: string; evaluation: CommandPolicyEvaluation }> {
  const sanitized = sanitizeCommandForInput(command);
  if (!sanitized) {
    return {
      allowed: false,
      sanitizedCommand: '',
      evaluation: { action: 'Block', reason: 'Empty command cannot be inserted.' },
    };
  }
  try {
    const evaluation = await evaluateFn(sanitized);
    return {
      allowed: evaluation.action !== 'Block',
      sanitizedCommand: sanitized,
      evaluation,
    };
  } catch {
    return {
      allowed: false,
      sanitizedCommand: sanitized,
      evaluation: {
        action: 'Block',
        reason: 'Command policy evaluation failed; insertion blocked.',
      },
    };
  }
}

export const HistoryPanelTab: React.FC<HistoryPanelTabProps> = ({
  activeSessionId,
  cwd,
  onInsertCommand,
  onDiagnoseRecord,
  onOpenFile,
  initialSubView = 'commands',
  initialRecords,
  initialAuditEntries,
  initialWatchdogEntries,
}) => {
  const { t } = useI18n();
  const h = t.copilot.history;

  const [subView, setSubView] = useState<HistorySubView>(initialSubView);
  const [searchQuery, setSearchQuery] = useState('');
  const [debouncedSearch, setDebouncedSearch] = useState('');
  const [statusFilter, setStatusFilter] = useState<HistoryStatusFilter>('all');
  const [sessionFilter, setSessionFilter] = useState<string>('all');
  const [page, setPage] = useState(0);

  const [records, setRecords] = useState<ExecutionRecord[]>(initialRecords ?? []);
  const [totalCount, setTotalCount] = useState(initialRecords?.length ?? 0);
  const [hasMore, setHasMore] = useState(false);
  const [knownSessions, setKnownSessions] = useState<string[]>(() => {
    const next = new Set<string>();
    if (activeSessionId) next.add(activeSessionId);
    if (initialRecords) {
      for (const r of initialRecords) {
        if (r.session_id) next.add(r.session_id);
      }
    }
    return Array.from(next);
  });
  const skipInitialCommandLoadRef = useRef(initialRecords !== undefined);

  const [auditEntries, setAuditEntries] = useState<AgentAuditEntry[]>(
    initialAuditEntries ?? []
  );
  const [watchdogAuditEntries, setWatchdogAuditEntries] = useState<WatchdogAuditEntry[]>(
    initialWatchdogEntries ?? []
  );
  const [expandedWatchdogIds, setExpandedWatchdogIds] = useState<Record<string, boolean>>({});
  const [stats, setStats] = useState<HistoryStats | null>(null);
  const [isLoading, setIsLoading] = useState(false);

  const [expandedIds, setExpandedIds] = useState<Record<string, boolean>>({});
  const [policyById, setPolicyById] = useState<Record<string, CommandPolicyEvaluation>>({});
  const [evaluatingById, setEvaluatingById] = useState<Record<string, boolean>>({});

  const [deleteAgePreset, setDeleteAgePreset] = useState<'24h' | '7d' | '30d'>('7d');
  const [confirmAction, setConfirmAction] = useState<ConfirmAction>(null);
  const [statusNotice, setStatusNotice] = useState<HistoryStatusNotice | null>(null);

  const searchTimerRef = useRef<ReturnType<typeof setTimeout> | null>(null);

  useEffect(() => {
    if (searchTimerRef.current) clearTimeout(searchTimerRef.current);
    searchTimerRef.current = setTimeout(() => {
      setDebouncedSearch(searchQuery.trim());
      setPage(0);
    }, 150);
    return () => {
      if (searchTimerRef.current) clearTimeout(searchTimerRef.current);
    };
  }, [searchQuery]);

  const effectiveSessionId = useMemo(() => {
    if (sessionFilter === 'all') return undefined;
    if (sessionFilter === 'current') return activeSessionId || undefined;
    return sessionFilter;
  }, [sessionFilter, activeSessionId]);

  const loadCommandHistory = useCallback(async () => {
    setIsLoading(true);
    try {
      const statusParam: CommandState | undefined =
        statusFilter === 'all' ? undefined : statusFilter;
      const [queryRes, statsRes] = await Promise.all([
        TauriApi.historyQueryRecords({
          session_id: effectiveSessionId,
          status: statusParam,
          search: debouncedSearch || undefined,
          limit: HISTORY_PAGE_SIZE,
          offset: page * HISTORY_PAGE_SIZE,
        }),
        TauriApi.historyGetStats(),
      ]);
      setRecords(queryRes.records);
      setTotalCount(queryRes.total_count);
      setHasMore(queryRes.has_more);
      setStats(statsRes);
      setKnownSessions((prev) => {
        const next = new Set(prev);
        if (activeSessionId) next.add(activeSessionId);
        for (const r of queryRes.records) {
          if (r.session_id) next.add(r.session_id);
        }
        return Array.from(next);
      });
    } catch {
      // Keep UI stable if backend query fails temporarily
    } finally {
      setIsLoading(false);
    }
  }, [effectiveSessionId, statusFilter, debouncedSearch, page, activeSessionId]);

  const loadAuditLog = useCallback(async () => {
    setIsLoading(true);
    try {
      const [entries, statsRes] = await Promise.all([
        TauriApi.historyQueryAuditLog(undefined, HISTORY_PAGE_SIZE),
        TauriApi.historyGetStats(),
      ]);
      setAuditEntries(entries);
      setStats(statsRes);
    } catch {
      // Keep UI stable
    } finally {
      setIsLoading(false);
    }
  }, []);

  const loadWatchdogAuditLog = useCallback(async () => {
    setIsLoading(true);
    try {
      const entries = await TauriApi.historyQueryWatchdogAuditLog(undefined, HISTORY_PAGE_SIZE);
      setWatchdogAuditEntries(entries);
    } catch {
      // Keep UI stable
    } finally {
      setIsLoading(false);
    }
  }, []);

  const refreshActiveView = useCallback(() => {
    if (subView === 'commands') {
      void loadCommandHistory();
    } else if (subView === 'audit') {
      void loadAuditLog();
    } else {
      void loadWatchdogAuditLog();
    }
  }, [subView, loadCommandHistory, loadAuditLog, loadWatchdogAuditLog]);

  useEffect(() => {
    if (subView === 'commands' && skipInitialCommandLoadRef.current) {
      skipInitialCommandLoadRef.current = false;
      return;
    }
    refreshActiveView();
  }, [subView, refreshActiveView]);

  useEffect(() => {
    if (typeof window === 'undefined') return;
    const onHistoryUpdated = () => {
      refreshActiveView();
    };
    window.addEventListener('waddle-history-updated', onHistoryUpdated);
    return () => window.removeEventListener('waddle-history-updated', onHistoryUpdated);
  }, [refreshActiveView]);

  const handleToggleExpand = useCallback(
    async (recordId: string) => {
      const nextOpen = !expandedIds[recordId];
      setExpandedIds((prev) => ({ ...prev, [recordId]: nextOpen }));
      if (!nextOpen) return;

      const target = records.find((r) => r.id === recordId);
      const cmd = target?.masked_command || target?.command || '';
      if (!cmd.trim() || policyById[recordId]) return;

      setEvaluatingById((prev) => ({ ...prev, [recordId]: true }));
      try {
        const result = await TauriApi.evaluateCommandPolicy(cmd);
        setPolicyById((prev) => ({ ...prev, [recordId]: result }));
      } catch {
        setPolicyById((prev) => ({
          ...prev,
          [recordId]: { action: 'Block', reason: h.policyEvalError },
        }));
      } finally {
        setEvaluatingById((prev) => ({ ...prev, [recordId]: false }));
      }
    },
    [expandedIds, records, policyById, h.policyEvalError]
  );

  const handleInsert = useCallback(
    async (command: string, record: ExecutionRecord) => {
      setEvaluatingById((prev) => ({ ...prev, [record.id]: true }));
      const { allowed, sanitizedCommand, evaluation } = await evaluateBeforeInsert(command);
      setEvaluatingById((prev) => ({ ...prev, [record.id]: false }));
      setPolicyById((prev) => ({ ...prev, [record.id]: evaluation }));

      if (!allowed) {
        setStatusNotice({
          tone: 'block',
          title: h.policyBlock,
          message: evaluation.reason,
        });
        return;
      }

      onInsertCommand(sanitizedCommand);
      setStatusNotice(
        evaluation.action === 'Review'
          ? {
              tone: 'review',
              title: h.policyReview,
              message: `${h.insertedReviewNotice} (${evaluation.reason})`,
            }
          : {
              tone: 'safe',
              title: h.policySafe,
              message: h.insertedNotice,
            }
      );
    },
    [
      onInsertCommand,
      h.policyBlock,
      h.policyReview,
      h.policySafe,
      h.insertedReviewNotice,
      h.insertedNotice,
    ]
  );

  const handleCopy = useCallback((command: string) => {
    if (typeof navigator !== 'undefined' && navigator.clipboard?.writeText) {
      void navigator.clipboard.writeText(command);
    }
  }, []);

  const handleDeleteRecord = useCallback(
    async (id: string) => {
      await TauriApi.historyDeleteRecord(id);
      await loadCommandHistory();
    },
    [loadCommandHistory]
  );

  const handleDiagnoseRecord = useCallback(
    (record: ExecutionRecord) => {
      if (onDiagnoseRecord) {
        onDiagnoseRecord(record);
        return;
      }
      if (typeof window !== 'undefined') {
        window.dispatchEvent(
          new CustomEvent('waddle-watchdog-diagnose', { detail: { record } })
        );
      }
    },
    [onDiagnoseRecord]
  );

  const requestDeleteBefore = () => {
    const presetMap = {
      '24h': { ageMs: 24 * 60 * 60 * 1000, label: h.age24h },
      '7d': { ageMs: 7 * 24 * 60 * 60 * 1000, label: h.age7d },
      '30d': { ageMs: 30 * 24 * 60 * 60 * 1000, label: h.age30d },
    };
    const chosen = presetMap[deleteAgePreset];
    setConfirmAction({ type: 'before', ageMs: chosen.ageMs, label: chosen.label });
  };

  const executeConfirmedDelete = async () => {
    if (!confirmAction) return;
    const action = confirmAction;
    setConfirmAction(null);

    if (action.type === 'before') {
      const deleted = await TauriApi.historyDeleteBefore(Date.now() - action.ageMs);
      setStatusNotice({ tone: 'neutral', message: h.deletedCountNotice(deleted) });
    } else {
      const deleted = await TauriApi.historyClearRecords();
      setStatusNotice({ tone: 'neutral', message: h.deletedCountNotice(deleted) });
    }
    setPage(0);
    await loadCommandHistory();
  };

  const rowLabels = useMemo(
    () => ({
      insert: h.insert,
      insertBlocked: h.insertBlocked,
      copy: h.copy,
      copied: h.copied,
      deleteLabel: h.deleteRow,
      cwd: h.cwd,
      origin: h.origin,
      source: h.source,
      sourceLabels: h.sourceLabels,
      sourceDescriptions: h.sourceDescriptions,
      trust: h.trust,
      duration: h.duration,
      startedAt: h.startedAt,
      output: h.output,
      noOutput: h.noOutput,
      truncated: h.truncated,
      showMoreOutput: h.showMoreOutput,
      showLessOutput: h.showLessOutput,
      policySafe: h.policySafe,
      policyReview: h.policyReview,
      policyBlock: h.policyBlock,
      policyEvaluating: h.policyEvaluating,
      inconsistent: h.inconsistent,
      relatedEvents: h.relatedEvents,
      redactedInsertHint: h.redactedInsertHint,
      noCommandText: h.noCommandText,
      diagnoseLabel: t.errorBanner.investigateBtn,
    }),
    [h, t.errorBanner.investigateBtn]
  );

  const startIndex = totalCount === 0 ? 0 : page * HISTORY_PAGE_SIZE + 1;
  const endIndex = Math.min(totalCount, page * HISTORY_PAGE_SIZE + records.length);

  return (
    <div className="history-panel-tab">
      {/* Sub-view Switcher: Command History vs Agent Audit Log */}
      <div className="history-subview-bar" role="tablist" aria-label={h.subViewLabel}>
        <button
          type="button"
          role="tab"
          aria-selected={subView === 'commands'}
          className={`history-subview-btn ${subView === 'commands' ? 'active' : ''}`}
          onClick={() => setSubView('commands')}
        >
          <HistoryIcon size={13} />
          <span>{h.commandHistoryTab}</span>
        </button>
        <button
          type="button"
          role="tab"
          aria-selected={subView === 'audit'}
          className={`history-subview-btn ${subView === 'audit' ? 'active' : ''}`}
          onClick={() => setSubView('audit')}
        >
          <ShieldCheck size={13} />
          <span>{h.auditLogTab}</span>
          {stats ? <span className="history-count-pill">{stats.audit_records}</span> : null}
        </button>
        <button
          type="button"
          role="tab"
          aria-selected={subView === 'watchdog'}
          data-subview="watchdog"
          className={`history-subview-btn ${subView === 'watchdog' ? 'active' : ''}`}
          onClick={() => setSubView('watchdog')}
        >
          <Activity size={13} />
          <span>{h.watchdogAuditTab}</span>
        </button>
        <button
          type="button"
          className="icon-btn-sm"
          onClick={refreshActiveView}
          title={h.refresh}
          aria-label={h.refresh}
          style={{ marginLeft: 'auto' }}
        >
          <RefreshCw size={13} className={isLoading ? 'spin' : ''} />
        </button>
      </div>

      {stats?.recovered_from_corruption && (
        <div className="history-corruption-banner" role="alert">
          <AlertTriangle size={13} />
          <span>{h.corruptionRecoveredNotice}</span>
        </div>
      )}

      {statusNotice && (
        <HistoryStatusNoticeBanner
          notice={statusNotice}
          onDismiss={() => setStatusNotice(null)}
        />
      )}

      {subView === 'commands' ? (
        <>
          {/* Filters */}
          <div className="history-filters">
            <div className="history-search-box">
              <Search size={13} />
              <input
                type="text"
                value={searchQuery}
                onChange={(e) => setSearchQuery(e.target.value)}
                placeholder={h.searchPlaceholder}
                aria-label={h.searchPlaceholder}
              />
            </div>

            <div className="history-filter-row">
              <select
                className="history-select"
                value={statusFilter}
                aria-label={h.statusFilterLabel}
                onChange={(e) => {
                  setStatusFilter(e.target.value as HistoryStatusFilter);
                  setPage(0);
                }}
              >
                <option value="all">{h.statusAll}</option>
                <option value="completed">{h.statusCompleted}</option>
                <option value="failed">{h.statusFailed}</option>
                <option value="interrupted">{h.statusInterrupted}</option>
                <option value="unknown">{h.statusUnknown}</option>
              </select>

              <select
                className="history-select"
                value={sessionFilter}
                aria-label={h.sessionFilterLabel}
                onChange={(e) => {
                  setSessionFilter(e.target.value);
                  setPage(0);
                }}
              >
                <option value="all">{h.sessionAll}</option>
                {activeSessionId && (
                  <option value="current">{h.sessionCurrent}</option>
                )}
                {knownSessions
                  .filter((sid) => sid !== activeSessionId)
                  .map((sid) => (
                    <option key={sid} value={sid}>
                      {sid.slice(0, 12)}
                    </option>
                  ))}
              </select>
            </div>
          </div>

          {/* Deletion Controls (Command History ONLY; Agent Audit Log excluded) */}
          <div className="history-manage-bar">
            <div className="history-manage-group">
              <select
                className="history-select compact"
                value={deleteAgePreset}
                aria-label={h.deleteBeforeLabel}
                onChange={(e) => setDeleteAgePreset(e.target.value as '24h' | '7d' | '30d')}
              >
                <option value="24h">{h.age24h}</option>
                <option value="7d">{h.age7d}</option>
                <option value="30d">{h.age30d}</option>
              </select>
              <button
                type="button"
                className="history-action-btn"
                onClick={requestDeleteBefore}
              >
                <Trash2 size={12} />
                <span>{h.deleteOlderBtn}</span>
              </button>
            </div>
            <button
              type="button"
              className="history-action-btn danger"
              onClick={() => setConfirmAction({ type: 'clearAll' })}
              disabled={totalCount === 0}
            >
              <Trash2 size={12} />
              <span>{h.clearAllBtn}</span>
            </button>
          </div>

          {/* Confirmation Dialog */}
          {confirmAction && (
            <div className="history-confirm-dialog" role="dialog" aria-modal="false">
              <div className="history-confirm-msg">
                <AlertTriangle size={14} />
                <span>
                  {confirmAction.type === 'before'
                    ? h.confirmDeleteBefore(confirmAction.label)
                    : h.confirmClearAll}
                </span>
              </div>
              <div className="history-confirm-note">{h.auditPreservedNote}</div>
              <div className="history-confirm-actions">
                <button
                  type="button"
                  className="history-action-btn"
                  onClick={() => setConfirmAction(null)}
                >
                  {h.cancel}
                </button>
                <button
                  type="button"
                  className="history-action-btn danger"
                  onClick={executeConfirmedDelete}
                >
                  {h.confirmDelete}
                </button>
              </div>
            </div>
          )}

          {/* Records List */}
          <div className="history-list-container">
            {records.length === 0 ? (
              <div className="history-empty-state">
                {isLoading ? h.loading : h.emptyHistory}
              </div>
            ) : (
              records.map((rec) => (
                <CollapsibleStepRow
                  key={rec.id}
                  record={rec}
                  isExpanded={Boolean(expandedIds[rec.id])}
                  onToggleExpand={handleToggleExpand}
                  policyEval={policyById[rec.id] || null}
                  isEvaluatingPolicy={Boolean(evaluatingById[rec.id])}
                  onInsertCommand={handleInsert}
                  onCopyCommand={handleCopy}
                  onDeleteRecord={handleDeleteRecord}
                  onDiagnoseRecord={handleDiagnoseRecord}
                  relatedContext={
                    expandedIds[rec.id] ? getIntraSessionRelated(rec, records) : []
                  }
                  labels={rowLabels}
                />
              ))
            )}
          </div>

          {/* Pagination & Stats Footer */}
          <div className="history-footer">
            <div className="history-pagination">
              <button
                type="button"
                className="icon-btn-sm"
                disabled={page === 0}
                onClick={() => setPage((p) => Math.max(0, p - 1))}
                aria-label={h.prevPage}
              >
                <ChevronLeft size={13} />
              </button>
              <span className="history-page-info">
                {totalCount > 0 ? `${startIndex}–${endIndex} / ${totalCount}` : '0 / 0'}
              </span>
              <button
                type="button"
                className="icon-btn-sm"
                disabled={!hasMore}
                onClick={() => setPage((p) => p + 1)}
                aria-label={h.nextPage}
              >
                <ChevronRight size={13} />
              </button>
            </div>
            {stats && (
              <div className="history-stats-badge" title={h.dbStatsTooltip}>
                <Database size={11} />
                <span>{formatDbSize(stats.db_size_bytes)}</span>
              </div>
            )}
          </div>
        </>
      ) : subView === 'audit' ? (
        /* Separate Agent Audit Log View (never mixed with regular history or watchdog audit) */
        <div className="history-audit-container">
          <div className="history-audit-header-note">{h.auditLogReadOnlyNote}</div>
          <div className="history-list-container">
            {auditEntries.length === 0 ? (
              <div className="history-empty-state">
                {isLoading ? h.loading : h.emptyAuditLog}
              </div>
            ) : (
              auditEntries.map((entry) => (
                <div key={entry.id} className="history-audit-row" data-audit-id={entry.id}>
                  <div className="history-audit-top">
                    <span className={`history-meta-chip policy-${entry.policy_action.toLowerCase()}`}>
                      {entry.policy_action}
                    </span>
                    <span className="history-meta-chip">{entry.approval_status}</span>
                    <span className="history-step-time">
                      #{entry.step_index} · {formatExecutionTimestamp(entry.created_at)}
                    </span>
                  </div>
                  <pre className="history-step-full-cmd">{entry.command_masked}</pre>
                  <div className="history-audit-reason">
                    {entry.policy_reason}
                    {entry.exit_code !== null && entry.exit_code !== undefined
                      ? ` · exit ${entry.exit_code}`
                      : ''}
                  </div>
                </div>
              ))
            )}
          </div>
        </div>
      ) : (
        /* Separate Read-Only Watchdog Audit Sub-view (never mixed with Agent Audit Log) */
        <div className="history-audit-container" data-testid="watchdog-audit-view">
          <div className="history-audit-header-note">{h.watchdogAuditReadOnlyNote}</div>
          <div className="history-list-container">
            {watchdogAuditEntries.length === 0 ? (
              <div className="history-empty-state">
                {isLoading ? h.loading : h.emptyWatchdogAudit}
              </div>
            ) : (
              watchdogAuditEntries.map((entry) => (
                <WatchdogAuditEntryView
                  key={entry.id}
                  entry={entry}
                  isExpanded={Boolean(expandedWatchdogIds[entry.id])}
                  onToggleExpand={(id) =>
                    setExpandedWatchdogIds((prev) => ({ ...prev, [id]: !prev[id] }))
                  }
                  labels={{
                    diagnosisCardBadge: h.watchdogDiagnosisCardBadge,
                    suppressedCount: h.watchdogSuppressedCount,
                    firstSeen: h.watchdogFirstSeen,
                    lastSeen: h.watchdogLastSeen,
                    detail: h.watchdogDetail,
                    requestId: h.watchdogRequestId,
                    clusterId: h.watchdogClusterId,
                    sessionId: h.watchdogSessionId,
                    openInEditor: t.copilot.openInEditor,
                  }}
                  cwd={cwd}
                  onOpenFile={onOpenFile}
                />
              ))
            )}
          </div>
        </div>
      )}
    </div>
  );
};
