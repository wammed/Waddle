import fs from 'node:fs';
import path from 'node:path';
import { describe, it, expect, vi } from 'vitest';
import { renderToStaticMarkup } from 'react-dom/server';
import { I18nProvider } from '../../i18n';
import { TauriApi } from '../../services/tauriApi';
import type { AgentAuditEntry, ExecutionRecord, WatchdogAuditEntry } from '../../types';
import {
  CollapsibleStepRow,
  formatExecutionStatusBadge,
  formatExecutionDuration,
  type CollapsibleStepRowLabels,
} from '../CollapsibleStepRow';
import {
  HistoryPanelTab,
  HistoryStatusNoticeBanner,
  WatchdogAuditEntryView,
  isWatchdogDiagnosisEvent,
  formatDbSize,
  getIntraSessionRelated,
  evaluateBeforeInsert,
} from '../HistoryPanelTab';

const defaultLabels: CollapsibleStepRowLabels = {
  insert: 'Insert to Input',
  insertBlocked: 'Blocked by Policy',
  copy: 'Copy',
  copied: 'Copied',
  deleteLabel: 'Delete record',
  cwd: 'CWD',
  origin: 'Origin',
  source: 'Source',
  sourceLabels: {
    user: 'Terminal',
    pipeline: 'Pipeline',
    agent: 'Agent',
  },
  sourceDescriptions: {
    user: 'Captured from terminal (OSC 633). For Pipeline runs, this is the terminal-side record paired with the Engine record.',
    pipeline: 'Pipeline execution record (recorded by Engine).',
    agent: 'Agent execution record (recorded by Engine).',
  },
  trust: 'Trust',
  duration: 'Duration',
  startedAt: 'Started',
  output: 'Masked Output',
  noOutput: 'No captured output',
  truncated: 'truncated',
  showMoreOutput: 'Show full stored output',
  showLessOutput: 'Collapse output',
  policySafe: 'Safe',
  policyReview: 'Review Required',
  policyBlock: 'Blocked',
  policyEvaluating: 'Evaluating command policy...',
  inconsistent: 'Execution state mismatch recorded',
  relatedEvents: 'Session Context',
  redactedInsertHint: 'Contains masked secrets ([REDACTED_*]). Replace placeholders before pressing Enter.',
  noCommandText: '(command text unavailable)',
};

function makeRecord(overrides: Partial<ExecutionRecord> = {}): ExecutionRecord {
  return {
    id: 'rec-1',
    pane_id: 'pane-1',
    terminal_id: 'term-1',
    session_id: 'sess-alpha',
    source: 'user',
    command: 'cargo test --lib',
    masked_command: 'cargo test --lib',
    command_origin: 'osc133_cmdline_url',
    status: 'completed',
    trust: 'confirmed',
    related_events: [],
    cwd: '/home/user/projects/waddle',
    started_at: 1_700_000_000_000,
    finished_at: 1_700_000_002_500,
    exit_code: 0,
    output: 'test result: ok. 10 passed',
    truncated: false,
    osc133: true,
    inconsistent: false,
    ...overrides,
  };
}

