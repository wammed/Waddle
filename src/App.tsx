import React, { useState, useEffect, useCallback, useRef } from 'react';
import { TitleBar } from './components/TitleBar';
import { TerminalPane } from './components/TerminalPane';
import { StatusBar } from './components/StatusBar';
import { AiErrorBanner } from './components/AiErrorBanner';
import { AiSidebar, ChatModeRequest, CopilotTab } from './components/AiSidebar';
import type { ChatMode } from './components/CommandSuggestionCard';
import { EditorPane } from './components/EditorPane';
import { FileTreeSidebar } from './components/FileTreeSidebar';
import { GitQuickPopover } from './components/GitQuickPopover';
import { GitDiffModal } from './components/GitDiffModal';
import { SettingsModal } from './components/SettingsModal';
import { RichPreviewModal } from './components/RichPreviewModal';
import { ErrorBoundary } from './components/ErrorBoundary';
import { AppConfig, ExecutionRecord, SystemInfo, TerminalContext, WatchdogAlert } from './types';
import { TauriApi } from './services/tauriApi';
import { isWatchdogAutoAnalyzeEnabled, isWatchdogEnabled } from './services/watchdogService';
import { aiConnectionStore, useAiConnectionStatus } from './services/aiConnectionStatus';
import { migrateLegacySessionHistoryToSqlite } from './services/sessionHistory';
import {
  recordPendingInsert,
  resolveExecutePayload,
  type PendingInsert,
} from './services/pendingInsert';
import { THEMES, hexToRgbString } from './theme';
import { convertFileSrc } from '@tauri-apps/api/core';
import waddleWallpaper from './assets/waddle-wallpaper.png';
import { I18nProvider, translations } from './i18n';
import { useTerminalTabs } from './hooks/useTerminalTabs';
import {
  useGlobalShortcuts,
  computeDockShortcutToggle,
  focusActiveTerminalPane,
} from './hooks/useGlobalShortcuts';

const DEFAULT_CONFIG: AppConfig = {
  general: {
    language: 'en-US',
  },
  ai: {
    provider: 'ollama',
    ollama_endpoint: 'http://127.0.0.1:11434',
    ollama_model: 'llama3.2',
    openai_compat_endpoint: 'http://127.0.0.1:1234/v1',
    openai_compat_model: '',
    temperature: 0.2,
    agent_reset_approvals_on_run_start: true,
    agent_allow_file_creation: false,
    agent_allow_tee: false,
    pipeline_allow_file_creation: false,
    pipeline_allow_tee: false,
  },
  terminal: {
    font_family: "'JetBrainsMono Nerd Font', 'JetBrains Mono', 'Symbols Nerd Font Mono', monospace",
    font_size: 14,
    theme: 'waddle_dark',
    cursor_style: 'block',
    cursor_blink: true,
    opacity: 0.95,
    scrollback: 10000,
    background_image: 'preset_cyberpunk',
    background_opacity: 0.85,
    background_blur: 0,
    watchdog_enabled: true,
    watchdog_auto_analyze: true,
    shell_integration: 'auto',
  },
  git: {
    enabled: true,
    restrict_to_github: true,
  },
  history: {
    retention_days: 30,
    max_size_mb: 50,
    max_records: 10000,
  },
};

const getCachedConfig = (): AppConfig => {
  if (typeof window !== 'undefined' && window.localStorage) {
    try {
      const cached = localStorage.getItem('waddle_config_cache');
      if (cached) {
        return JSON.parse(cached);
      }
    } catch {}
  }
  return DEFAULT_CONFIG;
};

const AI_CHECK_CLIENT = {
  checkConnection: (backend: AppConfig['ai']['provider'], endpoint: string) =>
    TauriApi.aiBackendCheckConnection(backend, endpoint),
  getAuthStatus: (backend: AppConfig['ai']['provider']) => TauriApi.aiBackendGetAuthStatus(backend),
};

