import fs from 'node:fs';
import path from 'node:path';
import { describe, it, expect, vi, beforeEach } from 'vitest';
import { renderToStaticMarkup } from 'react-dom/server';
import { invoke } from '@tauri-apps/api/core';
import { I18nProvider } from '../../i18n';
import { TauriApi } from '../../services/tauriApi';
import {
  approveSingleStepViaIpc,
  canApproveNotice,
  canShowPerStepDecisionButtons,
  createStepApprovalViaIpc,
  denySingleStepViaIpc,
} from '../../services/agentApprovalState';
import {
  AgentApprovalPanel,
  filterApprovalSnapshotForDisplay,
  formatRemainingTtl,
} from '../AgentApprovalPanel';
import { AiSidebar } from '../AiSidebar';
import type {
  AgentApprovalSnapshot,
  AgentBlockedDisplayNotice,
  ApprovalDisplayInfo,
  TerminalContext,
} from '../../types';

vi.mock('@tauri-apps/api/core', () => ({
  invoke: vi.fn(),
}));

const mockedInvoke = vi.mocked(invoke);

function makeDisplayInfo(
  overrides: Partial<ApprovalDisplayInfo> = {}
): ApprovalDisplayInfo {
  return {
    approval_id: 'apr_step_1',
    run_id: 'run_66',
    step_index: 1,
    cwd: '/home/user/projects/waddle',
    full_command: 'cargo test --lib',
    command_masked: 'cargo test --lib',
    policy_action: 'AgentReview',
    policy_reason: 'Build/test execution requires explicit step approval',
    matched_pattern: null,
    side_effects: {
      categories: ['build_or_test_mutation'],
      risk_level: 'medium',
      may_modify_workspace: true,
      may_access_network: false,
      may_spawn_external_process: true,
      summary_text: 'AgentReview 対象（中リスク／副作用あり）',
      warnings: ['ビルド成果物・テスト実行を伴います'],
      artifact_destinations: ['target/ (ビルド成果物・コンパイルキャッシュ)'],
    },
    state: 'pending',
    state_notice: '承認待ち（未実行）: 内容確認後にこのステップのみ承認または拒否できます',
    can_execute_phase7_handoff: false,
    was_executed: false,
    ...overrides,
  };
}

function makeBlockedNotice(
  overrides: Partial<AgentBlockedDisplayNotice> = {}
): AgentBlockedDisplayNotice {
  return {
    notice_id: 'blk_step_0',
    run_id: 'run_66',
    step_index: 0,
    cwd: '/home/user/projects/waddle',
    command_masked: 'rm -rf /',
    reason: 'Catastrophic root/system recursive deletion is permanently blocked',
    matched_pattern: 'rm -rf /',
    block_classification: {
      category: 'PermanentDestructive',
      rule_id: 'rm -rf /',
      policy_ref: 'D-B4',
      permanent: true,
      summary: 'Catastrophic root/system recursive deletion is permanently blocked',
    },
    created_at_ms: 1_766_000_000_000,
    ...overrides,
  };
}

const baseContext: TerminalContext = {
  os: 'linux',
  shell: 'bash',
  cwd: '/home/user/projects/waddle',
};

