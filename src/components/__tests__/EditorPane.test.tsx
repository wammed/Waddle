import { describe, it, expect, vi } from 'vitest';
import fs from 'node:fs';
import path from 'node:path';
import { renderToStaticMarkup } from 'react-dom/server';
import { EditorPane } from '../EditorPane';
import { EditorAiEditModal } from '../EditorAiEditModal';
import { AppConfig, TerminalContext } from '../../types';
import { captureEditorSelectionSnapshot } from '../../services/editorAiEdit';

vi.mock('../../services/tauriApi', () => ({
  TauriApi: {
    listDirectoryFiles: vi.fn().mockResolvedValue([]),
    editorOpenFile: vi.fn().mockResolvedValue({
      content: 'console.log("hello");',
      original_path: '/path/to/test.ts',
      canonical_path: '/path/to/test.ts',
      is_symlink: false,
      is_readonly: false,
      readonly_reason: null,
      warning_message: null,
      has_autosave: false,
      autosave_content: null,
      autosave_timestamp: null,
    }),
    editorSaveFile: vi.fn().mockResolvedValue({
      success: true,
      error_message: null,
      is_readonly_blocked: false,
      readonly_reason: null,
      backup_created: null,
    }),
  },
}));

vi.mock('../../i18n', () => ({
  useI18n: () => ({
    t: {
      editor: {
        title: 'Script Editor',
        run: 'Run in Terminal',
        runTooltip: 'Run in Terminal',
        saveTooltip: 'Save (Ctrl+S)',
        closeTooltip: 'Close',
        pathPlaceholder: 'Enter file path...',
        selectPlaceholder: 'Select file...',
        textareaPlaceholder: 'Write or paste code here...',
        aiModalTitle: 'AI Code Assistant',
        aiPromptPlaceholder: 'Enter instructions...',
        applyAiEdit: 'Apply',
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
        openFile: 'Open',
        newFile: 'New File',
        wordWrap: 'Word Wrap',
        readOnlyBadge: 'Read Only',
        lineCol: 'Line',
      },
      common: {
        cancel: 'Cancel',
      },
    },
    language: 'ja',
  }),
}));

const mockConfig: AppConfig = {
  general: {
    language: 'ja',
  },
  terminal: {
    font_family: 'monospace',
    font_size: 14,
    theme: 'dark',
    cursor_style: 'block',
    cursor_blink: true,
    opacity: 1.0,
    scrollback: 5000,
  },
  ai: {
    provider: 'ollama',
    ollama_endpoint: 'http://127.0.0.1:11434',
    ollama_model: 'codellama',
    temperature: 0.7,
  },
};

const mockContext: TerminalContext = {
  os: 'linux',
  shell: '/bin/bash',
  cwd: '/home/user',
};

describe('EditorPane', () => {
  it('renders editor container with textarea and actions when open', () => {
    const html = renderToStaticMarkup(
      <EditorPane
        isOpen={true}
        onClose={vi.fn()}
        cwd="/home/user"
        config={mockConfig}
        context={mockContext}
        onExecuteInTerminal={vi.fn()}
      />
    );

    expect(html).toContain('editor-container');
    expect(html).toContain('Script Editor');
  });

  it('renders empty when isOpen is false', () => {
    const html = renderToStaticMarkup(
      <EditorPane
        isOpen={false}
        onClose={vi.fn()}
        cwd="/home/user"
        config={mockConfig}
        context={mockContext}
        onExecuteInTerminal={vi.fn()}
      />
    );

    expect(html).toBe('');
  });

  it('preserves line-jump one-shot semantics, existing-tab reuse, MAX_TABS guard, and read-only handling (Step 8.9)', () => {
    const src = fs.readFileSync(
      path.resolve(process.cwd(), 'src/components/EditorPane.tsx'),
      'utf8'
    );
    expect(src).toContain('targetLine?: number | null;');
    expect(src).toContain('targetOpenSeq?: number;');
    expect(src).toContain('computeLineJumpRange(targetTab.content, pending.line)');
    // One-shot clear before focusing/selecting so subsequent edits/scrolls are untouched
    expect(src).toContain('pendingLineJumpRef.current = null;');
    // Line-less open continues to work via optional requestedLine
    const openFileStart = src.indexOf('const handleOpenFile = async (name: string, requestedLine?: number) => {');
    expect(openFileStart).toBeGreaterThan(-1);
    const openFileBody = src.slice(openFileStart);
    // Step 9.0-6: tilde paths (`~` / `~/...`) are not prefixed with cwd.
    expect(openFileBody).toContain("name === '~' || name.startsWith('~/')");
    // Existing-tab reuse happens before MAX_TABS check and jumps without duplicating tab
    const existingIdx = openFileBody.indexOf('if (existing) {');
    const maxTabsIdx = openFileBody.indexOf('if (tabs.length >= MAX_TABS) {');
    expect(existingIdx).toBeGreaterThan(-1);
    expect(maxTabsIdx).toBeGreaterThan(existingIdx);
    // Read-only flag preserved from backend response
    expect(src).toContain('isReadOnly: res.is_readonly,');
  });
});

