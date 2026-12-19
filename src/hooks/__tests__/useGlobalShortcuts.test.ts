import { readFileSync } from 'node:fs';
import { resolve } from 'node:path';
import { describe, it, expect, vi } from 'vitest';
import {
  computeDockShortcutToggle,
  focusActiveTerminalPane,
  handleGlobalShortcutKeyDown,
  type UseGlobalShortcutsOptions,
} from '../useGlobalShortcuts';

function makeOptions(
  overrides: Partial<UseGlobalShortcutsOptions> = {}
): UseGlobalShortcutsOptions {
  return {
    activeTabId: 'tab-1',
    handleClosePane: vi.fn(),
    handleApplyLayout: vi.fn(),
    handleDirectionalFocus: vi.fn(),
    handleSwapPanes: vi.fn(),
    createNewTab: vi.fn(),
    closeTab: vi.fn(),
    onOpenCommandTab: vi.fn(),
    onOpenPipelineTab: vi.fn(),
    onOpenHistoryTab: vi.fn(),
    setIsEditorOpen: vi.fn(),
    setIsFileTreeOpen: vi.fn(),
    setIsSettingsOpen: vi.fn(),
    ...overrides,
  };
}

function makeKeyEvent(
  init: Partial<{
    key: string;
    code: string;
    ctrlKey: boolean;
    metaKey: boolean;
    shiftKey: boolean;
    altKey: boolean;
    insideEditor: boolean;
  }>
) {
  const preventDefault = vi.fn();
  const stopPropagation = vi.fn();
  const target = {
    closest: (selector: string) =>
      init.insideEditor && selector === '.editor-container' ? {} : null,
  };
  const event = {
    key: init.key ?? '',
    code: init.code ?? '',
    ctrlKey: Boolean(init.ctrlKey),
    metaKey: Boolean(init.metaKey),
    shiftKey: Boolean(init.shiftKey),
    altKey: Boolean(init.altKey),
    target,
    preventDefault,
    stopPropagation,
  } as unknown as KeyboardEvent;
  return { event, preventDefault, stopPropagation };
}