describe('Phase 6 Step 6.6: AgentApprovalPanel & strict per-step approval UI', () => {
  beforeEach(() => {
    mockedInvoke.mockReset();
    (globalThis as unknown as { window?: unknown }).window = {
      __TAURI_INTERNALS__: {},
    };
  });

  it('reuses Phase 2 CSS policy color tokens (--policy-safe-* / --policy-review-* / --policy-block-*)', () => {
    const css = fs.readFileSync(path.resolve(process.cwd(), 'src/index.css'), 'utf8');
    expect(css).toContain('--policy-safe-bg');
    expect(css).toContain('--policy-review-bg');
    expect(css).toContain('--policy-block-bg');
    expect(css).toContain('.agent-approval-panel');
  });

  it('renders ApprovalDisplayInfo fields, per-step buttons ONLY on Pending, and hides all approve actions on AgentBlock', () => {
    const snapshot: AgentApprovalSnapshot = {
      items: [
        makeDisplayInfo({
          approval_id: 'apr_pending_1',
          step_index: 1,
          state: 'pending',
        }),
        makeDisplayInfo({
          approval_id: 'apr_approved_2',
          step_index: 2,
          full_command: 'npm run build',
          state: 'approved_not_executed',
          state_notice: '承認済み・未実行: Phase 7 へ引き渡されるまで実行されません',
          can_execute_phase7_handoff: true,
          was_executed: false,
        }),
        makeDisplayInfo({
          approval_id: 'apr_denied_3',
          step_index: 3,
          full_command: 'git push origin feature',
          state: 'denied',
          state_notice: '拒否済み（未実行）: このステップは実行されません',
          was_executed: false,
        }),
        makeDisplayInfo({
          approval_id: 'apr_timeout_4',
          step_index: 4,
          full_command: 'make check',
          state: 'timed_out',
          state_notice: 'タイムアウト（未実行）: 承認期限切れのため実行されません',
          was_executed: false,
        }),
      ],
      blocked_notices: [makeBlockedNotice()],
      allows_batch_approval: false,
      allows_preapproval_list: false,
    };

    const htmlJa = renderToStaticMarkup(
      <I18nProvider language="ja">
        <AgentApprovalPanel
          cwd={baseContext.cwd}
          initialSnapshot={snapshot}
          currentRunId="run_66"
        />
      </I18nProvider>
    );

    // Displays ApprovalDisplayInfo fields
    expect(htmlJa).toContain('cargo test --lib');
    expect(htmlJa).toContain('Build/test execution requires explicit step approval');
    expect(htmlJa).toContain('target/ (ビルド成果物・コンパイルキャッシュ)');
    expect(htmlJa).toContain('/home/user/projects/waddle');

    // Explicitly distinguishes Approved vs Executed ("承認済み・未実行", was_executed = false)
    expect(htmlJa).toContain('承認済み・未実行');
    expect(htmlJa).toContain('data-was-executed="false"');
    expect(htmlJa).not.toContain('Phase 6');
    expect(htmlJa).toContain('拒否済み（未実行）');
    expect(htmlJa).toContain('タイムアウト（未実行）');
    expect(htmlJa).toContain('単回チケット発行済み');

    // Exactly ONE approve button and ONE deny button (strictly for the single pending item;
    // zero on approved_not_executed, denied, timed_out, or AgentBlock, and no batch approve).
    const approveBtnMatches = htmlJa.match(/data-testid="agent-approve-btn"/g) ?? [];
    const denyBtnMatches = htmlJa.match(/data-testid="agent-deny-btn"/g) ?? [];
    expect(approveBtnMatches.length).toBe(1);
    expect(denyBtnMatches.length).toBe(1);
    expect(htmlJa).not.toMatch(/<button[^>]*>[^<]*一括承認/);

    // AgentBlock card displays masked command and policy classification WITHOUT any approve button
    expect(htmlJa).toContain('data-policy-action="AgentBlock"');
    expect(htmlJa).toContain('rm -rf /');
    expect(htmlJa).toContain('PermanentDestructive');
    expect(htmlJa).toContain('承認ボタンは表示されません');

    // Verify rendering inside 430px Copilot AiSidebar Agent tab
    const sidebarHtml = renderToStaticMarkup(
      <I18nProvider language="en-US">
        <AiSidebar
          isOpen={true}
          onClose={vi.fn()}
          context={baseContext}
          onInsertCommand={vi.fn()}
          onExecuteCommand={vi.fn()}
          activeTab="agent"
          aiConfig={{
            provider: 'ollama',
            ollama_endpoint: 'http://127.0.0.1:11434',
            ollama_model: 'llama3.2',
            temperature: 0.2,
            agent_reset_approvals_on_run_start: false,
          }}
          initialAgentSnapshot={{
            items: [],
            blocked_notices: [makeBlockedNotice()],
            allows_batch_approval: false,
            allows_preapproval_list: false,
          }}
        />
      </I18nProvider>
    );
    expect(sidebarHtml).toContain('Autonomous Agent Mode');
    expect(sidebarHtml).toContain('data-active-tab="agent"');
    expect(sidebarHtml).toContain('data-policy-action="AgentBlock"');
    expect(sidebarHtml).not.toContain('data-testid="agent-approve-btn"');
  });

  it('invokes Step 6.1 approval IPC for approve/deny, updates state to unexecuted/denied, and blocks ticket reuse', async () => {
    const pendingItem = makeDisplayInfo({ approval_id: 'apr_ipc_1', state: 'pending' });
    let snapshot: AgentApprovalSnapshot = {
      items: [pendingItem],
      blocked_notices: [makeBlockedNotice()],
      allows_batch_approval: false,
      allows_preapproval_list: false,
    };

    expect(canShowPerStepDecisionButtons(pendingItem)).toBe(true);
    expect(canApproveNotice(snapshot.blocked_notices[0])).toBe(false);

    // 1. Approve single step -> ApprovedNotExecuted (still unexecuted in Phase 6)
    const approvedReturn = makeDisplayInfo({
      approval_id: 'apr_ipc_1',
      state: 'approved_not_executed',
      state_notice: '承認済み・未実行: Phase 7 へ引き渡されるまで実行されません',
      can_execute_phase7_handoff: true,
      was_executed: false,
    });
    mockedInvoke.mockResolvedValueOnce(approvedReturn);

    snapshot = await approveSingleStepViaIpc(snapshot, 'apr_ipc_1', {
      workspaceRoot: '/home/user/projects/waddle',
    });

    expect(mockedInvoke).toHaveBeenCalledWith('agent_approve_approval_request', {
      approvalId: 'apr_ipc_1',
      note: null,
      workspaceRoot: '/home/user/projects/waddle',
    });
    expect(snapshot.items[0].state).toBe('approved_not_executed');
    expect(snapshot.items[0].was_executed).toBe(false);
    expect(canShowPerStepDecisionButtons(snapshot.items[0])).toBe(false);

    // 2. Attempting to re-approve / reuse an already approved or consumed ticket MUST throw client-side & never call IPC
    await expect(approveSingleStepViaIpc(snapshot, 'apr_ipc_1')).rejects.toThrow(
      /cannot be approved or reused/
    );
    const consumedSnap: AgentApprovalSnapshot = {
      ...snapshot,
      items: [makeDisplayInfo({ approval_id: 'apr_ipc_consumed', state: 'consumed' })],
    };
    expect(canShowPerStepDecisionButtons(consumedSnap.items[0])).toBe(false);
    await expect(approveSingleStepViaIpc(consumedSnap, 'apr_ipc_consumed')).rejects.toThrow(
      /cannot be approved or reused/
    );

    // 3. Deny single step -> Denied
    let snapDeny: AgentApprovalSnapshot = {
      items: [makeDisplayInfo({ approval_id: 'apr_ipc_2', step_index: 2, state: 'pending' })],
      blocked_notices: [],
      allows_batch_approval: false,
      allows_preapproval_list: false,
    };
    mockedInvoke.mockResolvedValueOnce(
      makeDisplayInfo({
        approval_id: 'apr_ipc_2',
        step_index: 2,
        state: 'denied',
        state_notice: '拒否済み（未実行）: このステップは実行されません',
        was_executed: false,
      })
    );
    snapDeny = await denySingleStepViaIpc(snapDeny, 'apr_ipc_2');
    expect(mockedInvoke).toHaveBeenCalledWith('agent_deny_approval_request', {
      approvalId: 'apr_ipc_2',
      note: null,
    });
    expect(snapDeny.items[0].state).toBe('denied');
    expect(snapDeny.items[0].was_executed).toBe(false);
    expect(canShowPerStepDecisionButtons(snapDeny.items[0])).toBe(false);

    // 4. Timeout status from backend snapshot cannot be approved
    const timedOutSnap: AgentApprovalSnapshot = {
      items: [makeDisplayInfo({ approval_id: 'apr_to_1', state: 'timed_out', was_executed: false })],
      blocked_notices: [],
      allows_batch_approval: false,
      allows_preapproval_list: false,
    };
    mockedInvoke.mockResolvedValueOnce(timedOutSnap);
    const refreshed = await TauriApi.agentListApprovalItems();
    expect(refreshed.items[0].state).toBe('timed_out');
    expect(canShowPerStepDecisionButtons(refreshed.items[0])).toBe(false);

    // 5. Creating an AgentBlock command produces blocked_notices ONLY, never items
    mockedInvoke.mockResolvedValueOnce({
      status: 'blocked',
      blocked: makeBlockedNotice({ notice_id: 'blk_new', command_masked: 'vim src/main.rs' }),
    });
    const afterCreateBlock = await createStepApprovalViaIpc(
      { items: [], blocked_notices: [], allows_batch_approval: false, allows_preapproval_list: false },
      {
        approvalId: 'blk_new',
        runId: 'run_66',
        stepIndex: 5,
        sessionId: 'sess-1',
        cwd: '/home/user/projects/waddle',
        rawCommand: 'vim src/main.rs',
      }
    );
    expect(afterCreateBlock.items).toHaveLength(0);
    expect(afterCreateBlock.blocked_notices).toHaveLength(1);
    expect(afterCreateBlock.blocked_notices[0].command_masked).toBe('vim src/main.rs');
  });

  it('formats and renders approval TTL countdown without polling backend (Step 9.0-2)', () => {
    expect(formatRemainingTtl(10_000, 10_000)).toBe('0:00');
    expect(formatRemainingTtl(9_000, 10_000)).toBe('0:00');
    expect(formatRemainingTtl(282_000, 10_000)).toBe('4:32');
    expect(formatRemainingTtl(70_500, 10_000)).toBe('1:01');

    const now = Date.now();
    const pendingItem = makeDisplayInfo({
      approval_id: 'apr_ttl_1',
      state: 'pending',
      expires_at_ms: now + 272_000,
    });
    const approvedItem = makeDisplayInfo({
      approval_id: 'apr_ttl_2',
      step_index: 2,
      state: 'approved_not_executed',
      expires_at_ms: now - 1_000,
    });

    // Plan C: approved tickets do not expire once decided, so TTL countdown is hidden on them.
    const snapshot: AgentApprovalSnapshot = {
      items: [pendingItem, approvedItem],
      blocked_notices: [],
      allows_batch_approval: false,
      allows_preapproval_list: false,
    };

    const htmlEn = renderToStaticMarkup(
      <I18nProvider language="en-US">
        <AgentApprovalPanel
          cwd={baseContext.cwd}
          initialSnapshot={snapshot}
          currentRunId="run_66"
        />
      </I18nProvider>
    );
    expect(htmlEn).toContain('Expires in ');
    expect(htmlEn).not.toContain('Expired');
    expect(htmlEn).not.toContain('Phase 6');

    const htmlJa = renderToStaticMarkup(
      <I18nProvider language="ja">
        <AgentApprovalPanel
          cwd={baseContext.cwd}
          initialSnapshot={snapshot}
          currentRunId="run_66"
        />
      </I18nProvider>
    );
    expect(htmlJa).toContain('有効期限まで ');
    expect(htmlJa).not.toContain('期限切れ');
    expect(htmlJa).not.toContain('Phase 6');

    // Approved card alone must render no TTL element at all.
    const approvedOnlyHtml = renderToStaticMarkup(
      <I18nProvider language="en-US">
        <AgentApprovalPanel
          cwd={baseContext.cwd}
          initialSnapshot={{ ...snapshot, items: [approvedItem] }}
          currentRunId="run_66"
        />
      </I18nProvider>
    );
    expect(approvedOnlyHtml).not.toContain('data-testid="agent-approval-ttl"');
  });

  it('scopes approval list to current run and active Pipeline approvals when reset setting is ON', () => {
    const snapshot: AgentApprovalSnapshot = {
      items: [
        makeDisplayInfo({ approval_id: 'apr_curr', run_id: 'run_curr', state: 'pending' }),
        makeDisplayInfo({ approval_id: 'apr_old', run_id: 'run_old', state: 'pending' }),
        makeDisplayInfo({
          approval_id: 'apr_pipe_active',
          run_id: 'pipe_live',
          state: 'approved_not_executed',
        }),
        makeDisplayInfo({
          approval_id: 'apr_pipe_done',
          run_id: 'pipe_done',
          state: 'consumed',
        }),
      ],
      blocked_notices: [
        makeBlockedNotice({ notice_id: 'blk_curr', run_id: 'run_curr' }),
        makeBlockedNotice({ notice_id: 'blk_old', run_id: 'run_old' }),
      ],
      allows_batch_approval: false,
      allows_preapproval_list: false,
    };

    // ON with currentRunId: current run + non-terminal pipe_* only; blocked notices scoped to current run
    const scopedOn = filterApprovalSnapshotForDisplay(snapshot, 'run_curr', true);
    expect(scopedOn.items.map((i) => i.approval_id)).toEqual(['apr_curr', 'apr_pipe_active']);
    expect(scopedOn.blocked_notices.map((n) => n.notice_id)).toEqual(['blk_curr']);

    // ON without currentRunId: non-terminal pipe_* only; no stale Agent items or blocked notices
    const scopedNoRun = filterApprovalSnapshotForDisplay(snapshot, null, true);
    expect(scopedNoRun.items.map((i) => i.approval_id)).toEqual(['apr_pipe_active']);
    expect(scopedNoRun.blocked_notices).toEqual([]);

    // OFF: displays everything (legacy behavior)
    const scopedOff = filterApprovalSnapshotForDisplay(snapshot, 'run_curr', false);
    expect(scopedOff.items.map((i) => i.approval_id)).toEqual([
      'apr_curr',
      'apr_old',
      'apr_pipe_active',
      'apr_pipe_done',
    ]);
    expect(scopedOff.blocked_notices.map((n) => n.notice_id)).toEqual(['blk_curr', 'blk_old']);

    // Verify rendered HTML reflects scoping
    const htmlOn = renderToStaticMarkup(
      <I18nProvider language="en-US">
        <AgentApprovalPanel
          cwd={baseContext.cwd}
          initialSnapshot={snapshot}
          currentRunId="run_curr"
          resetApprovalsOnRunStart={true}
        />
      </I18nProvider>
    );
    expect(htmlOn).toContain('apr_curr');
    expect(htmlOn).toContain('apr_pipe_active');
    expect(htmlOn).not.toContain('apr_old');
    expect(htmlOn).not.toContain('apr_pipe_done');
    expect(htmlOn).toContain('blk_curr');
    expect(htmlOn).not.toContain('blk_old');

    const htmlOff = renderToStaticMarkup(
      <I18nProvider language="en-US">
        <AgentApprovalPanel
          cwd={baseContext.cwd}
          initialSnapshot={snapshot}
          currentRunId="run_curr"
          resetApprovalsOnRunStart={false}
        />
      </I18nProvider>
    );
    expect(htmlOff).toContain('apr_curr');
    expect(htmlOff).toContain('apr_old');
    expect(htmlOff).toContain('apr_pipe_active');
    expect(htmlOff).toContain('apr_pipe_done');
    expect(htmlOff).toContain('blk_old');
  });

  it('renders tee append size info and disables approve button on overwrite until acknowledged (Agent & Pipeline)', async () => {
    const appendItem = makeDisplayInfo({
      approval_id: 'apr_tee_app',
      run_id: 'run_curr',
      full_command: 'ls | tee -a notes.txt',
      command_masked: 'ls | tee -a notes.txt',
      matched_pattern: 'tee_append_allowed_by_setting',
      requires_overwrite_ack: false,
      file_write_targets: [
        {
          raw_target: 'notes.txt',
          resolved_path: '/home/user/projects/waddle/notes.txt',
          kind: { kind: 'tee_append_existing', size_bytes: 2048 },
          expected_exists: true,
          is_tee_overwrite: false,
        },
      ],
    });
    const overwritePipeItem = makeDisplayInfo({
      approval_id: 'apr_pipe_ov',
      run_id: 'pipe_curr',
      full_command: 'echo hi | tee notes.txt',
      command_masked: 'echo hi | tee notes.txt',
      matched_pattern: 'tee_overwrite_allowed_by_setting',
      requires_overwrite_ack: true,
      file_write_targets: [
        {
          raw_target: 'notes.txt',
          resolved_path: '/home/user/projects/waddle/notes.txt',
          kind: { kind: 'tee_overwrite_existing', size_bytes: 2048 },
          expected_exists: true,
          is_tee_overwrite: true,
        },
      ],
    });
    const normalItem = makeDisplayInfo({
      approval_id: 'apr_normal',
      run_id: 'run_curr',
    });

    const htmlApp = renderToStaticMarkup(
      <I18nProvider language="ja">
        <AgentApprovalPanel
          cwd={baseContext.cwd}
          currentRunId="run_curr"
          initialSnapshot={{
            items: [appendItem],
            blocked_notices: [],
            allows_batch_approval: false,
            allows_preapproval_list: false,
          }}
        />
      </I18nProvider>
    );
    expect(htmlApp).toContain('data-testid="tee-append-banner"');
    expect(htmlApp).toContain('/home/user/projects/waddle/notes.txt');
    expect(htmlApp).toContain('2048 bytes');
    expect(htmlApp).not.toContain('data-testid="tee-overwrite-ack-checkbox"');
    expect(htmlApp).not.toMatch(/data-testid="agent-approve-btn"[^>]*disabled/);

    const htmlOv = renderToStaticMarkup(
      <I18nProvider language="ja">
        <AgentApprovalPanel
          cwd={baseContext.cwd}
          currentRunId="run_curr"
          initialSnapshot={{
            items: [overwritePipeItem],
            blocked_notices: [],
            allows_batch_approval: false,
            allows_preapproval_list: false,
          }}
        />
      </I18nProvider>
    );
    expect(htmlOv).toContain('data-testid="tee-overwrite-banner"');
    expect(htmlOv).toContain('上書きを理解した');
    expect(htmlOv).toContain('data-testid="tee-overwrite-ack-checkbox"');
    expect(htmlOv).toMatch(/data-testid="agent-approve-btn"[^>]*disabled/);

    const htmlNormal = renderToStaticMarkup(
      <I18nProvider language="en-US">
        <AgentApprovalPanel
          cwd={baseContext.cwd}
          currentRunId="run_curr"
          initialSnapshot={{
            items: [normalItem],
            blocked_notices: [],
            allows_batch_approval: false,
            allows_preapproval_list: false,
          }}
        />
      </I18nProvider>
    );
    expect(htmlNormal).not.toContain('tee-append-banner');
    expect(htmlNormal).not.toContain('tee-overwrite-banner');
    expect(htmlNormal).not.toMatch(/data-testid="agent-approve-btn"[^>]*disabled/);

    mockedInvoke.mockResolvedValueOnce({
      ...overwritePipeItem,
      state: 'approved_not_executed',
      can_execute_phase7_handoff: true,
    });
    await approveSingleStepViaIpc(
      {
        items: [overwritePipeItem],
        blocked_notices: [],
        allows_batch_approval: false,
        allows_preapproval_list: false,
      },
      'apr_pipe_ov',
      { workspaceRoot: baseContext.cwd, overwriteAcknowledged: true }
    );
    expect(mockedInvoke).toHaveBeenCalledWith('agent_approve_approval_request', {
      approvalId: 'apr_pipe_ov',
      note: null,
      workspaceRoot: baseContext.cwd,
      overwriteAcknowledged: true,
    });
  });

  it('displays read-only Agent policy flag status chips reflecting allowFileCreation/allowTee and isolates from Pipeline flags', () => {
    const htmlOff = renderToStaticMarkup(
      <I18nProvider language="en-US">
        <AgentApprovalPanel
          cwd={baseContext.cwd}
          initialSnapshot={{
            items: [],
            blocked_notices: [],
            allows_batch_approval: false,
            allows_preapproval_list: false,
          }}
        />
      </I18nProvider>
    );
    expect(htmlOff).toContain('data-testid="agent-policy-flags"');
    expect(htmlOff).toContain('New files: OFF');
    expect(htmlOff).toContain('tee: OFF');
    expect(htmlOff).not.toContain('pipeline-flag-file-creation');
    expect(htmlOff).toMatch(/data-testid="agent-flag-file-creation"[^>]*data-flag-enabled="false"/);
    expect(htmlOff).toMatch(/data-testid="agent-flag-tee"[^>]*data-flag-enabled="false"/);

    const htmlOnJa = renderToStaticMarkup(
      <I18nProvider language="ja">
        <AgentApprovalPanel
          cwd={baseContext.cwd}
          allowFileCreation={true}
          allowTee={false}
          initialSnapshot={{
            items: [],
            blocked_notices: [],
            allows_batch_approval: false,
            allows_preapproval_list: false,
          }}
        />
      </I18nProvider>
    );
    expect(htmlOnJa).toContain('新規作成: ON');
    expect(htmlOnJa).toContain('tee: OFF');
    expect(htmlOnJa).toMatch(/data-testid="agent-flag-file-creation"[^>]*data-flag-enabled="true"/);
    expect(htmlOnJa).toMatch(/data-testid="agent-flag-tee"[^>]*data-flag-enabled="false"/);

    // Verify AiSidebar routes only agent_allow_* to AgentApprovalPanel (not pipeline_allow_*)
    const sidebarHtml = renderToStaticMarkup(
      <I18nProvider language="en-US">
        <AiSidebar
          isOpen={true}
          onClose={() => {}}
          context={baseContext}
          onInsertCommand={() => {}}
          onExecuteCommand={() => {}}
          activeTab="agent"
          aiConfig={{
            provider: 'ollama',
            ollama_endpoint: 'http://127.0.0.1:11434',
            ollama_model: 'llama3.2',
            temperature: 0.2,
            agent_allow_file_creation: true,
            agent_allow_tee: false,
            pipeline_allow_file_creation: false,
            pipeline_allow_tee: true,
          }}
        />
      </I18nProvider>
    );
    expect(sidebarHtml).toMatch(/data-testid="agent-flag-file-creation"[^>]*data-flag-enabled="true"/);
    expect(sidebarHtml).toMatch(/data-testid="agent-flag-tee"[^>]*data-flag-enabled="false"/);
  });
});
