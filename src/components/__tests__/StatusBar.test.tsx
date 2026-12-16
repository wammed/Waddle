import { describe, it, expect, vi } from 'vitest';
import { renderToStaticMarkup } from 'react-dom/server';
import { StatusBar, getAiProviderStatusLabel, getShellIntegrationBadgeInfo } from '../StatusBar';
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

describe('StatusBar - AI Backend Indicator', () => {
  it('renders Ollama provider and model and switches immediately to OpenAI-Compatible when config updates', () => {
    const ollamaConfig: AppConfig = {
      ...baseConfig,
      ai: {
        ...baseConfig.ai,
        provider: 'ollama',
        ollama_model: 'CyberTielCoder:35B-A3B',
        openai_compat_endpoint: 'http://127.0.0.1:9931',
        openai_compat_model: 'ggml-org/gemma-3-270m-it-GGUF:Q8_0',
      },
    };

    const htmlOllama = renderToStaticMarkup(
      <I18nProvider language="en-US">
        <StatusBar
          cwd="/home/user/project"
          gitStatus={baseGitStatus}
          config={ollamaConfig}
          systemInfo={null}
          onOpenAiCommand={vi.fn()}
          onOpenSettings={vi.fn()}
        />
      </I18nProvider>
    );
    expect(htmlOllama).toContain('data-testid="statusbar-ai-provider"');
    expect(htmlOllama).toContain('Ollama (CyberTielCoder:35B-A3B)');
    expect(htmlOllama).not.toContain('OpenAI-Compatible');

    // Simulate config update immediately after saving OpenAI-Compatible in SettingsModal (without restart)
    const openAiCompatConfig: AppConfig = {
      ...ollamaConfig,
      ai: {
        ...ollamaConfig.ai,
        provider: 'openai_compatible',
      },
    };
    const htmlCompat = renderToStaticMarkup(
      <I18nProvider language="en-US">
        <StatusBar
          cwd="/home/user/project"
          gitStatus={baseGitStatus}
          config={openAiCompatConfig}
          systemInfo={null}
          onOpenAiCommand={vi.fn()}
          onOpenSettings={vi.fn()}
        />
      </I18nProvider>
    );
    expect(htmlCompat).toContain('OpenAI-Compatible (ggml-org/gemma-3-270m-it-GGUF:Q8_0)');
    expect(htmlCompat).not.toContain('Ollama (');
    expect(htmlCompat).not.toContain('CyberTielCoder:35B-A3B');

    // Empty OpenAI-Compatible model omits model name rather than falling back to Ollama model
    const emptyCompatModelConfig: AppConfig = {
      ...openAiCompatConfig,
      ai: {
        ...openAiCompatConfig.ai,
        openai_compat_model: '',
      },
    };
    expect(getAiProviderStatusLabel(emptyCompatModelConfig.ai)).toBe('OpenAI-Compatible');

    // Empty Ollama model preserves existing default fallback
    expect(
      getAiProviderStatusLabel({
        ...ollamaConfig.ai,
        ollama_model: '',
      })
    ).toBe('Ollama (llama3.2)');
  });
});
