import { describe, it, expect, vi, afterEach } from 'vitest';
import { formatAiChatConnectionError, sanitizeUiErrorMessage } from '../aiSettingsState';
import { translations } from '../../i18n/translations';
import { AppConfig } from '../../types';

const ollamaAi: AppConfig['ai'] = {
  provider: 'ollama',
  ollama_endpoint: 'http://127.0.0.1:11434',
  ollama_model: 'llama3.2',
  openai_compat_endpoint: 'http://127.0.0.1:1234/v1',
  openai_compat_model: 'qwen2.5-coder-7b-instruct',
  temperature: 0.2,
};

const openAiCompatAi: AppConfig['ai'] = {
  ...ollamaAi,
  provider: 'openai_compatible',
};

describe('AI chat connection error formatting', () => {
  afterEach(() => {
    vi.restoreAllMocks();
    vi.resetModules();
    delete (globalThis as { window?: unknown }).window;
  });

  it('tracks provider, model, and endpoint when switching between Ollama and OpenAI-Compatible', () => {
    const rawErr =
      'Unable to connect to local AI server (local AI transport error during stream_connect)';

    const ollamaMsg = formatAiChatConnectionError(rawErr, ollamaAi);
    expect(ollamaMsg).toContain('**Ollama (llama3.2) Connection Error:**');
    expect(ollamaMsg).toContain('http://127.0.0.1:11434');
    expect(ollamaMsg).toContain('`llama3.2`');
    expect(ollamaMsg).toContain('`ollama serve`');

    const compatMsg = formatAiChatConnectionError(rawErr, openAiCompatAi);
    expect(compatMsg).toContain(
      '**OpenAI-Compatible (qwen2.5-coder-7b-instruct) Connection Error:**'
    );
    expect(compatMsg).toContain('http://127.0.0.1:1234/v1');
    expect(compatMsg).toContain('`qwen2.5-coder-7b-instruct`');
    expect(compatMsg).not.toContain('Ollama');
    expect(compatMsg).not.toContain('ollama serve');

    const compatEmptyModel = formatAiChatConnectionError(rawErr, {
      ...openAiCompatAi,
      openai_compat_model: '',
    });
    expect(compatEmptyModel).toContain('**OpenAI-Compatible Connection Error:**');
    expect(compatEmptyModel).toContain('http://127.0.0.1:1234/v1');
    expect(compatEmptyModel).not.toContain('Ollama');

    const unknownConfigMsg = formatAiChatConnectionError(rawErr, undefined);
    expect(unknownConfigMsg).toContain('**AI Connection Error:**');
    expect(unknownConfigMsg).not.toContain('Ollama');
  });

  it('redacts credentials and tokens in sanitized chat error messages', () => {
    const fakeGhToken = 'ghp_' + 'AbCdEf123456'.repeat(3);
    const leaked =
      `Connection failed with Bearer super-secret-jwt-token sk-live1234567890abcdef and ${fakeGhToken}`;
    const sanitized = sanitizeUiErrorMessage(leaked);
    expect(sanitized).not.toContain('super-secret-jwt-token');
    expect(sanitized).not.toContain('sk-live1234567890abcdef');
    expect(sanitized).not.toContain(fakeGhToken);

    const formatted = formatAiChatConnectionError(new Error(leaked), openAiCompatAi);
    expect(formatted).not.toContain('super-secret-jwt-token');
    expect(formatted).not.toContain('sk-live1234567890abcdef');
    expect(formatted).not.toContain(fakeGhToken);
  });

  it('uses provider-neutral errorBanner checkConnection message across all locales', () => {
    for (const lang of ['en-US', 'en-GB', 'ja'] as const) {
      expect(translations[lang].errorBanner.checkConnection).not.toContain('Ollama');
    }
  });

  it('emits provider-aware sanitized error chunk from TauriApi.streamAiChat on invoke failure', async () => {
    (globalThis as { window?: unknown }).window = { __TAURI_INTERNALS__: {} };

    const invokeMock = vi.fn(async (cmd: string) => {
      if (cmd === 'stream_ai_chat') {
        throw 'Unable to connect to local AI server (stream_connect)';
      }
      if (cmd === 'get_config') {
        return { ai: openAiCompatAi };
      }
      return null;
    });
    const listenMock = vi.fn(async () => vi.fn());

    vi.doMock('@tauri-apps/api/core', () => ({ invoke: invokeMock }));
    vi.doMock('@tauri-apps/api/event', () => ({ listen: listenMock }));

    const { TauriApi } = await import('../tauriApi');
    const chunks: string[] = [];
    let doneCount = 0;

    await TauriApi.streamAiChat(
      'chat-1',
      [{ id: 'u1', role: 'user', content: 'hi' }],
      { os: 'linux', shell: 'bash', cwd: '/tmp' },
      (chunk) => chunks.push(chunk),
      () => {
        doneCount += 1;
      }
    );

    const output = chunks.join('');
    expect(doneCount).toBe(1);
    expect(output).toContain('OpenAI-Compatible (qwen2.5-coder-7b-instruct) Connection Error');
    expect(output).toContain('http://127.0.0.1:1234/v1');
    expect(output).not.toContain('Ollama');
    expect(output).not.toContain('ollama serve');
  });
});
