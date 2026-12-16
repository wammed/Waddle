import { AppConfig } from '../types';
import { getAiProviderStatusLabel } from './aiSettingsState';

export type AiEditGenerationMode = 'selection' | 'insert' | 'full_file';
export type AiEditApplyTarget = 'selection' | 'cursor' | 'append' | 'full_file';

export interface EditorSelectionSnapshot {
  start: number;
  end: number;
  hasSelection: boolean;
  selectedText: string;
}

export interface ApplyAiProposalResult {
  nextContent: string;
  nextCursorPos: number;
}

/** Builds the editor AI dialog title tracked against the saved AI provider and model. */
export function getEditorAiModalTitle(
  ai: AppConfig['ai'],
  baseTitle: string = 'AI Code Assistant'
): string {
  const cleanBase = baseTitle.trim() || 'AI Code Assistant';
  return `${cleanBase} — ${getAiProviderStatusLabel(ai)}`;
}

/** Captures a clamped, normalized cursor/selection snapshot at modal open time. */
export function captureEditorSelectionSnapshot(
  content: string,
  selectionStart?: number | null,
  selectionEnd?: number | null
): EditorSelectionSnapshot {
  const len = content.length;
  const rawStart = typeof selectionStart === 'number' && Number.isFinite(selectionStart)
    ? selectionStart
    : len;
  const rawEnd = typeof selectionEnd === 'number' && Number.isFinite(selectionEnd)
    ? selectionEnd
    : rawStart;
  const clampedA = Math.min(Math.max(0, Math.trunc(rawStart)), len);
  const clampedB = Math.min(Math.max(0, Math.trunc(rawEnd)), len);
  const start = Math.min(clampedA, clampedB);
  const end = Math.max(clampedA, clampedB);
  return {
    start,
    end,
    hasSelection: end > start,
    selectedText: content.slice(start, end),
  };
}

/** Selects the default generation mode: selection edit when selected, otherwise snippet insert (safe side). */
export function getDefaultGenerationMode(
  snapshot: EditorSelectionSnapshot
): AiEditGenerationMode {
  return snapshot.hasSelection ? 'selection' : 'insert';
}

/** Selects the default Apply target: selection replace when selected, otherwise cursor insert (safe side). */
export function getDefaultApplyTarget(
  snapshot: EditorSelectionSnapshot,
  generationMode: AiEditGenerationMode
): AiEditApplyTarget {
  if (snapshot.hasSelection) {
    return 'selection';
  }
  return generationMode === 'full_file' ? 'full_file' : 'cursor';
}

/**
 * Applies an AI-generated code proposal to the editor buffer according to the explicit target.
 * Guarantees that non-targeted content is preserved when applying selection, cursor, or append edits.
 */
export function applyAiProposalToContent(
  originalContent: string,
  proposal: string,
  target: AiEditApplyTarget,
  snapshot: EditorSelectionSnapshot
): ApplyAiProposalResult {
  const len = originalContent.length;

  if (target === 'selection') {
    const start = Math.min(Math.max(0, snapshot.start), len);
    const end = Math.min(Math.max(start, snapshot.end), len);
    const nextContent =
      originalContent.slice(0, start) + proposal + originalContent.slice(end);
    return {
      nextContent,
      nextCursorPos: start + proposal.length,
    };
  }

  if (target === 'cursor') {
    const cursor = Math.min(Math.max(0, snapshot.start), len);
    const nextContent =
      originalContent.slice(0, cursor) + proposal + originalContent.slice(cursor);
    return {
      nextContent,
      nextCursorPos: cursor + proposal.length,
    };
  }

  if (target === 'append') {
    let nextContent: string;
    if (len === 0 || originalContent.endsWith('\n') || proposal.startsWith('\n')) {
      nextContent = originalContent + proposal;
    } else {
      nextContent = `${originalContent}\n${proposal}`;
    }
    return {
      nextContent,
      nextCursorPos: nextContent.length,
    };
  }

  return {
    nextContent: proposal,
    nextCursorPos: proposal.length,
  };
}
