import { PaneLayout, PtySessionInfo, TerminalPaneInfo, TerminalTab } from '../types';

export const getRequiredPaneCount = (layout: PaneLayout): number => {
  if (layout === 'single') return 1;
  if (layout.startsWith('split-2-')) return 2;
  if (layout.startsWith('split-3-')) return 3;
  if (layout.startsWith('split-4-') || layout === 'grid-4') return 4;
  return 1;
};

/**
 * Returns a layout whose required pane count exactly matches `paneCount`.
 * Preserves vertical preference when falling back from a vertical layout.
 */
export const layoutForPaneCount = (
  paneCount: number,
  preferredLayout?: PaneLayout
): PaneLayout => {
  if (paneCount <= 1) return 'single';
  if (paneCount === 2) {
    if (preferredLayout === 'split-2-v' || preferredLayout === 'split-3-v') {
      return 'split-2-v';
    }
    return 'split-2-h';
  }
  if (paneCount === 3) {
    if (preferredLayout === 'split-3-v' || preferredLayout === 'split-2-v') {
      return 'split-3-v';
    }
    if (preferredLayout === 'split-3-h') {
      return 'split-3-h';
    }
    if (preferredLayout === 'split-3-top-main') {
      return 'split-3-top-main';
    }
    return 'split-3-left-main';
  }
  if (
    preferredLayout === 'grid-4' ||
    preferredLayout === 'split-4-h' ||
    preferredLayout === 'split-4-left-main'
  ) {
    return preferredLayout;
  }
  return 'grid-4';
};

export interface PaneOperationError {
  kind: 'create_pty_failed' | 'layout_partial_failure';
  detail: string;
  created?: number;
  requested?: number;
}

export interface TerminalTabOpsDeps {
  getTabs: () => TerminalTab[];
  commitTabs: (updater: (prev: TerminalTab[]) => TerminalTab[]) => TerminalTab[];
  getActiveTabId: () => string;
  setActiveTabId: (tabId: string) => void;
  createPty: (rows: number, cols: number, cwd?: string) => Promise<PtySessionInfo>;
  closePty: (sessionId: string) => Promise<void>;
  generatePaneId: () => string;
  getSplitDimensions: (targetCount: number) => { rows: number; cols: number };
  onCreateNewTab: () => Promise<void> | void;
  onError: (error: PaneOperationError) => void;
}

const formatErrorMessage = (err: unknown): string => {
  if (err instanceof Error) return err.message;
  if (typeof err === 'string') return err;
  return String(err);
};

const safeClosePty = async (
  closePty: (sessionId: string) => Promise<void>,
  sessionId: string
): Promise<void> => {
  if (!sessionId) return;
  try {
    await closePty(sessionId);
  } catch {
    // Ignore close errors for already-exited sessions while guaranteeing attempted cleanup.
  }
};

const closeSessionList = async (
  closePty: (sessionId: string) => Promise<void>,
  sessionIds: string[]
): Promise<void> => {
  const uniqueIds = Array.from(new Set(sessionIds.filter(Boolean)));
  if (uniqueIds.length === 0) return;
  await Promise.all(uniqueIds.map((id) => safeClosePty(closePty, id)));
};

/**
 * Computes retained panes and panes to close when shrinking a tab to `targetCount`,
 * preserving the active pane when possible.
 */
export const computeRetainedPanes = (
  currentPanes: TerminalPaneInfo[],
  activePaneId: string,
  targetCount: number
): { retainedPanes: TerminalPaneInfo[]; panesToClose: TerminalPaneInfo[] } => {
  if (targetCount >= currentPanes.length) {
    return { retainedPanes: currentPanes, panesToClose: [] };
  }
  if (targetCount <= 0) {
    return { retainedPanes: [], panesToClose: currentPanes };
  }
  const activeIdx = currentPanes.findIndex((p) => p.id === activePaneId);
  const activePane = activeIdx >= 0 ? currentPanes[activeIdx] : undefined;
  let retainedPanes: TerminalPaneInfo[];
  if (activeIdx >= 0 && activeIdx < targetCount) {
    retainedPanes = currentPanes.slice(0, targetCount);
  } else if (activeIdx >= targetCount && activePane) {
    retainedPanes = [...currentPanes.slice(0, targetCount - 1), activePane];
  } else {
    retainedPanes = currentPanes.slice(0, targetCount);
  }
  const retainedIds = new Set(retainedPanes.map((p) => p.id));
  const panesToClose = currentPanes.filter((p) => !retainedIds.has(p.id));
  return { retainedPanes, panesToClose };
};