describe('HistoryPanelTab & CollapsibleStepRow helpers', () => {
  it('never fabricates exit codes when exit_code is null or status is unknown', () => {
    expect(formatExecutionStatusBadge(makeRecord({ status: 'completed', exit_code: 0 }))).toEqual({
      label: '✓ 0',
      tone: 'success',
    });
    expect(formatExecutionStatusBadge(makeRecord({ status: 'failed', exit_code: 127 }))).toEqual({
      label: '✗ 127',
      tone: 'error',
    });
    expect(formatExecutionStatusBadge(makeRecord({ status: 'failed', exit_code: null }))).toEqual({
      label: '✗ ?',
      tone: 'error',
    });
    expect(formatExecutionStatusBadge(makeRecord({ status: 'interrupted', exit_code: null }))).toEqual({
      label: 'INT',
      tone: 'warn',
    });
    expect(formatExecutionStatusBadge(makeRecord({ status: 'unknown', exit_code: null }))).toEqual({
      label: '?',
      tone: 'unknown',
    });
    expect(formatExecutionStatusBadge(makeRecord({ status: 'running', exit_code: null }))).toEqual({
      label: 'RUN',
      tone: 'running',
    });
  });

  it('formats durations and database sizes accurately', () => {
    expect(formatExecutionDuration(null, 1000)).toBe('-');
    expect(formatExecutionDuration(2000, 1000)).toBe('-');
    expect(formatExecutionDuration(1000, 1450)).toBe('450ms');
    expect(formatExecutionDuration(1000, 3500)).toBe('2.5s');
    expect(formatExecutionDuration(0, 125_000)).toBe('2m 5s');

    expect(formatDbSize(0)).toBe('0 B');
    expect(formatDbSize(512)).toBe('512 B');
    expect(formatDbSize(2048)).toBe('2.0 KB');
    expect(formatDbSize(3 * 1024 * 1024)).toBe('3.00 MB');
  });

  it('computes intra-session neighboring context strictly from loaded records', () => {
    const r1 = makeRecord({ id: '1', session_id: 'sess-A', command: 'pwd' });
    const rOther = makeRecord({ id: 'other', session_id: 'sess-B', command: 'whoami' });
    const r2 = makeRecord({ id: '2', session_id: 'sess-A', command: 'ls' });
    const r3 = makeRecord({ id: '3', session_id: 'sess-A', command: 'git status' });

    const related = getIntraSessionRelated(r2, [r1, rOther, r2, r3]);
    expect(related.map((r) => r.id)).toEqual(['1', '3']);
  });

  it('evaluates CommandPolicy before insertion and fails closed on Block or error', async () => {
    const emptyRes = await evaluateBeforeInsert('   ');
    expect(emptyRes.allowed).toBe(false);
    expect(emptyRes.evaluation.action).toBe('Block');

    const safeEval = vi.fn().mockResolvedValue({ action: 'Safe', reason: 'Read-only check' });
    expect(await evaluateBeforeInsert('git status\n', safeEval)).toEqual({
      allowed: true,
      sanitizedCommand: 'git status',
      evaluation: { action: 'Safe', reason: 'Read-only check' },
    });

    const reviewEval = vi.fn().mockResolvedValue({ action: 'Review', reason: 'Writes files' });
    expect(await evaluateBeforeInsert('rm ./tmp.log', reviewEval)).toEqual({
      allowed: true,
      sanitizedCommand: 'rm ./tmp.log',
      evaluation: { action: 'Review', reason: 'Writes files' },
    });

    const blockEval = vi.fn().mockResolvedValue({ action: 'Block', reason: 'Catastrophic delete' });
    expect(await evaluateBeforeInsert('rm -rf /', blockEval)).toEqual({
      allowed: false,
      sanitizedCommand: 'rm -rf /',
      evaluation: { action: 'Block', reason: 'Catastrophic delete' },
    });

    const throwEval = vi.fn().mockRejectedValue(new Error('IPC down'));
    const failedRes = await evaluateBeforeInsert('ls', throwEval);
    expect(failedRes.allowed).toBe(false);
    expect(failedRes.evaluation.action).toBe('Block');
  });
});

