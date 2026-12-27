import React, { useState, useEffect, useRef } from 'react';
import {
  Plus,
  Trash2,
  Play,
  Copy,
  Check,
  ArrowRight,
  Sparkles,
  ChevronUp,
  ChevronDown,
} from 'lucide-react';
import { useI18n } from '../i18n';
import { TauriApi } from '../services/tauriApi';
import type {
  ApprovalDisplayInfo,
  CommandRequest,
  CommandResult,
  PipelineApprovalSubmitResponse,
  PipelinePolicyEvaluation,
  PipelineSafeExecuteResponse,
} from '../types';

export interface PipelineStage {
  id: string;
  command: string;
  explanation?: string;
}

export interface PipelinePreset {
  name: string;
  stages: Array<{ command: string; explanation?: string }>;
}

export type PipelineRunPhase =
  | 'idle'
  | 'evaluating'
  | 'awaiting_approval'
  | 'approved_ready'
  | 'executing'
  | 'completed'
  | 'failed'
  | 'blocked';

export type PipelineTerminalNotice = 'denied' | 'timed_out' | null;

export interface PipelineRunState {
  phase: PipelineRunPhase;
  pipelineRunId: string | null;
  approvalId: string | null;
  evaluation: PipelinePolicyEvaluation | null;
  result: CommandResult | null;
  error: string | null;
  notice: PipelineTerminalNotice;
}

export const INITIAL_PIPELINE_RUN_STATE: PipelineRunState = {
  phase: 'idle',
  pipelineRunId: null,
  approvalId: null,
  evaluation: null,
  result: null,
  error: null,
  notice: null,
};

export function resetPipelineRunState(): PipelineRunState {
  return { ...INITIAL_PIPELINE_RUN_STATE };
}

export interface PipelineApiClient {
  pipelineEvaluate: (params: {
    sessionId: string;
    segments: string[];
  }) => Promise<PipelinePolicyEvaluation>;
  pipelineExecuteSafe: (params: {
    sessionId: string;
    paneId?: string | null;
    segments: string[];
  }) => Promise<PipelineSafeExecuteResponse>;
  pipelineSubmitApproval: (params: {
    sessionId: string;
    paneId?: string | null;
    segments: string[];
  }) => Promise<PipelineApprovalSubmitResponse>;
  pipelineExecuteApproved: (params: {
    sessionId: string;
    paneId?: string | null;
    pipelineRunId: string;
    segments: string[];
  }) => Promise<CommandResult>;
  agentListApprovalItems: (runId?: string | null) => Promise<{ items: ApprovalDisplayInfo[] }>;
}

export interface PipelineBuilderPanelProps {
  initialCommand?: string;
  stages?: PipelineStage[];
  onStagesChange?: (stages: PipelineStage[]) => void;
  activeSessionId?: string;
  activePaneId?: string;
  initialRunState?: PipelineRunState;
  onRunStateChange?: (state: PipelineRunState) => void;
  /** Mirrors `ai.pipeline_allow_file_creation` (read-only display; defaults to false). */
  allowFileCreation?: boolean;
  /** Mirrors `ai.pipeline_allow_tee` (read-only display; defaults to false). */
  allowTee?: boolean;
}

export const DEFAULT_PIPELINE_STAGES: PipelineStage[] = [
  { id: '1', command: 'cat app.log', explanation: 'ファイル内容を出力' },
  { id: '2', command: 'grep -i "error"', explanation: 'エラー行のみ抽出' },
  { id: '3', command: 'wc -l', explanation: '該当行数をカウント' },
];