describe('EditorAiEditModal', () => {
  it('tracks saved AI provider and model in the modal title', () => {
    const snapshot = captureEditorSelectionSnapshot('hello\nworld', 0, 0);

    const ollamaHtml = renderToStaticMarkup(
      <EditorAiEditModal
        isOpen={true}
        aiConfig={mockConfig.ai}
        instruction=""
        onInstructionChange={vi.fn()}
        isGenerating={false}
        error={null}
        selectionSnapshot={snapshot}
        generationMode="insert"
        onGenerationModeChange={vi.fn()}
        proposal={null}
        applyTarget="cursor"
        onApplyTargetChange={vi.fn()}
        onGenerate={vi.fn()}
        onBackToPrompt={vi.fn()}
        onApply={vi.fn()}
        onClose={vi.fn()}
      />
    );
    expect(ollamaHtml).toContain('data-testid="editor-ai-modal-title"');
    expect(ollamaHtml).toContain('AI Code Assistant — Ollama (codellama)');
    expect(ollamaHtml).not.toContain('OpenAI-Compatible');

    const openAiCompatConfig: AppConfig['ai'] = {
      ...mockConfig.ai,
      provider: 'openai_compatible',
      openai_compat_endpoint: 'http://127.0.0.1:1234/v1',
      openai_compat_model: 'lmstudio-community/qwen2.5-coder',
    };
    const compatHtml = renderToStaticMarkup(
      <EditorAiEditModal
        isOpen={true}
        aiConfig={openAiCompatConfig}
        instruction="add logging"
        onInstructionChange={vi.fn()}
        isGenerating={false}
        error={null}
        selectionSnapshot={snapshot}
        generationMode="insert"
        onGenerationModeChange={vi.fn()}
        proposal={null}
        applyTarget="cursor"
        onApplyTargetChange={vi.fn()}
        onGenerate={vi.fn()}
        onBackToPrompt={vi.fn()}
        onApply={vi.fn()}
        onClose={vi.fn()}
      />
    );
    expect(compatHtml).toContain(
      'AI Code Assistant — OpenAI-Compatible (lmstudio-community/qwen2.5-coder)'
    );
    expect(compatHtml).not.toContain('Ollama');
    expect(compatHtml).toContain('data-testid="editor-ai-generate-btn"');
    expect(compatHtml).not.toContain('data-testid="editor-ai-apply-btn"');
  });

  it('renders 2-step preview with safe default cursor target when unselected and selection-only target when selected', () => {
    const noSelection = captureEditorSelectionSnapshot('line1\nline2', 6, 6);
    const previewNoSelHtml = renderToStaticMarkup(
      <EditorAiEditModal
        isOpen={true}
        aiConfig={mockConfig.ai}
        instruction="append helper"
        onInstructionChange={vi.fn()}
        isGenerating={false}
        error={null}
        selectionSnapshot={noSelection}
        generationMode="insert"
        onGenerationModeChange={vi.fn()}
        proposal={'const helper = () => 1;'}
        applyTarget="cursor"
        onApplyTargetChange={vi.fn()}
        onGenerate={vi.fn()}
        onBackToPrompt={vi.fn()}
        onApply={vi.fn()}
        onClose={vi.fn()}
      />
    );
    expect(previewNoSelHtml).toContain('data-testid="editor-ai-proposal-preview"');
    expect(previewNoSelHtml).toContain('const helper = () =&gt; 1;');
    expect(previewNoSelHtml).toContain('data-testid="editor-ai-target-cursor"');
    expect(previewNoSelHtml).toContain('data-testid="editor-ai-target-append"');
    expect(previewNoSelHtml).toContain('data-testid="editor-ai-target-full-file"');
    expect(previewNoSelHtml).toContain('data-testid="editor-ai-apply-btn"');

    const withSelection = captureEditorSelectionSnapshot('line1\nline2', 6, 11);
    const previewSelHtml = renderToStaticMarkup(
      <EditorAiEditModal
        isOpen={true}
        aiConfig={mockConfig.ai}
        instruction="uppercase"
        onInstructionChange={vi.fn()}
        isGenerating={false}
        error={null}
        selectionSnapshot={withSelection}
        generationMode="selection"
        onGenerationModeChange={vi.fn()}
        proposal={'LINE2'}
        applyTarget="selection"
        onApplyTargetChange={vi.fn()}
        onGenerate={vi.fn()}
        onBackToPrompt={vi.fn()}
        onApply={vi.fn()}
        onClose={vi.fn()}
      />
    );
    expect(previewSelHtml).toContain('data-testid="editor-ai-apply-target-selection"');
    expect(previewSelHtml).toContain('Selected range only (5 chars)');
    expect(previewSelHtml).not.toContain('data-testid="editor-ai-target-full-file"');
  });
});
