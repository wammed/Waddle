import { useCallback, useEffect, useSyncExternalStore } from 'react';
import { AiBackendKind, AiBackendStatusPayload, AppConfig } from '../types';
import {
  AiCheckClient,
  DEFAULT_OPENAI_COMPAT_ENDPOINT,
  executeAiStatusCheck,
  getEndpointForBackend,
  getModelForBackend,
  normalizeEndpointForMatch,
  sanitizeUiErrorMessage,
} from './aiSettingsState';

export type AiConnectionBadgeState = 'unknown' | 'online' | 'offline';

export interface AiConnectionTarget {
  backend: AiBackendKind;
  endpoint: string;
  normalizedEndpoint: string;
  model: string;
}

export interface AiConnectionStatusSnapshot {
  state: AiConnectionBadgeState;
  isChecking: boolean;
  target: AiConnectionTarget;
  lastCheckedAt: number | null;
  lastError: string | null;
  latencyMs: number | null;
  serverVersion: string | null;
}

export interface AiCallToken {
  generation: number;
  target: AiConnectionTarget;
}

const DEFAULT_OLLAMA_ENDPOINT = 'http://127.0.0.1:11434';

const FALLBACK_AI_CONFIG: AppConfig['ai'] = {
  provider: 'ollama',
  ollama_endpoint: DEFAULT_OLLAMA_ENDPOINT,
  ollama_model: 'llama3.2',
  openai_compat_endpoint: DEFAULT_OPENAI_COMPAT_ENDPOINT,
  openai_compat_model: '',
  temperature: 0.2,
};

/** Extracts the active provider, endpoint, and model identity used for connection state tracking. */
export function getAiConnectionTarget(ai: AppConfig['ai']): AiConnectionTarget {
  const backend: AiBackendKind =
    ai.provider === 'openai_compatible' ? 'openai_compatible' : 'ollama';
  const fallbackEndpoint =
    backend === 'openai_compatible' ? DEFAULT_OPENAI_COMPAT_ENDPOINT : DEFAULT_OLLAMA_ENDPOINT;
  const endpoint = getEndpointForBackend(ai, backend).trim() || fallbackEndpoint;
  const model =
    backend === 'openai_compatible'
      ? getModelForBackend(ai, 'openai_compatible').trim()
      : getModelForBackend(ai, 'ollama').trim() || 'llama3.2';

  return {
    backend,
    endpoint,
    normalizedEndpoint: normalizeEndpointForMatch(endpoint),
    model,
  };
}

export function isSameAiConnectionTarget(
  a: AiConnectionTarget,
  b: AiConnectionTarget
): boolean {
  return (
    a.backend === b.backend &&
    a.normalizedEndpoint === b.normalizedEndpoint &&
    a.model === b.model
  );
}

export function createInitialAiConnectionSnapshot(
  target: AiConnectionTarget
): AiConnectionStatusSnapshot {
  return {
    state: 'unknown',
    isChecking: false,
    target,
    lastCheckedAt: null,
    lastError: null,
    latencyMs: null,
    serverVersion: null,
  };
}

/**
 * Guards against showing a previous provider/model's status before effects sync after a config update.
 */
export function resolveDisplayedAiConnectionStatus(
  snapshot: AiConnectionStatusSnapshot,
  ai: AppConfig['ai']
): AiConnectionStatusSnapshot {
  const currentTarget = getAiConnectionTarget(ai);
  if (isSameAiConnectionTarget(snapshot.target, currentTarget)) {
    return snapshot;
  }
  return createInitialAiConnectionSnapshot(currentTarget);
}

export function applyStatusPayloadToSnapshot(
  current: AiConnectionStatusSnapshot,
  payload: AiBackendStatusPayload,
  now: number = Date.now()
): AiConnectionStatusSnapshot | null {
  if (
    payload.backend !== current.target.backend ||
    normalizeEndpointForMatch(payload.endpoint) !== current.target.normalizedEndpoint
  ) {
    return null;
  }

  if (payload.state === 'connected') {
    return {
      ...current,
      state: 'online',
      lastCheckedAt: now,
      lastError: null,
      latencyMs: payload.latency_ms ?? null,
      serverVersion: payload.server_version ?? null,
    };
  }

  const rawError = payload.error?.message || payload.state;
  return {
    ...current,
    state: 'offline',
    lastCheckedAt: now,
    lastError: sanitizeUiErrorMessage(rawError),
    latencyMs: null,
    serverVersion: payload.server_version ?? null,
  };
}

export interface AiConnectionStore {
  getSnapshot: () => AiConnectionStatusSnapshot;
  subscribe: (listener: () => void) => () => void;
  syncConfig: (ai: AppConfig['ai']) => void;
  captureCallToken: () => AiCallToken;
  recordCallSuccess: (token: AiCallToken, now?: number) => void;
  recordCallFailure: (token: AiCallToken, err: unknown, now?: number) => void;
  applyBackendStatusPayload: (payload: AiBackendStatusPayload, now?: number) => boolean;
  checkConnection: (client: AiCheckClient, nowFn?: () => number) => Promise<AiBackendStatusPayload | null>;
}

