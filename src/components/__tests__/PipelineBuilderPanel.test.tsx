import { describe, it, expect, vi, beforeEach } from 'vitest';
import fs from 'node:fs';
import path from 'node:path';
import { renderToStaticMarkup } from 'react-dom/server';
import { I18nProvider } from '../../i18n';
import type { ApprovalDisplayInfo, CommandResult, PipelinePolicyEvaluation } from '../../types';
import {
  COMMON_PRESETS,
  DEFAULT_PIPELINE_STAGES,
  INITIAL_PIPELINE_RUN_STATE,
  PipelineBuilderPanel,
  addPipelineStage,
  applyPipelinePreset,
  buildPipelineCommandRequest,
  composePipelineCommand,
  movePipelineStage,
  parseInitialPipelineStages,
  removePipelineStage,
  resetPipelineRunState,
  resolvePipelineApprovalState,
  runPipelineAction,
  updatePipelineStage,
  type PipelineApiClient,
} from '../PipelineBuilderPanel';

function makeEval(
  action: 'AgentSafe' | 'AgentReview' | 'AgentBlock',
  composed = 'ls -la | cat Cargo.toml',
  reason = 'test reason'
): PipelinePolicyEvaluation {
  return {
    action,
    reason,
    matched_pattern: null,
    composed_command: composed,
    segments: [{ index: 0, segment: composed, action, reason }],
  };
}

function makeResult(status: 'completed' | 'failed' = 'completed'): CommandResult {
  return {
    request_id: 'req-1',
    status,
    exit_code: status === 'completed' ? 0 : 1,
    trust: 'confirmed',
    provenance: 'osc',
    output_masked: 'ok',
    output_truncated: false,
    duration_ms: 42,
    started_at_ms: 1000,
    finished_at_ms: 1042,
    termination_reason: status === 'completed' ? null : 'non_zero_exit',
  };
}

function makeMockApi(overrides: Partial<PipelineApiClient> = {}): PipelineApiClient {
  return {
    pipelineEvaluate: vi.fn(async () => makeEval('AgentSafe')),
    pipelineExecuteSafe: vi.fn(async () => ({
      executed: true,
      evaluation: makeEval('AgentSafe'),
      pipeline_run_id: 'pipe_safe_1',
      result: makeResult('completed'),
    })),
    pipelineSubmitApproval: vi.fn(async () => ({
      submitted: true,
      evaluation: makeEval('AgentReview', 'cat app.log | wc -l', 'needs approval'),
      pipeline_run_id: 'pipe_rev_1',
      approval_id: 'apr_pipe_rev_1_0',
      display: null,
    })),
    pipelineExecuteApproved: vi.fn(async () => makeResult('completed')),
    agentListApprovalItems: vi.fn(async () => ({ items: [] })),
    ...overrides,
  };
}

function makeApprovalItem(state: ApprovalDisplayInfo['state']): ApprovalDisplayInfo {
  return {
    approval_id: 'apr_pipe_rev_1_0',
    run_id: 'pipe_rev_1',
    step_index: 0,
    cwd: '/workspace',
    full_command: 'cat app.log | wc -l',
    command_masked: 'cat app.log | wc -l',
    policy_action: 'AgentReview',
    policy_reason: 'needs approval',
    side_effects: {
      categories: ['read_only_or_unknown'],
      risk_level: 'low',
      may_modify_workspace: false,
      may_access_network: false,
      may_spawn_external_process: false,
      summary_text: 'read-only',
      warnings: [],
      artifact_destinations: [],
    },
    state,
    state_notice: '',
    can_execute_phase7_handoff: state === 'approved_not_executed',
    was_executed: state === 'consumed',
  };
}