describe('CollapsibleStepRow SSR rendering', () => {
  it('renders single-line summary when collapsed without detail drawer', () => {
    const html = renderToStaticMarkup(
      <CollapsibleStepRow
        record={makeRecord({ command: 'echo hello world', masked_command: 'echo hello world' })}
        isExpanded={false}
        onToggleExpand={vi.fn()}
        labels={defaultLabels}
      />
    );
    expect(html).toContain('aria-expanded="false"');
    expect(html).toContain('echo hello world');
    expect(html).not.toContain('history-step-details');
  });

  it('renders expanded record details, masked output, related context, and disables Block insertion', () => {
    const target = makeRecord({
      id: 'rec-block',
      command: 'curl -H "Authorization: [REDACTED_BEARER]" https://example.com',
      masked_command: 'curl -H "Authorization: [REDACTED_BEARER]" https://example.com',
      output: 'secret masked output [REDACTED_TOKEN]',
      truncated: true,
      inconsistent: true,
      inconsistency_reason: 'missing OSC D',
      related_events: ['pane-focus'],
    });
    const neighbor = makeRecord({
      id: 'rec-prev',
      command: 'git diff',
      masked_command: 'git diff',
      status: 'completed',
      exit_code: 0,
    });

    const html = renderToStaticMarkup(
      <CollapsibleStepRow
        record={target}
        isExpanded={true}
        onToggleExpand={vi.fn()}
        policyEval={{ action: 'Block', reason: 'Blocked dangerous network exfiltration' }}
        relatedContext={[neighbor]}
        onInsertCommand={vi.fn()}
        onDeleteRecord={vi.fn()}
        labels={defaultLabels}
      />
    );

    expect(html).toContain('aria-expanded="true"');
    expect(html).toContain('history-step-details');
    expect(html).toContain('secret masked output [REDACTED_TOKEN]');
    expect(html).toContain('truncated');
    expect(html).toContain('missing OSC D');
    expect(html).toContain('git diff');
    expect(html).toContain('pane-focus');
    expect(html).toContain('Blocked dangerous network exfiltration');
    expect(html).toContain('policy-tier-banner history-policy-banner block');
    expect(html).toContain('data-policy-action="Block"');
    expect(html).toContain('Blocked by Policy');
    expect(html).toContain('disabled=""');
  });

  it('shows redacted placeholder warning and distinct Review styling/button when allowed for manual insertion', () => {
    const rec = makeRecord({
      masked_command: 'export API_KEY=[REDACTED_API_KEY]',
      command: 'export API_KEY=[REDACTED_API_KEY]',
    });

    const html = renderToStaticMarkup(
      <CollapsibleStepRow
        record={rec}
        isExpanded={true}
        onToggleExpand={vi.fn()}
        policyEval={{ action: 'Review', reason: 'Modifies environment' }}
        onInsertCommand={vi.fn()}
        labels={defaultLabels}
      />
    );

    expect(html).toContain('Review Required');
    expect(html).toContain('policy-tier-banner history-policy-banner review');
    expect(html).toContain('data-policy-action="Review"');
    expect(html).toContain('history-action-btn primary review');
    expect(html).toContain('Insert to Input');
    expect(html).toContain('Replace placeholders before pressing Enter');

    const safeHtml = renderToStaticMarkup(
      <CollapsibleStepRow
        record={rec}
        isExpanded={true}
        onToggleExpand={vi.fn()}
        policyEval={{ action: 'Safe', reason: 'Read-only command' }}
        onInsertCommand={vi.fn()}
        labels={defaultLabels}
      />
    );
    expect(safeHtml).toContain('policy-tier-banner history-policy-banner safe');
    expect(safeHtml).toContain('data-policy-action="Safe"');
    expect(safeHtml).not.toContain('history-action-btn primary review');
  });
});

