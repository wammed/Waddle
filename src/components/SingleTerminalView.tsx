import React, { useEffect, useLayoutEffect, useRef, useCallback, useState } from 'react';
import { createPortal } from 'react-dom';
import { Terminal } from '@xterm/xterm';
import { FitAddon } from '@xterm/addon-fit';
import { WebLinksAddon } from '@xterm/addon-web-links';
import { Unicode11Addon } from '@xterm/addon-unicode11';
import { CanvasAddon } from '@xterm/addon-canvas';
import { SearchAddon } from '@xterm/addon-search';
import {
  Maximize2,
  Minimize2,
  X,
  GitBranch,
  Search,
  ChevronUp,
  ChevronDown,
  Copy,
  Clipboard,
  CheckSquare,
  Trash2,
} from 'lucide-react';
import { THEMES } from '../theme';
import {
  AppConfig,
  ExecutionRecord,
  ShellIntegrationStatus,
  TerminalPaneInfo,
  WatchdogAlert,
} from '../types';
import { TauriApi } from '../services/tauriApi';
import { useI18n } from '../i18n';
import { KittyGraphicsManager } from '../services/kittyGraphics';
import { maskSecrets } from '../services/secretMasker';
import { attachOscHandlers, OscExecutionTracker } from '../services/oscParser';
import { ExecutionTracker } from '../services/executionTracker';
import {
  appendPastedText,
  consumeTerminalInput,
  createInputLineState,
  type InputLineState,
} from '../services/inputLineTracker';
import {
  isWatchdogEnabled,
  processCompletedRecordForWatchdog,
  processTerminalEventForWatchdog,
} from '../services/watchdogService';
import { TerminalOverlayScrollbar } from './TerminalOverlayScrollbar';
import { writeClipboardText, readClipboardText } from '../services/clipboardService';
import { createRefitCoalescer, type RefitCoalescer } from '../services/refitCoalescer';

interface SingleTerminalViewProps {
  pane: TerminalPaneInfo;
  paneIndex: number;
  totalPanes: number;
  isActivePane: boolean;
  isTabActive: boolean;
  isZoomed?: boolean;
  isResizing?: boolean;
  config: AppConfig;
  localHostname?: string | null;
  slotClassName?: string;
  onFocus: () => void;
  onClose: () => void;
  onToggleZoom: () => void;
  onUpdatePane: (updates: Partial<TerminalPaneInfo>) => void;
  onWatchdogAlert: (alert: WatchdogAlert) => void;
}

