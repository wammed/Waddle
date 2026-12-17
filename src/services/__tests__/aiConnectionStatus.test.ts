import { describe, it, expect, vi, afterEach } from 'vitest';
import {
  createAiConnectionStore,
  getAiConnectionTarget,
  resolveDisplayedAiConnectionStatus,
} from '../aiConnectionStatus';
import { AiBackendStatusPayload, AppConfig } from '../../types';

const ollamaConfig: AppConfig['ai'] = {
  provider: 'ollama',
  ollama_endpoint: 'http://127.0.0.1:11434',
  ollama_model: 'llama3.2',
  openai_compat_endpoint: 'http://127.0.0.1:1234/v1',
  openai_compat_model: 'qwen2.5-coder-7b-instruct',
  temperature: 0.2,
};

const openAiCompatConfig: AppConfig['ai'] = {
  ...ollamaConfig,
  provider: 'openai_compatible',
};

function makeConnectedPayload(
  backend: 'ollama' | 'openai_compatible',
  endpoint: string
): AiBackendStatusPayload {
  return {
    backend,
    endpoint,
    state: 'connected',
    latency_ms: 18,
    server_version: '0.5.4',
    models: [{ id: backend === 'ollama' ? 'llama3.2' : 'qwen2.5-coder-7b-instruct' }],
    auth_status: { status: 'not_required' },
    error: null,
    legacy_localhost_detected: false,
  };
}

function makeDisconnectedPayload(
  backend: 'ollama' | 'openai_compatible',
  endpoint: string,
  state: AiBackendStatusPayload['state'] = 'disconnected',
  message = 'Connection refused'
): AiBackendStatusPayload {
  return {
    backend,
    endpoint,
    state,
    latency_ms: null,
    server_version: null,
    models: [],
    auth_status: { status: 'not_required' },
    error: {
      code: 'connection_failed',
      message,
      retryable: true,
    },
    legacy_localhost_detected: false,
  };
}

