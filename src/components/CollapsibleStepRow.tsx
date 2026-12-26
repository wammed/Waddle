import React, { useState } from 'react';
import {
  ChevronDown,
  ChevronRight,
  Copy,
  Check,
  CornerDownLeft,
  Trash2,
  ShieldCheck,
  ShieldAlert,
  ShieldBan,
  AlertTriangle,
  Sparkles,
} from 'lucide-react';
import type { ExecutionRecord } from '../types';
import type { CommandPolicyEvaluation } from '../services/tauriApi';

export interface CollapsibleStepRowLabels {
  insert: string;
  insertBlocked: string;
  copy: string;
  copied: string;
  deleteLabel: string;
  cwd: string;
  origin: string;
  source: string;
  sourceLabels?: Partial<Record<string, string>>;
  sourceDescriptions?: Partial<Record<string, string>>;
  trust: string;
  duration: string;
  startedAt: string;
  output: string;
  noOutput: string;
  truncated: string;
  showMoreOutput: string;
  showLessOutput: string;
  policySafe: string;
  policyReview: string;
  policyBlock: string;
  policyEvaluating: string;
  inconsistent: string;
  relatedEvents: string;
  redactedInsertHint: string;
  noCommandText: string;
  diagnoseLabel?: string;
}

export interface CollapsibleStepRowProps {
  record: ExecutionRecord;
  isExpanded: boolean;
  onToggleExpand: (id: string) => void;
  policyEval?: CommandPolicyEvaluation | null;
  isEvaluatingPolicy?: boolean;
  onInsertCommand?: (command: string, record: ExecutionRecord) => void;
  onCopyCommand?: (command: string) => void;
  onDeleteRecord?: (id: string) => void;
  onDiagnoseRecord?: (record: ExecutionRecord) => void;
  relatedContext?: ExecutionRecord[];
  labels: CollapsibleStepRowLabels;
}

export function formatExecutionSource(
  source: string,
  labels: CollapsibleStepRowLabels
): { label: string; description?: string } {
  return {
    label: labels.sourceLabels?.[source] ?? source,
    description: labels.sourceDescriptions?.[source],
  };
}

/** Returns true for non-zero failed/interrupted records eligible for explicit user diagnosis. */
export function isWatchdogDiagnosableRecord(record: ExecutionRecord): boolean {
  if (record.inconsistent) return false;
  if (record.status !== 'failed' && record.status !== 'interrupted') return false;
  return record.exit_code !== 0;
}

const OUTPUT_PREVIEW_CHARS = 1200;

export function formatExecutionStatusBadge(record: ExecutionRecord): {
  label: string;
  tone: 'success' | 'error' | 'warn' | 'running' | 'unknown';
} {
  const code = record.exit_code;
  switch (record.status) {
    case 'completed':
      return {
        label: code !== null && code !== undefined ? `✓ ${code}` : '✓',
        tone: 'success',
      };
    case 'failed':
      return {
        label: code !== null && code !== undefined ? `✗ ${code}` : '✗ ?',
        tone: 'error',
      };
    case 'interrupted':
      return {
        label: code !== null && code !== undefined ? `INT ${code}` : 'INT',
        tone: 'warn',
      };
    case 'running':
      return { label: 'RUN', tone: 'running' };
    case 'pending':
      return { label: 'PEND', tone: 'unknown' };
    case 'unknown':
    default:
      return {
        label: code !== null && code !== undefined ? `? ${code}` : '?',
        tone: 'unknown',
      };
  }
}

export function formatExecutionDuration(
  startedAt?: number | null,
  finishedAt?: number | null
): string {
  if (
    startedAt === null ||
    startedAt === undefined ||
    finishedAt === null ||
    finishedAt === undefined ||
    finishedAt < startedAt
  ) {
    return '-';
  }
  const ms = finishedAt - startedAt;
  if (ms < 1000) return `${ms}ms`;
  if (ms < 60_000) return `${(ms / 1000).toFixed(1)}s`;
  const mins = Math.floor(ms / 60_000);
  const secs = Math.floor((ms % 60_000) / 1000);
  return `${mins}m ${secs}s`;
}

export function formatExecutionTimestamp(timestampMs?: number | null): string {
  if (timestampMs === null || timestampMs === undefined) {
    return '-';
  }
  try {
    return new Date(timestampMs).toLocaleTimeString([], {
      hour: '2-digit',
      minute: '2-digit',
      second: '2-digit',
    });
  } catch {
    return '-';
  }
}