/**
 * Creates a store tracking AI backend connection status from real checks and AI calls (no polling).
 */
export function createAiConnectionStore(
  initialAi: AppConfig['ai'] = FALLBACK_AI_CONFIG
): AiConnectionStore {
  let generation = 0;
  let snapshot = createInitialAiConnectionSnapshot(getAiConnectionTarget(initialAi));
  const listeners = new Set<() => void>();

  const notify = () => {
    for (const listener of listeners) {
      listener();
    }
  };

  const setSnapshot = (next: AiConnectionStatusSnapshot) => {
    snapshot = next;
    notify();
  };

  return {
    getSnapshot: () => snapshot,

    subscribe: (listener) => {
      listeners.add(listener);
      return () => {
        listeners.delete(listener);
      };
    },

    syncConfig: (ai) => {
      const nextTarget = getAiConnectionTarget(ai);
      if (isSameAiConnectionTarget(snapshot.target, nextTarget)) {
        return;
      }
      generation += 1;
      setSnapshot(createInitialAiConnectionSnapshot(nextTarget));
    },

    captureCallToken: () => ({
      generation,
      target: snapshot.target,
    }),

    recordCallSuccess: (token, now = Date.now()) => {
      if (
        token.generation !== generation ||
        !isSameAiConnectionTarget(token.target, snapshot.target)
      ) {
        return;
      }
      setSnapshot({
        ...snapshot,
        state: 'online',
        lastCheckedAt: now,
        lastError: null,
      });
    },

    recordCallFailure: (token, err, now = Date.now()) => {
      if (
        token.generation !== generation ||
        !isSameAiConnectionTarget(token.target, snapshot.target)
      ) {
        return;
      }
      setSnapshot({
        ...snapshot,
        state: 'offline',
        lastCheckedAt: now,
        lastError: sanitizeUiErrorMessage(err),
        latencyMs: null,
      });
    },

    applyBackendStatusPayload: (payload, now = Date.now()) => {
      const next = applyStatusPayloadToSnapshot(snapshot, payload, now);
      if (!next) {
        return false;
      }
      setSnapshot(next);
      return true;
    },

    checkConnection: async (client, nowFn = Date.now) => {
      if (snapshot.isChecking) {
        return null;
      }
      const requestGeneration = generation;
      const target = snapshot.target;
      let resultPayload: AiBackendStatusPayload | null = null;

      setSnapshot({
        ...snapshot,
        isChecking: true,
      });

      const isStillCurrent = () =>
        requestGeneration === generation && isSameAiConnectionTarget(snapshot.target, target);

      await executeAiStatusCheck({
        targetBackend: target.backend,
        targetEndpoint: target.endpoint,
        isStillCurrent,
        client,
        onSuccess: (status) => {
          resultPayload = status;
          const next = applyStatusPayloadToSnapshot(snapshot, status, nowFn());
          if (next) {
            snapshot = next;
          }
        },
        onFailure: (failureStatus) => {
          resultPayload = failureStatus;
          const next = applyStatusPayloadToSnapshot(snapshot, failureStatus, nowFn());
          if (next) {
            snapshot = next;
          }
        },
        onDone: () => {
          if (isStillCurrent()) {
            setSnapshot({
              ...snapshot,
              isChecking: false,
            });
          }
        },
      });

      // If executeAiStatusCheck discarded a stale response without triggering onDone's isStillCurrent,
      // syncConfig already reset isChecking to false for the new generation.
      if (!resultPayload && isStillCurrent() && snapshot.isChecking) {
        setSnapshot({
          ...snapshot,
          isChecking: false,
        });
      }

      return resultPayload;
    },
  };
}

export const aiConnectionStore = createAiConnectionStore();

/**
 * Subscribes a React component to the global AI connection store and keeps it synced with `aiConfig`.
 */
export function useAiConnectionStatus(
  aiConfig: AppConfig['ai'],
  client: AiCheckClient
): {
  snapshot: AiConnectionStatusSnapshot;
  checkConnection: () => Promise<AiBackendStatusPayload | null>;
} {
  const storeSnapshot = useSyncExternalStore(
    aiConnectionStore.subscribe,
    aiConnectionStore.getSnapshot,
    aiConnectionStore.getSnapshot
  );

  useEffect(() => {
    aiConnectionStore.syncConfig(aiConfig);
  }, [aiConfig]);

  const checkConnection = useCallback(() => {
    aiConnectionStore.syncConfig(aiConfig);
    return aiConnectionStore.checkConnection(client);
  }, [aiConfig, client]);

  return {
    snapshot: resolveDisplayedAiConnectionStatus(storeSnapshot, aiConfig),
    checkConnection,
  };
}
