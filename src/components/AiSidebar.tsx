import React, { useState, useRef, useEffect } from 'react';
import {
  Bot,
  Send,
  X,
  Trash2,
  Play,
  CornerDownLeft,
  Copy,
  Check,
  Loader2,
  Download,
  FileText,
  FileJson,
  AlertCircle,
  Sparkles,
  MessageSquare,
  History,
  SlidersHorizontal,
  BookOpen,
} from 'lucide-react';
import ReactMarkdown from 'react-markdown';
import remarkGfm from 'remark-gfm';
import { AppConfig, ChatMessage, ExecutionRecord, TerminalContext, AgentApprovalSnapshot, ProjectRulesInfo } from '../types';
import { TauriApi } from '../services/tauriApi';
import { useI18n } from '../i18n';
import { DangerousCommandModal } from './DangerousCommandModal';
import { maskSecrets } from '../services/secretMasker';
import { HistoryPanelTab } from './HistoryPanelTab';
import { AgentApprovalPanel } from './AgentApprovalPanel';
import { AgentRunPanel } from './AgentRunPanel';
import {
  DEFAULT_PIPELINE_STAGES,
  INITIAL_PIPELINE_RUN_STATE,
  PipelineBuilderPanel,
  type PipelineRunState,
  type PipelineStage,
} from './PipelineBuilderPanel';
import type { AgentRunSnapshot } from '../services/tauriApi';
import {
  ChatMode,
  CommandSuggestionCard,
  dispatchCommandRun,
  formatProjectRulesBadge,
  selectSuggestionAlternative,
} from './CommandSuggestionCard';

export type CopilotTab = 'chat' | 'agent' | 'history' | 'pipeline';

export const CHAT_TEXTAREA_MAX_HEIGHT_PX = 100;

export function computeChatTextareaHeight(
  scrollHeight: number,
  value: string,
  maxHeight: number = CHAT_TEXTAREA_MAX_HEIGHT_PX
): { heightPx: number | null; overflowY: 'auto' | 'hidden' } {
  if (!value) {
    return { heightPx: null, overflowY: 'hidden' };
  }
  const normalized = Number.isFinite(scrollHeight) ? Math.max(0, Math.ceil(scrollHeight)) : 0;
  if (normalized > maxHeight) {
    return { heightPx: maxHeight, overflowY: 'auto' };
  }
  return { heightPx: normalized, overflowY: 'hidden' };
}

export interface ChatModeRequest {
  mode: ChatMode;
  seq: number;
}

export interface AiSidebarProps {
  isOpen: boolean;
  onClose: () => void;
  context: TerminalContext;
  onInsertCommand: (command: string) => void;
  onExecuteCommand: (command: string, confirmed?: boolean) => void;
  onOpenFile?: (filePath: string, line?: number) => void;
  activeTab?: CopilotTab;
  onTabChange?: (tab: CopilotTab) => void;
  activeSessionId?: string;
  activePaneId?: string;
  onDiagnoseRecord?: (record: ExecutionRecord) => void;
  aiConfig?: AppConfig['ai'];
  initialAgentSnapshot?: AgentApprovalSnapshot;
  initialAgentRunSnapshot?: AgentRunSnapshot | null;
  initialChatMode?: ChatMode;
  chatModeRequest?: ChatModeRequest | null;
  onChatModeChange?: (mode: ChatMode) => void;
  initialMessages?: ChatMessage[];
  initialProjectRules?: ProjectRulesInfo | null;
}

