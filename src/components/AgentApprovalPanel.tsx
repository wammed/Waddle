import React, { useCallback, useEffect, useRef, useState } from 'react';
import {
  Bot,
  CheckCircle2,
  Clock,
  RefreshCw,
  ShieldAlert,
  ShieldBan,
  XCircle,
} from 'lucide-react';
import { useI18n } from '../i18n';
import {
  approveSingleStepViaIpc,
  canShowPerStepDecisionButtons,
  denySingleStepViaIpc,
} from '../services/agentApprovalState';
import { TauriApi } from '../services/tauriApi';
import type {
  AgentApprovalSnapshot,
  AgentBlockedDisplayNotice,
  ApprovalDisplayInfo,
  ApprovalState,
} from '../types';

export interface AgentApprovalPanelProps {
  cwd: string;
  activeSessionId?: string;
  initialSnapshot?: AgentApprovalSnapshot;
  onSnapshotChange?: (snapshot: AgentApprovalSnapshot) => void;
  /** Monotonic signal incremented when the active run transitions into `awaiting_approval`. */
  refreshTrigger?: number;
  /** Currently active Agent run ID for display scoping when `resetApprovalsOnRunStart` is enabled. */
  currentRunId?: string | null;
  /** Mirrors `ai.agent_reset_approvals_on_run_start` (defaults to true). */
  resetApprovalsOnRunStart?: boolean;
  /** Mirrors `ai.agent_allow_file_creation` (read-only display; defaults to false). */
  allowFileCreation?: boolean;
  /** Mirrors `ai.agent_allow_tee` (read-only display; defaults to false). */
  allowTee?: boolean;
}

export function filterApprovalSnapshotForDisplay(
  snapshot: AgentApprovalSnapshot,
  currentRunId?: string | null,
  resetApprovalsOnRunStart = true
): AgentApprovalSnapshot {
  if (!resetApprovalsOnRunStart) {
    return snapshot;
  }
  const activeRunId = currentRunId?.trim() || null;
  return {
    ...snapshot,
    items: snapshot.items.filter((item) => {
      if (activeRunId && item.run_id === activeRunId) {
        return true;
      }
      return (
        item.run_id.startsWith('pipe_') &&
        (item.state === 'pending' || item.state === 'approved_not_executed')
      );
    }),
    blocked_notices: activeRunId
      ? snapshot.blocked_notices.filter((n) => n.run_id === activeRunId)
      : [],
  };
}

export function formatRemainingTtl(expiresAtMs: number, nowMs: number): string {
  const remainingSec = Math.max(0, Math.ceil((expiresAtMs - nowMs) / 1000));
  const mins = Math.floor(remainingSec / 60);
  const secs = remainingSec % 60;
  return `${mins}:${String(secs).padStart(2, '0')}`;
}

export function shouldShowApprovalTtl(item: ApprovalDisplayInfo): boolean {
  return (
    item.state === 'pending' &&
    typeof item.expires_at_ms === 'number' &&
    Number.isFinite(item.expires_at_ms)
  );
}

const EMPTY_SNAPSHOT: AgentApprovalSnapshot = {
  items: [],
  blocked_notices: [],
  allows_batch_approval: false,
  allows_preapproval_list: false,
};

function getBannerToneClass(state: ApprovalState): string {
  switch (state) {
    case 'pending':
    case 'approved_not_executed':
      return 'review';
    case 'denied':
    case 'timed_out':
    case 'consumed':
      return 'neutral';
  }
}

