import React from 'react';
import { describe, it, expect, vi } from 'vitest';
import { renderToStaticMarkup } from 'react-dom/server';
import {
  StatusBar,
  StatusBarAiIndicator,
  getAiConnectionBadgeInfo,
  getAiProviderStatusLabel,
  getShellIntegrationBadgeInfo,
} from '../StatusBar';
import { AppConfig, GitStatus, ShellIntegrationStatus } from '../../types';
import { I18nProvider, translations } from '../../i18n';
import {
  AiConnectionStatusSnapshot,
  getAiConnectionTarget,
} from '../../services/aiConnectionStatus';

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

    const offConfig: AppConfig = {
      ...baseConfig,
      terminal: { ...baseConfig.terminal, shell_integration: 'off' },
    };
    const enOff = getShellIntegrationBadgeInfo(offConfig, undefined, translations['en-US']);
    expect(enOff.tooltip).not.toMatch(/[\u3040-\u30ff\u3400-\u9fff]/);
    expect(getShellIntegrationBadgeInfo(baseConfig, undefined, translations['en-US']).tooltip).not.toMatch(
      /[\u3040-\u30ff\u3400-\u9fff]/
    );
    expect(getShellIntegrationBadgeInfo(offConfig, undefined, translations.ja).tooltip).toContain('設定で無効化中');
    expect(getShellIntegrationBadgeInfo(baseConfig, undefined, translations.ja).tooltip).toContain('セッション待機中');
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

