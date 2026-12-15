import { describe, it, expect, vi } from 'vitest';
import { renderToStaticMarkup } from 'react-dom/server';
import { StatusBar, getShellIntegrationBadgeInfo } from '../StatusBar';
import { AppConfig, GitStatus, ShellIntegrationStatus } from '../../types';
import { I18nProvider } from '../../i18n';

const baseConfig: AppConfig = {
  general: { language: 'en-US' },
  ai: {
    provider: 'ollama',
    ollama_endpoint: 'http://127.0.0.1:11434',
    ollama_model: 'llama3.2',
    temperature: 0.2,
  },
  terminal: {
    font_family: 'monospace',
    font_size: 14,
    theme: 'waddle_dark',
    cursor_style: 'block',
    cursor_blink: true,
    opacity: 0.95,
    scrollback: 10000,
  },
};

const baseGitStatus: GitStatus = {
  is_repo: false,
  modified_count: 0,
  untracked_count: 0,
};

describe('StatusBar - Shell Integration Indicator', () => {
  it('renders Shell: Auto when session status is absent and mode defaults to auto', () => {
    const html = renderToStaticMarkup(
      <I18nProvider language="en-US">
        <StatusBar
          cwd="/home/user/project"
          gitStatus={baseGitStatus}
          config={baseConfig}
          systemInfo={null}
          onOpenAiCommand={vi.fn()}
          onOpenSettings={vi.fn()}
        />
      </I18nProvider>
    );

    expect(html).toContain('data-testid="statusbar-shell-integration"');
    expect(html).toContain('Shell: Auto');
  });

  it('renders Shell: Off when config.terminal.shell_integration is off', () => {
    const offConfig: AppConfig = {
      ...baseConfig,
      terminal: { ...baseConfig.terminal, shell_integration: 'off' },
    };
    const activeStatus: ShellIntegrationStatus = {
      mode: 'auto',
      shell_kind: 'zsh',
      state: 'active',
    };

    const html = renderToStaticMarkup(
      <I18nProvider language="ja">
        <StatusBar
          cwd="/home/user/project"
          gitStatus={baseGitStatus}
          config={offConfig}
          systemInfo={null}
          shellIntegration={activeStatus}
          onOpenAiCommand={vi.fn()}
          onOpenSettings={vi.fn()}
        />
      </I18nProvider>
    );

    expect(html).toContain('Shell: Off');
  });

  it('resolves active, fallback, disabled, and unsupported badge labels and tooltips', () => {
    expect(
      getShellIntegrationBadgeInfo(baseConfig, {
        mode: 'auto',
        shell_kind: 'fish',
        state: 'active',
      })
    ).toEqual({
      label: 'Shell: Active',
      color: '#a6e3a1',
      tooltip: 'Shell Integration: Active (FISH)',
    });

    expect(
      getShellIntegrationBadgeInfo(baseConfig, {
        mode: 'auto',
        shell_kind: 'bash',
        state: 'fallback',
        reason: 'script missing',
      })
    ).toEqual({
      label: 'Shell: Fallback',
      color: '#f9e2af',
      tooltip: 'Shell Integration: Fallback (BASH) - script missing',
    });

    expect(
      getShellIntegrationBadgeInfo(baseConfig, {
        mode: 'auto',
        shell_kind: 'unsupported',
        state: 'unsupported',
        reason: 'sh',
      })
    ).toEqual({
      label: 'Shell: Unsupported',
      color: '#f9e2af',
      tooltip: 'Shell Integration: Unsupported (UNSUPPORTED) - sh',
    });

    expect(
      getShellIntegrationBadgeInfo(baseConfig, {
        mode: 'off',
        shell_kind: 'zsh',
        state: 'disabled',
      })
    ).toEqual({
      label: 'Shell: Off',
      color: '#94a3b8',
      tooltip: 'Shell Integration: Disabled (ZSH)',
    });
  });
});
