import { describe, it, expect } from 'vitest';
import {
  applyAiProposalToContent,
  captureEditorSelectionSnapshot,
  getDefaultApplyTarget,
  getDefaultGenerationMode,
  getEditorAiModalTitle,
} from '../editorAiEdit';
import { AppConfig } from '../../types';

const baseAiConfig: AppConfig['ai'] = {
  provider: 'ollama',
  ollama_endpoint: 'http://127.0.0.1:11434',
  ollama_model: 'llama3.2',
  openai_compat_endpoint: 'http://127.0.0.1:1234/v1',
  openai_compat_model: 'qwen2.5-coder-7b-instruct',
  temperature: 0.7,
};

describe('editorAiEdit', () => {
  it('builds dynamic modal title matching saved provider and model', () => {
    expect(getEditorAiModalTitle(baseAiConfig, 'AI Code Assistant')).toBe(
      'AI Code Assistant — Ollama (llama3.2)'
    );

    const lmStudioConfig: AppConfig['ai'] = {
      ...baseAiConfig,
      provider: 'openai_compatible',
    };
    const compatTitle = getEditorAiModalTitle(lmStudioConfig, 'AI Code Assistant');
    expect(compatTitle).toBe(
      'AI Code Assistant — OpenAI-Compatible (qwen2.5-coder-7b-instruct)'
    );
    expect(compatTitle).not.toContain('Ollama');

    const compatNoModel: AppConfig['ai'] = {
      ...lmStudioConfig,
      openai_compat_model: '',
    };
    expect(getEditorAiModalTitle(compatNoModel, 'AI Code Assistant')).toBe(
      'AI Code Assistant — OpenAI-Compatible'
    );
  });

  it('captures selection and chooses safe defaults based on selection presence', () => {
    const content = 'line1\nline2\nline3\n';

    const withSelection = captureEditorSelectionSnapshot(content, 6, 11);
    expect(withSelection).toEqual({
      start: 6,
      end: 11,
      hasSelection: true,
      selectedText: 'line2',
    });
    expect(getDefaultGenerationMode(withSelection)).toBe('selection');
    expect(getDefaultApplyTarget(withSelection, 'selection')).toBe('selection');

    const withoutSelection = captureEditorSelectionSnapshot(content, 6, 6);
    expect(withoutSelection).toEqual({
      start: 6,
      end: 6,
      hasSelection: false,
      selectedText: '',
    });
    expect(getDefaultGenerationMode(withoutSelection)).toBe('insert');
    expect(getDefaultApplyTarget(withoutSelection, 'insert')).toBe('cursor');
    expect(getDefaultApplyTarget(withoutSelection, 'full_file')).toBe('full_file');
  });

  it('applies selection replacement without losing surrounding file content', () => {
    const original = 'const a = 1;\nconst b = 2;\nconst c = 3;\n';
    const start = original.indexOf('const b = 2;');
    const end = start + 'const b = 2;'.length;
    const snapshot = captureEditorSelectionSnapshot(original, start, end);

    const { nextContent, nextCursorPos } = applyAiProposalToContent(
      original,
      'const b = 42;',
      'selection',
      snapshot
    );

    expect(nextContent).toBe('const a = 1;\nconst b = 42;\nconst c = 3;\n');
    expect(nextCursorPos).toBe(start + 'const b = 42;'.length);
  });

  it('inserts at cursor or appends without clearing existing file content', () => {
    const original = 'echo "start"\necho "end"';
    const cursorPos = 'echo "start"\n'.length;
    const snapshot = captureEditorSelectionSnapshot(original, cursorPos, cursorPos);

    const cursorApplied = applyAiProposalToContent(
      original,
      'echo "middle"\n',
      'cursor',
      snapshot
    );
    expect(cursorApplied.nextContent).toBe('echo "start"\necho "middle"\necho "end"');
    expect(cursorApplied.nextCursorPos).toBe(cursorPos + 'echo "middle"\n'.length);

    const appendApplied = applyAiProposalToContent(
      original,
      'echo "tail"',
      'append',
      snapshot
    );
    expect(appendApplied.nextContent).toBe('echo "start"\necho "end"\necho "tail"');
  });

  it('replaces entire content only when target is explicitly full_file', () => {
    const original = 'old content';
    const snapshot = captureEditorSelectionSnapshot(original, 0, 0);

    const fullApplied = applyAiProposalToContent(
      original,
      'new full content',
      'full_file',
      snapshot
    );
    expect(fullApplied.nextContent).toBe('new full content');
  });
});