describe('Phase 8 Step 8.6: Ctrl+K and Ctrl+Shift+P Dock shortcuts', () => {
  it('computes toggle semantics for command, pipeline, and history deep-links', () => {
    // Ctrl+K (command)
    expect(computeDockShortcutToggle(false, 'chat', 'chat', 'command')).toEqual({
      action: 'open',
      tab: 'chat',
      chatMode: 'command',
    });
    expect(computeDockShortcutToggle(true, 'history', 'command', 'command')).toEqual({
      action: 'open',
      tab: 'chat',
      chatMode: 'command',
    });
    expect(computeDockShortcutToggle(true, 'chat', 'chat', 'command')).toEqual({
      action: 'open',
      tab: 'chat',
      chatMode: 'command',
    });
    expect(computeDockShortcutToggle(true, 'chat', 'command', 'command')).toEqual({
      action: 'close',
    });

    // Ctrl+Shift+P (pipeline)
    expect(computeDockShortcutToggle(false, 'chat', 'chat', 'pipeline')).toEqual({
      action: 'open',
      tab: 'pipeline',
    });
    expect(computeDockShortcutToggle(true, 'chat', 'command', 'pipeline')).toEqual({
      action: 'open',
      tab: 'pipeline',
    });
    expect(computeDockShortcutToggle(true, 'pipeline', 'chat', 'pipeline')).toEqual({
      action: 'close',
    });

    // Ctrl+Shift+H (history) preserved verbatim
    expect(computeDockShortcutToggle(false, 'chat', 'chat', 'history')).toEqual({
      action: 'open',
      tab: 'history',
    });
    expect(computeDockShortcutToggle(true, 'history', 'chat', 'history')).toEqual({
      action: 'close',
    });
  });

  it('routes Ctrl+K to onOpenCommandTab and never references modal state', () => {
    const opts = makeOptions();
    const { event, preventDefault, stopPropagation } = makeKeyEvent({
      key: 'k',
      code: 'KeyK',
      ctrlKey: true,
    });
    handleGlobalShortcutKeyDown(event, opts);
    expect(preventDefault).toHaveBeenCalledTimes(1);
    expect(stopPropagation).toHaveBeenCalledTimes(1);
    expect(opts.onOpenCommandTab).toHaveBeenCalledTimes(1);
    expect(opts.onOpenPipelineTab).not.toHaveBeenCalled();
    expect(opts.onOpenHistoryTab).not.toHaveBeenCalled();
    expect('setIsAiCommandOpen' in opts).toBe(false);
    expect('setIsPipelineBuilderOpen' in opts).toBe(false);
  });

  it('passes through Ctrl+Shift+K inside the editor while handling it outside', () => {
    const optsInside = makeOptions();
    const inside = makeKeyEvent({
      key: 'K',
      code: 'KeyK',
      ctrlKey: true,
      shiftKey: true,
      insideEditor: true,
    });
    handleGlobalShortcutKeyDown(inside.event, optsInside);
    expect(inside.preventDefault).not.toHaveBeenCalled();
    expect(inside.stopPropagation).not.toHaveBeenCalled();
    expect(optsInside.onOpenCommandTab).not.toHaveBeenCalled();

    const optsOutside = makeOptions();
    const outside = makeKeyEvent({
      key: 'K',
      code: 'KeyK',
      ctrlKey: true,
      shiftKey: true,
      insideEditor: false,
    });
    handleGlobalShortcutKeyDown(outside.event, optsOutside);
    expect(outside.preventDefault).toHaveBeenCalledTimes(1);
    expect(outside.stopPropagation).toHaveBeenCalledTimes(1);
    expect(optsOutside.onOpenCommandTab).toHaveBeenCalledTimes(1);
  });

  it('routes Ctrl+Shift+P to onOpenPipelineTab and keeps Ctrl+Shift+H on onOpenHistoryTab', () => {
    const opts = makeOptions();
    const p = makeKeyEvent({ key: 'P', code: 'KeyP', ctrlKey: true, shiftKey: true });
    handleGlobalShortcutKeyDown(p.event, opts);
    expect(p.preventDefault).toHaveBeenCalledTimes(1);
    expect(p.stopPropagation).toHaveBeenCalledTimes(1);
    expect(opts.onOpenPipelineTab).toHaveBeenCalledTimes(1);
    expect(opts.onOpenCommandTab).not.toHaveBeenCalled();
    expect(opts.onOpenHistoryTab).not.toHaveBeenCalled();

    const h = makeKeyEvent({ key: 'H', code: 'KeyH', ctrlKey: true, shiftKey: true });
    handleGlobalShortcutKeyDown(h.event, opts);
    expect(opts.onOpenHistoryTab).toHaveBeenCalledTimes(1);
  });

  it('returns focus to the visible active terminal pane when Dock closes unless inside modal/editor', () => {
    const activeTextareaFocus = vi.fn();
    const hiddenTextareaFocus = vi.fn();
    const hiddenWrapper = {
      style: { display: 'none' },
      querySelector: () => ({ focus: hiddenTextareaFocus }),
    };
    const visibleWrapper = {
      style: { display: 'block' },
      querySelector: (selector: string) =>
        selector.includes('.pane-item.active') ? { focus: activeTextareaFocus } : null,
    };
    const doc = {
      activeElement: { closest: () => null },
      querySelectorAll: () => [hiddenWrapper, visibleWrapper],
      querySelector: () => null,
    } as unknown as Document;

    expect(focusActiveTerminalPane(doc)).toBe(true);
    expect(activeTextareaFocus).toHaveBeenCalledTimes(1);
    expect(hiddenTextareaFocus).not.toHaveBeenCalled();

    const insideEditorDoc = {
      activeElement: {
        closest: (selector: string) => (selector.includes('.editor-container') ? {} : null),
      },
      querySelectorAll: () => [visibleWrapper],
      querySelector: () => null,
    } as unknown as Document;
    expect(focusActiveTerminalPane(insideEditorDoc)).toBe(false);
    expect(activeTextareaFocus).toHaveBeenCalledTimes(1);
  });

  it('removes redundant Dock-tab buttons from TitleBar, keeps StatusBar AI entry, and has no retired modals in App.tsx', () => {
    const appSrc = readFileSync(resolve(process.cwd(), 'src/App.tsx'), 'utf8');
    const titleBarSrc = readFileSync(resolve(process.cwd(), 'src/components/TitleBar.tsx'), 'utf8');

    expect(titleBarSrc).not.toContain('btn-ai-command');
    expect(titleBarSrc).not.toContain('btn-pipeline-builder');
    expect(titleBarSrc).not.toContain('btn-copilot-history');
    expect(titleBarSrc).not.toContain('onOpenAiCommand');
    expect(titleBarSrc).not.toContain('onOpenPipelineBuilder');
    expect(titleBarSrc).not.toContain('onOpenHistory');

    expect(appSrc).toContain('onOpenAiCommand={handleOpenCommandTab}');
    expect(appSrc).toContain('onOpenCommandTab: handleOpenCommandTab');
    expect(appSrc).toContain('onOpenPipelineTab: handleOpenPipelineTab');
    expect(appSrc).toContain('onOpenHistoryTab: handleOpenHistoryTab');
    expect(appSrc).toContain('isAiActive={isAiSidebarOpen}');
    expect(appSrc).not.toContain('onOpenPipelineBuilder=');
    expect(appSrc).not.toContain('onOpenHistory=');
    expect(appSrc).not.toContain('AiCommandModal');
    expect(appSrc).not.toContain('PipelineBuilderModal');
    expect(appSrc).not.toContain('isAiCommandOpen');
    expect(appSrc).not.toContain('isPipelineBuilderOpen');
  });
});
