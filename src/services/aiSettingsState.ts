import {
  AiAuthStatus,
  AiBackendKind,
  AiBackendModelInfo,
  AiBackendStatusPayload,
  AppConfig,
} from '../types';
import { isLegacyLocalhostEndpoint } from './aiEndpointValidation';
import { maskSecrets } from './secretMasker';

export const DEFAULT_OPENAI_COMPAT_ENDPOINT = 'http://127.0.0.1:1234/v1';

/** Normalizes endpoint strings for matching cached status vs current input without altering protocol rules. */
export function normalizeEndpointForMatch(raw: string): string {
  return raw.trim().replace(/\/+$/, '').toLowerCase();
}

export function getEndpointForBackend(ai: AppConfig['ai'], backend: AiBackendKind): string {
  return backend === 'openai_compatible'
    ? ai.openai_compat_endpoint ?? DEFAULT_OPENAI_COMPAT_ENDPOINT
    : ai.ollama_endpoint;
}

export function getModelForBackend(ai: AppConfig['ai'], backend: AiBackendKind): string {
  return backend === 'openai_compatible' ? ai.openai_compat_model ?? '' : ai.ollama_model;
}

export function getAiProviderStatusLabel(ai: AppConfig['ai']): string {
  if (ai.provider === 'openai_compatible') {
    const model = getModelForBackend(ai, 'openai_compatible').trim();
    return model ? `OpenAI-Compatible (${model})` : 'OpenAI-Compatible';
  }
  const ollamaModel = getModelForBackend(ai, 'ollama').trim() || 'llama3.2';
  return `Ollama (${ollamaModel})`;
}

export function withBackendEndpoint(
  ai: AppConfig['ai'],
  backend: AiBackendKind,
  endpoint: string
): AppConfig['ai'] {
  return backend === 'openai_compatible'
    ? { ...ai, openai_compat_endpoint: endpoint }
    : { ...ai, ollama_endpoint: endpoint };
}

export function withBackendModel(
  ai: AppConfig['ai'],
  backend: AiBackendKind,
  model: string
): AppConfig['ai'] {
  return backend === 'openai_compatible'
    ? { ...ai, openai_compat_model: model }
    : { ...ai, ollama_model: model };
}

export function withProviderSwitched(
  ai: AppConfig['ai'],
  nextBackend: AiBackendKind
): AppConfig['ai'] {
  return {
    ...ai,
    provider: nextBackend,
    openai_compat_endpoint: ai.openai_compat_endpoint ?? DEFAULT_OPENAI_COMPAT_ENDPOINT,
    openai_compat_model: ai.openai_compat_model ?? '',
  };
}

/**
 * Returns `aiStatus` ONLY when it belongs to `activeBackend` and (when provided) matches `currentEndpoint`.
 * Prevents stale status or model lists from a previous provider or endpoint from leaking into the UI.
 */
export function resolveEffectiveAiStatus(
  aiStatus: AiBackendStatusPayload | null,
  activeBackend: AiBackendKind,
  currentEndpoint?: string
): AiBackendStatusPayload | null {
  if (!aiStatus || aiStatus.backend !== activeBackend) {
    return null;
  }
  if (
    currentEndpoint !== undefined &&
    normalizeEndpointForMatch(aiStatus.endpoint) !== normalizeEndpointForMatch(currentEndpoint)
  ) {
    return null;
  }
  return aiStatus;
}

export function resolveEffectiveAuthStatus(
  authStatus: AiAuthStatus | null,
  effectiveAiStatus: AiBackendStatusPayload | null
): AiAuthStatus | null {
  return authStatus ?? effectiveAiStatus?.auth_status ?? null;
}

export function resolveEffectiveModelList(
  effectiveAiStatus: AiBackendStatusPayload | null
): AiBackendModelInfo[] {
  return effectiveAiStatus?.state === 'connected' ? effectiveAiStatus.models : [];
}

/**
 * Applies model auto-selection after a successful connection + model listing when the target
 * backend has no model selected yet (or its previously selected model is absent from the backend).
 */
export function applyFetchedModelSelection(
  ai: AppConfig['ai'],
  targetBackend: AiBackendKind,
  status: AiBackendStatusPayload
): AppConfig['ai'] {
  if (
    status.backend !== targetBackend ||
    status.state !== 'connected' ||
    status.models.length === 0
  ) {
    return ai;
  }
  const modelIds = status.models.map((m) => m.id);
  const currentModel = getModelForBackend(ai, targetBackend);
  if (!currentModel || !modelIds.includes(currentModel)) {
    return withBackendModel(ai, targetBackend, modelIds[0]);
  }
  return ai;
}

