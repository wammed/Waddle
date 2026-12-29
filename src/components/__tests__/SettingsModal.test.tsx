import { describe, it, expect, vi } from 'vitest';
import fs from 'node:fs';
import path from 'node:path';
import { renderToStaticMarkup } from 'react-dom/server';
import { SettingsModal } from '../SettingsModal';
import { AppConfig, AiAuthStatus, AiBackendKind, AiBackendStatusPayload } from '../../types';
import { translations } from '../../i18n';
import { TauriApi } from '../../services/tauriApi';
import { invoke } from '@tauri-apps/api/core';
import {
  applyFetchedModelSelection,
  buildCheckFailureStatus,
  executeAiStatusCheck,
  getEndpointForBackend,
  resolveEffectiveAiStatus,
  resolveEffectiveModelList,
  withBackendEndpoint,
  withBackendModel,
  withProviderSwitched,
} from '../../services/aiSettingsState';

vi.mock('@tauri-apps/api/webview', () => ({
  getCurrentWebview: vi.fn(() => ({
    onDragDropEvent: vi.fn(),
  })),
}));

vi.mock('@tauri-apps/api/core', () => ({
  invoke: vi.fn(),
  convertFileSrc: vi.fn((s: string) => s),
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
    expect(html).toContain('MIT License');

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

describe('SettingsModal - OpenAI-Compatible Provider Switch & Form Check Fixes', () => {
  const ollamaConnectedPayload: AiBackendStatusPayload = {
    backend: 'ollama',
    endpoint: 'http://127.0.0.1:11434',
    state: 'connected',
    server_version: '0.40.22',
    latency_ms: 25,
    models: [
      { id: 'frob/ternary-bonsai-2.5:latest', display_name: 'frob/ternary-bonsai-2.5:latest' },
      { id: 'llama3.2', display_name: 'llama3.2' },
    ],
    auth_status: { status: 'not_required' },
    error: null,
    legacy_localhost_detected: false,
  };

  it('never leaks Ollama status or model list into OpenAI-Compatible UI when provider or endpoint mismatches', () => {
    const compatConfig: AppConfig = {
      ...mockConfigEn,
      ai: {
        ...mockConfigEn.ai,
        provider: 'openai_compatible',
        openai_compat_endpoint: 'http://127.0.0.1:9931/v1',
        openai_compat_model: '',
      },
    };

    // 1. Stale Ollama initialAiStatus under openai_compatible provider must be ignored completely
    const htmlProviderMismatch = renderToStaticMarkup(
      <SettingsModal
        isOpen={true}
        onClose={() => {}}
        config={compatConfig}
        onSaveConfig={() => {}}
        initialAiStatus={ollamaConnectedPayload}
      />
    );
    expect(htmlProviderMismatch).toContain(translations['en-US'].settings.aiStatusDisconnected);
    expect(htmlProviderMismatch).not.toContain('0.40.22');
    expect(htmlProviderMismatch).not.toContain('frob/ternary-bonsai-2.5:latest');
    expect(htmlProviderMismatch).toContain('placeholder="model-id"');

    // 2. Stale Connected payload for 9931/v1 when endpoint input was edited to 19999 must be ignored
    const editedPortConfig: AppConfig = {
      ...mockConfigEn,
      ai: {
        ...mockConfigEn.ai,
        provider: 'openai_compatible',
        openai_compat_endpoint: 'http://127.0.0.1:19999',
        openai_compat_model: '',
      },
    };
    const staleCompatStatus: AiBackendStatusPayload = {
      backend: 'openai_compatible',
      endpoint: 'http://127.0.0.1:9931/v1',
      state: 'connected',
      server_version: null,
      latency_ms: 8,
      models: [{ id: 'ggml-org/gemma-3-270m-it-GGUF:Q8_0' }],
      auth_status: { status: 'not_required' },
      error: null,
      legacy_localhost_detected: false,
    };
    const htmlEndpointMismatch = renderToStaticMarkup(
      <SettingsModal
        isOpen={true}
        onClose={() => {}}
        config={editedPortConfig}
        onSaveConfig={() => {}}
        initialAiStatus={staleCompatStatus}
      />
    );
    expect(htmlEndpointMismatch).toContain(translations['en-US'].settings.aiStatusDisconnected);
    expect(htmlEndpointMismatch).not.toContain('ggml-org/gemma-3-270m-it-GGUF:Q8_0');

    // 3. Connected OpenAI-Compatible model list renders its own models (with empty placeholder if unselected)
    const connectedCompatHtml = renderToStaticMarkup(
      <SettingsModal
        isOpen={true}
        onClose={() => {}}
        config={compatConfig}
        onSaveConfig={() => {}}
        initialAiStatus={staleCompatStatus}
      />
    );
    expect(connectedCompatHtml).toContain('ggml-org/gemma-3-270m-it-GGUF:Q8_0');
    expect(connectedCompatHtml).toContain('-- Select model --');
    expect(connectedCompatHtml).not.toContain('frob/ternary-bonsai-2.5:latest');
  });

  it('switches providers without carrying over Ollama state, checks form endpoint, populates models from empty selection, and displays check failures', async () => {
    let aiState = { ...mockConfigEn.ai };
    let aiStatus: AiBackendStatusPayload | null = ollamaConnectedPayload;
    let authStatus: AiAuthStatus | null = { status: 'not_required' };
    let seq = 0;
    let checking = false;

    const checkedCalls: Array<{ backend: string; endpoint: string }> = [];
    let releaseSlowOllama!: () => void;
    const slowOllamaGate = new Promise<void>((resolve) => {
      releaseSlowOllama = resolve;
    });

    // 1. Start slow Ollama check while on ollama
    const req1 = ++seq;
    const pSlowOllama = executeAiStatusCheck({
      targetBackend: 'ollama',
      targetEndpoint: getEndpointForBackend(aiState, 'ollama'),
      isStillCurrent: () => seq === req1 && aiState.provider === 'ollama',
      client: {
        checkConnection: async (backend, endpoint) => {
          checkedCalls.push({ backend, endpoint });
          await slowOllamaGate;
          return ollamaConnectedPayload;
        },
        getAuthStatus: async () => ({ status: 'not_required' }),
      },
      onSuccess: (s, a) => {
        aiStatus = s;
        authStatus = a;
        aiState = applyFetchedModelSelection(aiState, 'ollama', s);
      },
      onFailure: (f) => {
        aiStatus = f;
      },
      onDone: () => {
        if (seq === req1) checking = false;
      },
    });

    // 2. Switch provider to openai_compatible -> clears prior Ollama state immediately
    seq += 1;
    aiStatus = null;
    authStatus = null;
    aiState = withProviderSwitched(aiState, 'openai_compatible');
    expect(resolveEffectiveAiStatus(aiStatus, 'openai_compatible')).toBeNull();
    expect(resolveEffectiveModelList(resolveEffectiveAiStatus(aiStatus, 'openai_compatible'))).toEqual([]);

    // Resolve slow Ollama request AFTER switch: must be discarded cleanly
    releaseSlowOllama();
    await pSlowOllama;
    expect(aiStatus).toBeNull();

    // 3. User edits endpoint in form to 9931/v1 with empty Model ID -> triggers Check Connection & Models
    seq += 1;
    aiStatus = null;
    aiState = withBackendEndpoint(aiState, 'openai_compatible', 'http://127.0.0.1:9931/v1');
    expect(aiState.openai_compat_model).toBe('');

    const reqCompatOk = ++seq;
    checking = true;
    await executeAiStatusCheck({
      targetBackend: 'openai_compatible',
      targetEndpoint: getEndpointForBackend(aiState, 'openai_compatible'),
      isStillCurrent: () =>
        seq === reqCompatOk &&
        aiState.provider === 'openai_compatible' &&
        getEndpointForBackend(aiState, 'openai_compatible') === 'http://127.0.0.1:9931/v1',
      client: {
        checkConnection: async (backend, endpoint) => {
          checkedCalls.push({ backend, endpoint });
          return {
            backend: 'openai_compatible',
            endpoint,
            state: 'connected',
            latency_ms: 11,
            server_version: null,
            models: [
              { id: 'ggml-org/gemma-3-270m-it-GGUF:Q8_0' },
              { id: 'second-local-model' },
            ],
            auth_status: { status: 'not_required' },
            error: null,
            legacy_localhost_detected: false,
          };
        },
        getAuthStatus: async () => ({ status: 'not_required' }),
      },
      onSuccess: (s, a) => {
        aiStatus = s;
        authStatus = a;
        aiState = applyFetchedModelSelection(aiState, 'openai_compatible', s);
      },
      onFailure: (f) => {
        aiStatus = f;
      },
      onDone: () => {
        if (seq === reqCompatOk) checking = false;
      },
    });

    expect(checking).toBe(false);
    expect(checkedCalls[1]).toEqual({
      backend: 'openai_compatible',
      endpoint: 'http://127.0.0.1:9931/v1',
    });
    expect(resolveEffectiveModelList(aiStatus).map((m) => m.id)).toEqual([
      'ggml-org/gemma-3-270m-it-GGUF:Q8_0',
      'second-local-model',
    ]);
    // Auto-selected after listing, and user can select another listed model + Ollama remains intact
    expect(aiState.openai_compat_model).toBe('ggml-org/gemma-3-270m-it-GGUF:Q8_0');
    aiState = withBackendModel(aiState, 'openai_compatible', 'second-local-model');
    expect(aiState.openai_compat_model).toBe('second-local-model');
    expect(aiState.ollama_endpoint).toBe('http://127.0.0.1:11434');
    expect(aiState.ollama_model).toBe('llama3.2');

    // 4. User enters non-existent port 19999 -> check throws/fails -> sanitized error rendered instead of old status
    seq += 1;
    aiStatus = null;
    aiState = withBackendEndpoint(aiState, 'openai_compatible', 'http://127.0.0.1:19999');
    const reqBadPort = ++seq;
    await executeAiStatusCheck({
      targetBackend: 'openai_compatible',
      targetEndpoint: getEndpointForBackend(aiState, 'openai_compatible'),
      isStillCurrent: () => seq === reqBadPort && aiState.provider === 'openai_compatible',
      client: {
        checkConnection: async (backend, endpoint) => {
          checkedCalls.push({ backend, endpoint });
          throw new Error(
            'Unable to connect to 127.0.0.1:19999 (header Bearer sample-bearer-token-redacted)'
          );
        },
        getAuthStatus: async () => ({ status: 'not_required' }),
      },
      onSuccess: (s, a) => {
        aiStatus = s;
        authStatus = a;
      },
      onFailure: (f) => {
        aiStatus = f;
        authStatus = f.auth_status;
      },
      onDone: () => {
        if (seq === reqBadPort) checking = false;
      },
    });

    const failedStatus = aiStatus as AiBackendStatusPayload | null;
    expect(failedStatus?.backend).toBe('openai_compatible');
    expect(failedStatus?.state).toBe('error');
    expect(failedStatus?.error?.code).toBe('connection_failed');
    expect(failedStatus?.error?.message).not.toContain('sample-bearer-token-redacted');
    expect(failedStatus?.error?.message).toContain('[REDACTED]');

    const failedHtml = renderToStaticMarkup(
      <SettingsModal
        isOpen={true}
        onClose={() => {}}
        config={{ ...mockConfigEn, ai: aiState }}
        onSaveConfig={() => {}}
        initialAiStatus={failedStatus}
        initialAuthStatus={authStatus}
      />
    );
    expect(failedHtml).toContain(translations['en-US'].settings.aiStatusError);
    expect(failedHtml).toContain('[connection_failed]');
    expect(failedHtml).not.toContain('0.40.22');
    expect(failedHtml).not.toContain('sample-bearer-token-redacted');

    // Also verify buildCheckFailureStatus directly on string error
    const directFailure = buildCheckFailureStatus(
      'openai_compatible',
      'http://127.0.0.1:19999',
      'Connection refused'
    );
    expect(directFailure.state).toBe('error');
    expect(directFailure.models).toEqual([]);
  });

  it('enforces exact Rust BackendKind serde variant names across all ai_backend_* Tauri IPC wrappers', async () => {
    // Parse Rust enum BackendKind directly so mocks cannot hide serde snake_case drift
    const errorRsPath = path.resolve(process.cwd(), 'src-tauri/src/ai_backend/error.rs');
    const errorRs = fs.readFileSync(errorRsPath, 'utf8');
    const enumMatch = errorRs.match(
      /#\[serde\(rename_all\s*=\s*"snake_case"\)\][\s\S]*?pub enum BackendKind\s*\{([\s\S]*?)\}/
    );
    expect(enumMatch).not.toBeNull();

    const enumBody = enumMatch![1];
    const toSerdeSnakeCase = (ident: string): string =>
      ident
        .replace(/([a-z0-9])([A-Z])/g, '$1_$2')
        .replace(/([A-Z]+)([A-Z][a-z])/g, '$1_$2')
        .toLowerCase();

    const rustVariants: string[] = [];
    const lines = enumBody.split('\n');
    let pendingRename: string | null = null;
    for (const line of lines) {
      const renameMatch = line.match(/#\[serde\([^\]]*rename\s*=\s*"([^"]+)"[^\]]*\)\]/);
      if (renameMatch) {
        pendingRename = renameMatch[1];
        continue;
      }
      const variantMatch = line.match(/^\s*([A-Z][A-Za-z0-9_]*)\s*,?/);
      if (variantMatch) {
        rustVariants.push(pendingRename ?? toSerdeSnakeCase(variantMatch[1]));
        pendingRename = null;
      }
    }

    // Must match frontend AiBackendKind and config.json ("ollama" | "openai_compatible")
    expect(rustVariants).toEqual(['ollama', 'openai_compatible']);

    const configRsPath = path.resolve(process.cwd(), 'src-tauri/src/config.rs');
    const configRs = fs.readFileSync(configRsPath, 'utf8');
    expect(configRs).toContain('"ollama"');
    expect(configRs).toContain('"openai_compatible"');

    const invokeMock = vi.mocked(invoke);
    invokeMock.mockReset();
    invokeMock.mockImplementation(async (cmd: string, args?: unknown) => {
      const payloadArgs = (args ?? {}) as Record<string, unknown>;
      if (
        [
          'ai_backend_check_connection',
          'ai_backend_get_auth_status',
          'ai_backend_set_auth',
          'ai_backend_clear_auth',
          'ai_backend_migrate_localhost_endpoint',
        ].includes(cmd)
      ) {
        const backendArg = String(payloadArgs.backend ?? '');
        if (!rustVariants.includes(backendArg)) {
          throw new Error(
            `invalid args 'backend' for command '${cmd}': unknown variant '${backendArg}', expected ${rustVariants.map((v) => `'${v}'`).join(' or ')}`
          );
        }
      }
      if (cmd === 'ai_backend_check_connection') {
        const backend = payloadArgs.backend as AiBackendKind;
        return {
          backend,
          endpoint: String(payloadArgs.endpoint),
          state: 'connected',
          latency_ms: 5,
          server_version: null,
          models: [],
          auth_status: { status: 'not_required' },
          error: null,
          legacy_localhost_detected: false,
        } satisfies AiBackendStatusPayload;
      }
      if (
        cmd === 'ai_backend_get_auth_status' ||
        cmd === 'ai_backend_set_auth' ||
        cmd === 'ai_backend_clear_auth'
      ) {
        return { status: 'not_required' } satisfies AiAuthStatus;
      }
      if (cmd === 'ai_backend_migrate_localhost_endpoint') {
        return 'http://127.0.0.1:1234/v1';
      }
      if (cmd === 'ai_backend_validate_endpoint') {
        return String(payloadArgs.endpoint).trim();
      }
      throw new Error(`Unexpected IPC command in test: ${cmd}`);
    });

    const hadWindow = 'window' in globalThis;
    const prevWindow = (globalThis as Record<string, unknown>).window;
    (globalThis as Record<string, unknown>).window = { __TAURI_INTERNALS__: {} };

    try {
      for (const backend of ['ollama', 'openai_compatible'] as const) {
        const ep = backend === 'ollama' ? 'http://127.0.0.1:11434' : 'http://127.0.0.1:9931/v1';
        const status = await TauriApi.aiBackendCheckConnection(backend, ep);
        expect(status.backend).toBe(backend);
        await expect(TauriApi.aiBackendGetAuthStatus(backend)).resolves.toEqual({
          status: 'not_required',
        });
        await expect(TauriApi.aiBackendSetAuth(backend, 'test-token')).resolves.toBeDefined();
        await expect(TauriApi.aiBackendClearAuth(backend)).resolves.toBeDefined();
        await expect(
          TauriApi.aiBackendMigrateLocalhostEndpoint(backend, 'http://localhost:1234/v1')
        ).resolves.toBe('http://127.0.0.1:1234/v1');
      }

      // Regression guard: drifted 'open_ai_compatible' must fail strict Rust serde check
      await expect(
        TauriApi.aiBackendCheckConnection(
          'open_ai_compatible' as unknown as AiBackendKind,
          'http://127.0.0.1:9931/v1'
        )
      ).rejects.toThrow(/unknown variant 'open_ai_compatible'/);
    } finally {
      if (hadWindow) {
        (globalThis as Record<string, unknown>).window = prevWindow;
      } else {
        delete (globalThis as Record<string, unknown>).window;
      }
    }
  });
});

describe('SettingsModal - Watchdog ON/OFF & Auto-Analyze Toggles (Step 5.5)', () => {
  it('renders both Watchdog master toggle and auto-analyze toggle, disabling auto-analyze when Watchdog is OFF', () => {
    const htmlEnabled = renderToStaticMarkup(
      <SettingsModal
        isOpen={true}
        onClose={() => {}}
        config={mockConfigEn}
        onSaveConfig={() => {}}
      />
    );
    expect(htmlEnabled).toContain('aria-label="Watchdog enabled"');
    expect(htmlEnabled).toContain('aria-label="Watchdog auto analyze"');
    expect(htmlEnabled).toContain('Error Watchdog (Fatal Pattern Detection)');
    expect(htmlEnabled).toContain('Watchdog Auto-Analyze');

    const configWatchdogOff: AppConfig = {
      ...mockConfigJa,
      terminal: {
        ...mockConfigJa.terminal,
        watchdog_enabled: false,
      },
    };
    const htmlDisabledJa = renderToStaticMarkup(
      <SettingsModal
        isOpen={true}
        onClose={() => {}}
        config={configWatchdogOff}
        onSaveConfig={() => {}}
      />
    );
    expect(htmlDisabledJa).toContain('Watchdog エラー監視 (Fatal Pattern Watchdog)');
    expect(htmlDisabledJa).toContain('Watchdog 自動 AI 診断');
    expect(htmlDisabledJa).toMatch(/aria-label="Watchdog auto analyze"[^>]*disabled/);
  });
});

describe('SettingsModal - D-P10-16 File Creation & tee 4 Toggles', () => {
  it('renders 4 independent toggles grouped under Agent and Pipeline, defaulting to unchecked', () => {
    const html = renderToStaticMarkup(
      <SettingsModal
        isOpen={true}
        onClose={() => {}}
        config={mockConfigEn}
        onSaveConfig={() => {}}
      />
    );
    expect(html).toContain('settings-file-write-policy-section');
    expect(html).toContain('data-testid="toggle-agent-allow-file-creation"');
    expect(html).toContain('data-testid="toggle-agent-allow-tee"');
    expect(html).toContain('data-testid="toggle-pipeline-allow-file-creation"');
    expect(html).toContain('data-testid="toggle-pipeline-allow-tee"');
    expect(html).toContain('Allow Agent to create new files (Review)');
    expect(html).toContain('Allow Agent to write files with tee (Review)');
    expect(html).toContain('Allow Pipelines to create new files (Review)');
    expect(html).toContain('Allow Pipelines to write files with tee (Review)');
    expect(html).not.toMatch(/data-testid="toggle-agent-allow-file-creation"[^>]*checked=""/);
    expect(html).not.toMatch(/data-testid="toggle-pipeline-allow-tee"[^>]*checked=""/);
  });

  it('reflects enabled flags independently and renders Japanese labels', () => {
    const cfg: AppConfig = {
      ...mockConfigJa,
      ai: {
        ...mockConfigJa.ai,
        agent_allow_file_creation: true,
        agent_allow_tee: false,
        pipeline_allow_file_creation: false,
        pipeline_allow_tee: true,
      },
    };
    const html = renderToStaticMarkup(
      <SettingsModal
        isOpen={true}
        onClose={() => {}}
        config={cfg}
        onSaveConfig={() => {}}
      />
    );
    expect(html).toContain('エージェントによる新規ファイル作成を許可（承認制）');
    expect(html).toContain('パイプラインの tee によるファイル書き込みを許可（承認制）');
    expect(html).toMatch(/data-testid="toggle-agent-allow-file-creation"[^>]*checked=""/);
    expect(html).not.toMatch(/data-testid="toggle-agent-allow-tee"[^>]*checked=""/);
    expect(html).not.toMatch(/data-testid="toggle-pipeline-allow-file-creation"[^>]*checked=""/);
    expect(html).toMatch(/data-testid="toggle-pipeline-allow-tee"[^>]*checked=""/);
  });
});

describe('TauriApi.openExternalUrl (opener replacement)', () => {
  it('rejects outside Tauri runtime so callers fall back to window.open', async () => {
    const prevWindow = (globalThis as Record<string, unknown>).window;
    delete (globalThis as Record<string, unknown>).window;
    try {
      await expect(TauriApi.openExternalUrl('https://tauri.app/')).rejects.toThrow(
        'open_external_url requires Tauri backend runtime'
      );
    } finally {
      if (prevWindow !== undefined) {
        (globalThis as Record<string, unknown>).window = prevWindow;
      }
    }
  });

  it('invokes open_external_url command with url when running inside Tauri', async () => {
    const prevWindow = (globalThis as Record<string, unknown>).window;
    (globalThis as Record<string, unknown>).window = { __TAURI_INTERNALS__: {} };
    const invokeMock = vi.mocked(invoke);
    invokeMock.mockResolvedValueOnce(undefined);
    try {
      await TauriApi.openExternalUrl('https://github.com/wammed/Waddle');
      expect(invokeMock).toHaveBeenCalledWith('open_external_url', {
        url: 'https://github.com/wammed/Waddle',
      });
    } finally {
      if (prevWindow === undefined) {
        delete (globalThis as Record<string, unknown>).window;
      } else {
        (globalThis as Record<string, unknown>).window = prevWindow;
      }
    }
  });
});

describe('SettingsModal - Build Identifier (D-P10-22)', () => {
  it('renders full build info in About section and short form in footer without changing badge', () => {
    const html = renderToStaticMarkup(
      <SettingsModal
        isOpen={true}
        onClose={() => {}}
        config={mockConfigEn}
        onSaveConfig={() => {}}
        initialBuildInfo={{
          version: '0.1.0',
          commit: 'fb1d756',
          commit_date: '2026-12-28',
          dirty: false,
        }}
      />
    );
    expect(html).toContain('v0.1.0 · MIT License');
    expect(html).toContain('data-testid="settings-build-info-about"');
    expect(html).toContain('Build fb1d756 · 2026-12-28 · clean');
    expect(html).toContain('data-testid="settings-build-info-footer"');
    expect(html).toContain('v0.1.0+fb1d756');
  });

  it('renders dirty and unknown variants cleanly and hides About line when buildInfo is null', () => {
    const htmlDirty = renderToStaticMarkup(
      <SettingsModal
        isOpen={true}
        onClose={() => {}}
        config={mockConfigEn}
        onSaveConfig={() => {}}
        initialBuildInfo={{
          version: '0.1.0',
          commit: 'fb1d756',
          commit_date: '2026-12-28',
          dirty: true,
        }}
      />
    );
    expect(htmlDirty).toContain('Build fb1d756 · 2026-12-28 · dirty');
    expect(htmlDirty).toContain('v0.1.0+fb1d756-dirty');

    const htmlUnknown = renderToStaticMarkup(
      <SettingsModal
        isOpen={true}
        onClose={() => {}}
        config={mockConfigEn}
        onSaveConfig={() => {}}
        initialBuildInfo={{
          version: '0.1.0',
          commit: 'unknown',
          commit_date: 'unknown',
          dirty: false,
        }}
      />
    );
    expect(htmlUnknown).toContain('Build unknown');
    expect(htmlUnknown).toContain('>v0.1.0<');

    const htmlNull = renderToStaticMarkup(
      <SettingsModal
        isOpen={true}
        onClose={() => {}}
        config={mockConfigEn}
        onSaveConfig={() => {}}
        initialBuildInfo={null}
      />
    );
    expect(htmlNull).not.toContain('data-testid="settings-build-info-about"');
    expect(htmlNull).toContain('MIT License');
    expect(htmlNull).not.toContain('v0.1.0 · MIT License');
  });

  it('TauriApi.getBuildInfo returns mock outside Tauri and null when invoke rejects', async () => {
    const prevWindow = (globalThis as Record<string, unknown>).window;
    delete (globalThis as Record<string, unknown>).window;
    try {
      await expect(TauriApi.getBuildInfo()).resolves.toEqual({
        version: '1.0.0',
        commit: 'unknown',
        commit_date: 'unknown',
        dirty: false,
      });

      (globalThis as Record<string, unknown>).window = { __TAURI_INTERNALS__: {} };
      const invokeMock = vi.mocked(invoke);
      invokeMock.mockRejectedValueOnce(new Error('boom'));
      await expect(TauriApi.getBuildInfo()).resolves.toBeNull();
    } finally {
      if (prevWindow === undefined) {
        delete (globalThis as Record<string, unknown>).window;
      } else {
        (globalThis as Record<string, unknown>).window = prevWindow;
      }
    }
  });
});
