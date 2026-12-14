import { describe, it, expect, vi } from 'vitest';
import { renderToStaticMarkup } from 'react-dom/server';
import { SettingsModal } from '../SettingsModal';
import { AppConfig } from '../../types';
import { translations } from '../../i18n';

vi.mock('@tauri-apps/api/webview', () => ({
  getCurrentWebview: vi.fn(() => ({
    onDragDropEvent: vi.fn(),
  })),
}));

vi.mock('@tauri-apps/plugin-opener', () => ({
  openUrl: vi.fn(),
}));

const mockConfigEn: AppConfig = {
  general: {
    language: 'en-US',
  },
  ai: {
    provider: 'ollama',
    ollama_endpoint: 'http://127.0.0.1:11434',
    ollama_model: 'llama3.2',
    openai_compat_endpoint: 'http://127.0.0.1:1234/v1',
    openai_compat_model: '',
    temperature: 0.7,
  },
  terminal: {
    font_family: 'monospace',
    font_size: 14,
    theme: 'default',
    cursor_style: 'block',
    cursor_blink: true,
    opacity: 0.95,
    scrollback: 5000,
  },
  git: {
    enabled: true,
    restrict_to_github: true,
  },
  kitty_graphics: {
    enabled: true,
    max_dimension: 4096,
    max_payload_mb: 16,
    cache_limit_mb: 256,
    allowed_dir: '/home/user/Pictures',
  },
  editor: {
    autosave: true,
  },
};

const mockConfigJa: AppConfig = {
  ...mockConfigEn,
  general: {
    language: 'ja',
  },
};

