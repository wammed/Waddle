import { describe, it, expect, vi } from 'vitest';
import {
  getRequiredPaneCount,
  layoutForPaneCount,
  PaneOperationError,
  TerminalTabOpsCoordinator,
} from '../terminalTabOps';
import { handleGlobalShortcutKeyDown, type UseGlobalShortcutsOptions } from '../useGlobalShortcuts';
import type { PaneLayout, PtySessionInfo, TerminalPaneInfo, TerminalTab } from '../../types';

interface Deferred<T> {
  promise: Promise<T>;
  resolve: (value: T) => void;
  reject: (reason?: unknown) => void;
}

function createDeferred<T>(): Deferred<T> {
  let resolve!: (value: T) => void;
  let reject!: (reason?: unknown) => void;
  const promise = new Promise<T>((res, rej) => {
    resolve = res;
    reject = rej;
  });
  return { promise, resolve, reject };
}

function makePty(id: string, cwd = '/home/user'): PtySessionInfo {
  return {
    id,
    pid: 1000,
    shell: '/bin/bash',
    cwd,
    shell_integration: {
      mode: 'auto',
      shell_kind: 'bash',
      state: 'active',
      reason: null,
    },
  };
}

function makePane(id: string, sessionId: string, title = 'bash'): TerminalPaneInfo {
  return {
    id,
    sessionId,
    cwd: '/home/user',
    title,
    gitStatus: { is_repo: false, modified_count: 0, untracked_count: 0 },
  };
}

function makeTab(id: string, panes: TerminalPaneInfo[], layout: PaneLayout = 'single'): TerminalTab {
  const first = panes[0];
  return {
    id,
    title: first?.title ?? 'bash',
    layout,
    panes,
    activePaneId: first?.id ?? '',
    isZoomed: false,
    sessionId: first?.sessionId ?? '',
    cwd: first?.cwd ?? '/home/user',
    gitStatus: { is_repo: false, modified_count: 0, untracked_count: 0 },
  };
}

function setupHarness(initialTabs: TerminalTab[]) {
  let tabs = initialTabs;
  let activeTabId = initialTabs[0]?.id ?? '';
  let paneSeq = 100;
  let sessionSeq = 100;
  const liveSessions = new Set<string>();
  for (const t of initialTabs) {
    for (const p of t.panes) {
      liveSessions.add(p.sessionId);
    }
  }
  const closedSessions: string[] = [];
  const errors: PaneOperationError[] = [];
  const onCreateNewTab = vi.fn();
  let createPtyImpl: (rows: number, cols: number, cwd?: string) => Promise<PtySessionInfo> =
    async (_rows, _cols, cwd) => {
      const id = `sess-${++sessionSeq}`;
      liveSessions.add(id);
      return makePty(id, cwd ?? '/home/user');
    };
  let closePtyImpl: (sessionId: string) => Promise<void> = async (sessionId) => {
    closedSessions.push(sessionId);
    liveSessions.delete(sessionId);
  };

  const coordinator = new TerminalTabOpsCoordinator({
    getTabs: () => tabs,
    commitTabs: (updater) => {
      tabs = updater(tabs);
      return tabs;
    },
    getActiveTabId: () => activeTabId,
    setActiveTabId: (id) => {
      activeTabId = id;
    },
    createPty: (r, c, cwd) => createPtyImpl(r, c, cwd),
    closePty: (id) => closePtyImpl(id),
    generatePaneId: () => `pane-${++paneSeq}`,
    getSplitDimensions: () => ({ rows: 24, cols: 80 }),
    onCreateNewTab,
    onError: (err) => errors.push(err),
  });

  const getReferencedSessions = () => {
    const refs = new Set<string>();
    for (const t of tabs) {
      for (const p of t.panes) {
        refs.add(p.sessionId);
      }
    }
    return refs;
  };

  return {
    coordinator,
    getTabs: () => tabs,
    getActiveTabId: () => activeTabId,
    setTabsRaw: (next: TerminalTab[]) => {
      tabs = next;
    },
    setCreatePty: (fn: typeof createPtyImpl) => {
      createPtyImpl = fn;
    },
    setClosePty: (fn: typeof closePtyImpl) => {
      closePtyImpl = fn;
    },
    liveSessions,
    closedSessions,
    errors,
    onCreateNewTab,
    getReferencedSessions,
    assertPtyInvariant: () => {
      expect(Array.from(liveSessions).sort()).toEqual(Array.from(getReferencedSessions()).sort());
    },
  };
}

