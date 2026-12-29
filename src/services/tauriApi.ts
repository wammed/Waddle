import { invoke } from '@tauri-apps/api/core';
import { listen, UnlistenFn } from '@tauri-apps/api/event';
import {
  AiAuthStatus,
  AiBackendErrorInfo,
  AiBackendKind,
  AiBackendStatusPayload,
  AppConfig,
  ChatMessage,
  CommandSuggestion,
  DirectoryListing,
  ErrorExplanation,
  FileEntry,
  GitStatus,
  OllamaStatus,
  PtySessionInfo,
  ShellIntegrationStatus,
  SystemInfo,
  TerminalContext,
  ProjectRulesInfo,
  EditorOpenResult,
  EditorSaveResult,
  AutosaveEntry,
  ExecutionRecord,
  HistoryQuery,
  HistoryQueryResult,
  HistoryStats,
  AgentAuditEntry,
  WatchdogAuditEntry,
  PruneReport,
  LegacySessionHistoryEntry,
  AiHistoryContext,
  TerminalEvent,
  WatchdogDiagnosisResult,
  WatchdogDiagnosisTrigger,
  WatchdogIngestResponse,
  WatchdogSuppressionMetrics,
  ApprovalDisplayInfo,
  AgentApprovalSnapshot,
  AgentApprovalSubmitResult,
  CommandResult,
  PipelinePolicyEvaluation,
  PipelineSafeExecuteResponse,
  PipelineApprovalSubmitResponse,
} from '../types';
import { formatAiChatConnectionError } from './aiSettingsState';
import { aiConnectionStore } from './aiConnectionStatus';

async function invokeTrackedAiCall<T>(
  operation: () => Promise<T>,
  shouldIgnoreError?: (err: unknown) => boolean
): Promise<T> {
  const callToken = aiConnectionStore.captureCallToken();
  try {
    const result = await operation();
    aiConnectionStore.recordCallSuccess(callToken);
    return result;
  } catch (err) {
    if (!shouldIgnoreError?.(err)) {
      aiConnectionStore.recordCallFailure(callToken, err);
    }
    throw err;
  }
}

export const isTauri = () => {
  return typeof window !== 'undefined' && '__TAURI_INTERNALS__' in window;
};

export interface CommandPolicyEvaluation {
  action: 'Safe' | 'Review' | 'Block';
  reason: string;
  matched_pattern?: string | null;
}

