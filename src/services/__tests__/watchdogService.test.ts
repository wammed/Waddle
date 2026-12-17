import { describe, it, expect, vi } from 'vitest';
import type { ExecutionRecord, TerminalEvent, WatchdogIngestResponse } from '../../types';
import {
  formatWatchdogFailureDetails,
  isWatchdogAutoAnalyzeEnabled,
  isWatchdogEnabled,
  processCompletedRecordForWatchdog,
  processTerminalEventForWatchdog,
  runExplicitWatchdogDiagnosis,
} from '../watchdogService';

function makeRecord(overrides: Partial<ExecutionRecord> = {}): ExecutionRecord {
  return {
    id: 'rec-1',
    pane_id: 'pane-1',
    terminal_id: 'term-1',
    session_id: 'sess-1',
    source: 'user',
    agent_run_id: null,
    command: 'echo "error: harmless"',
    masked_command: 'echo "error: harmless"',
    command_origin: 'osc633',
    status: 'completed',
    trust: 'confirmed',
    related_events: [],
    cwd: '/tmp/work',
    started_at: 1000,
    finished_at: 1020,
    exit_code: 0,
    output: 'error: harmless',
    truncated: false,
    osc133: true,
    inconsistent: false,
    inconsistency_reason: null,
    ...overrides,
  };
}