export const SingleTerminalView: React.FC<SingleTerminalViewProps> = ({
  pane,
  paneIndex,
  totalPanes,
  isActivePane,
  isTabActive,
  isZoomed = false,
  isResizing = false,
  config,
  localHostname = null,
  slotClassName = '',
  onFocus,
  onClose,
  onToggleZoom,
  onUpdatePane,
  onWatchdogAlert,
}) => {
  const { t } = useI18n();
  const containerRef = useRef<HTMLDivElement>(null);
  const termRef = useRef<Terminal | null>(null);
  const fitAddonRef = useRef<FitAddon | null>(null);
  const searchAddonRef = useRef<SearchAddon | null>(null);
  const searchInputRef = useRef<HTMLInputElement>(null);
  const outputBufferRef = useRef<string>('');
  const inputLineStateRef = useRef<InputLineState>(createInputLineState());

  const [isSearchOpen, setIsSearchOpen] = useState(false);
  const [searchQuery, setSearchQuery] = useState('');
  const [caseSensitive, setCaseSensitive] = useState(false);
  const [useRegex, setUseRegex] = useState(false);
  const [terminalInstance, setTerminalInstance] = useState<Terminal | null>(null);
  const kittyManagerRef = useRef<KittyGraphicsManager | null>(null);

  const [terminalContextMenu, setTerminalContextMenu] = useState<{ x: number; y: number } | null>(null);
  const [terminalContextMenuPos, setTerminalContextMenuPos] = useState<{ left: number; top: number } | null>(null);
  const terminalContextMenuRef = useRef<HTMLDivElement>(null);

  useLayoutEffect(() => {
    if (!terminalContextMenu) {
      setTerminalContextMenuPos(null);
      return;
    }
    const menu = terminalContextMenuRef.current;
    if (!menu) return;
    const margin = 8;
    const maxLeft = Math.max(margin, window.innerWidth - menu.offsetWidth - margin);
    const maxTop = Math.max(margin, window.innerHeight - menu.offsetHeight - margin);
    setTerminalContextMenuPos({
      left: Math.min(Math.max(margin, terminalContextMenu.x), maxLeft),
      top: Math.min(Math.max(margin, terminalContextMenu.y), maxTop),
    });
  }, [terminalContextMenu]);

  useEffect(() => {
    const handleClickOutside = (e: MouseEvent) => {
      if (terminalContextMenuRef.current && !terminalContextMenuRef.current.contains(e.target as Node)) {
        setTerminalContextMenu(null);
      }
    };
    if (terminalContextMenu) {
      window.addEventListener('mousedown', handleClickOutside);
      return () => window.removeEventListener('mousedown', handleClickOutside);
    }
  }, [terminalContextMenu]);

  const handleTerminalCopy = useCallback(() => {
    if (termRef.current && termRef.current.hasSelection()) {
      const selection = termRef.current.getSelection();
      if (selection) writeClipboardText(selection);
    }
  }, []);

  const handleTerminalPaste = useCallback(async () => {
    const text = await readClipboardText();
    if (text) {
      inputLineStateRef.current = appendPastedText(inputLineStateRef.current, text);
      TauriApi.writePty(pane.sessionId, text);
    }
  }, [pane.sessionId]);

  const handleTerminalSelectAll = useCallback(() => {
    if (termRef.current) {
      termRef.current.selectAll();
    }
  }, []);

  const handleTerminalClear = useCallback(() => {
    if (termRef.current) {
      termRef.current.clear();
      TauriApi.writePty(pane.sessionId, 'clear\n');
    }
  }, [pane.sessionId]);

  // Refs for callbacks to prevent re-triggering terminal recreation
  const onUpdatePaneRef = useRef(onUpdatePane);
  onUpdatePaneRef.current = onUpdatePane;
  const onCloseRef = useRef(onClose);
  onCloseRef.current = onClose;
  const totalPanesRef = useRef(totalPanes);
  totalPanesRef.current = totalPanes;
  const onWatchdogAlertRef = useRef(onWatchdogAlert);
  onWatchdogAlertRef.current = onWatchdogAlert;
  const watchdogEnabledRef = useRef<boolean>(isWatchdogEnabled(config.terminal));
  watchdogEnabledRef.current = isWatchdogEnabled(config.terminal);
  const isTabActiveRef = useRef(isTabActive);
  isTabActiveRef.current = isTabActive;
  const isActivePaneRef = useRef(isActivePane);
  isActivePaneRef.current = isActivePane;
  const isResizingRef = useRef(isResizing);
  isResizingRef.current = isResizing;
  const paneCwdRef = useRef<string>(pane.cwd);
  useEffect(() => {
    paneCwdRef.current = pane.cwd;
  }, [pane.cwd]);
  const executionTrackerRef = useRef<ExecutionTracker | null>(null);
  const oscTrackerRef = useRef<OscExecutionTracker | null>(null);
  const localHostnameRef = useRef<string | null>(localHostname ?? null);
  useEffect(() => {
    localHostnameRef.current = localHostname ?? null;
    executionTrackerRef.current?.setLocalHostname(localHostname ?? null);
  }, [localHostname]);
  const oscCwdObservedRef = useRef<boolean>(false);
  const cwdRequestSeqRef = useRef<number>(0);
  const gitEnabledRef = useRef<boolean>(config.git?.enabled !== false);
  gitEnabledRef.current = config.git?.enabled !== false;
  const shellIntegrationRef = useRef(pane.shellIntegration);
  shellIntegrationRef.current = pane.shellIntegration;
  const isShellIntegrationOff = (status?: ShellIntegrationStatus): boolean =>
    status?.mode === 'off' || status?.state === 'disabled';
  useEffect(() => {
    executionTrackerRef.current?.setHistoryRecordingEnabled(
      !isShellIntegrationOff(pane.shellIntegration)
    );
  }, [pane.shellIntegration]);

  const focusTerminal = useCallback(() => {
    if (termRef.current) {
      termRef.current.focus();
      const textarea = containerRef.current?.querySelector('textarea');
      if (textarea) {
        textarea.focus();
      }
    }
  }, []);

  const lastDimensionsRef = useRef<{ cols: number; rows: number }>({ cols: 0, rows: 0 });
  const fetchCwdAndGitRef = useRef<() => void>(() => {});
  const refitCoalescerRef = useRef<RefitCoalescer | null>(null);

  const getTerminalPixelDimensions = useCallback((term: Terminal, rows: number, cols: number) => {
    const core = (term as any)?._core;
    const cellWidth =
      core?._renderService?.dimensions?.actualCellWidth ||
      core?._renderService?.dimensions?.css?.cell?.width ||
      9;
    const cellHeight =
      core?._renderService?.dimensions?.actualCellHeight ||
      core?._renderService?.dimensions?.css?.cell?.height ||
      18;
    return {
      pixelWidth: Math.round(cols * cellWidth),
      pixelHeight: Math.round(rows * cellHeight),
    };
  }, []);

  const fitTerminal = useCallback(() => {
    if (!containerRef.current || !fitAddonRef.current || !termRef.current) return;
    const w = containerRef.current.clientWidth;
    const h = containerRef.current.clientHeight;
    if (w < 50 || h < 40) return;
    try {
      fitAddonRef.current.fit();
      const { rows, cols } = termRef.current;
      if (rows > 2 && cols > 2) {
        if (
          lastDimensionsRef.current.rows !== rows ||
          lastDimensionsRef.current.cols !== cols
        ) {
          lastDimensionsRef.current = { rows, cols };
          const { pixelWidth, pixelHeight } = getTerminalPixelDimensions(termRef.current, rows, cols);
          TauriApi.resizePty(pane.sessionId, rows, cols, pixelWidth, pixelHeight);
        }
      }
    } catch (e) {
      // ignore
    }
  }, [pane.sessionId, getTerminalPixelDimensions]);

  const handleFindNext = useCallback(
    (query?: string) => {
      const q = query !== undefined ? query : searchQuery;
      if (searchAddonRef.current && q) {
        searchAddonRef.current.findNext(q, {
          caseSensitive,
          regex: useRegex,
          incremental: true,
        });
      }
    },
    [searchQuery, caseSensitive, useRegex]
  );

  const handleFindPrevious = useCallback(() => {
    if (searchAddonRef.current && searchQuery) {
      searchAddonRef.current.findPrevious(searchQuery, {
        caseSensitive,
        regex: useRegex,
      });
    }
  }, [searchQuery, caseSensitive, useRegex]);

  const handleToggleSearch = useCallback(() => {
    setIsSearchOpen((prev) => {
      const next = !prev;
      if (next) {
        setTimeout(() => searchInputRef.current?.focus(), 50);
      } else {
        searchAddonRef.current?.clearDecorations();
        focusTerminal();
      }
      return next;
    });
  }, [focusTerminal]);

  const handleToggleSearchRef = useRef(handleToggleSearch);
  handleToggleSearchRef.current = handleToggleSearch;

  useEffect(() => {
    if (!containerRef.current) return;

    // Clear previous DOM elements if re-mounting
    containerRef.current.innerHTML = '';

    const currentTheme = THEMES[config.terminal.theme] || THEMES.waddle_dark;
    const isBgImage = Boolean(
      config.terminal.background_image && config.terminal.background_image !== 'none'
    );

    // Transparent terminal background when wallpaper image is enabled
    const terminalTheme = isBgImage
      ? { ...currentTheme.terminal, background: '#00000000' }
      : currentTheme.terminal;

    const term = new Terminal({
      fontFamily: config.terminal.font_family,
      fontSize: config.terminal.font_size,
      cursorStyle: config.terminal.cursor_style,
      cursorBlink: config.terminal.cursor_blink,
      scrollback: config.terminal.scrollback,
      theme: terminalTheme,
      allowTransparency: true,
      convertEol: true,
      smoothScrollDuration: 0,
      allowProposedApi: true,
    });

    const fitAddon = new FitAddon();
    const searchAddon = new SearchAddon();
    const unicode11Addon = new Unicode11Addon();
    term.loadAddon(fitAddon);
    term.loadAddon(unicode11Addon);
    try {
      term.unicode.activeVersion = '11';
    } catch (err) {
      console.warn('Failed to set unicode activeVersion to 11:', err);
    }
    term.loadAddon(
      new WebLinksAddon((_event, uri) => {
        TauriApi.openExternalUrl(uri).catch((err) => {
          console.warn('openExternalUrl failed, falling back to window.open:', err);
          window.open(uri, '_blank');
        });
      })
    );
    term.loadAddon(searchAddon);

    searchAddonRef.current = searchAddon;
    term.open(containerRef.current);

    // Hardware accelerated Canvas rendering (instant 0ms init, full transparency support)
    let canvasAddon: CanvasAddon | null = null;
    try {
      canvasAddon = new CanvasAddon();
      term.loadAddon(canvasAddon);
    } catch (e) {
      console.warn('CanvasAddon fallback:', e);
    }

    termRef.current = term;
    setTerminalInstance(term);
    fitAddonRef.current = fitAddon;

    // Initialize Kitty Graphics Protocol Manager
    let kittyManager: KittyGraphicsManager | null = null;
    if (config.kitty_graphics?.enabled !== false && containerRef.current) {
      try {
        kittyManager = new KittyGraphicsManager(
          term,
          containerRef.current,
          pane.sessionId,
          config.kitty_graphics,
          canvasAddon || undefined,
          (data: string) => {
            TauriApi.writePty(pane.sessionId, data);
          }
        );
        kittyManagerRef.current = kittyManager;
        kittyManager.installCanvasRendererHook();
      } catch (err) {
        console.warn('Failed to initialize KittyGraphicsManager:', err);
      }
    }

    const refreshGitForCwd = async (targetCwd: string, reqSeq: number) => {
      if (!gitEnabledRef.current) return;
      try {
        const gitStatus = await TauriApi.getGitStatus(targetCwd);
        if (reqSeq !== cwdRequestSeqRef.current) return;
        onUpdatePaneRef.current({ gitStatus });
      } catch {
        // ignore
      }
    };

    const applyVerifiedCwd = async (verifiedCwd: string, reqSeq: number) => {
      if (reqSeq !== cwdRequestSeqRef.current) return;
      paneCwdRef.current = verifiedCwd;
      executionTrackerRef.current?.setFallbackCwd(verifiedCwd);
      const parts = verifiedCwd.split('/').filter(Boolean);
      const folderName = parts[parts.length - 1] || '/';
      if (gitEnabledRef.current) {
        onUpdatePaneRef.current({
          cwd: verifiedCwd,
          title: folderName,
        });
        await refreshGitForCwd(verifiedCwd, reqSeq);
      } else {
        onUpdatePaneRef.current({
          cwd: verifiedCwd,
          title: folderName,
          gitStatus: {
            is_repo: false,
            modified_count: 0,
            untracked_count: 0,
            staged_count: 0,
            conflicted_count: 0,
            ahead: 0,
            behind: 0,
            files: [],
          },
        });
      }
    };

    // Serialize SQLite history writes per pane so fast OSC C->D transitions land in order
    let historyWriteChain = Promise.resolve();
    const persistExecutionRecord = (record: ExecutionRecord) => {
      if (isShellIntegrationOff(shellIntegrationRef.current)) {
        return;
      }
      historyWriteChain = historyWriteChain
        .then(() => TauriApi.historyUpsertRecord(record))
        .then(() => {
          if (typeof window !== 'undefined') {
            window.dispatchEvent(new CustomEvent('waddle-history-updated'));
          }
        })
        .catch(() => {
          // Non-fatal: DB unavailable outside Tauri or transient write error
        });
    };

    // Initialize common OSC 133 / 633;E / 7 parser & canonical ExecutionTracker (Step 1.2 + Step 1.6 + Step 1.7 + Step 2.2)
    const executionTracker = new ExecutionTracker({
      paneId: pane.id,
      terminalId: pane.id,
      sessionId: pane.sessionId,
      localHostname: localHostnameRef.current,
      initialCwd: paneCwdRef.current,
      historyRecordingEnabled: !isShellIntegrationOff(shellIntegrationRef.current),
      callbacks: {
        onCwdChange: (event) => {
          const reqSeq = ++cwdRequestSeqRef.current;
          void TauriApi.updateSessionCwd(pane.sessionId, event.cwd).then((validated) => {
            if (!validated || reqSeq !== cwdRequestSeqRef.current) return;
            oscCwdObservedRef.current = true;
            void applyVerifiedCwd(validated, reqSeq);
          });
        },
        onFallbackChanged: (oscSupported) => {
          const current = shellIntegrationRef.current;
          if (!current || current.mode === 'off' || current.state === 'disabled') return;
          if (oscSupported) {
            if (current.state === 'fallback') {
              const nextStatus = {
                ...current,
                state: 'active' as const,
                reason: null,
              };
              shellIntegrationRef.current = nextStatus;
              onUpdatePaneRef.current({ shellIntegration: nextStatus });
            }
            return;
          }
          if (current.state !== 'active') return;
          const reason = 'No OSC 133 markers observed; fell back to legacy tracking';
          const nextStatus = {
            ...current,
            state: 'fallback' as const,
            reason,
          };
          shellIntegrationRef.current = nextStatus;
          onUpdatePaneRef.current({ shellIntegration: nextStatus });
          void TauriApi.markShellIntegrationFallback(pane.sessionId, reason);
        },
        onExecutionStart: (record) => {
          if (record.masked_command) {
            onUpdatePaneRef.current({ lastCommand: record.masked_command });
          }
          persistExecutionRecord(record);
        },
        onExecutionUpdate: (record) => {
          persistExecutionRecord(record);
        },
        onExecutionComplete: (record) => {
          if (record.osc133) {
            onUpdatePaneRef.current({ lastExitCode: record.exit_code ?? undefined });
          }
          persistExecutionRecord(record);
          void processCompletedRecordForWatchdog(
            record,
            watchdogEnabledRef.current,
            (rec) => TauriApi.watchdogIngestExecutionRecord(rec, paneCwdRef.current),
            (alert) => onWatchdogAlertRef.current(alert)
          ).catch(() => {
            // Non-fatal: Watchdog IPC failure must never break terminal execution
          });
        },
        onTerminalEvent: (event) => {
          if (event.kind === 'process_exit') {
            void processTerminalEventForWatchdog(
              event,
              watchdogEnabledRef.current,
              (ev) => TauriApi.watchdogIngestTerminalEvent(ev, paneCwdRef.current),
              (alert) => onWatchdogAlertRef.current(alert)
            ).catch(() => {
              // Non-fatal
            });
          }
        },
      },
    });
    executionTrackerRef.current = executionTracker;
    const oscTracker = executionTracker.getOscTracker();
    oscTrackerRef.current = oscTracker;
    const oscDisposable = attachOscHandlers(term, oscTracker, { consumeOnly: true });

    // Instant focus on terminal immediately upon opening
    term.focus();

    // Initial immediate fit if container has dimensions
    if (
      containerRef.current &&
      containerRef.current.clientWidth > 50 &&
      containerRef.current.clientHeight > 40
    ) {
      try {
        fitAddon.fit();
        const { rows, cols } = term;
        if (rows > 2 && cols > 2) {
          const { pixelWidth, pixelHeight } = getTerminalPixelDimensions(term, rows, cols);
          TauriApi.resizePty(pane.sessionId, rows, cols, pixelWidth, pixelHeight);
        }
      } catch (e) {
        // ignore
      }
    }

    // Attach custom keyboard shortcut handler to terminal
    term.attachCustomKeyEventHandler((event) => {
      const isCtrlOrMeta = event.ctrlKey || event.metaKey;
      const keyLower = event.key?.toLowerCase();
      const code = event.code;

      // Ctrl+Shift+F or Ctrl+F: Open search
      if (isCtrlOrMeta && (keyLower === 'f' || code === 'KeyF')) {
        if (event.type === 'keydown') {
          handleToggleSearchRef.current();
        }
        return false;
      }

      // Ctrl+Alt+Arrows: Split ratio adjustments (do not send to PTY / xterm)
      if (
        event.ctrlKey &&
        event.altKey &&
        (event.key === 'ArrowLeft' ||
          event.key === 'ArrowRight' ||
          event.key === 'ArrowUp' ||
          event.key === 'ArrowDown' ||
          code === 'ArrowLeft' ||
          code === 'ArrowRight' ||
          code === 'ArrowUp' ||
          code === 'ArrowDown')
      ) {
        return false;
      }

      // Alt+Arrows: Directional pane focus (do not send to PTY / xterm)
      if (
        event.altKey &&
        !event.ctrlKey &&
        (event.key === 'ArrowLeft' ||
          event.key === 'ArrowRight' ||
          event.key === 'ArrowUp' ||
          event.key === 'ArrowDown' ||
          code === 'ArrowLeft' ||
          code === 'ArrowRight' ||
          code === 'ArrowUp' ||
          code === 'ArrowDown')
      ) {
        return false;
      }

      // Alt+Z: Active pane zoom toggle (do not send to PTY / xterm)
      if (event.altKey && !event.ctrlKey && (keyLower === 'z' || code === 'KeyZ')) {
        return false;
      }

      // Alt+1 .. Alt+4: Layout switching (main keyboard digits or numpad)
      if (
        event.altKey &&
        !event.ctrlKey &&
        (['1', '2', '3', '4'].includes(event.key) ||
          ['Digit1', 'Digit2', 'Digit3', 'Digit4', 'Numpad1', 'Numpad2', 'Numpad3', 'Numpad4'].includes(code))
      ) {
        return false;
      }

      // Global App shortcuts: Ctrl+K, Ctrl+B, Ctrl+E, Ctrl+T, Ctrl+W, Ctrl+Shift+S, Ctrl+,
      if (isCtrlOrMeta) {
        // AI Command: Ctrl+K or Ctrl+Shift+K
        if (keyLower === 'k' || code === 'KeyK') return false;
        // Sidebar: Ctrl+B or Ctrl+Shift+B
        if (keyLower === 'b' || code === 'KeyB') return false;
        // Editor: Ctrl+E or Ctrl+Shift+E
        if (keyLower === 'e' || code === 'KeyE') return false;
        // Tabs: Ctrl+T or Ctrl+Shift+T
        if (keyLower === 't' || code === 'KeyT') return false;
        // Close Tab / Pane: Ctrl+W or Ctrl+Shift+W
        if (keyLower === 'w' || code === 'KeyW') return false;
        // Swap Panes: Ctrl+Shift+S
        if (event.shiftKey && (keyLower === 's' || code === 'KeyS')) return false;
        // Session Timeline: Ctrl+Shift+H
        if (event.shiftKey && (keyLower === 'h' || code === 'KeyH')) return false;
        // Pipeline Builder: Ctrl+Shift+P
        if (event.shiftKey && (keyLower === 'p' || code === 'KeyP')) return false;
        // Settings: Ctrl+,
        if (event.key === ',' || code === 'Comma') return false;

        // Ctrl+Shift+C: Copy selection to clipboard
        if (event.shiftKey && !event.altKey && (keyLower === 'c' || code === 'KeyC')) {
          if (event.type === 'keydown' && term.hasSelection()) {
            const selection = term.getSelection();
            if (selection) writeClipboardText(selection);
          }
          return false;
        }

        // Ctrl+C with active selection: Copy selection to clipboard instead of SIGINT
        if (!event.shiftKey && !event.altKey && (keyLower === 'c' || code === 'KeyC')) {
          if (term.hasSelection()) {
            if (event.type === 'keydown') {
              const selection = term.getSelection();
              if (selection) {
                writeClipboardText(selection);
                term.clearSelection();
              }
            }
            return false;
          }
          // If no selection, allow standard SIGINT (\x03) to pass to shell
          return true;
        }

        // Ctrl+Shift+V or Ctrl+V: Paste from clipboard into terminal PTY
        if (!event.altKey && (keyLower === 'v' || code === 'KeyV')) {
          if (event.type === 'keydown') {
            readClipboardText().then((text) => {
              if (text) {
                inputLineStateRef.current = appendPastedText(inputLineStateRef.current, text);
                TauriApi.writePty(pane.sessionId, text);
              }
            });
          }
          return false;
        }

        // Ctrl+Shift+A: Select all in terminal
        if (event.shiftKey && !event.altKey && (keyLower === 'a' || code === 'KeyA')) {
          if (event.type === 'keydown') {
            term.selectAll();
          }
          return false;
        }
      }

      return true;
    });

    // Frame 0 fit & focus
    const rafId = requestAnimationFrame(() => {
      if (
        containerRef.current &&
        containerRef.current.clientWidth > 50 &&
        containerRef.current.clientHeight > 40
      ) {
        try {
          fitAddon.fit();
          const { rows, cols } = term;
          if (rows > 2 && cols > 2) {
            const { pixelWidth, pixelHeight } = getTerminalPixelDimensions(term, rows, cols);
            TauriApi.resizePty(pane.sessionId, rows, cols, pixelWidth, pixelHeight);
          }
          if (isActivePaneRef.current && isTabActiveRef.current) {
            focusTerminal();
          }
        } catch (e) {
          // ignore
        }
      }
    });

    // Layout settle fit
    const settleTimeout = setTimeout(() => {
      fitTerminal();
      if (isActivePaneRef.current && isTabActiveRef.current) {
        focusTerminal();
      }
    }, 60);

    // CWD and Git status fetcher (uses /proc/<pid>/cwd fallback when OSC 7 has not arrived)
    const fetchCwdAndGit = async () => {
      if (document.hidden || !isTabActiveRef.current) return;
      try {
        if (oscCwdObservedRef.current && paneCwdRef.current) {
          await refreshGitForCwd(paneCwdRef.current, cwdRequestSeqRef.current);
          return;
        }
        const cwd = await TauriApi.getSessionCwd(pane.sessionId);
        if (cwd) {
          await applyVerifiedCwd(cwd, ++cwdRequestSeqRef.current);
        }
      } catch (err) {
        // ignore
      }
    };

    fetchCwdAndGitRef.current = fetchCwdAndGit;

    // Defer initial CWD/Git check so startup rendering & input is 100% instantaneous
    const initialFetchTimer = setTimeout(fetchCwdAndGit, 1200);

    // Window focus listener to refresh CWD/Git when returning from other applications
    const handleWindowFocus = () => {
      if (!document.hidden && isTabActiveRef.current) {
        fetchCwdAndGit();
      }
    };
    window.addEventListener('focus', handleWindowFocus);

    // Send user input to PTY
    inputLineStateRef.current = createInputLineState();
    const onDataDisposable = term.onData((data) => {
      TauriApi.writePty(pane.sessionId, data).catch((err) => {
        console.error('Failed to write to PTY:', err);
      });

      const { state: nextState, event } = consumeTerminalInput(inputLineStateRef.current, data);
      inputLineStateRef.current = nextState;

      if (event.type === 'submit') {
        if (event.command) {
          executionTracker.noteManualCommandInput(event.command);
          onUpdatePaneRef.current({ lastCommand: event.command });
        }
        setTimeout(fetchCwdAndGit, 400);
      } else if (event.type === 'interrupt') {
        // Ctrl+C pressed: clear pending debounces, mark active command interrupted, and reset inputLine immediately
        interruptedAt = Date.now();
        executionTracker.markInterrupted();
        if (ptyOutputDebounce) {
          clearTimeout(ptyOutputDebounce);
          ptyOutputDebounce = null;
        }

        // Instantly purge xterm's internal write buffer to cancel backlogged rendering in 0ms
        const wb = (term as any)?._core?._writeBuffer;
        if (wb) {
          wb._writeBuffer.length = 0;
          wb._callbacks.length = 0;
          wb._pendingData = 0;
          wb._bufferOffset = 0;
        }

        // If PTY was paused due to backpressure, unpause immediately so shell prompt can pass through
        if (isPtyPaused) {
          isPtyPaused = false;
          TauriApi.resumePty(pane.sessionId);
        }
      }
    });

    // Listen to PTY output
    let disposed = false;
    let unlistenOutput: (() => void) | undefined;
    let unlistenExit: (() => void) | undefined;
    let ptyOutputDebounce: ReturnType<typeof setTimeout> | null = null;
    let isPtyPaused = false;
    let interruptedAt = 0;

    TauriApi.onPtyOutput(pane.sessionId, (output) => {
      // Discard runaway in-flight chunks that were queued in IPC before Ctrl+C took effect
      if (interruptedAt > 0 && Date.now() - interruptedAt < 150) {
        if (output.length > 256) {
          return;
        }
      }

      // Intercept Kitty APC sequences before passing clean text to xterm
      let textToWrite = output;
      if (kittyManager) {
        try {
          textToWrite = kittyManager.filterPtyOutput(output);
        } catch (err) {
          console.warn('Kitty filterPtyOutput failed:', err);
          textToWrite = output;
        }
      }
      if (textToWrite) {
        // Real-time secret masking if enabled (capped at 16KB to avoid regex CPU starvation on runaway dumps)
        if (config.terminal.mask_secrets !== false && textToWrite.length <= 16000) {
          try {
            textToWrite = maskSecrets(textToWrite).maskedText;
          } catch (err) {
            console.warn('maskSecrets failed:', err);
          }
        }
        // Drive OSC 133/633;E/7 execution tracker at exact chunk boundaries without mutating xterm stream
        try {
          executionTracker.feedPtyOutput(textToWrite);
        } catch (err) {
          console.warn('executionTracker.feedPtyOutput failed:', err);
        }

        // Flow control: use xterm.js drain callback to resume PTY reading when backpressure clears
        term.write(textToWrite, () => {
          if (isPtyPaused) {
            const wb = (term as any)?._core?._writeBuffer;
            const pending = wb?._pendingData || 0;
            if (pending < 64 * 1024) {
              isPtyPaused = false;
              TauriApi.resumePty(pane.sessionId);
            }
          }
        });

        // Flow control: if xterm's write buffer exceeds 256KB, pause PTY to let Linux kernel block child process
        const wb = (term as any)?._core?._writeBuffer;
        const pending = wb?._pendingData || 0;
        if (!isPtyPaused && pending > 256 * 1024) {
          isPtyPaused = true;
          TauriApi.pausePty(pane.sessionId);
        }

        outputBufferRef.current += textToWrite;
        if (outputBufferRef.current.length > 10000) {
          outputBufferRef.current = outputBufferRef.current.slice(-10000);
        }

        // Event-driven: refresh Git & CWD and sync pane's lastOutput when output settles,
        // preventing React event loop starvation and high-throughput freezes
        if (ptyOutputDebounce) clearTimeout(ptyOutputDebounce);
        ptyOutputDebounce = setTimeout(() => {
          onUpdatePaneRef.current({ lastOutput: outputBufferRef.current });
          fetchCwdAndGit();
        }, 300);
      }
    }).then(async (unlisten) => {
      if (disposed) {
        unlisten();
        return;
      }
      unlistenOutput = unlisten;
      if (shellIntegrationRef.current?.state === 'active') {
        const nonce = await TauriApi.getShellIntegrationNonce(pane.sessionId).catch(() => null);
        if (!disposed && nonce) {
          executionTracker.setExpectedNonce(nonce);
        }
      }
      if (!disposed) {
        // Start streaming now that frontend listener and expectedNonce are ready
        TauriApi.startPty(pane.sessionId);
      }
    }).catch((err) => {
      console.error('Failed to listen to PTY output:', err);
    });

    TauriApi.onPtyExit(pane.sessionId, () => {
      executionTracker.handleProcessExit();
      if (totalPanesRef.current > 1) {
        onCloseRef.current();
      } else {
        term.writeln('\r\n\x1b[90m[Process completed]\x1b[0m');
      }
    }).then((unlisten) => {
      if (disposed) {
        unlisten();
        return;
      }
      unlistenExit = unlisten;
    }).catch((err) => {
      console.error('Failed to listen to PTY exit:', err);
    });

    // Coalesce bursts of container resizes (e.g. sidebar/editor/file-tree animations
    // and layout switches) so fit() + resizePty fire once after the size settles.
    const refitCoalescer = createRefitCoalescer(() => {
      if (disposed || isResizingRef.current) return;
      fitTerminal();
    });
    refitCoalescerRef.current = refitCoalescer;

    const resizeObserver = new ResizeObserver((entries) => {
      // While dragging pane divider, do NOT wipe canvas or refit!
      // The CSS container smoothly clips/reveals without any flicker.
      if (isResizingRef.current) return;
      for (const entry of entries) {
        if (entry.contentRect.width > 50 && entry.contentRect.height > 40) {
          refitCoalescer.schedule();
          break;
        }
      }
    });

    resizeObserver.observe(containerRef.current);

    return () => {
      disposed = true;
      refitCoalescer.cancel();
      if (refitCoalescerRef.current === refitCoalescer) {
        refitCoalescerRef.current = null;
      }
      cancelAnimationFrame(rafId);
      clearTimeout(settleTimeout);
      clearTimeout(initialFetchTimer);
      if (ptyOutputDebounce) clearTimeout(ptyOutputDebounce);
      window.removeEventListener('focus', handleWindowFocus);
      resizeObserver.disconnect();
      onDataDisposable.dispose();
      if (unlistenOutput) unlistenOutput();
      if (unlistenExit) unlistenExit();
      if (isPtyPaused) {
        TauriApi.resumePty(pane.sessionId);
      }
      if (kittyManager) {
        kittyManager.dispose();
        kittyManagerRef.current = null;
      }
      cwdRequestSeqRef.current += 1;
      inputLineStateRef.current = createInputLineState();
      executionTrackerRef.current = null;
      oscTrackerRef.current = null;
      oscCwdObservedRef.current = false;
      oscDisposable.dispose();
      try {
        term.dispose();
      } catch (e) {
        // ignore
      }
      setTerminalInstance(null);
      if (containerRef.current) {
        containerRef.current.innerHTML = '';
      }
    };
  }, [pane.sessionId, fitTerminal, focusTerminal]);

  // Synchronize Kitty Graphics configuration updates
  useEffect(() => {
    kittyManagerRef.current?.updateConfig(config.kitty_graphics);
  }, [config.kitty_graphics]);

  // Force render graphics and refresh status when tab or pane becomes active
  useEffect(() => {
    if (isTabActive && isActivePane) {
      kittyManagerRef.current?.render();
      fetchCwdAndGitRef.current();
    }
  }, [isTabActive, isActivePane]);

  // Update theme & font & background when config changes
  useEffect(() => {
    if (!termRef.current) return;
    const currentTheme = THEMES[config.terminal.theme] || THEMES.waddle_dark;
    const isBgImage = Boolean(
      config.terminal.background_image && config.terminal.background_image !== 'none'
    );

    termRef.current.options.theme = isBgImage
      ? { ...currentTheme.terminal, background: '#00000000' }
      : currentTheme.terminal;

    termRef.current.options.fontSize = config.terminal.font_size;
    termRef.current.options.fontFamily = config.terminal.font_family;
    termRef.current.options.cursorStyle = config.terminal.cursor_style;
    termRef.current.options.cursorBlink = config.terminal.cursor_blink;
    fitTerminal();
  }, [config, fitTerminal]);

  // Re-fit and focus when becoming active or when layout changes
  useEffect(() => {
    if (termRef.current && containerRef.current && !containerRef.current.querySelector('.xterm')) {
      termRef.current.open(containerRef.current);
    }

    if (isTabActive && isActivePane) {
      refitCoalescerRef.current?.schedule();
      const timer = setTimeout(() => {
        focusTerminal();
      }, 30);
      return () => clearTimeout(timer);
    }
  }, [isTabActive, isActivePane, totalPanes, isZoomed, fitTerminal, focusTerminal]);

  // Clean single refit when pane drag resizing completes
  const prevIsResizingRef = useRef(isResizing);
  useEffect(() => {
    if (prevIsResizingRef.current && !isResizing) {
      refitCoalescerRef.current?.cancel();
      fitTerminal();
    }
    prevIsResizingRef.current = isResizing;
  }, [isResizing, fitTerminal]);

  const isSingle = totalPanes === 1 || isZoomed;

  return (
    <div
      className={`pane-item ${isSingle ? 'single' : ''} ${isActivePane ? 'active' : ''} ${slotClassName}`}
      onClick={() => {
        onFocus();
        focusTerminal();
      }}
    >
      {/* Pane Header Bar (Only visible in multi-pane mode) */}
      {!isSingle && (
        <div
          className="pane-header"
          onClick={() => {
            onFocus();
            focusTerminal();
          }}
        >
          <div className="pane-header-left">
            <span className="pane-badge">{paneIndex + 1}</span>
            <span className="pane-title-text" title={pane.cwd || pane.title}>
              {pane.title || 'bash'}
            </span>
            {pane.gitStatus?.is_repo && pane.gitStatus.branch && (
              <span className="pane-git-badge" title={`Git: ${pane.gitStatus.branch}`}>
                <GitBranch size={10} />
                <span>{pane.gitStatus.branch}</span>
              </span>
            )}
          </div>

          <div className="pane-header-actions" onClick={(e) => e.stopPropagation()}>
            <button
              className={`pane-action-btn ${isSearchOpen ? 'active' : ''}`}
              onClick={handleToggleSearch}
              title={t.terminal.search}
            >
              <Search size={11} />
            </button>
            <button
              className="pane-action-btn"
              onClick={onToggleZoom}
              title={isZoomed ? t.panes.restorePane : t.panes.zoomPane}
            >
              {isZoomed ? <Minimize2 size={11} /> : <Maximize2 size={11} />}
            </button>
            <button
              className="pane-action-btn close-btn"
              onClick={onClose}
              title={t.panes.closePane}
            >
              <X size={11} />
            </button>
          </div>
        </div>
      )}

      {/* Terminal Viewport (Always stable container for xterm) */}
      <div className="pane-terminal-viewport" style={{ position: 'relative' }}>
        {/* Floating Search Bar Widget */}
        {isSearchOpen && (
          <div
            className="terminal-search-bar"
            style={{
              position: 'absolute',
              top: '8px',
              right: '16px',
              zIndex: 30,
              display: 'flex',
              alignItems: 'center',
              gap: '6px',
              padding: '4px 8px',
              backgroundColor: 'rgba(20, 24, 35, 0.95)',
              border: '1px solid rgba(255, 255, 255, 0.15)',
              borderRadius: '6px',
              boxShadow: '0 8px 24px rgba(0, 0, 0, 0.5)',
              backdropFilter: 'blur(8px)',
            }}
            onClick={(e) => e.stopPropagation()}
          >
            <Search size={13} color="var(--accent-blue)" />
            <input
              ref={searchInputRef}
              type="text"
              className="terminal-search-input"
              placeholder={t.terminal.searchPlaceholder}
              value={searchQuery}
              onChange={(e) => {
                setSearchQuery(e.target.value);
                handleFindNext(e.target.value);
              }}
              onKeyDown={(e) => {
                if (e.key === 'Enter') {
                  e.preventDefault();
                  if (e.shiftKey) {
                    handleFindPrevious();
                  } else {
                    handleFindNext();
                  }
                } else if (e.key === 'Escape') {
                  e.preventDefault();
                  handleToggleSearch();
                }
              }}
              style={{
                background: 'transparent',
                border: 'none',
                outline: 'none',
                color: '#f8fafc',
                fontSize: '12px',
                width: '180px',
              }}
            />
            <button
              className="pane-action-btn"
              onClick={handleFindPrevious}
              title={t.terminal.prevMatch}
              style={{ padding: '2px 4px' }}
            >
              <ChevronUp size={13} />
            </button>
            <button
              className="pane-action-btn"
              onClick={() => handleFindNext()}
              title={t.terminal.nextMatch}
              style={{ padding: '2px 4px' }}
            >
              <ChevronDown size={13} />
            </button>
            <button
              className={`pane-action-btn ${caseSensitive ? 'active-filter' : ''}`}
              onClick={() => {
                const next = !caseSensitive;
                setCaseSensitive(next);
                if (searchQuery && searchAddonRef.current) {
                  searchAddonRef.current.findNext(searchQuery, {
                    caseSensitive: next,
                    regex: useRegex,
                  });
                }
              }}
              title={t.terminal.matchCase}
              style={{
                padding: '2px 5px',
                fontSize: '10px',
                fontWeight: 'bold',
                color: caseSensitive ? 'var(--accent-blue)' : '#94a3b8',
              }}
            >
              Aa
            </button>
            <button
              className={`pane-action-btn ${useRegex ? 'active-filter' : ''}`}
              onClick={() => {
                const next = !useRegex;
                setUseRegex(next);
                if (searchQuery && searchAddonRef.current) {
                  searchAddonRef.current.findNext(searchQuery, {
                    caseSensitive,
                    regex: next,
                  });
                }
              }}
              title={t.terminal.useRegex}
              style={{
                padding: '2px 5px',
                fontSize: '10px',
                fontWeight: 'bold',
                color: useRegex ? 'var(--accent-blue)' : '#94a3b8',
              }}
            >
              .*
            </button>
            <button
              className="pane-action-btn close-btn"
              onClick={handleToggleSearch}
              title={t.terminal.closeSearch}
              style={{ padding: '2px 4px' }}
            >
              <X size={12} />
            </button>
          </div>
        )}

        <div
          ref={containerRef}
          id={`terminal-pane-${pane.id}`}
          onContextMenu={(e) => {
            e.preventDefault();
            setTerminalContextMenuPos(null);
            setTerminalContextMenu({ x: e.clientX, y: e.clientY });
          }}
          style={{
            width: '100%',
            height: '100%',
            position: 'relative',
            overflow: 'hidden',
          }}
        />

        {/* Overlay Scrollbar */}
        <TerminalOverlayScrollbar term={terminalInstance} />

        {/* Terminal Context Menu */}
        {terminalContextMenu &&
          createPortal(
            <div
              ref={terminalContextMenuRef}
              className="filetree-context-menu"
              style={{
                position: 'fixed',
                left: `${terminalContextMenuPos ? terminalContextMenuPos.left : terminalContextMenu.x}px`,
                top: `${terminalContextMenuPos ? terminalContextMenuPos.top : terminalContextMenu.y}px`,
                visibility: terminalContextMenuPos ? 'visible' : 'hidden',
                zIndex: 10000,
              }}
            >
              <div className="context-menu-header">
                Terminal ({pane.title || 'bash'})
              </div>
              <button
                className="context-menu-item"
                disabled={!termRef.current || !termRef.current.hasSelection()}
                onClick={() => {
                  handleTerminalCopy();
                  setTerminalContextMenu(null);
                }}
              >
                <Copy size={13} />
                <span>Copy</span>
                <span className="context-menu-shortcut">Ctrl+Shift+C</span>
              </button>
              <button
                className="context-menu-item"
                onClick={() => {
                  handleTerminalPaste();
                  setTerminalContextMenu(null);
                }}
              >
                <Clipboard size={13} />
                <span>Paste</span>
                <span className="context-menu-shortcut">Ctrl+V</span>
              </button>
              <div className="context-menu-sep" />
              <button
                className="context-menu-item"
                onClick={() => {
                  handleTerminalSelectAll();
                  setTerminalContextMenu(null);
                }}
              >
                <CheckSquare size={13} />
                <span>Select All</span>
                <span className="context-menu-shortcut">Ctrl+Shift+A</span>
              </button>
              <button
                className="context-menu-item"
                onClick={() => {
                  handleTerminalClear();
                  setTerminalContextMenu(null);
                }}
              >
                <Trash2 size={13} />
                <span>Clear Terminal</span>
              </button>
            </div>,
            document.body
          )}
      </div>
    </div>
  );
};
