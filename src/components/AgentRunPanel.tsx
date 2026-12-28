import React, { useCallback, useEffect, useRef, useState } from 'react';
import { listen } from '@tauri-apps/api/event';
import { save } from '@tauri-apps/plugin-dialog';
import {
  AlertTriangle,
  ChevronDown,
  ChevronRight,
  Download,
  FileCode,
  Loader2,
  Lock,
  Play,
  RefreshCw,
  RotateCcw,
  Sparkles,
  Square,
} from 'lucide-react';
import { useI18n } from '../i18n';
import {
  AGENT_RUN_EVENT_AWAITING_APPROVAL,
  AGENT_RUN_EVENT_COMPLETED,
  AGENT_RUN_EVENT_FAILED,
  TauriApi,
  type AgentCancelRunResponse,
  type AgentRunEventPayload,
  type AgentRunSnapshot,
  type AgentRunStateName,
  type AgentStartRunRequest,
  type AgentStartRunResponse,
} from '../services/tauriApi';
import type { AppConfig, TerminalContext } from '../types';
import { extractFileLineReferences } from '../services/editorLineJump';

export const AGENT_RUN_POLL_INTERVAL_MS = 1500;

export type AgentRunDisplayState = 'generating' | 'snapshot' | 'empty';

export function getAgentRunDisplayState(
  isStarting: boolean,
  snapshot: AgentRunSnapshot | null
): AgentRunDisplayState {
  if (isStarting) return 'generating';
  if (snapshot) return 'snapshot';
  return 'empty';
}

export function isAgentRunTerminalState(state: AgentRunStateName): boolean {
  return state === 'completed' || state === 'failed' || state === 'cancelled';
}

export function shouldPollAgentRun(snapshot: AgentRunSnapshot | null): boolean {
  return Boolean(snapshot && !isAgentRunTerminalState(snapshot.state) && snapshot.driving);
}

export function shouldListenAgentRunEvents(snapshot: AgentRunSnapshot | null): boolean {
  return Boolean(snapshot && !isAgentRunTerminalState(snapshot.state));
}

export function shouldReconnectAgentRun(snapshot: AgentRunSnapshot | null): boolean {
  return shouldListenAgentRunEvents(snapshot);
}

export function getAgentRunStateTone(
  state: AgentRunStateName
): 'safe' | 'review' | 'block' | 'neutral' | 'active' {
  switch (state) {
    case 'completed':
      return 'safe';
    case 'awaiting_approval':
      return 'review';
    case 'failed':
      return 'block';
    case 'cancelled':
      return 'neutral';
    case 'created':
    case 'planning':
    case 'running':
    case 'reviewing':
      return 'active';
  }
}

export function formatStepGate(gate: string): {
  label: string;
  tone: 'safe' | 'review' | 'block' | 'neutral';
} {
  switch (gate) {
    case 'allowed_agent_safe':
      return { label: 'AgentSafe', tone: 'safe' };
    case 'requires_approval_not_executed':
      return { label: 'AgentReview', tone: 'review' };
    case 'blocked_by_policy':
      return { label: 'BlockedByPolicy', tone: 'block' };
    case 'no_command_execution':
      return { label: 'NoExec', tone: 'neutral' };
    default:
      return { label: gate, tone: 'neutral' };
  }
}

export function formatTerminalReason(reason: Record<string, unknown> | null): string | null {
  if (!reason) return null;
  const tag = typeof reason.reason === 'string' ? reason.reason : null;
  if (!tag) {
    try {
      return JSON.stringify(reason);
    } catch {
      return String(reason);
    }
  }

  const meta: string[] = [];
  if (typeof reason.step_index === 'number') {
    meta.push(`step #${reason.step_index}`);
  }
  if (typeof reason.command_state === 'string') {
    meta.push(reason.command_state);
  }
  if (typeof reason.kind === 'string') {
    meta.push(reason.kind);
  }
  if (typeof reason.exit_status === 'number') {
    meta.push(`exit ${reason.exit_status}`);
  }

  const header = meta.length > 0 ? `${tag} (${meta.join(', ')})` : tag;
  if (typeof reason.detail === 'string' && reason.detail.trim()) {
    return `${header}: ${reason.detail.trim()}`;
  }
  return header;
}

export function formatDetailedTerminalReason(reason: Record<string, unknown> | null): string | null {
  if (!reason) return null;
  const base = formatTerminalReason(reason);
  const kindObj =
    reason.kind && typeof reason.kind === 'object' && !Array.isArray(reason.kind)
      ? (reason.kind as Record<string, unknown>)
      : null;
  if (!kindObj) {
    return base;
  }
  const kindTag =
    typeof kindObj.timeout_kind === 'string'
      ? kindObj.timeout_kind
      : typeof kindObj.limit === 'string'
        ? kindObj.limit
        : typeof kindObj.inconsistency === 'string'
          ? kindObj.inconsistency
          : null;
  const details = Object.entries(kindObj)
    .filter(([k]) => k !== 'timeout_kind' && k !== 'limit' && k !== 'inconsistency')
    .map(([k, v]) => `${k}=${typeof v === 'string' ? v : JSON.stringify(v)}`)
    .join(', ');
  const suffix = kindTag
    ? details
      ? `${kindTag} (${details})`
      : kindTag
    : JSON.stringify(kindObj);
  return base ? `${base} [${suffix}]` : suffix;
}