describe('SettingsModal - About / Licenses Section', () => {
  it('renders the About / Licenses section in English when language is en-US', () => {
    const html = renderToStaticMarkup(
      <SettingsModal
        isOpen={true}
        onClose={() => {}}
        config={mockConfigEn}
        onSaveConfig={() => {}}
      />
    );

    // Section title and About card
    expect(html).toContain('settings-about-licenses-section');
    expect(html).toContain('About / Licenses');
    expect(html).toContain('AI-native Linux terminal environment');
    expect(html).toContain('v0.1.0 · MIT License');

    // Acknowledgements
    expect(html).toContain('Acknowledgements');
    expect(html).toContain('Waddle is built with and inspired by open-source projects');

    // Verify verified OSS projects are present
    expect(html).toContain('Tauri');
    expect(html).toContain('React');
    expect(html).toContain('Rust');
    expect(html).toContain('Vite');
    expect(html).toContain('xterm.js');
    expect(html).toContain('Prism.js');
    expect(html).toContain('Lucide Icons');

    // Verify libcosmic is NOT included as a dependency
    expect(html).not.toContain('libcosmic');

    // Licenses & Compliance
    expect(html).toContain('Licenses &amp; Third-Party Compliance');
    expect(html).toContain('View LICENSES.md');
    expect(html).toContain('View LICENSE (MIT)');
    expect(html).toContain('GitHub Repository');

    // Fonts policy (Nerd Fonts not bundled / user installed)
    expect(html).toContain('Waddle supports locally installed Nerd Fonts but does not bundle or redistribute Nerd Font files');
    expect(html).toContain('Users are responsible for obtaining and licensing fonts installed on their system');
  });

  it('renders the About / Licenses section in Japanese when language is ja', () => {
    const html = renderToStaticMarkup(
      <SettingsModal
        isOpen={true}
        onClose={() => {}}
        config={mockConfigJa}
        onSaveConfig={() => {}}
      />
    );

    // Section title and About card in Japanese
    expect(html).toContain('settings-about-licenses-section');
    expect(html).toContain('About / ライセンス');
    expect(html).toContain('AIネイティブなLinuxターミナル環境');
    expect(html).toContain('Waddle本体はMIT Licenseのもとで公開されているオープンソースソフトウェアです');

    // Acknowledgements in Japanese
    expect(html).toContain('Acknowledgements (謝辞)');
    expect(html).toContain('Waddleは、Tauri、React、Prism.js、xterm.js、Lucide Icons、Rust、Viteなどのオープンソースプロジェクトによって構築され、インスピレーションを受けています');

    // Licenses & Compliance in Japanese
    expect(html).toContain('ライセンスとサードパーティ適合性');
    expect(html).toContain('LICENSES.ja.md を開く');
    expect(html).toContain('LICENSE (MIT) を開く');
    expect(html).toContain('GitHubリポジトリ');

    // Fonts policy in Japanese (verbatim match)
    expect(html).toContain('WaddleはローカルにインストールされたNerd Fontsをサポートしていますが、Nerd Fontファイルをバンドルまたは再配布していません');
    expect(html).toContain('ユーザー自身がシステムにインストールするフォントの取得およびライセンスについて責任を負います');
  });

  it('renders the Waddle brand icon in both the modal top header and About hero card', () => {
    const html = renderToStaticMarkup(
      <SettingsModal
        isOpen={true}
        onClose={() => {}}
        config={mockConfigEn}
        onSaveConfig={() => {}}
      />
    );

    // Verify modal top header has the Waddle icon and updated title
    expect(html).toContain('class="ai-modal-header"');
    expect(html).toContain('alt="Waddle"');
    expect(html).toContain('Waddle Settings &amp; Licenses');

    // Count occurrences of alt="Waddle" (one in top header, one in About hero card)
    const iconMatches = html.match(/alt="Waddle"/g);
    expect(iconMatches).not.toBeNull();
    expect(iconMatches?.length).toBeGreaterThanOrEqual(2);
  });

  it('renders Waddle 設定 &amp; ライセンス in modal top header when language is ja', () => {
    const html = renderToStaticMarkup(
      <SettingsModal
        isOpen={true}
        onClose={() => {}}
        config={mockConfigJa}
        onSaveConfig={() => {}}
      />
    );

    expect(html).toContain('Waddle 設定 &amp; ライセンス');
  });

  it('renders Shell Integration toggle checked by default (D-A1 auto) and unchecked when off', () => {
    const htmlDefault = renderToStaticMarkup(
      <SettingsModal
        isOpen={true}
        onClose={() => {}}
        config={mockConfigEn}
        onSaveConfig={() => {}}
      />
    );
    expect(htmlDefault).toContain('data-testid="settings-shell-integration-toggle"');
    expect(htmlDefault).toContain('Shell Integration (auto / off)');
    expect(htmlDefault).toMatch(
      /data-testid="settings-shell-integration-toggle"[^>]*checked=""/
    );

    const offConfig: AppConfig = {
      ...mockConfigJa,
      terminal: { ...mockConfigJa.terminal, shell_integration: 'off' },
    };
    const htmlOff = renderToStaticMarkup(
      <SettingsModal
        isOpen={true}
        onClose={() => {}}
        config={offConfig}
        onSaveConfig={() => {}}
      />
    );
    expect(htmlOff).toContain('Shell Integration (コマンド計測・CWD 同期)');
    expect(htmlOff).not.toMatch(
      /data-testid="settings-shell-integration-toggle"[^>]*checked=""/
    );
  });

  it('renders Command History retention policy section with 30d default and 7-90d limits', () => {
    const htmlEn = renderToStaticMarkup(
      <SettingsModal
        isOpen={true}
        onClose={() => {}}
        config={mockConfigEn}
        onSaveConfig={() => {}}
      />
    );
    expect(htmlEn).toContain('Command History &amp; Retention');
    expect(htmlEn).toContain('30d');
    expect(htmlEn).toContain('max 50 MB / 10,000 records');

    const htmlJa = renderToStaticMarkup(
      <SettingsModal
        isOpen={true}
        onClose={() => {}}
        config={{
          ...mockConfigJa,
          history: { retention_days: 45, max_size_mb: 50, max_records: 10000 },
        }}
        onSaveConfig={() => {}}
      />
    );
    expect(htmlJa).toContain('コマンド履歴の保存期間・容量');
    expect(htmlJa).toContain('45d');
  });

  it('does not render the QA & Testing section in SettingsModal', () => {
    const htmlEn = renderToStaticMarkup(
      <SettingsModal
        isOpen={true}
        onClose={() => {}}
        config={mockConfigEn}
        onSaveConfig={() => {}}
      />
    );
    expect(htmlEn).not.toContain('btn-open-test-plan-from-settings');
    expect(htmlEn).not.toContain('Quality Assurance &amp; Test Plan');

    const htmlJa = renderToStaticMarkup(
      <SettingsModal
        isOpen={true}
        onClose={() => {}}
        config={mockConfigJa}
        onSaveConfig={() => {}}
      />
    );
    expect(htmlJa).not.toContain('btn-open-test-plan-from-settings');
    expect(htmlJa).not.toContain('QA &amp; Testing');
  });
});