export const COMMON_PRESETS: PipelinePreset[] = [
  {
    name: 'Top 10 IP 集計 (アクセスログ)',
    stages: [
      { command: 'cat access.log', explanation: 'ログファイルを読み出す' },
      { command: "awk '{print $1}'", explanation: '第1カラム(クライアントIP)を抽出' },
      { command: 'sort', explanation: '同一IPを並べ替え' },
      { command: 'uniq -c', explanation: 'IPごとの出現件数を集計' },
      { command: 'sort -nr', explanation: '件数の多い順に降順ソート' },
      { command: 'head -n 10', explanation: '上位10件を抽出' },
    ],
  },
  {
    name: '大容量ディスク消費調査',
    stages: [
      { command: 'du -h --max-depth=1 .', explanation: 'カレント配下のフォルダサイズ一覧' },
      { command: 'sort -hr', explanation: '人間が読める単位(GB/MB)で降順ソート' },
      { command: 'head -n 10', explanation: '上位10件を表示' },
    ],
  },
  {
    name: 'メモリ消費プロセス上位',
    stages: [
      { command: 'ps aux', explanation: '全プロセス一覧を取得' },
      { command: 'sort -rk 4', explanation: '%MEM カラムで降順ソート' },
      { command: "awk '{print $2, $4, $11}'", explanation: 'PID, %MEM, コマンド名のみ抽出' },
      { command: 'head -n 10', explanation: 'トップ10を表示' },
    ],
  },
  {
    name: 'Git コミット著者別ランキング',
    stages: [
      { command: "git log --format='%an'", explanation: '全コミットの作者名を出力' },
      { command: 'sort', explanation: '作者名で並び替え' },
      { command: 'uniq -c', explanation: 'コミット数をカウント' },
      { command: 'sort -nr', explanation: 'コミット数降順ソート' },
    ],
  },
  {
    name: 'JSON 配列の抽出・整形 (jq)',
    stages: [
      { command: 'cat package.json', explanation: 'JSONファイルを出力' },
      { command: 'jq .dependencies', explanation: 'dependenciesオブジェクトを抽出' },
      { command: 'grep -v "[{}]"', explanation: 'ブラケット行を除外' },
      { command: 'wc -l', explanation: 'パッケージ行数をカウント' },
    ],
  },
];

export const SUGGESTED_SNIPPETS: string[] = [
  'grep -i "error"',
  "awk '{print $1}'",
  'sort -u',
  'uniq -c',
  'sort -nr',
  'head -n 10',
  'tail -n 20',
  'wc -l',
  'sed "s/foo/bar/g"',
  'tr "a-z" "A-Z"',
  'cut -d "," -f 1',
  'jq "."',
];

export function parseInitialPipelineStages(initialCommand?: string): PipelineStage[] | null {
  if (!initialCommand || !initialCommand.includes('|')) {
    return null;
  }
  const now = Date.now();
  return initialCommand
    .split('|')
    .map((p) => p.trim())
    .map((p, idx) => ({
      id: String(now + idx),
      command: p,
    }));
}

export function composePipelineCommand(stages: PipelineStage[]): string {
  return stages
    .map((s) => s.command.trim())
    .filter((c) => c.length > 0)
    .join(' | ');
}

export function extractPipelineSegments(stages: PipelineStage[]): string[] {
  return stages
    .map((s) => s.command.trim())
    .filter((c) => c.length > 0);
}

/**
 * Transitions `awaiting_approval` based on the latest approval registry snapshot.
 * Never executes a pipeline automatically when approval becomes `approved_not_executed`.
 */
export function resolvePipelineApprovalState(
  current: PipelineRunState,
  items: ApprovalDisplayInfo[]
): PipelineRunState {
  if (current.phase !== 'awaiting_approval' || !current.pipelineRunId) {
    return current;
  }
  const matched = items.find(
    (item) =>
      (current.approvalId && item.approval_id === current.approvalId) ||
      item.run_id === current.pipelineRunId
  );
  if (!matched) {
    return current;
  }
  if (matched.state === 'approved_not_executed') {
    return {
      ...current,
      phase: 'approved_ready',
      approvalId: matched.approval_id,
      error: null,
      notice: null,
    };
  }
  if (matched.state === 'denied') {
    return {
      ...current,
      phase: 'failed',
      pipelineRunId: null,
      approvalId: null,
      notice: 'denied',
      error: null,
    };
  }
  if (matched.state === 'timed_out') {
    return {
      ...current,
      phase: 'failed',
      pipelineRunId: null,
      approvalId: null,
      notice: 'timed_out',
      error: null,
    };
  }
  return current;
}

/**
 * Step 9.4 Pipeline Run state machine transition handler.
 *
 * - `approved_ready`: executes once via `pipelineExecuteApproved`.
 * - `awaiting_approval`: refreshes approval status via `agentListApprovalItems` (approval != execution).
 * - otherwise: evaluates whole pipeline via `pipelineEvaluate`:
 *   - `AgentSafe` -> executes via `pipelineExecuteSafe`.
 *   - `AgentReview` -> submits approval via `pipelineSubmitApproval` and waits in `awaiting_approval`.
 *   - `AgentBlock` -> transitions to `blocked` with reason (neither executes nor submits approval).
 */