export const TauriApi = {
  // PTY Operations
  async createPty(
    rows: number,
    cols: number,
    cwd?: string,
    shell?: string
  ): Promise<PtySessionInfo> {
    if (!isTauri()) {
      return {
        id: 'mock-session-' + Date.now(),
        pid: 1234,
        shell: '/bin/bash',
        cwd: '/home/user/workspace',
        shell_integration: {
          mode: 'auto',
          shell_kind: 'bash',
          state: 'fallback',
          reason: 'Browser fallback mock mode',
        },
      };
    }
    return await invoke<PtySessionInfo>('create_pty', {
      rows,
      cols,
      cwd,
      shell,
    });
  },

  async startPty(sessionId: string): Promise<void> {
    if (!isTauri()) return;
    try {
      await invoke('start_pty', { sessionId });
    } catch {
      // ignore
    }
  },

  async pausePty(sessionId: string): Promise<void> {
    if (!isTauri()) return;
    try {
      await invoke('pause_pty', { sessionId });
    } catch {
      // ignore
    }
  },

  async resumePty(sessionId: string): Promise<void> {
    if (!isTauri()) return;
    try {
      await invoke('resume_pty', { sessionId });
    } catch {
      // ignore
    }
  },

  async writePty(sessionId: string, data: string, confirmed?: boolean): Promise<void> {
    if (!isTauri()) return;
    return await invoke('write_pty', { sessionId, data, confirmed });
  },

  async evaluateCommandPolicy(command: string): Promise<CommandPolicyEvaluation> {
    if (!isTauri()) {
      return { action: 'Safe', reason: 'Non-Tauri fallback' };
    }
    return await invoke<CommandPolicyEvaluation>('evaluate_command_policy', { command });
  },

  async resizePty(
    sessionId: string,
    rows: number,
    cols: number,
    pixelWidth?: number,
    pixelHeight?: number
  ): Promise<void> {
    if (!isTauri()) return;
    return await invoke('resize_pty', { sessionId, rows, cols, pixelWidth, pixelHeight });
  },

  async closePty(sessionId: string): Promise<void> {
    if (!isTauri()) return;
    return await invoke('close_pty', { sessionId });
  },

  async getSessionCwd(sessionId: string): Promise<string> {
    if (!isTauri()) return '/home/user/workspace';
    return await invoke<string>('get_session_cwd', { sessionId });
  },

  async updateSessionCwd(sessionId: string, cwd: string): Promise<string | null> {
    if (!isTauri()) return cwd;
    try {
      return await invoke<string>('update_session_cwd', { sessionId, cwd });
    } catch {
      return null;
    }
  },

  async getShellIntegrationStatus(sessionId?: string): Promise<ShellIntegrationStatus> {
    if (!isTauri()) {
      return {
        mode: 'auto',
        shell_kind: 'bash',
        state: 'fallback',
        reason: 'Browser fallback mock mode',
      };
    }
    return await invoke<ShellIntegrationStatus>('get_shell_integration_status', { sessionId });
  },

  async getShellIntegrationNonce(sessionId: string): Promise<string | null> {
    if (!isTauri()) return null;
    try {
      return await invoke<string | null>('get_shell_integration_nonce', { sessionId });
    } catch {
      return null;
    }
  },

  async markShellIntegrationFallback(
    sessionId: string,
    reason: string
  ): Promise<ShellIntegrationStatus | null> {
    if (!isTauri()) return null;
    try {
      return await invoke<ShellIntegrationStatus>('mark_shell_integration_fallback', {
        sessionId,
        reason,
      });
    } catch {
      return null;
    }
  },

  async getGitStatus(path: string): Promise<GitStatus> {
    if (!isTauri()) {
      return {
        is_repo: true,
        branch: 'main',
        ahead: 1,
        behind: 0,
        modified_count: 2,
        untracked_count: 1,
        staged_count: 1,
        conflicted_count: 0,
        files: [
          { path: 'src/components/StatusBar.tsx', status_code: ' M', staged: false, unstaged: true, is_untracked: false, is_conflicted: false },
          { path: 'src/types.ts', status_code: 'M ', staged: true, unstaged: false, is_untracked: false, is_conflicted: false },
          { path: 'scratch.txt', status_code: '??', staged: false, unstaged: true, is_untracked: true, is_conflicted: false },
        ],
      };
    }
    return await invoke<GitStatus>('get_git_status', { path });
  },

  async gitStageFile(repoPath: string, filePath: string): Promise<void> {
    if (!isTauri()) return;
    return await invoke('git_stage_file', { repoPath, filePath });
  },

  async gitUnstageFile(repoPath: string, filePath: string): Promise<void> {
    if (!isTauri()) return;
    return await invoke('git_unstage_file', { repoPath, filePath });
  },

  async gitStageAll(repoPath: string): Promise<void> {
    if (!isTauri()) return;
    return await invoke('git_stage_all', { repoPath });
  },

  async gitUnstageAll(repoPath: string): Promise<void> {
    if (!isTauri()) return;
    return await invoke('git_unstage_all', { repoPath });
  },

  async gitDiscardFile(repoPath: string, filePath: string): Promise<void> {
    if (!isTauri()) return;
    return await invoke('git_discard_file', { repoPath, filePath });
  },

  async gitCommit(repoPath: string, message: string): Promise<string> {
    if (!isTauri()) return '[main 1a2b3c] ' + message;
    return await invoke<string>('git_commit', { repoPath, message });
  },

  async gitGetBranches(repoPath: string): Promise<string[]> {
    if (!isTauri()) return ['main', 'feature/git-integration', 'dev'];
    return await invoke<string[]>('git_get_branches', { repoPath });
  },

  async gitCheckoutBranch(repoPath: string, branch: string): Promise<string> {
    if (!isTauri()) return `Switched to branch '${branch}'`;
    return await invoke<string>('git_checkout_branch', { repoPath, branch });
  },

  async gitGetDiff(repoPath: string, filePath?: string, staged?: boolean): Promise<string> {
    if (!isTauri()) {
      return `--- a/${filePath || 'file'}\n+++ b/${filePath || 'file'}\n@@ -1,5 +1,6 @@\n // Example diff\n-const oldVal = 1;\n+const newVal = 2;\n+const added = true;\n`;
    }
    return await invoke<string>('git_get_diff', {
      repoPath,
      filePath: filePath || null,
      staged: staged ?? false,
    });
  },

  async gitGenerateCommitMessage(repoPath: string): Promise<string> {
    if (!isTauri()) {
      return 'feat(git): add interactive git popover and diff viewer';
    }
    return await invokeTrackedAiCall(
      () => invoke<string>('git_generate_commit_message', { repoPath }),
      (err) => {
        const msg =
          typeof err === 'string' ? err : err instanceof Error ? err.message : String(err ?? '');
        // Local git precondition error happens before any AI backend call.
        return msg.includes('No staged, modified, or untracked changes found');
      }
    );
  },

  async gitPush(repoPath: string): Promise<string> {
    if (!isTauri()) {
      return 'Push completed successfully';
    }
    return await invoke<string>('git_push', { repoPath });
  },

  async gitPull(repoPath: string): Promise<string> {
    if (!isTauri()) {
      return 'Pull completed successfully';
    }
    return await invoke<string>('git_pull', { repoPath });
  },


  // Event Listeners
  async onPtyOutput(
    sessionId: string,
    callback: (data: string) => void
  ): Promise<UnlistenFn> {
    if (!isTauri()) {
      return () => {};
    }
    return await listen<string>(`pty-output-${sessionId}`, (event) => {
      callback(event.payload);
    });
  },

  async onPtyExit(sessionId: string, callback: () => void): Promise<UnlistenFn> {
    if (!isTauri()) {
      return () => {};
    }
    return await listen(`pty-exit-${sessionId}`, () => {
      callback();
    });
  },

  // File System & Editor
  async readFile(path: string): Promise<string> {
    if (!isTauri()) {
      return `# Example Script\necho "Hello from Waddle!"\nls -la\n`;
    }
    return await invoke<string>('read_file', { path });
  },

  async writeFile(path: string, content: string): Promise<void> {
    if (!isTauri()) return;
    return await invoke('write_file', { path, content });
  },

  async editorOpenFile(path: string): Promise<EditorOpenResult> {
    if (!isTauri()) {
      return {
        content: `# Mock File\necho "Hello from Waddle!"\n`,
        original_path: path,
        canonical_path: path,
        is_symlink: false,
        is_readonly: false,
        readonly_reason: null,
        has_autosave: false,
        autosave_content: null,
        autosave_timestamp: null,
      };
    }
    return await invoke<EditorOpenResult>('editor_open_file', { path });
  },

  async editorSaveFile(path: string, content: string): Promise<EditorSaveResult> {
    if (!isTauri()) {
      return {
        saved_path: path,
        is_symlink: false,
        message: null,
      };
    }
    return await invoke<EditorSaveResult>('editor_save_file', { path, content });
  },

  async editorSaveAutosave(path: string, content: string): Promise<void> {
    if (!isTauri()) return;
    return await invoke('editor_save_autosave', { path, content });
  },

  async editorSaveAutosaveSnapshot(path: string, content: string): Promise<void> {
    if (!isTauri()) return;
    return await invoke('editor_save_autosave_snapshot', { path, content });
  },

  async editorGetAutosaveHistory(path: string): Promise<AutosaveEntry[]> {
    if (!isTauri()) return [];
    return await invoke<AutosaveEntry[]>('editor_get_autosave_history', { path });
  },

  async editorLoadAutosaveContent(cacheId: string): Promise<string> {
    if (!isTauri()) return '';
    return await invoke<string>('editor_load_autosave_content', { cacheId });
  },

  async editorRemoveAutosave(path: string): Promise<void> {
    if (!isTauri()) return;
    return await invoke('editor_remove_autosave', { path });
  },

  async readDirectory(path: string, showHidden = false, limit?: number): Promise<DirectoryListing> {
    if (!isTauri()) {
      const mockEntries: FileEntry[] = [
        { name: 'src', path: `${path}/src`, is_dir: true, is_symlink: false, size: 4096, readonly: false },
        { name: 'public', path: `${path}/public`, is_dir: true, is_symlink: false, size: 4096, readonly: false },
        { name: 'package.json', path: `${path}/package.json`, is_dir: false, is_symlink: false, size: 1024, readonly: false },
        { name: 'README.md', path: `${path}/README.md`, is_dir: false, is_symlink: false, size: 2048, readonly: false },
      ];
      return {
        entries: mockEntries,
        total_count: mockEntries.length,
        has_more: false,
      };
    }
    return await invoke<DirectoryListing>('read_directory', { path, showHidden, limit });
  },

  async createFile(path: string): Promise<void> {
    if (!isTauri()) return;
    return await invoke('create_file', { path });
  },

  async createDirectory(path: string): Promise<void> {
    if (!isTauri()) return;
    return await invoke('create_directory', { path });
  },

  async deleteEntry(path: string): Promise<void> {
    if (!isTauri()) return;
    return await invoke('delete_entry', { path });
  },

  async renameEntry(oldPath: string, newPath: string): Promise<void> {
    if (!isTauri()) return;
    return await invoke('rename_entry', { oldPath, newPath });
  },

  async revealInFileManager(path: string): Promise<void> {
    if (!isTauri()) return;
    return await invoke('reveal_in_file_manager', { path });
  },

  async openExternalUrl(url: string): Promise<void> {
    if (!isTauri()) {
      throw new Error('open_external_url requires Tauri backend runtime');
    }
    return await invoke('open_external_url', { url });
  },

  async getBuildInfo(): Promise<BuildInfo | null> {
    if (!isTauri()) {
      return {
        version: '1.0.0',
        commit: 'unknown',
        commit_date: 'unknown',
        dirty: false,
      };
    }
    try {
      return await invoke<BuildInfo>('get_build_info');
    } catch {
      return null;
    }
  },

  async listDirectoryFiles(path: string): Promise<string[]> {
    try {
      const listing = await this.readDirectory(path, false);
      return listing.entries.map((e) => (e.is_dir ? `${e.name}/` : e.name));
    } catch {
      return [];
    }
  },

  async aiEditCode(
    instruction: string,
    code: string,
    fileName?: string,
    context?: TerminalContext,
    options?: {
      editMode?: 'selection' | 'insert' | 'full_file';
      selectedCode?: string;
    }
  ): Promise<string> {
    if (!isTauri()) {
      const target = options?.selectedCode || code;
      return `# AI Refactored Code\necho "Modified according to: ${instruction}"\n${target}`;
    }
    return await invokeTrackedAiCall(() =>
      invoke<string>('ai_edit_code', {
        instruction,
        code,
        fileName,
        context,
        editMode: options?.editMode,
        selectedCode: options?.selectedCode,
      })
    );
  },

  // AI Operations (Ollama)
  async checkOllamaStatus(endpoint?: string): Promise<OllamaStatus> {
    if (!isTauri()) {
      return {
        available: true,
        version: '0.5.4',
        models: ['llama3.2', 'deepseek-r1', 'qwen2.5-coder'],
      };
    }
    return await invoke<OllamaStatus>('check_ollama_status', { endpoint });
  },

  async generateCommand(
    prompt: string,
    context: TerminalContext
  ): Promise<CommandSuggestion> {
    if (!isTauri()) {
      return {
        command: `find . -name "*${prompt}*" -type f`,
        explanation: 'Search command suggested by local AI model.',
        is_dangerous: false,
        alternatives: [`locate ${prompt}`, `fd ${prompt}`],
      };
    }
    return await invokeTrackedAiCall(() =>
      invoke<CommandSuggestion>('generate_command', {
        prompt,
        context,
      })
    );
  },

  async explainError(
    command: string,
    output: string,
    exitCode: number,
    context: TerminalContext
  ): Promise<ErrorExplanation> {
    if (!isTauri()) {
      return {
        summary: `Command '${command}' failed with exit code ${exitCode}`,
        cause: 'The specified file or directory does not exist, or permissions are insufficient.',
        fix_command: `sudo ${command}`,
        explanation: 'Try elevating permissions or check the file path spelling.',
      };
    }
    return await invokeTrackedAiCall(() =>
      invoke<ErrorExplanation>('explain_error', {
        command,
        output,
        exitCode,
        context,
      })
    );
  },

  async streamAiChat(
    chatId: string,
    messages: ChatMessage[],
    context: TerminalContext,
    onChunk: (chunk: string) => void,
    onDone: () => void,
    aiConfig?: AppConfig['ai']
  ): Promise<() => void> {
    if (!isTauri()) {
      const mockText = `Waddle (Local AI) Assistant!\nCurrent directory: \`${context.cwd}\`\n\n\`\`\`bash\nls -la\n\`\`\``;
      let i = 0;
      const interval = setInterval(() => {
        if (i < mockText.length) {
          onChunk(mockText.slice(i, i + 4));
          i += 4;
        } else {
          clearInterval(interval);
          onDone();
        }
      }, 50);
      return () => clearInterval(interval);
    }

    const unlistenChunk = await listen<string>(`ai-chat-chunk-${chatId}`, (e) => {
      onChunk(e.payload);
    });

    const unlistenDone = await listen(`ai-chat-done-${chatId}`, () => {
      onDone();
      unlistenChunk();
      unlistenDone();
    });

    const callToken = aiConnectionStore.captureCallToken();
    try {
      await invoke('stream_ai_chat', {
        chatId,
        messages: messages.map((m) => ({ role: m.role, content: m.content })),
        context,
      });
      aiConnectionStore.recordCallSuccess(callToken);
    } catch (err) {
      aiConnectionStore.recordCallFailure(callToken, err);
      console.error('stream_ai_chat error:', err);
      let resolvedAi = aiConfig;
      if (!resolvedAi) {
        try {
          resolvedAi = (await this.getConfig()).ai;
        } catch {
          resolvedAi = undefined;
        }
      }
      onChunk(formatAiChatConnectionError(err, resolvedAi));
      onDone();
      unlistenChunk();
      unlistenDone();
    }

    return () => {
      unlistenChunk();
      unlistenDone();
    };
  },

  async getProjectRules(cwd: string, lang?: string): Promise<ProjectRulesInfo | null> {
    if (!isTauri()) return null;
    try {
      return await invoke<ProjectRulesInfo | null>('get_project_rules', { cwd, lang });
    } catch {
      return null;
    }
  },

  // Config & System
  async getConfig(): Promise<AppConfig> {
    if (!isTauri()) {
      return {
        ai: {
          provider: 'ollama',
          ollama_endpoint: 'http://127.0.0.1:11434',
          ollama_model: 'llama3.2',
          openai_compat_endpoint: 'http://127.0.0.1:1234/v1',
          openai_compat_model: '',
          temperature: 0.2,
        },
        terminal: {
          font_family: 'JetBrains Mono, monospace',
          font_size: 14,
          theme: 'waddle_dark',
          cursor_style: 'block',
          cursor_blink: true,
          opacity: 0.95,
          scrollback: 10000,
        },
      };
    }
    return await invoke<AppConfig>('get_config');
  },

  async saveConfig(config: AppConfig): Promise<void> {
    if (!isTauri()) return;
    return await invoke('save_config', { config });
  },

  // AI Backend Settings & Connection Management (Phase 3 Step 3.6)
  async aiBackendCheckConnection(
    backend: AiBackendKind,
    endpoint: string
  ): Promise<AiBackendStatusPayload> {
    if (!isTauri()) {
      return {
        backend,
        endpoint,
        state: 'disconnected',
        latency_ms: null,
        server_version: null,
        models: [],
        auth_status: { status: 'not_required' },
        error: {
          code: 'connection_failed',
          message: 'Local AI check unavailable outside Tauri runtime',
          retryable: true,
        },
        legacy_localhost_detected: /^https?:\/\/localhost(?::|\/|$)/i.test(endpoint.trim()),
      };
    }
    return await invoke<AiBackendStatusPayload>('ai_backend_check_connection', {
      backend,
      endpoint,
    });
  },

  async aiBackendGetAuthStatus(backend: AiBackendKind): Promise<AiAuthStatus> {
    if (!isTauri()) {
      return { status: 'not_required' };
    }
    return await invoke<AiAuthStatus>('ai_backend_get_auth_status', { backend });
  },

  async aiBackendSetAuth(backend: AiBackendKind, token: string): Promise<AiAuthStatus> {
    if (!isTauri()) {
      return { status: 'configured', scheme: 'bearer' };
    }
    return await invoke<AiAuthStatus>('ai_backend_set_auth', { backend, token });
  },

  async aiBackendClearAuth(backend: AiBackendKind): Promise<AiAuthStatus> {
    if (!isTauri()) {
      return { status: 'not_required' };
    }
    return await invoke<AiAuthStatus>('ai_backend_clear_auth', { backend });
  },

  async aiBackendMigrateLocalhostEndpoint(
    backend: AiBackendKind,
    endpoint: string
  ): Promise<string> {
    if (!isTauri()) {
      const defaultPort = backend === 'ollama' ? 11434 : 1234;
      const m = endpoint.trim().match(/^(https?:\/\/)localhost(?::(\d+))?(\/.*)?$/i);
      if (!m) {
        throw new Error('Only legacy localhost endpoints can be migrated');
      }
      return `${m[1].toLowerCase()}127.0.0.1:${m[2] || defaultPort}${m[3] || ''}`.replace(/\/+$/, '');
    }
    try {
      return await invoke<string>('ai_backend_migrate_localhost_endpoint', {
        backend,
        endpoint,
      });
    } catch (err: unknown) {
      const info = err as Partial<AiBackendErrorInfo>;
      throw new Error(info?.message || String(err));
    }
  },

  async aiBackendValidateEndpoint(endpoint: string): Promise<string> {
    if (!isTauri()) {
      return endpoint.trim();
    }
    try {
      return await invoke<string>('ai_backend_validate_endpoint', { endpoint });
    } catch (err: unknown) {
      const info = err as Partial<AiBackendErrorInfo>;
      throw new Error(info?.message || String(err));
    }
  },

  async saveWallpaperFile(
    fileName: string,
    fileData: number[] | Uint8Array
  ): Promise<string> {
    if (!isTauri()) {
      return `/home/user/Pictures/${fileName}`;
    }
    const dataArray = Array.isArray(fileData) ? fileData : Array.from(fileData);
    return await invoke<string>('save_wallpaper_file', {
      fileName,
      fileData: dataArray,
    });
  },

  async pickWallpaperFile(): Promise<string | null> {
    if (!isTauri()) {
      return '/home/user/Pictures/wallpaper.jpg';
    }
    return await invoke<string | null>('pick_wallpaper_file');
  },

  async validateWallpaperPath(path: string): Promise<void> {
    if (!isTauri()) {
      return;
    }
    await invoke('validate_wallpaper_path', { path });
  },

  async getSystemInfo(): Promise<SystemInfo> {
    if (!isTauri()) {
      return {
        os: 'Linux (CachyOS)',
        kernel: '7.2.0-cachyos',
        hostname: 'waddle-host',
        default_shell: '/bin/bash',
        user: 'user',
      };
    }
    return await invoke<SystemInfo>('get_system_info');
  },

  // Kitty Graphics Operations
  async kittyReadFile(
    path: string,
    allowedDir?: string,
    maxBytes?: number,
    maxDimension?: number,
    isTemp?: boolean
  ): Promise<{ data: string; mime: string; width?: number; height?: number }> {
    if (!isTauri()) {
      throw new Error('kittyReadFile is only available in Tauri environment');
    }
    return await invoke<{ data: string; mime: string; width?: number; height?: number }>(
      'kitty_read_file',
      {
        path,
        allowedDir: allowedDir || null,
        maxBytes: maxBytes || null,
        maxDimension: maxDimension || null,
        isTemp: isTemp ?? false,
      }
    );
  },

  async logKittyDebug(msg: string): Promise<void> {
    if (!isTauri()) return;
    try {
      await invoke('log_kitty_debug', { msg });
    } catch {
      // ignore
    }
  },

  // Command History SQLite Store Operations (Phase 2 Step 2.3)
  async historyUpsertRecord(record: ExecutionRecord): Promise<void> {
    if (!isTauri()) return;
    await invoke('history_upsert_record', { record });
  },

  async historyGetRecord(id: string): Promise<ExecutionRecord | null> {
    if (!isTauri()) return null;
    return await invoke<ExecutionRecord | null>('history_get_record', { id });
  },

  async historyQueryRecords(query: HistoryQuery = {}): Promise<HistoryQueryResult> {
    if (!isTauri()) {
      return { records: [], total_count: 0, has_more: false };
    }
    return await invoke<HistoryQueryResult>('history_query_records', { query });
  },

  async historyDeleteRecord(id: string): Promise<boolean> {
    if (!isTauri()) return false;
    return await invoke<boolean>('history_delete_record', { id });
  },

  async historyDeleteSessionRecords(sessionId: string): Promise<number> {
    if (!isTauri()) return 0;
    return await invoke<number>('history_delete_session_records', { sessionId });
  },

  async historyClearRecords(): Promise<number> {
    if (!isTauri()) return 0;
    return await invoke<number>('history_clear_records');
  },

  async historyGetStats(): Promise<HistoryStats> {
    if (!isTauri()) {
      return {
        total_records: 0,
        audit_records: 0,
        db_size_bytes: 0,
        recovered_from_corruption: false,
      };
    }
    return await invoke<HistoryStats>('history_get_stats');
  },

  async historyQueryAuditLog(runId?: string, limit?: number): Promise<AgentAuditEntry[]> {
    if (!isTauri()) return [];
    return await invoke<AgentAuditEntry[]>('history_query_audit_log', {
      runId: runId ?? null,
      limit: limit ?? null,
    });
  },

  async historyQueryWatchdogAuditLog(
    sessionId?: string,
    limit?: number
  ): Promise<WatchdogAuditEntry[]> {
    if (!isTauri()) return [];
    return await invoke<WatchdogAuditEntry[]>('history_query_watchdog_audit_log', {
      sessionId: sessionId ?? null,
      limit: limit ?? null,
    });
  },

  async historyDeleteBefore(beforeMs: number): Promise<number> {
    if (!isTauri()) return 0;
    return await invoke<number>('history_delete_before', { beforeMs });
  },

  async historyPruneNow(): Promise<PruneReport> {
    if (!isTauri()) {
      return { expired_deleted: 0, fifo_deleted: 0, vacuumed: false };
    }
    return await invoke<PruneReport>('history_prune_now');
  },

  async historyMigrateLegacy(entries: LegacySessionHistoryEntry[]): Promise<number> {
    if (!isTauri()) return 0;
    return await invoke<number>('history_migrate_legacy', { entries });
  },

  async historyQueryAiContext(sessionId: string, paneId?: string): Promise<AiHistoryContext> {
    if (!isTauri()) {
      return {
        session_id: sessionId,
        pane_id: paneId ?? null,
        recent_commands: [],
        recent_outputs: [],
      };
    }
    return await invoke<AiHistoryContext>('history_query_ai_context', {
      sessionId,
      paneId: paneId ?? null,
    });
  },

  // Phase 5 (Step 5.5): Rust Watchdog pipeline & diagnosis IPC
  async watchdogIngestExecutionRecord(
    record: ExecutionRecord,
    cwd?: string,
    shell?: string
  ): Promise<WatchdogIngestResponse> {
    if (!isTauri()) {
      return {
        status: 'disabled',
        should_notify: false,
        outcome: null,
        diagnosis_request: null,
      };
    }
    return await invoke<WatchdogIngestResponse>('watchdog_ingest_execution_record', {
      record,
      cwd: cwd ?? null,
      shell: shell ?? null,
    });
  },

  async watchdogIngestTerminalEvent(
    event: TerminalEvent,
    cwd?: string,
    shell?: string
  ): Promise<WatchdogIngestResponse> {
    if (!isTauri()) {
      return {
        status: 'disabled',
        should_notify: false,
        outcome: null,
        diagnosis_request: null,
      };
    }
    return await invoke<WatchdogIngestResponse>('watchdog_ingest_terminal_event', {
      event,
      cwd: cwd ?? null,
      shell: shell ?? null,
    });
  },

  async watchdogRunDiagnosis(params: {
    clusterId?: string | null;
    record?: ExecutionRecord | null;
    trigger: WatchdogDiagnosisTrigger;
    cwd?: string;
    shell?: string;
    userNote?: string;
  }): Promise<WatchdogDiagnosisResult> {
    if (!isTauri()) {
      return {
        status: 'failed',
        failure: {
          request_id: '',
          cluster_id: params.clusterId ?? '',
          kind: 'connection_failed',
          message:
            'AI diagnosis unavailable outside Tauri runtime (server status unasserted without connection check)',
          claims_server_stopped: false,
          server_stopped_claim_permitted: false,
        },
      };
    }
    return await invoke<WatchdogDiagnosisResult>('watchdog_run_diagnosis', {
      clusterId: params.clusterId ?? null,
      record: params.record ?? null,
      trigger: params.trigger,
      cwd: params.cwd ?? null,
      shell: params.shell ?? null,
      userNote: params.userNote ?? null,
    });
  },

  async watchdogGetMetrics(): Promise<WatchdogSuppressionMetrics> {
    if (!isTauri()) {
      return {
        total_events: 0,
        record_only_events: 0,
        explicit_diagnosis_events: 0,
        fatal_events: 0,
        unique_dedup_groups: 0,
        suppressed_events_total: 0,
        emitted_fatal_notifications: 0,
        suppressed_fatal_notifications: 0,
        duplicate_fatal_notifications_leaked: 0,
      };
    }
    return await invoke<WatchdogSuppressionMetrics>('watchdog_get_metrics');
  },

  // Phase 6 (Step 6.1 / 6.6): Strict per-step Agent Approval IPC
  async agentCreateApprovalRequest(params: {
    approvalId: string;
    runId: string;
    stepIndex: number;
    sessionId: string;
    paneId?: string | null;
    workspaceRoot?: string | null;
    cwd: string;
    rawCommand: string;
    timeoutMs?: number | null;
  }): Promise<AgentApprovalSubmitResult> {
    if (!isTauri()) {
      return {
        status: 'pending',
        display: {
          approval_id: params.approvalId,
          run_id: params.runId,
          step_index: params.stepIndex,
          cwd: params.cwd,
          full_command: params.rawCommand,
          command_masked: params.rawCommand,
          policy_action: 'AgentReview',
          policy_reason: 'Non-Tauri browser preview (AgentReview approval required)',
          matched_pattern: null,
          side_effects: {
            categories: ['read_only_or_unknown'],
            risk_level: 'low',
            may_modify_workspace: false,
            may_access_network: false,
            may_spawn_external_process: false,
            summary_text: 'AgentReview required (low risk / review): awaiting approval',
            warnings: ['Review the command before running (approval alone does not execute it)'],
            artifact_destinations: [],
          },
          state: 'pending',
          state_notice:
            'Awaiting approval (not executed): review before approving or denying this step',
          can_execute_phase7_handoff: false,
          was_executed: false,
          expires_at_ms: Date.now() + (params.timeoutMs ?? 300_000),
        },
      };
    }
    return await invoke<AgentApprovalSubmitResult>('agent_create_approval_request', {
      approvalId: params.approvalId,
      runId: params.runId,
      stepIndex: params.stepIndex,
      sessionId: params.sessionId,
      paneId: params.paneId ?? null,
      workspaceRoot: params.workspaceRoot ?? null,
      cwd: params.cwd,
      rawCommand: params.rawCommand,
      timeoutMs: params.timeoutMs ?? null,
    });
  },

  async agentListApprovalItems(runId?: string | null): Promise<AgentApprovalSnapshot> {
    if (!isTauri()) {
      return {
        items: [],
        blocked_notices: [],
        allows_batch_approval: false,
        allows_preapproval_list: false,
      };
    }
    return await invoke<AgentApprovalSnapshot>('agent_list_approval_items', {
      runId: runId ?? null,
    });
  },

  async agentApproveApprovalRequest(params: {
    approvalId: string;
    note?: string | null;
    workspaceRoot?: string | null;
    overwriteAcknowledged?: boolean;
  }): Promise<ApprovalDisplayInfo> {
    if (!isTauri()) {
      throw new Error('Step 6.1 approval IPC requires Tauri backend runtime');
    }
    return await invoke<ApprovalDisplayInfo>('agent_approve_approval_request', {
      approvalId: params.approvalId,
      note: params.note ?? null,
      workspaceRoot: params.workspaceRoot ?? null,
      ...(params.overwriteAcknowledged ? { overwriteAcknowledged: true } : {}),
    });
  },

  async agentDenyApprovalRequest(params: {
    approvalId: string;
    note?: string | null;
  }): Promise<ApprovalDisplayInfo> {
    if (!isTauri()) {
      throw new Error('Step 6.1 approval IPC requires Tauri backend runtime');
    }
    return await invoke<ApprovalDisplayInfo>('agent_deny_approval_request', {
      approvalId: params.approvalId,
      note: params.note ?? null,
    });
  },

  // Phase 8 (Step 8.0 / D-P8-02): Agent Run IPC (pull-authoritative + 3 milestone events)
  async agentStartRun(request: AgentStartRunRequest): Promise<AgentStartRunResponse> {
    if (!isTauri()) {
      throw new Error('Step 8.0 agent run IPC requires Tauri backend runtime');
    }
    return await invoke<AgentStartRunResponse>('agent_start_run', { request });
  },

  async agentResumeRun(runId: string): Promise<AgentRunSnapshot> {
    if (!isTauri()) {
      throw new Error('Step 8.0 agent run IPC requires Tauri backend runtime');
    }
    return await invoke<AgentRunSnapshot>('agent_resume_run', { runId });
  },

  async agentCancelRun(runId: string): Promise<AgentCancelRunResponse> {
    if (!isTauri()) {
      throw new Error('Step 8.0 agent run IPC requires Tauri backend runtime');
    }
    return await invoke<AgentCancelRunResponse>('agent_cancel_run', { runId });
  },

  async agentGetRunSnapshot(runId: string): Promise<AgentRunSnapshot> {
    if (!isTauri()) {
      throw new Error('Step 8.0 agent run IPC requires Tauri backend runtime');
    }
    return await invoke<AgentRunSnapshot>('agent_get_run_snapshot', { runId });
  },

  // Phase 9 (Step 9.4): Pipeline evaluation, approval submission, and unified execution IPC
  async pipelineEvaluate(params: {
    sessionId: string;
    segments: string[];
  }): Promise<PipelinePolicyEvaluation> {
    if (!isTauri()) {
      throw new Error('Step 9.4 pipeline IPC requires Tauri backend runtime');
    }
    return await invoke<PipelinePolicyEvaluation>('pipeline_evaluate', {
      sessionId: params.sessionId,
      segments: params.segments,
    });
  },

  async pipelineExecuteSafe(params: {
    sessionId: string;
    paneId?: string | null;
    segments: string[];
  }): Promise<PipelineSafeExecuteResponse> {
    if (!isTauri()) {
      throw new Error('Step 9.4 pipeline IPC requires Tauri backend runtime');
    }
    return await invoke<PipelineSafeExecuteResponse>('pipeline_execute_safe', {
      sessionId: params.sessionId,
      paneId: params.paneId ?? null,
      segments: params.segments,
    });
  },

  async pipelineSubmitApproval(params: {
    sessionId: string;
    paneId?: string | null;
    segments: string[];
  }): Promise<PipelineApprovalSubmitResponse> {
    if (!isTauri()) {
      throw new Error('Step 9.4 pipeline IPC requires Tauri backend runtime');
    }
    return await invoke<PipelineApprovalSubmitResponse>('pipeline_submit_approval', {
      sessionId: params.sessionId,
      paneId: params.paneId ?? null,
      segments: params.segments,
    });
  },

  async pipelineExecuteApproved(params: {
    sessionId: string;
    paneId?: string | null;
    pipelineRunId: string;
    segments: string[];
  }): Promise<CommandResult> {
    if (!isTauri()) {
      throw new Error('Step 9.4 pipeline IPC requires Tauri backend runtime');
    }
    return await invoke<CommandResult>('pipeline_execute_approved', {
      sessionId: params.sessionId,
      paneId: params.paneId ?? null,
      pipelineRunId: params.pipelineRunId,
      segments: params.segments,
    });
  },
};

