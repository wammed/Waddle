import { describe, expect, it, vi } from 'vitest';
import type { ExecutionRecord, TerminalEvent } from '../../types';
import { OSC_FALLBACK_THRESHOLD } from '../oscParser';
import { ExecutionTracker } from '../executionTracker';

function createTracker(
  overrides: Partial<ConstructorParameters<typeof ExecutionTracker>[0]> = {}
) {
  let clock = 1000;
  const events: TerminalEvent[] = [];
  const starts: ExecutionRecord[] = [];
  const updates: ExecutionRecord[] = [];
  const completes: ExecutionRecord[] = [];

  const tracker = new ExecutionTracker({
    paneId: 'pane-1',
    terminalId: 'term-1',
    sessionId: 'sess-1',
    localHostname: 'workstation',
    initialCwd: '/home/user',
    now: () => {
      clock += 10;
      return clock;
    },
    ...overrides,
    callbacks: {
      onTerminalEvent: (ev) => events.push(ev),
      onExecutionStart: (rec) => starts.push(rec),
      onExecutionUpdate: (rec) => updates.push(rec),
      onExecutionComplete: (rec) => completes.push(rec),
      ...overrides.callbacks,
    },
  });

  return { tracker, events, starts, updates, completes };
}

describe('ExecutionTracker (Phase 2 / Step 2.2 OSC lifecycle mapping)', () => {
  it('maps OSC 7 + 133 A -> B -> 633;E -> C -> output -> D;0 and D;2 into ExecutionRecord and TerminalEvent streams', () => {
    const { tracker, events, starts, completes } = createTracker({
      expectedNonce: 'nonce_abc',
    });

    // Prompt + CWD + Input + 633;E + Start
    tracker.feedPtyOutput(
      '\x1b]7;file://workstation/home/user/proj\x07' +
        '\x1b]133;A\x07' +
        '\x1b]133;B\x07' +
        '\x1b]633;E;cargo test;nonce_abc\x07' +
        '\x1b]133;C\x07'
    );

    expect(starts).toHaveLength(1);
    const active = tracker.getActiveRecord();
    expect(active).not.toBeNull();
    expect(active?.status).toBe('running');
    expect(active?.exit_code).toBeNull();
    expect(active?.finished_at).toBeNull();
    expect(active?.osc133).toBe(true);
    expect(active?.command).toBe('cargo test');
    expect(active?.command_origin).toBe('osc633');
    expect(active?.trust).toBe('confirmed');
    expect(active?.cwd).toBe('/home/user/proj');
    expect(active?.source).toBe('user');
    expect(active?.pane_id).toBe('pane-1');
    expect(active?.terminal_id).toBe('term-1');
    expect(active?.session_id).toBe('sess-1');

    // Output + normal exit 0
    tracker.feedPtyOutput('test result: ok\r\n\x1b]133;D;0\x07');

    expect(tracker.getActiveRecord()).toBeNull();
    expect(completes).toHaveLength(1);
    const rec0 = completes[0];
    expect(rec0.status).toBe('completed');
    expect(rec0.exit_code).toBe(0);
    expect(rec0.trust).toBe('confirmed');
    expect(rec0.output).toBe('test result: ok\r\n');
    expect(rec0.finished_at).not.toBeNull();

    // Verify linked event kinds in order
    expect(events.map((e) => e.kind)).toEqual([
      'cwd_changed',
      'prompt_start',
      'command_input',
      'command_start',
      'command_end',
    ]);
    const linkedKinds = rec0.related_events.map(
      (id) => events.find((e) => e.id === id)?.kind
    );
    expect(linkedKinds).toEqual([
      'prompt_start',
      'command_input',
      'command_start',
      'command_end',
    ]);
    expect(events[4].exit_code).toBe(0);

    // Next command fails with exit code 2
    tracker.feedPtyOutput(
      '\x1b]133;A\x07\x1b]133;B\x07\x1b]633;E;false;nonce_abc\x07\x1b]133;C\x07err\x1b]133;D;2\x07'
    );
    expect(completes).toHaveLength(2);
    expect(completes[1].status).toBe('failed');
    expect(completes[1].exit_code).toBe(2);
    expect(completes[1].trust).toBe('confirmed');
    expect(tracker.getRecords()).toHaveLength(2);
  });

  it('upgrades active Running record on Fish 4.x 133;C;cmdline_url followed by 633;E;nonce', () => {
    const { tracker, starts, updates, completes } = createTracker({
      expectedNonce: 'fish_nonce',
    });

    tracker.feedPtyOutput(
      '\x1b]133;A\x07\x1b]133;B\x07' +
        '\x1b]133;C;cmdline_url=git%20status\x07' +
        '\x1b]633;E;git status --short;fish_nonce\x07'
    );

    expect(starts).toHaveLength(1);
    expect(starts[0].command_origin).toBe('osc133_cmdline_url');
    expect(starts[0].command).toBe('git status');

    expect(updates).toHaveLength(1);
    expect(updates[0].command_origin).toBe('osc633');
    expect(updates[0].command).toBe('git status --short');
    expect(updates[0].trust).toBe('confirmed');

    tracker.feedPtyOutput(' M src/app.ts\r\n\x1b]133;D;0\x07');
    expect(completes).toHaveLength(1);
    expect(completes[0].command_origin).toBe('osc633');
    expect(completes[0].command).toBe('git status --short');
    expect(completes[0].status).toBe('completed');
    expect(completes[0].exit_code).toBe(0);
  });

  it('never fabricates exit codes on missing/invalid 133;D or premature 133;A', () => {
    const { tracker, events, completes } = createTracker();

    // Missing exit code in 133;D
    tracker.feedPtyOutput(
      '\x1b]133;A\x07\x1b]133;B\x07\x1b]633;E;echo x\x07\x1b]133;C\x07x\x1b]133;D\x07'
    );
    expect(completes[0].status).toBe('unknown');
    expect(completes[0].exit_code).toBeNull();
    expect(completes[0].trust).toBe('unknown');
    expect(completes[0].inconsistent).toBe(true);
    expect(completes[0].inconsistency_reason).toBe('missing_or_invalid_exit_code');

    // Non-numeric exit code 133;D;abc
    tracker.feedPtyOutput(
      '\x1b]133;A\x07\x1b]133;B\x07\x1b]633;E;echo y\x07\x1b]133;C\x07y\x1b]133;D;abc\x07'
    );
    expect(completes[1].status).toBe('unknown');
    expect(completes[1].exit_code).toBeNull();
    expect(completes[1].trust).toBe('unknown');
    expect(completes[1].inconsistent).toBe(true);

    // Interrupted by premature 133;A before 133;D
    tracker.feedPtyOutput(
      '\x1b]133;A\x07\x1b]133;B\x07\x1b]633;E;sleep 10\x07\x1b]133;C\x07\x1b]133;A\x07'
    );
    expect(completes[2].status).toBe('unknown');
    expect(completes[2].exit_code).toBeNull();
    expect(completes[2].inconsistent).toBe(true);
    expect(completes[2].inconsistency_reason).toBe('osc_133_a_before_d');

    const incEvents = events.filter((e) => e.kind === 'osc_inconsistency');
    expect(incEvents).toHaveLength(3);
    expect(completes[2].related_events).toContain(incEvents[2].id);
  });

  it('downgrades lastCompletedRecord on isolated/duplicate 133;D spoofing during IDLE', () => {
    const { tracker, updates, completes } = createTracker();

    tracker.feedPtyOutput(
      '\x1b]133;A\x07\x1b]133;B\x07\x1b]633;E;ls\x07\x1b]133;C\x07a\x1b]133;D;0\x07'
    );
    expect(completes[0].status).toBe('completed');
    expect(completes[0].exit_code).toBe(0);

    // Spoofed duplicate D;1 while IDLE
    tracker.feedPtyOutput('\x1b]133;D;1\x07');

    const latest = tracker.getLastCompletedRecord();
    expect(latest?.status).toBe('unknown');
    expect(latest?.exit_code).toBeNull();
    expect(latest?.trust).toBe('unknown');
    expect(latest?.inconsistent).toBe(true);
    expect(latest?.inconsistency_reason).toBe('isolated_or_duplicate_osc_133_d');
    expect(updates).toHaveLength(1);
    expect(updates[0].status).toBe('unknown');
    expect(updates[0].exit_code).toBeNull();
  });

  it('handles Ctrl+C interrupts with 133;D;130 or missing D, without affecting subsequent idle commands', () => {
    const { tracker, completes } = createTracker();

    // Prompt-time Ctrl+C before command starts must not taint next command
    tracker.feedPtyOutput('\x1b]133;A\x07\x1b]133;B\x07');
    tracker.markInterrupted();
    tracker.feedPtyOutput('\x1b]633;E;echo ok\x07\x1b]133;C\x07ok\x1b]133;D;0\x07');
    expect(completes[0].status).toBe('completed');
    expect(completes[0].exit_code).toBe(0);

    // Active Ctrl+C + 133;D;130
    tracker.feedPtyOutput('\x1b]133;A\x07\x1b]133;B\x07\x1b]633;E;sleep 5\x07\x1b]133;C\x07');
    tracker.markInterrupted();
    tracker.feedPtyOutput('^C\r\n\x1b]133;D;130\x07');
    expect(completes[1].status).toBe('interrupted');
    expect(completes[1].exit_code).toBe(130);
    expect(completes[1].inconsistent).toBe(false);

    // Active Ctrl+C + premature 133;A without D
    tracker.feedPtyOutput('\x1b]133;A\x07\x1b]133;B\x07\x1b]633;E;sleep 9\x07\x1b]133;C\x07');
    tracker.markInterrupted();
    tracker.feedPtyOutput('\x1b]133;A\x07');
    expect(completes[2].status).toBe('interrupted');
    expect(completes[2].exit_code).toBeNull();
    expect(completes[2].inconsistent).toBe(true);
  });

  it('aborts in-flight command as interrupted on PTY exit and emits process_exit event', () => {
    const { tracker, events, updates, completes } = createTracker();

    tracker.feedPtyOutput('\x1b]133;A\x07\x1b]133;B\x07\x1b]633;E;top\x07\x1b]133;C\x07');
    expect(tracker.getActiveRecord()?.status).toBe('running');

    tracker.handleProcessExit();

    expect(tracker.getActiveRecord()).toBeNull();
    expect(completes).toHaveLength(1);
    expect(completes[0].status).toBe('interrupted');
    expect(completes[0].exit_code).toBeNull();
    expect(completes[0].inconsistent).toBe(true);
    expect(completes[0].inconsistency_reason).toBe('process_exit');

    const exitEvt = events.find((e) => e.kind === 'process_exit');
    expect(exitEvt).toBeDefined();
    expect(exitEvt?.command_id).toBe(completes[0].id);
    expect(updates).toHaveLength(1);
    expect(updates[0].related_events).toContain(exitEvt?.id);

    // Idle process exit still emits process_exit with OS exit code and command_id: null
    const idleTracker = createTracker();
    idleTracker.tracker.handleProcessExit(0);
    const idleExit = idleTracker.events.find((e) => e.kind === 'process_exit');
    expect(idleExit?.command_id).toBeNull();
    expect(idleExit?.exit_code).toBe(0);
    expect(idleExit?.trust).toBe('confirmed');
  });

  it('emits shell_fallback and records non-OSC fallback commands with masked_command and unknown exit code', () => {
    const onFallbackChanged = vi.fn();
    const { tracker, events, completes } = createTracker({
      callbacks: { onFallbackChanged },
    });

    for (let i = 0; i < OSC_FALLBACK_THRESHOLD - 1; i++) {
      tracker.noteManualCommandInput(`echo step_${i}`);
    }
    expect(tracker.isOscSupported()).toBe(true);
    expect(completes).toHaveLength(0);

    // Third command without OSC flips fallback mode and creates a fallback ExecutionRecord
    tracker.setFallbackCwd('/tmp/fallback-dir');
    const dummyToken = ['dummy', 'token', '0000000000'].join('_');
    tracker.noteManualCommandInput(`echo "Bearer ${dummyToken}"`);

    expect(tracker.isOscSupported()).toBe(false);
    expect(onFallbackChanged).toHaveBeenCalledWith(false);
    expect(events.some((e) => e.kind === 'shell_fallback')).toBe(true);

    expect(completes).toHaveLength(1);
    const rec = completes[0];
    expect(rec.osc133).toBe(false);
    expect(rec.command_origin).toBe('input_tracking');
    expect(rec.status).toBe('unknown');
    expect(rec.exit_code).toBeNull();
    expect(rec.trust).toBe('inferred');
    expect(rec.cwd).toBe('/tmp/fallback-dir');
    expect(rec.masked_command).not.toContain(dummyToken);
    expect(rec.masked_command).toContain('[REDACTED_BEARER_TOKEN]');
  });

  it('applies prepareNextExecution source/agent_run_id once and automatically resets to user', () => {
    const { tracker, completes } = createTracker();

    tracker.prepareNextExecution({
      source: 'agent',
      agentRunId: 'run_42',
      expectedCommand: 'git diff',
    });

    tracker.feedPtyOutput(
      '\x1b]133;A\x07\x1b]133;B\x07\x1b]633;E;git diff\x07\x1b]133;C\x07\x1b]133;D;0\x07'
    );
    tracker.feedPtyOutput(
      '\x1b]133;A\x07\x1b]133;B\x07\x1b]633;E;pwd\x07\x1b]133;C\x07\x1b]133;D;0\x07'
    );

    expect(completes).toHaveLength(2);
    expect(completes[0].source).toBe('agent');
    expect(completes[0].agent_run_id).toBe('run_42');
    expect(completes[1].source).toBe('user');
    expect(completes[1].agent_run_id).toBeNull();
  });

  it('enforces maxRecords and maxEvents bounds', () => {
    const { tracker } = createTracker({ maxRecords: 2, maxEvents: 5 });

    for (let i = 0; i < 4; i++) {
      tracker.feedPtyOutput(
        `\x1b]133;A\x07\x1b]133;B\x07\x1b]633;E;echo ${i}\x07\x1b]133;C\x07${i}\x1b]133;D;0\x07`
      );
    }

    const records = tracker.getRecords();
    expect(records).toHaveLength(2);
    expect(records.map((r) => r.command)).toEqual(['echo 2', 'echo 3']);
    expect(tracker.getEvents()).toHaveLength(5);
  });

  it('supersedes recent fallback record in-memory when matching OSC command arrives late', () => {
    const { tracker } = createTracker();
    for (let i = 0; i < OSC_FALLBACK_THRESHOLD - 1; i++) {
      tracker.noteManualCommandInput(`echo warm_${i}`);
    }
    tracker.noteManualCommandInput('echo hello');
    expect(tracker.getRecords()).toHaveLength(1);
    expect(tracker.getRecords()[0].trust).toBe('inferred');

    tracker.feedPtyOutput(
      '\x1b]133;A\x07\x1b]133;B\x07\x1b]633;E;echo hello\x07\x1b]133;C\x07hello\r\n\x1b]133;D;0\x07'
    );
    const records = tracker.getRecords();
    expect(records).toHaveLength(1);
    expect(records[0].trust).toBe('confirmed');
    expect(records[0].command_origin).toBe('osc633');
  });

  it('stops recording both OSC and fallback history when historyRecordingEnabled is false (Shell: Off)', () => {
    const { tracker, completes, starts } = createTracker({
      historyRecordingEnabled: false,
    });

    // Even fish built-in OSC 133;C;cmdline_url + D must not record history when disabled
    const stripped = tracker.feedPtyOutput(
      '\x1b]133;A\x07\x1b]133;B\x07\x1b]133;C;cmdline_url=echo%20secret\x07secret\r\n\x1b]133;D;0\x07'
    );
    expect(stripped.plainText).toBe('secret\r\n');

    for (let i = 0; i < OSC_FALLBACK_THRESHOLD + 1; i++) {
      tracker.noteManualCommandInput(`echo skipped_${i}`);
    }

    expect(starts).toHaveLength(0);
    expect(completes).toHaveLength(0);
    expect(tracker.getRecords()).toHaveLength(0);
  });
});
