import { describe, it, expect, vi, beforeEach } from 'vitest';
import fs from 'node:fs';
import path from 'node:path';
import { renderToStaticMarkup } from 'react-dom/server';
import { I18nProvider } from '../../i18n';
import {
  AGENT_RUN_EVENT_AWAITING_APPROVAL,
  AGENT_RUN_EVENT_COMPLETED,
  AGENT_RUN_EVENT_FAILED,
  TauriApi,
  type AgentRunSnapshot,
} from '../../services/tauriApi';
import type { TerminalContext } from '../../types';
import {
  AGENT_RUN_POLL_INTERVAL_MS,
  AgentRunPanel,
  buildAgentRunStartRequest,
  buildAgentRunSummaryPrompt,
  cancelAgentRunFlow,
  formatStepGate,
  formatTerminalReason,
  getAgentRunDisplayState,
  refreshAgentRunSnapshotFlow,
  resumeAgentRunFlow,
  shouldListenAgentRunEvents,
  shouldPollAgentRun,
  shouldReconnectAgentRun,
  startAgentRunFlow,
  subscribeAgentRunEvents,
  summarizeAgentRunFlow,
} from '../AgentRunPanel';
import { AiSidebar } from '../AiSidebar';

const baseContext: TerminalContext = {
  os: 'linux',
  shell: 'bash',
  cwd: '/home/user/projects/waddle',
};

function makeSnapshot(overrides: Partial<AgentRunSnapshot> = {}): AgentRunSnapshot {
  return {
    run_id: 'run_83_alpha',
    session_id: 'sess_83',
    state: 'running',
    plan_revision: 1,
    total_steps_executed: 1,
    replans_used: 0,
    terminal_reason: null,
    terminal_error: null,
    cancel_requested: false,
    driving: true,
    session_locked: false,
    had_execution_deferred: false,
    goal_summary: 'Inspect repository status and run tests',
    steps: [
      {
        step_index: 0,
        objective: 'Check git status',
        gate: 'allowed_agent_safe',
        command_state: 'completed',
        exit_code: 0,
        output_masked: 'On branch main\nnothing to commit',
      },
      {
        step_index: 1,
        objective: 'Run cargo test',
        gate: 'requires_approval_not_executed',
        command_state: 'pending',
        exit_code: null,
        output_masked: null,
      },
    ],
    approval_bindings: [],
    created_at_ms: 1_766_000_000_000,
    updated_at_ms: 1_766_000_001_000,
    ...overrides,
  };
}