describe('watchdogService (Step 5.5)', () => {
  it('resolves watchdog_enabled and watchdog_auto_analyze defaults and gating', () => {
    expect(isWatchdogEnabled(undefined)).toBe(true);
    expect(isWatchdogEnabled({})).toBe(true);
    expect(isWatchdogEnabled({ watchdog_enabled: true, watchdog_auto_analyze: false })).toBe(true);
    expect(isWatchdogAutoAnalyzeEnabled({ watchdog_enabled: true, watchdog_auto_analyze: false })).toBe(
      false
    );
    expect(isWatchdogEnabled({ watchdog_enabled: false, watchdog_auto_analyze: true })).toBe(false);
    expect(
      isWatchdogAutoAnalyzeEnabled({ watchdog_enabled: false, watchdog_auto_analyze: true })
    ).toBe(false);
  });

  it('stops ingestion and banner alerts completely when watchdog_enabled is false', async () => {
    const ingestFn = vi.fn<() => Promise<WatchdogIngestResponse>>();
    const onAlert = vi.fn();

    const fatalRecord = makeRecord({
      id: 'rec-segv',
      command: './app',
      masked_command: './app',
      status: 'failed',
      exit_code: 139,
      output: 'Segmentation fault (core dumped)',
    });

    const result = await processCompletedRecordForWatchdog(
      fatalRecord,
      false,
      ingestFn,
      onAlert
    );
    expect(result).toBeNull();
    expect(ingestFn).not.toHaveBeenCalled();
    expect(onAlert).not.toHaveBeenCalled();

    const exitEvent: TerminalEvent = {
      id: 'evt-exit',
      kind: 'process_exit',
      terminal_id: 'term-1',
      session_id: 'sess-1',
      pane_id: 'pane-1',
      command_id: 'rec-segv',
      timestamp_ms: 2000,
      exit_code: null,
      cwd: '/tmp/work',
      trust: 'unknown',
      detail: 'pty_process_exit',
    };
    const evResult = await processTerminalEventForWatchdog(exitEvent, false, ingestFn, onAlert);
    expect(evResult).toBeNull();
    expect(ingestFn).not.toHaveBeenCalled();
    expect(onAlert).not.toHaveBeenCalled();
  });

  it('does not show banner for zero-exit containing error/fatal strings or non-fatal/suppressed outcomes', async () => {
    const onAlert = vi.fn();

    const zeroWithErrors = makeRecord({
      command: 'cat app.log',
      masked_command: 'cat app.log',
      exit_code: 0,
      status: 'completed',
      output: 'error: something\nfatal: older crash\nSegmentation fault (core dumped)',
    });
    const zeroResponse: WatchdogIngestResponse = {
      status: 'accepted',
      should_notify: false,
      outcome: {
        event_id: 'wd_rec_1',
        session_id: 'sess-1',
        classification: {
          tier: 'record_only',
          reason: { kind: 'completed_zero' },
          server_stopped_claim_permitted: false,
        },
        is_duplicate_suppressed: false,
        notification_decision: 'none',
        correlation_cluster: null,
      },
      diagnosis_request: null,
    };

    await processCompletedRecordForWatchdog(zeroWithErrors, true, async () => zeroResponse, onAlert);
    expect(onAlert).not.toHaveBeenCalled();

    const explicitOnlyResponse: WatchdogIngestResponse = {
      status: 'accepted',
      should_notify: false,
      outcome: {
        event_id: 'wd_rec_2',
        session_id: 'sess-1',
        classification: {
          tier: 'explicit_diagnosis',
          reason: { kind: 'non_zero_exit_for_explicit_diagnosis', code: 127 },
          server_stopped_claim_permitted: false,
        },
        is_duplicate_suppressed: false,
        notification_decision: 'none',
        correlation_cluster: null,
      },
      diagnosis_request: null,
    };
    await processCompletedRecordForWatchdog(
      makeRecord({ exit_code: 127, status: 'failed' }),
      true,
      async () => explicitOnlyResponse,
      onAlert
    );
    expect(onAlert).not.toHaveBeenCalled();
  });

  it('shows banner ONLY on initial fatal pattern and suppresses duplicates', async () => {
    const onAlert = vi.fn();
    const fatalRecord = makeRecord({
      id: 'rec-fatal-1',
      command: './worker',
      masked_command: './worker',
      status: 'failed',
      exit_code: 139,
      output: 'Segmentation fault (core dumped)',
    });

    const initialResponse: WatchdogIngestResponse = {
      status: 'accepted',
      should_notify: true,
      outcome: {
        event_id: 'wd_rec_fat_1',
        session_id: 'sess-1',
        classification: {
          tier: 'fatal_pattern',
          reason: { kind: 'matched_fatal_pattern' },
          fatal_pattern: { kind: 'fatal_signal', signal: 11 },
          server_stopped_claim_permitted: false,
        },
        is_duplicate_suppressed: false,
        notification_decision: 'initial_alert',
        correlation_cluster: {
          cluster_id: 'wd_clu_1',
          session_id: 'sess-1',
          primary_pane_id: 'pane-1',
          highest_tier: 'fatal_pattern',
          primary_group_id: 'wd_grp_1',
          group_ids: ['wd_grp_1'],
          event_ids: ['wd_rec_fat_1'],
          total_event_count: 1,
          suppressed_event_count: 0,
          first_seen_at_ms: 1000,
          last_seen_at_ms: 1000,
          distinct_commands: ['./worker'],
          fatal_patterns: [{ kind: 'fatal_signal', signal: 11 }],
          representative_outputs_masked: ['Segmentation fault (core dumped)'],
          diagnosis_eligible: true,
        },
      },
      diagnosis_request: {
        request_id: 'wd_diag_wd_clu_1_fatal',
        session_id: 'sess-1',
        primary_pane_id: 'pane-1',
        cluster_id: 'wd_clu_1',
        trigger: 'fatal_pattern',
        highest_tier: 'fatal_pattern',
        total_event_count: 1,
        suppressed_event_count: 0,
        first_seen_at_ms: 1000,
        last_seen_at_ms: 1000,
        distinct_commands_masked: ['./worker'],
        fatal_patterns: [{ kind: 'fatal_signal', signal: 11 }],
        server_stopped_claim_permitted: false,
        execution_authorized: false,
      },
    };

    await processCompletedRecordForWatchdog(
      fatalRecord,
      true,
      async () => initialResponse,
      onAlert
    );
    expect(onAlert).toHaveBeenCalledTimes(1);
    expect(onAlert.mock.calls[0][0]).toMatchObject({
      clusterId: 'wd_clu_1',
      command: './worker',
      exitCode: 139,
      trigger: 'fatal_pattern',
    });

    const suppressedResponse: WatchdogIngestResponse = {
      status: 'accepted',
      should_notify: false,
      outcome: {
        ...initialResponse.outcome!,
        event_id: 'wd_rec_fat_2',
        is_duplicate_suppressed: true,
        notification_decision: 'suppressed_duplicate',
      },
      diagnosis_request: null,
    };

    await processCompletedRecordForWatchdog(
      { ...fatalRecord, id: 'rec-fatal-2' },
      true,
      async () => suppressedResponse,
      onAlert
    );
    expect(onAlert).toHaveBeenCalledTimes(1);
  });

  it('rejects explicit diagnosis when Watchdog is disabled and formats failures without unverified server claims', async () => {
    const runFn = vi.fn();
    const disabledRes = await runExplicitWatchdogDiagnosis({
      watchdogEnabled: false,
      record: makeRecord({ exit_code: 127, status: 'failed' }),
      runFn,
    });
    expect(runFn).not.toHaveBeenCalled();
    expect(disabledRes.status).toBe('failed');
    if (disabledRes.status === 'failed') {
      expect(disabledRes.failure.claims_server_stopped).toBe(false);
    }

    const formatted = formatWatchdogFailureDetails(
      {
        request_id: 'req-1',
        cluster_id: 'clu-1',
        kind: 'connection_failed',
        message: 'AI diagnosis could not connect to backend (server status unasserted)',
        claims_server_stopped: false,
        server_stopped_claim_permitted: false,
      },
      'Please check your AI API settings or network connection.'
    );
    expect(formatted.summary).toContain('connection failed');
    expect(formatted.cause).not.toContain('Ollama');
    expect(formatted.cause).not.toContain('server stopped');
  });
});