export function sanitizeUiErrorMessage(err: unknown): string {
  let raw =
    typeof err === 'string'
      ? err
      : err && typeof err === 'object' && 'message' in err && typeof (err as { message?: unknown }).message === 'string'
        ? (err as { message: string }).message
        : String(err || 'Connection check failed');
  raw = raw
    .replace(/Bearer\s+[A-Za-z0-9._~+/=-]+/gi, 'Bearer [REDACTED]')
    .replace(/\bsk-[A-Za-z0-9_-]{8,}\b/g, '[REDACTED]')
    .trim();
  raw = maskSecrets(raw).maskedText.trim();
  return raw || 'Unable to connect to local AI endpoint.';
}

/**
 * Formats an AI chat connection error message tracked against the active provider, model, and endpoint.
 * Guarantees sanitized error output with no raw HTTP bodies or credentials.
 */
export function formatAiChatConnectionError(err: unknown, ai?: AppConfig['ai']): string {
  const sanitizedErr = sanitizeUiErrorMessage(err);
  if (!ai) {
    return `\n\n**AI Connection Error:** ${sanitizedErr}\n\n💡 Please check your AI provider settings and ensure your local AI server is running.`;
  }

  const providerLabel = getAiProviderStatusLabel(ai);
  if (ai.provider === 'openai_compatible') {
    const endpoint = getEndpointForBackend(ai, 'openai_compatible').trim() || DEFAULT_OPENAI_COMPAT_ENDPOINT;
    const model = getModelForBackend(ai, 'openai_compatible').trim();
    const modelSuffix = model ? ` / model: \`${model}\`` : '';
    return `\n\n**${providerLabel} Connection Error:** ${sanitizedErr}\n\nEndpoint: \`${endpoint}\`${modelSuffix}\n\n💡 Please ensure your OpenAI-compatible local server (e.g., LM Studio or llama.cpp) is running and check AI settings.`;
  }

  const endpoint = getEndpointForBackend(ai, 'ollama').trim() || 'http://127.0.0.1:11434';
  const model = getModelForBackend(ai, 'ollama').trim() || 'llama3.2';
  return `\n\n**${providerLabel} Connection Error:** ${sanitizedErr}\n\nEndpoint: \`${endpoint}\` / model: \`${model}\`\n\n💡 Please start Ollama with \`ollama serve\`.`;
}

/**
 * Constructs a sanitized error payload when an IPC or transport failure throws instead of
 * returning a structured status, ensuring errors are always surfaced rather than swallowed.
 */
export function buildCheckFailureStatus(
  backend: AiBackendKind,
  endpoint: string,
  err: unknown,
  authStatus: AiAuthStatus | null = null
): AiBackendStatusPayload {
  return {
    backend,
    endpoint: endpoint.trim(),
    state: 'error',
    latency_ms: null,
    server_version: null,
    models: [],
    auth_status: authStatus ?? { status: 'not_required' },
    error: {
      code: 'connection_failed',
      message: sanitizeUiErrorMessage(err),
      retryable: true,
    },
    legacy_localhost_detected: isLegacyLocalhostEndpoint(endpoint),
  };
}

export interface AiCheckClient {
  checkConnection: (backend: AiBackendKind, endpoint: string) => Promise<AiBackendStatusPayload>;
  getAuthStatus: (backend: AiBackendKind) => Promise<AiAuthStatus>;
}

export interface ExecuteAiStatusCheckOptions {
  targetBackend: AiBackendKind;
  targetEndpoint: string;
  isStillCurrent: () => boolean;
  client: AiCheckClient;
  onSuccess: (status: AiBackendStatusPayload, auth: AiAuthStatus | null) => void;
  onFailure: (failureStatus: AiBackendStatusPayload) => void;
  onDone: () => void;
}

/**
 * Executes connection + model discovery for the currently active provider and endpoint,
 * discarding stale responses if the user switched providers or edited the endpoint in flight,
 * and surfacing sanitized error payloads rather than silently swallowing rejections.
 */
export async function executeAiStatusCheck(options: ExecuteAiStatusCheckOptions): Promise<void> {
  const { targetBackend, targetEndpoint, isStillCurrent, client, onSuccess, onFailure, onDone } =
    options;
  try {
    const [status, auth] = await Promise.all([
      client.checkConnection(targetBackend, targetEndpoint),
      client.getAuthStatus(targetBackend).catch(() => null),
    ]);
    if (!isStillCurrent()) {
      return;
    }
    if (status.backend !== targetBackend) {
      onFailure(
        buildCheckFailureStatus(
          targetBackend,
          targetEndpoint,
          `Mismatched backend status payload: expected '${targetBackend}', got '${status.backend}'.`,
          auth
        )
      );
      return;
    }
    onSuccess(status, auth);
  } catch (err) {
    if (!isStillCurrent()) {
      return;
    }
    onFailure(buildCheckFailureStatus(targetBackend, targetEndpoint, err));
  } finally {
    onDone();
  }
}