export async function runPipelineAction(params: {
  current: PipelineRunState;
  stages: PipelineStage[];
  sessionId?: string;
  paneId?: string | null;
  api?: PipelineApiClient;
  noSessionError?: string;
}): Promise<PipelineRunState> {
  const api = params.api ?? TauriApi;
  const segments = extractPipelineSegments(params.stages);
  if (segments.length === 0) {
    return resetPipelineRunState();
  }
  if (!params.sessionId) {
    return {
      ...resetPipelineRunState(),
      phase: 'failed',
      error: params.noSessionError ?? 'No active terminal session is available.',
    };
  }

  try {
    if (params.current.phase === 'awaiting_approval' && params.current.pipelineRunId) {
      const snapshot = await api.agentListApprovalItems(params.current.pipelineRunId);
      return resolvePipelineApprovalState(params.current, snapshot.items);
    }

    if (params.current.phase === 'approved_ready' && params.current.pipelineRunId) {
      const result = await api.pipelineExecuteApproved({
        sessionId: params.sessionId,
        paneId: params.paneId ?? null,
        pipelineRunId: params.current.pipelineRunId,
        segments,
      });
      return {
        ...params.current,
        phase: result.status === 'completed' ? 'completed' : 'failed',
        pipelineRunId: null,
        approvalId: null,
        result,
        error: null,
        notice: null,
      };
    }

    const evaluation = await api.pipelineEvaluate({
      sessionId: params.sessionId,
      segments,
    });

    if (evaluation.action === 'AgentBlock') {
      return {
        phase: 'blocked',
        pipelineRunId: null,
        approvalId: null,
        evaluation,
        result: null,
        error: null,
        notice: null,
      };
    }

    if (evaluation.action === 'AgentSafe') {
      const safeRes = await api.pipelineExecuteSafe({
        sessionId: params.sessionId,
        paneId: params.paneId ?? null,
        segments,
      });
      if (!safeRes.executed) {
        return {
          phase: safeRes.evaluation.action === 'AgentBlock' ? 'blocked' : 'idle',
          pipelineRunId: null,
          approvalId: null,
          evaluation: safeRes.evaluation,
          result: null,
          error: null,
          notice: null,
        };
      }
      return {
        phase: safeRes.result?.status === 'completed' ? 'completed' : 'failed',
        pipelineRunId: safeRes.pipeline_run_id ?? null,
        approvalId: null,
        evaluation: safeRes.evaluation,
        result: safeRes.result ?? null,
        error: null,
        notice: null,
      };
    }

    // AgentReview: submit approval request and wait without executing.
    const submitRes = await api.pipelineSubmitApproval({
      sessionId: params.sessionId,
      paneId: params.paneId ?? null,
      segments,
    });
    if (!submitRes.submitted) {
      return {
        phase: submitRes.evaluation.action === 'AgentBlock' ? 'blocked' : 'idle',
        pipelineRunId: null,
        approvalId: null,
        evaluation: submitRes.evaluation,
        result: null,
        error: null,
        notice: null,
      };
    }
    return {
      phase: 'awaiting_approval',
      pipelineRunId: submitRes.pipeline_run_id ?? null,
      approvalId: submitRes.approval_id ?? null,
      evaluation: submitRes.evaluation,
      result: null,
      error: null,
      notice: null,
    };
  } catch (err) {
    return {
      ...resetPipelineRunState(),
      phase: 'failed',
      error: err instanceof Error ? err.message : String(err),
    };
  }
}

/**
 * Step 9.3/9.4 TS mirror of Rust `CommandRequest` for Pipeline requests.
 */
export interface PipelineCommandRequestInput {
  requestId: string;
  segments: string[];
  composedCommand: string;
  cwd: string;
  sessionId: string;
  paneId: string;
}

export function buildPipelineCommandRequest(
  input: PipelineCommandRequestInput
): CommandRequest | null {
  const normalizedSegments = input.segments
    .map((segment) => segment.trim())
    .filter((segment) => segment.length > 0);
  const composed = input.composedCommand.trim();
  if (!composed || normalizedSegments.length === 0) {
    return null;
  }
  return {
    request_id: input.requestId,
    source: 'pipeline',
    session_id: input.sessionId,
    pane_id: input.paneId,
    run_id: null,
    step_index: null,
    raw_command: composed,
    cwd: input.cwd,
    approval_ticket_id: null,
    policy_decision: null,
    approval_request_id: null,
    pipeline_segments: normalizedSegments,
  };
}