describe('HistoryPanelTab SSR rendering', () => {
  it('renders separated Command History and Agent Audit Log sub-views and filters', () => {
    const html = renderToStaticMarkup(
      <I18nProvider language="en-US">
        <HistoryPanelTab activeSessionId="sess-123" onInsertCommand={vi.fn()} />
      </I18nProvider>
    );

    expect(html).toContain('Command History');
    expect(html).toContain('Agent Audit Log');
    expect(html).toContain('Watchdog Audit');
    expect(html).toContain('Current Session');
    expect(html).toContain('Prune');
    expect(html).toContain('Clear All');
    const auditMethods = Object.keys(TauriApi).filter((key) =>
      key.toLowerCase().includes('audit')
    );
    expect(auditMethods).toEqual(['historyQueryAuditLog', 'historyQueryWatchdogAuditLog']);
  });

  it('renders top status notice banner with distinct Safe, Review, Block policy styling and icons', () => {
    const reviewHtml = renderToStaticMarkup(
      <HistoryStatusNoticeBanner
        notice={{
          tone: 'review',
          title: 'Review Required',
          message: 'Inserted into terminal input for manual review before running.',
        }}
        onDismiss={vi.fn()}
      />
    );
    expect(reviewHtml).toContain('policy-tier-banner history-status-notice review');
    expect(reviewHtml).toContain('data-policy-action="review"');
    expect(reviewHtml).toContain('<strong class="history-status-notice-title">Review Required</strong>');
    expect(reviewHtml).toContain('lucide-shield-alert');
    expect(reviewHtml).toContain('Inserted into terminal input for manual review before running.');

    const safeHtml = renderToStaticMarkup(
      <HistoryStatusNoticeBanner
        notice={{
          tone: 'safe',
          title: 'Safe',
          message: 'Inserted into active terminal input. Press Enter to execute.',
        }}
        onDismiss={vi.fn()}
      />
    );
    expect(safeHtml).toContain('policy-tier-banner history-status-notice safe');
    expect(safeHtml).toContain('data-policy-action="safe"');
    expect(safeHtml).toContain('<strong class="history-status-notice-title">Safe</strong>');
    expect(safeHtml).toContain('lucide-shield-check');

    const blockHtml = renderToStaticMarkup(
      <HistoryStatusNoticeBanner
        notice={{
          tone: 'block',
          title: 'Blocked',
          message: 'Catastrophic delete blocked',
        }}
        onDismiss={vi.fn()}
      />
    );
    expect(blockHtml).toContain('policy-tier-banner history-status-notice block');
    expect(blockHtml).toContain('data-policy-action="block"');
    expect(blockHtml).toContain('lucide-shield-ban');
  });

  it('renders explicit Watchdog diagnose button on failed/interrupted rows only, never on completed or inconsistent rows (Step 5.6)', () => {
    const failed127 = makeRecord({
      id: 'rec-127',
      command: 'cargoo build',
      masked_command: 'cargoo build',
      status: 'failed',
      exit_code: 127,
      output: 'bash: cargoo: command not found',
    });
    const failedHtml = renderToStaticMarkup(
      <CollapsibleStepRow
        record={failed127}
        isExpanded={true}
        onToggleExpand={vi.fn()}
        onDiagnoseRecord={vi.fn()}
        labels={{ ...defaultLabels, diagnoseLabel: 'Diagnose with Watchdog' }}
      />
    );
    expect(failedHtml).toContain('data-testid="history-explicit-diagnose-btn"');
    expect(failedHtml).toContain('Diagnose with Watchdog');

    const completedHtml = renderToStaticMarkup(
      <CollapsibleStepRow
        record={makeRecord({ id: 'rec-0', status: 'completed', exit_code: 0 })}
        isExpanded={true}
        onToggleExpand={vi.fn()}
        onDiagnoseRecord={vi.fn()}
        labels={{ ...defaultLabels, diagnoseLabel: 'Diagnose with Watchdog' }}
      />
    );
    expect(completedHtml).not.toContain('history-explicit-diagnose-btn');

    const inconsistentHtml = renderToStaticMarkup(
      <CollapsibleStepRow
        record={makeRecord({
          id: 'rec-inc',
          status: 'failed',
          exit_code: 1,
          inconsistent: true,
        })}
        isExpanded={true}
        onToggleExpand={vi.fn()}
        onDiagnoseRecord={vi.fn()}
        labels={{ ...defaultLabels, diagnoseLabel: 'Diagnose with Watchdog' }}
      />
    );
    expect(inconsistentHtml).not.toContain('history-explicit-diagnose-btn');
  });
});