export const AiSidebar: React.FC<AiSidebarProps> = ({
  isOpen,
  onClose,
  context,
  onInsertCommand,
  onExecuteCommand,
  onOpenFile,
  activeTab,
  onTabChange,
  activeSessionId,
  activePaneId,
  onDiagnoseRecord,
  aiConfig,
  initialAgentSnapshot,
  initialAgentRunSnapshot,
  initialChatMode,
  chatModeRequest,
  onChatModeChange,
  initialMessages,
  initialProjectRules,
}) => {
  const { t } = useI18n();
  const [internalTab, setInternalTab] = useState<CopilotTab>('chat');
  const currentTab = activeTab ?? internalTab;
  const selectTab = (tab: CopilotTab) => {
    setInternalTab(tab);
    onTabChange?.(tab);
  };
  const [chatMode, setChatMode] = useState<ChatMode>(
    () => chatModeRequest?.mode ?? initialChatMode ?? 'chat'
  );
  const selectChatMode = (mode: ChatMode) => {
    setChatMode(mode);
    onChatModeChange?.(mode);
  };
  const [messages, setMessages] = useState<ChatMessage[]>(
    initialMessages ?? [
      {
        id: 'welcome',
        role: 'assistant',
        content: t.copilot.welcomeMessage,
      },
    ]
  );
  const [input, setInput] = useState('');
  const [isStreaming, setIsStreaming] = useState(false);
  const [isGenerating, setIsGenerating] = useState(false);
  const [activeRules, setActiveRules] = useState<ProjectRulesInfo | null>(
    initialProjectRules ?? null
  );
  const loadedRulesKeyRef = useRef<string | null>(
    initialProjectRules !== undefined ? `${context.cwd}::${context.language ?? ''}` : null
  );
  const [copiedCode, setCopiedCode] = useState<string | null>(null);
  const [confirmCmd, setConfirmCmd] = useState<string | null>(null);
  const [isExportMenuOpen, setIsExportMenuOpen] = useState(false);
  const [agentRunSnapshot, setAgentRunSnapshot] = useState<AgentRunSnapshot | null>(
    initialAgentRunSnapshot ?? null
  );
  const [approvalRefreshTrigger, setApprovalRefreshTrigger] = useState(0);
  const prevAgentRunStateRef = useRef<AgentRunSnapshot['state'] | null>(
    initialAgentRunSnapshot?.state ?? null
  );
  const [agentRunRequestText, setAgentRunRequestText] = useState('');
  const [pipelineStages, setPipelineStages] = useState<PipelineStage[]>(DEFAULT_PIPELINE_STAGES);
  const [pipelineRunState, setPipelineRunState] =
    useState<PipelineRunState>(INITIAL_PIPELINE_RUN_STATE);
  const chatBottomRef = useRef<HTMLDivElement>(null);
  const chatTextareaRef = useRef<HTMLTextAreaElement>(null);
  const lastAppliedModeSeqRef = useRef<number>(0);
  const exportMenuRef = useRef<HTMLDivElement>(null);

  useEffect(() => {
    const nextState = agentRunSnapshot?.state ?? null;
    if (nextState === 'awaiting_approval' && prevAgentRunStateRef.current !== 'awaiting_approval') {
      setApprovalRefreshTrigger((n) => n + 1);
    }
    prevAgentRunStateRef.current = nextState;
  }, [agentRunSnapshot?.state]);

  useEffect(() => {
    if (!isOpen || currentTab !== 'chat' || !chatModeRequest) return;
    if (chatModeRequest.seq === lastAppliedModeSeqRef.current) return;
    lastAppliedModeSeqRef.current = chatModeRequest.seq;
    setChatMode(chatModeRequest.mode);
    onChatModeChange?.(chatModeRequest.mode);
    const focusInput = () => {
      chatTextareaRef.current?.focus();
    };
    if (typeof requestAnimationFrame === 'function') {
      const rafId = requestAnimationFrame(focusInput);
      return () => cancelAnimationFrame(rafId);
    }
    const timerId = window.setTimeout(focusInput, 0);
    return () => window.clearTimeout(timerId);
  }, [isOpen, currentTab, chatModeRequest, onChatModeChange]);

  const downloadFile = (filename: string, mimeType: string, content: string) => {
    const blob = new Blob([content], { type: mimeType });
    const url = URL.createObjectURL(blob);
    const a = document.createElement('a');
    a.href = url;
    a.download = filename;
    document.body.appendChild(a);
    a.click();
    document.body.removeChild(a);
    URL.revokeObjectURL(url);
  };

  const handleExportMarkdown = () => {
    const now = new Date();
    const timestamp = now.toISOString().replace(/[:.]/g, '-').slice(0, 19);
    const header = `# Waddle AI Chat Export\n\n- Date: ${now.toLocaleString()}\n- Working Directory: \`${context.cwd}\`\n- Shell: \`${context.shell}\`\n\n---\n\n`;
    const body = messages
      .map((msg) => {
        const roleName = msg.role === 'user' ? 'User' : 'Assistant';
        return `### ${roleName}\n\n${msg.content}\n`;
      })
      .join('\n---\n\n');
    downloadFile(`waddle-ai-chat-${timestamp}.md`, 'text/markdown;charset=utf-8', maskSecrets(header + body).maskedText);
    setIsExportMenuOpen(false);
  };

  const handleExportJson = () => {
    const now = new Date();
    const timestamp = now.toISOString().replace(/[:.]/g, '-').slice(0, 19);
    const exportData = {
      exportedAt: now.toISOString(),
      context,
      messages,
    };
    const jsonStr = JSON.stringify(exportData, null, 2);
    downloadFile(`waddle-ai-chat-${timestamp}.json`, 'application/json;charset=utf-8', maskSecrets(jsonStr).maskedText);
    setIsExportMenuOpen(false);
  };

  // Close export menu on outside click or Escape (matches FileTreeSidebar / EditorPane popovers)
  useEffect(() => {
    const handleClickOutside = (e: MouseEvent) => {
      if (exportMenuRef.current && !exportMenuRef.current.contains(e.target as Node)) {
        setIsExportMenuOpen(false);
      }
    };
    const handleKeyDown = (e: KeyboardEvent) => {
      if (e.key === 'Escape') {
        e.stopPropagation();
        setIsExportMenuOpen(false);
      }
    };
    if (isExportMenuOpen) {
      document.addEventListener('mousedown', handleClickOutside);
      document.addEventListener('keydown', handleKeyDown);
      return () => {
        document.removeEventListener('mousedown', handleClickOutside);
        document.removeEventListener('keydown', handleKeyDown);
      };
    }
  }, [isExportMenuOpen]);

  const handleRun = (cmd: string, forceDangerous = false) => {
    dispatchCommandRun(cmd, forceDangerous, setConfirmCmd, onExecuteCommand);
  };
  const activeStreamCleanupRef = useRef<(() => void) | null>(null);

  useEffect(() => {
    if (!isOpen || currentTab !== 'chat' || chatMode !== 'command' || !context.cwd) {
      return;
    }
    const rulesKey = `${context.cwd}::${context.language ?? ''}`;
    if (loadedRulesKeyRef.current === rulesKey) {
      return;
    }
    let cancelled = false;
    TauriApi.getProjectRules(context.cwd, context.language).then((rules) => {
      if (cancelled) return;
      loadedRulesKeyRef.current = rulesKey;
      setActiveRules(rules);
    });
    return () => {
      cancelled = true;
    };
  }, [isOpen, currentTab, chatMode, context.cwd, context.language]);

  const hasErrorInRecentOutput = React.useMemo(() => {
    if (!context.recent_output) return false;
    const lower = context.recent_output.toLowerCase();
    return (
      lower.includes('error') ||
      lower.includes('fatal') ||
      lower.includes('failed') ||
      lower.includes('command not found') ||
      lower.includes('permission denied') ||
      lower.includes('no such file') ||
      lower.includes('traceback')
    );
  }, [context.recent_output]);

  useEffect(() => {
    chatBottomRef.current?.scrollIntoView({ behavior: 'smooth' });
  }, [messages, isStreaming, isGenerating]);

  useEffect(() => {
    const el = chatTextareaRef.current;
    if (!el) return;
    el.style.height = 'auto';
    const next = computeChatTextareaHeight(el.scrollHeight, input);
    el.style.height = next.heightPx === null ? '' : `${next.heightPx}px`;
    el.style.overflowY = next.overflowY;
  }, [input, isOpen, currentTab]);

  const handleSend = async () => {
    if (!input.trim() || isStreaming) return;

    const userMsg: ChatMessage = {
      id: 'user-' + Date.now(),
      role: 'user',
      content: input.trim(),
    };

    const assistantMsgId = 'assistant-' + Date.now();
    const assistantMsg: ChatMessage = {
      id: assistantMsgId,
      role: 'assistant',
      content: '',
    };

    const newMessages = [...messages, userMsg];
    setMessages([...newMessages, assistantMsg]);
    setInput('');
    setIsStreaming(true);

    const chatId = 'chat-' + Date.now();

    const sanitizedContext: TerminalContext = {
      ...context,
      recent_command: context.recent_command
        ? maskSecrets(context.recent_command).maskedText
        : undefined,
      recent_output: context.recent_output
        ? maskSecrets(context.recent_output).maskedText
        : undefined,
    };

    const cleanup = await TauriApi.streamAiChat(
      chatId,
      newMessages,
      sanitizedContext,
      (chunk) => {
        setMessages((prev) =>
          prev.map((msg) =>
            msg.id === assistantMsgId
              ? { ...msg, content: msg.content + chunk }
              : msg
          )
        );
      },
      () => {
        setIsStreaming(false);
      },
      aiConfig
    );

    activeStreamCleanupRef.current = cleanup;
  };

  const handleGenerateCommand = async () => {
    const prompt = input.trim();
    if (!prompt || isGenerating) return;

    const userMsg: ChatMessage = {
      id: 'user-' + Date.now(),
      role: 'user',
      content: prompt,
    };

    setMessages((prev) => [...prev, userMsg]);
    setInput('');
    setIsGenerating(true);

    try {
      const suggestion = await TauriApi.generateCommand(prompt, context);
      const assistantMsg: ChatMessage = {
        id: 'cmd-' + Date.now(),
        role: 'assistant',
        content: `\`\`\`\n${suggestion.command}\n\`\`\`\n\n${suggestion.explanation}`,
        commandSuggestion: suggestion,
      };
      setMessages((prev) => [...prev, assistantMsg]);
    } catch (err: unknown) {
      const errMsg: ChatMessage = {
        id: 'cmd-err-' + Date.now(),
        role: 'assistant',
        content: `${t.copilot.commandMode.errorPrefix}: ${String(err)}`,
      };
      setMessages((prev) => [...prev, errMsg]);
    } finally {
      setIsGenerating(false);
    }
  };

  const handleSelectAlternative = (msgId: string | undefined, alt: string) => {
    if (!msgId) return;
    setMessages((prev) =>
      prev.map((msg) => {
        if (msg.id !== msgId || !msg.commandSuggestion) return msg;
        const nextSuggestion = selectSuggestionAlternative(msg.commandSuggestion, alt);
        return {
          ...msg,
          content: `\`\`\`\n${nextSuggestion.command}\n\`\`\`\n\n${nextSuggestion.explanation}`,
          commandSuggestion: nextSuggestion,
        };
      })
    );
  };

  const handleSubmit = () => {
    if (chatMode === 'command') {
      void handleGenerateCommand();
    } else {
      void handleSend();
    }
  };

  const isBusy = chatMode === 'command' ? isGenerating : isStreaming;

  const handleClearHistory = () => {
    if (activeStreamCleanupRef.current) {
      activeStreamCleanupRef.current();
    }
    setMessages([
      {
        id: 'welcome',
        role: 'assistant',
        content: t.copilot.welcomeMessage,
      },
    ]);
    setIsStreaming(false);
    setIsGenerating(false);
  };

  const handleCopy = (code: string) => {
    navigator.clipboard.writeText(code);
    setCopiedCode(code);
    setTimeout(() => setCopiedCode(null), 2000);
  };

  if (!isOpen) return null;

  return (
    <aside
      className="ai-sidebar copilot-panel"
      data-active-tab={currentTab}
      aria-label={t.copilot.title}
    >
      <div className="sidebar-header">
        <div className="sidebar-title">
          <Bot size={16} />
          <span>{t.copilot.title}</span>
        </div>
        <div style={{ display: 'flex', gap: '4px', position: 'relative' }}>
          {currentTab === 'chat' && (
            <div ref={exportMenuRef} style={{ position: 'relative' }}>
            <button
              className={`action-btn ${isExportMenuOpen ? 'active' : ''}`}
              onClick={() => setIsExportMenuOpen(!isExportMenuOpen)}
              title={t.copilot.exportChat}
              aria-label={t.copilot.exportChat}
              aria-haspopup="menu"
              aria-expanded={isExportMenuOpen}
              disabled={messages.length <= 1}
            >
              <Download size={13} />
            </button>
            {isExportMenuOpen && (
              <div
                className="ai-export-dropdown"
                style={{
                  position: 'absolute',
                  top: '100%',
                  right: 0,
                  marginTop: '6px',
                  backgroundColor: '#1e2330',
                  border: '1px solid rgba(255, 255, 255, 0.12)',
                  borderRadius: '6px',
                  boxShadow: '0 8px 24px rgba(0,0,0,0.4)',
                  zIndex: 1000,
                  minWidth: '180px',
                  padding: '4px',
                  display: 'flex',
                  flexDirection: 'column',
                  gap: '2px',
                }}
              >
                <button
                  className="export-item-btn"
                  onClick={handleExportMarkdown}
                  style={{
                    display: 'flex',
                    alignItems: 'center',
                    gap: '8px',
                    padding: '6px 10px',
                    background: 'transparent',
                    border: 'none',
                    borderRadius: '4px',
                    color: '#e2e8f0',
                    fontSize: '12px',
                    cursor: 'pointer',
                    textAlign: 'left',
                    width: '100%',
                  }}
                  onMouseEnter={(e) => (e.currentTarget.style.backgroundColor = 'rgba(255,255,255,0.08)')}
                  onMouseLeave={(e) => (e.currentTarget.style.backgroundColor = 'transparent')}
                >
                  <FileText size={13} color="#38bdf8" />
                  <span>{t.copilot.exportMarkdown}</span>
                </button>
                <button
                  className="export-item-btn"
                  onClick={handleExportJson}
                  style={{
                    display: 'flex',
                    alignItems: 'center',
                    gap: '8px',
                    padding: '6px 10px',
                    background: 'transparent',
                    border: 'none',
                    borderRadius: '4px',
                    color: '#e2e8f0',
                    fontSize: '12px',
                    cursor: 'pointer',
                    textAlign: 'left',
                    width: '100%',
                  }}
                  onMouseEnter={(e) => (e.currentTarget.style.backgroundColor = 'rgba(255,255,255,0.08)')}
                  onMouseLeave={(e) => (e.currentTarget.style.backgroundColor = 'transparent')}
                >
                  <FileJson size={13} color="#f59e0b" />
                  <span>{t.copilot.exportJson}</span>
                </button>
              </div>
            )}
            </div>
          )}
          {currentTab === 'chat' && (
            <button
              className="action-btn"
              onClick={handleClearHistory}
              title={t.common.clear}
              aria-label={t.common.clear}
            >
              <Trash2 size={13} />
            </button>
          )}
          <button
            className="action-btn"
            onClick={onClose}
            title={t.common.close}
            aria-label={t.common.close}
          >
            <X size={14} />
          </button>
        </div>
      </div>

      {/* Copilot 4-tab switcher (D-A4: Chat / Agent / History / Pipeline) */}
      <div className="copilot-tabs" role="tablist" aria-label={t.copilot.title}>
        <button
          type="button"
          role="tab"
          aria-selected={currentTab === 'chat'}
          className={`copilot-tab-btn ${currentTab === 'chat' ? 'active' : ''}`}
          onClick={() => selectTab('chat')}
        >
          <MessageSquare size={13} />
          <span>{t.copilot.tabs.chat}</span>
        </button>
        <button
          type="button"
          role="tab"
          aria-selected={currentTab === 'agent'}
          className={`copilot-tab-btn ${currentTab === 'agent' ? 'active' : ''}`}
          onClick={() => selectTab('agent')}
        >
          <Bot size={13} />
          <span>{t.copilot.tabs.agent}</span>
        </button>
        <button
          type="button"
          role="tab"
          aria-selected={currentTab === 'history'}
          className={`copilot-tab-btn ${currentTab === 'history' ? 'active' : ''}`}
          onClick={() => selectTab('history')}
        >
          <History size={13} />
          <span>{t.copilot.tabs.history}</span>
        </button>
        <button
          type="button"
          role="tab"
          aria-selected={currentTab === 'pipeline'}
          className={`copilot-tab-btn ${currentTab === 'pipeline' ? 'active' : ''}`}
          onClick={() => selectTab('pipeline')}
        >
          <SlidersHorizontal size={13} />
          <span>{t.copilot.tabs.pipeline}</span>
        </button>
      </div>

      {currentTab === 'chat' && (
        <>
          <div className="chat-history">
        {messages.map((msg, index) => (
          <div key={msg.id || index} className={`chat-bubble ${msg.role}`}>
            {msg.role === 'assistant' && msg.commandSuggestion ? (
              <CommandSuggestionCard
                suggestion={msg.commandSuggestion}
                copiedCommand={copiedCode}
                onCopy={handleCopy}
                onInsert={onInsertCommand}
                onRun={handleRun}
                onSelectAlternative={(alt) => handleSelectAlternative(msg.id, alt)}
              />
            ) : msg.role === 'assistant' ? (
              <div className="chat-markdown">
                <ReactMarkdown
                  remarkPlugins={[remarkGfm]}
                  components={{
                    table({ node: _node, children, ...props }) {
                      return (
                        <div className="chat-table-scroll">
                          <table {...props}>{children}</table>
                        </div>
                      );
                    },
                    pre({ node: _node, children, ...props }) {
                      const codeChild = React.Children.toArray(children).find(
                        (child): child is React.ReactElement<{ children?: React.ReactNode }> =>
                          React.isValidElement(child) && child.type === 'code'
                      );
                      const rawCode = codeChild
                        ? String(codeChild.props.children ?? '')
                        : String(children ?? '');
                      const codeContent = rawCode.replace(/\n$/, '');

                      return (
                        <div style={{ position: 'relative', margin: '8px 0', minWidth: 0, maxWidth: '100%' }}>
                          <pre {...props}>{children}</pre>
                          <div className="chat-code-block-actions">
                            <button
                              className="action-btn"
                              style={{ padding: '3px 8px', fontSize: '11px' }}
                              onClick={() => handleCopy(codeContent)}
                              title={t.common.copy}
                            >
                              {copiedCode === codeContent ? (
                                <Check size={12} color="#10b981" />
                              ) : (
                                <Copy size={12} />
                              )}
                              <span>{copiedCode === codeContent ? t.common.copied : t.common.copy}</span>
                            </button>
                            <button
                              className="action-btn"
                              style={{ padding: '3px 8px', fontSize: '11px' }}
                              onClick={() => onInsertCommand(codeContent)}
                              title={t.common.insertTooltip}
                            >
                              <CornerDownLeft size={12} />
                              <span>{t.common.insert}</span>
                            </button>
                            <button
                              className="btn-primary"
                              style={{ padding: '3px 8px', fontSize: '11px' }}
                              onClick={() => handleRun(codeContent)}
                              title={t.common.run}
                            >
                              <Play size={12} />
                              <span>{t.common.run}</span>
                            </button>
                          </div>
                        </div>
                      );
                    },
                  }}
                >
                  {msg.content || (isStreaming ? `${t.common.loading}...` : '')}
                </ReactMarkdown>
              </div>
            ) : (
              <div>{msg.content}</div>
            )}
          </div>
        ))}
        <div ref={chatBottomRef} />
      </div>

      <div className="chat-input-area">
        {/* Quick Error Diagnostic Chip */}
        {hasErrorInRecentOutput && (
          <div
            style={{
              display: 'flex',
              alignItems: 'center',
              justifyContent: 'space-between',
              marginBottom: '8px',
              padding: '6px 10px',
              background: 'rgba(244, 63, 94, 0.1)',
              border: '1px solid rgba(244, 63, 94, 0.3)',
              borderRadius: '6px',
              fontSize: '11px',
              color: '#fda4af',
            }}
          >
            <div style={{ display: 'flex', alignItems: 'center', gap: '6px', overflow: 'hidden', textOverflow: 'ellipsis', whiteSpace: 'nowrap' }}>
              <AlertCircle size={12} color="#f43f5e" />
              <span>{t.copilot.recentError} <code>{context.recent_command || 'Command'}</code></span>
            </div>
            <button
              type="button"
              className="action-btn"
              style={{
                fontSize: '10px',
                padding: '2px 8px',
                background: 'rgba(244, 63, 94, 0.2)',
                border: '1px solid rgba(244, 63, 94, 0.4)',
                color: '#f8fafc',
                borderRadius: '4px',
                cursor: 'pointer',
                whiteSpace: 'nowrap',
              }}
              onClick={() => {
                const cleanCmd = context.recent_command
                  ? maskSecrets(context.recent_command).maskedText
                  : '';
                const errSnippet = context.recent_output
                  ? maskSecrets(context.recent_output.slice(-500).trim()).maskedText
                  : '';
                setInput(t.copilot.askFixPrompt(cleanCmd, errSnippet));
              }}
            >
              <Sparkles size={10} color="#38bdf8" style={{ marginRight: 3 }} />
              {t.copilot.askFixBtn}
            </button>
          </div>
        )}

        <div className="chat-mode-bar">
          <div
            className="chat-mode-toggle"
            role="group"
            aria-label={t.copilot.commandMode.modeToggleLabel}
          >
            <button
              type="button"
              className={`chat-mode-chip ${chatMode === 'chat' ? 'active' : ''}`}
              aria-pressed={chatMode === 'chat'}
              data-mode="chat"
              onClick={() => selectChatMode('chat')}
            >
              <MessageSquare size={11} />
              <span>{t.copilot.commandMode.chatLabel}</span>
            </button>
            <button
              type="button"
              className={`chat-mode-chip ${chatMode === 'command' ? 'active' : ''}`}
              aria-pressed={chatMode === 'command'}
              data-mode="command"
              onClick={() => selectChatMode('command')}
            >
              <Sparkles size={11} />
              <span>{t.copilot.commandMode.commandLabel}</span>
            </button>
          </div>

          {chatMode === 'command' && activeRules && (() => {
            const badge = formatProjectRulesBadge(activeRules, context.language);
            return (
              <span className="chat-rules-badge" title={badge.tooltip}>
                <BookOpen size={11} />
                <span>{badge.label} {badge.localeTag}</span>
              </span>
            );
          })()}
        </div>

        <div className="chat-input-box">
          <textarea
            ref={chatTextareaRef}
            className="chat-textarea"
            placeholder={
              chatMode === 'command'
                ? t.aiCommand.promptPlaceholder
                : t.copilot.promptPlaceholder
            }
            aria-label={
              chatMode === 'command'
                ? t.aiCommand.promptPlaceholder
                : t.copilot.promptPlaceholder
            }
            rows={1}
            value={input}
            disabled={chatMode === 'command' && isGenerating}
            onChange={(e) => setInput(e.target.value)}
            onKeyDown={(e) => {
              if (e.key === 'Enter' && !e.shiftKey) {
                e.preventDefault();
                handleSubmit();
              }
            }}
          />
          <button
            id="btn-send-chat"
            className="btn-primary"
            style={{ padding: '6px 10px', borderRadius: '6px', flexShrink: 0 }}
            onClick={handleSubmit}
            disabled={isBusy || !input.trim()}
            title={chatMode === 'command' ? t.aiCommand.generate : t.copilot.commandMode.chatLabel}
            aria-label={chatMode === 'command' ? t.aiCommand.generate : t.copilot.commandMode.chatLabel}
          >
            {isBusy ? (
              <Loader2 size={14} className="animate-spin" />
            ) : chatMode === 'command' ? (
              <Sparkles size={14} />
            ) : (
              <Send size={14} />
            )}
          </button>
        </div>
      </div>
        </>
      )}

      {currentTab === 'history' && (
        <HistoryPanelTab
          activeSessionId={activeSessionId}
          cwd={context.cwd}
          onInsertCommand={onInsertCommand}
          onDiagnoseRecord={onDiagnoseRecord}
          onOpenFile={onOpenFile}
        />
      )}

      {currentTab === 'agent' && (
        <div className="agent-tab-container">
          <AgentRunPanel
            cwd={context.cwd}
            context={context}
            aiConfig={aiConfig}
            initialSnapshot={agentRunSnapshot}
            initialRequestText={agentRunRequestText}
            onSnapshotChange={setAgentRunSnapshot}
            onRequestTextChange={setAgentRunRequestText}
            onOpenFile={onOpenFile}
          />
          <AgentApprovalPanel
            cwd={context.cwd}
            activeSessionId={activeSessionId}
            initialSnapshot={initialAgentSnapshot}
            refreshTrigger={approvalRefreshTrigger}
            currentRunId={agentRunSnapshot?.run_id ?? null}
            resetApprovalsOnRunStart={aiConfig?.agent_reset_approvals_on_run_start !== false}
            allowFileCreation={aiConfig?.agent_allow_file_creation === true}
            allowTee={aiConfig?.agent_allow_tee === true}
          />
        </div>
      )}

      {currentTab === 'pipeline' && (
        <PipelineBuilderPanel
          stages={pipelineStages}
          onStagesChange={setPipelineStages}
          activeSessionId={activeSessionId}
          activePaneId={activePaneId}
          initialRunState={pipelineRunState}
          onRunStateChange={setPipelineRunState}
          allowFileCreation={aiConfig?.pipeline_allow_file_creation === true}
          allowTee={aiConfig?.pipeline_allow_tee === true}
        />
      )}

      {currentTab === 'chat' && confirmCmd && (
        <DangerousCommandModal
          isOpen={true}
          command={confirmCmd}
          onConfirmExecute={() => {
            onExecuteCommand(confirmCmd, true);
            setConfirmCmd(null);
          }}
          onSafeInsert={() => {
            onInsertCommand(confirmCmd);
            setConfirmCmd(null);
          }}
          onClose={() => setConfirmCmd(null)}
        />
      )}
    </aside>
  );
};