export function addPipelineStage(stages: PipelineStage[], cmd: string = ''): PipelineStage[] {
  return [
    ...stages,
    {
      id: `st_${Date.now()}_${Math.random().toString(36).slice(2, 6)}`,
      command: cmd || 'grep "pattern"',
    },
  ];
}

export function updatePipelineStage(
  stages: PipelineStage[],
  id: string,
  newCmd: string
): PipelineStage[] {
  return stages.map((s) => (s.id === id ? { ...s, command: newCmd } : s));
}

export function removePipelineStage(stages: PipelineStage[], id: string): PipelineStage[] {
  if (stages.length <= 1) return stages;
  return stages.filter((s) => s.id !== id);
}

export function movePipelineStage(
  stages: PipelineStage[],
  index: number,
  direction: 'up' | 'down'
): PipelineStage[] {
  const targetIdx = direction === 'up' ? index - 1 : index + 1;
  if (targetIdx < 0 || targetIdx >= stages.length) return stages;
  const next = [...stages];
  const temp = next[index];
  next[index] = next[targetIdx];
  next[targetIdx] = temp;
  return next;
}

export function applyPipelinePreset(preset: PipelinePreset): PipelineStage[] {
  const now = Date.now();
  return preset.stages.map((st, idx) => ({
    id: `st_${now}_${idx}`,
    command: st.command,
    explanation: st.explanation,
  }));
}