export const CollapsibleStepRow: React.FC<CollapsibleStepRowProps> = ({
  record,
  isExpanded,
  onToggleExpand,
  policyEval,
  isEvaluatingPolicy = false,
  onInsertCommand,
  onCopyCommand,
  onDeleteRecord,
  onDiagnoseRecord,
  relatedContext = [],
  labels,
}) => {
  const [copied, setCopied] = useState(false);
  const [showFullStoredOutput, setShowFullStoredOutput] = useState(false);

  const displayCommand = record.masked_command || record.command || '';
  const sourceDisplay = formatExecutionSource(record.source, labels);
  const statusBadge = formatExecutionStatusBadge(record);
  const durationLabel = formatExecutionDuration(record.started_at, record.finished_at);
  const startedLabel = formatExecutionTimestamp(record.started_at);
  const isBlocked = policyEval?.action === 'Block';
  const isReview = policyEval?.action === 'Review';
  const containsRedacted = displayCommand.includes('[REDACTED_');

  const storedOutput = record.output || '';
  const isLongStoredOutput = storedOutput.length > OUTPUT_PREVIEW_CHARS;
  const visibleOutput =
    isLongStoredOutput && !showFullStoredOutput
      ? storedOutput.slice(-OUTPUT_PREVIEW_CHARS)
      : storedOutput;

  const handleCopy = (e: React.MouseEvent) => {
    e.stopPropagation();
    if (!displayCommand) return;
    onCopyCommand?.(displayCommand);
    setCopied(true);
    setTimeout(() => setCopied(false), 1800);
  };

  const renderPolicyBadge = () => {
    if (isEvaluatingPolicy) {
      return (
        <div className="policy-tier-banner history-policy-banner neutral">
          <span>{labels.policyEvaluating}</span>
        </div>
      );
    }
    if (!policyEval) return null;

    if (policyEval.action === 'Block') {
      return (
        <div
          className="policy-tier-banner history-policy-banner block"
          data-policy-action="Block"
          role="status"
        >
          <ShieldBan size={13} />
          <span>
            <strong>{labels.policyBlock}</strong> — {policyEval.reason}
          </span>
        </div>
      );
    }
    if (policyEval.action === 'Review') {
      return (
        <div
          className="policy-tier-banner history-policy-banner review"
          data-policy-action="Review"
          role="status"
        >
          <ShieldAlert size={13} />
          <span>
            <strong>{labels.policyReview}</strong> — {policyEval.reason}
          </span>
        </div>
      );
    }
    return (
      <div
        className="policy-tier-banner history-policy-banner safe"
        data-policy-action="Safe"
        role="status"
      >
        <ShieldCheck size={13} />
        <span>
          <strong>{labels.policySafe}</strong> — {policyEval.reason}
        </span>
      </div>
    );
  };

  return (
    <div
      className={`history-step-row ${isExpanded ? 'expanded' : ''}`}
      data-record-id={record.id}
    >
      <button
        type="button"
        className="history-step-summary"
        onClick={() => onToggleExpand(record.id)}
        aria-expanded={isExpanded}
        title={displayCommand || labels.noCommandText}
      >
        <span className="history-step-chevron">
          {isExpanded ? <ChevronDown size={13} /> : <ChevronRight size={13} />}
        </span>
        <span className={`history-status-badge ${statusBadge.tone}`}>
          {statusBadge.label}
        </span>
        <span className="history-step-cmd">
          {displayCommand || labels.noCommandText}
        </span>
        <span className="history-meta-chip" title={sourceDisplay.description}>
          {sourceDisplay.label}
        </span>
        <span className={`history-meta-chip trust-${record.trust}`}>{record.trust}</span>
        <span className="history-step-time">{durationLabel !== '-' ? durationLabel : startedLabel}</span>
      </button>

      {isExpanded && (
        <div className="history-step-details">
          <div className="history-detail-cmd-block">
            <pre className="history-step-full-cmd">
              {displayCommand || labels.noCommandText}
            </pre>
          </div>

          <div className="history-detail-grid">
            <div>
              <span className="history-detail-key">{labels.cwd}:</span>{' '}
              <span className="history-detail-val mono">{record.cwd || '-'}</span>
            </div>
            <div>
              <span className="history-detail-key">{labels.origin}:</span>{' '}
              <span className="history-detail-val">{record.command_origin}</span>
            </div>
            <div>
              <span className="history-detail-key">{labels.source}:</span>{' '}
              <span className="history-detail-val">
                {sourceDisplay.label}
                {sourceDisplay.description ? ` — ${sourceDisplay.description}` : ''}
              </span>
            </div>
            <div>
              <span className="history-detail-key">{labels.trust}:</span>{' '}
              <span className="history-detail-val">{record.trust}</span>
            </div>
            <div>
              <span className="history-detail-key">{labels.startedAt}:</span>{' '}
              <span className="history-detail-val">{startedLabel}</span>
            </div>
            <div>
              <span className="history-detail-key">{labels.duration}:</span>{' '}
              <span className="history-detail-val">{durationLabel}</span>
            </div>
          </div>

          {record.inconsistent && (
            <div className="history-inconsistent-note">
              <AlertTriangle size={12} />
              <span>
                {labels.inconsistent}
                {record.inconsistency_reason ? `: ${record.inconsistency_reason}` : ''}
              </span>
            </div>
          )}

          {(relatedContext.length > 0 || record.related_events.length > 0) && (
            <div className="history-related-section">
              <div className="history-section-label">{labels.relatedEvents}</div>
              {relatedContext.length > 0 && (
                <ul className="history-related-list">
                  {relatedContext.map((rel) => {
                    const relBadge = formatExecutionStatusBadge(rel);
                    const relCmd = rel.masked_command || rel.command || labels.noCommandText;
                    return (
                      <li key={rel.id} className="history-related-item">
                        <span className={`history-status-badge small ${relBadge.tone}`}>
                          {relBadge.label}
                        </span>
                        <span className="history-related-cmd">{relCmd}</span>
                      </li>
                    );
                  })}
                </ul>
              )}
              {record.related_events.length > 0 && (
                <div className="history-related-tags">
                  {record.related_events.map((ev, idx) => (
                    <span key={`${ev}-${idx}`} className="history-meta-chip">
                      {ev}
                    </span>
                  ))}
                </div>
              )}
            </div>
          )}

          <div className="history-output-section">
            <div className="history-section-label">
              <span>{labels.output}</span>
              {record.truncated && (
                <span className="history-meta-chip warn">{labels.truncated}</span>
              )}
            </div>
            {storedOutput ? (
              <>
                <pre className="history-step-output">{visibleOutput}</pre>
                {isLongStoredOutput && (
                  <button
                    type="button"
                    className="history-inline-link"
                    onClick={() => setShowFullStoredOutput((prev) => !prev)}
                  >
                    {showFullStoredOutput ? labels.showLessOutput : labels.showMoreOutput}
                  </button>
                )}
              </>
            ) : (
              <div className="history-empty-output">{labels.noOutput}</div>
            )}
          </div>

          {renderPolicyBadge()}

          {containsRedacted && !isBlocked && (
            <div className="history-redacted-hint">{labels.redactedInsertHint}</div>
          )}

          <div className="history-step-actions">
            <button
              type="button"
              className={`history-action-btn primary ${
                isBlocked ? 'blocked' : isReview ? 'review' : ''
              }`}
              disabled={!displayCommand || isBlocked || isEvaluatingPolicy}
              onClick={() => {
                if (!displayCommand || isBlocked) return;
                onInsertCommand?.(displayCommand, record);
              }}
              title={isBlocked ? labels.insertBlocked : labels.insert}
            >
              <CornerDownLeft size={12} />
              <span>{isBlocked ? labels.insertBlocked : labels.insert}</span>
            </button>

            <button
              type="button"
              className="history-action-btn"
              disabled={!displayCommand}
              onClick={handleCopy}
            >
              {copied ? <Check size={12} /> : <Copy size={12} />}
              <span>{copied ? labels.copied : labels.copy}</span>
            </button>

            {onDiagnoseRecord && isWatchdogDiagnosableRecord(record) && (
              <button
                type="button"
                className="history-action-btn"
                data-testid="history-explicit-diagnose-btn"
                onClick={() => onDiagnoseRecord(record)}
                title={labels.diagnoseLabel ?? 'Watchdog'}
              >
                <Sparkles size={12} />
                <span>{labels.diagnoseLabel ?? 'Watchdog'}</span>
              </button>
            )}

            {onDeleteRecord && (
              <button
                type="button"
                className="history-action-btn danger"
                onClick={() => onDeleteRecord(record.id)}
                title={labels.deleteLabel}
                aria-label={labels.deleteLabel}
              >
                <Trash2 size={12} />
              </button>
            )}
          </div>
        </div>
      )}
    </div>
  );
};