/**
 * Per-tab serialized coordinator for layout changes, pane close, and tab close.
 *
 * Guarantees:
 * - Operations on the same tab run serially in FIFO order (A-1).
 * - Superseded layout-increase ops close all PTYs they already created and discard
 *   their update so the last requested layout always wins (A-1, A-3).
 * - All state writes derive from `prev` inside `commitTabs` (A-2).
 * - Every removed, discarded, or duplicate PTY session calls `closePty` (A-3).
 * - `createPty` failures report to `onError` and never advance layout past the
 *   number of panes actually created (A-4).
 */
export class TerminalTabOpsCoordinator {
  private readonly deps: TerminalTabOpsDeps;
  private readonly queues = new Map<string, Promise<void>>();
  private readonly layoutGens = new Map<string, number>();
  private readonly closedTabs = new Set<string>();
  private epoch = 0;

  constructor(deps: TerminalTabOpsDeps) {
    this.deps = deps;
  }

  public getEpoch(): number {
    return this.epoch;
  }

  /**
   * Invalidates all pending/in-flight per-tab operations (e.g., workspace refresh).
   */
  public reset(): void {
    this.epoch += 1;
    this.layoutGens.clear();
    this.closedTabs.clear();
    this.queues.clear();
  }

  public isTabClosed(tabId: string): boolean {
    return this.closedTabs.has(tabId);
  }

  private enqueue(tabId: string, task: () => Promise<void>): Promise<void> {
    const prev = this.queues.get(tabId) ?? Promise.resolve();
    const run = prev.catch(() => {}).then(task);
    let tracked: Promise<void>;
    tracked = run.finally(() => {
      if (this.queues.get(tabId) === tracked) {
        this.queues.delete(tabId);
      }
    });
    this.queues.set(tabId, tracked);
    return tracked;
  }

  private isSuperseded(tabId: string, myEpoch: number, myGen: number): boolean {
    if (this.epoch !== myEpoch) return true;
    if (this.closedTabs.has(tabId)) return true;
    return (this.layoutGens.get(tabId) ?? 0) !== myGen;
  }

