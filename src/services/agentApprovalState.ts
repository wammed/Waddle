import type {
  AgentApprovalSnapshot,
  AgentBlockedDisplayNotice,
  ApprovalDisplayInfo,
} from '../types';
import { TauriApi } from './tauriApi';

/**
 * Pure per-step checks and snapshot state updaters for Phase 6 Step 6.6 Approval UI.
 *
 * Enforces:
 * - D-A3: Only `state === 'pending'` and `policy_action === 'AgentReview'` may show Approve/Deny
 *   actions. No batch approval and no ticket reuse.
 * - D-B4: `AgentBlock` items must never expose approval actions.
 * - Phase 6 separation: `approved_not_executed` remains visibly unexecuted (`was_executed: false`).
 */

export function canShowPerStepDecisionButtons(item: ApprovalDisplayInfo): boolean {
  return item.policy_action === 'AgentReview' && item.state === 'pending';
}

export function canApproveNotice(_notice: AgentBlockedDisplayNotice): false {
  return false;
}

export function upsertApprovalDisplayItem(
  snapshot: AgentApprovalSnapshot,
  updated: ApprovalDisplayInfo
): AgentApprovalSnapshot {
  const exists = snapshot.items.some((i) => i.approval_id === updated.approval_id);
  const items = exists
    ? snapshot.items.map((i) => (i.approval_id === updated.approval_id ? updated : i))
    : [...snapshot.items, updated];
  return {
    ...snapshot,
    items,
    allows_batch_approval: false,
    allows_preapproval_list: false,
  };
}

export async function approveSingleStepViaIpc(
  snapshot: AgentApprovalSnapshot,
  approvalId: string,
  options?: {
    note?: string | null;
    workspaceRoot?: string | null;
    overwriteAcknowledged?: boolean;
  }
): Promise<AgentApprovalSnapshot> {
  const target = snapshot.items.find((i) => i.approval_id === approvalId);
  if (!target) {
    throw new Error(`Approval request '${approvalId}' not found`);
  }
  if (!canShowPerStepDecisionButtons(target)) {
    throw new Error(
      `Approval request '${approvalId}' is in state '${target.state}' and cannot be approved or reused`
    );
  }
  const updated = await TauriApi.agentApproveApprovalRequest({
    approvalId,
    note: options?.note ?? null,
    workspaceRoot: options?.workspaceRoot ?? null,
    overwriteAcknowledged: options?.overwriteAcknowledged,
  });
  return upsertApprovalDisplayItem(snapshot, updated);
}

export async function denySingleStepViaIpc(
  snapshot: AgentApprovalSnapshot,
  approvalId: string,
  options?: { note?: string | null }
): Promise<AgentApprovalSnapshot> {
  const target = snapshot.items.find((i) => i.approval_id === approvalId);
  if (!target) {
    throw new Error(`Approval request '${approvalId}' not found`);
  }
  if (!canShowPerStepDecisionButtons(target)) {
    throw new Error(
      `Approval request '${approvalId}' is in state '${target.state}' and cannot be denied`
    );
  }
  const updated = await TauriApi.agentDenyApprovalRequest({
    approvalId,
    note: options?.note ?? null,
  });
  return upsertApprovalDisplayItem(snapshot, updated);
}

export async function createStepApprovalViaIpc(
  snapshot: AgentApprovalSnapshot,
  params: Parameters<typeof TauriApi.agentCreateApprovalRequest>[0]
): Promise<AgentApprovalSnapshot> {
  const res = await TauriApi.agentCreateApprovalRequest(params);
  if (res.status === 'pending') {
    return upsertApprovalDisplayItem(snapshot, res.display);
  }
  if (res.status === 'blocked') {
    const exists = snapshot.blocked_notices.some(
      (b) => b.notice_id === res.blocked.notice_id
    );
    return {
      ...snapshot,
      blocked_notices: exists
        ? snapshot.blocked_notices
        : [...snapshot.blocked_notices, res.blocked],
      allows_batch_approval: false,
      allows_preapproval_list: false,
    };
  }
  return snapshot;
}
