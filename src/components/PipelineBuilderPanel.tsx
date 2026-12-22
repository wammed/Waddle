import React, { useState, useEffect } from 'react';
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
import type { CommandRequest } from '../types';

export interface PipelineStage {
  id: string;
  command: string;
  explanation?: string;
}

export interface PipelinePreset {
  name: string;
  stages: Array<{ command: string; explanation?: string }>;
}

export interface PipelineBuilderPanelProps {
  onExecute: (pipelineCommand: string) => void;
  initialCommand?: string;
  stages?: PipelineStage[];
  onStagesChange?: (stages: PipelineStage[]) => void;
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

export function executePipelineCommand(
  stages: PipelineStage[],
  onExecute: (pipelineCommand: string) => void
): string | null {
  const composed = composePipelineCommand(stages);
  if (!composed) return null;
  onExecute(composed);
  return composed;
}

/**
 * Step 9.3 preparation for Step 9.4 Pipeline integration: builds a `CommandRequest`
 * matching the Rust contract without switching `executePipelineCommand` execution.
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
  onExecute,
  initialCommand,
  stages: controlledStages,
  onStagesChange,
}) => {
  const { language } = useI18n();
  const isJa = language === 'ja';
  const [internalStages, setInternalStages] = useState<PipelineStage[]>(
    () => parseInitialPipelineStages(initialCommand) ?? DEFAULT_PIPELINE_STAGES
  );
  const stages = controlledStages ?? internalStages;
  const updateStages = (
    updater: PipelineStage[] | ((prev: PipelineStage[]) => PipelineStage[])
  ) => {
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
    }
  }, [initialCommand, controlledStages]);

  const fullPipelineCommand = composePipelineCommand(stages);

  const handleCopy = () => {
    navigator.clipboard.writeText(fullPipelineCommand);
    setCopied(true);
    setTimeout(() => setCopied(false), 1500);
  };

  const handleRun = () => {
    executePipelineCommand(stages, onExecute);
  };

  return (
    <div className="pipeline-panel" data-testid="pipeline-builder-panel">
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
          >
            <Play size={13} fill="#11111b" />
            {isJa ? 'ターミナルで即時実行' : 'Run in Terminal'}
          </button>
        </div>
      </div>
    </div>
  );
};
