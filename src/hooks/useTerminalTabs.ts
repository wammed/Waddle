import { useState, useEffect, useCallback, useRef } from 'react';
import { PaneLayout, SavedSessionState, TerminalPaneInfo, TerminalTab } from '../types';
import { TauriApi } from '../services/tauriApi';
import {
  getRequiredPaneCount,
  PaneOperationError,
  TerminalTabOpsCoordinator,
} from './terminalTabOps';

export { getRequiredPaneCount };
export type { PaneOperationError };

const SESSION_STORAGE_KEY = 'waddle_session_state';

export const generateTabId = () => {
  if (typeof crypto !== 'undefined' && crypto.randomUUID) {
    return `tab-${crypto.randomUUID()}`;
  }
  return `tab-${Date.now()}-${Math.random().toString(36).slice(2, 7)}`;
};

export const generatePaneId = () => {
  if (typeof crypto !== 'undefined' && crypto.randomUUID) {
    return `pane-${crypto.randomUUID()}`;
  }
  return `pane-${Date.now()}-${Math.random().toString(36).slice(2, 7)}`;
};

const formatErr = (err: unknown): string => {
  if (err instanceof Error) return err.message;
  if (typeof err === 'string') return err;
  return String(err);
};

interface UseTerminalTabsOptions {
  isFileTreeOpen: boolean;
}