  public applyLayout(tabId: string, newLayout: PaneLayout): Promise<void> {
    if (this.closedTabs.has(tabId)) {
      return Promise.resolve();
    }
    const myEpoch = this.epoch;
    const myGen = (this.layoutGens.get(tabId) ?? 0) + 1;
    this.layoutGens.set(tabId, myGen);

    return this.enqueue(tabId, async () => {
      if (this.isSuperseded(tabId, myEpoch, myGen)) {
        return;
      }

      const tab = this.deps.getTabs().find((t) => t.id === tabId);
      if (!tab) return;

      const currentPanes = tab.panes || [];
      const currentCount = currentPanes.length;
      const targetCount = getRequiredPaneCount(newLayout);

      if (currentCount === targetCount) {
        this.deps.commitTabs((prev) =>
          prev.map((t) =>
            t.id === tabId ? { ...t, layout: newLayout, isZoomed: false } : t
          )
        );
        return;
      }

      if (currentCount < targetCount) {
        const needed = targetCount - currentCount;
        const activePane =
          currentPanes.find((p) => p.id === tab.activePaneId) || currentPanes[0];
        const spawnCwd = activePane?.cwd || tab.cwd;
        const { rows, cols } = this.deps.getSplitDimensions(targetCount);

        const newPanes: TerminalPaneInfo[] = [];
        let firstError: string | null = null;

        for (let i = 0; i < needed; i++) {
          if (this.isSuperseded(tabId, myEpoch, myGen)) {
            await closeSessionList(
              this.deps.closePty,
              newPanes.map((p) => p.sessionId)
            );
            return;
          }

          let pty: PtySessionInfo;
          try {
            pty = await this.deps.createPty(rows, cols, spawnCwd);
          } catch (err) {
            firstError = formatErrorMessage(err);
            break;
          }

          const newPane: TerminalPaneInfo = {
            id: this.deps.generatePaneId(),
            sessionId: pty.id,
            cwd: pty.cwd,
            title: 'bash',
            shellIntegration: pty.shell_integration,
            gitStatus: {
              is_repo: false,
              modified_count: 0,
              untracked_count: 0,
            },
          };
          newPanes.push(newPane);

          if (this.isSuperseded(tabId, myEpoch, myGen)) {
            await closeSessionList(
              this.deps.closePty,
              newPanes.map((p) => p.sessionId)
            );
            return;
          }
        }

        if (this.isSuperseded(tabId, myEpoch, myGen)) {
          await closeSessionList(
            this.deps.closePty,
            newPanes.map((p) => p.sessionId)
          );
          return;
        }

        if (newPanes.length === 0) {
          if (firstError !== null) {
            this.deps.onError({
              kind: 'create_pty_failed',
              detail: firstError,
            });
          }
          return;
        }

        const rejectedSessionIds = new Set<string>();
        let tabStillExists = false;

        this.deps.commitTabs((prev) =>
          prev.map((t) => {
            if (t.id !== tabId) return t;
            tabStillExists = true;
            const existingIds = new Set(t.panes.map((p) => p.id));
            const existingSessionIds = new Set(t.panes.map((p) => p.sessionId));
            const accepted: TerminalPaneInfo[] = [];
            for (const candidate of newPanes) {
              if (existingIds.has(candidate.id) || existingSessionIds.has(candidate.sessionId)) {
                continue;
              }
              existingIds.add(candidate.id);
              existingSessionIds.add(candidate.sessionId);
              accepted.push(candidate);
            }
            const mergedPanes = [...t.panes, ...accepted];
            const referencedSessionIds = new Set(mergedPanes.map((p) => p.sessionId));
            for (const candidate of newPanes) {
              if (!referencedSessionIds.has(candidate.sessionId)) {
                rejectedSessionIds.add(candidate.sessionId);
              }
            }
            const appliedLayout =
              mergedPanes.length === targetCount
                ? newLayout
                : layoutForPaneCount(mergedPanes.length, newLayout);
            return {
              ...t,
              layout: appliedLayout,
              panes: mergedPanes,
              isZoomed: false,
            };
          })
        );

        if (!tabStillExists) {
          await closeSessionList(
            this.deps.closePty,
            newPanes.map((p) => p.sessionId)
          );
          return;
        }

        if (rejectedSessionIds.size > 0) {
          await closeSessionList(this.deps.closePty, Array.from(rejectedSessionIds));
        }

        if (firstError !== null) {
          this.deps.onError({
            kind: 'layout_partial_failure',
            created: newPanes.length,
            requested: needed,
            detail: firstError,
          });
        }
        return;
      }

      // Shrink path: derive retained panes and panes to close from latest state.
      const sessionIdsToClose = new Set<string>();
      this.deps.commitTabs((prev) =>
        prev.map((t) => {
          if (t.id !== tabId) return t;
          const { retainedPanes, panesToClose } = computeRetainedPanes(
            t.panes,
            t.activePaneId,
            targetCount
          );
          for (const p of panesToClose) {
            sessionIdsToClose.add(p.sessionId);
          }
          const nextActivePane =
            retainedPanes.find((p) => p.id === t.activePaneId) || retainedPanes[0];
          if (!nextActivePane) {
            return {
              ...t,
              layout: 'single',
              panes: [],
              isZoomed: false,
            };
          }
          return {
            ...t,
            layout: newLayout,
            panes: retainedPanes,
            activePaneId: nextActivePane.id,
            sessionId: nextActivePane.sessionId,
            cwd: nextActivePane.cwd,
            title: nextActivePane.title,
            gitStatus: nextActivePane.gitStatus,
            lastCommand: nextActivePane.lastCommand,
            lastExitCode: nextActivePane.lastExitCode,
            lastOutput: nextActivePane.lastOutput,
            isZoomed: false,
          };
        })
      );

      await closeSessionList(this.deps.closePty, Array.from(sessionIdsToClose));
    });
  }