export function App() {
  const [config, setConfig] = useState<AppConfig>(getCachedConfig);
  const [systemInfo, setSystemInfo] = useState<SystemInfo | null>(null);
  const { snapshot: aiConnectionStatus, checkConnection: handleCheckAiConnection } =
    useAiConnectionStatus(config.ai, AI_CHECK_CLIENT);

  const handleUpdateConfig = useCallback((newConfig: AppConfig) => {
    aiConnectionStore.syncConfig(newConfig.ai);
    setConfig((prev) => {
      if (JSON.stringify(prev) === JSON.stringify(newConfig)) {
        return prev;
      }
      return newConfig;
    });
    try {
      localStorage.setItem('waddle_config_cache', JSON.stringify(newConfig));
    } catch {}
  }, []);

  // Modals and panels
  const [isAiSidebarOpen, setIsAiSidebarOpen] = useState(false);
  const prevIsAiSidebarOpenRef = useRef(false);
  useEffect(() => {
    if (prevIsAiSidebarOpenRef.current && !isAiSidebarOpen) {
      if (typeof requestAnimationFrame === 'function') {
        const rafId = requestAnimationFrame(() => focusActiveTerminalPane());
        prevIsAiSidebarOpenRef.current = isAiSidebarOpen;
        return () => cancelAnimationFrame(rafId);
      }
      focusActiveTerminalPane();
    }
    prevIsAiSidebarOpenRef.current = isAiSidebarOpen;
  }, [isAiSidebarOpen]);
  const [isEditorOpen, setIsEditorOpen] = useState(false);
  const [isSettingsOpen, setIsSettingsOpen] = useState(false);
  const [isFileTreeOpen, setIsFileTreeOpen] = useState(true);
  const [targetEditorFile, setTargetEditorFile] = useState<string | null>(null);
  const [targetEditorLine, setTargetEditorLine] = useState<number | null>(null);
  const [targetEditorSeq, setTargetEditorSeq] = useState(0);

  const handleOpenFileInEditor = useCallback((filePath: string, line?: number) => {
    setTargetEditorFile(filePath);
    setTargetEditorLine(line ?? null);
    setTargetEditorSeq((prev) => prev + 1);
    setIsEditorOpen(true);
  }, []);

  // Waddle Dock active tab, chat mode & Rich Preview modal
  const [copilotTab, setCopilotTab] = useState<CopilotTab>('chat');
  const [dockChatMode, setDockChatMode] = useState<ChatMode>('chat');
  const [chatModeRequest, setChatModeRequest] = useState<ChatModeRequest | null>(null);
  const [richPreviewState, setRichPreviewState] = useState<{
    isOpen: boolean;
    filePath: string;
    fileName: string;
    content: string;
  }>({
    isOpen: false,
    filePath: '',
    fileName: '',
    content: '',
  });

  const handleCloseSettings = useCallback(() => setIsSettingsOpen(false), []);
  const handleOpenHistoryTab = useCallback(() => {
    const next = computeDockShortcutToggle(isAiSidebarOpen, copilotTab, dockChatMode, 'history');
    if (next.action === 'close') {
      setIsAiSidebarOpen(false);
    } else {
      setCopilotTab(next.tab);
      setIsAiSidebarOpen(true);
    }
  }, [isAiSidebarOpen, copilotTab, dockChatMode]);
  const handleOpenCommandTab = useCallback(() => {
    const next = computeDockShortcutToggle(isAiSidebarOpen, copilotTab, dockChatMode, 'command');
    if (next.action === 'close') {
      setIsAiSidebarOpen(false);
    } else {
      setCopilotTab(next.tab);
      setDockChatMode('command');
      setChatModeRequest((prev) => ({ mode: 'command', seq: (prev?.seq ?? 0) + 1 }));
      setIsAiSidebarOpen(true);
    }
  }, [isAiSidebarOpen, copilotTab, dockChatMode]);
  const handleOpenPipelineTab = useCallback(() => {
    const next = computeDockShortcutToggle(isAiSidebarOpen, copilotTab, dockChatMode, 'pipeline');
    if (next.action === 'close') {
      setIsAiSidebarOpen(false);
    } else {
      setCopilotTab(next.tab);
      setIsAiSidebarOpen(true);
    }
  }, [isAiSidebarOpen, copilotTab, dockChatMode]);
  const handleCloseRichPreview = useCallback(() => setRichPreviewState((prev) => ({ ...prev, isOpen: false })), []);

  const handleRichPreview = useCallback(async (filePath: string, fileName: string, content?: string) => {
    let fileContent = content;
    if (fileContent === undefined) {
      try {
        fileContent = await TauriApi.readFile(filePath);
      } catch (e) {
        const rawLang = config.general?.language;
        const lang = rawLang && rawLang in translations ? rawLang : 'en-US';
        fileContent = translations[lang].richPreview.readFailed(String(e));
      }
    }
    setRichPreviewState({
      isOpen: true,
      filePath,
      fileName,
      content: fileContent,
    });
  }, [config.general?.language]);

  // Git Popover and Diff Modal
  const [isGitPopoverOpen, setIsGitPopoverOpen] = useState(false);
  const [diffModalState, setDiffModalState] = useState<{
    isOpen: boolean;
    filePath: string;
    isStaged: boolean;
  }>({
    isOpen: false,
    filePath: '',
    isStaged: false,
  });

  // Active Watchdog fatal alert
  const [watchdogAlert, setWatchdogAlert] = useState<WatchdogAlert | null>(null);

  const isConfigInitRef = useRef(false);

  // Terminal tabs management hook
  const {
    tabs,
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
  } = useTerminalTabs({ isFileTreeOpen });

  // Workspace reset key to reinitialize file tree and workspace state
  const [workspaceKey, setWorkspaceKey] = useState(0);

  // Full workspace refresh handler
  const handleFullWorkspaceRefresh = useCallback(async () => {
    // 1. Close open editor & reset target file
    setIsEditorOpen(false);
    setTargetEditorFile(null);
    setTargetEditorLine(null);

    // 2. Close Waddle Dock, git popovers and diff modal
    setIsAiSidebarOpen(false);
    setIsGitPopoverOpen(false);
    setDiffModalState({
      isOpen: false,
      filePath: '',
      isStaged: false,
    });
    setWatchdogAlert(null);

    // 3. Increment workspaceKey to re-mount and reset FileTreeSidebar cache & state
    setWorkspaceKey((prev) => prev + 1);

    // 4. Run tabs/panes/pty reset
    await handleRefreshAll();
  }, [handleRefreshAll]);

  // Git status refresh handler
  const handleRefreshGitStatus = useCallback(async () => {
    if (config.git?.enabled === false) return;
    const targetPane = activePane || activeTab?.panes[0];
    const cwd = targetPane?.cwd || activeTab?.cwd;
    if (!cwd || !targetPane || !activeTabId) return;
    try {
      const gitStatus = await TauriApi.getGitStatus(cwd);
      updatePane(activeTabId, targetPane.id, { gitStatus });
    } catch {
      // ignore
    }
  }, [activePane, activeTab, activeTabId, updatePane, config.git?.enabled]);

  // Global Keyboard Shortcuts hook
  useGlobalShortcuts({
    activeTab,
    activePane,
    activeTabId,
    handleClosePane,
    handleApplyLayout,
    handleDirectionalFocus,
    handleSwapPanes,
    handleToggleZoomPane,
    createNewTab,
    closeTab,
    onOpenCommandTab: handleOpenCommandTab,
    onOpenPipelineTab: handleOpenPipelineTab,
    setIsEditorOpen,
    setIsFileTreeOpen,
    setIsSettingsOpen,
    onOpenHistoryTab: handleOpenHistoryTab,
  });

  // Apply Theme CSS variables
  useEffect(() => {
    const activeTheme = THEMES[config.terminal.theme] || THEMES.waddle_dark;
    const root = document.documentElement;
    root.style.setProperty('--bg-main', activeTheme.ui.bg);
    root.style.setProperty('--bg-secondary', activeTheme.ui.bgSecondary);
    root.style.setProperty('--bg-tertiary', activeTheme.ui.bgTertiary);
    root.style.setProperty('--bg-card', activeTheme.ui.cardBg);
    root.style.setProperty('--fg-main', activeTheme.ui.fg);
    root.style.setProperty('--fg-muted', activeTheme.ui.fgMuted);
    root.style.setProperty('--accent', activeTheme.ui.accent);
    root.style.setProperty('--accent-glow', activeTheme.ui.accentGlow);
    root.style.setProperty('--border', activeTheme.ui.border);

    // Synchronize dynamic RGB and active accents for intense neon aura across the whole window
    const rgb = activeTheme.accentRgb || hexToRgbString(activeTheme.ui.accent);
    root.style.setProperty('--accent-rgb', rgb);
    root.style.setProperty('--border-active', `rgba(${rgb}, 0.5)`);
    root.style.setProperty('--accent-blue', activeTheme.ui.accent);
  }, [config.terminal.theme]);

  // Initial load for config and system info
  useEffect(() => {
    if (isConfigInitRef.current) return;
    isConfigInitRef.current = true;

    const init = async () => {
      try {
        const [loadedConfig, sysInfo] = await Promise.all([
          TauriApi.getConfig(),
          TauriApi.getSystemInfo(),
        ]);
        handleUpdateConfig(loadedConfig);
        setSystemInfo(sysInfo);
        void migrateLegacySessionHistoryToSqlite().catch(() => {});
      } catch (err) {
        console.warn('Init fetch failed:', err);
      }
    };

    init();
  }, [handleUpdateConfig]);

  // Context for AI
  const currentAiContext: TerminalContext = {
    os: systemInfo?.os || 'Linux',
    shell: activePane?.title || activeTab?.title || systemInfo?.default_shell || '/bin/bash',
    cwd: activePane?.cwd || activeTab?.cwd || '/home/user',
    git_branch: activePane?.gitStatus.branch || activeTab?.gitStatus.branch,
    recent_command: activePane?.lastCommand || activeTab?.lastCommand,
    recent_output: activePane?.lastOutput || activeTab?.lastOutput,
    language: config.general?.language || 'en-US',
  };

  const pendingInsertRef = useRef<PendingInsert | null>(null);

  // Commands to PTY
  const handleInsertCommand = (command: string) => {
    const targetSessionId = activePane?.sessionId || activeTab?.sessionId;
    if (targetSessionId) {
      pendingInsertRef.current = recordPendingInsert(targetSessionId, command);
      TauriApi.writePty(targetSessionId, command);
    }
  };

  const handleExecuteCommand = (command: string, confirmed?: boolean) => {
    const targetSessionId = activePane?.sessionId || activeTab?.sessionId;
    if (targetSessionId) {
      const { payload, nextPendingInsert } = resolveExecutePayload(
        pendingInsertRef.current,
        targetSessionId,
        command
      );
      pendingInsertRef.current = nextPendingInsert;
      TauriApi.writePty(targetSessionId, payload, confirmed).catch((err) => {
        console.error('PTY command execution error:', err);
      });
    }
  };

  // Clear active Watchdog banner immediately if Watchdog is disabled in settings
  useEffect(() => {
    if (!isWatchdogEnabled(config.terminal)) {
      setWatchdogAlert(null);
    }
  }, [config.terminal]);

  const handleWatchdogAlert = useCallback(
    (alert: WatchdogAlert) => {
      if (!isWatchdogEnabled(config.terminal)) {
        return;
      }
      setWatchdogAlert(alert);
    },
    [config.terminal]
  );

  // Explicit user-triggered Watchdog diagnosis entrypoint (Step 5.5 / Phase 8 hook)
  const handleExplicitWatchdogDiagnose = useCallback(
    async (record: ExecutionRecord, userNote?: string) => {
      if (!isWatchdogEnabled(config.terminal)) {
        return;
      }
      const res = await TauriApi.watchdogRunDiagnosis({
        record,
        trigger: 'explicit_user_request',
        cwd: record.cwd || currentAiContext.cwd,
        shell: currentAiContext.shell,
        userNote,
      });
      setWatchdogAlert({
        clusterId: res.status === 'succeeded' ? res.report.cluster_id : res.failure.cluster_id,
        command: record.masked_command || record.command || 'command',
        output: record.output,
        exitCode: record.exit_code ?? null,
        trigger: 'explicit_user_request',
        record,
        initialResult: res,
      });
    },
    [config.terminal, currentAiContext.cwd, currentAiContext.shell]
  );

  useEffect(() => {
    const handler = (event: Event) => {
      const detail = (event as CustomEvent<{ record?: ExecutionRecord; userNote?: string }>).detail;
      if (detail?.record) {
        void handleExplicitWatchdogDiagnose(detail.record, detail.userNote);
      }
    };
    window.addEventListener('waddle-watchdog-diagnose', handler);
    return () => window.removeEventListener('waddle-watchdog-diagnose', handler);
  }, [handleExplicitWatchdogDiagnose]);

  const wallpaperUrl = React.useMemo(() => {
    const bgImage = config.terminal.background_image;
    if (!bgImage || bgImage === 'none') return null;
    if (bgImage === 'preset_cyberpunk' || bgImage === 'preset_official') return waddleWallpaper;
    if (
      bgImage.startsWith('http://') ||
      bgImage.startsWith('https://') ||
      bgImage.startsWith('data:')
    ) {
      return bgImage;
    }
    // Local filesystem path: convert via Tauri asset protocol
    try {
      return convertFileSrc(bgImage);
    } catch {
      return bgImage;
    }
  }, [config.terminal.background_image]);

  return (
    <I18nProvider language={config.general?.language || 'en-US'}>
      <div className="app-container">
        {/* Top Titlebar / Tab Bar */}
        <TitleBar
          tabs={tabs}
          activeTabId={activeTabId}
          currentLayout={activeTab?.layout || 'single'}
          onSelectTab={setActiveTabId}
          onCloseTab={closeTab}
          onNewTab={createNewTab}
          onSelectLayout={handleApplyLayout}
          onToggleEditor={() => setIsEditorOpen((prev) => !prev)}
          onToggleAiSidebar={() => setIsAiSidebarOpen((prev) => !prev)}
          onToggleFileTree={() => setIsFileTreeOpen((prev) => !prev)}
          onOpenSettings={() => setIsSettingsOpen(true)}
          onRefreshAll={handleFullWorkspaceRefresh}
          isEditorOpen={isEditorOpen}
          isAiSidebarOpen={isAiSidebarOpen}
          isFileTreeOpen={isFileTreeOpen}
        />

        {/* Main Workspace */}
        <main className="main-content">
          {/* Left File Tree Sidebar */}
          <FileTreeSidebar
            key={workspaceKey}
            isOpen={isFileTreeOpen}
            onClose={() => setIsFileTreeOpen(false)}
            cwd={activePane?.cwd || activeTab?.cwd || '/'}
            gitStatus={
              config.git?.enabled !== false
                ? activePane?.gitStatus || activeTab?.gitStatus
                : undefined
            }
            onOpenFile={(filePath) => {
              handleOpenFileInEditor(filePath);
            }}
            onInsertToTerminal={handleInsertCommand}
            onOpenDiff={(filePath, isStaged) => {
              setDiffModalState({ isOpen: true, filePath, isStaged });
            }}
            onRichPreview={(filePath, fileName) => handleRichPreview(filePath, fileName)}
          />

          {/* Central Terminal / Editor Area */}
          <section className="terminal-area" style={{ position: 'relative', overflow: 'hidden' }}>
            {/* Wallpaper Layer */}
            {wallpaperUrl && (
              <div
                className="terminal-wallpaper-layer"
                style={{
                  opacity: `var(--live-wallpaper-opacity, ${config.terminal.background_opacity ?? 0.85})`,
                }}
              >
                <img
                  src={wallpaperUrl}
                  alt=""
                  decoding="async"
                  loading="eager"
                  style={{
                    position: 'absolute',
                    inset: '-20px',
                    width: 'calc(100% + 40px)',
                    height: 'calc(100% + 40px)',
                    objectFit: 'cover',
                    filter: `blur(var(--live-wallpaper-blur, ${Math.min(config.terminal.background_blur ?? 0, 10)}px))`,
                    transform: 'translate3d(0, 0, 0)',
                    pointerEvents: 'none',
                    userSelect: 'none',
                  }}
                />
              </div>
            )}

            {/* Dark Contrast Overlay for Terminal Text Readability */}
            {wallpaperUrl && (
              <div
                style={{
                  position: 'absolute',
                  inset: 0,
                  backgroundColor: `rgba(10, 14, 22, var(--live-wallpaper-contrast-opacity, ${Math.max(
                    0.2,
                    1 - (config.terminal.background_opacity ?? 0.85)
                  )}))`,
                  pointerEvents: 'none',
                  zIndex: 0,
                }}
              />
            )}

            {paneError && (() => {
              const rawLang = config.general?.language;
              const lang = rawLang && rawLang in translations ? rawLang : 'en-US';
              const paneStrings = translations[lang].panes;
              const message =
                paneError.kind === 'layout_partial_failure'
                  ? paneStrings.layoutPartialFailure(
                      paneError.created ?? 0,
                      paneError.requested ?? 0,
                      paneError.detail
                    )
                  : paneStrings.createPtyFailed(paneError.detail);
              return (
                <div
                  data-testid="pane-error-banner"
                  role="alert"
                  style={{
                    position: 'relative',
                    zIndex: 20,
                    padding: '6px 12px',
                    borderBottom: '1px solid rgba(244, 63, 94, 0.45)',
                    background: 'rgba(127, 29, 29, 0.85)',
                    color: '#fee2e2',
                    display: 'flex',
                    alignItems: 'center',
                    justifyContent: 'space-between',
                    gap: '12px',
                    fontSize: '12px',
                  }}
                >
                  <span>{message}</span>
                  <button
                    type="button"
                    onClick={dismissPaneError}
                    style={{
                      background: 'transparent',
                      border: '1px solid rgba(254, 226, 226, 0.35)',
                      color: '#fee2e2',
                      borderRadius: '4px',
                      padding: '2px 8px',
                      fontSize: '11px',
                      cursor: 'pointer',
                      flexShrink: 0,
                    }}
                  >
                    {paneStrings.dismissError}
                  </button>
                </div>
              );
            })()}

            {watchdogAlert && isWatchdogEnabled(config.terminal) && (
              <AiErrorBanner
                alert={watchdogAlert}
                context={currentAiContext}
                autoAnalyze={isWatchdogAutoAnalyzeEnabled(config.terminal)}
                onDismiss={() => setWatchdogAlert(null)}
                onInsertCommand={handleInsertCommand}
                onExecuteCommand={handleExecuteCommand}
              />
            )}

            {tabs.map((tab) => (
              <ErrorBoundary key={tab.id}>
                <TerminalPane
                  tab={tab}
                  config={config}
                  isActive={tab.id === activeTabId}
                  localHostname={systemInfo?.hostname ?? null}
                  onSelectPane={handleSelectPane}
                  onClosePane={handleClosePane}
                  onToggleZoomPane={handleToggleZoomPane}
                  onUpdatePane={updatePane}
                  onWatchdogAlert={handleWatchdogAlert}
                  onUpdateSplitRatios={handleUpdateSplitRatios}
                />
              </ErrorBoundary>
            ))}
          </section>

          {/* Floating / Embedded Text Editor Pane */}
          <EditorPane
            isOpen={isEditorOpen}
            onClose={() => {
              setIsEditorOpen(false);
              setTargetEditorFile(null);
              setTargetEditorLine(null);
            }}
            cwd={activePane?.cwd || activeTab?.cwd || '/'}
            config={config}
            context={currentAiContext}
            onExecuteInTerminal={handleExecuteCommand}
            onInsertInTerminal={handleInsertCommand}
            targetFilePath={targetEditorFile}
            targetLine={targetEditorLine}
            targetOpenSeq={targetEditorSeq}
            onRichPreview={handleRichPreview}
          />

          {/* AI Sidebar (Copilot — 430px 4-tab layout per D-A4) */}
          <AiSidebar
            isOpen={isAiSidebarOpen}
            onClose={() => setIsAiSidebarOpen(false)}
            context={currentAiContext}
            onInsertCommand={handleInsertCommand}
            onExecuteCommand={handleExecuteCommand}
            activeTab={copilotTab}
            onTabChange={setCopilotTab}
            chatModeRequest={chatModeRequest}
            onChatModeChange={setDockChatMode}
            activeSessionId={(activePane || activeTab?.panes[0])?.sessionId}
            activePaneId={(activePane || activeTab?.panes[0])?.id}
            onDiagnoseRecord={handleExplicitWatchdogDiagnose}
            onOpenFile={handleOpenFileInEditor}
            aiConfig={config.ai}
          />
        </main>

      {/* Status Bar */}
      <StatusBar
        cwd={activePane?.cwd || activeTab?.cwd || ''}
        gitStatus={
          activePane?.gitStatus ||
          activeTab?.gitStatus || {
            is_repo: false,
            modified_count: 0,
            untracked_count: 0,
          }
        }
        config={config}
        systemInfo={systemInfo}
        shellIntegration={activePane?.shellIntegration}
        onOpenAiCommand={handleOpenCommandTab}
        onOpenSettings={() => setIsSettingsOpen(true)}
        onToggleGitPopover={() => setIsGitPopoverOpen((prev) => !prev)}
        isGitPopoverOpen={isGitPopoverOpen}
        isAiActive={isAiSidebarOpen}
        aiConnectionStatus={aiConnectionStatus}
        onCheckAiConnection={handleCheckAiConnection}
      />

      {/* Git Quick Popover */}
      {isGitPopoverOpen && config.git?.enabled !== false && (
        <GitQuickPopover
          isOpen={isGitPopoverOpen}
          onClose={() => setIsGitPopoverOpen(false)}
          repoPath={activePane?.cwd || activeTab?.cwd || ''}
          gitStatus={
            activePane?.gitStatus ||
            activeTab?.gitStatus || {
              is_repo: false,
              modified_count: 0,
              untracked_count: 0,
            }
          }
          onRefreshGit={handleRefreshGitStatus}
          onOpenDiff={(filePath, isStaged) => {
            setDiffModalState({ isOpen: true, filePath, isStaged });
          }}
        />
      )}

      {/* Git Diff Modal */}
      {diffModalState.isOpen && (
        <GitDiffModal
          isOpen={diffModalState.isOpen}
          onClose={() =>
            setDiffModalState({ isOpen: false, filePath: '', isStaged: false })
          }
          repoPath={activePane?.cwd || activeTab?.cwd || ''}
          filePath={diffModalState.filePath}
          isStaged={diffModalState.isStaged}
          onFileChanged={handleRefreshGitStatus}
        />
      )}

      {/* Settings Modal */}
      {isSettingsOpen && (
        <SettingsModal
          isOpen={isSettingsOpen}
          onClose={handleCloseSettings}
          config={config}
          onSaveConfig={handleUpdateConfig}
        />
      )}

      {/* Rich Preview Modal (Markdown / CSV / JSON) */}
      {richPreviewState.isOpen && (
        <RichPreviewModal
          isOpen={richPreviewState.isOpen}
          onClose={handleCloseRichPreview}
          filePath={richPreviewState.filePath}
          fileName={richPreviewState.fileName}
          content={richPreviewState.content}
        />
      )}
      </div>
    </I18nProvider>
  );
}

export default App;