describe('aiConnectionStatus store', () => {
  afterEach(() => {
    vi.restoreAllMocks();
    vi.resetModules();
    delete (globalThis as { window?: unknown }).window;
  });

  it('starts in unverified (unknown) state with no automatic polling', () => {
    const store = createAiConnectionStore(ollamaConfig);
    const snap = store.getSnapshot();
    expect(snap.state).toBe('unknown');
    expect(snap.isChecking).toBe(false);
    expect(snap.lastCheckedAt).toBeNull();
    expect(snap.lastError).toBeNull();
    expect(snap.target).toEqual({
      backend: 'ollama',
      endpoint: 'http://127.0.0.1:11434',
      normalizedEndpoint: 'http://127.0.0.1:11434',
      model: 'llama3.2',
    });
  });

  it('transitions unknown -> online and offline via checkConnection and tracks checking state', async () => {
    const store = createAiConnectionStore(ollamaConfig);
    const observedCheckingStates: boolean[] = [];
    store.subscribe(() => {
      observedCheckingStates.push(store.getSnapshot().isChecking);
    });

    let resolveCheck!: (value: AiBackendStatusPayload) => void;
    const checkMock = vi.fn(
      () =>
        new Promise<AiBackendStatusPayload>((resolve) => {
          resolveCheck = resolve;
        })
    );
    const authMock = vi.fn(async () => ({ status: 'not_required' as const }));

    const promise = store.checkConnection(
      { checkConnection: checkMock, getAuthStatus: authMock },
      () => 1700000000000
    );

    expect(store.getSnapshot().isChecking).toBe(true);
    expect(checkMock).toHaveBeenCalledTimes(1);
    expect(checkMock).toHaveBeenCalledWith('ollama', 'http://127.0.0.1:11434');

    // Duplicate click while checking must not trigger a parallel request
    const dupResult = await store.checkConnection({
      checkConnection: checkMock,
      getAuthStatus: authMock,
    });
    expect(dupResult).toBeNull();
    expect(checkMock).toHaveBeenCalledTimes(1);

    resolveCheck(makeConnectedPayload('ollama', 'http://127.0.0.1:11434'));
    await promise;

    expect(observedCheckingStates).toContain(true);
    expect(store.getSnapshot().isChecking).toBe(false);
    expect(store.getSnapshot().state).toBe('online');
    expect(store.getSnapshot().latencyMs).toBe(18);
    expect(store.getSnapshot().serverVersion).toBe('0.5.4');
    expect(store.getSnapshot().lastCheckedAt).toBe(1700000000000);
    expect(store.getSnapshot().lastError).toBeNull();

    // Next check fails -> transitions online -> offline with sanitized error
    await store.checkConnection(
      {
        checkConnection: vi.fn(async () => {
          throw new Error('connect ECONNREFUSED Bearer secret-token-123');
        }),
        getAuthStatus: authMock,
      },
      () => 1700000005000
    );

    expect(store.getSnapshot().state).toBe('offline');
    expect(store.getSnapshot().isChecking).toBe(false);
    expect(store.getSnapshot().lastCheckedAt).toBe(1700000005000);
    expect(store.getSnapshot().latencyMs).toBeNull();
    expect(store.getSnapshot().lastError).not.toContain('secret-token-123');
  });

  it('resets to unknown on provider, model, or endpoint switch and discards stale in-flight results', async () => {
    const store = createAiConnectionStore(ollamaConfig);

    await store.checkConnection(
      {
        checkConnection: vi.fn(async () =>
          makeConnectedPayload('ollama', 'http://127.0.0.1:11434')
        ),
        getAuthStatus: vi.fn(async () => ({ status: 'not_required' as const })),
      },
      () => 1700000001000
    );
    expect(store.getSnapshot().state).toBe('online');

    // Temperature-only change preserves online status
    store.syncConfig({ ...ollamaConfig, temperature: 0.7 });
    expect(store.getSnapshot().state).toBe('online');

    // Provider switch resets to unknown immediately
    store.syncConfig(openAiCompatConfig);
    expect(store.getSnapshot().state).toBe('unknown');
    expect(store.getSnapshot().lastCheckedAt).toBeNull();
    expect(store.getSnapshot().latencyMs).toBeNull();
    expect(store.getSnapshot().target.backend).toBe('openai_compatible');

    // Start in-flight check + AI call for OpenAI-Compatible, then switch model mid-flight
    let resolveInFlight!: (value: AiBackendStatusPayload) => void;
    const inFlightCheck = store.checkConnection({
      checkConnection: vi.fn(
        () =>
          new Promise<AiBackendStatusPayload>((resolve) => {
            resolveInFlight = resolve;
          })
      ),
      getAuthStatus: vi.fn(async () => ({ status: 'not_required' as const })),
    });
    const staleCallToken = store.captureCallToken();

    // Model change resets to unknown and invalidates both the check and AI call
    store.syncConfig({ ...openAiCompatConfig, openai_compat_model: 'another-model' });
    expect(store.getSnapshot().state).toBe('unknown');
    expect(store.getSnapshot().isChecking).toBe(false);

    resolveInFlight(makeConnectedPayload('openai_compatible', 'http://127.0.0.1:1234/v1'));
    await inFlightCheck;
    store.recordCallSuccess(staleCallToken);

    expect(store.getSnapshot().state).toBe('unknown');

    // Endpoint change also resets to unknown
    const token2 = store.captureCallToken();
    store.recordCallSuccess(token2);
    expect(store.getSnapshot().state).toBe('online');
    store.syncConfig({
      ...openAiCompatConfig,
      openai_compat_model: 'another-model',
      openai_compat_endpoint: 'http://127.0.0.1:9931/v1',
    });
    expect(store.getSnapshot().state).toBe('unknown');
  });

  it('applies SettingsModal payloads only when backend and endpoint match active config', () => {
    const store = createAiConnectionStore(ollamaConfig);

    // Draft OpenAI-Compatible check in SettingsModal while active provider is still Ollama -> ignored
    const appliedDraft = store.applyBackendStatusPayload(
      makeConnectedPayload('openai_compatible', 'http://127.0.0.1:1234/v1')
    );
    expect(appliedDraft).toBe(false);
    expect(store.getSnapshot().state).toBe('unknown');

    // Active Ollama check (even with trailing slash difference) -> applied
    const appliedActive = store.applyBackendStatusPayload(
      makeDisconnectedPayload('ollama', 'http://127.0.0.1:11434/', 'unauthorized', '401 Unauthorized'),
      1700000010000
    );
    expect(appliedActive).toBe(true);
    expect(store.getSnapshot().state).toBe('offline');
    expect(store.getSnapshot().lastError).toContain('401 Unauthorized');
  });

  it('resolves displayed status safely as unknown when config switches before effect sync', () => {
    const staleOnlineSnapshot = {
      state: 'online' as const,
      isChecking: false,
      target: getAiConnectionTarget(ollamaConfig),
      lastCheckedAt: 1700000000000,
      lastError: null,
      latencyMs: 12,
      serverVersion: '0.5.4',
    };
    const resolved = resolveDisplayedAiConnectionStatus(
      staleOnlineSnapshot,
      openAiCompatConfig
    );
    expect(resolved.state).toBe('unknown');
    expect(resolved.target.backend).toBe('openai_compatible');
  });

  it('updates global aiConnectionStore from real TauriApi AI invocation success and failure', async () => {
    (globalThis as { window?: unknown }).window = { __TAURI_INTERNALS__: {} };

    let failMode = false;
    let gitNoDiff = false;
    const invokeMock = vi.fn(async (cmd: string) => {
      if (cmd === 'git_generate_commit_message') {
        if (gitNoDiff) {
          throw 'No staged, modified, or untracked changes found to generate commit message.';
        }
        if (failMode) throw 'Unable to connect to local AI server';
        return 'feat: add status badge';
      }
      if (failMode) {
        throw 'Unable to connect to local AI server (connection refused)';
      }
      if (cmd === 'generate_command') {
        return { command: 'ls -la', explanation: 'list', is_dangerous: false, alternatives: [] };
      }
      if (cmd === 'explain_error') {
        return { summary: 'err', cause: 'cause', explanation: 'exp' };
      }
      if (cmd === 'ai_edit_code') {
        return 'edited code';
      }
      if (cmd === 'stream_ai_chat') {
        return null;
      }
      if (cmd === 'get_config') {
        return { ai: ollamaConfig };
      }
      return null;
    });

    vi.doMock('@tauri-apps/api/core', () => ({ invoke: invokeMock }));
    vi.doMock('@tauri-apps/api/event', () => ({ listen: vi.fn(async () => vi.fn()) }));

    const { aiConnectionStore } = await import('../aiConnectionStatus');
    const { TauriApi } = await import('../tauriApi');
    aiConnectionStore.syncConfig(ollamaConfig);
    expect(aiConnectionStore.getSnapshot().state).toBe('unknown');

    // streamAiChat success -> online
    await TauriApi.streamAiChat(
      'c1',
      [{ id: '1', role: 'user', content: 'hi' }],
      { os: 'linux', shell: 'bash', cwd: '/tmp' },
      vi.fn(),
      vi.fn(),
      ollamaConfig
    );
    expect(aiConnectionStore.getSnapshot().state).toBe('online');

    // generateCommand failure -> offline
    failMode = true;
    await expect(
      TauriApi.generateCommand('list files', { os: 'linux', shell: 'bash', cwd: '/tmp' })
    ).rejects.toThrow();
    expect(aiConnectionStore.getSnapshot().state).toBe('offline');

    // aiEditCode success -> online
    failMode = false;
    await TauriApi.aiEditCode('fix', 'echo 1', 'test.sh');
    expect(aiConnectionStore.getSnapshot().state).toBe('online');

    // explainError failure -> offline
    failMode = true;
    await expect(
      TauriApi.explainError('bad', 'err', 1, { os: 'linux', shell: 'bash', cwd: '/tmp' })
    ).rejects.toThrow();
    expect(aiConnectionStore.getSnapshot().state).toBe('offline');

    // gitGenerateCommitMessage success -> online
    failMode = false;
    await TauriApi.gitGenerateCommitMessage('/repo');
    expect(aiConnectionStore.getSnapshot().state).toBe('online');

    // Local git no-diff error does NOT falsely flip online -> offline
    gitNoDiff = true;
    await expect(TauriApi.gitGenerateCommitMessage('/repo')).rejects.toThrow();
    expect(aiConnectionStore.getSnapshot().state).toBe('online');
  });
});