  private async closeTabUnlocked(tabId: string, myEpoch: number): Promise<void> {
    if (this.epoch !== myEpoch) return;

    const sessionIdsToClose = new Set<string>();
    let found = false;
    const nextTabs = this.deps.commitTabs((prev) => {
      const tabToClose = prev.find((t) => t.id === tabId);
      if (!tabToClose) return prev;
      found = true;
      if (tabToClose.panes && tabToClose.panes.length > 0) {
        for (const p of tabToClose.panes) {
          sessionIdsToClose.add(p.sessionId);
        }
      } else if (tabToClose.sessionId) {
        sessionIdsToClose.add(tabToClose.sessionId);
      }
      return prev.filter((t) => t.id !== tabId);
    });

    if (!found) return;

    if (this.deps.getActiveTabId() === tabId) {
      if (nextTabs.length > 0) {
        this.deps.setActiveTabId(nextTabs[nextTabs.length - 1].id);
      } else {
        void this.deps.onCreateNewTab();
      }
    }

    await closeSessionList(this.deps.closePty, Array.from(sessionIdsToClose));
  }

  public closeTab(tabId: string): Promise<void> {
    const myEpoch = this.epoch;
    this.closedTabs.add(tabId);
    // Invalidate any in-flight layout change on this tab immediately.
    this.layoutGens.set(tabId, (this.layoutGens.get(tabId) ?? 0) + 1);

    return this.enqueue(tabId, async () => {
      await this.closeTabUnlocked(tabId, myEpoch);
    });
  }

  public closePane(tabId: string, paneId: string): Promise<void> {
    if (this.closedTabs.has(tabId)) {
      return Promise.resolve();
    }
    const myEpoch = this.epoch;
    // Invalidate any pending/in-flight layout change on this tab so closing a pane
    // cannot be overwritten by an earlier expansion.
    this.layoutGens.set(tabId, (this.layoutGens.get(tabId) ?? 0) + 1);

    return this.enqueue(tabId, async () => {
      if (this.epoch !== myEpoch) return;
      const latestTab = this.deps.getTabs().find((t) => t.id === tabId);
      if (!latestTab) return;

      if (latestTab.panes.length <= 1) {
        this.closedTabs.add(tabId);
        await this.closeTabUnlocked(tabId, myEpoch);
        return;
      }

      const sessionIdsToClose = new Set<string>();
      this.deps.commitTabs((prev) =>
        prev.map((t) => {
          if (t.id !== tabId) return t;
          const paneToClose = t.panes.find((p) => p.id === paneId);
          if (!paneToClose) return t;
          sessionIdsToClose.add(paneToClose.sessionId);

          const remainingPanes = t.panes.filter((p) => p.id !== paneId);
          if (remainingPanes.length === 0) return t;
          const newActiveId =
            t.activePaneId === paneId ? remainingPanes[0].id : t.activePaneId;
          const newActivePane =
            remainingPanes.find((p) => p.id === newActiveId) || remainingPanes[0];
          const nextLayout = layoutForPaneCount(remainingPanes.length, t.layout);

          return {
            ...t,
            layout: nextLayout,
            panes: remainingPanes,
            activePaneId: newActivePane.id,
            isZoomed: false,
            sessionId: newActivePane.sessionId,
            cwd: newActivePane.cwd,
            title: newActivePane.title,
            gitStatus: newActivePane.gitStatus,
            lastCommand: newActivePane.lastCommand,
            lastExitCode: newActivePane.lastExitCode,
            lastOutput: newActivePane.lastOutput,
          };
        })
      );

      await closeSessionList(this.deps.closePty, Array.from(sessionIdsToClose));
    });
  }
}