export const PipelineBuilderPanel: React.FC<PipelineBuilderPanelProps> = ({
  initialCommand,
  stages: controlledStages,
  onStagesChange,
  activeSessionId,
  activePaneId,
  initialRunState,
  onRunStateChange,
  allowFileCreation = false,
  allowTee = false,
}) => {
  const { language, t } = useI18n();
  const isJa = language === 'ja';
  const [internalStages, setInternalStages] = useState<PipelineStage[]>(
    () => parseInitialPipelineStages(initialCommand) ?? DEFAULT_PIPELINE_STAGES
  );
  const [runState, setRunState] = useState<PipelineRunState>(
    () => initialRunState ?? INITIAL_PIPELINE_RUN_STATE
  );
  const onRunStateChangeRef = useRef(onRunStateChange);
  onRunStateChangeRef.current = onRunStateChange;
  const didMountRunStateRef = useRef(false);
  useEffect(() => {
    if (!didMountRunStateRef.current) {
      didMountRunStateRef.current = true;
      return;
    }
    onRunStateChangeRef.current?.(runState);
  }, [runState]);
  const stages = controlledStages ?? internalStages;
  // Reset any pending run/approval state whenever stages change to prevent approval drift.
  const updateStages = (
    updater: PipelineStage[] | ((prev: PipelineStage[]) => PipelineStage[])
  ) => {
    setRunState(resetPipelineRunState());
    if (onStagesChange) {
      const next = typeof updater === 'function' ? updater(stages) : updater;
      onStagesChange(next);
    } else {
      setInternalStages(updater);
    }
  };
  const [copied, setCopied] = useState(false);

  useEffect(() => {
    if (controlledStages) return;
    const parsed = parseInitialPipelineStages(initialCommand);
    if (parsed) {
      setInternalStages(parsed);
      setRunState(resetPipelineRunState());
    }
  }, [initialCommand, controlledStages]);

  const fullPipelineCommand = composePipelineCommand(stages);
  const isBusy = runState.phase === 'evaluating' || runState.phase === 'executing';

  const handleCopy = () => {
    navigator.clipboard.writeText(fullPipelineCommand);
    setCopied(true);
    setTimeout(() => setCopied(false), 1500);
  };

  const handleRun = async () => {
    if (isBusy) return;
    const prev = runState;
    setRunState({
      ...prev,
      phase: prev.phase === 'approved_ready' ? 'executing' : 'evaluating',
      error: null,
      notice: null,
    });
    const next = await runPipelineAction({
      current: prev,
      stages,
      sessionId: activeSessionId,
      paneId: activePaneId ?? null,
      noSessionError: t.pipeline.noSessionError,
    });
    setRunState(next);
  };

  return (
    <div className="pipeline-panel" data-testid="pipeline-builder-panel">
      {/* D-P10-17: Read-only Pipeline policy flag status (display only; toggle in Settings) */}
      <div
        className="agent-approval-meta-row"
        data-testid="pipeline-policy-flags"
        aria-label={t.settings.fileWritePolicyTitle}
        style={{ justifyContent: 'flex-start', gap: 6, flexWrap: 'wrap', marginBottom: 8 }}
      >
        <span
          className="history-meta-chip"
          data-testid="pipeline-flag-file-creation"
          data-flag-enabled={String(allowFileCreation)}
          title={t.settings.pipelineAllowFileCreationLabel}
          style={
            allowFileCreation
              ? {
                  background: 'rgba(16, 185, 129, 0.16)',
                  borderColor: 'rgba(16, 185, 129, 0.45)',
                  color: '#6ee7b7',
                  fontWeight: 600,
                }
              : { opacity: 0.72 }
          }
        >
          {t.pipeline.fileCreationFlagLabel}: {allowFileCreation ? t.pipeline.flagOn : t.pipeline.flagOff}
        </span>
        <span
          className="history-meta-chip"
          data-testid="pipeline-flag-tee"
          data-flag-enabled={String(allowTee)}
          title={t.settings.pipelineAllowTeeLabel}
          style={
            allowTee
              ? {
                  background: 'rgba(16, 185, 129, 0.16)',
                  borderColor: 'rgba(16, 185, 129, 0.45)',
                  color: '#6ee7b7',
                  fontWeight: 600,
                }
              : { opacity: 0.72 }
          }
        >
          {t.pipeline.teeFlagLabel}: {allowTee ? t.pipeline.flagOn : t.pipeline.flagOff}
        </span>
      </div>

      {/* Presets Bar */}
      <div className="pipeline-presets-bar">
        <span className="pipeline-presets-label">
          <Sparkles size={12} />
          {isJa ? 'プリセット:' : 'Presets:'}
        </span>
        {COMMON_PRESETS.map((p, idx) => (
          <button
            key={idx}
            type="button"
            className="pipeline-preset-btn"
            onClick={() => updateStages(applyPipelinePreset(p))}
          >
            {p.name}
          </button>
        ))}
      </div>

      {/* Stages List */}
      <div className="pipeline-stages-list">
        {stages.map((stage, idx) => (
          <div key={stage.id} className="pipeline-stage-row" data-testid="pipeline-stage-row">
            <div className="pipeline-stage-index">{idx + 1}</div>

            <div className="pipeline-stage-card">
              <input
                type="text"
                className="pipeline-stage-input"
                value={stage.command}
                onChange={(e) => updateStages((prev) => updatePipelineStage(prev, stage.id, e.target.value))}
                placeholder="例: grep 'error'"
                aria-label={isJa ? `ステージ ${idx + 1} のコマンド` : `Stage ${idx + 1} command`}
              />

              <div className="pipeline-stage-controls">
                <button
                  type="button"
                  className="pipeline-icon-btn"
                  onClick={() => updateStages((prev) => movePipelineStage(prev, idx, 'up'))}
                  disabled={idx === 0}
                  title={isJa ? '上へ移動' : 'Move stage up'}
                  aria-label={isJa ? '上へ移動' : 'Move stage up'}
                >
                  <ChevronUp size={14} />
                </button>
                <button
                  type="button"
                  className="pipeline-icon-btn"
                  onClick={() => updateStages((prev) => movePipelineStage(prev, idx, 'down'))}
                  disabled={idx === stages.length - 1}
                  title={isJa ? '下へ移動' : 'Move stage down'}
                  aria-label={isJa ? '下へ移動' : 'Move stage down'}
                >
                  <ChevronDown size={14} />
                </button>
                <button
                  type="button"
                  className="pipeline-icon-btn danger"
                  onClick={() => updateStages((prev) => removePipelineStage(prev, stage.id))}
                  disabled={stages.length <= 1}
                  title={isJa ? 'ステージを削除' : 'Remove stage'}
                  aria-label={isJa ? 'ステージを削除' : 'Remove stage'}
                >
                  <Trash2 size={14} />
                </button>
              </div>
            </div>

            {idx < stages.length - 1 && (
              <div className="pipeline-pipe-arrow" aria-hidden="true">
                <ArrowRight size={14} />
              </div>
            )}
          </div>
        ))}

        {/* Add Stage button & Quick snippets */}
        <div className="pipeline-add-bar">
          <button
            type="button"
            className="pipeline-add-btn"
            data-testid="pipeline-add-stage-btn"
            onClick={() => updateStages((prev) => addPipelineStage(prev))}
          >
            <Plus size={14} />
            {isJa ? 'パイプ (|) を追加' : 'Add Pipe (|)'}
          </button>

          <div className="pipeline-snippets-scroll">
            {SUGGESTED_SNIPPETS.slice(0, 6).map((snip, idx) => (
              <button
                key={idx}
                type="button"
                className="pipeline-snippet-btn"
                onClick={() => updateStages((prev) => addPipelineStage(prev, snip))}
              >
                + {snip}
              </button>
            ))}
          </div>
        </div>
      </div>

      {/* Evaluation / Approval / Execution Status */}
      {runState.phase !== 'idle' && (
        <div
          className={`pipeline-status-banner pipeline-status-${runState.phase}`}
          data-testid={`pipeline-status-${runState.phase}`}
        >
          {runState.phase === 'evaluating' && <span>{t.pipeline.evaluating}</span>}
          {runState.phase === 'executing' && <span>{t.pipeline.executing}</span>}
          {runState.phase === 'awaiting_approval' && (
            <div>
              <strong>{t.pipeline.awaitingApprovalTitle}</strong>
              <p>{t.pipeline.awaitingApprovalHint}</p>
              {runState.evaluation?.reason && <p>{runState.evaluation.reason}</p>}
            </div>
          )}
          {runState.phase === 'approved_ready' && (
            <div>
              <strong>{t.pipeline.approvedReadyTitle}</strong>
              <p>{t.pipeline.approvedReadyHint}</p>
            </div>
          )}
          {runState.phase === 'blocked' && (
            <div>
              <strong>{t.pipeline.blockedTitle}</strong>
              {runState.evaluation?.reason && <p>{runState.evaluation.reason}</p>}
            </div>
          )}
          {runState.result && (runState.phase === 'completed' || runState.phase === 'failed') && (
            <div>
              <strong>{t.pipeline.resultTitle}</strong>
              <div>
                <span>
                  {t.pipeline.resultStatusLabel}: {runState.result.status}
                </span>{' '}
                <span>
                  {t.pipeline.resultExitCodeLabel}: {runState.result.exit_code ?? '—'}
                </span>{' '}
                <span>
                  {t.pipeline.resultDurationLabel}:{' '}
                  {runState.result.duration_ms != null ? `${runState.result.duration_ms}ms` : '—'}
                </span>
              </div>
              {(runState.evaluation?.segments.length ?? 0) >= 2 && (
                <p data-testid="pipeline-result-last-stage-note">
                  {t.pipeline.resultLastStageNote}
                </p>
              )}
            </div>
          )}
          {runState.notice === 'denied' && <p>{t.pipeline.deniedNotice}</p>}
          {runState.notice === 'timed_out' && <p>{t.pipeline.timedOutNotice}</p>}
          {runState.error && (
            <div>
              <strong>{t.pipeline.errorTitle}</strong>
              <p>{runState.error}</p>
            </div>
          )}
        </div>
      )}

      {/* Live Preview & Action Footer */}
      <div className="pipeline-footer">
        <div>
          <div className="pipeline-preview-label">
            {isJa ? '合成コマンドプレビュー:' : 'Composed Command Preview:'}
          </div>
          <div className="pipeline-preview-box" data-testid="pipeline-preview">
            $ {fullPipelineCommand || (isJa ? '# コマンドを入力してください' : '# Enter command steps')}
          </div>
        </div>

        <div className="pipeline-footer-actions">
          <button
            type="button"
            className={`pipeline-copy-btn ${copied ? 'copied' : ''}`}
            data-testid="pipeline-copy-btn"
            onClick={handleCopy}
          >
            {copied ? <Check size={14} /> : <Copy size={14} />}
            {copied ? (isJa ? 'コピー完了' : 'Copied!') : (isJa ? 'コマンドをコピー' : 'Copy Command')}
          </button>

          <button
            type="button"
            className="pipeline-run-btn"
            data-testid="pipeline-run-btn"
            onClick={handleRun}
            disabled={isBusy || !fullPipelineCommand || runState.phase === 'blocked'}
          >
            <Play size={13} fill="#11111b" />
            {runState.phase === 'awaiting_approval'
              ? t.pipeline.checkApprovalBtn
              : runState.phase === 'approved_ready'
                ? t.pipeline.runApprovedBtn
                : isJa
                  ? 'ターミナルで即時実行'
                  : 'Run in Terminal'}
          </button>
        </div>
      </div>
    </div>
  );
};