describe('Phase 8 Step 8.5/8.8 & Phase 9 Step 9.4: PipelineBuilderPanel', () => {
  beforeEach(() => {
    vi.restoreAllMocks();
  });

  it('supports adding, editing, removing (min 1 guard), and reordering stages', () => {
    const added = addPipelineStage(DEFAULT_PIPELINE_STAGES);
    expect(added).toHaveLength(4);
    expect(added[3].command).toBe('grep "pattern"');

    const addedCustom = addPipelineStage(DEFAULT_PIPELINE_STAGES, 'sort -u');
    expect(addedCustom[3].command).toBe('sort -u');

    const updated = updatePipelineStage(addedCustom, '2', 'grep -E "warn|error"');
    expect(updated[1].command).toBe('grep -E "warn|error"');

    expect(movePipelineStage(updated, 0, 'up')).toBe(updated);
    expect(movePipelineStage(updated, updated.length - 1, 'down')).toBe(updated);
    const movedDown = movePipelineStage(updated, 0, 'down');
    expect(movedDown[0].id).toBe('2');
    expect(movedDown[1].id).toBe('1');
    const movedUp = movePipelineStage(movedDown, 1, 'up');
    expect(movedUp[0].id).toBe('1');

    const removed = removePipelineStage(updated, '3');
    expect(removed).toHaveLength(3);
    expect(removed.some((s) => s.id === '3')).toBe(false);

    const single = [{ id: 'only', command: 'ls -la' }];
    expect(removePipelineStage(single, 'only')).toBe(single);
  });

  it('applies presets and composes pipeline command joined with " | "', () => {
    const preset = COMMON_PRESETS[1];
    const applied = applyPipelinePreset(preset);
    expect(applied).toHaveLength(preset.stages.length);
    expect(applied[0].command).toBe('du -h --max-depth=1 .');
    expect(applied[0].explanation).toBe(preset.stages[0].explanation);
    expect(composePipelineCommand(applied)).toBe(
      'du -h --max-depth=1 . | sort -hr | head -n 10'
    );

    expect(
      composePipelineCommand([
        { id: '1', command: '  ls -la  ' },
        { id: '2', command: '   ' },
        { id: '3', command: 'grep foo' },
      ])
    ).toBe('ls -la | grep foo');
  });

  it('splits initialCommand on "|" and returns null when empty or single command', () => {
    expect(parseInitialPipelineStages(undefined)).toBeNull();
    expect(parseInitialPipelineStages('ls -la')).toBeNull();
    const parsed = parseInitialPipelineStages('cat app.log | grep error | head -n 5');
    expect(parsed).not.toBeNull();
    expect(parsed!.map((s) => s.command)).toEqual([
      'cat app.log',
      'grep error',
      'head -n 5',
    ]);
  });

  it('renders panel without modal chrome, initializes from initialCommand, and exposes Copy/Run', () => {
    const html = renderToStaticMarkup(
      <I18nProvider language="en-US">
        <PipelineBuilderPanel initialCommand="ps aux | grep node | wc -l" />
      </I18nProvider>
    );
    expect(html).toContain('data-testid="pipeline-builder-panel"');
    expect(html).toContain('ps aux | grep node | wc -l');
    expect(html).toContain('Presets:');
    expect(html).toContain('Add Pipe (|)');
    expect(html).toContain('Copy Command');
    expect(html).toContain('Run in Terminal');
    expect(html).toContain('Top 10 IPs (access log)');
    expect(html).not.toMatch(/[\u3040-\u30ff\u3400-\u9fff]/);
    expect(html).not.toContain('pipeline-modal-backdrop');
    expect(html).not.toContain('aria-label="Close"');
  });

  it('renders localized Japanese preset names and labels when language is ja', () => {
    const html = renderToStaticMarkup(
      <I18nProvider language="ja">
        <PipelineBuilderPanel initialCommand="ps aux | grep node | wc -l" />
      </I18nProvider>
    );
    expect(html).toContain('プリセット:');
    expect(html).toContain('Top 10 IP 集計 (アクセスログ)');
    expect(html).toContain('パイプ (|) を追加');
    expect(html).toContain('コマンドをコピー');
    expect(html).toContain('ターミナルで即時実行');
  });

  it('supports controlled stages for tab persistence and provides aria-labels on icon-only controls', () => {
    const preserved = [
      { id: 'p1', command: 'ls -la' },
      { id: 'p2', command: 'grep Cargo' },
    ];
    const html = renderToStaticMarkup(
      <I18nProvider language="en-US">
        <PipelineBuilderPanel stages={preserved} onStagesChange={vi.fn()} />
      </I18nProvider>
    );
    expect(html).toContain('ls -la | grep Cargo');
    expect(html).toContain('aria-label="Stage 1 command"');
    expect(html).toContain('aria-label="Stage 2 command"');
    expect(html).toContain('aria-label="Move stage up"');
    expect(html).toContain('aria-label="Move stage down"');
    expect(html).toContain('aria-label="Remove stage"');

    const uncontrolledHtml = renderToStaticMarkup(
      <I18nProvider language="en-US">
        <PipelineBuilderPanel initialCommand="echo hi | cat" />
      </I18nProvider>
    );
    expect(uncontrolledHtml).toContain('echo hi | cat');
    expect(uncontrolledHtml).not.toContain('ls -la | grep Cargo');
  });

  it('builds a Pipeline CommandRequest mirror shape (Step 9.3)', () => {
    const req = buildPipelineCommandRequest({
      requestId: 'req-pipe-1',
      segments: ['  cat app.log ', '  ', 'grep error'],
      composedCommand: 'cat app.log | grep error',
      cwd: '/workspace',
      sessionId: 'sess-1',
      paneId: 'pane-1',
    });
    expect(req).toEqual({
      request_id: 'req-pipe-1',
      source: 'pipeline',
      session_id: 'sess-1',
      pane_id: 'pane-1',
      run_id: null,
      step_index: null,
      raw_command: 'cat app.log | grep error',
      cwd: '/workspace',
      approval_ticket_id: null,
      policy_decision: null,
      approval_request_id: null,
      pipeline_segments: ['cat app.log', 'grep error'],
    });
    expect(
      buildPipelineCommandRequest({
        requestId: 'req-empty',
        segments: ['  '],
        composedCommand: 'cat app.log',
        cwd: '/workspace',
        sessionId: 'sess-1',
        paneId: 'pane-1',
      })
    ).toBeNull();
  });

  it('runs Safe pipelines immediately via evaluate -> executeSafe (Step 9.4)', async () => {
    const api = makeMockApi();
    const next = await runPipelineAction({
      current: INITIAL_PIPELINE_RUN_STATE,
      stages: [
        { id: '1', command: 'ls -la' },
        { id: '2', command: 'cat Cargo.toml' },
      ],
      sessionId: 'sess-1',
      paneId: 'pane-1',
      api,
    });
    expect(api.pipelineEvaluate).toHaveBeenCalledTimes(1);
    expect(api.pipelineExecuteSafe).toHaveBeenCalledTimes(1);
    expect(api.pipelineSubmitApproval).not.toHaveBeenCalled();
    expect(next.phase).toBe('completed');
    expect(next.result?.exit_code).toBe(0);
    expect(next.result?.duration_ms).toBe(42);
  });

  it('handles Review -> awaiting_approval -> approved_ready (no auto-exec) -> executeApproved (Step 9.4)', async () => {
    const api = makeMockApi({
      pipelineEvaluate: vi.fn(async () => makeEval('AgentReview', 'cat app.log | wc -l', 'missing operand')),
      agentListApprovalItems: vi.fn(async () => ({ items: [makeApprovalItem('approved_not_executed')] })),
    });
    const stages = [
      { id: '1', command: 'cat app.log' },
      { id: '2', command: 'wc -l' },
    ];

    // 1. First Run submits approval and stays awaiting_approval
    const awaiting = await runPipelineAction({
      current: INITIAL_PIPELINE_RUN_STATE,
      stages,
      sessionId: 'sess-1',
      paneId: 'pane-1',
      api,
    });
    expect(api.pipelineSubmitApproval).toHaveBeenCalledTimes(1);
    expect(api.pipelineExecuteSafe).not.toHaveBeenCalled();
    expect(api.pipelineExecuteApproved).not.toHaveBeenCalled();
    expect(awaiting.phase).toBe('awaiting_approval');
    expect(awaiting.pipelineRunId).toBe('pipe_rev_1');

    // 2. Checking approval transitions to approved_ready WITHOUT executing
    const ready = await runPipelineAction({
      current: awaiting,
      stages,
      sessionId: 'sess-1',
      paneId: 'pane-1',
      api,
    });
    expect(api.agentListApprovalItems).toHaveBeenCalledWith('pipe_rev_1');
    expect(api.pipelineExecuteApproved).not.toHaveBeenCalled();
    expect(ready.phase).toBe('approved_ready');

    // 3. Explicit second Run executes once via pipelineExecuteApproved
    const done = await runPipelineAction({
      current: ready,
      stages,
      sessionId: 'sess-1',
      paneId: 'pane-1',
      api,
    });
    expect(api.pipelineExecuteApproved).toHaveBeenCalledWith({
      sessionId: 'sess-1',
      paneId: 'pane-1',
      pipelineRunId: 'pipe_rev_1',
      segments: ['cat app.log', 'wc -l'],
    });
    expect(done.phase).toBe('completed');
    expect(done.pipelineRunId).toBeNull();
  });

  it('handles denied/timed_out approvals and resets pending state on stage change (Step 9.4)', () => {
    const awaiting = {
      ...INITIAL_PIPELINE_RUN_STATE,
      phase: 'awaiting_approval' as const,
      pipelineRunId: 'pipe_rev_1',
      approvalId: 'apr_pipe_rev_1_0',
    };
    const denied = resolvePipelineApprovalState(awaiting, [makeApprovalItem('denied')]);
    expect(denied.phase).toBe('failed');
    expect(denied.notice).toBe('denied');
    expect(denied.pipelineRunId).toBeNull();

    const timedOut = resolvePipelineApprovalState(awaiting, [makeApprovalItem('timed_out')]);
    expect(timedOut.phase).toBe('failed');
    expect(timedOut.notice).toBe('timed_out');
    expect(timedOut.pipelineRunId).toBeNull();

    const reset = resetPipelineRunState();
    expect(reset).toEqual(INITIAL_PIPELINE_RUN_STATE);
  });

  it('blocks AgentBlock pipelines and disables Run button in rendered UI (Step 9.4)', async () => {
    const api = makeMockApi({
      pipelineEvaluate: vi.fn(async () => makeEval('AgentBlock', 'cat a | rm -f a', 'forbidden rm')),
    });
    const blocked = await runPipelineAction({
      current: INITIAL_PIPELINE_RUN_STATE,
      stages: [
        { id: '1', command: 'cat a' },
        { id: '2', command: 'rm -f a' },
      ],
      sessionId: 'sess-1',
      paneId: 'pane-1',
      api,
    });
    expect(blocked.phase).toBe('blocked');
    expect(api.pipelineExecuteSafe).not.toHaveBeenCalled();
    expect(api.pipelineSubmitApproval).not.toHaveBeenCalled();

    const blockedHtml = renderToStaticMarkup(
      <I18nProvider language="en-US">
        <PipelineBuilderPanel initialRunState={blocked} />
      </I18nProvider>
    );
    expect(blockedHtml).toContain('data-testid="pipeline-status-blocked"');
    expect(blockedHtml).toContain('forbidden rm');
    expect(blockedHtml).toMatch(/data-testid="pipeline-run-btn"[^>]*disabled=""/);

    const awaitingHtml = renderToStaticMarkup(
      <I18nProvider language="ja">
        <PipelineBuilderPanel
          initialRunState={{
            ...INITIAL_PIPELINE_RUN_STATE,
            phase: 'awaiting_approval',
            pipelineRunId: 'pipe_rev_1',
            approvalId: 'apr_pipe_rev_1_0',
            evaluation: makeEval('AgentReview', 'cat a | wc -l', 'missing operand'),
          }}
        />
      </I18nProvider>
    );
    expect(awaitingHtml).toContain('承認待ち');
    expect(awaitingHtml).toContain('状態を確認');
  });

  it('restores awaiting_approval banner and Check Status button across unmount/remount via onRunStateChange', async () => {
    // 1. Render initial awaiting_approval state in en-US and verify banner + button label.
    const awaitingState = {
      ...INITIAL_PIPELINE_RUN_STATE,
      phase: 'awaiting_approval' as const,
      pipelineRunId: 'pipe_remount_1',
      approvalId: 'apr_pipe_remount_1_0',
      evaluation: makeEval('AgentReview', 'cat Cargo.toml | awk \'/name/\' | wc -l', 'review'),
    };
    const initialAwaitingHtml = renderToStaticMarkup(
      <I18nProvider language="en-US">
        <PipelineBuilderPanel initialRunState={awaitingState} onRunStateChange={vi.fn()} />
      </I18nProvider>
    );
    expect(initialAwaitingHtml).toContain('data-testid="pipeline-status-awaiting_approval"');
    expect(initialAwaitingHtml).toContain('Check Status');

    // 2. Simulate run flow advancing to awaiting_approval, notifying parent, unmounting, and remounting.
    let persisted = INITIAL_PIPELINE_RUN_STATE;
    const onRunStateChange = vi.fn((next: typeof INITIAL_PIPELINE_RUN_STATE) => {
      persisted = next;
    });
    const api = makeMockApi({
      pipelineEvaluate: vi.fn(async () =>
        makeEval('AgentReview', 'cat app.log | wc -l', 'needs approval')
      ),
      agentListApprovalItems: vi.fn(async () => ({
        items: [makeApprovalItem('approved_not_executed')],
      })),
    });
    const stages = [
      { id: '1', command: 'cat app.log' },
      { id: '2', command: 'wc -l' },
    ];

    const nextAwaiting = await runPipelineAction({
      current: persisted,
      stages,
      sessionId: 'sess-1',
      paneId: 'pane-1',
      api,
    });
    onRunStateChange(nextAwaiting);
    expect(onRunStateChange).toHaveBeenCalledWith(
      expect.objectContaining({
        phase: 'awaiting_approval',
        pipelineRunId: 'pipe_rev_1',
      })
    );

    // Remount with parent-persisted state (simulates switching Agent -> Pipeline tab).
    const remountedHtml = renderToStaticMarkup(
      <I18nProvider language="en-US">
        <PipelineBuilderPanel initialRunState={persisted} onRunStateChange={onRunStateChange} />
      </I18nProvider>
    );
    expect(remountedHtml).toContain('data-testid="pipeline-status-awaiting_approval"');
    expect(remountedHtml).toContain('Check Status');

    // Advance after approval to approved_ready and confirm remounted UI shows Run Approved Pipeline.
    const nextReady = await runPipelineAction({
      current: persisted,
      stages,
      sessionId: 'sess-1',
      paneId: 'pane-1',
      api,
    });
    onRunStateChange(nextReady);
    const readyHtml = renderToStaticMarkup(
      <I18nProvider language="en-US">
        <PipelineBuilderPanel initialRunState={persisted} onRunStateChange={onRunStateChange} />
      </I18nProvider>
    );
    expect(readyHtml).toContain('data-testid="pipeline-status-approved_ready"');
    expect(readyHtml).toContain('Run Approved Pipeline');

    // 3. Verify component notifies on every runState change via useEffect and does not re-seed on initialRunState updates.
    const panelSrc = fs.readFileSync(
      path.resolve(process.cwd(), 'src/components/PipelineBuilderPanel.tsx'),
      'utf8'
    );
    expect(panelSrc).toContain('onRunStateChange?: (state: PipelineRunState) => void;');
    expect(panelSrc).toContain('onRunStateChangeRef.current?.(runState);');
    expect(panelSrc).toContain('}, [runState]);');
    expect(panelSrc).toContain('() => initialRunState ?? INITIAL_PIPELINE_RUN_STATE');
  });

  it('shows last-stage exit code note only for multi-stage executions regardless of result status', () => {
    const threeStageEval: PipelinePolicyEvaluation = {
      action: 'AgentSafe',
      reason: 'ok',
      matched_pattern: null,
      composed_command: 'cat NoSuchFile | grep foo | wc -l',
      segments: [
        { index: 0, segment: 'cat NoSuchFile', action: 'AgentSafe', reason: 'ok' },
        { index: 1, segment: 'grep foo', action: 'AgentSafe', reason: 'ok' },
        { index: 2, segment: 'wc -l', action: 'AgentSafe', reason: 'ok' },
      ],
    };
    const oneStageEval: PipelinePolicyEvaluation = {
      action: 'AgentSafe',
      reason: 'ok',
      matched_pattern: null,
      composed_command: 'pwd',
      segments: [{ index: 0, segment: 'pwd', action: 'AgentSafe', reason: 'ok' }],
    };

    const enNote =
      'Exit code is from the last stage only — a failure in an earlier stage is not reflected here';
    const jaNote =
      '終了コードは最終ステージのものです。途中のステージで失敗していても、ここには反映されません';

    // 3-stage completed (en-US) -> note shown
    const completedHtml = renderToStaticMarkup(
      <I18nProvider language="en-US">
        <PipelineBuilderPanel
          initialRunState={{
            ...INITIAL_PIPELINE_RUN_STATE,
            phase: 'completed',
            evaluation: threeStageEval,
            result: makeResult('completed'),
          }}
        />
      </I18nProvider>
    );
    expect(completedHtml).toContain('data-testid="pipeline-result-last-stage-note"');
    expect(completedHtml).toContain(enNote);

    // 3-stage failed (ja) -> note shown
    const failedJaHtml = renderToStaticMarkup(
      <I18nProvider language="ja">
        <PipelineBuilderPanel
          initialRunState={{
            ...INITIAL_PIPELINE_RUN_STATE,
            phase: 'failed',
            evaluation: threeStageEval,
            result: makeResult('failed'),
          }}
        />
      </I18nProvider>
    );
    expect(failedJaHtml).toContain(jaNote);

    // 3-stage interrupted (phase='failed', result.status='interrupted') -> note shown
    const interruptedHtml = renderToStaticMarkup(
      <I18nProvider language="en-US">
        <PipelineBuilderPanel
          initialRunState={{
            ...INITIAL_PIPELINE_RUN_STATE,
            phase: 'failed',
            evaluation: threeStageEval,
            result: {
              ...makeResult('failed'),
              status: 'interrupted',
              exit_code: 130,
              termination_reason: 'cancelled_by_user',
            },
          }}
        />
      </I18nProvider>
    );
    expect(interruptedHtml).toContain(enNote);

    // 1-stage completed -> note NOT shown
    const oneStageHtml = renderToStaticMarkup(
      <I18nProvider language="en-US">
        <PipelineBuilderPanel
          initialRunState={{
            ...INITIAL_PIPELINE_RUN_STATE,
            phase: 'completed',
            evaluation: oneStageEval,
            result: makeResult('completed'),
          }}
        />
      </I18nProvider>
    );
    expect(oneStageHtml).not.toContain('data-testid="pipeline-result-last-stage-note"');
    expect(oneStageHtml).not.toContain(enNote);
  });

  it('displays read-only Pipeline policy flag status chips reflecting allowFileCreation/allowTee', () => {
    const htmlOff = renderToStaticMarkup(
      <I18nProvider language="en-US">
        <PipelineBuilderPanel />
      </I18nProvider>
    );
    expect(htmlOff).toContain('data-testid="pipeline-policy-flags"');
    expect(htmlOff).toContain('New files: OFF');
    expect(htmlOff).toContain('tee: OFF');
    expect(htmlOff).not.toContain('agent-flag-file-creation');
    expect(htmlOff).toMatch(/data-testid="pipeline-flag-file-creation"[^>]*data-flag-enabled="false"/);
    expect(htmlOff).toMatch(/data-testid="pipeline-flag-tee"[^>]*data-flag-enabled="false"/);

    const htmlOnJa = renderToStaticMarkup(
      <I18nProvider language="ja">
        <PipelineBuilderPanel allowFileCreation={false} allowTee={true} />
      </I18nProvider>
    );
    expect(htmlOnJa).toContain('新規作成: OFF');
    expect(htmlOnJa).toContain('tee: ON');
    expect(htmlOnJa).toMatch(/data-testid="pipeline-flag-file-creation"[^>]*data-flag-enabled="false"/);
    expect(htmlOnJa).toMatch(/data-testid="pipeline-flag-tee"[^>]*data-flag-enabled="true"/);
  });
});