export function useTerminalTabs({ isFileTreeOpen }: UseTerminalTabsOptions) {
  const [tabs, setTabsState] = useState<TerminalTab[]>([]);
  const [activeTabId, setActiveTabIdState] = useState<string>('');
  const [paneError, setPaneError] = useState<PaneOperationError | null>(null);
  const tabsRef = useRef<TerminalTab[]>([]);
  const activeTabIdRef = useRef<string>('');
  const isFileTreeOpenRef = useRef(isFileTreeOpen);
  isFileTreeOpenRef.current = isFileTreeOpen;
  const isInitializedRef = useRef(false);
  const isRestoredRef = useRef(false);

  const commitTabs = useCallback(
    (updater: (prev: TerminalTab[]) => TerminalTab[]): TerminalTab[] => {
      const next = updater(tabsRef.current);
      tabsRef.current = next;
      setTabsState(updater);
      return next;
    },
    []
  );

  const setTabs = useCallback(
    (value: React.SetStateAction<TerminalTab[]>) => {
      if (typeof value === 'function') {
        commitTabs(value);
      } else {
        tabsRef.current = value;
        setTabsState(value);
      }
    },
    [commitTabs]
  );

  const setActiveTabId = useCallback((value: React.SetStateAction<string>) => {
    if (typeof value === 'function') {
      const next = value(activeTabIdRef.current);
      activeTabIdRef.current = next;
      setActiveTabIdState(value);
    } else {
      activeTabIdRef.current = value;
      setActiveTabIdState(value);
    }
  }, []);

  const dismissPaneError = useCallback(() => {
    setPaneError(null);
  }, []);

  const activeTab = tabs.find((t) => t.id === activeTabId) || tabs[0];
  const activePane: TerminalPaneInfo | undefined =
    activeTab?.panes?.find((p) => p.id === activeTab.activePaneId) ||
    activeTab?.panes?.[0];

  const updatePane = useCallback(
    (tabId: string, paneId: string, updates: Partial<TerminalPaneInfo>) => {
      commitTabs((prev) =>
        prev.map((tab) => {
          if (tab.id !== tabId) return tab;
          const newPanes = tab.panes.map((pane) =>
            pane.id === paneId ? { ...pane, ...updates } : pane
          );
          const isCurrentActive = (tab.activePaneId || tab.panes[0]?.id) === paneId;
          if (isCurrentActive) {
            const updatedPane = newPanes.find((p) => p.id === paneId);
            return {
              ...tab,
              panes: newPanes,
              title: updatedPane?.title ?? tab.title,
              cwd: updatedPane?.cwd ?? tab.cwd,
              gitStatus: updatedPane?.gitStatus ?? tab.gitStatus,
              lastCommand: updatedPane?.lastCommand ?? tab.lastCommand,
              lastExitCode: updatedPane?.lastExitCode ?? tab.lastExitCode,
              lastOutput: updatedPane?.lastOutput ?? tab.lastOutput,
            };
          }
          return {
            ...tab,
            panes: newPanes,
          };
        })
      );
    },
    [commitTabs]
  );

  const handleSelectPane = useCallback(
    (tabId: string, paneId: string) => {
      commitTabs((prev) =>
        prev.map((tab) => {
          if (tab.id !== tabId) return tab;
          const targetPane = tab.panes.find((p) => p.id === paneId);
          if (!targetPane) return tab;
          return {
            ...tab,
            activePaneId: paneId,
            title: targetPane.title,
            sessionId: targetPane.sessionId,
            cwd: targetPane.cwd,
            gitStatus: targetPane.gitStatus,
            lastCommand: targetPane.lastCommand,
            lastExitCode: targetPane.lastExitCode,
            lastOutput: targetPane.lastOutput,
          };
        })
      );
    },
    [commitTabs]
  );

  const handleToggleZoomPane = useCallback(
    (tabId: string) => {
      commitTabs((prev) =>
        prev.map((tab) => {
          if (tab.id !== tabId) return tab;
          return {
            ...tab,
            isZoomed: !tab.isZoomed,
          };
        })
      );
    },
    [commitTabs]
  );

  const coordinatorRef = useRef<TerminalTabOpsCoordinator | null>(null);
  const createNewTabRef = useRef<() => Promise<void>>(async () => {});

  if (!coordinatorRef.current) {
    coordinatorRef.current = new TerminalTabOpsCoordinator({
      getTabs: () => tabsRef.current,
      commitTabs,
      getActiveTabId: () => activeTabIdRef.current,
      setActiveTabId,
      createPty: (rows, cols, cwd) => TauriApi.createPty(rows, cols, cwd),
      closePty: (sessionId) => TauriApi.closePty(sessionId),
      generatePaneId,
      getSplitDimensions: (targetCount) => {
        const w = typeof window !== 'undefined' ? window.innerWidth : 1700;
        const h = typeof window !== 'undefined' ? window.innerHeight : 1440;
        const sidebarOffset = isFileTreeOpenRef.current ? 260 : 0;
        return {
          cols: Math.max(
            40,
            Math.floor((w - 24 - sidebarOffset) / (targetCount <= 2 ? 18 : 24))
          ),
          rows: Math.max(12, Math.floor((h - 80) / (targetCount > 2 ? 35 : 18))),
        };
      },
      onCreateNewTab: () => createNewTabRef.current(),
      onError: (err) => setPaneError(err),
    });
  }

  const createNewTab = useCallback(async () => {
    const startEpoch = coordinatorRef.current?.getEpoch() ?? 0;
    try {
      const w = typeof window !== 'undefined' ? window.innerWidth : 1700;
      const h = typeof window !== 'undefined' ? window.innerHeight : 1440;
      const sidebarOffset = isFileTreeOpenRef.current ? 260 : 0;
      const initialCols = Math.max(80, Math.floor((w - 24 - sidebarOffset) / 9.2));
      const initialRows = Math.max(24, Math.floor((h - 80) / 17.5));
      const pty = await TauriApi.createPty(initialRows, initialCols);

      if ((coordinatorRef.current?.getEpoch() ?? 0) !== startEpoch) {
        await TauriApi.closePty(pty.id).catch(() => {});
        return;
      }

      const newTabId = generateTabId();
      const newPaneId = generatePaneId();
      const initialPane: TerminalPaneInfo = {
        id: newPaneId,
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

      const newTab: TerminalTab = {
        id: newTabId,
        title: 'bash',
        layout: 'single',
        panes: [initialPane],
        activePaneId: newPaneId,
        isZoomed: false,
        sessionId: pty.id,
        cwd: pty.cwd,
        gitStatus: {
          is_repo: false,
          modified_count: 0,
          untracked_count: 0,
        },
      };

      let duplicate = false;
      commitTabs((prev) => {
        if (
          prev.some(
            (t) =>
              t.id === newTab.id ||
              t.sessionId === newTab.sessionId ||
              t.panes.some((p) => p.sessionId === newTab.sessionId)
          )
        ) {
          duplicate = true;
          return prev;
        }
        return [...prev, newTab];
      });
      if (duplicate) {
        await TauriApi.closePty(pty.id).catch(() => {});
        return;
      }
      setActiveTabId(newTab.id);

      TauriApi.getGitStatus(pty.cwd)
        .then((gitStatus) => {
          updatePane(newTabId, newPaneId, { gitStatus });
        })
        .catch(() => {});
    } catch (err) {
      console.error('Failed to create tab PTY:', err);
      setPaneError({ kind: 'create_pty_failed', detail: formatErr(err) });
    }
  }, [commitTabs, setActiveTabId, updatePane]);

  createNewTabRef.current = createNewTab;

  const closeTab = useCallback(async (tabId: string, e?: React.MouseEvent) => {
    if (e) e.stopPropagation();
    await coordinatorRef.current?.closeTab(tabId);
  }, []);

  const handleClosePane = useCallback(async (tabId: string, paneId: string) => {
    await coordinatorRef.current?.closePane(tabId, paneId);
  }, []);

  const handleApplyLayout = useCallback(async (newLayout: PaneLayout) => {
    const currentTabs = tabsRef.current;
    const targetTab =
      currentTabs.find((t) => t.id === activeTabIdRef.current) || currentTabs[0];
    if (!targetTab) return;
    await coordinatorRef.current?.applyLayout(targetTab.id, newLayout);
  }, []);

  const handleDirectionalFocus = useCallback(
    (direction: 'up' | 'down' | 'left' | 'right') => {
      if (!activeTab || !activeTab.panes || activeTab.panes.length <= 1) return;
      const panes = activeTab.panes;
      const currentIndex = panes.findIndex((p) => p.id === activeTab.activePaneId);
      if (currentIndex === -1) return;

      let targetIndex = currentIndex;
      const count = panes.length;
      const layout = activeTab.layout;

      if (count === 2) {
        if (layout === 'split-2-v') {
          if (direction === 'up') targetIndex = 0;
          if (direction === 'down') targetIndex = 1;
        } else {
          if (direction === 'left') targetIndex = 0;
          if (direction === 'right') targetIndex = 1;
        }
      } else if (count === 3) {
        if (layout === 'split-3-left-main') {
          if (direction === 'left') targetIndex = 0;
          if (direction === 'right') targetIndex = currentIndex === 0 ? 1 : currentIndex;
          if (direction === 'up' && currentIndex === 2) targetIndex = 1;
          if (direction === 'down' && currentIndex === 1) targetIndex = 2;
        } else if (layout === 'split-3-top-main') {
          if (direction === 'up') targetIndex = 0;
          if (direction === 'down') targetIndex = currentIndex === 0 ? 1 : currentIndex;
          if (direction === 'left' && currentIndex === 2) targetIndex = 1;
          if (direction === 'right' && currentIndex === 1) targetIndex = 2;
        } else if (layout === 'split-3-h') {
          if (direction === 'left') targetIndex = Math.max(0, currentIndex - 1);
          if (direction === 'right') targetIndex = Math.min(2, currentIndex + 1);
        } else if (layout === 'split-3-v') {
          if (direction === 'up') targetIndex = Math.max(0, currentIndex - 1);
          if (direction === 'down') targetIndex = Math.min(2, currentIndex + 1);
        }
      } else if (count === 4) {
        if (layout === 'grid-4') {
          if (direction === 'up') targetIndex = currentIndex >= 2 ? currentIndex - 2 : currentIndex;
          if (direction === 'down') targetIndex = currentIndex <= 1 ? currentIndex + 2 : currentIndex;
          if (direction === 'left') targetIndex = currentIndex % 2 === 1 ? currentIndex - 1 : currentIndex;
          if (direction === 'right') targetIndex = currentIndex % 2 === 0 ? currentIndex + 1 : currentIndex;
        } else if (layout === 'split-4-left-main') {
          if (direction === 'left') targetIndex = 0;
          if (direction === 'right') targetIndex = currentIndex === 0 ? 1 : currentIndex;
          if (direction === 'up' && currentIndex > 1) targetIndex = currentIndex - 1;
          if (direction === 'down' && currentIndex >= 1 && currentIndex < 3) targetIndex = currentIndex + 1;
        } else if (layout === 'split-4-h') {
          if (direction === 'left') targetIndex = Math.max(0, currentIndex - 1);
          if (direction === 'right') targetIndex = Math.min(3, currentIndex + 1);
        }
      }

      if (targetIndex !== currentIndex && panes[targetIndex]) {
        handleSelectPane(activeTab.id, panes[targetIndex].id);
      }
    },
    [activeTab, handleSelectPane]
  );

  const handleSwapPanes = useCallback(
    (tabId: string) => {
      commitTabs((prev) =>
        prev.map((t) => {
          if (t.id !== tabId || !t.panes || t.panes.length <= 1) return t;
          const currentIdx = t.panes.findIndex((p) => p.id === t.activePaneId);
          if (currentIdx === -1) return t;
          const nextIdx = (currentIdx + 1) % t.panes.length;
          const newPanes = [...t.panes];
          const temp = newPanes[currentIdx];
          newPanes[currentIdx] = newPanes[nextIdx];
          newPanes[nextIdx] = temp;
          return {
            ...t,
            panes: newPanes,
          };
        })
      );
    },
    [commitTabs]
  );

  const handleUpdateSplitRatios = useCallback(
    (tabId: string, splitRatios: Record<string, number>) => {
      commitTabs((prev) =>
        prev.map((t) => (t.id === tabId ? { ...t, splitRatios } : t))
      );
    },
    [commitTabs]
  );

  // Restore session from localStorage or create initial tab
  const restoreOrCreateTabs = useCallback(async () => {
    const w = typeof window !== 'undefined' ? window.innerWidth : 1700;
    const h = typeof window !== 'undefined' ? window.innerHeight : 1440;
    const sidebarOffset = isFileTreeOpen ? 260 : 0;
    const initialCols = Math.max(80, Math.floor((w - 24 - sidebarOffset) / 9.2));
    const initialRows = Math.max(24, Math.floor((h - 80) / 17.5));

    try {
      const savedRaw = localStorage.getItem(SESSION_STORAGE_KEY);
      if (savedRaw) {
        const parsed: SavedSessionState = JSON.parse(savedRaw);
        if (parsed && Array.isArray(parsed.tabs) && parsed.tabs.length > 0) {
          const restoredTabs: TerminalTab[] = [];
          for (const savedTab of parsed.tabs) {
            const restoredPanes: TerminalPaneInfo[] = [];
            for (const savedPane of savedTab.panes) {
              try {
                const pty = await TauriApi.createPty(
                  initialRows,
                  initialCols,
                  savedPane.cwd
                );
                restoredPanes.push({
                  id: savedPane.id || generatePaneId(),
                  sessionId: pty.id,
                  cwd: pty.cwd,
                  title: savedPane.title || 'bash',
                  shellIntegration: pty.shell_integration,
                  gitStatus: {
                    is_repo: false,
                    modified_count: 0,
                    untracked_count: 0,
                  },
                });
              } catch (e) {
                console.error('Failed to restore pane PTY:', e);
              }
            }

            if (restoredPanes.length > 0) {
              const activeP =
                restoredPanes.find((p) => p.id === savedTab.activePaneId) ||
                restoredPanes[0];
              restoredTabs.push({
                id: savedTab.id || generateTabId(),
                title: activeP.title,
                layout: savedTab.layout || 'single',
                panes: restoredPanes,
                activePaneId: activeP.id,
                isZoomed: false,
                sessionId: activeP.sessionId,
                cwd: activeP.cwd,
                splitRatios: savedTab.splitRatios,
                gitStatus: {
                  is_repo: false,
                  modified_count: 0,
                  untracked_count: 0,
                },
              });
            }
          }

          if (restoredTabs.length > 0) {
            setTabs(restoredTabs);
            const activeId =
              restoredTabs.find((t) => t.id === parsed.activeTabId)?.id ||
              restoredTabs[0].id;
            setActiveTabId(activeId);
            isRestoredRef.current = true;
            return;
          }
        }
      }
    } catch (err) {
      console.warn('Failed to restore session from localStorage:', err);
    }

    // Default fallback: create new tab
    await createNewTab();
    isRestoredRef.current = true;
  }, [createNewTab, isFileTreeOpen]);

  // Save session state to localStorage
  useEffect(() => {
    if (!isRestoredRef.current || tabs.length === 0) return;
    try {
      const sessionData: SavedSessionState = {
        version: 1,
        activeTabId,
        tabs: tabs.map((t) => ({
          id: t.id,
          title: t.title,
          layout: t.layout,
          activePaneId: t.activePaneId,
          splitRatios: t.splitRatios,
          panes: t.panes.map((p) => ({
            id: p.id,
            cwd: p.cwd,
            title: p.title,
          })),
        })),
      };
      localStorage.setItem(SESSION_STORAGE_KEY, JSON.stringify(sessionData));
    } catch (err) {
      console.error('Failed to save session state:', err);
    }
  }, [tabs, activeTabId]);

  // Initial tab creation on mount
  useEffect(() => {
    if (isInitializedRef.current) return;
    isInitializedRef.current = true;
    restoreOrCreateTabs();
  }, [restoreOrCreateTabs]);

  const handleRefreshAll = useCallback(async () => {
    coordinatorRef.current?.reset();
    try {
      // 1. Close all PTY sessions across all tabs and panes
      const closePromises: Promise<any>[] = [];
      const currentTabs = tabsRef.current;
      for (const tab of currentTabs) {
        if (tab.panes && tab.panes.length > 0) {
          for (const pane of tab.panes) {
            closePromises.push(TauriApi.closePty(pane.sessionId).catch(() => {}));
          }
        } else if (tab.sessionId) {
          closePromises.push(TauriApi.closePty(tab.sessionId).catch(() => {}));
        }
      }
      await Promise.all(closePromises);

      // 2. Remove saved session state from localStorage
      try {
        localStorage.removeItem(SESSION_STORAGE_KEY);
      } catch (err) {
        console.warn('Failed to clear session storage:', err);
      }

      // 3. Create fresh single PTY session in default home directory
      const w = typeof window !== 'undefined' ? window.innerWidth : 1700;
      const h = typeof window !== 'undefined' ? window.innerHeight : 1440;
      const sidebarOffset = isFileTreeOpenRef.current ? 260 : 0;
      const initialCols = Math.max(80, Math.floor((w - 24 - sidebarOffset) / 9.2));
      const initialRows = Math.max(24, Math.floor((h - 80) / 17.5));
      const pty = await TauriApi.createPty(initialRows, initialCols);

      const newTabId = generateTabId();
      const newPaneId = generatePaneId();
      const initialPane: TerminalPaneInfo = {
        id: newPaneId,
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

      const newTab: TerminalTab = {
        id: newTabId,
        title: 'bash',
        layout: 'single',
        panes: [initialPane],
        activePaneId: newPaneId,
        isZoomed: false,
        sessionId: pty.id,
        cwd: pty.cwd,
        gitStatus: {
          is_repo: false,
          modified_count: 0,
          untracked_count: 0,
        },
      };

      setTabs([newTab]);
      setActiveTabId(newTabId);
      setPaneError(null);

      TauriApi.getGitStatus(pty.cwd)
        .then((gitStatus) => {
          updatePane(newTabId, newPaneId, { gitStatus });
        })
        .catch(() => {});
    } catch (err) {
      console.error('Failed to refresh workspace:', err);
      setPaneError({ kind: 'create_pty_failed', detail: formatErr(err) });
    }
  }, [setTabs, setActiveTabId, updatePane]);

  return {
    tabs,
    setTabs,
    activeTabId,
    setActiveTabId,
    activeTab,
    activePane,
    paneError,
    dismissPaneError,
    createNewTab,
    closeTab,
    updatePane,
    handleSelectPane,
    handleClosePane,
    handleToggleZoomPane,
    handleApplyLayout,
    handleDirectionalFocus,
    handleSwapPanes,
    handleUpdateSplitRatios,
    handleRefreshAll,
  };
}
