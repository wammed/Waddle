import { Language } from '../types';

export interface Translations {
  common: {
    cancel: string;
    save: string;
    saving: string;
    saved: string;
    close: string;
    delete: string;
    create: string;
    clear: string;
    loading: string;
    retry: string;
    error: string;
    browse: string;
    copy: string;
    copied: string;
    run: string;
    insert: string;
    insertTooltip: string;
  };
  titleBar: {
    files: string;
    filesTooltip: string;
    layout: string;
    layoutTooltip: string;
    editor: string;
    editorTooltip: string;
    copilot: string;
    copilotTooltip: string;
    settings: string;
    settingsTooltip: string;
    newTabTooltip: string;
    closeTabTooltip: string;
    refreshAll: string;
    refreshAllTooltip: string;
    testPlan: string;
    testPlanTooltip: string;
    refreshModalTitle: string;
    refreshModalDesc: string;
    refreshModalBulletTabs: string;
    refreshModalBulletProcess: string;
    refreshModalBulletStorage: string;
    refreshModalBulletCwd: string;
    refreshModalWarning: string;
    refreshModalConfirm: string;
    refreshModalCancel: string;
  };
  panes: {
    layoutSelectorTitle: string;
    single: string;
    split2H: string;
    split2V: string;
    split3LeftMain: string;
    split3TopMain: string;
    split3H: string;
    split3V: string;
    grid4: string;
    split4LeftMain: string;
    split4H: string;
    paneCount1: string;
    paneCount2: string;
    paneCount3: string;
    paneCount4: string;
    zoomPane: string;
    restorePane: string;
    closePane: string;
    activePaneBadge: string;
    toggle4Split: string;
    createPtyFailed: (detail: string) => string;
    layoutPartialFailure: (created: number, requested: number, detail: string) => string;
    dismissError: string;
  };
  fileTree: {
    title: string;
    newFile: string;
    newFolder: string;
    showHidden: string;
    hideHidden: string;
    refresh: string;
    collapseAll: string;
    closeSidebar: string;
    searchPlaceholder: string;
    newFilePlaceholder: string;
    newFolderPlaceholder: string;
    openInEditor: string;
    insertPath: string;
    deleteConfirm: (type: string, name: string) => string;
    folderType: string;
    fileType: string;
    emptyFolder: string;
    noMatchingFiles: string;
    createFailed: string;
    deleteFailed: string;
    noDirectory: string;
    rename: string;
    renamePlaceholder: string;
    renameFailed: string;
    revealInFileManager: string;
    copyRelativePath: string;
    copyAbsolutePath: string;
    loadMore: (remaining: number) => string;
    richPreview: string;
    rootLabel: string;
  };
  editor: {
    title: string;
    aiEdit: string;
    aiEditTooltip: string;
    runTooltip: string;
    saveTooltip: string;
    closeTooltip: string;
    pathPlaceholder: string;
    selectPlaceholder: string;
    textareaPlaceholder: string;
    reloadFilesTooltip: string;
    openFailed: string;
    aiModalTitle: string;
    aiPromptPlaceholder: string;
    applyAiEdit: string;
    aiGenerateProposal: string;
    aiBackToPrompt: string;
    aiProposalPreviewLabel: string;
    aiGenerationModeLabel: string;
    aiModeInsert: string;
    aiModeFullFile: string;
    aiTargetLabel: string;
    aiTargetSelectionBadge: (chars: number) => string;
    aiTargetCursor: string;
    aiTargetAppend: string;
    aiTargetFullFile: string;
    aiReplaceFullFileWarning: string;
    readOnlyBadge: string;
    readOnlyTooltip: string;
    find: string;
    replace: string;
    replaceAll: string;
    findPlaceholder: string;
    replacePlaceholder: string;
    matchCase: string;
    previousMatch: string;
    nextMatch: string;
    closeSearch: string;
    noMatches: string;
    maxTabsExceeded: string;
    maxTabsTitle: string;
    unsavedTitle: string;
    unsavedMessage: string;
    confirmCloseAllDirtyMessage: string;
    discardAndClose: string;
    relativeSecondsAgo: (count: number) => string;
    relativeMinutesAgo: (count: number) => string;
    relativeHoursAgo: (count: number) => string;
    relativeDaysAgo: (count: number) => string;
    recoveryRestoredToast: string;
    replacedCountToast: (count: number) => string;
    selectionCopiedToast: string;
    selectionCutToast: string;
    unsavedChangesTooltip: string;
    symlinkTooltip: string;
    richPreviewTooltip: string;
    previewLabel: string;
    noTabsOpen: string;
    createNewFile: string;
    contextCut: string;
    contextCopy: string;
    contextPaste: string;
    contextSelectAll: string;
    contextRunInTerminal: string;
    recoveryTitle: string;
    recoveryMessage: string;
    restoreBackup: string;
    discardBackup: string;
    newTab: string;
    closeTab: string;
    secretsDetected: (count: number) => string;
    maskSecretsTooltip: string;
    unmaskSecretsTooltip: string;
    secretMaskOn: string;
    secretMaskOff: string;
    secretMaskProtected: string;
    secretMaskExposed: string;
    restoreBtn: (count: number) => string;
    backupHistoryTitle: string;
    backupHistorySubtitle: string;
    latestBadge: string;
    restoreAction: string;
    restoreSuccessToast: (timeStr: string) => string;
    noBackups: string;
  };
  aiCommand: {
    promptPlaceholder: string;
    generate: string;
    dangerous: string;
    dangerousTooltip: string;
    alternatives: string;
    insertBtn: string;
    insertTooltip: string;
    runBtn: string;
  };
  copilot: {
    title: string;
    contextBadge: string;
    promptPlaceholder: string;
    welcomeMessage: string;
    exportChat: string;
    exportMarkdown: string;
    exportJson: string;
    recentError: string;
    askFixBtn: string;
    askFixPrompt: (command: string, errSnippet: string) => string;
    openInEditor: (target: string) => string;
    commandMode: {
      modeToggleLabel: string;
      chatLabel: string;
      commandLabel: string;
      resultTitle: string;
      errorPrefix: string;
    };
    tabs: {
      chat: string;
      agent: string;
      history: string;
      pipeline: string;
    };
    agentTab: {
      title: string;
      description: string;
      statusBadge: string;
      refresh: string;
      emptyState: string;
      strictPolicyHint: string;
      phase6UnexecutedBadge: string;
      approveStepBtn: string;
      denyStepBtn: string;
      approvingBtn: string;
      denyingBtn: string;
      commandLabel: string;
      reasonLabel: string;
      sideEffectsLabel: string;
      artifactsLabel: string;
      cwdLabel: string;
      expiresInLabel: string;
      expiredLabel: string;
      ticketNoReuseHint: string;
      blockedNoApproveHint: string;
      ruleLabel: string;
      permanentBlockBadge: string;
      v1BlockBadge: string;
      teeAppendTitle: string;
      teeAppendSizeLabel: (bytes: number) => string;
      teeOverwriteWarning: (paths: string) => string;
      teeOverwriteSizeLabel: (bytes: number) => string;
      teeOverwriteAckLabel: string;
      fileCreationFlagLabel: string;
      teeFlagLabel: string;
      flagOn: string;
      flagOff: string;
      stateLabels: {
        pending: string;
        approved_not_executed: string;
        consumed: string;
        denied: string;
        timed_out: string;
      };
    };
    agentRun: {
      title: string;
      description: string;
      requestPlaceholder: string;
      startBtn: string;
      startingBtn: string;
      generatingTitle: string;
      generatingCancelHint: string;
      refreshBtn: string;
      resumeBtn: string;
      resumingBtn: string;
      cancelBtn: string;
      cancellingBtn: string;
      cancelRequestedBadge: string;
      approvalGuideHint: string;
      deferredBadge: string;
      sessionLockedBadge: string;
      goalLabel: string;
      progressLabel: (executed: number, total: number) => string;
      stepLimitNotice: (planned: number, maxSteps: number) => string;
      replansLabel: (count: number) => string;
      revisionLabel: (rev: number) => string;
      stepsTitle: string;
      noStepsYet: string;
      noOutput: string;
      resultTitle: string;
      reasonLabel: string;
      errorLabel: string;
      summarizeBtn: string;
      summarizingBtn: string;
      summaryTitle: string;
      summaryAuxiliaryNote: string;
      summaryFailed: string;
      exportBtn: string;
      exportingBtn: string;
      exportSaved: (path: string) => string;
      exportFailed: string;
      stateLabels: {
        created: string;
        planning: string;
        awaiting_approval: string;
        running: string;
        reviewing: string;
        completed: string;
        failed: string;
        cancelled: string;
      };
    };
    history: {
      subViewLabel: string;
      commandHistoryTab: string;
      auditLogTab: string;
      watchdogAuditTab: string;
      refresh: string;
      searchPlaceholder: string;
      statusFilterLabel: string;
      sessionFilterLabel: string;
      statusAll: string;
      statusCompleted: string;
      statusFailed: string;
      statusInterrupted: string;
      statusUnknown: string;
      sessionAll: string;
      sessionCurrent: string;
      deleteBeforeLabel: string;
      age24h: string;
      age7d: string;
      age30d: string;
      deleteOlderBtn: string;
      clearAllBtn: string;
      confirmDeleteBefore: (label: string) => string;
      confirmClearAll: string;
      auditPreservedNote: string;
      confirmDelete: string;
      cancel: string;
      loading: string;
      emptyHistory: string;
      emptyAuditLog: string;
      emptyWatchdogAudit: string;
      prevPage: string;
      nextPage: string;
      dbStatsTooltip: string;
      corruptionRecoveredNotice: string;
      auditLogReadOnlyNote: string;
      watchdogAuditReadOnlyNote: string;
      watchdogDiagnosisCardBadge: string;
      watchdogSuppressedCount: (count: number) => string;
      watchdogFirstSeen: string;
      watchdogLastSeen: string;
      watchdogDetail: string;
      watchdogRequestId: string;
      watchdogClusterId: string;
      watchdogSessionId: string;
      insert: string;
      insertBlocked: string;
      copy: string;
      copied: string;
      deleteRow: string;
      cwd: string;
      origin: string;
      source: string;
      sourceLabels: {
        user: string;
        pipeline: string;
        agent: string;
      };
      sourceDescriptions: {
        user: string;
        pipeline: string;
        agent: string;
      };
      trust: string;
      duration: string;
      startedAt: string;
      output: string;
      noOutput: string;
      truncated: string;
      showMoreOutput: string;
      showLessOutput: string;
      policySafe: string;
      policyReview: string;
      policyBlock: string;
      policyEvaluating: string;
      policyEvalError: string;
      inconsistent: string;
      relatedEvents: string;
      redactedInsertHint: string;
      noCommandText: string;
      insertedNotice: string;
      insertedReviewNotice: string;
      dismissNotification: string;
      deletedCountNotice: (count: number) => string;
    };
  };
  errorBanner: {
    detected: (command: string) => string;
    autoAnalyzing: string;
    quickFixTooltip: string;
    quickFixLabel: string;
    investigateBtn: string;
    details: string;
    cause: string;
    uncertainties: string;
    diagnosisUnavailable: (kind: string) => string;
    watchdogDisabled: string;
    explanation: string;
    fixCommand: string;
    insertFix: string;
    runFix: string;
    analysisFailed: string;
    checkConnection: string;
  };
  statusBar: {
    copyPathTooltip: string;
    shellIntegrationOffTooltip: string;
    shellIntegrationAutoTooltip: string;
    secretMaskingActiveTooltip: string;
    blocked: string;
    gitRepoTooltip: string;
    gitModified: string;
    gitUntracked: string;
    gitAhead: (count: number) => string;
    gitBehind: (count: number) => string;
    gitConflicted: (count: number) => string;
    aiPromptTooltip: string;
    aiSettingsTooltip: string;
    aiStatusOnline: string;
    aiStatusOffline: string;
    aiStatusUnknown: string;
    aiStatusChecking: string;
    aiConnectionTooltipHeader: (status: string) => string;
    aiConnectionEndpoint: (endpoint: string) => string;
    aiConnectionLastChecked: (time: string) => string;
    aiConnectionNotChecked: string;
    aiConnectionError: (error: string) => string;
    aiConnectionLatency: (ms: number) => string;
    aiConnectionClickHint: string;
  };
  gitPopover: {
    title: string;
    branch: string;
    switchBranch: string;
    stagedChanges: string;
    unstagedChanges: string;
    untrackedFiles: string;
    noChanges: string;
    stageAll: string;
    unstageAll: string;
    commitMessagePlaceholder: string;
    commitBtn: string;
    committing: string;
    generateAiCommit: string;
    generatingAiCommit: string;
    discardConfirm: (file: string) => string;
    discardTooltip: string;
    viewDiffTooltip: string;
    stageTooltip: string;
    unstageTooltip: string;
    aheadBehind: (ahead: number, behind: number) => string;
    conflictedFiles: string;
    pull: string;
    pulling: string;
    pullTooltip: string;
    pullSuccess: string;
    push: string;
    pushing: string;
    pushTooltip: string;
    pushSuccess: string;
    authTipTitle: string;
    authTipDesc: string;
    commitlintValidTooltip: string;
    commitlintRuleTooltip: string;
  };
  diffViewer: {
    title: (file: string) => string;
    stagedBadge: string;
    unstagedBadge: string;
    stageFile: string;
    unstageFile: string;
    discardFile: string;
    noDiff: string;
  };
  settings: {
    modalTitle: string;
    languageSectionTitle: string;
    languageLabel: string;
    languages: {
      enUS: string;
      enGB: string;
      ja: string;
    };
    aiSectionTitle: string;
    aiBackendLabel: string;
    aiBackendOllamaOption: string;
    aiBackendOpenAiCompatOption: string;
    aiStatusConnected: (backendLabel: string, version: string | null, count: number, latencyMs?: number | null) => string;
    aiStatusUnauthorized: string;
    aiStatusPolicyBlocked: string;
    aiStatusDisconnected: string;
    aiStatusError: string;
    aiCheckConnectionBtn: string;
    aiNoModelsWarning: string;
    aiLegacyLocalhostTitle: string;
    aiLegacyLocalhostDesc: string;
    aiMigrateLocalhostBtn: string;
    aiAuthTitle: string;
    aiAuthConfiguredBadge: string;
    aiAuthNotRequiredBadge: string;
    aiAuthPlaceholder: string;
    aiAuthSaveBtn: string;
    aiAuthClearBtn: string;
    aiAuthHint: string;
    ollamaConnected: (version: string, count: number) => string;
    ollamaDisconnected: string;
    ollamaRefetch: string;
    ollamaHint: string;
    ollamaEndpointLabel: string;
    openAiCompatEndpointLabel: string;
    ollamaRemoteWarning: string;
    ollamaModelLabel: string;
    openAiCompatModelLabel: string;
    temperatureLabel: (temp: number) => string;
    fileWritePolicyTitle: string;
    fileWritePolicyHint: string;
    fileWriteAgentGroup: string;
    fileWritePipelineGroup: string;
    agentAllowFileCreationLabel: string;
    agentAllowFileCreationDesc: string;
    agentAllowTeeLabel: string;
    agentAllowTeeDesc: string;
    pipelineAllowFileCreationLabel: string;
    pipelineAllowFileCreationDesc: string;
    pipelineAllowTeeLabel: string;
    pipelineAllowTeeDesc: string;
    terminalSectionTitle: string;
    themeLabel: string;
    neonThemesGroup: string;
    classicThemesGroup: string;
    neonBadge: string;
    fontLabel: string;
    customFontPlaceholder: string;
    fontSizeLabel: string;
    cursorStyleLabel: string;
    cursorBlock: string;
    cursorUnderline: string;
    cursorBar: string;
    wallpaperLabel: string;
    wallpaperNone: string;
    wallpaperOfficial: string;
    wallpaperCustom: string;
    wallpaperCustomPlaceholder: string;
    wallpaperOpacityLabel: (percent: number) => string;
    wallpaperBlurLabel: (px: number) => string;
    cancelBtn: string;
    saveBtn: string;
    savedBtn: string;
    gitSectionTitle: string;
    gitEnabledLabel: string;
    gitEnabledDesc: string;
    githubRestrictionLabel: string;
    githubRestrictionDesc: string;
    nonGithubRemoteWarning: (remote: string) => string;
    kittySectionTitle: string;
    kittyEnabledLabel: string;
    kittyEnabledDesc: string;
    kittyMaxDimensionLabel: string;
    kittyMaxDimensionDesc: string;
    kittyMaxPayloadLabel: string;
    kittyMaxPayloadDesc: string;
    kittyCacheLimitLabel: string;
    kittyCacheLimitDesc: string;
    kittyAllowedDirLabel: string;
    kittyAllowedDirDesc: string;
    kittyAllowedDirWarning: string;
    testPlanSectionTitle: string;
    testPlanCardTitle: string;
    testPlanCardDesc: string;
    testPlanBtn: string;
    editorSectionTitle: string;
    editorAutosaveLabel: string;
    editorAutosaveDesc: string;
    historySectionTitle: string;
    historyRetentionLabel: string;
    historyRetentionDesc: string;
    historyLimitsInfo: string;
    aboutSectionTitle: string;
    aboutAppName: string;
    aboutTagline: string;
    aboutDescription: string;
    aboutWaddleLicense: string;
    acknowledgementsTitle: string;
    acknowledgementsIntro: string;
    projectTauriDesc: string;
    projectReactDesc: string;
    projectRustDesc: string;
    projectViteDesc: string;
    projectXtermDesc: string;
    projectPrismDesc: string;
    projectLucideDesc: string;
    licensesSectionTitle: string;
    licensesWaddleDesc: string;
    licensesThirdPartyDesc: string;
    licensesAuthoritativeDesc: string;
    fontsPolicyTitle: string;
    fontsPolicyDesc: string;
    assetsPolicyDesc: string;
    viewLicensesDocBtn: string;
    viewLicenseFileBtn: string;
    viewRepoBtn: string;
  };
  errorBoundary: {
    fallbackTitle: string;
    retry: string;
  };
  security: {
    dangerousWarningTitle: string;
    dangerousWarningDesc: string;
    dangerousConfirmRun: string;
    dangerousSafeInsert: string;
  };
  terminal: {
    search: string;
    searchPlaceholder: string;
    matchCase: string;
    useRegex: string;
    prevMatch: string;
    nextMatch: string;
    closeSearch: string;
  };
  pipeline: {
    evaluating: string;
    executing: string;
    awaitingApprovalTitle: string;
    awaitingApprovalHint: string;
    approvedReadyTitle: string;
    approvedReadyHint: string;
    blockedTitle: string;
    deniedNotice: string;
    timedOutNotice: string;
    resultTitle: string;
    resultStatusLabel: string;
    resultExitCodeLabel: string;
    resultDurationLabel: string;
    resultLastStageNote: string;
    errorTitle: string;
    noSessionError: string;
    checkApprovalBtn: string;
    runApprovedBtn: string;
    fileCreationFlagLabel: string;
    teeFlagLabel: string;
    flagOn: string;
    flagOff: string;
    presetsLabel: string;
    presetNames: string[];
    stagePlaceholder: string;
    stageCommandAria: (index: number) => string;
    moveUp: string;
    moveDown: string;
    removeStage: string;
    addPipe: string;
    previewLabel: string;
    emptyPreviewHint: string;
    copyCommand: string;
    copied: string;
    runInTerminal: string;
  };
  richPreview: {
    copy: string;
    copied: string;
    filterPlaceholder: string;
    rowCount: (shown: number, total: number, cols: number) => string;
    readFailed: (error: string) => string;
  };
}

