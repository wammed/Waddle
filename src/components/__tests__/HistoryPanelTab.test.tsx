import { describe, it, expect, vi } from 'vitest';
import { renderToStaticMarkup } from 'react-dom/server';
import { I18nProvider } from '../../i18n';
import { TauriApi } from '../../services/tauriApi';
import type { ExecutionRecord } from '../../types';
import {
  CollapsibleStepRow,
  formatExecutionStatusBadge,
  formatExecutionDuration,
  type CollapsibleStepRowLabels,
} from '../CollapsibleStepRow';
import {
  HistoryPanelTab,
  HistoryStatusNoticeBanner,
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
    expect(html).toContain('Current Session');
    expect(html).toContain('Prune');
    expect(html).toContain('Clear All');
    const auditMethods = Object.keys(TauriApi).filter((key) =>
      key.toLowerCase().includes('audit')
    );
    expect(auditMethods).toEqual(['historyQueryAuditLog']);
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