function makeWatchdogAuditEntry(
  overrides: Partial<WatchdogAuditEntry> = {}
): WatchdogAuditEntry {
  return {
    id: 'wd-audit-1',
    session_id: 'sess-wd-1',
    event_kind: 'diagnosis_requested',
    classification: 'fatal_pattern',
    trigger: 'fatal_pattern',
    request_id: 'req-wd-1',
    cluster_id: 'cls-wd-1',
    command_masked: 'npm run dev',
    exit_code: 1,
    suppressed_count: 0,
    first_seen_at: null,
    last_seen_at: null,
    detail: 'Detected EADDRINUSE on port 3000',
    created_at: 1_766_000_005_000,
    ...overrides,
  };
}

const watchdogLabels = {
  diagnosisCardBadge: 'Diagnosis',
  suppressedCount: (count: number) => `Suppressed ×${count}`,
  firstSeen: 'First seen',
  lastSeen: 'Last seen',
  detail: 'Detail',
  requestId: 'Request ID',
  clusterId: 'Cluster ID',
  sessionId: 'Session ID',
};

describe('Phase 8 Step 8.4: Watchdog Audit sub-view & diagnosis cards', () => {
  it('classifies only the 3 authoritative diagnosis event_kind values as diagnosis cards', () => {
    expect(isWatchdogDiagnosisEvent('diagnosis_requested')).toBe(true);
    expect(isWatchdogDiagnosisEvent('diagnosis_completed')).toBe(true);
    expect(isWatchdogDiagnosisEvent('diagnosis_failed')).toBe(true);
    expect(isWatchdogDiagnosisEvent('duplicates_suppressed')).toBe(false);
    expect(isWatchdogDiagnosisEvent('unknown_event')).toBe(false);
  });

  it('renders diagnosis entries as cards with classification, trigger, command, exit, detail, and expandable IDs', () => {
    const entry = makeWatchdogAuditEntry({
      id: 'wd-diag-fail',
      event_kind: 'diagnosis_failed',
      trigger: 'explicit_user_request',
      classification: 'explicit_diagnosis',
      exit_code: 127,
      detail: 'Ollama connection refused',
    });

    const collapsedHtml = renderToStaticMarkup(
      <WatchdogAuditEntryView
        entry={entry}
        isExpanded={false}
        onToggleExpand={vi.fn()}
        labels={watchdogLabels}
      />
    );
    expect(collapsedHtml).toContain('data-testid="watchdog-diagnosis-card"');
    expect(collapsedHtml).not.toContain('data-testid="watchdog-audit-row"');
    expect(collapsedHtml).toContain('diagnosis_failed');
    expect(collapsedHtml).toContain('explicit_diagnosis');
    expect(collapsedHtml).toContain('explicit_user_request');
    expect(collapsedHtml).toContain('npm run dev');
    expect(collapsedHtml).toContain('exit 127');
    expect(collapsedHtml).toContain('Ollama connection refused');
    expect(collapsedHtml).toContain('aria-expanded="false"');
    expect(collapsedHtml).not.toContain('req-wd-1');
    expect(collapsedHtml).not.toContain('lucide-trash-2');
    expect(collapsedHtml).not.toContain('Diagnose with Watchdog');

    const expandedHtml = renderToStaticMarkup(
      <WatchdogAuditEntryView
        entry={entry}
        isExpanded={true}
        onToggleExpand={vi.fn()}
        labels={watchdogLabels}
      />
    );
    expect(expandedHtml).toContain('aria-expanded="true"');
    expect(expandedHtml).toContain('req-wd-1');
    expect(expandedHtml).toContain('cls-wd-1');
    expect(expandedHtml).toContain('sess-wd-1');
  });

  it('renders duplicates_suppressed as a normal collapsible row with count and first/last seen times', () => {
    const suppressed = makeWatchdogAuditEntry({
      id: 'wd-sup-1',
      event_kind: 'duplicates_suppressed',
      classification: 'fatal_pattern',
      trigger: 'fatal_pattern',
      suppressed_count: 4,
      first_seen_at: 1_766_000_000_000,
      last_seen_at: 1_766_000_004_000,
      detail: 'Suppressed 4 duplicate fatal alerts',
    });

    const collapsedHtml = renderToStaticMarkup(
      <WatchdogAuditEntryView
        entry={suppressed}
        isExpanded={false}
        onToggleExpand={vi.fn()}
        labels={watchdogLabels}
      />
    );
    expect(collapsedHtml).toContain('data-testid="watchdog-audit-row"');
    expect(collapsedHtml).not.toContain('data-testid="watchdog-diagnosis-card"');
    expect(collapsedHtml).toContain('data-testid="watchdog-suppressed-meta"');
    expect(collapsedHtml).toContain('Suppressed ×4');
    expect(collapsedHtml).toContain('First seen:');
    expect(collapsedHtml).toContain('Last seen:');
    expect(collapsedHtml).not.toContain('req-wd-1');
    expect(collapsedHtml).not.toContain('lucide-trash-2');

    const expandedHtml = renderToStaticMarkup(
      <WatchdogAuditEntryView
        entry={suppressed}
        isExpanded={true}
        onToggleExpand={vi.fn()}
        labels={watchdogLabels}
      />
    );
    expect(expandedHtml).toContain('Suppressed 4 duplicate fatal alerts');
    expect(expandedHtml).toContain('req-wd-1');
    expect(expandedHtml).toContain('cls-wd-1');
    expect(expandedHtml).toContain('sess-wd-1');
  });

  it('renders empty state, read-only note, zero delete controls, and keeps Agent Audit Log separated', () => {
    const agentOnly: AgentAuditEntry[] = [
      {
        id: 'agent-only-1',
        run_id: 'run-1',
        step_index: 0,
        command_masked: 'agent-only-cmd',
        policy_action: 'AgentReview',
        policy_reason: 'Needs review',
        approval_status: 'pending',
        exit_code: null,
        created_at: 1_766_000_001_000,
      },
    ];

    const emptyHtml = renderToStaticMarkup(
      <I18nProvider language="en-US">
        <HistoryPanelTab
          activeSessionId="sess-wd-1"
          onInsertCommand={vi.fn()}
          initialSubView="watchdog"
          initialAuditEntries={agentOnly}
          initialWatchdogEntries={[]}
        />
      </I18nProvider>
    );
    expect(emptyHtml).toContain('data-testid="watchdog-audit-view"');
    expect(emptyHtml).toContain('No watchdog audit entries recorded yet.');
    expect(emptyHtml).toContain('Read-only Watchdog diagnosis &amp; suppression audit log');
    expect(emptyHtml).not.toContain('agent-only-cmd'); // never mixed
    expect(emptyHtml).not.toContain('Prune');
    expect(emptyHtml).not.toContain('Clear All');
    expect(emptyHtml).not.toContain('lucide-trash-2');

    const populatedHtml = renderToStaticMarkup(
      <I18nProvider language="ja">
        <HistoryPanelTab
          activeSessionId="sess-wd-1"
          onInsertCommand={vi.fn()}
          initialSubView="watchdog"
          initialAuditEntries={agentOnly}
          initialWatchdogEntries={[
            makeWatchdogAuditEntry({ id: 'wd-card', event_kind: 'diagnosis_completed' }),
            makeWatchdogAuditEntry({
              id: 'wd-row',
              event_kind: 'duplicates_suppressed',
              suppressed_count: 3,
              first_seen_at: 1_766_000_000_000,
              last_seen_at: 1_766_000_003_000,
            }),
          ]}
        />
      </I18nProvider>
    );
    expect(populatedHtml).toContain('Watchdog 監査');
    expect(populatedHtml).toContain('診断記録');
    expect(populatedHtml).toContain('抑制 3回');
    expect(populatedHtml).toContain('data-testid="watchdog-diagnosis-card"');
    expect(populatedHtml).toContain('data-testid="watchdog-audit-row"');
    expect(populatedHtml).not.toContain('agent-only-cmd'); // never mixed
    expect(populatedHtml).not.toContain('lucide-trash-2');
  });

  it('wires loadWatchdogAuditLog to TauriApi.historyQueryWatchdogAuditLog with HISTORY_PAGE_SIZE', () => {
    const src = fs.readFileSync(
      path.resolve(process.cwd(), 'src/components/HistoryPanelTab.tsx'),
      'utf8'
    );
    expect(src).toContain(
      'TauriApi.historyQueryWatchdogAuditLog(undefined, HISTORY_PAGE_SIZE)'
    );
    expect(src).toContain("void loadWatchdogAuditLog()");
  });

  it('renders open-in-editor buttons only on diagnosis cards with file:line references, never on suppressed rows (Step 8.9)', () => {
    const labelsWithOpen = {
      ...watchdogLabels,
      openInEditor: (target: string) => `Open in Editor (${target})`,
    };

    const diagWithRef = makeWatchdogAuditEntry({
      id: 'wd-diag-ref',
      event_kind: 'diagnosis_completed',
      detail: 'Panic in src/server.rs:88:3 when binding socket',
    });
    const diagHtml = renderToStaticMarkup(
      <WatchdogAuditEntryView
        entry={diagWithRef}
        isExpanded={false}
        onToggleExpand={vi.fn()}
        labels={labelsWithOpen}
        cwd="/repo"
        onOpenFile={vi.fn()}
      />
    );
    expect(diagHtml).toContain('data-testid="watchdog-jump-links"');
    expect(diagHtml).toContain('Open in Editor (server.rs:88)');
    expect(diagHtml).toContain('title="/repo/src/server.rs:88"');

    const diagNoRef = makeWatchdogAuditEntry({
      id: 'wd-diag-no-ref',
      event_kind: 'diagnosis_failed',
      detail: 'Ollama connection refused on 127.0.0.1:11434',
    });
    const diagNoRefHtml = renderToStaticMarkup(
      <WatchdogAuditEntryView
        entry={diagNoRef}
        isExpanded={false}
        onToggleExpand={vi.fn()}
        labels={labelsWithOpen}
        cwd="/repo"
        onOpenFile={vi.fn()}
      />
    );
    expect(diagNoRefHtml).not.toContain('watchdog-jump-links');
    expect(diagNoRefHtml).not.toContain('editor-line-jump-btn');

    const suppressedWithRef = makeWatchdogAuditEntry({
      id: 'wd-sup-ref',
      event_kind: 'duplicates_suppressed',
      suppressed_count: 2,
      detail: 'Repeated error in src/server.rs:88:3',
    });
    const suppressedHtml = renderToStaticMarkup(
      <WatchdogAuditEntryView
        entry={suppressedWithRef}
        isExpanded={true}
        onToggleExpand={vi.fn()}
        labels={labelsWithOpen}
        cwd="/repo"
        onOpenFile={vi.fn()}
      />
    );
    expect(suppressedHtml).not.toContain('watchdog-jump-links');
    expect(suppressedHtml).not.toContain('editor-line-jump-btn');
  });

  it('renders agent, pipeline, user, and unknown ExecutionRecord source labels with descriptions', () => {
    const agentRecord = makeRecord({
      id: 'eng_run-97:1:safe',
      pane_id: '',
      terminal_id: '',
      source: 'agent',
      agent_run_id: 'run-97',
      command: null,
      masked_command: '/usr/bin/pwd',
      command_origin: 'agent',
    });
    const pipelineRecord = makeRecord({
      id: 'eng_pipe_97:0:safe',
      pane_id: 'pane-pipe-97',
      terminal_id: 'pane-pipe-97',
      source: 'pipeline',
      agent_run_id: null,
      command: null,
      masked_command: 'pwd | cat',
      command_origin: 'input_tracking',
    });
    const userRecord = makeRecord({
      id: 'osc_user_1',
      source: 'user',
      masked_command: 'pwd | cat',
      command_origin: 'osc633',
    });
    const unknownRecord = makeRecord({
      id: 'unk_1',
      source: 'custom_source' as ExecutionRecord['source'],
      masked_command: 'echo hi',
    });

    const agentHtml = renderToStaticMarkup(
      <CollapsibleStepRow
        record={agentRecord}
        isExpanded={true}
        onToggleExpand={vi.fn()}
        onInsertCommand={vi.fn()}
        onCopyCommand={vi.fn()}
        onDeleteRecord={vi.fn()}
        labels={defaultLabels}
      />
    );
    expect(agentHtml).toContain('title="Agent execution record (recorded by Engine)."');
    expect(agentHtml).toContain('>Agent<');
    expect(agentHtml).toContain('Agent — Agent execution record (recorded by Engine).');
    expect(agentHtml).toContain('/usr/bin/pwd');

    const pipelineHtml = renderToStaticMarkup(
      <CollapsibleStepRow
        record={pipelineRecord}
        isExpanded={true}
        onToggleExpand={vi.fn()}
        onInsertCommand={vi.fn()}
        onCopyCommand={vi.fn()}
        onDeleteRecord={vi.fn()}
        labels={defaultLabels}
      />
    );
    expect(pipelineHtml).toContain('title="Pipeline execution record (recorded by Engine)."');
    expect(pipelineHtml).toContain('>Pipeline<');
    expect(pipelineHtml).toContain('Pipeline — Pipeline execution record (recorded by Engine).');
    expect(pipelineHtml).toContain('pwd | cat');

    const userHtml = renderToStaticMarkup(
      <CollapsibleStepRow
        record={userRecord}
        isExpanded={true}
        onToggleExpand={vi.fn()}
        onInsertCommand={vi.fn()}
        onCopyCommand={vi.fn()}
        onDeleteRecord={vi.fn()}
        labels={defaultLabels}
      />
    );
    expect(userHtml).toContain(
      'title="Captured from terminal (OSC 633). For Pipeline runs, this is the terminal-side record paired with the Engine record."'
    );
    expect(userHtml).toContain('>Terminal<');
    expect(userHtml).toContain(
      'Terminal — Captured from terminal (OSC 633). For Pipeline runs, this is the terminal-side record paired with the Engine record.'
    );

    const unknownHtml = renderToStaticMarkup(
      <CollapsibleStepRow
        record={unknownRecord}
        isExpanded={true}
        onToggleExpand={vi.fn()}
        onInsertCommand={vi.fn()}
        onCopyCommand={vi.fn()}
        onDeleteRecord={vi.fn()}
        labels={defaultLabels}
      />
    );
    expect(unknownHtml).toContain('>custom_source<');
    expect(unknownHtml).not.toContain('custom_source —');

    // Japanese labels check
    const jaHtml = renderToStaticMarkup(
      <CollapsibleStepRow
        record={userRecord}
        isExpanded={true}
        onToggleExpand={vi.fn()}
        onInsertCommand={vi.fn()}
        onCopyCommand={vi.fn()}
        onDeleteRecord={vi.fn()}
        labels={{
          ...defaultLabels,
          source: '実行種別',
          sourceLabels: {
            user: 'ターミナル',
            pipeline: 'Pipeline',
            agent: 'Agent',
          },
          sourceDescriptions: {
            user: 'ターミナルで捕捉した記録（OSC 633）。Pipeline 実行では、Engine の記録と同じ実行のターミナル側の記録',
            pipeline: 'Pipeline の実行記録（Engine が記録）',
            agent: 'Agent の実行記録（Engine が記録）',
          },
        }}
      />
    );
    expect(jaHtml).toContain('>ターミナル<');
    expect(jaHtml).toContain(
      'title="ターミナルで捕捉した記録（OSC 633）。Pipeline 実行では、Engine の記録と同じ実行のターミナル側の記録"'
    );
  });
});