export const translations: Record<Language, Translations> = {
  'en-US': {
    common: {
      cancel: 'Cancel',
      save: 'Save',
      saving: 'Saving...',
      saved: 'Saved!',
      close: 'Close',
      delete: 'Delete',
      create: 'Create',
      clear: 'Clear',
      loading: 'Loading...',
      retry: 'Retry',
      error: 'Error',
      browse: 'Browse...',
      copy: 'Copy',
      copied: 'Copied!',
      run: 'Run',
      insert: 'Insert',
      insertTooltip: 'Insert into prompt (does not run)',
    },
    titleBar: {
      files: 'Files',
      filesTooltip: 'Toggle File Tree Sidebar (Ctrl+B)',
      layout: 'Layout',
      layoutTooltip: 'Choose Split Layout (Alt+L, Alt+1~4)',
      editor: 'Editor',
      editorTooltip: 'Toggle Embedded Editor (Ctrl+E)',
      copilot: 'Dock',
      copilotTooltip: 'Toggle Waddle Dock',
      settings: 'Settings',
      settingsTooltip: 'Settings (Ctrl+,)',
      newTabTooltip: 'New Tab (Ctrl+T)',
      closeTabTooltip: 'Close tab',
      refreshAll: 'Refresh',
      refreshAllTooltip: 'Refresh workspace (tabs, panes, directory)',
      testPlan: 'Test Plan',
      testPlanTooltip: 'Open Comprehensive Test Verification Form',
      refreshModalTitle: 'Reset Entire Workspace?',
      refreshModalDesc: 'This will close all open tabs and split panes, terminate running processes, clear saved session state, and return to a fresh terminal in your home directory.',
      refreshModalBulletTabs: 'Close all tabs and split panes',
      refreshModalBulletProcess: 'Terminate active terminal processes',
      refreshModalBulletStorage: 'Clear saved session state',
      refreshModalBulletCwd: 'Reset working directory to home folder',
      refreshModalWarning: 'Unsaved command outputs or ongoing background tasks will be lost.',
      refreshModalConfirm: 'Refresh Workspace',
      refreshModalCancel: 'Cancel',
    },
    panes: {
      layoutSelectorTitle: 'Terminal Layout',
      single: 'Single Pane (Full)',
      split2H: 'Side by Side (2 Columns)',
      split2V: 'Top & Bottom (2 Rows)',
      split3LeftMain: 'Left Main + 2 Right Stacked',
      split3TopMain: 'Top Main + 2 Bottom Columns',
      split3H: '3 Columns Side by Side',
      split3V: '3 Rows Stacked',
      grid4: '2×2 Grid (4 Panes)',
      split4LeftMain: 'Left Main + 3 Right Stacked',
      split4H: '4 Columns Side by Side',
      paneCount1: '1 Pane',
      paneCount2: '2 Panes',
      paneCount3: '3 Panes',
      paneCount4: '4 Panes',
      zoomPane: 'Zoom active pane (Alt+1)',
      restorePane: 'Restore split layout',
      closePane: 'Close pane (Ctrl+Shift+W)',
      activePaneBadge: 'Active',
      toggle4Split: '4-Way Split Grid (Alt+4)',
      createPtyFailed: (detail: string) => `Failed to create terminal session: ${detail}`,
      layoutPartialFailure: (created: number, requested: number, detail: string) =>
        `Created ${created} of ${requested} requested panes (${detail}). Layout matched to actual pane count.`,
      dismissError: 'Dismiss',
    },
    fileTree: {
      title: 'Files',
      newFile: 'New File',
      newFolder: 'New Folder',
      showHidden: 'Show Hidden Files',
      hideHidden: 'Hide Hidden Files',
      refresh: 'Refresh Tree',
      collapseAll: 'Collapse All',
      closeSidebar: 'Close Sidebar (Ctrl+B)',
      searchPlaceholder: 'Search files...',
      newFilePlaceholder: 'New file name...',
      newFolderPlaceholder: 'New folder name...',
      openInEditor: 'Open in Editor',
      insertPath: 'Insert path to terminal',
      deleteConfirm: (type, name) => `Are you sure you want to delete this ${type} "${name}"?`,
      folderType: 'folder',
      fileType: 'file',
      emptyFolder: '(Empty folder)',
      noMatchingFiles: 'No matching files',
      createFailed: 'Failed to create: ',
      deleteFailed: 'Failed to delete: ',
      noDirectory: 'No directory information',
      rename: 'Rename',
      renamePlaceholder: 'New name...',
      renameFailed: 'Failed to rename: ',
      revealInFileManager: 'Reveal in File Manager',
      copyRelativePath: 'Copy Relative Path',
      copyAbsolutePath: 'Copy Absolute Path',
      loadMore: (remaining) => `Load more (${remaining} remaining)...`,
      richPreview: 'Rich Preview',
      rootLabel: 'Root (/)',
    },
    editor: {
      title: 'Editor',
      aiEdit: 'AI Edit',
      aiEditTooltip: 'AI Code Assistant (Ctrl+Shift+K)',
      runTooltip: 'Run in Terminal',
      saveTooltip: 'Save file (Ctrl+S)',
      closeTooltip: 'Close Editor',
      pathPlaceholder: 'File path (e.g., script.sh or /path/to/file)',
      selectPlaceholder: 'Select file...',
      textareaPlaceholder: '# Enter script or code here... (Ctrl+S to save, Ctrl+Shift+K for AI edit)',
      reloadFilesTooltip: 'Reload directory files',
      openFailed: 'Failed to open file: ',
      aiModalTitle: 'AI Code Assistant',
      aiPromptPlaceholder: 'Enter instructions for code (e.g., add error handling, refactor to async, add comments)',
      applyAiEdit: 'Apply AI Edit',
      aiGenerateProposal: 'Generate Proposal',
      aiBackToPrompt: 'Back',
      aiProposalPreviewLabel: 'Proposed Code Preview',
      aiGenerationModeLabel: 'Generation Mode',
      aiModeInsert: 'Snippet (Insert / Append)',
      aiModeFullFile: 'Full File Rewrite',
      aiTargetLabel: 'Apply Target',
      aiTargetSelectionBadge: (chars: number) => `Selected range only (${chars} chars)`,
      aiTargetCursor: 'Insert at cursor',
      aiTargetAppend: 'Append to end of file',
      aiTargetFullFile: 'Replace entire file',
      aiReplaceFullFileWarning: 'Caution: Replaces the entire editor buffer with the proposal above.',
      readOnlyBadge: 'Read-Only',
      readOnlyTooltip: 'This file is opened in Read-Only mode',
      find: 'Find',
      replace: 'Replace',
      replaceAll: 'Replace All',
      findPlaceholder: 'Find (exact match)...',
      replacePlaceholder: 'Replace with...',
      matchCase: 'Match Case',
      previousMatch: 'Previous Match (Shift+Enter)',
      nextMatch: 'Next Match (Enter)',
      closeSearch: 'Close Search (Esc)',
      noMatches: 'No matches',
      maxTabsExceeded: 'You can only open up to 5 tabs. Please close unused tabs before opening more.',
      maxTabsTitle: 'Tab Limit Reached',
      unsavedTitle: 'Unsaved Changes',
      unsavedMessage: 'There are unsaved changes. Discard and close?',
      confirmCloseAllDirtyMessage: 'Some tabs have unsaved changes. Discard them and close the editor?',
      discardAndClose: 'Discard and Close',
      relativeSecondsAgo: (count) => `${count}s ago`,
      relativeMinutesAgo: (count) => `${count}m ago`,
      relativeHoursAgo: (count) => `${count}h ago`,
      relativeDaysAgo: (count) => `${count}d ago`,
      recoveryRestoredToast: 'Restored previous unsaved backup data.',
      replacedCountToast: (count) => `Replaced ${count} occurrence(s).`,
      selectionCopiedToast: 'Selection copied to clipboard',
      selectionCutToast: 'Selection cut to clipboard',
      unsavedChangesTooltip: 'Unsaved changes',
      symlinkTooltip: 'Symlink',
      richPreviewTooltip: 'Rich Preview (Markdown / CSV / JSON)',
      previewLabel: 'Preview',
      noTabsOpen: 'No tabs open',
      createNewFile: 'Create New File',
      contextCut: 'Cut',
      contextCopy: 'Copy',
      contextPaste: 'Paste',
      contextSelectAll: 'Select All',
      contextRunInTerminal: 'Run in Terminal',
      recoveryTitle: 'Unsaved Backup Found',
      recoveryMessage: 'An unsaved backup from a previous session was found. Would you like to restore it?',
      restoreBackup: 'Restore',
      discardBackup: 'Discard',
      newTab: 'New File',
      closeTab: 'Close Tab',
      secretsDetected: (count: number) => `${count} secret${count > 1 ? 's' : ''} detected`,
      maskSecretsTooltip: 'Mask secrets with bullet overlay',
      unmaskSecretsTooltip: 'Reveal plain-text secrets',
      secretMaskOn: 'Mask ON',
      secretMaskOff: 'Mask OFF',
      secretMaskProtected: 'Protected with visual mask',
      secretMaskExposed: 'Plain-text exposed',
      restoreBtn: (count: number) => `Restore (${count})`,
      backupHistoryTitle: 'Backup History',
      backupHistorySubtitle: 'Up to 6 auto-save snapshots',
      latestBadge: 'Latest',
      restoreAction: 'Restore',
      restoreSuccessToast: (timeStr: string) =>
        `[Restored] Restored from backup at ${timeStr}. Press Ctrl+S to save.`,
      noBackups: 'No backups available',
    },
    aiCommand: {
      promptPlaceholder: 'Describe what you want to do in natural language (e.g., undo last commit, kill process on port 8080)',
      generate: 'Generate',
      dangerous: 'DANGEROUS',
      dangerousTooltip: 'Caution: Potentially destructive command',
      alternatives: 'Alternatives:',
      insertBtn: 'Insert to Terminal',
      insertTooltip: 'Insert into terminal (does not run)',
      runBtn: 'Run',
    },
    copilot: {
      title: 'Waddle Dock',
      contextBadge: 'Terminal Context',
      promptPlaceholder: 'Ask anything... (e.g., How do I parse JSON with jq?)',
      welcomeMessage:
        "Hello! I'm your Waddle AI Assistant.\nFeel free to ask me anything about terminal tasks, troubleshooting, or command generation.\n\nExamples:\n- `How do I find duplicate files in the current directory?`\n- `Explain the previous error output`\n- `What are the build steps for this project?`",
      exportChat: 'Export Chat',
      exportMarkdown: 'Export as Markdown (.md)',
      exportJson: 'Export as JSON (.json)',
      recentError: 'Recent Error:',
      askFixBtn: 'Ask AI to Fix',
      askFixPrompt: (command: string, errSnippet: string) =>
        `The previous command \`${command}\` failed with the following error. Please explain the cause and provide the exact fix command:\n\n\`\`\`\n${errSnippet}\n\`\`\``,
      openInEditor: (target: string) => `Open in Editor (${target})`,
      commandMode: {
        modeToggleLabel: 'Input mode',
        chatLabel: 'Chat',
        commandLabel: 'Command',
        resultTitle: 'Generated Command',
        errorPrefix: 'Failed to generate command',
      },
      tabs: {
        chat: 'Chat',
        agent: 'Agent',
        history: 'History',
        pipeline: 'Pipeline',
      },
      agentTab: {
        title: 'Autonomous Agent Mode',
        description:
          'Strict per-step AgentReview approval flow (D-A3). Approving a step does not execute it — approved steps run when you resume the run.',
        statusBadge: 'Per-step Approval',
        refresh: 'Show Approvals',
        emptyState: 'No approval requests or blocked commands for this session yet.',
        strictPolicyHint:
          'Strict single-step, single-use approval only (no batch approval or pre-approval list). Approving a step does not execute it immediately.',
        phase6UnexecutedBadge: 'Approved — Not Executed',
        approveStepBtn: 'Approve This Step',
        denyStepBtn: 'Deny',
        approvingBtn: 'Approving...',
        denyingBtn: 'Denying...',
        commandLabel: 'Command',
        reasonLabel: 'Policy Reason',
        sideEffectsLabel: 'Side Effects',
        artifactsLabel: 'Expected Artifact / Cache Destinations',
        cwdLabel: 'CWD',
        expiresInLabel: 'Expires in',
        expiredLabel: 'Expired',
        ticketNoReuseHint: 'Single-use ticket issued in Rust; cannot be reused or re-approved.',
        blockedNoApproveHint: 'AgentBlock (D-B4): Approval forbidden — no approve action available.',
        ruleLabel: 'Rule',
        permanentBlockBadge: 'Permanent Block',
        v1BlockBadge: 'v1 Restricted',
        teeAppendTitle: 'tee Append to Existing File',
        teeAppendSizeLabel: (bytes) => `current size: ${bytes} bytes`,
        teeOverwriteWarning: (paths) => `This step overwrites existing file(s): ${paths}`,
        teeOverwriteSizeLabel: (bytes) => `current size: ${bytes} bytes`,
        teeOverwriteAckLabel: 'I understand this will overwrite',
        fileCreationFlagLabel: 'New files',
        teeFlagLabel: 'tee',
        flagOn: 'ON',
        flagOff: 'OFF',
        stateLabels: {
          pending: 'Pending Approval (Unexecuted)',
          approved_not_executed: 'Approved · Not Executed',
          consumed: 'Ticket Consumed (Non-reusable)',
          denied: 'Denied (Unexecuted)',
          timed_out: 'Timed Out (Unexecuted)',
        },
      },
      agentRun: {
        title: 'Agent Run',
        description:
          'Start and track the current autonomous run from plan to final structured result.',
        requestPlaceholder: 'Describe the task for Waddle Dock Agent to plan and run...',
        startBtn: 'Start Run',
        startingBtn: 'Starting...',
        generatingTitle: 'Generating plan…',
        generatingCancelHint: 'Cancel becomes available once the run snapshot appears.',
        refreshBtn: 'Refresh Run',
        resumeBtn: 'Resume Run',
        resumingBtn: 'Resuming...',
        cancelBtn: 'Cancel Run',
        cancellingBtn: 'Requesting...',
        cancelRequestedBadge: 'Cancel Requested',
        approvalGuideHint:
          'Approve or deny pending steps in the approval list below, then click Resume Run.',
        deferredBadge: 'Execution Deferred (had_execution_deferred)',
        sessionLockedBadge: 'Session Locked (session_locked)',
        goalLabel: 'Goal',
        progressLabel: (executed: number, total: number) => `Steps: ${executed}/${total}`,
        stepLimitNotice: (planned: number, maxSteps: number) =>
          `This plan has ${planned} steps, but execution stops at the configured limit of ${maxSteps} steps by design.`,
        replansLabel: (count: number) => `Replans: ${count}`,
        revisionLabel: (rev: number) => `Rev ${rev}`,
        stepsTitle: 'Plan Steps',
        noStepsYet: 'No planned steps yet.',
        noOutput: 'No masked output captured.',
        resultTitle: 'Final Result (Authoritative Snapshot)',
        reasonLabel: 'Reason',
        errorLabel: 'Error',
        summarizeBtn: 'Summarize Result',
        summarizingBtn: 'Summarizing...',
        summaryTitle: 'Natural-Language Summary',
        summaryAuxiliaryNote: 'Auxiliary view only — the structured snapshot above is authoritative.',
        summaryFailed: 'Failed to generate auxiliary summary.',
        exportBtn: 'Save Result to File',
        exportingBtn: 'Saving...',
        exportSaved: (path: string) => `Saved to: ${path}`,
        exportFailed: 'Failed to save result file.',
        stateLabels: {
          created: 'Created',
          planning: 'Planning',
          awaiting_approval: 'Awaiting Approval',
          running: 'Running',
          reviewing: 'Reviewing',
          completed: 'Completed',
          failed: 'Failed',
          cancelled: 'Cancelled',
        },
      },
      history: {
        subViewLabel: 'History view selector',
        commandHistoryTab: 'Command History',
        auditLogTab: 'Agent Audit Log',
        watchdogAuditTab: 'Watchdog Audit',
        refresh: 'Refresh history',
        searchPlaceholder: 'Search commands, output, or path...',
        statusFilterLabel: 'Filter by execution status',
        sessionFilterLabel: 'Filter by session',
        statusAll: 'All Statuses',
        statusCompleted: 'Completed (0)',
        statusFailed: 'Failed',
        statusInterrupted: 'Interrupted',
        statusUnknown: 'Unknown',
        sessionAll: 'All Sessions',
        sessionCurrent: 'Current Session',
        deleteBeforeLabel: 'Retention threshold to delete',
        age24h: 'Older than 24h',
        age7d: 'Older than 7d',
        age30d: 'Older than 30d',
        deleteOlderBtn: 'Prune',
        clearAllBtn: 'Clear All',
        confirmDeleteBefore: (label: string) =>
          `Delete all command history records ${label.toLowerCase()}?`,
        confirmClearAll: 'Delete all command history records?',
        auditPreservedNote: 'Agent Audit Log entries are separated and will not be deleted.',
        confirmDelete: 'Confirm Delete',
        cancel: 'Cancel',
        loading: 'Loading...',
        emptyHistory: 'No command execution records found.',
        emptyAuditLog: 'No agent audit log entries recorded yet.',
        emptyWatchdogAudit: 'No watchdog audit entries recorded yet.',
        prevPage: 'Previous page',
        nextPage: 'Next page',
        dbStatsTooltip: 'SQLite history database size',
        corruptionRecoveredNotice:
          'Corrupted history database was quarantined and recreated automatically.',
        auditLogReadOnlyNote:
          'Agent policy and approval records (separated from terminal command history).',
        watchdogAuditReadOnlyNote:
          'Read-only Watchdog diagnosis & suppression audit log (append-only, separated from Agent Audit Log and command history).',
        watchdogDiagnosisCardBadge: 'Diagnosis',
        watchdogSuppressedCount: (count: number) => `Suppressed ×${count}`,
        watchdogFirstSeen: 'First seen',
        watchdogLastSeen: 'Last seen',
        watchdogDetail: 'Detail',
        watchdogRequestId: 'Request ID',
        watchdogClusterId: 'Cluster ID',
        watchdogSessionId: 'Session ID',
        insert: 'Insert to Input',
        insertBlocked: 'Blocked by Policy',
        copy: 'Copy',
        copied: 'Copied',
        deleteRow: 'Delete record',
        cwd: 'CWD',
        origin: 'Origin',
        source: 'Source',
        sourceLabels: {
          user: 'Terminal',
          pipeline: 'Pipeline',
          agent: 'Agent',
        },
        sourceDescriptions: {
          user: 'Captured from terminal (OSC 633). For Pipeline runs, this is the terminal-side record paired with the Engine record.',
          pipeline: 'Pipeline execution record (recorded by Engine).',
          agent: 'Agent execution record (recorded by Engine).',
        },
        trust: 'Trust',
        duration: 'Duration',
        startedAt: 'Started',
        output: 'Masked Output',
        noOutput: 'No captured output',
        truncated: 'truncated',
        showMoreOutput: 'Show full stored output',
        showLessOutput: 'Collapse output',
        policySafe: 'Safe',
        policyReview: 'Review Required',
        policyBlock: 'Blocked',
        policyEvaluating: 'Evaluating command policy...',
        policyEvalError: 'Policy evaluation failed; insertion blocked.',
        inconsistent: 'Execution state mismatch recorded',
        relatedEvents: 'Session Context',
        redactedInsertHint:
          'Contains masked secrets ([REDACTED_*]). Replace placeholders before pressing Enter.',
        noCommandText: '(command text unavailable)',
        insertedNotice: 'Inserted into active terminal input. Press Enter to execute.',
        insertedReviewNotice:
          'Inserted into terminal input for manual review before running.',
        dismissNotification: 'Dismiss notification',
        deletedCountNotice: (count: number) => `Deleted ${count} record(s).`,
      },
    },
    errorBanner: {
      detected: (command) => `Command \`${command}\` failed with an error`,
      autoAnalyzing: 'Watchdog analyzing...',
      quickFixTooltip: '1-Click Quick Fix: Run suggested command immediately',
      quickFixLabel: '⚡ 1-Click Fix',
      investigateBtn: 'Investigate & Fix with AI',
      details: 'Details',
      cause: 'Cause:',
      uncertainties: 'Uncertainties:',
      diagnosisUnavailable: (kind) => `Watchdog diagnosis unavailable (${kind})`,
      watchdogDisabled: 'Watchdog is disabled in terminal settings',
      explanation: 'Explanation:',
      fixCommand: 'Fix:',
      insertFix: 'Insert',
      runFix: 'Run Fix',
      analysisFailed: 'Failed to analyze error',
      checkConnection: 'Please check your AI API settings or network connection.',
    },
    statusBar: {
      copyPathTooltip: 'Click to copy path',
      shellIntegrationOffTooltip: 'Shell Integration: Off (disabled in settings / click to open)',
      shellIntegrationAutoTooltip: 'Shell Integration: Auto (waiting for session)',
      secretMaskingActiveTooltip: 'Real-time Secret Masking Active',
      blocked: 'Blocked',
      gitRepoTooltip: 'Git repository',
      gitModified: 'modified files',
      gitUntracked: 'untracked files',
      gitAhead: (count) => `${count} commit(s) ahead of remote`,
      gitBehind: (count) => `${count} commit(s) behind remote`,
      gitConflicted: (count) => `${count} merge conflict(s)`,
      aiPromptTooltip: 'Open AI Command Generator (Ctrl+K)',
      aiSettingsTooltip: 'Click to change AI settings',
      aiStatusOnline: 'Online',
      aiStatusOffline: 'Offline',
      aiStatusUnknown: 'Unknown',
      aiStatusChecking: 'Checking...',
      aiConnectionTooltipHeader: (status) => `AI Connection: ${status}`,
      aiConnectionEndpoint: (endpoint) => `Endpoint: ${endpoint}`,
      aiConnectionLastChecked: (time) => `Last checked: ${time}`,
      aiConnectionNotChecked: 'Not checked yet',
      aiConnectionError: (error) => `Error: ${error}`,
      aiConnectionLatency: (ms) => `Latency: ${ms}ms`,
      aiConnectionClickHint: 'Click to check connection',
    },
    gitPopover: {
      title: 'Git Status & Staging',
      branch: 'Branch',
      switchBranch: 'Switch branch...',
      stagedChanges: 'Staged Changes',
      unstagedChanges: 'Changes',
      untrackedFiles: 'Untracked Files',
      noChanges: 'Working tree clean, no changes',
      stageAll: 'Stage All',
      unstageAll: 'Unstage All',
      commitMessagePlaceholder: 'Commit message (e.g., feat: add new feature)...',
      commitBtn: 'Commit',
      committing: 'Committing...',
      generateAiCommit: 'AI Generate Commit (commitlint)',
      generatingAiCommit: 'AI generating commit message (commitlint)...',
      discardConfirm: (file) => `Discard all changes to "${file}"? This action cannot be undone.`,
      discardTooltip: 'Discard changes',
      viewDiffTooltip: 'View Diff',
      stageTooltip: 'Stage changes',
      unstageTooltip: 'Unstage changes',
      aheadBehind: (ahead, behind) => `${ahead} ahead, ${behind} behind remote`,
      conflictedFiles: 'Merge Conflicts',
      pull: 'Pull',
      pulling: 'Pulling...',
      pullTooltip: 'Pull latest changes from remote (git pull)',
      pullSuccess: 'Pull completed successfully',
      push: 'Push',
      pushing: 'Pushing...',
      pushTooltip: 'Push local commits to remote (git push)',
      pushSuccess: 'Push completed successfully',
      authTipTitle: 'GitHub Auth Tip',
      authTipDesc: 'Check that your SSH key (~/.ssh/id_ed25519) is configured on GitHub or run "gh auth login" in the terminal.',
      commitlintValidTooltip: 'commitlint: Valid Conventional Commit',
      commitlintRuleTooltip: 'commitlint rule: <type>: <subject> (lowercase, no trailing dot)',
    },
    diffViewer: {
      title: (file) => `Diff: ${file}`,
      stagedBadge: 'Staged (INDEX)',
      unstagedBadge: 'Working Tree',
      stageFile: 'Stage File',
      unstageFile: 'Unstage File',
      discardFile: 'Discard Changes',
      noDiff: 'No diff available or file is identical.',
    },
    settings: {
      modalTitle: 'Waddle Settings & Licenses',
      languageSectionTitle: 'Language / 言語',
      languageLabel: 'Interface & Message Language',
      languages: {
        enUS: 'English (US)',
        enGB: 'English (UK / GB)',
        ja: '日本語 (Japanese)',
      },
      aiSectionTitle: 'Local AI Backend',
      aiBackendLabel: 'AI Backend Provider',
      aiBackendOllamaOption: 'Ollama (http://127.0.0.1:11434)',
      aiBackendOpenAiCompatOption: 'OpenAI-Compatible API (llama.cpp / LM Studio)',
      aiStatusConnected: (label, ver, count, latencyMs) =>
        `${label} Connected${ver ? ` (v${ver})` : ''} - ${count} models${typeof latencyMs === 'number' ? ` · ${latencyMs}ms` : ''}`,
      aiStatusUnauthorized: 'Authentication Failed (401/403)',
      aiStatusPolicyBlocked: 'Blocked by Local-Only Policy (127.0.0.1 only)',
      aiStatusDisconnected: 'Local AI Backend Disconnected',
      aiStatusError: 'Connection Error',
      aiCheckConnectionBtn: 'Check Connection & Models',
      aiNoModelsWarning: 'No models returned by the backend. Load or pull a model before selecting.',
      aiLegacyLocalhostTitle: 'Legacy "localhost" endpoint detected',
      aiLegacyLocalhostDesc: 'Only literal 127.0.0.1 with an explicit port (1024-65535) is permitted. Automatic silent rewriting is disabled.',
      aiMigrateLocalhostBtn: 'Switch to 127.0.0.1',
      aiAuthTitle: 'API Authentication (Bearer Token)',
      aiAuthConfiguredBadge: 'Token Configured (0600 Protected)',
      aiAuthNotRequiredBadge: 'Not Configured',
      aiAuthPlaceholder: 'Enter new Bearer token (never shown again once saved)',
      aiAuthSaveBtn: 'Save Token',
      aiAuthClearBtn: 'Clear Token',
      aiAuthHint: 'Stored separately in ~/.config/waddle/ai_credentials.json (0600) and never returned to the UI or logs.',
      ollamaConnected: (ver, count) => `Ollama Connected (v${ver || '0.x'}) - ${count} models available`,
      ollamaDisconnected: 'Ollama is not running or connected',
      ollamaRefetch: 'Refetch Models',
      ollamaHint: '💡 How to start Ollama: In another terminal, run `ollama serve`, then run `ollama pull llama3.2` or `ollama pull deepseek-r1`.',
      ollamaEndpointLabel: 'Ollama Endpoint URL (127.0.0.1:<port>)',
      openAiCompatEndpointLabel: 'OpenAI-Compatible Endpoint URL (127.0.0.1:<port>[/v1])',
      ollamaRemoteWarning: '⚠️ Local-Only Enforcement: Only IPv4 127.0.0.1 with explicit non-privileged port 1024-65535 is permitted.',
      ollamaModelLabel: 'Ollama Model',
      openAiCompatModelLabel: 'OpenAI-Compatible Model ID',
      temperatureLabel: (temp) => `Generation Temperature (${temp})`,
      fileWritePolicyTitle: 'File Creation & tee Permissions (D-P10-16)',
      fileWritePolicyHint:
        'Deletion and overwriting stay blocked (except tee overwrite, which requires explicit confirmation). Defaults are off.',
      fileWriteAgentGroup: 'Agent',
      fileWritePipelineGroup: 'Pipeline',
      agentAllowFileCreationLabel: 'Allow Agent to create new files (Review)',
      agentAllowFileCreationDesc:
        'Relaxes touch, single-target cp, mkdir, and >, >>, &> redirections to Review only when the destination does not exist.',
      agentAllowTeeLabel: 'Allow Agent to write files with tee (Review)',
      agentAllowTeeDesc:
        'New targets require Review; -a append shows file size; overwrite requires explicit acknowledgement. Deletion and overwriting stay blocked (except tee overwrite).',
      pipelineAllowFileCreationLabel: 'Allow Pipelines to create new files (Review)',
      pipelineAllowFileCreationDesc:
        'Same rule for Pipelines only. Never promoted to Safe — always requires approval.',
      pipelineAllowTeeLabel: 'Allow Pipelines to write files with tee (Review)',
      pipelineAllowTeeDesc:
        'Same tee rule for Pipelines only. Never promoted to Safe — overwrite requires explicit acknowledgement.',
      terminalSectionTitle: 'Terminal Appearance',
      themeLabel: 'Color Theme',
      neonThemesGroup: '⚡ High-Voltage Neon Themes',
      classicThemesGroup: 'Classic & Pro Themes',
      neonBadge: '⚡ NEON',
      fontLabel: 'Font Family',
      customFontPlaceholder: "e.g., 'Hack', 'MesloLGS NF', monospace",
      fontSizeLabel: 'Font Size (px)',
      cursorStyleLabel: 'Cursor Style',
      cursorBlock: 'Block',
      cursorUnderline: 'Underline',
      cursorBar: 'Bar',
      wallpaperLabel: 'Background Wallpaper',
      wallpaperNone: 'None (Default dark background)',
      wallpaperOfficial: 'Waddle Official (Official Wallpaper)',
      wallpaperCustom: 'Custom Image (File Picker / Path)...',
      wallpaperCustomPlaceholder: 'e.g., /home/user/Pictures/wallpaper.jpg or https://...',
      wallpaperOpacityLabel: (percent) => `Image Opacity (${percent}%)`,
      wallpaperBlurLabel: (px) => `Background Blur (${px}px)`,
      cancelBtn: 'Cancel',
      saveBtn: 'Save Settings',
      savedBtn: 'Saved!',
      gitSectionTitle: 'Git & GitHub Integration',
      gitEnabledLabel: 'Enable Git Integration',
      gitEnabledDesc: 'Monitors local repository status, enables branch switching, staging, AI commit generator, and diff viewer. When disabled, git background processes are stopped.',
      githubRestrictionLabel: 'Restrict to GitHub Only (Policy)',
      githubRestrictionDesc: 'Strictly restricts Git remote connections to GitHub (github.com). Connections to non-GitHub remotes such as GitLab or custom servers are blocked to protect privacy.',
      nonGithubRemoteWarning: (remote) => `Non-GitHub remote detected (${remote}). Connections are restricted by security policy.`,
      kittySectionTitle: 'Kitty Graphics Protocol',
      kittyEnabledLabel: 'Enable Graphics Protocol',
      kittyEnabledDesc: 'Allows CLI and TUI tools (fastfetch, yazi, neovim image.nvim, etc.) to render inline graphics directly onto the canvas.',
      kittyMaxDimensionLabel: 'Max Image Dimension (px)',
      kittyMaxDimensionDesc: 'Protects against decompression bombs (1024 - 8192 px, default: 4096 px).',
      kittyMaxPayloadLabel: 'Max Payload Limit (MB)',
      kittyMaxPayloadDesc: 'Maximum cumulative Base64 transfer limit per image request (4 - 64 MB, default: 16 MB).',
      kittyCacheLimitLabel: 'Texture Cache Limit (MB)',
      kittyCacheLimitDesc: 'Maximum VRAM/RAM cache size managed via LRU eviction (64 - 1024 MB, default: 256 MB).',
      kittyAllowedDirLabel: 'Allowed Local Image Directory (Sandbox)',
      kittyAllowedDirDesc: 'Strict sandbox for local file references (t=f). Only files inside this path and subdirectories can be read (default: $HOME/Pictures).',
      kittyAllowedDirWarning: 'System-critical directory detected! File access outside safe sandbox paths will be blocked.',
      testPlanSectionTitle: 'Quality Assurance & Test Plan',
      testPlanCardTitle: 'Interactive Test Verification Form',
      testPlanCardDesc: 'Run, verify, and document all 81 automated and manual test cases covering PTY, splits, AI, Git, Kitty Graphics, and security controls.',
      testPlanBtn: 'Open Test Form',
      editorSectionTitle: 'Editor Settings',
      editorAutosaveLabel: 'Auto-backup (AutoSave)',
      editorAutosaveDesc: 'Automatically backup uncommitted changes to ~/.cache/waddle/autosave/ every 120 seconds',
      historySectionTitle: 'Command History & Retention',
      historyRetentionLabel: 'Retention Period (Days)',
      historyRetentionDesc: 'Automatically prune command history older than this many days (7–90 days; unlimited disabled for security).',
      historyLimitsInfo: 'Caps: max 50 MB / 10,000 records (oldest FIFO), max 64 KB masked output per entry.',
      aboutSectionTitle: 'About / Licenses',
      aboutAppName: 'Waddle',
      aboutTagline: 'AI-native Linux terminal environment',
      aboutDescription:
        'Waddle is an open-source, AI-integrated terminal emulator for Linux, providing local AI assistance, high-performance PTY streaming, an embedded config editor, and strict security isolation.',
      aboutWaddleLicense: 'Waddle itself is open-source software released under the MIT License.',
      acknowledgementsTitle: 'Acknowledgements',
      acknowledgementsIntro:
        'Waddle is built with and inspired by open-source projects including Tauri, React, Prism.js, xterm.js, Lucide Icons, Rust, and Vite.',
      projectTauriDesc: 'Application framework bridging Rust and modern web technologies.',
      projectReactDesc: 'Declarative component-based UI library powering Waddle’s interface.',
      projectRustDesc: 'Fast, memory-safe systems programming language powering the terminal core.',
      projectViteDesc: 'Next-generation high-performance frontend build tooling and dev server.',
      projectXtermDesc: 'Full-featured terminal front-end component in the browser.',
      projectPrismDesc: 'Lightweight, extensible syntax highlighting engine for the embedded editor.',
      projectLucideDesc: 'Clean, consistent open-source iconography library.',
      licensesSectionTitle: 'Licenses & Third-Party Compliance',
      licensesWaddleDesc:
        'Waddle’s source code is licensed under the MIT License. The full license text is available in the root LICENSE file.',
      licensesThirdPartyDesc:
        'All third-party Rust crates and Node.js dependencies are governed by permissive open-source licenses (MIT, Apache-2.0, BSD, etc.) and continuously validated against strict license policies via cargo-deny in CI/CD. System desktop libraries (GTK 3, WebKitGTK) are dynamically linked from the host operating system and are not bundled.',
      licensesAuthoritativeDesc:
        'The in-app information is provided for convenience and does not replace the authoritative license files and licensing documentation distributed with the source tree. For complete licensing policies and dependency license extraction instructions, refer to LICENSES.md.',
      fontsPolicyTitle: 'Fonts & Visual Assets',
      fontsPolicyDesc:
        'Waddle supports locally installed Nerd Fonts but does not bundle or redistribute Nerd Font files. Users are responsible for obtaining and licensing fonts installed on their system.',
      assetsPolicyDesc:
        'Custom SVG artwork and wallpapers in Waddle are original project assets released under the MIT License. UI icons are provided by Lucide Icons under the MIT License.',
      viewLicensesDocBtn: 'View LICENSES.md',
      viewLicenseFileBtn: 'View LICENSE (MIT)',
      viewRepoBtn: 'GitHub Repository',
    },
    errorBoundary: {
      fallbackTitle: 'An error occurred in the component',
      retry: 'Retry',
    },
    security: {
      dangerousWarningTitle: 'Dangerous Command Warning',
      dangerousWarningDesc: 'This command contains potentially destructive operations (file deletion, system modification, or elevated privileges). Are you sure you want to execute it directly?',
      dangerousConfirmRun: 'Execute Anyway',
      dangerousSafeInsert: 'Insert into Terminal (Safe)',
    },
    terminal: {
      search: 'Search in Terminal',
      searchPlaceholder: 'Find in terminal (Enter / Shift+Enter)...',
      matchCase: 'Match Case',
      useRegex: 'Use Regular Expression',
      prevMatch: 'Previous Match',
      nextMatch: 'Next Match',
      closeSearch: 'Close Search (Esc)',
    },
    pipeline: {
      evaluating: 'Evaluating pipeline policy...',
      executing: 'Executing pipeline...',
      awaitingApprovalTitle: 'Awaiting Approval',
      awaitingApprovalHint:
        'Review and approve this pipeline in the Approvals panel (Agent tab), then click Check Status or Run again.',
      approvedReadyTitle: 'Approved — Ready to Run',
      approvedReadyHint:
        'Approval does not execute automatically. Click Run Approved Pipeline to execute once.',
      blockedTitle: 'Blocked by Policy',
      deniedNotice: 'Approval was denied. Pipeline was not executed.',
      timedOutNotice: 'Approval expired. Pipeline was not executed.',
      resultTitle: 'Execution Result',
      resultStatusLabel: 'Status',
      resultExitCodeLabel: 'Exit code',
      resultDurationLabel: 'Duration',
      resultLastStageNote:
        'Exit code is from the last stage only — a failure in an earlier stage is not reflected here',
      errorTitle: 'Pipeline Error',
      noSessionError: 'No active terminal session is available.',
      checkApprovalBtn: 'Check Status',
      runApprovedBtn: 'Run Approved Pipeline',
      fileCreationFlagLabel: 'New files',
      teeFlagLabel: 'tee',
      flagOn: 'ON',
      flagOff: 'OFF',
      presetsLabel: 'Presets:',
      presetNames: [
        'Top 10 IPs (access log)',
        'Largest Disk Usage',
        'Top Memory Processes',
        'Git Commits by Author',
        'Extract JSON Array (jq)',
      ],
      stagePlaceholder: "e.g. grep 'error'",
      stageCommandAria: (index) => `Stage ${index} command`,
      moveUp: 'Move stage up',
      moveDown: 'Move stage down',
      removeStage: 'Remove stage',
      addPipe: 'Add Pipe (|)',
      previewLabel: 'Composed Command Preview:',
      emptyPreviewHint: '# Enter command steps',
      copyCommand: 'Copy Command',
      copied: 'Copied!',
      runInTerminal: 'Run in Terminal',
    },
    richPreview: {
      copy: 'Copy',
      copied: 'Copied',
      filterPlaceholder: 'Filter table rows...',
      rowCount: (shown, total, cols) => `Showing ${shown} / ${total} rows (${cols} cols)`,
      readFailed: (error) => `(Failed to read file: ${error})`,
    },
  },

  'en-GB': {
    common: {
      cancel: 'Cancel',
      save: 'Save',
      saving: 'Saving...',
      saved: 'Saved!',
      close: 'Close',
      delete: 'Delete',
      create: 'Create',
      clear: 'Clear',
      loading: 'Loading...',
      retry: 'Retry',
      error: 'Error',
      browse: 'Browse...',
      copy: 'Copy',
      copied: 'Copied!',
      run: 'Run',
      insert: 'Insert',
      insertTooltip: 'Insert into prompt (does not run)',
    },
    titleBar: {
      files: 'Files',
      filesTooltip: 'Toggle File Tree Sidebar (Ctrl+B)',
      layout: 'Layout',
      layoutTooltip: 'Choose Split Layout (Alt+L, Alt+1~4)',
      editor: 'Editor',
      editorTooltip: 'Toggle Embedded Editor (Ctrl+E)',
      copilot: 'Dock',
      copilotTooltip: 'Toggle Waddle Dock',
      settings: 'Settings',
      settingsTooltip: 'Settings (Ctrl+,)',
      newTabTooltip: 'New Tab (Ctrl+T)',
      closeTabTooltip: 'Close tab',
      refreshAll: 'Refresh',
      refreshAllTooltip: 'Refresh workspace (tabs, panes, directory)',
      testPlan: 'Test Plan',
      testPlanTooltip: 'Open Comprehensive Test Verification Form',
      refreshModalTitle: 'Reset Entire Workspace?',
      refreshModalDesc: 'This will close all open tabs and split panes, terminate running processes, clear saved session state, and return to a fresh terminal in your home directory.',
      refreshModalBulletTabs: 'Close all tabs and split panes',
      refreshModalBulletProcess: 'Terminate active terminal processes',
      refreshModalBulletStorage: 'Clear saved session state',
      refreshModalBulletCwd: 'Reset working directory to home folder',
      refreshModalWarning: 'Unsaved command outputs or ongoing background tasks will be lost.',
      refreshModalConfirm: 'Refresh Workspace',
      refreshModalCancel: 'Cancel',
    },
    panes: {
      layoutSelectorTitle: 'Terminal Layout',
      single: 'Single Pane (Full)',
      split2H: 'Side by Side (2 Columns)',
      split2V: 'Top & Bottom (2 Rows)',
      split3LeftMain: 'Left Main + 2 Right Stacked',
      split3TopMain: 'Top Main + 2 Bottom Columns',
      split3H: '3 Columns Side by Side',
      split3V: '3 Rows Stacked',
      grid4: '2×2 Grid (4 Panes)',
      split4LeftMain: 'Left Main + 3 Right Stacked',
      split4H: '4 Columns Side by Side',
      paneCount1: '1 Pane',
      paneCount2: '2 Panes',
      paneCount3: '3 Panes',
      paneCount4: '4 Panes',
      zoomPane: 'Zoom active pane (Alt+1)',
      restorePane: 'Restore split layout',
      closePane: 'Close pane (Ctrl+Shift+W)',
      activePaneBadge: 'Active',
      toggle4Split: '4-Way Split Grid (Alt+4)',
      createPtyFailed: (detail: string) => `Failed to create terminal session: ${detail}`,
      layoutPartialFailure: (created: number, requested: number, detail: string) =>
        `Created ${created} of ${requested} requested panes (${detail}). Layout matched to actual pane count.`,
      dismissError: 'Dismiss',
    },
    fileTree: {
      title: 'Files',
      newFile: 'New File',
      newFolder: 'New Folder',
      showHidden: 'Show Hidden Files',
      hideHidden: 'Hide Hidden Files',
      refresh: 'Refresh Tree',
      collapseAll: 'Collapse All',
      closeSidebar: 'Close Sidebar (Ctrl+B)',
      searchPlaceholder: 'Search files...',
      newFilePlaceholder: 'New file name...',
      newFolderPlaceholder: 'New folder name...',
      openInEditor: 'Open in Editor',
      insertPath: 'Insert path to terminal',
      deleteConfirm: (type, name) => `Are you sure you want to delete this ${type} "${name}"?`,
      folderType: 'folder',
      fileType: 'file',
      emptyFolder: '(Empty folder)',
      noMatchingFiles: 'No matching files',
      createFailed: 'Failed to create: ',
      deleteFailed: 'Failed to delete: ',
      noDirectory: 'No directory information',
      rename: 'Rename',
      renamePlaceholder: 'New name...',
      renameFailed: 'Failed to rename: ',
      revealInFileManager: 'Reveal in File Manager',
      copyRelativePath: 'Copy Relative Path',
      copyAbsolutePath: 'Copy Absolute Path',
      loadMore: (remaining) => `Load more (${remaining} remaining)...`,
      richPreview: 'Rich Preview',
      rootLabel: 'Root (/)',
    },
    editor: {
      title: 'Editor',
      aiEdit: 'AI Edit',
      aiEditTooltip: 'AI Code Assistant (Ctrl+Shift+K)',
      runTooltip: 'Run in Terminal',
      saveTooltip: 'Save file (Ctrl+S)',
      closeTooltip: 'Close Editor',
      pathPlaceholder: 'File path (e.g. script.sh or /path/to/file)',
      selectPlaceholder: 'Select file...',
      textareaPlaceholder: '# Enter script or code here... (Ctrl+S to save, Ctrl+Shift+K for AI edit)',
      reloadFilesTooltip: 'Reload directory files',
      openFailed: 'Failed to open file: ',
      aiModalTitle: 'AI Code Assistant',
      aiPromptPlaceholder: 'Enter instructions for code (e.g. add error handling, refactor to async, add comments)',
      applyAiEdit: 'Apply AI Edit',
      aiGenerateProposal: 'Generate Proposal',
      aiBackToPrompt: 'Back',
      aiProposalPreviewLabel: 'Proposed Code Preview',
      aiGenerationModeLabel: 'Generation Mode',
      aiModeInsert: 'Snippet (Insert / Append)',
      aiModeFullFile: 'Full File Rewrite',
      aiTargetLabel: 'Apply Target',
      aiTargetSelectionBadge: (chars: number) => `Selected range only (${chars} chars)`,
      aiTargetCursor: 'Insert at cursor',
      aiTargetAppend: 'Append to end of file',
      aiTargetFullFile: 'Replace entire file',
      aiReplaceFullFileWarning: 'Caution: Replaces the entire editor buffer with the proposal above.',
      readOnlyBadge: 'Read-Only',
      readOnlyTooltip: 'This file is opened in Read-Only mode',
      find: 'Find',
      replace: 'Replace',
      replaceAll: 'Replace All',
      findPlaceholder: 'Find (exact match)...',
      replacePlaceholder: 'Replace with...',
      matchCase: 'Match Case',
      previousMatch: 'Previous Match (Shift+Enter)',
      nextMatch: 'Next Match (Enter)',
      closeSearch: 'Close Search (Esc)',
      noMatches: 'No matches',
      maxTabsExceeded: 'You can only open up to 5 tabs. Please close unused tabs before opening more.',
      maxTabsTitle: 'Tab Limit Reached',
      unsavedTitle: 'Unsaved Changes',
      unsavedMessage: 'There are unsaved changes. Discard and close?',
      confirmCloseAllDirtyMessage: 'Some tabs have unsaved changes. Discard them and close the editor?',
      discardAndClose: 'Discard and Close',
      relativeSecondsAgo: (count) => `${count}s ago`,
      relativeMinutesAgo: (count) => `${count}m ago`,
      relativeHoursAgo: (count) => `${count}h ago`,
      relativeDaysAgo: (count) => `${count}d ago`,
      recoveryRestoredToast: 'Restored previous unsaved backup data.',
      replacedCountToast: (count) => `Replaced ${count} occurrence(s).`,
      selectionCopiedToast: 'Selection copied to clipboard',
      selectionCutToast: 'Selection cut to clipboard',
      unsavedChangesTooltip: 'Unsaved changes',
      symlinkTooltip: 'Symlink',
      richPreviewTooltip: 'Rich Preview (Markdown / CSV / JSON)',
      previewLabel: 'Preview',
      noTabsOpen: 'No tabs open',
      createNewFile: 'Create New File',
      contextCut: 'Cut',
      contextCopy: 'Copy',
      contextPaste: 'Paste',
      contextSelectAll: 'Select All',
      contextRunInTerminal: 'Run in Terminal',
      recoveryTitle: 'Unsaved Backup Found',
      recoveryMessage: 'An unsaved backup from a previous session was found. Would you like to restore it?',
      restoreBackup: 'Restore',
      discardBackup: 'Discard',
      newTab: 'New File',
      closeTab: 'Close Tab',
      secretsDetected: (count: number) => `${count} secret${count > 1 ? 's' : ''} detected`,
      maskSecretsTooltip: 'Mask secrets with bullet overlay',
      unmaskSecretsTooltip: 'Reveal plain-text secrets',
      secretMaskOn: 'Mask ON',
      secretMaskOff: 'Mask OFF',
      secretMaskProtected: 'Protected with visual mask',
      secretMaskExposed: 'Plain-text exposed',
      restoreBtn: (count: number) => `Restore (${count})`,
      backupHistoryTitle: 'Backup History',
      backupHistorySubtitle: 'Up to 6 auto-save snapshots',
      latestBadge: 'Latest',
      restoreAction: 'Restore',
      restoreSuccessToast: (timeStr: string) =>
        `[Restored] Restored from backup at ${timeStr}. Press Ctrl+S to save.`,
      noBackups: 'No backups available',
    },
    aiCommand: {
      promptPlaceholder: 'Describe what you want to do in natural language (e.g. undo last commit, terminate process on port 8080)',
      generate: 'Generate',
      dangerous: 'DANGEROUS',
      dangerousTooltip: 'Caution: Potentially destructive command',
      alternatives: 'Alternatives:',
      insertBtn: 'Insert to Terminal',
      insertTooltip: 'Insert into terminal (does not run)',
      runBtn: 'Run',
    },
    copilot: {
      title: 'Waddle Dock',
      contextBadge: 'Terminal Context',
      promptPlaceholder: 'Ask anything... (e.g. How do I parse JSON with jq?)',
      welcomeMessage:
        "Hello! I'm your Waddle AI Assistant.\nFeel free to ask me anything about terminal tasks, troubleshooting, or command generation.\n\nExamples:\n- `How do I find duplicate files in the current directory?`\n- `Explain the previous error output`\n- `What are the build steps for this project?`",
      exportChat: 'Export Chat',
      exportMarkdown: 'Export as Markdown (.md)',
      exportJson: 'Export as JSON (.json)',
      recentError: 'Recent Error:',
      askFixBtn: 'Ask AI to Fix',
      askFixPrompt: (command: string, errSnippet: string) =>
        `The previous command \`${command}\` failed with the following error. Please explain the cause and provide the exact fix command:\n\n\`\`\`\n${errSnippet}\n\`\`\``,
      openInEditor: (target: string) => `Open in Editor (${target})`,
      commandMode: {
        modeToggleLabel: 'Input mode',
        chatLabel: 'Chat',
        commandLabel: 'Command',
        resultTitle: 'Generated Command',
        errorPrefix: 'Failed to generate command',
      },
      tabs: {
        chat: 'Chat',
        agent: 'Agent',
        history: 'History',
        pipeline: 'Pipeline',
      },
      agentTab: {
        title: 'Autonomous Agent Mode',
        description:
          'Strict per-step AgentReview approval flow (D-A3). Approving a step does not execute it — approved steps run when you resume the run.',
        statusBadge: 'Per-step Approval',
        refresh: 'Show Approvals',
        emptyState: 'No approval requests or blocked commands for this session yet.',
        strictPolicyHint:
          'Strict single-step, single-use approval only (no batch approval or pre-approval list). Approving a step does not execute it immediately.',
        phase6UnexecutedBadge: 'Approved — Not Executed',
        approveStepBtn: 'Approve This Step',
        denyStepBtn: 'Deny',
        approvingBtn: 'Approving...',
        denyingBtn: 'Denying...',
        commandLabel: 'Command',
        reasonLabel: 'Policy Reason',
        sideEffectsLabel: 'Side Effects',
        artifactsLabel: 'Expected Artifact / Cache Destinations',
        cwdLabel: 'CWD',
        expiresInLabel: 'Expires in',
        expiredLabel: 'Expired',
        ticketNoReuseHint: 'Single-use ticket issued in Rust; cannot be reused or re-approved.',
        blockedNoApproveHint: 'AgentBlock (D-B4): Approval forbidden — no approve action available.',
        ruleLabel: 'Rule',
        permanentBlockBadge: 'Permanent Block',
        v1BlockBadge: 'v1 Restricted',
        teeAppendTitle: 'tee Append to Existing File',
        teeAppendSizeLabel: (bytes) => `current size: ${bytes} bytes`,
        teeOverwriteWarning: (paths) => `This step overwrites existing file(s): ${paths}`,
        teeOverwriteSizeLabel: (bytes) => `current size: ${bytes} bytes`,
        teeOverwriteAckLabel: 'I understand this will overwrite',
        fileCreationFlagLabel: 'New files',
        teeFlagLabel: 'tee',
        flagOn: 'ON',
        flagOff: 'OFF',
        stateLabels: {
          pending: 'Pending Approval (Unexecuted)',
          approved_not_executed: 'Approved · Not Executed',
          consumed: 'Ticket Consumed (Non-reusable)',
          denied: 'Denied (Unexecuted)',
          timed_out: 'Timed Out (Unexecuted)',
        },
      },
      agentRun: {
        title: 'Agent Run',
        description:
          'Start and track the current autonomous run from plan to final structured result.',
        requestPlaceholder: 'Describe the task for Waddle Dock Agent to plan and run...',
        startBtn: 'Start Run',
        startingBtn: 'Starting...',
        generatingTitle: 'Generating plan…',
        generatingCancelHint: 'Cancel becomes available once the run snapshot appears.',
        refreshBtn: 'Refresh Run',
        resumeBtn: 'Resume Run',
        resumingBtn: 'Resuming...',
        cancelBtn: 'Cancel Run',
        cancellingBtn: 'Requesting...',
        cancelRequestedBadge: 'Cancel Requested',
        approvalGuideHint:
          'Approve or deny pending steps in the approval list below, then click Resume Run.',
        deferredBadge: 'Execution Deferred (had_execution_deferred)',
        sessionLockedBadge: 'Session Locked (session_locked)',
        goalLabel: 'Goal',
        progressLabel: (executed: number, total: number) => `Steps: ${executed}/${total}`,
        stepLimitNotice: (planned: number, maxSteps: number) =>
          `This plan has ${planned} steps, but execution stops at the configured limit of ${maxSteps} steps by design.`,
        replansLabel: (count: number) => `Replans: ${count}`,
        revisionLabel: (rev: number) => `Rev ${rev}`,
        stepsTitle: 'Plan Steps',
        noStepsYet: 'No planned steps yet.',
        noOutput: 'No masked output captured.',
        resultTitle: 'Final Result (Authoritative Snapshot)',
        reasonLabel: 'Reason',
        errorLabel: 'Error',
        summarizeBtn: 'Summarize Result',
        summarizingBtn: 'Summarizing...',
        summaryTitle: 'Natural-Language Summary',
        summaryAuxiliaryNote: 'Auxiliary view only — the structured snapshot above is authoritative.',
        summaryFailed: 'Failed to generate auxiliary summary.',
        exportBtn: 'Save Result to File',
        exportingBtn: 'Saving...',
        exportSaved: (path: string) => `Saved to: ${path}`,
        exportFailed: 'Failed to save result file.',
        stateLabels: {
          created: 'Created',
          planning: 'Planning',
          awaiting_approval: 'Awaiting Approval',
          running: 'Running',
          reviewing: 'Reviewing',
          completed: 'Completed',
          failed: 'Failed',
          cancelled: 'Cancelled',
        },
      },
      history: {
        subViewLabel: 'History view selector',
        commandHistoryTab: 'Command History',
        auditLogTab: 'Agent Audit Log',
        watchdogAuditTab: 'Watchdog Audit',
        refresh: 'Refresh history',
        searchPlaceholder: 'Search commands, output, or path...',
        statusFilterLabel: 'Filter by execution status',
        sessionFilterLabel: 'Filter by session',
        statusAll: 'All Statuses',
        statusCompleted: 'Completed (0)',
        statusFailed: 'Failed',
        statusInterrupted: 'Interrupted',
        statusUnknown: 'Unknown',
        sessionAll: 'All Sessions',
        sessionCurrent: 'Current Session',
        deleteBeforeLabel: 'Retention threshold to delete',
        age24h: 'Older than 24h',
        age7d: 'Older than 7d',
        age30d: 'Older than 30d',
        deleteOlderBtn: 'Prune',
        clearAllBtn: 'Clear All',
        confirmDeleteBefore: (label: string) =>
          `Delete all command history records ${label.toLowerCase()}?`,
        confirmClearAll: 'Delete all command history records?',
        auditPreservedNote: 'Agent Audit Log entries are separated and will not be deleted.',
        confirmDelete: 'Confirm Delete',
        cancel: 'Cancel',
        loading: 'Loading...',
        emptyHistory: 'No command execution records found.',
        emptyAuditLog: 'No agent audit log entries recorded yet.',
        emptyWatchdogAudit: 'No watchdog audit entries recorded yet.',
        prevPage: 'Previous page',
        nextPage: 'Next page',
        dbStatsTooltip: 'SQLite history database size',
        corruptionRecoveredNotice:
          'Corrupted history database was quarantined and recreated automatically.',
        auditLogReadOnlyNote:
          'Agent policy and approval records (separated from terminal command history).',
        watchdogAuditReadOnlyNote:
          'Read-only Watchdog diagnosis & suppression audit log (append-only, separated from Agent Audit Log and command history).',
        watchdogDiagnosisCardBadge: 'Diagnosis',
        watchdogSuppressedCount: (count: number) => `Suppressed ×${count}`,
        watchdogFirstSeen: 'First seen',
        watchdogLastSeen: 'Last seen',
        watchdogDetail: 'Detail',
        watchdogRequestId: 'Request ID',
        watchdogClusterId: 'Cluster ID',
        watchdogSessionId: 'Session ID',
        insert: 'Insert to Input',
        insertBlocked: 'Blocked by Policy',
        copy: 'Copy',
        copied: 'Copied',
        deleteRow: 'Delete record',
        cwd: 'CWD',
        origin: 'Origin',
        source: 'Source',
        sourceLabels: {
          user: 'Terminal',
          pipeline: 'Pipeline',
          agent: 'Agent',
        },
        sourceDescriptions: {
          user: 'Captured from terminal (OSC 633). For Pipeline runs, this is the terminal-side record paired with the Engine record.',
          pipeline: 'Pipeline execution record (recorded by Engine).',
          agent: 'Agent execution record (recorded by Engine).',
        },
        trust: 'Trust',
        duration: 'Duration',
        startedAt: 'Started',
        output: 'Masked Output',
        noOutput: 'No captured output',
        truncated: 'truncated',
        showMoreOutput: 'Show full stored output',
        showLessOutput: 'Collapse output',
        policySafe: 'Safe',
        policyReview: 'Review Required',
        policyBlock: 'Blocked',
        policyEvaluating: 'Evaluating command policy...',
        policyEvalError: 'Policy evaluation failed; insertion blocked.',
        inconsistent: 'Execution state mismatch recorded',
        relatedEvents: 'Session Context',
        redactedInsertHint:
          'Contains masked secrets ([REDACTED_*]). Replace placeholders before pressing Enter.',
        noCommandText: '(command text unavailable)',
        insertedNotice: 'Inserted into active terminal input. Press Enter to execute.',
        insertedReviewNotice:
          'Inserted into terminal input for manual review before running.',
        dismissNotification: 'Dismiss notification',
        deletedCountNotice: (count: number) => `Deleted ${count} record(s).`,
      },
    },
    errorBanner: {
      detected: (command) => `Command \`${command}\` failed with an error`,
      autoAnalyzing: 'Watchdog analysing...',
      quickFixTooltip: '1-Click Quick Fix: Run suggested command immediately',
      quickFixLabel: '⚡ 1-Click Fix',
      investigateBtn: 'Analyse & Fix with AI',
      details: 'Details',
      cause: 'Cause:',
      uncertainties: 'Uncertainties:',
      diagnosisUnavailable: (kind) => `Watchdog diagnosis unavailable (${kind})`,
      watchdogDisabled: 'Watchdog is disabled in terminal settings',
      explanation: 'Explanation:',
      fixCommand: 'Fix:',
      insertFix: 'Insert',
      runFix: 'Run Fix',
      analysisFailed: 'Failed to analyse error',
      checkConnection: 'Please check your AI API settings or network connection.',
    },
    statusBar: {
      copyPathTooltip: 'Click to copy path',
      shellIntegrationOffTooltip: 'Shell Integration: Off (disabled in settings / click to open)',
      shellIntegrationAutoTooltip: 'Shell Integration: Auto (waiting for session)',
      secretMaskingActiveTooltip: 'Real-time Secret Masking Active',
      blocked: 'Blocked',
      gitRepoTooltip: 'Git repository',
      gitModified: 'modified files',
      gitUntracked: 'untracked files',
      gitAhead: (count) => `${count} commit(s) ahead of remote`,
      gitBehind: (count) => `${count} commit(s) behind remote`,
      gitConflicted: (count) => `${count} merge conflict(s)`,
      aiPromptTooltip: 'Open AI Command Generator (Ctrl+K)',
      aiSettingsTooltip: 'Click to change AI settings',
      aiStatusOnline: 'Online',
      aiStatusOffline: 'Offline',
      aiStatusUnknown: 'Unknown',
      aiStatusChecking: 'Checking...',
      aiConnectionTooltipHeader: (status) => `AI Connection: ${status}`,
      aiConnectionEndpoint: (endpoint) => `Endpoint: ${endpoint}`,
      aiConnectionLastChecked: (time) => `Last checked: ${time}`,
      aiConnectionNotChecked: 'Not checked yet',
      aiConnectionError: (error) => `Error: ${error}`,
      aiConnectionLatency: (ms) => `Latency: ${ms}ms`,
      aiConnectionClickHint: 'Click to check connection',
    },
    gitPopover: {
      title: 'Git Status & Staging',
      branch: 'Branch',
      switchBranch: 'Switch branch...',
      stagedChanges: 'Staged Changes',
      unstagedChanges: 'Changes',
      untrackedFiles: 'Untracked Files',
      noChanges: 'Working tree clean, no changes',
      stageAll: 'Stage All',
      unstageAll: 'Unstage All',
      commitMessagePlaceholder: 'Commit message (e.g., feat: add new feature)...',
      commitBtn: 'Commit',
      committing: 'Committing...',
      generateAiCommit: 'AI Generate Commit (commitlint)',
      generatingAiCommit: 'AI generating commit message (commitlint)...',
      discardConfirm: (file) => `Discard all changes to "${file}"? This action cannot be undone.`,
      discardTooltip: 'Discard changes',
      viewDiffTooltip: 'View Diff',
      stageTooltip: 'Stage changes',
      unstageTooltip: 'Unstage changes',
      aheadBehind: (ahead, behind) => `${ahead} ahead, ${behind} behind remote`,
      conflictedFiles: 'Merge Conflicts',
      pull: 'Pull',
      pulling: 'Pulling...',
      pullTooltip: 'Pull latest changes from remote (git pull)',
      pullSuccess: 'Pull completed successfully',
      push: 'Push',
      pushing: 'Pushing...',
      pushTooltip: 'Push local commits to remote (git push)',
      pushSuccess: 'Push completed successfully',
      authTipTitle: 'GitHub Auth Tip',
      authTipDesc: 'Check that your SSH key (~/.ssh/id_ed25519) is configured on GitHub or run "gh auth login" in the terminal.',
      commitlintValidTooltip: 'commitlint: Valid Conventional Commit',
      commitlintRuleTooltip: 'commitlint rule: <type>: <subject> (lowercase, no trailing dot)',
    },
    diffViewer: {
      title: (file) => `Diff: ${file}`,
      stagedBadge: 'Staged (INDEX)',
      unstagedBadge: 'Working Tree',
      stageFile: 'Stage File',
      unstageFile: 'Unstage File',
      discardFile: 'Discard Changes',
      noDiff: 'No diff available or file is identical.',
    },
    settings: {
      modalTitle: 'Waddle Settings & Licenses',
      languageSectionTitle: 'Language / 言語',
      languageLabel: 'Interface & Message Language',
      languages: {
        enUS: 'English (US)',
        enGB: 'English (UK / GB)',
        ja: '日本語 (Japanese)',
      },
      aiSectionTitle: 'Local AI Backend',
      aiBackendLabel: 'AI Backend Provider',
      aiBackendOllamaOption: 'Ollama (http://127.0.0.1:11434)',
      aiBackendOpenAiCompatOption: 'OpenAI-Compatible API (llama.cpp / LM Studio)',
      aiStatusConnected: (label, ver, count, latencyMs) =>
        `${label} Connected${ver ? ` (v${ver})` : ''} - ${count} models${typeof latencyMs === 'number' ? ` · ${latencyMs}ms` : ''}`,
      aiStatusUnauthorized: 'Authentication Failed (401/403)',
      aiStatusPolicyBlocked: 'Blocked by Local-Only Policy (127.0.0.1 only)',
      aiStatusDisconnected: 'Local AI Backend Disconnected',
      aiStatusError: 'Connection Error',
      aiCheckConnectionBtn: 'Check Connection & Models',
      aiNoModelsWarning: 'No models returned by the backend. Load or pull a model before selecting.',
      aiLegacyLocalhostTitle: 'Legacy "localhost" endpoint detected',
      aiLegacyLocalhostDesc: 'Only literal 127.0.0.1 with an explicit port (1024-65535) is permitted. Automatic silent rewriting is disabled.',
      aiMigrateLocalhostBtn: 'Switch to 127.0.0.1',
      aiAuthTitle: 'API Authentication (Bearer Token)',
      aiAuthConfiguredBadge: 'Token Configured (0600 Protected)',
      aiAuthNotRequiredBadge: 'Not Configured',
      aiAuthPlaceholder: 'Enter new Bearer token (never shown again once saved)',
      aiAuthSaveBtn: 'Save Token',
      aiAuthClearBtn: 'Clear Token',
      aiAuthHint: 'Stored separately in ~/.config/waddle/ai_credentials.json (0600) and never returned to the UI or logs.',
      ollamaConnected: (ver, count) => `Ollama Connected (v${ver || '0.x'}) - ${count} models available`,
      ollamaDisconnected: 'Ollama is not running or connected',
      ollamaRefetch: 'Refetch Models',
      ollamaHint: '💡 How to start Ollama: In another terminal, run `ollama serve`, then run `ollama pull llama3.2` or `ollama pull deepseek-r1`.',
      ollamaEndpointLabel: 'Ollama Endpoint URL (127.0.0.1:<port>)',
      openAiCompatEndpointLabel: 'OpenAI-Compatible Endpoint URL (127.0.0.1:<port>[/v1])',
      ollamaRemoteWarning: '⚠️ Local-Only Enforcement: Only IPv4 127.0.0.1 with explicit non-privileged port 1024-65535 is permitted.',
      ollamaModelLabel: 'Ollama Model',
      openAiCompatModelLabel: 'OpenAI-Compatible Model ID',
      temperatureLabel: (temp) => `Generation Temperature (${temp})`,
      fileWritePolicyTitle: 'File Creation & tee Permissions (D-P10-16)',
      fileWritePolicyHint:
        'Deletion and overwriting stay blocked (except tee overwrite, which requires explicit confirmation). Defaults are off.',
      fileWriteAgentGroup: 'Agent',
      fileWritePipelineGroup: 'Pipeline',
      agentAllowFileCreationLabel: 'Allow Agent to create new files (Review)',
      agentAllowFileCreationDesc:
        'Relaxes touch, single-target cp, mkdir, and >, >>, &> redirections to Review only when the destination does not exist.',
      agentAllowTeeLabel: 'Allow Agent to write files with tee (Review)',
      agentAllowTeeDesc:
        'New targets require Review; -a append shows file size; overwrite requires explicit acknowledgement. Deletion and overwriting stay blocked (except tee overwrite).',
      pipelineAllowFileCreationLabel: 'Allow Pipelines to create new files (Review)',
      pipelineAllowFileCreationDesc:
        'Same rule for Pipelines only. Never promoted to Safe — always requires approval.',
      pipelineAllowTeeLabel: 'Allow Pipelines to write files with tee (Review)',
      pipelineAllowTeeDesc:
        'Same tee rule for Pipelines only. Never promoted to Safe — overwrite requires explicit acknowledgement.',
      terminalSectionTitle: 'Terminal Appearance',
      themeLabel: 'Colour Theme',
      neonThemesGroup: '⚡ High-Voltage Neon Themes',
      classicThemesGroup: 'Classic & Pro Themes',
      neonBadge: '⚡ NEON',
      fontLabel: 'Font Family',
      customFontPlaceholder: "e.g. 'Hack', 'MesloLGS NF', monospace",
      fontSizeLabel: 'Font Size (px)',
      cursorStyleLabel: 'Cursor Style',
      cursorBlock: 'Block',
      cursorUnderline: 'Underline',
      cursorBar: 'Bar',
      wallpaperLabel: 'Background Wallpaper',
      wallpaperNone: 'None (Default dark background)',
      wallpaperOfficial: 'Waddle Official (Official Wallpaper)',
      wallpaperCustom: 'Custom Image (File Picker / Path)...',
      wallpaperCustomPlaceholder: 'e.g. /home/user/Pictures/wallpaper.jpg or https://...',
      wallpaperOpacityLabel: (percent) => `Image Opacity (${percent}%)`,
      wallpaperBlurLabel: (px) => `Background Blur (${px}px)`,
      cancelBtn: 'Cancel',
      saveBtn: 'Save Settings',
      savedBtn: 'Saved!',
      gitSectionTitle: 'Git & GitHub Integration',
      gitEnabledLabel: 'Enable Git Integration',
      gitEnabledDesc: 'Monitors local repository status, enables branch switching, staging, AI commit generator, and diff viewer. When disabled, git background processes are stopped.',
      githubRestrictionLabel: 'Restrict to GitHub Only (Policy)',
      githubRestrictionDesc: 'Strictly restricts Git remote connections to GitHub (github.com). Connections to non-GitHub remotes such as GitLab or custom servers are blocked to protect privacy.',
      nonGithubRemoteWarning: (remote) => `Non-GitHub remote detected (${remote}). Connections are restricted by security policy.`,
      kittySectionTitle: 'Kitty Graphics Protocol',
      kittyEnabledLabel: 'Enable Graphics Protocol',
      kittyEnabledDesc: 'Allows CLI and TUI tools (fastfetch, yazi, neovim image.nvim, etc.) to render inline graphics directly onto the canvas.',
      kittyMaxDimensionLabel: 'Max Image Dimension (px)',
      kittyMaxDimensionDesc: 'Protects against decompression bombs (1024 - 8192 px, default: 4096 px).',
      kittyMaxPayloadLabel: 'Max Payload Limit (MB)',
      kittyMaxPayloadDesc: 'Maximum cumulative Base64 transfer limit per image request (4 - 64 MB, default: 16 MB).',
      kittyCacheLimitLabel: 'Texture Cache Limit (MB)',
      kittyCacheLimitDesc: 'Maximum VRAM/RAM cache size managed via LRU eviction (64 - 1024 MB, default: 256 MB).',
      kittyAllowedDirLabel: 'Allowed Local Image Directory (Sandbox)',
      kittyAllowedDirDesc: 'Strict sandbox for local file references (t=f). Only files inside this path and subdirectories can be read (default: $HOME/Pictures).',
      kittyAllowedDirWarning: 'System-critical directory detected! File access outside safe sandbox paths will be blocked.',
      testPlanSectionTitle: 'Quality Assurance & Test Plan',
      testPlanCardTitle: 'Interactive Test Verification Form',
      testPlanCardDesc: 'Run, verify, and document all 81 automated and manual test cases covering PTY, splits, AI, Git, Kitty Graphics, and security controls.',
      testPlanBtn: 'Open Test Form',
      editorSectionTitle: 'Editor Settings',
      editorAutosaveLabel: 'Auto-backup (AutoSave)',
      editorAutosaveDesc: 'Automatically backup uncommitted changes to ~/.cache/waddle/autosave/ every 120 seconds',
      historySectionTitle: 'Command History & Retention',
      historyRetentionLabel: 'Retention Period (Days)',
      historyRetentionDesc: 'Automatically prune command history older than this many days (7–90 days; unlimited disabled for security).',
      historyLimitsInfo: 'Caps: max 50 MB / 10,000 records (oldest FIFO), max 64 KB masked output per entry.',
      aboutSectionTitle: 'About / Licenses',
      aboutAppName: 'Waddle',
      aboutTagline: 'AI-native Linux terminal environment',
      aboutDescription:
        'Waddle is an open-source, AI-integrated terminal emulator for Linux, providing local AI assistance, high-performance PTY streaming, an embedded config editor, and strict security isolation.',
      aboutWaddleLicense: 'Waddle itself is open-source software released under the MIT License.',
      acknowledgementsTitle: 'Acknowledgements',
      acknowledgementsIntro:
        'Waddle is built with and inspired by open-source projects including Tauri, React, Prism.js, xterm.js, Lucide Icons, Rust, and Vite.',
      projectTauriDesc: 'Application framework bridging Rust and modern web technologies.',
      projectReactDesc: 'Declarative component-based UI library powering Waddle’s interface.',
      projectRustDesc: 'Fast, memory-safe systems programming language powering the terminal core.',
      projectViteDesc: 'Next-generation high-performance frontend build tooling and dev server.',
      projectXtermDesc: 'Full-featured terminal front-end component in the browser.',
      projectPrismDesc: 'Lightweight, extensible syntax highlighting engine for the embedded editor.',
      projectLucideDesc: 'Clean, consistent open-source iconography library.',
      licensesSectionTitle: 'Licenses & Third-Party Compliance',
      licensesWaddleDesc:
        'Waddle’s source code is licensed under the MIT License. The full license text is available in the root LICENSE file.',
      licensesThirdPartyDesc:
        'All third-party Rust crates and Node.js dependencies are governed by permissive open-source licenses (MIT, Apache-2.0, BSD, etc.) and continuously validated against strict license policies via cargo-deny in CI/CD. System desktop libraries (GTK 3, WebKitGTK) are dynamically linked from the host operating system and are not bundled.',
      licensesAuthoritativeDesc:
        'The in-app information is provided for convenience and does not replace the authoritative license files and licensing documentation distributed with the source tree. For complete licensing policies and dependency license extraction instructions, refer to LICENSES.md.',
      fontsPolicyTitle: 'Fonts & Visual Assets',
      fontsPolicyDesc:
        'Waddle supports locally installed Nerd Fonts but does not bundle or redistribute Nerd Font files. Users are responsible for obtaining and licensing fonts installed on their system.',
      assetsPolicyDesc:
        'Custom SVG artwork and wallpapers in Waddle are original project assets released under the MIT License. UI icons are provided by Lucide Icons under the MIT License.',
      viewLicensesDocBtn: 'View LICENSES.md',
      viewLicenseFileBtn: 'View LICENSE (MIT)',
      viewRepoBtn: 'GitHub Repository',
    },
    errorBoundary: {
      fallbackTitle: 'An error occurred in the component',
      retry: 'Retry',
    },
    security: {
      dangerousWarningTitle: 'Dangerous Command Warning',
      dangerousWarningDesc: 'This command contains potentially destructive operations (file deletion, system modification, or elevated privileges). Are you sure you want to execute it directly?',
      dangerousConfirmRun: 'Execute Anyway',
      dangerousSafeInsert: 'Insert into Terminal (Safe)',
    },
    terminal: {
      search: 'Search in Terminal',
      searchPlaceholder: 'Find in terminal (Enter / Shift+Enter)...',
      matchCase: 'Match Case',
      useRegex: 'Use Regular Expression',
      prevMatch: 'Previous Match',
      nextMatch: 'Next Match',
      closeSearch: 'Close Search (Esc)',
    },
    pipeline: {
      evaluating: 'Evaluating pipeline policy...',
      executing: 'Executing pipeline...',
      awaitingApprovalTitle: 'Awaiting Approval',
      awaitingApprovalHint:
        'Review and approve this pipeline in the Approvals panel (Agent tab), then click Check Status or Run again.',
      approvedReadyTitle: 'Approved — Ready to Run',
      approvedReadyHint:
        'Approval does not execute automatically. Click Run Approved Pipeline to execute once.',
      blockedTitle: 'Blocked by Policy',
      deniedNotice: 'Approval was denied. Pipeline was not executed.',
      timedOutNotice: 'Approval expired. Pipeline was not executed.',
      resultTitle: 'Execution Result',
      resultStatusLabel: 'Status',
      resultExitCodeLabel: 'Exit code',
      resultDurationLabel: 'Duration',
      resultLastStageNote:
        'Exit code is from the last stage only — a failure in an earlier stage is not reflected here',
      errorTitle: 'Pipeline Error',
      noSessionError: 'No active terminal session is available.',
      checkApprovalBtn: 'Check Status',
      runApprovedBtn: 'Run Approved Pipeline',
      fileCreationFlagLabel: 'New files',
      teeFlagLabel: 'tee',
      flagOn: 'ON',
      flagOff: 'OFF',
      presetsLabel: 'Presets:',
      presetNames: [
        'Top 10 IPs (access log)',
        'Largest Disk Usage',
        'Top Memory Processes',
        'Git Commits by Author',
        'Extract JSON Array (jq)',
      ],
      stagePlaceholder: "e.g. grep 'error'",
      stageCommandAria: (index) => `Stage ${index} command`,
      moveUp: 'Move stage up',
      moveDown: 'Move stage down',
      removeStage: 'Remove stage',
      addPipe: 'Add Pipe (|)',
      previewLabel: 'Composed Command Preview:',
      emptyPreviewHint: '# Enter command steps',
      copyCommand: 'Copy Command',
      copied: 'Copied!',
      runInTerminal: 'Run in Terminal',
    },
    richPreview: {
      copy: 'Copy',
      copied: 'Copied',
      filterPlaceholder: 'Filter table rows...',
      rowCount: (shown, total, cols) => `Showing ${shown} / ${total} rows (${cols} cols)`,
      readFailed: (error) => `(Failed to read file: ${error})`,
    },
  },

  ja: {
    common: {
      cancel: 'キャンセル',
      save: '保存',
      saving: '保存中...',
      saved: '保存完了！',
      close: '閉じる',
      delete: '削除',
      create: '作成',
      clear: 'クリア',
      loading: '読み込み中...',
      retry: '再試行',
      error: 'エラー',
      browse: '参照...',
      copy: 'コピー',
      copied: 'コピー完了！',
      run: '実行',
      insert: '挿入',
      insertTooltip: 'プロンプトへ挿入（実行しない）',
    },
    titleBar: {
      files: 'Files',
      filesTooltip: 'ファイルツリーサイドバーの表示切替 (Ctrl+B)',
      layout: '分割',
      layoutTooltip: '画面分割レイアウトを選択 (Alt+L, Alt+1~4)',
      editor: 'Editor',
      editorTooltip: '簡易内蔵エディタの表示切替 (Ctrl+E)',
      copilot: 'Dock',
      copilotTooltip: 'Waddle Dock サイドバーの表示切替',
      settings: 'Settings',
      settingsTooltip: '設定 (Ctrl+,)',
      newTabTooltip: '新規タブ (Ctrl+T)',
      closeTabTooltip: 'タブを閉じる',
      refreshAll: 'リフレッシュ',
      refreshAllTooltip: '全タブ・ペイン・作業ディレクトリを初期状態にリフレッシュ',
      testPlan: 'テスト検証',
      testPlanTooltip: '包括的検証テスト入力フォームを開く',
      refreshModalTitle: 'ワークスペース全体をリフレッシュしますか？',
      refreshModalDesc: '開いているすべてのタブと分割ペインを閉じ、実行中のプロセスを終了して、セッション保存状態をクリアし、ホームディレクトリの新規単一ターミナルに戻します。',
      refreshModalBulletTabs: 'すべてのタブと分割ペインを閉じる',
      refreshModalBulletProcess: '実行中のターミナルプロセスを終了',
      refreshModalBulletStorage: 'セッション保存状態をクリア',
      refreshModalBulletCwd: '作業ディレクトリを初期ホームディレクトリにリセット',
      refreshModalWarning: '未保存の作業内容や実行中のバックグラウンドタスクは失われます。',
      refreshModalConfirm: 'すべてリフレッシュ',
      refreshModalCancel: 'キャンセル',
    },
    panes: {
      layoutSelectorTitle: '画面分割レイアウト',
      single: '単一ペイン (全画面)',
      split2H: '左右2分割 (2列)',
      split2V: '上下2分割 (2段)',
      split3LeftMain: '左メイン ＋ 右2段',
      split3TopMain: '上メイン ＋ 下2列',
      split3H: '左右3列並列',
      split3V: '上下3段並列',
      grid4: '2×2グリッド (4分割)',
      split4LeftMain: '左メイン ＋ 右3段',
      split4H: '左右4列並列',
      paneCount1: '1ペイン',
      paneCount2: '2分割',
      paneCount3: '3分割',
      paneCount4: '4分割',
      zoomPane: 'アクティブペインを最大化 (Alt+1)',
      restorePane: '分割レイアウトに戻す',
      closePane: 'ペインを閉じる (Ctrl+Shift+W)',
      activePaneBadge: 'アクティブ',
      toggle4Split: '4分割グリッド (Alt+4)',
      createPtyFailed: (detail: string) => `ターミナルセッションの作成に失敗しました: ${detail}`,
      layoutPartialFailure: (created: number, requested: number, detail: string) =>
        `要求された ${requested} ペイン中 ${created} ペインのみ作成できました（${detail}）。実際のペイン数に合わせてレイアウトを調整しました。`,
      dismissError: '閉じる',
    },
    fileTree: {
      title: 'ファイル',
      newFile: '新規ファイル作成',
      newFolder: '新規フォルダ作成',
      showHidden: '隠しファイルを表示',
      hideHidden: '隠しファイルを非表示',
      refresh: 'ツリー再読込',
      collapseAll: 'すべて折りたたむ',
      closeSidebar: 'サイドバーを閉じる (Ctrl+B)',
      searchPlaceholder: 'ファイルを検索...',
      newFilePlaceholder: '新しいファイル名...',
      newFolderPlaceholder: '新しいフォルダ名...',
      openInEditor: '内蔵エディタで開く',
      insertPath: 'ターミナルにパスを挿入',
      deleteConfirm: (type, name) => `本当にこの${type}「${name}」を削除しますか？`,
      folderType: 'フォルダ',
      fileType: 'ファイル',
      emptyFolder: '(空のフォルダ)',
      noMatchingFiles: '該当ファイルなし',
      createFailed: '作成に失敗しました: ',
      deleteFailed: '削除に失敗しました: ',
      noDirectory: 'ディレクトリ情報がありません',
      rename: '名前の変更',
      renamePlaceholder: '新しい名前...',
      renameFailed: '名前の変更に失敗しました: ',
      revealInFileManager: 'ファイルマネージャーで表示',
      copyRelativePath: '相対パスをコピー',
      copyAbsolutePath: '絶対パスをコピー',
      loadMore: (remaining) => `さらに読み込む (残り ${remaining} 件)...`,
      richPreview: 'リッチプレビュー (Rich Preview)',
      rootLabel: 'ルート (/)',
    },
    editor: {
      title: 'Editor',
      aiEdit: 'AI Edit',
      aiEditTooltip: 'AI Code Assistant (Ctrl+Shift+K)',
      runTooltip: 'Run in Terminal',
      saveTooltip: 'Save file (Ctrl+S)',
      closeTooltip: 'エディタを閉じる',
      pathPlaceholder: 'ファイルパス (例: script.sh または /path/to/file)',
      selectPlaceholder: 'ファイル選択...',
      textareaPlaceholder: '# スクリプトやコードをここに入力... (Ctrl+Sで保存, Ctrl+Shift+KでAI編集)',
      reloadFilesTooltip: 'ディレクトリのファイルを再取得',
      openFailed: 'ファイルを開けませんでした: ',
      aiModalTitle: 'AI Code Assistant',
      aiPromptPlaceholder: 'コードへの指示を入力 (例: エラーハンドリングを追加して, 非同期処理にリファクタリングして, コメントを追加して)',
      applyAiEdit: 'AIで編集を適用',
      aiGenerateProposal: '提案を生成',
      aiBackToPrompt: '戻る',
      aiProposalPreviewLabel: '提案コードのプレビュー',
      aiGenerationModeLabel: '生成モード',
      aiModeInsert: 'スニペット生成（挿入 / 追記向け）',
      aiModeFullFile: 'ファイル全体を編集',
      aiTargetLabel: '適用範囲',
      aiTargetSelectionBadge: (chars: number) => `選択範囲のみ置換 (${chars}文字)`,
      aiTargetCursor: 'カーソル位置に挿入',
      aiTargetAppend: 'ファイル末尾に追記',
      aiTargetFullFile: 'ファイル全体を置換',
      aiReplaceFullFileWarning: '注意: 現在のファイル全体を上記の提案内容で置き換えます。',
      readOnlyBadge: 'Read-Only',
      readOnlyTooltip: 'このファイルは閲覧専用（Read-Only）です',
      find: '検索',
      replace: '置換',
      replaceAll: 'すべて置換',
      findPlaceholder: '完全一致検索...',
      replacePlaceholder: '置換後の文字列...',
      matchCase: '大文字/小文字を区別',
      previousMatch: '前の一致 (Shift+Enter)',
      nextMatch: '次の一致 (Enter)',
      closeSearch: '検索バーを閉じる (Esc)',
      noMatches: '一致なし',
      maxTabsExceeded: '一度に開けるタブは最大 5 件までです。不要なタブを閉じてから再度お試しください。',
      maxTabsTitle: '上限超過',
      unsavedTitle: '未保存の変更',
      unsavedMessage: '保存されていない変更があります。破棄して閉じますか？',
      confirmCloseAllDirtyMessage: '保存されていない変更があるタブが存在します。破棄してエディタを閉じますか？',
      discardAndClose: '破棄して閉じる',
      relativeSecondsAgo: (count) => `${count}秒前`,
      relativeMinutesAgo: (count) => `${count}分前`,
      relativeHoursAgo: (count) => `${count}時間前`,
      relativeDaysAgo: (count) => `${count}日前`,
      recoveryRestoredToast: '前回の未保存バックアップデータを復元しました',
      replacedCountToast: (count) => `${count} 箇所を置換しました`,
      selectionCopiedToast: '選択範囲をコピーしました',
      selectionCutToast: '選択範囲を切り取りました',
      unsavedChangesTooltip: '未保存の変更',
      symlinkTooltip: 'シンボリックリンク',
      richPreviewTooltip: 'リッチプレビュー (Markdown / CSV / JSON)',
      previewLabel: 'プレビュー',
      noTabsOpen: 'タブが開かれていません',
      createNewFile: '新規ファイルを作成',
      contextCut: '切り取り',
      contextCopy: 'コピー',
      contextPaste: '貼り付け',
      contextSelectAll: 'すべて選択',
      contextRunInTerminal: 'ターミナルで実行',
      recoveryTitle: 'リカバリ検知',
      recoveryMessage: '前回の未保存バックアップデータが見つかりました。復元しますか？',
      restoreBackup: '復元する',
      discardBackup: '破棄する',
      newTab: '新規ファイル',
      closeTab: 'タブを閉じる',
      secretsDetected: (count: number) => `${count} 件のシークレットを検知`,
      maskSecretsTooltip: 'シークレットを伏字マスク',
      unmaskSecretsTooltip: 'シークレットを平文表示',
      secretMaskOn: 'マスク ON',
      secretMaskOff: 'マスク OFF',
      secretMaskProtected: '伏字で保護中',
      secretMaskExposed: '平文表示中・漏洩注意',
      restoreBtn: (count: number) => `復元 (${count})`,
      backupHistoryTitle: 'バックアップ履歴',
      backupHistorySubtitle: '最大6世代の自動保存スナップショット',
      latestBadge: '最新',
      restoreAction: '復元',
      restoreSuccessToast: (timeStr: string) =>
        `[復元完了] ${timeStr} の自動バックアップから復元しました。保存するには Ctrl+S を押してください。`,
      noBackups: '利用可能なバックアップはありません',
    },
    aiCommand: {
      promptPlaceholder: 'やりたいことを自然言語で入力 (例: 直近のコミットを取り消したい, 8080番ポートを使っているプロセスを終了)',
      generate: '生成',
      dangerous: 'DANGEROUS',
      dangerousTooltip: '注意: 破壊的操作を含むコマンド',
      alternatives: '代替案:',
      insertBtn: 'ターミナルに挿入',
      insertTooltip: 'ターミナルへ挿入（実行しない）',
      runBtn: '実行',
    },
    copilot: {
      title: 'Waddle Dock',
      contextBadge: 'ターミナルコンテキスト',
      promptPlaceholder: '質問を入力... (例: jqコマンドの使い方, エラーの解説)',
      welcomeMessage:
        'こんにちは！Waddle AI アシスタントです。\nターミナルでの作業やトラブルシューティング、コマンドの生成など何でもご相談ください。\n\n例:\n- `カレントディレクトリ内の重複ファイルを探すコマンドは？`\n- `直前のエラー出力を解説して`\n- `このプロジェクトのビルド手順を教えて`',
      exportChat: 'チャット履歴をエクスポート',
      exportMarkdown: 'Markdown形式で保存 (.md)',
      exportJson: 'JSON形式で保存 (.json)',
      recentError: '直前のエラー:',
      askFixBtn: 'エラー修正を質問',
      askFixPrompt: (command: string, errSnippet: string) =>
        `直前のコマンド \`${command}\` で以下のエラーが発生しました。原因と具体的な修正コマンドを教えてください:\n\n\`\`\`\n${errSnippet}\n\`\`\``,
      openInEditor: (target: string) => `エディタで開く (${target})`,
      commandMode: {
        modeToggleLabel: '入力モード',
        chatLabel: 'Chat',
        commandLabel: 'コマンド生成',
        resultTitle: '生成されたコマンド',
        errorPrefix: 'コマンド生成に失敗しました',
      },
      tabs: {
        chat: 'Chat',
        agent: 'Agent',
        history: 'History',
        pipeline: 'Pipeline',
      },
      agentTab: {
        title: '自律 Agent モード',
        description:
          'ステップ単位の厳格な AgentReview 承認フロー（D-A3）。承認だけでは実行されず、承認済みステップは Run の再開時に実行されます。',
        statusBadge: 'ステップ毎の承認',
        refresh: '承認リストを表示',
        emptyState: '承認待ちまたは AgentBlock のステップはまだありません。',
        strictPolicyHint:
          'ステップ毎の単回承認のみ有効（一括承認・事前許可なし）。承認のみでは実行されません。',
        phase6UnexecutedBadge: '承認済み・未実行',
        approveStepBtn: 'このステップを承認',
        denyStepBtn: '拒否',
        approvingBtn: '承認中...',
        denyingBtn: '拒否中...',
        commandLabel: '対象コマンド全文',
        reasonLabel: '評価理由',
        sideEffectsLabel: '想定副作用',
        artifactsLabel: '想定成果物・キャッシュ保存先',
        cwdLabel: '作業ディレクトリ (CWD)',
        expiresInLabel: '有効期限まで',
        expiredLabel: '期限切れ',
        ticketNoReuseHint: '単回チケット発行済み（Rust 側保持・再利用や再承認は不可）',
        blockedNoApproveHint: 'AgentBlock (D-B4): 承認対象外のため承認ボタンは表示されません。',
        ruleLabel: 'ルール',
        permanentBlockBadge: '恒久禁止',
        v1BlockBadge: 'v1 制限',
        teeAppendTitle: '既存ファイルへの tee 追記',
        teeAppendSizeLabel: (bytes) => `現在サイズ: ${bytes} bytes`,
        teeOverwriteWarning: (paths) => `このステップは既存ファイル ${paths} を上書きします`,
        teeOverwriteSizeLabel: (bytes) => `現在サイズ: ${bytes} bytes`,
        teeOverwriteAckLabel: '上書きを理解した',
        fileCreationFlagLabel: '新規作成',
        teeFlagLabel: 'tee',
        flagOn: 'ON',
        flagOff: 'OFF',
        stateLabels: {
          pending: '承認待ち（未実行）',
          approved_not_executed: '承認済み・未実行',
          consumed: 'チケット消費済み（再利用不可）',
          denied: '拒否済み（未実行）',
          timed_out: 'タイムアウト（未実行）',
        },
      },
      agentRun: {
        title: 'Agent 実行（開始〜結果）',
        description:
          '現在の Agent run を開始し、計画・進行・承認待ち・最終結果を構造化スナップショットで確認します。',
        requestPlaceholder: 'Agent に依頼するタスクを入力...',
        startBtn: 'Run を開始',
        startingBtn: '開始中...',
        generatingTitle: '計画を生成中…',
        generatingCancelHint: 'キャンセルは run のスナップショットが表示されてから使えます。',
        refreshBtn: '状態更新',
        resumeBtn: '再開',
        resumingBtn: '再開中...',
        cancelBtn: 'キャンセル',
        cancellingBtn: '要求中...',
        cancelRequestedBadge: 'キャンセル要求中',
        approvalGuideHint:
          '承認待ちのステップは下の承認一覧で承認／拒否してから「再開」を押してください。',
        deferredBadge: '実行保留あり (had_execution_deferred)',
        sessionLockedBadge: 'セッションロック中 (session_locked)',
        goalLabel: '目標',
        progressLabel: (executed: number, total: number) => `実行済み: ${executed}/${total}`,
        stepLimitNotice: (planned: number, maxSteps: number) =>
          `この計画は ${planned} ステップありますが、仕様により実行は上限の ${maxSteps} ステップまでです。`,
        replansLabel: (count: number) => `再計画: ${count}`,
        revisionLabel: (rev: number) => `計画 Rev ${rev}`,
        stepsTitle: '計画ステップ',
        noStepsYet: '計画ステップはまだありません。',
        noOutput: '記録されたマスク済み出力はありません。',
        resultTitle: '最終結果（正本スナップショット）',
        reasonLabel: '終了理由',
        errorLabel: 'エラー詳細',
        summarizeBtn: '結果を要約',
        summarizingBtn: '要約生成中...',
        summaryTitle: '自然言語要約（補助表示）',
        summaryAuxiliaryNote: '補助表示のみ — 上部の構造化スナップショットが正本です。',
        summaryFailed: '補助要約の生成に失敗しました。',
        exportBtn: '結果をファイルに保存',
        exportingBtn: '保存中...',
        exportSaved: (path: string) => `保存しました: ${path}`,
        exportFailed: '結果ファイルの保存に失敗しました。',
        stateLabels: {
          created: '作成済み',
          planning: '計画中',
          awaiting_approval: '承認待ち',
          running: '実行中',
          reviewing: '確認中',
          completed: '完了',
          failed: '失敗',
          cancelled: 'キャンセル',
        },
      },
      history: {
        subViewLabel: '履歴ビュー切り替え',
        commandHistoryTab: 'コマンド履歴',
        auditLogTab: 'Agent 監査ログ',
        watchdogAuditTab: 'Watchdog 監査',
        refresh: '履歴を再読み込み',
        searchPlaceholder: 'コマンド・出力・パスを検索...',
        statusFilterLabel: 'ステータスで絞り込み',
        sessionFilterLabel: 'セッションで絞り込み',
        statusAll: 'すべて',
        statusCompleted: '成功 (0)',
        statusFailed: '失敗',
        statusInterrupted: '中断',
        statusUnknown: '不明',
        sessionAll: '全セッション',
        sessionCurrent: '現在のセッション',
        deleteBeforeLabel: '削除する保持期間しきい値',
        age24h: '24時間より前',
        age7d: '7日より前',
        age30d: '30日より前',
        deleteOlderBtn: '期間削除',
        clearAllBtn: '全件削除',
        confirmDeleteBefore: (label: string) =>
          `${label} のコマンド履歴をすべて削除しますか？`,
        confirmClearAll: 'コマンド履歴をすべて削除しますか？',
        auditPreservedNote: 'Agent 監査ログは分離保存されており、削除対象には含まれません。',
        confirmDelete: '削除を実行',
        cancel: 'キャンセル',
        loading: '読み込み中...',
        emptyHistory: 'コマンド実行履歴はありません。',
        emptyAuditLog: 'Agent 監査ログはまだありません。',
        emptyWatchdogAudit: 'Watchdog 監査ログはまだありません。',
        prevPage: '前のページ',
        nextPage: '次のページ',
        dbStatsTooltip: 'SQLite 履歴データベースサイズ',
        corruptionRecoveredNotice:
          '破損した履歴データベースを自動隔離し、新規データベースで復旧しました。',
        auditLogReadOnlyNote:
          'Agent ポリシー判定・承認ログ（通常のコマンド履歴とは分離表示されます）。',
        watchdogAuditReadOnlyNote:
          'Watchdog 診断・抑制の読み取り専用監査ログ（追記専用・Agent 監査ログおよびコマンド履歴とは分離表示されます）。',
        watchdogDiagnosisCardBadge: '診断記録',
        watchdogSuppressedCount: (count: number) => `抑制 ${count}回`,
        watchdogFirstSeen: '初出',
        watchdogLastSeen: '最終検出',
        watchdogDetail: '詳細',
        watchdogRequestId: 'Request ID',
        watchdogClusterId: 'Cluster ID',
        watchdogSessionId: 'Session ID',
        insert: '入力欄へ挿入',
        insertBlocked: 'ポリシーにより挿入禁止',
        copy: 'コピー',
        copied: 'コピー済み',
        deleteRow: 'この履歴を削除',
        cwd: 'CWD',
        origin: '取得元',
        source: '実行種別',
        sourceLabels: {
          user: 'ターミナル',
          pipeline: 'Pipeline',
          agent: 'Agent',
        },
        sourceDescriptions: {
          user: 'ターミナルで捕捉した記録（OSC 633）。Pipeline 実行では、Engine の記録と同じ実行のターミナル側の記録',
          pipeline: 'Pipeline の実行記録（Engine が記録）',
          agent: 'Agent の実行記録（Engine が記録）',
        },
        trust: '信頼度',
        duration: '実行時間',
        startedAt: '開始時刻',
        output: 'マスク済み出力',
        noOutput: '出力の記録なし',
        truncated: '省略あり',
        showMoreOutput: '保存された出力をすべて表示',
        showLessOutput: '出力を折りたたむ',
        policySafe: 'Safe',
        policyReview: '要確認 (Review)',
        policyBlock: '禁止 (Block)',
        policyEvaluating: 'CommandPolicy を評価中...',
        policyEvalError: 'ポリシー評価に失敗したため挿入を禁止しました。',
        inconsistent: '実行状態の不整合を記録',
        relatedEvents: '同一セッション前後関係',
        redactedInsertHint:
          'マスク済みプレースホルダ ([REDACTED_*]) を含みます。Enter を押す前に値を補完してください。',
        noCommandText: '(コマンド文字列なし)',
        insertedNotice: 'アクティブペインの入力欄へ挿入しました（実行するには Enter を押してください）。',
        insertedReviewNotice:
          '入力欄へ挿入しました。内容を確認してから Enter で実行してください。',
        dismissNotification: '通知を閉じる',
        deletedCountNotice: (count: number) => `${count} 件の履歴を削除しました。`,
      },
    },
    errorBanner: {
      detected: (command) => `コマンド \`${command}\` でエラーが検出されました`,
      autoAnalyzing: 'Watchdog 自動分析中...',
      quickFixTooltip: '1-Click Quick Fix: 修正コマンドを即座に実行',
      quickFixLabel: '⚡ 1-Click 修正',
      investigateBtn: 'AIで原因を調査 & 修正',
      details: '詳細',
      cause: '原因:',
      uncertainties: '不確実点:',
      diagnosisUnavailable: (kind) => `Watchdog 診断を利用できません (${kind})`,
      watchdogDisabled: 'ターミナル設定で Watchdog が無効化されています',
      explanation: '解説:',
      fixCommand: '修正:',
      insertFix: '挿入',
      runFix: '修正を実行',
      analysisFailed: 'エラー解析に失敗しました',
      checkConnection: 'API設定またはネットワーク接続を確認してください。',
    },
    statusBar: {
      copyPathTooltip: 'クリックしてパスをコピー',
      shellIntegrationOffTooltip: 'Shell Integration: Off (設定で無効化中 / クリックで設定)',
      shellIntegrationAutoTooltip: 'Shell Integration: Auto (セッション待機中)',
      secretMaskingActiveTooltip: 'リアルタイム機密情報マスク有効 (Secret Masking Active)',
      blocked: 'ブロック済み',
      gitRepoTooltip: 'Git リポジトリ',
      gitModified: '個の変更ファイル',
      gitUntracked: '個の未追跡ファイル',
      gitAhead: (count) => `リモートより${count}コミット先行`,
      gitBehind: (count) => `リモートより${count}コミット遅延`,
      gitConflicted: (count) => `${count}件の競合 (マージコンフリクト)`,
      aiPromptTooltip: 'AI コマンド生成を開く (Ctrl+K)',
      aiSettingsTooltip: 'クリックしてAI設定を変更',
      aiStatusOnline: 'Online',
      aiStatusOffline: 'Offline',
      aiStatusUnknown: 'Unknown',
      aiStatusChecking: 'Checking...',
      aiConnectionTooltipHeader: (status) => `AI接続状態: ${status}`,
      aiConnectionEndpoint: (endpoint) => `エンドポイント: ${endpoint}`,
      aiConnectionLastChecked: (time) => `最終確認: ${time}`,
      aiConnectionNotChecked: '未確認',
      aiConnectionError: (error) => `エラー: ${error}`,
      aiConnectionLatency: (ms) => `レイテンシ: ${ms}ms`,
      aiConnectionClickHint: 'クリックして接続確認',
    },
    gitPopover: {
      title: 'Git ステータス & ステージング',
      branch: 'ブランチ',
      switchBranch: 'ブランチを切り替え...',
      stagedChanges: 'ステージされた変更',
      unstagedChanges: '変更されたファイル',
      untrackedFiles: '追跡対象外のファイル',
      noChanges: '変更はありません (クリーンな作業ツリー)',
      stageAll: 'すべてステージ',
      unstageAll: 'すべてのステージを解除',
      commitMessagePlaceholder: 'コミットメッセージを入力 (例: feat: 機能を追加)...',
      commitBtn: 'コミット',
      committing: 'コミット中...',
      generateAiCommit: 'AI コミット生成 (commitlint)',
      generatingAiCommit: 'AIがコミットメッセージを生成中 (commitlint)...',
      discardConfirm: (file) => `"${file}" の変更を破棄しますか？この操作は取り消せません。`,
      discardTooltip: '変更を破棄',
      viewDiffTooltip: '差分を表示 (Diff)',
      stageTooltip: 'ステージに追加',
      unstageTooltip: 'ステージから除外',
      aheadBehind: (ahead, behind) => `リモート: ↑${ahead}先行 / ↓${behind}遅延`,
      conflictedFiles: 'マージの競合',
      pull: 'Pull',
      pulling: 'Pull中...',
      pullTooltip: 'リモートから最新の変更を取り込む (git pull)',
      pullSuccess: 'Pullが正常に完了しました',
      push: 'Push',
      pushing: 'Push中...',
      pushTooltip: 'コミットをリモートへ送信 (git push)',
      pushSuccess: 'Pushが正常に完了しました',
      authTipTitle: 'GitHub認証のヒント',
      authTipDesc: 'SSH秘密鍵 (~/.ssh/id_ed25519) がGitHubアカウントに登録されているか、またはターミナルで「gh auth login」を実行して認証されているか確認してください。',
      commitlintValidTooltip: 'commitlint: 有効な Conventional Commit です',
      commitlintRuleTooltip: 'commitlint 規則: <type>: <subject> (小文字・末尾ピリオドなし)',
    },
    diffViewer: {
      title: (file) => `差分: ${file}`,
      stagedBadge: 'ステージ済み (INDEX)',
      unstagedBadge: 'ワーキングツリー',
      stageFile: 'ステージに追加',
      unstageFile: 'ステージから除外',
      discardFile: '変更を破棄',
      noDiff: '差分はありません、またはファイルの内容は一致しています。',
    },
    settings: {
      modalTitle: 'Waddle 設定 & ライセンス',
      languageSectionTitle: 'Language / 言語',
      languageLabel: 'UI およびメッセージの表示言語',
      languages: {
        enUS: 'English (US)',
        enGB: 'English (UK / GB)',
        ja: '日本語 (Japanese)',
      },
      aiSectionTitle: 'ローカル AI バックエンド',
      aiBackendLabel: 'AI バックエンド種別',
      aiBackendOllamaOption: 'Ollama (http://127.0.0.1:11434)',
      aiBackendOpenAiCompatOption: 'OpenAI 互換 API (llama.cpp / LM Studio)',
      aiStatusConnected: (label, ver, count, latencyMs) =>
        `${label} 接続完了${ver ? ` (v${ver})` : ''} - ${count} モデル${typeof latencyMs === 'number' ? ` · ${latencyMs}ms` : ''}`,
      aiStatusUnauthorized: '認証エラー (401/403)',
      aiStatusPolicyBlocked: 'ローカル限定ポリシーにより遮断 (127.0.0.1 のみ許可)',
      aiStatusDisconnected: 'ローカル AI バックエンド未接続',
      aiStatusError: '接続エラー',
      aiCheckConnectionBtn: '接続状態・モデル再取得',
      aiNoModelsWarning: '利用可能なモデルが見つかりませんでした。サーバー側でモデルをロード／取得してください。',
      aiLegacyLocalhostTitle: '旧形式の "localhost" エンドポイントを検出',
      aiLegacyLocalhostDesc: 'セキュリティ方針により 127.0.0.1 と明示ポート (1024-65535) のみ許可されます。自動書き換えは行いません。',
      aiMigrateLocalhostBtn: '127.0.0.1 へ移行',
      aiAuthTitle: 'API 認証 (Bearer トークン)',
      aiAuthConfiguredBadge: '設定済み (0600 保護)',
      aiAuthNotRequiredBadge: '未設定',
      aiAuthPlaceholder: '新しい Bearer トークンを入力（保存後は平文表示されません）',
      aiAuthSaveBtn: 'トークン保存',
      aiAuthClearBtn: '削除',
      aiAuthHint: '~/.config/waddle/ai_credentials.json (0600) に分離保存され、UI やログには平文で返却されません。',
      ollamaConnected: (ver, count) => `Ollama 接続完了 (v${ver || '0.x'}) - ${count}個のモデル利用可能`,
      ollamaDisconnected: 'Ollama 未起動または未接続',
      ollamaRefetch: 'モデル再取得',
      ollamaHint: '💡 Ollamaの起動方法: 別のターミナルで `ollama serve` を実行し、`ollama pull llama3.2` または `ollama pull deepseek-r1` を実行してください。',
      ollamaEndpointLabel: 'Ollama エンドポイント URL (127.0.0.1:<port>)',
      openAiCompatEndpointLabel: 'OpenAI 互換エンドポイント URL (127.0.0.1:<port>[/v1])',
      ollamaRemoteWarning: '⚠️ ローカル限定ポリシー: IPv4 127.0.0.1 および非特権ポート 1024〜65535 のみ許可されます。',
      ollamaModelLabel: '使用する Ollama モデル',
      openAiCompatModelLabel: '使用する OpenAI 互換モデル ID',
      temperatureLabel: (temp) => `生成 Temperature (${temp})`,
      fileWritePolicyTitle: '新規ファイル作成・tee の許可（D-P10-16）',
      fileWritePolicyHint:
        '削除・上書きは引き続き禁止されます（tee の上書きのみ確認チェック付きで承認制）。既定はすべてオフです。',
      fileWriteAgentGroup: 'Agent',
      fileWritePipelineGroup: 'Pipeline',
      agentAllowFileCreationLabel: 'エージェントによる新規ファイル作成を許可（承認制）',
      agentAllowFileCreationDesc:
        '宛先が存在しない場合の touch・単一宛先 cp・mkdir・リダイレクト (>, >>, &>) を承認制 (Review) へ格下げします。',
      agentAllowTeeLabel: 'エージェントの tee によるファイル書き込みを許可（承認制）',
      agentAllowTeeDesc:
        '新規は通常承認、-a 追記は現在サイズ表示つき、上書きは確認チェック必須。削除・上書きは引き続き禁止されます（tee の上書きを除く）。',
      pipelineAllowFileCreationLabel: 'パイプラインによる新規ファイル作成を許可（承認制）',
      pipelineAllowFileCreationDesc:
        'Pipeline 経路のみに同じルールを適用します（Safe には昇格せず常に承認制）。',
      pipelineAllowTeeLabel: 'パイプラインの tee によるファイル書き込みを許可（承認制）',
      pipelineAllowTeeDesc:
        'Pipeline 経路のみに tee の同じルールを適用します（Safe には昇格せず上書きは確認チェック必須）。',
      terminalSectionTitle: 'ターミナル外観',
      themeLabel: 'カラーテーマ',
      neonThemesGroup: '⚡ 高電圧ネオン・ハデハデテーマ',
      classicThemesGroup: 'スタンダード・プロテーマ',
      neonBadge: '⚡ NEON',
      fontLabel: 'フォント (Font Family)',
      customFontPlaceholder: "例: 'Hack', 'MesloLGS NF', monospace",
      fontSizeLabel: 'フォントサイズ (px)',
      cursorStyleLabel: 'カーソルスタイル',
      cursorBlock: 'Block',
      cursorUnderline: 'Underline',
      cursorBar: 'Bar',
      wallpaperLabel: '背景画像・壁紙 (Background Wallpaper)',
      wallpaperNone: 'なし (デフォルトダーク背景)',
      wallpaperOfficial: 'Waddle Official (公式壁紙)',
      wallpaperCustom: 'カスタム画像 (ファイル選択 / パス指定)...',
      wallpaperCustomPlaceholder: '例: /home/user/Pictures/wallpaper.jpg または https://...',
      wallpaperOpacityLabel: (percent) => `画像不透明度 (${percent}%)`,
      wallpaperBlurLabel: (px) => `背景ぼかし (${px}px)`,
      cancelBtn: 'キャンセル',
      saveBtn: '設定を保存',
      savedBtn: '保存完了！',
      gitSectionTitle: 'Git & GitHub 連携設定',
      gitEnabledLabel: 'Git 連携機能の有効化',
      gitEnabledDesc: 'ローカル Git リポジトリのステータス監視、ブランチ切替、ステージング、AI コミット生成、Diff ビューワーを有効にします。無効にすると Git 監視プロセスを完全停止し、純粋なターミナルとして動作します。',
      githubRestrictionLabel: 'GitHub 接続限定ポリシー (推奨)',
      githubRestrictionDesc: 'ローカル完結・GitHub特化ポリシーに基づき、Gitリモート接続先を GitHub (github.com) のみに限定します。GitLab や外部独自サーバー等の他サイトへの接続を遮断し、機密情報の流出を防止します。',
      nonGithubRemoteWarning: (remote) => `非GitHubリモートが検出されました (${remote})。セキュリティポリシーにより外部接続が遮断されています。`,
      kittySectionTitle: 'Kitty 画像プロトコル (Kitty Graphics)',
      kittyEnabledLabel: 'Kitty 画像描画プロトコルの有効化',
      kittyEnabledDesc: 'fastfetch, yazi, neovim (image.nvim) などの CLI/TUI ツールからターミナル Canvas へのインライン画像描画・操作を許可します。',
      kittyMaxDimensionLabel: '最大画像寸法 (px)',
      kittyMaxDimensionDesc: '展開爆弾（Decompression Bomb）を防御する上限寸法 (1024〜8192 px, 初期値: 4096 px)。超過画像はデコード前に破棄されます。',
      kittyMaxPayloadLabel: '最大ペイロードサイズ (MB)',
      kittyMaxPayloadDesc: '単一リクエストあたりの累積 Base64 転送サイズ上限 (4〜64 MB, 初期値: 16 MB)。',
      kittyCacheLimitLabel: 'テクスチャキャッシュ総枠 (MB)',
      kittyCacheLimitDesc: 'LRU 方式で管理される GPU/VRAM キャッシュ上限枠 (64〜1024 MB, 初期値: 256 MB)。超過時は古い画像から確実に破棄・解放されます。',
      kittyAllowedDirLabel: 'ローカル画像読み取り許可ディレクトリ (Sandbox)',
      kittyAllowedDirDesc: 'ローカルファイル直接参照 (t=f) に対する厳格なサンドボックスです。このパス配下のファイルのみ参照可能（初期値: $HOME/Pictures）。../ 脱出やシンボリックリンク経由の脱出は遮断されます。',
      kittyAllowedDirWarning: 'システム重要ディレクトリが指定されています。セキュリティ保護のためサンドボックス外へのアクセスは遮断されます。',
      testPlanSectionTitle: '品質検証・テスト計画 (QA & Testing)',
      testPlanCardTitle: '包括的検証テスト入力フォーム',
      testPlanCardDesc: 'PTY基盤、画面分割、AI、Git、Kitty画像プロトコル、セキュリティ多層防御など全81項目のテストケースの合否判定とエビデンス記録・レポート出力を行えます。',
      testPlanBtn: 'テスト入力フォームを開く',
      editorSectionTitle: 'エディタ設定',
      editorAutosaveLabel: 'エディタの自動バックアップ（AutoSave）',
      editorAutosaveDesc: '未保存の変更を 120 秒ごとに ~/.cache/waddle/autosave/ へ自動退避します',
      historySectionTitle: 'コマンド履歴の保存期間・容量',
      historyRetentionLabel: '履歴保存期間（日）',
      historyRetentionDesc: '指定日数を超えた古い実行履歴を自動削除します（7〜90日設定可、無制限不可）。',
      historyLimitsInfo: '上限: 最大 50 MB / 10,000 件（古い順 FIFO 削除）、1件出力上限 64 KB（マスク済みのみ保存）。',
      aboutSectionTitle: 'About / ライセンス',
      aboutAppName: 'Waddle',
      aboutTagline: 'AIネイティブなLinuxターミナル環境',
      aboutDescription:
        'Waddleは、ローカルAI支援、高性能PTYストリーミング、内蔵設定エディタ、および厳格なセキュリティ分離を提供するLinux向けオープンソースターミナルエミュレータです。',
      aboutWaddleLicense: 'Waddle本体はMIT Licenseのもとで公開されているオープンソースソフトウェアです。',
      acknowledgementsTitle: 'Acknowledgements (謝辞)',
      acknowledgementsIntro:
        'Waddleは、Tauri、React、Prism.js、xterm.js、Lucide Icons、Rust、Viteなどのオープンソースプロジェクトによって構築され、インスピレーションを受けています。',
      projectTauriDesc: 'RustとWeb技術を統合する次世代デスクトップアプリケーションフレームワーク。',
      projectReactDesc: 'Waddleのユーザーインターフェースを駆動する宣言型UIライブラリ。',
      projectRustDesc: 'ターミナルコアとセキュリティ制御を支える高速・安全なシステムプログラミング言語。',
      projectViteDesc: '高速なフロントエンドビルドツールおよび開発サーバー環境。',
      projectXtermDesc: '高い互換性と描画性能を備えたブラウザ向けターミナルフロントエンド。',
      projectPrismDesc: '内蔵エディタで利用されている軽量・高機能な構文ハイライトエンジン。',
      projectLucideDesc: '一貫性のある高品質なオープンソースアイコンライブラリ。',
      licensesSectionTitle: 'ライセンスとサードパーティ適合性',
      licensesWaddleDesc:
        'WaddleのソースコードはMIT Licenseのもとでライセンスされています。全文はリポジトリのLICENSEファイルで確認できます。',
      licensesThirdPartyDesc:
        'すべてのサードパーティ製RustクレートおよびNode.js依存パッケージは、パーミッシブなオープンソースライセンス（MIT、Apache-2.0、BSD等）に準拠しており、CI/CDにおいてcargo-denyを通じて厳格なライセンスポリシーに適合していることが継続的に検証されています。システムデスクトップライブラリ（GTK 3、WebKitGTK）はホストOSから動的リンクされており、バンドルされていません。',
      licensesAuthoritativeDesc:
        'アプリ内に表示される情報は利便性のために提供されるものであり、ソースツリーに含まれる正式なライセンスファイルおよびライセンス関連ドキュメントに代わるものではありません。完全なライセンス方針および依存ライセンスの抽出手順については LICENSES.ja.md を参照してください。',
      fontsPolicyTitle: 'フォントおよびビジュアルアセット方針',
      fontsPolicyDesc:
        'WaddleはローカルにインストールされたNerd Fontsをサポートしていますが、Nerd Fontファイルをバンドルまたは再配布していません。ユーザー自身がシステムにインストールするフォントの取得およびライセンスについて責任を負います。',
      assetsPolicyDesc:
        'Waddle内の独自SVGアートワークおよび壁紙は、MIT Licenseのもとで提供されるオリジナル成果物です。UIアイコンはMIT LicenseのLucide Iconsを採用しています。',
      viewLicensesDocBtn: 'LICENSES.ja.md を開く',
      viewLicenseFileBtn: 'LICENSE (MIT) を開く',
      viewRepoBtn: 'GitHubリポジトリ',
    },
    errorBoundary: {
      fallbackTitle: 'コンポーネントでエラーが発生しました',
      retry: '再試行',
    },
    security: {
      dangerousWarningTitle: '危険なコマンドを検出',
      dangerousWarningDesc:
        'このコマンドはファイルの完全削除、システム設定の変更、または動作中プロセスの強制終了を引き起こす可能性があります。',
      dangerousConfirmRun: 'リスクを理解した上で強制実行',
      dangerousSafeInsert: 'ターミナルへの挿入のみ（実行前に確認）',
    },
    terminal: {
      search: 'ターミナル内を検索',
      searchPlaceholder: '検索語句を入力 (Enter / Shift+Enter)...',
      matchCase: '大文字/小文字を区別',
      useRegex: '正規表現',
      prevMatch: '前の一致',
      nextMatch: '次の一致',
      closeSearch: '検索を閉じる (Esc)',
    },
    pipeline: {
      evaluating: 'パイプラインを評価中...',
      executing: 'パイプラインを実行中...',
      awaitingApprovalTitle: '承認待ち',
      awaitingApprovalHint:
        '既存の承認パネル（Agent タブ）で承認操作を行ってから、「状態を確認」または再度「実行」を押してください。',
      approvedReadyTitle: '承認済み・実行待ち',
      approvedReadyHint:
        '承認だけでは実行されません。「承認済みを実行」を押すと 1 回だけ実行されます。',
      blockedTitle: 'ポリシーによりブロック',
      deniedNotice: '承認が拒否されました。パイプラインは実行されていません。',
      timedOutNotice: '承認の有効期限が切れました。パイプラインは実行されていません。',
      resultTitle: '実行結果',
      resultStatusLabel: '状態',
      resultExitCodeLabel: '終了コード',
      resultDurationLabel: '所要時間',
      resultLastStageNote:
        '終了コードは最終ステージのものです。途中のステージで失敗していても、ここには反映されません',
      errorTitle: 'パイプラインエラー',
      noSessionError: 'アクティブなターミナルセッションがありません。',
      checkApprovalBtn: '状態を確認',
      runApprovedBtn: '承認済みを実行',
      fileCreationFlagLabel: '新規作成',
      teeFlagLabel: 'tee',
      flagOn: 'ON',
      flagOff: 'OFF',
      presetsLabel: 'プリセット:',
      presetNames: [
        'Top 10 IP 集計 (アクセスログ)',
        '大容量ディスク消費調査',
        'メモリ消費プロセス上位',
        'Git コミット著者別ランキング',
        'JSON 配列の抽出・整形 (jq)',
      ],
      stagePlaceholder: "例: grep 'error'",
      stageCommandAria: (index) => `ステージ ${index} のコマンド`,
      moveUp: '上へ移動',
      moveDown: '下へ移動',
      removeStage: 'ステージを削除',
      addPipe: 'パイプ (|) を追加',
      previewLabel: '合成コマンドプレビュー:',
      emptyPreviewHint: '# コマンドを入力してください',
      copyCommand: 'コマンドをコピー',
      copied: 'コピー完了',
      runInTerminal: 'ターミナルで即時実行',
    },
    richPreview: {
      copy: 'コピー',
      copied: 'コピー完了',
      filterPlaceholder: 'テーブル内を絞り込み...',
      rowCount: (shown, total, cols) => `表示中: ${shown} / 全 ${total} 行 (${cols} 列)`,
      readFailed: (error) => `(ファイルの読み出しに失敗しました: ${error})`,
    },
  },
};