export const AgentApprovalPanel: React.FC<AgentApprovalPanelProps> = ({
  cwd,
  activeSessionId,
  initialSnapshot,
  onSnapshotChange,
  refreshTrigger,
  currentRunId,
  resetApprovalsOnRunStart = true,
  allowFileCreation = false,
  allowTee = false,
}) => {
  const { t } = useI18n();
  const a = t.copilot.agentTab;

  const [snapshot, setSnapshot] = useState<AgentApprovalSnapshot>(
    initialSnapshot ?? EMPTY_SNAPSHOT
  );
  const [inFlightApprovalId, setInFlightApprovalId] = useState<string | null>(null);
  const [isRefreshing, setIsRefreshing] = useState(false);
  const [ipcError, setIpcError] = useState<string | null>(null);
  const [nowMs, setNowMs] = useState<number>(() => Date.now());
  const [overwriteAckById, setOverwriteAckById] = useState<Record<string, boolean>>({});
  const lastRefreshTriggerRef = useRef<number>(refreshTrigger ?? 0);

  const updateSnapshot = useCallback(
    (next: AgentApprovalSnapshot) => {
      setSnapshot(next);
      onSnapshotChange?.(next);
    },
    [onSnapshotChange]
  );

  const refreshSnapshot = useCallback(async () => {
    setIsRefreshing(true);
    try {
      const next = await TauriApi.agentListApprovalItems();
      updateSnapshot(next);
      setIpcError(null);
    } catch (err) {
      setIpcError(err instanceof Error ? err.message : String(err));
    } finally {
      setIsRefreshing(false);
    }
  }, [updateSnapshot]);

  useEffect(() => {
    if (initialSnapshot) return;
    void refreshSnapshot();
  }, [initialSnapshot, refreshSnapshot]);

  // Event-driven one-shot refresh when the Agent run transitions into awaiting_approval (no polling).
  useEffect(() => {
    if (refreshTrigger === undefined || refreshTrigger === lastRefreshTriggerRef.current) {
      return;
    }
    lastRefreshTriggerRef.current = refreshTrigger;
    void refreshSnapshot();
  }, [refreshTrigger, refreshSnapshot]);

  const visibleSnapshot = filterApprovalSnapshotForDisplay(
    snapshot,
    currentRunId,
    resetApprovalsOnRunStart
  );

  // Local 1s countdown tick while any visible pending item has expires_at_ms.
  const hasActiveTtl = visibleSnapshot.items.some(shouldShowApprovalTtl);
  useEffect(() => {
    if (!hasActiveTtl) return;
    setNowMs(Date.now());
    const timerId = window.setInterval(() => {
      setNowMs(Date.now());
    }, 1000);
    return () => {
      window.clearInterval(timerId);
    };
  }, [hasActiveTtl]);

  const handleApproveStep = async (item: ApprovalDisplayInfo) => {
    if (inFlightApprovalId) return;
    const approvalId = item.approval_id;
    const requiresAck =
      Boolean(item.requires_overwrite_ack) ||
      Boolean(
        item.file_write_targets?.some(
          (target) => target.is_tee_overwrite || target.kind.kind === 'tee_overwrite_existing'
        )
      );
    const acknowledged = Boolean(overwriteAckById[approvalId]);
    if (requiresAck && !acknowledged) {
      return;
    }
    setInFlightApprovalId(approvalId);
    setIpcError(null);
    try {
      const next = await approveSingleStepViaIpc(snapshot, approvalId, {
        workspaceRoot: cwd || null,
        overwriteAcknowledged: requiresAck ? acknowledged : undefined,
      });
      setOverwriteAckById((prev) => {
        if (!(approvalId in prev)) return prev;
        const copy = { ...prev };
        delete copy[approvalId];
        return copy;
      });
      updateSnapshot(next);
    } catch (err) {
      setIpcError(err instanceof Error ? err.message : String(err));
    } finally {
      setInFlightApprovalId(null);
    }
  };

  const handleDenyStep = async (approvalId: string) => {
    if (inFlightApprovalId) return;
    setInFlightApprovalId(approvalId);
    setIpcError(null);
    try {
      const next = await denySingleStepViaIpc(snapshot, approvalId);
      updateSnapshot(next);
    } catch (err) {
      setIpcError(err instanceof Error ? err.message : String(err));
    } finally {
      setInFlightApprovalId(null);
    }
  };

  const renderBlockedCard = (blocked: AgentBlockedDisplayNotice) => {
    const cls = blocked.block_classification;
    return (
      <div
        key={`blocked-${blocked.notice_id}`}
        className="policy-tier-banner block agent-approval-card"
        data-policy-action="AgentBlock"
        data-notice-id={blocked.notice_id}
      >
        <div className="agent-approval-card-top">
          <span className="agent-approval-step-tag" style={{ display: 'inline-flex', alignItems: 'center', gap: 5 }}>
            <ShieldBan size={14} />
            Step #{blocked.step_index} · AgentBlock
          </span>
          <span className="agent-approval-state-badge">
            {cls?.permanent === false ? a.v1BlockBadge : a.permanentBlockBadge}
            {cls?.policy_ref ? ` (${cls.policy_ref})` : ''}
          </span>
        </div>

        <div>
          <div className="agent-approval-section-label">{a.commandLabel}</div>
          <pre className="agent-approval-cmd">
            <code>{blocked.command_masked}</code>
          </pre>
        </div>

        <div className="agent-approval-detail-line">
          <strong>{a.reasonLabel}:</strong> {blocked.reason}
        </div>

        {cls && (
          <div className="agent-approval-detail-line">
            <strong>{a.ruleLabel}:</strong> <code>{cls.rule_id}</code> ({cls.category})
          </div>
        )}

        <div className="agent-approval-detail-line" style={{ fontWeight: 600 }}>
          {a.blockedNoApproveHint}
        </div>
      </div>
    );
  };

  const renderApprovalCard = (item: ApprovalDisplayInfo) => {
    const toneClass = getBannerToneClass(item.state);
    const showDecisionButtons = canShowPerStepDecisionButtons(item);
    const busy = inFlightApprovalId === item.approval_id;
    const appendTargets = (item.file_write_targets ?? []).filter(
      (target) => target.kind.kind === 'tee_append_existing'
    );
    const overwriteTargets = (item.file_write_targets ?? []).filter(
      (target) => target.is_tee_overwrite || target.kind.kind === 'tee_overwrite_existing'
    );
    const requiresOverwriteAck =
      Boolean(item.requires_overwrite_ack) || overwriteTargets.length > 0;
    const overwriteAckChecked = Boolean(overwriteAckById[item.approval_id]);
    const StateIcon =
      item.state === 'approved_not_executed' || item.state === 'consumed'
        ? CheckCircle2
        : item.state === 'denied'
          ? XCircle
          : item.state === 'timed_out'
            ? Clock
            : ShieldAlert;

    return (
      <div
        key={item.approval_id}
        className={`policy-tier-banner ${toneClass} agent-approval-card`}
        data-policy-action={item.policy_action}
        data-approval-id={item.approval_id}
        data-approval-state={item.state}
        data-was-executed={String(item.was_executed)}
      >
        <div className="agent-approval-card-top">
          <span className="agent-approval-step-tag" style={{ display: 'inline-flex', alignItems: 'center', gap: 5 }}>
            <StateIcon size={14} />
            Step #{item.step_index} · {item.approval_id}
          </span>
          <span className="agent-approval-state-badge unexecuted">
            {a.stateLabels[item.state]}
          </span>
        </div>

        <div className="agent-approval-detail-line">
          <strong>{a.cwdLabel}:</strong> <code>{item.cwd}</code> ·{' '}
          <span>{a.phase6UnexecutedBadge}</span>
          {shouldShowApprovalTtl(item) && item.expires_at_ms !== undefined && (
            <>
              {' '}
              ·{' '}
              <span
                className="agent-approval-ttl"
                data-testid="agent-approval-ttl"
                style={{ display: 'inline-flex', alignItems: 'center', gap: 3 }}
              >
                <Clock size={11} />
                {item.expires_at_ms <= nowMs
                  ? a.expiredLabel
                  : `${a.expiresInLabel} ${formatRemainingTtl(item.expires_at_ms, nowMs)}`}
              </span>
            </>
          )}
        </div>

        <div>
          <div className="agent-approval-section-label">{a.commandLabel}</div>
          <pre className="agent-approval-cmd">
            <code>{item.full_command}</code>
          </pre>
        </div>

        <div className="agent-approval-detail-line">
          <strong>{a.reasonLabel}:</strong> {item.policy_reason}
          {item.matched_pattern ? (
            <>
              {' '}
              (<code>{item.matched_pattern}</code>)
            </>
          ) : null}
        </div>

        <div className="agent-approval-detail-line">
          <strong>{a.sideEffectsLabel}:</strong> [{item.side_effects.risk_level}]{' '}
          {item.side_effects.summary_text}
          {item.side_effects.warnings.length > 0 && (
            <ul className="agent-approval-warning-list">
              {item.side_effects.warnings.map((w, idx) => (
                <li key={idx}>{w}</li>
              ))}
            </ul>
          )}
        </div>

        {item.side_effects.artifact_destinations.length > 0 && (
          <div className="agent-approval-detail-line">
            <strong>{a.artifactsLabel}:</strong>{' '}
            {item.side_effects.artifact_destinations.join(', ')}
          </div>
        )}

        {appendTargets.length > 0 && (
          <div
            className="agent-approval-detail-line"
            data-testid="tee-append-banner"
            style={{
              padding: '6px 8px',
              borderRadius: '6px',
              background: 'rgba(56, 189, 248, 0.1)',
              border: '1px solid rgba(56, 189, 248, 0.35)',
            }}
          >
            <strong>{a.teeAppendTitle}:</strong>{' '}
            {appendTargets.map((target, idx) => (
              <span key={`${target.resolved_path}-${idx}`}>
                {idx > 0 ? ', ' : ''}
                <code>{target.resolved_path}</code>{' '}
                {target.kind.kind === 'tee_append_existing'
                  ? `(${a.teeAppendSizeLabel(target.kind.size_bytes)})`
                  : null}
              </span>
            ))}
          </div>
        )}

        {requiresOverwriteAck && (
          <div
            className="agent-approval-detail-line"
            data-testid="tee-overwrite-banner"
            style={{
              padding: '8px',
              borderRadius: '6px',
              background: 'rgba(245, 158, 11, 0.12)',
              border: '1px solid rgba(245, 158, 11, 0.45)',
              display: 'flex',
              flexDirection: 'column',
              gap: '6px',
            }}
          >
            <div>
              <strong>
                {a.teeOverwriteWarning(
                  overwriteTargets.map((target) => target.resolved_path).join(', ') ||
                    item.full_command
                )}
              </strong>
              {overwriteTargets.some(
                (target) => target.kind.kind === 'tee_overwrite_existing'
              ) && (
                <span>
                  {' '}
                  (
                  {overwriteTargets
                    .filter((target) => target.kind.kind === 'tee_overwrite_existing')
                    .map((target) =>
                      target.kind.kind === 'tee_overwrite_existing'
                        ? `${target.resolved_path}: ${a.teeOverwriteSizeLabel(target.kind.size_bytes)}`
                        : ''
                    )
                    .join(', ')}
                  )
                </span>
              )}
            </div>
            {showDecisionButtons && (
              <label
                style={{
                  display: 'inline-flex',
                  alignItems: 'center',
                  gap: '6px',
                  cursor: 'pointer',
                  fontWeight: 600,
                }}
              >
                <input
                  type="checkbox"
                  data-testid="tee-overwrite-ack-checkbox"
                  checked={overwriteAckChecked}
                  onChange={(e) => {
                    const checked = e.target.checked;
                    setOverwriteAckById((prev) => ({
                      ...prev,
                      [item.approval_id]: checked,
                    }));
                  }}
                />
                <span>{a.teeOverwriteAckLabel}</span>
              </label>
            )}
          </div>
        )}

        <div className="agent-approval-detail-line" role="status">
          {item.state_notice}
        </div>

        {showDecisionButtons ? (
          <div className="agent-approval-actions">
            <button
              type="button"
              className="history-action-btn primary review"
              data-testid="agent-approve-btn"
              disabled={busy || (requiresOverwriteAck && !overwriteAckChecked)}
              onClick={() => {
                void handleApproveStep(item);
              }}
            >
              {busy ? a.approvingBtn : a.approveStepBtn}
            </button>
            <button
              type="button"
              className="history-action-btn danger"
              data-testid="agent-deny-btn"
              disabled={busy}
              onClick={() => {
                void handleDenyStep(item.approval_id);
              }}
            >
              {busy ? a.denyingBtn : a.denyStepBtn}
            </button>
          </div>
        ) : (
          (item.state === 'approved_not_executed' || item.state === 'consumed') && (
            <div className="agent-approval-detail-line" style={{ opacity: 0.9 }}>
              {a.ticketNoReuseHint}
            </div>
          )
        )}
      </div>
    );
  };

  const hasAnyItems =
    visibleSnapshot.items.length > 0 || visibleSnapshot.blocked_notices.length > 0;

  return (
    <div
      className="agent-approval-panel"
      data-testid="agent-approval-panel"
      data-session-id={activeSessionId ?? ''}
    >
      <div className="agent-approval-header">
        <div>
          <h3 style={{ display: 'flex', alignItems: 'center', gap: 6 }}>
            <Bot size={15} color="var(--accent)" />
            <span>{a.title}</span>
          </h3>
          <p className="agent-approval-desc">{a.description}</p>
        </div>
        <button
          type="button"
          className="history-action-btn"
          data-testid="agent-refresh-btn"
          onClick={() => {
            void refreshSnapshot();
          }}
          disabled={isRefreshing}
          title={a.refresh}
        >
          <RefreshCw size={12} className={isRefreshing ? 'animate-spin' : ''} />
          <span>{a.refresh}</span>
        </button>
      </div>

      <div className="agent-approval-meta-row">
        <span className="history-meta-chip">{a.statusBadge}</span>
        <span className="history-meta-chip">{a.phase6UnexecutedBadge}</span>
      </div>

      <div
        className="agent-approval-meta-row"
        data-testid="agent-policy-flags"
        aria-label={t.settings.fileWritePolicyTitle}
        style={{ justifyContent: 'flex-start', gap: 6, flexWrap: 'wrap' }}
      >
        <span
          className="history-meta-chip"
          data-testid="agent-flag-file-creation"
          data-flag-enabled={String(allowFileCreation)}
          title={t.settings.agentAllowFileCreationLabel}
          style={
            allowFileCreation
              ? {
                  background: 'rgba(16, 185, 129, 0.16)',
                  borderColor: 'rgba(16, 185, 129, 0.45)',
                  color: '#6ee7b7',
                  fontWeight: 600,
                }
              : { opacity: 0.72 }
          }
        >
          {a.fileCreationFlagLabel}: {allowFileCreation ? a.flagOn : a.flagOff}
        </span>
        <span
          className="history-meta-chip"
          data-testid="agent-flag-tee"
          data-flag-enabled={String(allowTee)}
          title={t.settings.agentAllowTeeLabel}
          style={
            allowTee
              ? {
                  background: 'rgba(16, 185, 129, 0.16)',
                  borderColor: 'rgba(16, 185, 129, 0.45)',
                  color: '#6ee7b7',
                  fontWeight: 600,
                }
              : { opacity: 0.72 }
          }
        >
          {a.teeFlagLabel}: {allowTee ? a.flagOn : a.flagOff}
        </span>
      </div>

      <div className="policy-tier-banner neutral" role="note">
        <span>{a.strictPolicyHint}</span>
      </div>

      {ipcError && (
        <div className="policy-tier-banner block" role="alert">
          <span>{ipcError}</span>
        </div>
      )}

      {!hasAnyItems ? (
        <div className="agent-approval-empty">{a.emptyState}</div>
      ) : (
        <div className="agent-approval-list">
          {visibleSnapshot.blocked_notices.map(renderBlockedCard)}
          {visibleSnapshot.items.map(renderApprovalCard)}
        </div>
      )}
    </div>
  );
};
