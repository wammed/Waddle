import React, { useCallback, useEffect, useState } from 'react';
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
}) => {
  const { t } = useI18n();
  const a = t.copilot.agentTab;

  const [snapshot, setSnapshot] = useState<AgentApprovalSnapshot>(
    initialSnapshot ?? EMPTY_SNAPSHOT
  );
  const [inFlightApprovalId, setInFlightApprovalId] = useState<string | null>(null);
  const [isRefreshing, setIsRefreshing] = useState(false);
  const [ipcError, setIpcError] = useState<string | null>(null);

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

  const handleApproveStep = async (approvalId: string) => {
    if (inFlightApprovalId) return;
    setInFlightApprovalId(approvalId);
    setIpcError(null);
    try {
      const next = await approveSingleStepViaIpc(snapshot, approvalId, {
        workspaceRoot: cwd || null,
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
            <strong>Rule:</strong> <code>{cls.rule_id}</code> ({cls.category})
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

        <div className="agent-approval-detail-line" role="status">
          {item.state_notice}
        </div>

        {showDecisionButtons ? (
          <div className="agent-approval-actions">
            <button
              type="button"
              className="history-action-btn primary review"
              data-testid="agent-approve-btn"
              disabled={busy}
              onClick={() => {
                void handleApproveStep(item.approval_id);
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
    snapshot.items.length > 0 || snapshot.blocked_notices.length > 0;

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
          {snapshot.blocked_notices.map(renderBlockedCard)}
          {snapshot.items.map(renderApprovalCard)}
        </div>
      )}
    </div>
  );
};
