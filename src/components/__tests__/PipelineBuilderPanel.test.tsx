import { describe, it, expect, vi, beforeEach } from 'vitest';
import { renderToStaticMarkup } from 'react-dom/server';
import { I18nProvider } from '../../i18n';
import {
  COMMON_PRESETS,
  DEFAULT_PIPELINE_STAGES,
  PipelineBuilderPanel,
  addPipelineStage,
  applyPipelinePreset,
  composePipelineCommand,
  executePipelineCommand,
  movePipelineStage,
  parseInitialPipelineStages,
  removePipelineStage,
  updatePipelineStage,
} from '../PipelineBuilderPanel';
import { PipelineBuilderModal } from '../PipelineBuilderModal';

describe('Phase 8 Step 8.5: PipelineBuilderPanel & PipelineBuilderModal', () => {
  beforeEach(() => {
    vi.restoreAllMocks();
  });

  it('supports adding, editing, removing (min 1 guard), and reordering stages', () => {
    // Add default & snippet
    const added = addPipelineStage(DEFAULT_PIPELINE_STAGES);
    expect(added).toHaveLength(4);
    expect(added[3].command).toBe('grep "pattern"');

    const addedCustom = addPipelineStage(DEFAULT_PIPELINE_STAGES, 'sort -u');
    expect(addedCustom[3].command).toBe('sort -u');

    // Update
    const updated = updatePipelineStage(addedCustom, '2', 'grep -E "warn|error"');
    expect(updated[1].command).toBe('grep -E "warn|error"');

    // Reorder (up/down + boundary no-ops)
    expect(movePipelineStage(updated, 0, 'up')).toBe(updated);
    expect(movePipelineStage(updated, updated.length - 1, 'down')).toBe(updated);
    const movedDown = movePipelineStage(updated, 0, 'down');
    expect(movedDown[0].id).toBe('2');
    expect(movedDown[1].id).toBe('1');
    const movedUp = movePipelineStage(movedDown, 1, 'up');
    expect(movedUp[0].id).toBe('1');

    // Remove & min-1 guard
    const removed = removePipelineStage(updated, '3');
    expect(removed).toHaveLength(3);
    expect(removed.some((s) => s.id === '3')).toBe(false);

    const single = [{ id: 'only', command: 'ls -la' }];
    expect(removePipelineStage(single, 'only')).toBe(single);
  });

  it('applies presets and composes pipeline command joined with " | "', () => {
    const preset = COMMON_PRESETS[1]; // 大容量ディスク消費調査
    const applied = applyPipelinePreset(preset);
    expect(applied).toHaveLength(preset.stages.length);
    expect(applied[0].command).toBe('du -h --max-depth=1 .');
    expect(applied[0].explanation).toBe(preset.stages[0].explanation);
    expect(composePipelineCommand(applied)).toBe(
      'du -h --max-depth=1 . | sort -hr | head -n 10'
    );

    // Trims and drops empty stages when composing
    expect(
      composePipelineCommand([
        { id: '1', command: '  ls -la  ' },
        { id: '2', command: '   ' },
        { id: '3', command: 'grep foo' },
      ])
    ).toBe('ls -la | grep foo');
  });

  it('splits initialCommand on "|" and returns null when empty or single command', () => {
    expect(parseInitialPipelineStages(undefined)).toBeNull();
    expect(parseInitialPipelineStages('ls -la')).toBeNull();
    const parsed = parseInitialPipelineStages('cat app.log | grep error | head -n 5');
    expect(parsed).not.toBeNull();
    expect(parsed!.map((s) => s.command)).toEqual([
      'cat app.log',
      'grep error',
      'head -n 5',
    ]);
  });

  it('renders panel without modal chrome, initializes from initialCommand, and exposes Copy/Run', () => {
    const html = renderToStaticMarkup(
      <I18nProvider language="en-US">
        <PipelineBuilderPanel
          initialCommand="ps aux | grep node | wc -l"
          onExecute={vi.fn()}
        />
      </I18nProvider>
    );
    expect(html).toContain('data-testid="pipeline-builder-panel"');
    expect(html).toContain('ps aux | grep node | wc -l');
    expect(html).toContain('Presets:');
    expect(html).toContain('Add Pipe (|)');
    expect(html).toContain('Copy Command');
    expect(html).toContain('Run in Terminal');
    expect(html).not.toContain('pipeline-modal-backdrop');
    expect(html).not.toContain('aria-label="Close"');
  });

  it('renders PipelineBuilderModal as a thin wrapper around the same PipelineBuilderPanel', () => {
    const closedHtml = renderToStaticMarkup(
      <I18nProvider language="en-US">
        <PipelineBuilderModal isOpen={false} onClose={vi.fn()} onExecute={vi.fn()} />
      </I18nProvider>
    );
    expect(closedHtml).toBe('');

    const openHtml = renderToStaticMarkup(
      <I18nProvider language="ja">
        <PipelineBuilderModal
          isOpen={true}
          onClose={vi.fn()}
          onExecute={vi.fn()}
          initialCommand="git log --oneline | head -n 5"
        />
      </I18nProvider>
    );
    expect(openHtml).toContain('pipeline-modal-backdrop');
    expect(openHtml).toContain('ビジュアル パイプライン ビルダー');
    expect(openHtml).toContain('aria-label="Close"');
    expect(openHtml).toContain('data-testid="pipeline-builder-panel"');
    expect(openHtml).toContain('git log --oneline | head -n 5');
    expect(openHtml).toContain('ターミナルで即時実行');
  });

  it('passes " | "-joined pipeline command to onExecute and ignores empty pipelines', () => {
    const onExecute = vi.fn();
    const sent = executePipelineCommand(
      [
        { id: '1', command: '  cat app.log ' },
        { id: '2', command: '   ' },
        { id: '3', command: 'sort -u' },
      ],
      onExecute
    );
    expect(sent).toBe('cat app.log | sort -u');
    expect(onExecute).toHaveBeenCalledTimes(1);
    expect(onExecute).toHaveBeenCalledWith('cat app.log | sort -u');

    const emptySent = executePipelineCommand([{ id: '1', command: '   ' }], onExecute);
    expect(emptySent).toBeNull();
    expect(onExecute).toHaveBeenCalledTimes(1);
  });

  it('supports controlled stages for tab persistence and provides aria-labels on icon-only controls', () => {
    const preserved = [
      { id: 'p1', command: 'ls -la' },
      { id: 'p2', command: 'grep Cargo' },
    ];
    const html = renderToStaticMarkup(
      <I18nProvider language="en-US">
        <PipelineBuilderPanel
          stages={preserved}
          onStagesChange={vi.fn()}
          onExecute={vi.fn()}
        />
      </I18nProvider>
    );
    expect(html).toContain('ls -la | grep Cargo');
    expect(html).toContain('aria-label="Stage 1 command"');
    expect(html).toContain('aria-label="Stage 2 command"');
    expect(html).toContain('aria-label="Move stage up"');
    expect(html).toContain('aria-label="Move stage down"');
    expect(html).toContain('aria-label="Remove stage"');

    // Modal wrapper keeps uncontrolled behavior with initialCommand
    const modalHtml = renderToStaticMarkup(
      <I18nProvider language="en-US">
        <PipelineBuilderModal
          isOpen={true}
          onClose={vi.fn()}
          onExecute={vi.fn()}
          initialCommand="echo hi | cat"
        />
      </I18nProvider>
    );
    expect(modalHtml).toContain('echo hi | cat');
    expect(modalHtml).not.toContain('ls -la | grep Cargo');
  });
});