function wrapMarkdownCodeBlock(content: string): string {
  const matches = content.match(/`+/g);
  const maxRun = matches ? Math.max(...matches.map((m) => m.length)) : 0;
  const fence = '`'.repeat(Math.max(3, maxRun + 1));
  return `${fence}\n${content}\n${fence}`;
}

export function buildAgentRunExportDefaultPath(runId: string, cwd?: string): string {
  const fileName = `agent-run-${runId}.md`;
  const trimmedCwd = cwd?.trim();
  if (!trimmedCwd) {
    return fileName;
  }
  const normalized = trimmedCwd.replace(/\/+$/, '');
  return normalized ? `${normalized}/${fileName}` : `/${fileName}`;
}

export function buildAgentRunExportMarkdown(
  snapshot: AgentRunSnapshot,
  fallbackRequest: string,
  summaryText?: string
): string {
  const goal = snapshot.goal_summary || fallbackRequest || '(not specified)';
  const reasonText = formatDetailedTerminalReason(snapshot.terminal_reason) ?? 'none';
  const lines: string[] = [
    `# Agent Run Result: ${snapshot.run_id}`,
    '',
    `- **run_id**: \`${snapshot.run_id}\``,
    `- **state**: \`${snapshot.state}\``,
    `- **goal**: ${goal}`,
    `- **terminal_reason**: ${reasonText}`,
  ];

  if (snapshot.state === 'failed' || snapshot.terminal_error) {
    lines.push('', '## Error Details', '');
    if (snapshot.terminal_error && snapshot.terminal_error.trim()) {
      lines.push(snapshot.terminal_error.trim());
    } else if (snapshot.terminal_reason) {
      lines.push(`- **reason**: ${reasonText}`);
      lines.push(wrapMarkdownCodeBlock(JSON.stringify(snapshot.terminal_reason, null, 2)));
    } else {
      lines.push('(no error detail recorded in snapshot)');
    }

    const failedSteps = snapshot.steps.filter(
      (s) =>
        s.command_state === 'failed' ||
        s.command_state === 'interrupted' ||
        s.command_state === 'unknown' ||
        (s.exit_code !== null && s.exit_code !== 0)
    );
    if (failedSteps.length > 0) {
      lines.push('', '### Failed Step Outputs', '');
      for (const s of failedSteps) {
        const exitStr = s.exit_code === null ? 'n/a' : String(s.exit_code);
        lines.push(`#### Step #${s.step_index} (${s.command_state}, exit=${exitStr})`);
        lines.push('');
        if (s.output_masked && s.output_masked.length > 0) {
          lines.push(wrapMarkdownCodeBlock(s.output_masked));
        } else {
          lines.push('(no masked output captured)');
        }
        lines.push('');
      }
      while (lines[lines.length - 1] === '') lines.pop();
    }
  }

  lines.push('', '## Steps', '');
  if (snapshot.steps.length === 0) {
    lines.push('(no planned steps)');
  } else {
    for (const s of snapshot.steps) {
      const gateLabel = formatStepGate(s.gate).label;
      const exitStr = s.exit_code === null ? 'n/a' : String(s.exit_code);
      lines.push(`### Step #${s.step_index} [${gateLabel}] ${s.command_state} (exit=${exitStr})`);
      lines.push('');
      lines.push(s.objective);
      lines.push('');
      if (s.output_masked && s.output_masked.length > 0) {
        lines.push(wrapMarkdownCodeBlock(s.output_masked));
      } else {
        lines.push('(no masked output captured)');
      }
      lines.push('');
    }
    while (lines[lines.length - 1] === '') lines.pop();
  }

  const trimmedSummary = summaryText?.trim();
  if (trimmedSummary) {
    lines.push('', '## Summary', '', trimmedSummary);
  }

  return `${lines.join('\n')}\n`;
}

export async function exportAgentRunResultFlow(
  snapshot: AgentRunSnapshot,
  fallbackRequest: string,
  cwd: string,
  summaryText: string,
  deps: {
    saveDialog?: typeof save;
    writeFile?: (path: string, content: string) => Promise<void>;
  } = {}
): Promise<string | null> {
  const saveFn = deps.saveDialog ?? save;
  const writeFn = deps.writeFile ?? TauriApi.writeFile;
  const selectedPath = await saveFn({
    defaultPath: buildAgentRunExportDefaultPath(snapshot.run_id, cwd),
    filters: [{ name: 'Markdown', extensions: ['md'] }],
  });
  if (!selectedPath) {
    return null;
  }
  const markdown = buildAgentRunExportMarkdown(snapshot, fallbackRequest, summaryText);
  await writeFn(selectedPath, markdown);
  return selectedPath;
}

export function buildAgentRunStartRequest(
  userRequest: string,
  workspaceRoot: string
): AgentStartRunRequest {
  return {
    user_request: userRequest.trim(),
    workspace_root: workspaceRoot ? workspaceRoot : null,
  };
}

export function buildAgentRunSummaryPrompt(
  snapshot: AgentRunSnapshot,
  fallbackRequest: string,
  language?: string
): string {
  const isJa = language === 'ja';
  const goal = snapshot.goal_summary || fallbackRequest || '(not specified)';
  const reasonText = formatTerminalReason(snapshot.terminal_reason) ?? 'none';
  const stepsText = snapshot.steps
    .map((s) => {
      const gate = formatStepGate(s.gate).label;
      const exitStr = s.exit_code === null ? 'n/a' : String(s.exit_code);
      const outSnippet = s.output_masked
        ? s.output_masked.slice(-240).trim().replace(/\n+/g, ' / ')
        : '(none)';
      return `- #${s.step_index} [${gate}] ${s.command_state} (exit=${exitStr}): ${s.objective} | output: ${outSnippet}`;
    })
    .join('\n');

  if (isJa) {
    return [
      '以下の Agent run の確定スナップショット（正本）を、事実に忠実に簡潔な日本語で要約してください。',
      '失敗・キャンセル・実行保留（had_execution_deferred=true）を成功と表現しないでください。出力にない推測や捏造はしないでください。',
      '',
      `run_id: ${snapshot.run_id}`,
      `state: ${snapshot.state}`,
      `goal: ${goal}`,
      `steps_executed: ${snapshot.total_steps_executed}/${snapshot.steps.length}`,
      `replans_used: ${snapshot.replans_used}`,
      `plan_revision: ${snapshot.plan_revision}`,
      `had_execution_deferred: ${snapshot.had_execution_deferred}`,
      `session_locked: ${snapshot.session_locked}`,
      `terminal_reason: ${reasonText}`,
      `terminal_error: ${snapshot.terminal_error ?? 'none'}`,
      'steps:',
      stepsText || '(none)',
    ].join('\n');
  }

  return [
    'Summarize the following authoritative Agent run snapshot concisely and faithfully.',
    'Do NOT describe failed, cancelled, or deferred runs (had_execution_deferred=true) as fully succeeded. Do NOT invent details absent from the snapshot.',
    '',
    `run_id: ${snapshot.run_id}`,
    `state: ${snapshot.state}`,
    `goal: ${goal}`,
    `steps_executed: ${snapshot.total_steps_executed}/${snapshot.steps.length}`,
    `replans_used: ${snapshot.replans_used}`,
    `plan_revision: ${snapshot.plan_revision}`,
    `had_execution_deferred: ${snapshot.had_execution_deferred}`,
    `session_locked: ${snapshot.session_locked}`,
    `terminal_reason: ${reasonText}`,
    `terminal_error: ${snapshot.terminal_error ?? 'none'}`,
    'steps:',
    stepsText || '(none)',
  ].join('\n');
}

export async function subscribeAgentRunEvents(
  runId: string,
  onRelevantEvent: () => void,
  listenFn: typeof listen = listen
): Promise<() => void> {
  const eventNames = [
    AGENT_RUN_EVENT_AWAITING_APPROVAL,
    AGENT_RUN_EVENT_COMPLETED,
    AGENT_RUN_EVENT_FAILED,
  ] as const;

  let disposed = false;
  const unlisteners: Array<() => void> = [];

  for (const eventName of eventNames) {
    const unlisten = await listenFn<AgentRunEventPayload>(eventName, (event) => {
      if (disposed) return;
      if (event.payload?.run_id === runId) {
        onRelevantEvent();
      }
    });
    if (disposed) {
      unlisten();
    } else {
      unlisteners.push(unlisten);
    }
  }

  return () => {
    disposed = true;
    while (unlisteners.length > 0) {
      const fn = unlisteners.pop();
      fn?.();
    }
  };
}

export async function startAgentRunFlow(
  userRequest: string,
  workspaceRoot: string
): Promise<AgentStartRunResponse> {
  return await TauriApi.agentStartRun(buildAgentRunStartRequest(userRequest, workspaceRoot));
}

export async function resumeAgentRunFlow(runId: string): Promise<AgentRunSnapshot> {
  return await TauriApi.agentResumeRun(runId);
}

export async function cancelAgentRunFlow(runId: string): Promise<AgentCancelRunResponse> {
  return await TauriApi.agentCancelRun(runId);
}

export async function refreshAgentRunSnapshotFlow(runId: string): Promise<AgentRunSnapshot> {
  return await TauriApi.agentGetRunSnapshot(runId);
}

export interface SummarizeAgentRunCallbacks {
  onChunk: (accumulatedText: string) => void;
  onComplete: (finalText: string) => void;
  onError: (errorMessage: string) => void;
  isActive?: () => boolean;
}

export async function summarizeAgentRunFlow(
  snapshot: AgentRunSnapshot,
  fallbackRequest: string,
  context: TerminalContext,
  aiConfig: AppConfig['ai'] | undefined,
  summaryFailedLabel: string,
  callbacks: SummarizeAgentRunCallbacks
): Promise<() => void> {
  const prompt = buildAgentRunSummaryPrompt(snapshot, fallbackRequest, context.language);
  const chatId = `agent-summary-${Date.now()}`;
  let accumulated = '';
  const isActive = callbacks.isActive ?? (() => true);

  try {
    const cleanup = await TauriApi.streamAiChat(
      chatId,
      [{ id: chatId, role: 'user', content: prompt }],
      context,
      (chunk) => {
        if (!isActive()) return;
        accumulated += chunk;
        callbacks.onChunk(accumulated);
      },
      () => {
        if (!isActive()) return;
        if (!accumulated.trim()) {
          callbacks.onError(summaryFailedLabel);
        } else {
          callbacks.onComplete(accumulated);
        }
      },
      aiConfig
    );
    if (!isActive()) {
      cleanup();
      return () => {};
    }
    return cleanup;
  } catch (err: unknown) {
    if (isActive()) {
      const msg =
        err instanceof Error
          ? `${summaryFailedLabel}: ${err.message}`
          : `${summaryFailedLabel}: ${String(err)}`;
      callbacks.onError(msg);
    }
    return () => {};
  }
}

function isTauriRuntime(): boolean {
  return (
    typeof window !== 'undefined' &&
    Boolean((window as unknown as { __TAURI_INTERNALS__?: unknown }).__TAURI_INTERNALS__)
  );
}

export interface AgentRunPanelProps {
  cwd: string;
  context: TerminalContext;
  aiConfig?: AppConfig['ai'];
  initialSnapshot?: AgentRunSnapshot | null;
  initialRequestText?: string;
  onSnapshotChange?: (snapshot: AgentRunSnapshot | null) => void;
  onRequestTextChange?: (requestText: string) => void;
  onOpenFile?: (filePath: string, line?: number) => void;
}

export const AgentRunPanel: React.FC<AgentRunPanelProps> = ({
  cwd,
  context,
  aiConfig,
  initialSnapshot = null,
  initialRequestText = '',
  onSnapshotChange,
  onRequestTextChange,
  onOpenFile,
}) => {
  const { t } = useI18n();
  const r = t.copilot.agentRun;

  const [requestInput, setRequestInput] = useState(initialRequestText);
  const [submittedRequest, setSubmittedRequest] = useState(initialRequestText);
  const [snapshot, setSnapshot] = useState<AgentRunSnapshot | null>(initialSnapshot);
  const updateSnapshot = useCallback(
    (next: AgentRunSnapshot | null) => {
      setSnapshot(next);
      onSnapshotChange?.(next);
    },
    [onSnapshotChange]
  );
  const [isStarting, setIsStarting] = useState(false);
  const [isResuming, setIsResuming] = useState(false);
  const [isCancelling, setIsCancelling] = useState(false);
  const [isRefreshing, setIsRefreshing] = useState(false);
  const [actionError, setActionError] = useState<string | null>(null);
  const [snapshotError, setSnapshotError] = useState<string | null>(null);
  const [expandedSteps, setExpandedSteps] = useState<Record<number, boolean>>({});
  const [summaryText, setSummaryText] = useState('');
  const [summaryError, setSummaryError] = useState<string | null>(null);
  const [isSummarizing, setIsSummarizing] = useState(false);
  const [isExporting, setIsExporting] = useState(false);
  const [exportSavedPath, setExportSavedPath] = useState<string | null>(null);
  const [exportError, setExportError] = useState<string | null>(null);

  const isStartingRef = useRef(false);
  const activeRunIdRef = useRef<string | null>(initialSnapshot?.run_id ?? null);
  const summaryCleanupRef = useRef<(() => void) | null>(null);
  const mountedRef = useRef(true);

  useEffect(() => {
    mountedRef.current = true;
    return () => {
      mountedRef.current = false;
      summaryCleanupRef.current?.();
      summaryCleanupRef.current = null;
    };
  }, []);

  const refreshSnapshot = useCallback(
    async (runId: string) => {
      if (!runId) return;
      setIsRefreshing(true);
      try {
        const next = await refreshAgentRunSnapshotFlow(runId);
        if (!mountedRef.current || activeRunIdRef.current !== runId) return;
        updateSnapshot(next);
        setSnapshotError(null);
      } catch (err: unknown) {
        if (!mountedRef.current || activeRunIdRef.current !== runId) return;
        setSnapshotError(err instanceof Error ? err.message : String(err));
      } finally {
        if (mountedRef.current && activeRunIdRef.current === runId) {
          setIsRefreshing(false);
        }
      }
    },
    [updateSnapshot]
  );

  // When returning to Agent tab with a non-terminal tracked run, pull once immediately
  // to catch up on any transitions that occurred while the panel was unmounted.
  const didInitialReconnectRef = useRef(false);
  useEffect(() => {
    if (didInitialReconnectRef.current) return;
    didInitialReconnectRef.current = true;
    if (initialSnapshot && shouldReconnectAgentRun(initialSnapshot) && isTauriRuntime()) {
      void refreshSnapshot(initialSnapshot.run_id);
    }
  }, [initialSnapshot, refreshSnapshot]);

  const activeRunId = snapshot?.run_id ?? null;
  const isTerminal = snapshot ? isAgentRunTerminalState(snapshot.state) : false;
  const shouldPoll = shouldPollAgentRun(snapshot);
  const shouldListen = shouldListenAgentRunEvents(snapshot);

  // Event-driven immediate pull for the active non-terminal run
  useEffect(() => {
    if (!activeRunId || !shouldListen || !isTauriRuntime()) {
      return;
    }
    let cancelled = false;
    let cleanup: (() => void) | null = null;

    void subscribeAgentRunEvents(activeRunId, () => {
      if (!cancelled) {
        void refreshSnapshot(activeRunId);
      }
    })
      .then((unsub) => {
        if (cancelled) {
          unsub();
        } else {
          cleanup = unsub;
        }
      })
      .catch(() => {
        // Non-fatal: auxiliary polling still tracks progress when driving
      });

    return () => {
      cancelled = true;
      cleanup?.();
    };
  }, [activeRunId, shouldListen, refreshSnapshot]);

  // Auxiliary 1.5s polling while non-terminal and driving
  useEffect(() => {
    if (!activeRunId || !shouldPoll) {
      return;
    }
    const timerId = window.setInterval(() => {
      void refreshSnapshot(activeRunId);
    }, AGENT_RUN_POLL_INTERVAL_MS);

    return () => {
      window.clearInterval(timerId);
    };
  }, [activeRunId, shouldPoll, refreshSnapshot]);

  const handleStart = async () => {
    const trimmed = requestInput.trim();
    if (!trimmed || isStartingRef.current) return;
    isStartingRef.current = true;
    const previousSnapshot = snapshot;
    const previousRunId = activeRunIdRef.current;
    setIsStarting(true);
    setActionError(null);
    setSnapshotError(null);
    summaryCleanupRef.current?.();
    summaryCleanupRef.current = null;
    setSummaryText('');
    setSummaryError(null);
    setIsSummarizing(false);
    setExportSavedPath(null);
    setExportError(null);
    activeRunIdRef.current = null;
    setExpandedSteps({});
    updateSnapshot(null);

    try {
      const res = await startAgentRunFlow(trimmed, cwd);
      if (!mountedRef.current) return;
      activeRunIdRef.current = res.run_id;
      setSubmittedRequest(trimmed);
      onRequestTextChange?.(trimmed);
      setExpandedSteps({});
      updateSnapshot(res.snapshot);
    } catch (err: unknown) {
      if (!mountedRef.current) return;
      if (previousSnapshot) {
        activeRunIdRef.current = previousRunId;
        updateSnapshot(previousSnapshot);
      }
      setActionError(err instanceof Error ? err.message : String(err));
    } finally {
      isStartingRef.current = false;
      if (mountedRef.current) {
        setIsStarting(false);
      }
    }
  };

  const handleResume = async () => {
    if (!snapshot || snapshot.state !== 'awaiting_approval' || isResuming) return;
    const runId = snapshot.run_id;
    setIsResuming(true);
    setActionError(null);
    try {
      const next = await resumeAgentRunFlow(runId);
      if (!mountedRef.current || activeRunIdRef.current !== runId) return;
      updateSnapshot(next);
    } catch (err: unknown) {
      if (!mountedRef.current || activeRunIdRef.current !== runId) return;
      setActionError(err instanceof Error ? err.message : String(err));
    } finally {
      if (mountedRef.current) {
        setIsResuming(false);
      }
    }
  };

  const handleCancel = async () => {
    if (!snapshot || isAgentRunTerminalState(snapshot.state) || isCancelling) return;
    const runId = snapshot.run_id;
    setIsCancelling(true);
    setActionError(null);
    try {
      await cancelAgentRunFlow(runId);
      // Do NOT optimistically mark cancelled; pull authoritative snapshot (incl. cancel_requested)
      await refreshSnapshot(runId);
    } catch (err: unknown) {
      if (!mountedRef.current || activeRunIdRef.current !== runId) return;
      setActionError(err instanceof Error ? err.message : String(err));
    } finally {
      if (mountedRef.current) {
        setIsCancelling(false);
      }
    }
  };

  const handleSummarize = async () => {
    if (!snapshot || !isAgentRunTerminalState(snapshot.state) || isSummarizing) return;
    const runId = snapshot.run_id;
    summaryCleanupRef.current?.();
    summaryCleanupRef.current = null;
    setSummaryText('');
    setSummaryError(null);
    setIsSummarizing(true);

    const cleanup = await summarizeAgentRunFlow(
      snapshot,
      submittedRequest,
      context,
      aiConfig,
      r.summaryFailed,
      {
        isActive: () => mountedRef.current && activeRunIdRef.current === runId,
        onChunk: (accumulated) => setSummaryText(accumulated),
        onComplete: () => setIsSummarizing(false),
        onError: (msg) => {
          setIsSummarizing(false);
          setSummaryError(msg);
        },
      }
    );
    if (mountedRef.current && activeRunIdRef.current === runId) {
      summaryCleanupRef.current = cleanup;
    } else {
      cleanup();
    }
  };

  const handleExport = async () => {
    if (!snapshot || !isAgentRunTerminalState(snapshot.state) || isExporting) return;
    const runId = snapshot.run_id;
    setIsExporting(true);
    setExportSavedPath(null);
    setExportError(null);
    try {
      const savedPath = await exportAgentRunResultFlow(
        snapshot,
        submittedRequest,
        cwd,
        summaryText
      );
      if (!mountedRef.current || activeRunIdRef.current !== runId) return;
      if (savedPath) {
        setExportSavedPath(savedPath);
      }
    } catch (err: unknown) {
      if (!mountedRef.current || activeRunIdRef.current !== runId) return;
      const detail = err instanceof Error ? err.message : String(err);
      setExportError(`${r.exportFailed} ${detail}`);
    } finally {
      if (mountedRef.current) {
        setIsExporting(false);
      }
    }
  };

  const toggleStep = (stepIndex: number) => {
    setExpandedSteps((prev) => ({
      ...prev,
      [stepIndex]: !prev[stepIndex],
    }));
  };

  const displayState = getAgentRunDisplayState(isStarting, snapshot);
  const goalText = snapshot ? snapshot.goal_summary || submittedRequest || snapshot.run_id : '';
  const terminalReasonText = snapshot ? formatTerminalReason(snapshot.terminal_reason) : null;

  return (
    <section className="agent-run-panel" data-testid="agent-run-panel">
      <div className="agent-approval-header">
        <div>
          <h3>{r.title}</h3>
          <p className="agent-approval-desc">{r.description}</p>
        </div>
        {snapshot && (
          <button
            type="button"
            className="history-action-btn"
            onClick={() => void refreshSnapshot(snapshot.run_id)}
            disabled={isRefreshing}
            title={r.refreshBtn}
            aria-label={r.refreshBtn}
          >
            <RefreshCw size={12} className={isRefreshing ? 'animate-spin' : undefined} />
          </button>
        )}
      </div>

      <div className="agent-run-start-form">
        <textarea
          className="agent-run-textarea"
          rows={2}
          placeholder={r.requestPlaceholder}
          aria-label={r.requestPlaceholder}
          value={requestInput}
          disabled={isStarting}
          onChange={(e) => {
            const val = e.target.value;
            setRequestInput(val);
            onRequestTextChange?.(val);
          }}
        />
        <div className="agent-run-form-actions">
          <button
            type="button"
            className="history-action-btn primary"
            data-testid="agent-run-start-btn"
            disabled={isStarting || !requestInput.trim()}
            onClick={() => void handleStart()}
          >
            {isStarting ? (
              <Loader2 size={12} className="animate-spin" />
            ) : (
              <Play size={12} />
            )}
            <span>{isStarting ? r.startingBtn : r.startBtn}</span>
          </button>
        </div>
      </div>

      {actionError && (
        <div className="history-status-notice error" role="alert" data-testid="agent-run-error">
          <AlertTriangle size={13} />
          <span>{actionError}</span>
        </div>
      )}

      {snapshotError && (
        <div className="history-status-notice warning" role="status">
          <AlertTriangle size={13} />
          <span>{snapshotError}</span>
        </div>
      )}

      {displayState === 'generating' && (
        <div
          className="agent-run-card agent-run-generating"
          data-testid="agent-run-generating"
          role="status"
          aria-live="polite"
          aria-atomic="true"
        >
          <div className="agent-run-generating-title">
            <Loader2 size={14} className="animate-spin" />
            <span>{r.generatingTitle}</span>
          </div>
          <p className="agent-approval-desc">{r.generatingCancelHint}</p>
        </div>
      )}

      {displayState === 'snapshot' && snapshot && (
        <div
          className="agent-run-card"
          data-testid="agent-run-snapshot"
          data-run-id={snapshot.run_id}
          data-run-state={snapshot.state}
        >
          <div className="agent-run-card-top">
            <span
              className={`agent-run-state-badge tone-${getAgentRunStateTone(snapshot.state)}`}
              data-testid="agent-run-state-badge"
              role="status"
              aria-live="polite"
              aria-atomic="true"
            >
              {r.stateLabels[snapshot.state] ?? snapshot.state}
            </span>
            <span className="agent-run-id">{snapshot.run_id}</span>
          </div>

          <div className="agent-run-goal">
            <span className="agent-approval-section-label">{r.goalLabel}</span>
            <div className="agent-approval-detail-line">{goalText}</div>
          </div>

          <div className="agent-run-metrics">
            <span>{r.progressLabel(snapshot.total_steps_executed, snapshot.steps.length)}</span>
            <span>{r.replansLabel(snapshot.replans_used)}</span>
            <span>{r.revisionLabel(snapshot.plan_revision)}</span>
          </div>

          {typeof snapshot.max_steps === 'number' &&
            snapshot.max_steps > 0 &&
            snapshot.steps.length > snapshot.max_steps && (
              <div
                className="history-status-notice warning"
                role="note"
                data-testid="agent-run-step-limit-notice"
              >
                <AlertTriangle size={13} />
                <span>{r.stepLimitNotice(snapshot.steps.length, snapshot.max_steps)}</span>
              </div>
            )}

          {(snapshot.cancel_requested || snapshot.had_execution_deferred || snapshot.session_locked) && (
            <div className="agent-run-flags">
              {snapshot.cancel_requested && !isTerminal && (
                <span className="agent-run-flag warning" data-testid="agent-run-cancel-requested">
                  <AlertTriangle size={11} />
                  <span>{r.cancelRequestedBadge}</span>
                </span>
              )}
              {snapshot.had_execution_deferred && (
                <span className="agent-run-flag warning" data-testid="agent-run-deferred-flag">
                  <AlertTriangle size={11} />
                  <span>{r.deferredBadge}</span>
                </span>
              )}
              {snapshot.session_locked && (
                <span className="agent-run-flag locked" data-testid="agent-run-session-locked-flag">
                  <Lock size={11} />
                  <span>{r.sessionLockedBadge}</span>
                </span>
              )}
            </div>
          )}

          {snapshot.state === 'awaiting_approval' && (
            <div className="history-status-notice warning" role="note">
              <span>{r.approvalGuideHint}</span>
            </div>
          )}

          {!isTerminal && (
            <div className="agent-run-controls">
              <button
                type="button"
                className="history-action-btn primary"
                data-testid="agent-run-resume-btn"
                disabled={snapshot.state !== 'awaiting_approval' || isResuming}
                onClick={() => void handleResume()}
              >
                {isResuming ? (
                  <Loader2 size={12} className="animate-spin" />
                ) : (
                  <RotateCcw size={12} />
                )}
                <span>{isResuming ? r.resumingBtn : r.resumeBtn}</span>
              </button>
              <button
                type="button"
                className="history-action-btn danger"
                data-testid="agent-run-cancel-btn"
                disabled={isCancelling}
                onClick={() => void handleCancel()}
              >
                {isCancelling ? (
                  <Loader2 size={12} className="animate-spin" />
                ) : (
                  <Square size={12} />
                )}
                <span>{isCancelling ? r.cancellingBtn : r.cancelBtn}</span>
              </button>
            </div>
          )}

          <div className="agent-run-steps">
            <div className="agent-approval-section-label">{r.stepsTitle}</div>
            {snapshot.steps.length === 0 ? (
              <div className="agent-approval-empty">{r.noStepsYet}</div>
            ) : (
              snapshot.steps.map((step) => {
                const isExpanded = Boolean(expandedSteps[step.step_index]);
                const gateInfo = formatStepGate(step.gate);
                return (
                  <div
                    key={`${snapshot.run_id}-${snapshot.plan_revision}-${step.step_index}`}
                    className="history-step-row"
                    data-testid="agent-run-step-row"
                  >
                    <button
                      type="button"
                      className="history-step-summary"
                      aria-expanded={isExpanded}
                      onClick={() => toggleStep(step.step_index)}
                    >
                      {isExpanded ? <ChevronDown size={12} /> : <ChevronRight size={12} />}
                      <span className="agent-run-step-index">#{step.step_index}</span>
                      <span className="agent-run-step-objective">{step.objective}</span>
                      <span className={`agent-run-gate-badge tone-${gateInfo.tone}`}>
                        {gateInfo.label}
                      </span>
                      <span className="agent-run-step-cmd-state">{step.command_state}</span>
                      {step.exit_code !== null && (
                        <span
                          className={`agent-run-step-exit ${step.exit_code === 0 ? 'ok' : 'err'}`}
                        >
                          {step.exit_code === 0 ? '✓ 0' : `✗ ${step.exit_code}`}
                        </span>
                      )}
                    </button>
                    {isExpanded && (
                      <div className="agent-run-step-detail">
                        {step.output_masked ? (
                          <>
                            <pre className="agent-approval-cmd">{step.output_masked}</pre>
                            {onOpenFile && (() => {
                              const refs = extractFileLineReferences(step.output_masked, cwd);
                              if (refs.length === 0) return null;
                              return (
                                <div className="editor-line-jump-links" data-testid="agent-step-jump-links">
                                  {refs.map((ref) => (
                                    <button
                                      key={`${ref.resolvedPath}:${ref.line}`}
                                      type="button"
                                      className="editor-line-jump-btn"
                                      data-testid="editor-line-jump-btn"
                                      title={`${ref.resolvedPath}:${ref.line}`}
                                      onClick={() => onOpenFile(ref.resolvedPath, ref.line)}
                                    >
                                      <FileCode size={11} />
                                      <span>{t.copilot.openInEditor(ref.displayLabel)}</span>
                                    </button>
                                  ))}
                                </div>
                              );
                            })()}
                          </>
                        ) : (
                          <div className="agent-approval-desc">{r.noOutput}</div>
                        )}
                      </div>
                    )}
                  </div>
                );
              })
            )}
          </div>

          {isTerminal && (
            <div className="agent-run-result" data-testid="agent-run-result">
              <div className="agent-approval-section-label">{r.resultTitle}</div>
              {terminalReasonText && (
                <div className="agent-approval-detail-line">
                  <strong>{r.reasonLabel}:</strong> {terminalReasonText}
                </div>
              )}
              {snapshot.terminal_error && (
                <>
                  <div className="agent-approval-detail-line agent-run-terminal-error">
                    <strong>{r.errorLabel}:</strong> {snapshot.terminal_error}
                  </div>
                  {onOpenFile && (() => {
                    const refs = extractFileLineReferences(snapshot.terminal_error, cwd);
                    if (refs.length === 0) return null;
                    return (
                      <div className="editor-line-jump-links" data-testid="agent-error-jump-links">
                        {refs.map((ref) => (
                          <button
                            key={`${ref.resolvedPath}:${ref.line}`}
                            type="button"
                            className="editor-line-jump-btn"
                            data-testid="editor-line-jump-btn"
                            title={`${ref.resolvedPath}:${ref.line}`}
                            onClick={() => onOpenFile(ref.resolvedPath, ref.line)}
                          >
                            <FileCode size={11} />
                            <span>{t.copilot.openInEditor(ref.displayLabel)}</span>
                          </button>
                        ))}
                      </div>
                    );
                  })()}
                </>
              )}

              <div className="agent-run-summary-actions">
                <button
                  type="button"
                  className="history-action-btn"
                  data-testid="agent-run-summarize-btn"
                  disabled={isSummarizing}
                  onClick={() => void handleSummarize()}
                >
                  {isSummarizing ? (
                    <Loader2 size={12} className="animate-spin" />
                  ) : (
                    <Sparkles size={12} />
                  )}
                  <span>{isSummarizing ? r.summarizingBtn : r.summarizeBtn}</span>
                </button>
                <button
                  type="button"
                  className="history-action-btn"
                  data-testid="agent-run-export-btn"
                  disabled={isExporting}
                  onClick={() => void handleExport()}
                >
                  {isExporting ? (
                    <Loader2 size={12} className="animate-spin" />
                  ) : (
                    <Download size={12} />
                  )}
                  <span>{isExporting ? r.exportingBtn : r.exportBtn}</span>
                </button>
              </div>

              {exportSavedPath && (
                <div
                  className="history-status-notice success"
                  role="status"
                  data-testid="agent-run-export-success"
                >
                  <span>{r.exportSaved(exportSavedPath)}</span>
                </div>
              )}

              {exportError && (
                <div
                  className="history-status-notice error"
                  role="alert"
                  data-testid="agent-run-export-error"
                >
                  <AlertTriangle size={13} />
                  <span>{exportError}</span>
                </div>
              )}

              {(summaryText || summaryError) && (
                <div className="agent-run-summary-box" data-testid="agent-run-summary-box">
                  <div className="agent-run-summary-header">{r.summaryTitle}</div>
                  <div className="agent-run-summary-note">{r.summaryAuxiliaryNote}</div>
                  {summaryError ? (
                    <div className="agent-run-summary-error">{summaryError}</div>
                  ) : (
                    <pre className="agent-run-summary-text">{summaryText}</pre>
                  )}
                </div>
              )}
            </div>
          )}
        </div>
      )}
    </section>
  );
};
