import { describe, it, expect, vi } from 'vitest';
import { renderToStaticMarkup } from 'react-dom/server';
import { AiErrorBanner } from '../AiErrorBanner';
import { I18nProvider } from '../../i18n';
import type { TerminalContext, WatchdogAlert } from '../../types';

vi.mock('@tauri-apps/api/core', () => ({
  invoke: vi.fn(),
}));

const context: TerminalContext = {
  os: 'linux',
  shell: '/bin/bash',
  cwd: '/workspace/waddle',
};

describe('AiErrorBanner (Step 5.5)', () => {
  it('renders structured Watchdog diagnosis report with cause, uncertainties, and advisory actions', () => {
    const alert: WatchdogAlert = {
      clusterId: 'wd_clu_1',
      command: './server',
      output: 'Segmentation fault (core dumped)',
      exitCode: 139,
      trigger: 'fatal_pattern',
      initialResult: {
        status: 'succeeded',
        report: {
          request_id: 'wd_diag_1',
          cluster_id: 'wd_clu_1',
          session_id: 'sess-1',
          trigger: 'fatal_pattern',
          model_used: 'qwen2.5:7b',
          backend_kind: 'ollama',
          any_truncated: true,
          probable_cause: 'Process crashed with SIGSEGV (139)',
          evidence_facts: ['Signal 11 exit 139', 'Segmentation fault (core dumped)'],
          suggested_actions: [
            {
              title: 'Inspect core dump',
              command_suggestion: 'coredumpctl info',
              rationale: 'Identify faulting frame',
              requires_user_execution: true,
            },
          ],
          uncertainties: ['Middle lines truncated by Head/Tail budget'],
          confidence_sufficient: false,
          claims_server_stopped: false,
          server_stopped_claim_permitted: false,
          grants_execution_authority: false,
        },
      },
    };

    const html = renderToStaticMarkup(
      <I18nProvider language="en-US">
        <AiErrorBanner
          alert={alert}
          context={context}
          autoAnalyze={false}
          onDismiss={() => {}}
          onInsertCommand={() => {}}
          onExecuteCommand={() => {}}
        />
      </I18nProvider>
    );

    expect(html).toContain('Process crashed with SIGSEGV (139)');
    expect(html).toContain('Uncertainties:');
    expect(html).toContain('Middle lines truncated by Head/Tail budget');
    expect(html).toContain('coredumpctl info');
    expect(html).toContain('Insert');
    expect(html).toContain('Run Fix');

    const jaHtml = renderToStaticMarkup(
      <I18nProvider language="ja">
        <AiErrorBanner
          alert={alert}
          context={context}
          autoAnalyze={false}
          onDismiss={() => {}}
          onInsertCommand={() => {}}
          onExecuteCommand={() => {}}
        />
      </I18nProvider>
    );
    expect(jaHtml).toContain('不確実点:');
    expect(jaHtml).not.toContain('Uncertainties:');
  });

  it('renders structured diagnosis failure without unverified server-stopped assertions', () => {
    const alert: WatchdogAlert = {
      clusterId: 'wd_clu_2',
      command: './app',
      output: 'Aborted (core dumped)',
      exitCode: 134,
      trigger: 'fatal_pattern',
      initialResult: {
        status: 'failed',
        failure: {
          request_id: 'wd_diag_2',
          cluster_id: 'wd_clu_2',
          kind: 'connection_failed',
          message:
            'AI diagnosis could not connect to backend (server status unasserted without explicit connection check)',
          claims_server_stopped: false,
          server_stopped_claim_permitted: false,
        },
      },
    };

    const html = renderToStaticMarkup(
      <I18nProvider language="en-US">
        <AiErrorBanner
          alert={alert}
          context={context}
          autoAnalyze={false}
          onDismiss={() => {}}
          onInsertCommand={() => {}}
          onExecuteCommand={() => {}}
        />
      </I18nProvider>
    );

    expect(html).toContain('Watchdog diagnosis unavailable (connection failed)');
    expect(html).toContain('server status unasserted without explicit connection check');
    expect(html).not.toContain('server stopped');
    expect(html).not.toContain('Ollama stopped');
  });

  it('renders explicit investigate button when autoAnalyze is false and no initialResult is present', () => {
    const alert: WatchdogAlert = {
      clusterId: 'wd_clu_3',
      command: './worker',
      output: 'Killed',
      exitCode: 137,
      trigger: 'fatal_pattern',
    };

    const html = renderToStaticMarkup(
      <I18nProvider language="en-US">
        <AiErrorBanner
          alert={alert}
          context={context}
          autoAnalyze={false}
          onDismiss={() => {}}
          onInsertCommand={() => {}}
          onExecuteCommand={() => {}}
        />
      </I18nProvider>
    );

    expect(html).toContain('Investigate &amp; Fix with AI');
  });
});