describe('Phase 8 Step 8.3: AgentRunPanel & lifecycle helpers', () => {
  beforeEach(() => {
    vi.restoreAllMocks();
  });

  it('renders start form cleanly when no run is active', () => {
    const html = renderToStaticMarkup(
      <I18nProvider language="en-US">
        <AgentRunPanel cwd={baseContext.cwd} context={baseContext} />
      </I18nProvider>
    );
    expect(html).toContain('data-testid="agent-run-panel"');
    expect(html).toContain('data-testid="agent-run-start-btn"');
    expect(html).toContain('Start Run');
    expect(html).not.toContain('data-testid="agent-run-snapshot"');
  });

  it('renders running snapshot with collapsed step rows, metrics, disabled resume, and active cancel', () => {
    const snap = makeSnapshot();
    const html = renderToStaticMarkup(
      <I18nProvider language="en-US">
        <AgentRunPanel cwd={baseContext.cwd} context={baseContext} initialSnapshot={snap} />
      </I18nProvider>
    );
    expect(html).toContain('data-run-id="run_83_alpha"');
    expect(html).toContain('data-run-state="running"');
    expect(html).toContain('Inspect repository status and run tests');
    expect(html).toContain('Steps: 1/2');
    expect(html).toContain('Replans: 0');
    expect(html).toContain('Rev 1');
    expect(html).toContain('aria-expanded="false"');
    expect(html).toContain('AgentSafe');
    expect(html).toContain('AgentReview');
    expect(html).toContain('✓ 0');
    expect(html).not.toContain('On branch main'); // collapsed by default
    expect(html).toContain('data-testid="agent-run-resume-btn" disabled=""');
    expect(html).toContain('data-testid="agent-run-cancel-btn"');
    expect(html).not.toContain('data-testid="agent-run-result"');
  });

  it('enables resume button and shows approval guidance in awaiting_approval state', () => {
    const snap = makeSnapshot({ state: 'awaiting_approval', driving: false });
    const html = renderToStaticMarkup(
      <I18nProvider language="ja">
        <AgentRunPanel cwd={baseContext.cwd} context={baseContext} initialSnapshot={snap} />
      </I18nProvider>
    );
    expect(html).toContain('承認待ち');
    expect(html).toContain('下の承認一覧で承認／拒否');
    expect(html).toContain('data-testid="agent-run-resume-btn"');
    expect(html).not.toContain('data-testid="agent-run-resume-btn" disabled=""');
  });

  it('shows cancel_requested badge without optimistically marking run cancelled', () => {
    const snap = makeSnapshot({ state: 'running', cancel_requested: true, driving: true });
    const html = renderToStaticMarkup(
      <I18nProvider language="ja">
        <AgentRunPanel cwd={baseContext.cwd} context={baseContext} initialSnapshot={snap} />
      </I18nProvider>
    );
    expect(html).toContain('data-run-state="running"');
    expect(html).toContain('data-testid="agent-run-cancel-requested"');
    expect(html).toContain('キャンセル要求中');
    expect(html).not.toContain('data-testid="agent-run-result"');
  });

  it('renders terminal result, error, deferred/locked flags, and summarize button; hides controls', () => {
    const snap = makeSnapshot({
      state: 'failed',
      driving: false,
      had_execution_deferred: true,
      session_locked: true,
      terminal_reason: {
        reason: 'step_failed',
        step_index: 1,
        command_state: 'failed',
        detail: 'exit code 101',
      },
      terminal_error: 'cargo test failed',
    });
    const html = renderToStaticMarkup(
      <I18nProvider language="en-US">
        <AgentRunPanel cwd={baseContext.cwd} context={baseContext} initialSnapshot={snap} />
      </I18nProvider>
    );
    expect(html).toContain('data-testid="agent-run-result"');
    expect(html).toContain('step_failed (step #1, failed): exit code 101');
    expect(html).toContain('cargo test failed');
    expect(html).toContain('data-testid="agent-run-deferred-flag"');
    expect(html).toContain('data-testid="agent-run-session-locked-flag"');
    expect(html).toContain('data-testid="agent-run-summarize-btn"');
    expect(html).not.toContain('data-testid="agent-run-resume-btn"');
    expect(html).not.toContain('data-testid="agent-run-cancel-btn"');
  });

  it('falls back to submitted request text when goal_summary is null', () => {
    const snap = makeSnapshot({ goal_summary: null });
    const html = renderToStaticMarkup(
      <I18nProvider language="en-US">
        <AgentRunPanel
          cwd={baseContext.cwd}
          context={baseContext}
          initialSnapshot={snap}
          initialRequestText="Check disk usage across workspace"
        />
      </I18nProvider>
    );
    expect(html).toContain('Check disk usage across workspace');
  });

  it('renders AgentRunPanel above AgentApprovalPanel inside AiSidebar Agent tab', () => {
    const html = renderToStaticMarkup(
      <I18nProvider language="en-US">
        <AiSidebar
          isOpen={true}
          onClose={vi.fn()}
          context={baseContext}
          onInsertCommand={vi.fn()}
          onExecuteCommand={vi.fn()}
          activeTab="agent"
          initialAgentRunSnapshot={makeSnapshot()}
        />
      </I18nProvider>
    );
    const runIdx = html.indexOf('data-testid="agent-run-panel"');
    const approvalIdx = html.indexOf('Autonomous Agent Mode');
    expect(runIdx).toBeGreaterThan(-1);
    expect(approvalIdx).toBeGreaterThan(runIdx);
    expect(html).toContain('agent-tab-container');
  });

  it('builds start request without cwd/shell and forwards IPC flows faithfully', async () => {
    const req = buildAgentRunStartRequest('  run checks  ', '/home/user/repo');
    expect(req).toEqual({ user_request: 'run checks', workspace_root: '/home/user/repo' });
    expect('cwd' in req).toBe(false);
    expect('shell' in req).toBe(false);

    const startSnap = makeSnapshot({ run_id: 'run_start_1', state: 'planning' });
    const startSpy = vi
      .spyOn(TauriApi, 'agentStartRun')
      .mockResolvedValueOnce({ run_id: 'run_start_1', snapshot: startSnap });
    const startRes = await startAgentRunFlow('  run checks  ', '/home/user/repo');
    expect(startSpy).toHaveBeenCalledWith({
      user_request: 'run checks',
      workspace_root: '/home/user/repo',
    });
    expect(startRes.snapshot.run_id).toBe('run_start_1');

    const resumeSpy = vi
      .spyOn(TauriApi, 'agentResumeRun')
      .mockRejectedValueOnce(new Error('ApprovalNotReady: step 1 still pending'));
    await expect(resumeAgentRunFlow('run_start_1')).rejects.toThrow('ApprovalNotReady');
    expect(resumeSpy).toHaveBeenCalledWith('run_start_1');

    const cancelSpy = vi
      .spyOn(TauriApi, 'agentCancelRun')
      .mockResolvedValueOnce({ run_id: 'run_start_1', accepted: true, state: 'running' });
    const cancelRes = await cancelAgentRunFlow('run_start_1');
    expect(cancelSpy).toHaveBeenCalledWith('run_start_1');
    expect(cancelRes.accepted).toBe(true);

    const getSpy = vi
      .spyOn(TauriApi, 'agentGetRunSnapshot')
      .mockResolvedValueOnce(makeSnapshot({ run_id: 'run_start_1', cancel_requested: true }));
    const snapRes = await refreshAgentRunSnapshotFlow('run_start_1');
    expect(getSpy).toHaveBeenCalledWith('run_start_1');
    expect(snapRes.cancel_requested).toBe(true);
  });

  it('subscribes to the 3 milestone events, filters by run_id, and cleans up all listeners', async () => {
    const handlers = new Map<string, (event: { payload: { run_id: string } }) => void>();
    const unsubs = new Map<string, ReturnType<typeof vi.fn>>();

    const mockListen = vi.fn(async (eventName: string, handler: unknown) => {
      handlers.set(eventName, handler as (event: { payload: { run_id: string } }) => void);
      const unsub = vi.fn();
      unsubs.set(eventName, unsub);
      return unsub;
    });

    const onRelevant = vi.fn();
    const cleanup = await subscribeAgentRunEvents(
      'run_target',
      onRelevant,
      mockListen as unknown as typeof import('@tauri-apps/api/event').listen
    );

    expect(mockListen).toHaveBeenCalledTimes(3);
    expect(handlers.has(AGENT_RUN_EVENT_AWAITING_APPROVAL)).toBe(true);
    expect(handlers.has(AGENT_RUN_EVENT_COMPLETED)).toBe(true);
    expect(handlers.has(AGENT_RUN_EVENT_FAILED)).toBe(true);

    // Other run_id is ignored
    handlers.get(AGENT_RUN_EVENT_COMPLETED)?.({ payload: { run_id: 'run_other' } });
    expect(onRelevant).not.toHaveBeenCalled();

    // Matching run_id triggers immediate pull
    handlers.get(AGENT_RUN_EVENT_AWAITING_APPROVAL)?.({ payload: { run_id: 'run_target' } });
    handlers.get(AGENT_RUN_EVENT_FAILED)?.({ payload: { run_id: 'run_target' } });
    expect(onRelevant).toHaveBeenCalledTimes(2);

    // Cleanup unsubscribes all 3 and suppresses subsequent callbacks
    cleanup();
    expect(unsubs.get(AGENT_RUN_EVENT_AWAITING_APPROVAL)).toHaveBeenCalledTimes(1);
    expect(unsubs.get(AGENT_RUN_EVENT_COMPLETED)).toHaveBeenCalledTimes(1);
    expect(unsubs.get(AGENT_RUN_EVENT_FAILED)).toHaveBeenCalledTimes(1);

    handlers.get(AGENT_RUN_EVENT_COMPLETED)?.({ payload: { run_id: 'run_target' } });
    expect(onRelevant).toHaveBeenCalledTimes(2);
  });

  it('enforces polling and listener stop conditions accurately', () => {
    expect(AGENT_RUN_POLL_INTERVAL_MS).toBe(1500);
    expect(shouldPollAgentRun(null)).toBe(false);
    expect(shouldPollAgentRun(makeSnapshot({ state: 'running', driving: true }))).toBe(true);
    expect(shouldPollAgentRun(makeSnapshot({ state: 'awaiting_approval', driving: false }))).toBe(false);
    expect(shouldPollAgentRun(makeSnapshot({ state: 'completed', driving: true }))).toBe(false);
    expect(shouldPollAgentRun(makeSnapshot({ state: 'failed', driving: true }))).toBe(false);
    expect(shouldPollAgentRun(makeSnapshot({ state: 'cancelled', driving: true }))).toBe(false);

    expect(shouldListenAgentRunEvents(null)).toBe(false);
    expect(shouldListenAgentRunEvents(makeSnapshot({ state: 'awaiting_approval', driving: false }))).toBe(true);
    expect(shouldListenAgentRunEvents(makeSnapshot({ state: 'completed' }))).toBe(false);
    expect(shouldListenAgentRunEvents(makeSnapshot({ state: 'failed' }))).toBe(false);
    expect(shouldListenAgentRunEvents(makeSnapshot({ state: 'cancelled' }))).toBe(false);
  });

  it('formats gate badges, terminal reasons, and grounded summary prompts faithfully', () => {
    expect(formatStepGate('allowed_agent_safe')).toEqual({ label: 'AgentSafe', tone: 'safe' });
    expect(formatStepGate('requires_approval_not_executed')).toEqual({
      label: 'AgentReview',
      tone: 'review',
    });
    expect(formatStepGate('blocked_by_policy')).toEqual({
      label: 'BlockedByPolicy',
      tone: 'block',
    });
    expect(formatStepGate('no_command_execution')).toEqual({
      label: 'NoExec',
      tone: 'neutral',
    });
    expect(formatStepGate('custom_gate')).toEqual({ label: 'custom_gate', tone: 'neutral' });

    expect(formatTerminalReason(null)).toBeNull();
    expect(formatTerminalReason({ reason: 'normal_completion' })).toBe('normal_completion');
    expect(
      formatTerminalReason({ reason: 'shell_exited_unexpectedly', exit_status: 137 })
    ).toBe('shell_exited_unexpectedly (exit 137)');

    const snap = makeSnapshot({
      state: 'completed',
      had_execution_deferred: true,
      session_locked: true,
      terminal_reason: { reason: 'normal_completion' },
    });
    const promptJa = buildAgentRunSummaryPrompt(snap, '', 'ja');
    expect(promptJa).toContain('had_execution_deferred: true');
    expect(promptJa).toContain('session_locked: true');
    expect(promptJa).toContain('成功と表現しないでください');

    const promptEn = buildAgentRunSummaryPrompt(snap, '', 'en-US');
    expect(promptEn).toContain('Do NOT describe failed, cancelled, or deferred runs');
    expect(promptEn).toContain('steps_executed: 1/2');
  });

  it('isolates summary success, empty-output failure, and rejection without altering snapshot', async () => {
    const snap = makeSnapshot({
      state: 'failed',
      driving: false,
      terminal_reason: { reason: 'step_failed', step_index: 1, command_state: 'failed', detail: 'boom' },
    });

    // Success path
    const onChunkOk = vi.fn();
    const onCompleteOk = vi.fn();
    const onErrorOk = vi.fn();
    vi.spyOn(TauriApi, 'streamAiChat').mockImplementationOnce(
      async (_chatId, _msgs, _ctx, onChunk, onDone) => {
        onChunk('Part 1. ');
        onChunk('Part 2.');
        onDone();
        return () => {};
      }
    );
    await summarizeAgentRunFlow(snap, '', baseContext, undefined, 'Summary failed', {
      onChunk: onChunkOk,
      onComplete: onCompleteOk,
      onError: onErrorOk,
    });
    expect(onChunkOk).toHaveBeenNthCalledWith(1, 'Part 1. ');
    expect(onChunkOk).toHaveBeenNthCalledWith(2, 'Part 1. Part 2.');
    expect(onCompleteOk).toHaveBeenCalledWith('Part 1. Part 2.');
    expect(onErrorOk).not.toHaveBeenCalled();

    // Empty-output failure path
    const onCompleteEmpty = vi.fn();
    const onErrorEmpty = vi.fn();
    vi.spyOn(TauriApi, 'streamAiChat').mockImplementationOnce(
      async (_chatId, _msgs, _ctx, _onChunk, onDone) => {
        onDone();
        return () => {};
      }
    );
    await summarizeAgentRunFlow(snap, '', baseContext, undefined, 'Summary failed', {
      onChunk: vi.fn(),
      onComplete: onCompleteEmpty,
      onError: onErrorEmpty,
    });
    expect(onCompleteEmpty).not.toHaveBeenCalled();
    expect(onErrorEmpty).toHaveBeenCalledWith('Summary failed');

    // Rejected promise path
    const onErrorReject = vi.fn();
    vi.spyOn(TauriApi, 'streamAiChat').mockRejectedValueOnce(new Error('offline'));
    await summarizeAgentRunFlow(snap, '', baseContext, undefined, 'Summary failed', {
      onChunk: vi.fn(),
      onComplete: vi.fn(),
      onError: onErrorReject,
    });
    expect(onErrorReject).toHaveBeenCalledWith('Summary failed: offline');
    expect(snap.state).toBe('failed');
  });

  it('reconnects non-terminal tracked runs on tab return, skips terminal runs, and exposes aria-live status', () => {
    expect(shouldReconnectAgentRun(null)).toBe(false);
    expect(shouldReconnectAgentRun(makeSnapshot({ state: 'running', driving: true }))).toBe(true);
    expect(shouldReconnectAgentRun(makeSnapshot({ state: 'awaiting_approval', driving: false }))).toBe(true);
    expect(shouldReconnectAgentRun(makeSnapshot({ state: 'completed', driving: false }))).toBe(false);
    expect(shouldReconnectAgentRun(makeSnapshot({ state: 'failed', driving: false }))).toBe(false);
    expect(shouldReconnectAgentRun(makeSnapshot({ state: 'cancelled', driving: false }))).toBe(false);

    const html = renderToStaticMarkup(
      <I18nProvider language="en-US">
        <AgentRunPanel
          cwd={baseContext.cwd}
          context={baseContext}
          initialSnapshot={makeSnapshot({ state: 'running', driving: true })}
        />
      </I18nProvider>
    );
    expect(html).toContain('role="status"');
    expect(html).toContain('aria-live="polite"');
    expect(html).toContain('aria-atomic="true"');
    expect(html).toContain('aria-label="Refresh Run"');
    expect(html).toContain('aria-label="Describe the task for Waddle Dock Agent to plan and run..."');
  });

  it('renders open-in-editor buttons for real file:line references in terminal_error and omits when absent (Step 8.9)', () => {
    const withRefHtml = renderToStaticMarkup(
      <I18nProvider language="en-US">
        <AgentRunPanel
          cwd="/home/user/project"
          context={baseContext}
          initialSnapshot={makeSnapshot({
            state: 'failed',
            driving: false,
            terminal_error: 'Build failed at src/main.rs:42:7',
          })}
          onOpenFile={vi.fn()}
        />
      </I18nProvider>
    );
    expect(withRefHtml).toContain('data-testid="agent-error-jump-links"');
    expect(withRefHtml).toContain('Open in Editor (main.rs:42)');
    expect(withRefHtml).toContain('title="/home/user/project/src/main.rs:42"');

    const withoutRefHtml = renderToStaticMarkup(
      <I18nProvider language="en-US">
        <AgentRunPanel
          cwd="/home/user/project"
          context={baseContext}
          initialSnapshot={makeSnapshot({
            state: 'failed',
            driving: false,
            terminal_error: 'Command exited with status 1',
          })}
          onOpenFile={vi.fn()}
        />
      </I18nProvider>
    );
    expect(withoutRefHtml).not.toContain('agent-error-jump-links');
    expect(withoutRefHtml).not.toContain('editor-line-jump-btn');

    const src = fs.readFileSync(
      path.resolve(process.cwd(), 'src/components/AgentRunPanel.tsx'),
      'utf8'
    );
    expect(src).toContain('extractFileLineReferences(step.output_masked, cwd)');
    expect(src).toContain('onOpenFile(ref.resolvedPath, ref.line)');
  });

  it('resolves display state cleanly across idle, generating, and snapshot phases', () => {
    const previousSnap = makeSnapshot({ run_id: 'run_prev', state: 'awaiting_approval', driving: false });
    const nextSnap = makeSnapshot({ run_id: 'run_next', state: 'running', driving: true });

    // Before start
    expect(getAgentRunDisplayState(false, null)).toBe('empty');
    expect(getAgentRunDisplayState(false, previousSnap)).toBe('snapshot');

    // While generating (regardless of snapshot presence)
    expect(getAgentRunDisplayState(true, null)).toBe('generating');
    expect(getAgentRunDisplayState(true, previousSnap)).toBe('generating');

    // After completion
    expect(getAgentRunDisplayState(false, nextSnap)).toBe('snapshot');
  });
});