describe('TerminalTabOpsCoordinator (Part A)', () => {
  it('A-1/A-3: synchronous burst Alt+2 -> Alt+4 -> Alt+1 skips overtaken expansions without spawning PTYs', async () => {
    const h = setupHarness([makeTab('tab-1', [makePane('p1', 's1')], 'single')]);
    let calls = 0;
    h.setCreatePty(async () => {
      calls += 1;
      const id = `extra-${calls}`;
      h.liveSessions.add(id);
      return makePty(id);
    });

    const p2 = h.coordinator.applyLayout('tab-1', 'split-2-h');
    const p4 = h.coordinator.applyLayout('tab-1', 'grid-4');
    const p1 = h.coordinator.applyLayout('tab-1', 'single');

    await Promise.all([p2, p4, p1]);

    expect(calls).toBe(0);
    expect(h.getTabs()[0].layout).toBe('single');
    expect(h.getTabs()[0].panes.map((p) => p.sessionId)).toEqual(['s1']);
    expect(h.closedSessions).toEqual([]);
    h.assertPtyInvariant();
  });

  it('A-1/A-3: in-flight Alt+2 overtaken by Alt+4 -> Alt+1 closes created PTY and applies single', async () => {
    const h = setupHarness([makeTab('tab-1', [makePane('p1', 's1')], 'single')]);
    const entered = createDeferred<void>();
    const gate = createDeferred<PtySessionInfo>();
    let calls = 0;
    h.setCreatePty(async () => {
      calls += 1;
      if (calls === 1) {
        entered.resolve();
        return gate.promise;
      }
      const id = `extra-${calls}`;
      h.liveSessions.add(id);
      return makePty(id);
    });

    const p2 = h.coordinator.applyLayout('tab-1', 'split-2-h');
    await entered.promise;
    const p4 = h.coordinator.applyLayout('tab-1', 'grid-4');
    const p1 = h.coordinator.applyLayout('tab-1', 'single');

    // Resolve the first in-flight PTY created by overtaken Alt+2
    h.liveSessions.add('s-overtaken');
    gate.resolve(makePty('s-overtaken'));

    await Promise.all([p2, p4, p1]);

    expect(calls).toBe(1);
    expect(h.getTabs()[0].layout).toBe('single');
    expect(h.getTabs()[0].panes.map((p) => p.sessionId)).toEqual(['s1']);
    expect(h.closedSessions).toEqual(['s-overtaken']);
    h.assertPtyInvariant();
  });

  it('A-1/A-3: Alt+4 overtaken by Alt+2 closes created PTY and applies split-2-h', async () => {
    const h = setupHarness([makeTab('tab-1', [makePane('p1', 's1')], 'single')]);
    const entered = createDeferred<void>();
    const first = createDeferred<PtySessionInfo>();
    let calls = 0;
    h.setCreatePty(async () => {
      calls += 1;
      if (calls === 1) {
        entered.resolve();
        return first.promise;
      }
      const id = `sess-new-${calls}`;
      h.liveSessions.add(id);
      return makePty(id);
    });

    const p4 = h.coordinator.applyLayout('tab-1', 'grid-4');
    await entered.promise;
    const p2 = h.coordinator.applyLayout('tab-1', 'split-2-h');

    h.liveSessions.add('sess-stale');
    first.resolve(makePty('sess-stale'));

    await Promise.all([p4, p2]);

    expect(calls).toBe(2);
    expect(h.getTabs()[0].layout).toBe('split-2-h');
    expect(h.getTabs()[0].panes).toHaveLength(2);
    expect(h.closedSessions).toEqual(['sess-stale']);
    h.assertPtyInvariant();
  });

  it('A-2: preserves concurrent pane updates (title/cwd) across async layout expansion', async () => {
    const h = setupHarness([makeTab('tab-1', [makePane('p1', 's1', 'bash')], 'single')]);
    const gate = createDeferred<PtySessionInfo>();
    h.setCreatePty(() => gate.promise);

    const layoutPromise = h.coordinator.applyLayout('tab-1', 'split-2-h');
    // Simulate concurrent updatePane while createPty is in flight
    h.setTabsRaw(
      h.getTabs().map((t) => ({
        ...t,
        title: 'updated-title',
        panes: t.panes.map((p) => (p.id === 'p1' ? { ...p, title: 'updated-title' } : p)),
      }))
    );

    h.liveSessions.add('s2');
    gate.resolve(makePty('s2'));
    await layoutPromise;

    const tab = h.getTabs()[0];
    expect(tab.layout).toBe('split-2-h');
    expect(tab.panes).toHaveLength(2);
    expect(tab.panes[0].title).toBe('updated-title');
    h.assertPtyInvariant();
  });

  it('A-2/A-3: closePane cancels earlier in-flight expansion and never resurrects closed pane', async () => {
    const h = setupHarness([
      makeTab('tab-1', [makePane('p1', 's1'), makePane('p2', 's2')], 'split-2-h'),
    ]);
    const entered = createDeferred<void>();
    const gate = createDeferred<PtySessionInfo>();
    h.setCreatePty(() => {
      entered.resolve();
      return gate.promise;
    });

    const expand = h.coordinator.applyLayout('tab-1', 'grid-4');
    await entered.promise;
    const close = h.coordinator.closePane('tab-1', 'p2');

    h.liveSessions.add('s3-aborted');
    gate.resolve(makePty('s3-aborted'));
    await Promise.all([expand, close]);

    const tab = h.getTabs()[0];
    expect(tab.layout).toBe('single');
    expect(tab.panes.map((p) => p.sessionId)).toEqual(['s1']);
    expect(h.closedSessions.sort()).toEqual(['s2', 's3-aborted'].sort());
    h.assertPtyInvariant();
  });

  it('A-3: closeTab while layout expansion is in flight closes both existing and newly created PTYs', async () => {
    const h = setupHarness([makeTab('tab-1', [makePane('p1', 's1')], 'single')]);
    const entered = createDeferred<void>();
    const gate = createDeferred<PtySessionInfo>();
    h.setCreatePty(() => {
      entered.resolve();
      return gate.promise;
    });

    const expand = h.coordinator.applyLayout('tab-1', 'split-2-h');
    await entered.promise;
    const closing = h.coordinator.closeTab('tab-1');

    h.liveSessions.add('s-created-during-close');
    gate.resolve(makePty('s-created-during-close'));
    await Promise.all([expand, closing]);

    expect(h.getTabs()).toHaveLength(0);
    expect(h.onCreateNewTab).toHaveBeenCalledTimes(1);
    expect(h.closedSessions.sort()).toEqual(['s-created-during-close', 's1'].sort());
    h.assertPtyInvariant();
  });

  it('A-3: closePane on the last pane closes the tab without deadlocking', async () => {
    const h = setupHarness([makeTab('tab-1', [makePane('p1', 's1')], 'single')]);
    await h.coordinator.closePane('tab-1', 'p1');

    expect(h.getTabs()).toHaveLength(0);
    expect(h.closedSessions).toEqual(['s1']);
    expect(h.onCreateNewTab).toHaveBeenCalledTimes(1);
    h.assertPtyInvariant();
  });

  it('A-3: shrink layout closes all removed panes and preserves the active pane', async () => {
    const initial = makeTab(
      'tab-1',
      [makePane('p1', 's1'), makePane('p2', 's2'), makePane('p3', 's3'), makePane('p4', 's4')],
      'grid-4'
    );
    initial.activePaneId = 'p4';
    const h = setupHarness([initial]);

    await h.coordinator.applyLayout('tab-1', 'split-2-h');

    const tab = h.getTabs()[0];
    expect(tab.layout).toBe('split-2-h');
    expect(tab.panes.map((p) => p.sessionId)).toEqual(['s1', 's4']);
    expect(tab.activePaneId).toBe('p4');
    expect(h.closedSessions.sort()).toEqual(['s2', 's3'].sort());
    h.assertPtyInvariant();
  });

  it('A-3: reset invalidates in-flight expansion and reclaims its PTY', async () => {
    const h = setupHarness([makeTab('tab-1', [makePane('p1', 's1')], 'single')]);
    const entered = createDeferred<void>();
    const gate = createDeferred<PtySessionInfo>();
    h.setCreatePty(() => {
      entered.resolve();
      return gate.promise;
    });

    const expand = h.coordinator.applyLayout('tab-1', 'split-2-h');
    await entered.promise;
    h.coordinator.reset();

    h.liveSessions.add('s-reset');
    gate.resolve(makePty('s-reset'));
    await expand;

    expect(h.getTabs()[0].panes.map((p) => p.sessionId)).toEqual(['s1']);
    expect(h.closedSessions).toEqual(['s-reset']);
    h.assertPtyInvariant();
  });

  it('A-3: rejects duplicate sessionId matching an existing pane without killing it', async () => {
    const h = setupHarness([makeTab('tab-1', [makePane('p1', 's1')], 'single')]);
    h.setCreatePty(async () => makePty('s1'));

    await h.coordinator.applyLayout('tab-1', 'split-2-h');

    expect(h.getTabs()[0].panes.map((p) => p.sessionId)).toEqual(['s1']);
    expect(h.getTabs()[0].layout).toBe('single');
    expect(h.closedSessions).toEqual([]);
    h.assertPtyInvariant();
  });

  it('A-4: notifies on total createPty failure and keeps current layout', async () => {
    const h = setupHarness([makeTab('tab-1', [makePane('p1', 's1')], 'single')]);
    h.setCreatePty(async () => {
      throw new Error('openpty failed');
    });

    await h.coordinator.applyLayout('tab-1', 'split-2-h');

    expect(h.getTabs()[0].layout).toBe('single');
    expect(h.getTabs()[0].panes).toHaveLength(1);
    expect(h.errors).toEqual([{ kind: 'create_pty_failed', detail: 'openpty failed' }]);
    h.assertPtyInvariant();
  });

  it('A-4: partial createPty failure falls back layout to actual pane count and notifies', async () => {
    const h = setupHarness([makeTab('tab-1', [makePane('p1', 's1')], 'single')]);
    let count = 0;
    h.setCreatePty(async () => {
      count += 1;
      if (count <= 2) {
        const id = `s-new-${count}`;
        h.liveSessions.add(id);
        return makePty(id);
      }
      throw new Error('no more ptys');
    });

    await h.coordinator.applyLayout('tab-1', 'grid-4');

    const tab = h.getTabs()[0];
    expect(tab.panes).toHaveLength(3);
    expect(getRequiredPaneCount(tab.layout)).toBe(tab.panes.length);
    expect(tab.layout).toBe(layoutForPaneCount(3, 'grid-4'));
    expect(h.errors).toEqual([
      {
        kind: 'layout_partial_failure',
        created: 2,
        requested: 3,
        detail: 'no more ptys',
      },
    ]);
    h.assertPtyInvariant();
  });

  it('A-6: Alt+1..4 shortcuts trigger regardless of focused element (including blank pane)', () => {
    const handleApplyLayout = vi.fn();
    const opts: UseGlobalShortcutsOptions = {
      activeTabId: 'tab-1',
      handleClosePane: vi.fn(),
      handleApplyLayout,
      handleDirectionalFocus: vi.fn(),
      handleSwapPanes: vi.fn(),
      createNewTab: vi.fn(),
      closeTab: vi.fn(),
      setIsEditorOpen: vi.fn(),
      setIsFileTreeOpen: vi.fn(),
      setIsSettingsOpen: vi.fn(),
    };

    const blankPaneTarget = { closest: () => null };
    const cases: Array<[string, string, PaneLayout]> = [
      ['1', 'Digit1', 'single'],
      ['2', 'Digit2', 'split-2-h'],
      ['3', 'Digit3', 'split-3-left-main'],
      ['4', 'Digit4', 'grid-4'],
    ];

    for (const [key, code, expected] of cases) {
      const ev = {
        key,
        code,
        altKey: true,
        ctrlKey: false,
        metaKey: false,
        shiftKey: false,
        target: blankPaneTarget,
        preventDefault: vi.fn(),
        stopPropagation: vi.fn(),
      } as unknown as KeyboardEvent;
      handleGlobalShortcutKeyDown(ev, opts);
      expect(handleApplyLayout).toHaveBeenLastCalledWith(expected);
      expect(ev.preventDefault).toHaveBeenCalledTimes(1);
    }
  });
});