describe('StatusBar - AI Connection Status Badge', () => {
  const findElementByTestId = (
    node: unknown,
    testId: string
  ): React.ReactElement<Record<string, unknown>> | null => {
    if (!node || typeof node !== 'object') return null;
    if (Array.isArray(node)) {
      for (const child of node) {
        const found = findElementByTestId(child, testId);
        if (found) return found;
      }
      return null;
    }
    if (!React.isValidElement(node)) return null;
    const props = node.props as Record<string, unknown>;
    if (props['data-testid'] === testId) {
      return node as React.ReactElement<Record<string, unknown>>;
    }
    if (props.children) {
      return findElementByTestId(props.children as React.ReactNode, testId);
    }
    return null;
  };

  it('renders Unknown badge by default (unverified state) without connected styling', () => {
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

    expect(html).toContain('data-testid="statusbar-ai-connection-badge"');
    expect(html).toContain('data-state="unknown"');
    expect(html).toContain('ai-badge-unknown');
    expect(html).toContain('ai-state-unknown');
    expect(html).toContain('>Unknown<');
    expect(html).not.toContain('ai-state-online');
  });

  it('renders Online, Offline (with dimmed model label), and Checking states cleanly', () => {
    const onlineStatus: AiConnectionStatusSnapshot = {
      state: 'online',
      isChecking: false,
      target: getAiConnectionTarget(baseConfig.ai),
      lastCheckedAt: 1700000000000,
      lastError: null,
      latencyMs: 24,
      serverVersion: '0.5.4',
    };

    const htmlOnline = renderToStaticMarkup(
      <I18nProvider language="en-US">
        <StatusBar
          cwd="/home/user/project"
          gitStatus={baseGitStatus}
          config={baseConfig}
          systemInfo={null}
          onOpenAiCommand={vi.fn()}
          onOpenSettings={vi.fn()}
          aiConnectionStatus={onlineStatus}
          onCheckAiConnection={vi.fn()}
        />
      </I18nProvider>
    );
    expect(htmlOnline).toContain('data-state="online"');
    expect(htmlOnline).toContain('ai-badge-online');
    expect(htmlOnline).toContain('ai-state-online');
    expect(htmlOnline).toContain('>Online<');
    expect(htmlOnline).toContain('Latency: 24ms');
    expect(htmlOnline).toContain('Endpoint: http://127.0.0.1:11434');

    const offlineStatus: AiConnectionStatusSnapshot = {
      state: 'offline',
      isChecking: false,
      target: getAiConnectionTarget(baseConfig.ai),
      lastCheckedAt: 1700000005000,
      lastError: 'Unable to connect to local AI server',
      latencyMs: null,
      serverVersion: null,
    };

    const htmlOffline = renderToStaticMarkup(
      <I18nProvider language="ja">
        <StatusBar
          cwd="/home/user/project"
          gitStatus={baseGitStatus}
          config={baseConfig}
          systemInfo={null}
          onOpenAiCommand={vi.fn()}
          onOpenSettings={vi.fn()}
          aiConnectionStatus={offlineStatus}
          onCheckAiConnection={vi.fn()}
        />
      </I18nProvider>
    );
    expect(htmlOffline).toContain('data-state="offline"');
    expect(htmlOffline).toContain('ai-badge-offline');
    expect(htmlOffline).toContain('ai-state-offline');
    expect(htmlOffline).toContain('>Offline<');
    expect(htmlOffline).toContain('エラー: Unable to connect to local AI server');

    const checkingStatus: AiConnectionStatusSnapshot = {
      ...onlineStatus,
      isChecking: true,
    };
    const htmlChecking = renderToStaticMarkup(
      <I18nProvider language="en-US">
        <StatusBar
          cwd="/home/user/project"
          gitStatus={baseGitStatus}
          config={baseConfig}
          systemInfo={null}
          onOpenAiCommand={vi.fn()}
          onOpenSettings={vi.fn()}
          aiConnectionStatus={checkingStatus}
          onCheckAiConnection={vi.fn()}
        />
      </I18nProvider>
    );
    expect(htmlChecking).toContain('data-checking="true"');
    expect(htmlChecking).toContain('aria-busy="true"');
    expect(htmlChecking).toContain('animate-spin');
    expect(htmlChecking).toContain('>Checking...<');
  });

  it('resets displayed badge to Unknown when config switches provider even if stale Online snapshot is passed', () => {
    const staleOllamaOnline: AiConnectionStatusSnapshot = {
      state: 'online',
      isChecking: false,
      target: getAiConnectionTarget(baseConfig.ai),
      lastCheckedAt: 1700000000000,
      lastError: null,
      latencyMs: 15,
      serverVersion: '0.5.4',
    };
    const compatConfig: AppConfig = {
      ...baseConfig,
      ai: {
        ...baseConfig.ai,
        provider: 'openai_compatible',
        openai_compat_endpoint: 'http://127.0.0.1:9931/v1',
        openai_compat_model: 'gemma-3-270m',
      },
    };

    const badge = getAiConnectionBadgeInfo(
      staleOllamaOnline,
      compatConfig.ai,
      translations['en-US'].statusBar
    );
    expect(badge.state).toBe('unknown');
    expect(badge.label).toBe('Unknown');
    expect(badge.endpoint).toBe('http://127.0.0.1:9931/v1');
    expect(badge.tooltip).toContain('Not checked yet');
  });

  it('opens settings when clicking model name and runs connection check (without settings) when clicking badge', () => {
    const onOpenSettings = vi.fn();
    const onCheckAiConnection = vi.fn();
    const stopPropagation = vi.fn();

    const tree = StatusBarAiIndicator({
      config: baseConfig,
      onOpenSettings,
      onCheckAiConnection,
      statusBarTranslations: translations['en-US'].statusBar,
    });

    const providerBtn = findElementByTestId(tree, 'statusbar-ai-provider');
    const badgeBtn = findElementByTestId(tree, 'statusbar-ai-connection-badge');
    expect(providerBtn).not.toBeNull();
    expect(badgeBtn).not.toBeNull();

    (providerBtn!.props.onClick as () => void)();
    expect(onOpenSettings).toHaveBeenCalledTimes(1);
    expect(onCheckAiConnection).toHaveBeenCalledTimes(0);

    (badgeBtn!.props.onClick as (e: { stopPropagation: () => void }) => void)({
      stopPropagation,
    });
    expect(stopPropagation).toHaveBeenCalledTimes(1);
    expect(onCheckAiConnection).toHaveBeenCalledTimes(1);
    expect(onOpenSettings).toHaveBeenCalledTimes(1);
  });
});