describe('SettingsModal - AI Backend Settings (Step 3.6)', () => {
  it('renders backend provider selector and connected state with model list and latency', () => {
    const html = renderToStaticMarkup(
      <SettingsModal
        isOpen={true}
        onClose={() => {}}
        config={{
          ...mockConfigEn,
          ai: {
            ...mockConfigEn.ai,
            provider: 'openai_compatible',
            openai_compat_endpoint: 'http://127.0.0.1:9931/v1',
            openai_compat_model: 'gemma-3-270m-it',
          },
        }}
        onSaveConfig={() => {}}
        initialAiStatus={{
          backend: 'openai_compatible',
          endpoint: 'http://127.0.0.1:9931/v1',
          state: 'connected',
          server_version: 'llama-server',
          latency_ms: 14,
          models: [
            {
              id: 'gemma-3-270m-it',
              display_name: 'gemma-3-270m-it',
              owned_by: 'llamacpp',
              context_length: 8192,
            },
          ],
          auth_status: { status: 'configured', scheme: 'bearer' },
          error: null,
          legacy_localhost_detected: false,
        }}
        initialAuthStatus={{ status: 'configured', scheme: 'bearer' }}
      />
    );

    expect(html).toContain(translations['en-US'].settings.aiBackendOpenAiCompatOption);
    expect(html).toContain('14ms');
    expect(html).toContain('gemma-3-270m-it');
    expect(html).toContain(translations['en-US'].settings.aiAuthConfiguredBadge);
    expect(html).toContain('type="password"');
  });

  it('renders warning without fabricating models when connected model list is empty', () => {
    const html = renderToStaticMarkup(
      <SettingsModal
        isOpen={true}
        onClose={() => {}}
        config={mockConfigEn}
        onSaveConfig={() => {}}
        initialAiStatus={{
          backend: 'ollama',
          endpoint: 'http://127.0.0.1:11434',
          state: 'connected',
          server_version: '0.5.0',
          latency_ms: 5,
          models: [],
          auth_status: { status: 'not_required' },
          error: null,
          legacy_localhost_detected: false,
        }}
        initialAuthStatus={{ status: 'not_required' }}
      />
    );

    expect(html).toContain(translations['en-US'].settings.aiNoModelsWarning);
    expect(html).toContain(translations['en-US'].settings.aiAuthNotRequiredBadge);
  });

  it('renders disconnected, unauthorized, and policy_blocked states with sanitized errors', () => {
    const states: Array<{
      state: 'disconnected' | 'unauthorized' | 'policy_blocked';
      expectedLabel: string;
      code: string;
      msg: string;
    }> = [
      {
        state: 'disconnected',
        expectedLabel: translations['en-US'].settings.aiStatusDisconnected,
        code: 'connection_failed',
        msg: 'Unable to reach local AI server at http://127.0.0.1:11434.',
      },
      {
        state: 'unauthorized',
        expectedLabel: translations['en-US'].settings.aiStatusUnauthorized,
        code: 'authentication_failed',
        msg: 'Authentication failed (401/403). Check Bearer token.',
      },
      {
        state: 'policy_blocked',
        expectedLabel: translations['en-US'].settings.aiStatusPolicyBlocked,
        code: 'security_policy_blocked',
        msg: 'Blocked by local-only security policy.',
      },
    ];

    for (const entry of states) {
      const html = renderToStaticMarkup(
        <SettingsModal
          isOpen={true}
          onClose={() => {}}
          config={mockConfigEn}
          onSaveConfig={() => {}}
          initialAiStatus={{
            backend: 'ollama',
            endpoint: 'http://127.0.0.1:11434',
            state: entry.state,
            server_version: null,
            latency_ms: null,
            models: [],
            auth_status: { status: 'not_required' },
            error: { code: entry.code, message: entry.msg, retryable: false },
            legacy_localhost_detected: false,
          }}
        />
      );
      expect(html).toContain(entry.expectedLabel);
      expect(html).toContain(entry.code);
      expect(html).toContain(entry.msg);
    }
  });

  it('detects legacy localhost endpoint and offers 1-click migration without silent rewrite', () => {
    const legacyConfig: AppConfig = {
      ...mockConfigJa,
      ai: {
        ...mockConfigJa.ai,
        ollama_endpoint: 'http://localhost:11434',
      },
    };
    const html = renderToStaticMarkup(
      <SettingsModal
        isOpen={true}
        onClose={() => {}}
        config={legacyConfig}
        onSaveConfig={() => {}}
      />
    );

    expect(html).toContain('value="http://localhost:11434"');
    expect(html).toContain(translations.ja.settings.aiLegacyLocalhostTitle.replace(/"/g, '&quot;'));
    expect(html).toContain(translations.ja.settings.aiMigrateLocalhostBtn);
  });
});