// Phase 8 (Step 8.0 / D-P8-02) read-only DTO types and milestone event names
export const AGENT_RUN_EVENT_AWAITING_APPROVAL = 'agent-run-awaiting-approval';
export const AGENT_RUN_EVENT_COMPLETED = 'agent-run-completed';
export const AGENT_RUN_EVENT_FAILED = 'agent-run-failed';

export type AgentRunStateName =
  | 'created'
  | 'planning'
  | 'awaiting_approval'
  | 'running'
  | 'reviewing'
  | 'completed'
  | 'failed'
  | 'cancelled';

export interface AgentStartRunRequest {
  user_request: string;
  workspace_root?: string | null;
  cwd?: string | null;
  shell?: string | null;
}

export interface AgentRunEventPayload {
  run_id: string;
}

export interface AgentApprovalStepBinding {
  run_id: string;
  plan_revision: number;
  step_index: number;
  approval_id: string;
}

export interface AgentRunStepSnapshot {
  step_index: number;
  objective: string;
  gate: string;
  command_state: string;
  exit_code: number | null;
  output_masked: string | null;
}

export interface AgentRunSnapshot {
  run_id: string;
  session_id: string;
  state: AgentRunStateName;
  plan_revision: number;
  total_steps_executed: number;
  max_steps?: number;
  replans_used: number;
  terminal_reason: Record<string, unknown> | null;
  terminal_error: string | null;
  cancel_requested: boolean;
  driving: boolean;
  session_locked: boolean;
  had_execution_deferred: boolean;
  goal_summary: string | null;
  steps: AgentRunStepSnapshot[];
  approval_bindings: AgentApprovalStepBinding[];
  created_at_ms: number;
  updated_at_ms: number;
}

export interface AgentStartRunResponse {
  run_id: string;
  snapshot: AgentRunSnapshot;
}

export interface AgentCancelRunResponse {
  run_id: string;
  accepted: boolean;
  state: AgentRunStateName;
}

export interface BuildInfo {
  version: string;
  commit: string;
  commit_date: string;
  dirty: boolean;
}

