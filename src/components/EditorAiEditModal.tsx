import React from 'react';
import { Loader2, Sparkles, X } from 'lucide-react';
import { AppConfig } from '../types';
import { useI18n } from '../i18n';
import {
  AiEditApplyTarget,
  AiEditGenerationMode,
  EditorSelectionSnapshot,
  getEditorAiModalTitle,
} from '../services/editorAiEdit';

export interface EditorAiEditModalProps {
  isOpen: boolean;
  aiConfig: AppConfig['ai'];
  instruction: string;
  onInstructionChange: (value: string) => void;
  isGenerating: boolean;
  error: string | null;
  selectionSnapshot: EditorSelectionSnapshot;
  generationMode: AiEditGenerationMode;
  onGenerationModeChange: (mode: AiEditGenerationMode) => void;
  proposal: string | null;
  applyTarget: AiEditApplyTarget;
  onApplyTargetChange: (target: AiEditApplyTarget) => void;
  isReadOnly?: boolean;
  onGenerate: () => void;
  onBackToPrompt: () => void;
  onApply: () => void;
  onClose: () => void;
}

export const EditorAiEditModal: React.FC<EditorAiEditModalProps> = ({
  isOpen,
  aiConfig,
  instruction,
  onInstructionChange,
  isGenerating,
  error,
  selectionSnapshot,
  generationMode,
  onGenerationModeChange,
  proposal,
  applyTarget,
  onApplyTargetChange,
  isReadOnly = false,
  onGenerate,
  onBackToPrompt,
  onApply,
  onClose,
}) => {
  const { t } = useI18n();
  if (!isOpen) return null;

  const ed = t.editor;
  const modalTitle = getEditorAiModalTitle(aiConfig, ed.aiModalTitle ?? 'AI Code Assistant');
  const selectionBadgeText = ed.aiTargetSelectionBadge
    ? ed.aiTargetSelectionBadge(selectionSnapshot.selectedText.length)
    : `Selected range only (${selectionSnapshot.selectedText.length} chars)`;
  const isPreviewStep = proposal !== null;

  return (
    <div
      style={{
        position: 'absolute',
        inset: 0,
        background: 'rgba(0, 0, 0, 0.7)',
        backdropFilter: 'blur(6px)',
        display: 'flex',
        alignItems: 'center',
        justifyContent: 'center',
        padding: '20px',
        zIndex: 60,
      }}
    >
      <div
        data-testid="editor-ai-modal"
        style={{
          width: '100%',
          maxWidth: '640px',
          maxHeight: '90%',
          overflowY: 'auto',
          background: 'var(--bg-card)',
          border: '1px solid var(--border-active)',
          borderRadius: '10px',
          padding: '16px',
          display: 'flex',
          flexDirection: 'column',
          gap: '12px',
          boxShadow: 'var(--shadow-lg)',
        }}
      >
        <div
          style={{
            display: 'flex',
            alignItems: 'center',
            justifyContent: 'space-between',
          }}
        >
          <div
            style={{
              display: 'flex',
              alignItems: 'center',
              gap: '6px',
              color: 'var(--accent)',
              fontWeight: 600,
              fontSize: '13px',
            }}
          >
            <Sparkles size={15} />
            <span data-testid="editor-ai-modal-title">{modalTitle}</span>
          </div>
          <button
            className="action-btn"
            style={{ padding: '2px 6px', border: 'none' }}
            onClick={onClose}
            aria-label={t.common.cancel}
          >
            <X size={14} />
          </button>
        </div>

        {!isPreviewStep ? (
          <>
            {selectionSnapshot.hasSelection ? (
              <div
                data-testid="editor-ai-selection-badge"
                style={{
                  fontSize: '12px',
                  color: 'var(--accent)',
                  background: 'rgba(56, 189, 248, 0.1)',
                  border: '1px solid rgba(56, 189, 248, 0.3)',
                  borderRadius: '6px',
                  padding: '6px 10px',
                }}
              >
                {selectionBadgeText}
              </div>
            ) : (
              <div
                style={{
                  display: 'flex',
                  flexWrap: 'wrap',
                  alignItems: 'center',
                  gap: '12px',
                  fontSize: '12px',
                  color: 'var(--fg-muted)',
                }}
              >
                <span>{ed.aiGenerationModeLabel ?? 'Generation Mode'}:</span>
                <label style={{ display: 'flex', alignItems: 'center', gap: '4px', cursor: 'pointer' }}>
                  <input
                    type="radio"
                    name="editor-ai-generation-mode"
                    value="insert"
                    checked={generationMode === 'insert'}
                    onChange={() => onGenerationModeChange('insert')}
                  />
                  <span>{ed.aiModeInsert ?? 'Snippet (Insert / Append)'}</span>
                </label>
                <label style={{ display: 'flex', alignItems: 'center', gap: '4px', cursor: 'pointer' }}>
                  <input
                    type="radio"
                    name="editor-ai-generation-mode"
                    value="full_file"
                    checked={generationMode === 'full_file'}
                    onChange={() => onGenerationModeChange('full_file')}
                  />
                  <span>{ed.aiModeFullFile ?? 'Full File Rewrite'}</span>
                </label>
              </div>
            )}

            <textarea
              style={{
                width: '100%',
                minHeight: '80px',
                background: 'rgba(0, 0, 0, 0.4)',
                border: '1px solid var(--border)',
                borderRadius: '6px',
                padding: '8px 10px',
                color: 'var(--fg-main)',
                fontSize: '13px',
                fontFamily: 'var(--font-sans)',
                outline: 'none',
                resize: 'vertical',
              }}
              placeholder={ed.aiPromptPlaceholder}
              value={instruction}
              onChange={(e) => onInstructionChange(e.target.value)}
              onKeyDown={(e) => {
                const isEnter =
                  e.key === 'Enter' ||
                  e.key === '\n' ||
                  e.code === 'Enter' ||
                  e.code === 'NumpadEnter';
                if (isEnter && (e.ctrlKey || e.metaKey)) {
                  e.preventDefault();
                  e.stopPropagation();
                  onGenerate();
                } else if (e.key === 'Escape') {
                  e.preventDefault();
                  e.stopPropagation();
                  onClose();
                }
              }}
            />

            {error && <div style={{ color: '#fda4af', fontSize: '12px' }}>{error}</div>}

            <div style={{ display: 'flex', justifyContent: 'flex-end', gap: '8px' }}>
              <button className="btn-secondary" onClick={onClose}>
                {t.common.cancel}
              </button>
              <button
                data-testid="editor-ai-generate-btn"
                className="btn-primary"
                onClick={onGenerate}
                disabled={isGenerating || !instruction.trim() || isReadOnly}
              >
                {isGenerating ? (
                  <Loader2 size={13} className="animate-spin" />
                ) : (
                  <Sparkles size={13} />
                )}
                <span>{ed.aiGenerateProposal ?? 'Generate Proposal'}</span>
              </button>
            </div>
          </>
        ) : (
          <>
            <div style={{ fontSize: '12px', color: 'var(--fg-muted)', fontWeight: 500 }}>
              {ed.aiProposalPreviewLabel ?? 'Proposed Code Preview'}
            </div>
            <pre
              data-testid="editor-ai-proposal-preview"
              style={{
                margin: 0,
                maxHeight: '240px',
                overflow: 'auto',
                background: 'rgba(0, 0, 0, 0.45)',
                border: '1px solid var(--border)',
                borderRadius: '6px',
                padding: '10px 10px 16px',
                color: 'var(--fg-main)',
                fontSize: '12px',
                fontFamily: 'var(--font-mono)',
                whiteSpace: 'pre-wrap',
                wordBreak: 'break-word',
              }}
            >
              {proposal}
            </pre>

            {selectionSnapshot.hasSelection ? (
              <div
                data-testid="editor-ai-apply-target-selection"
                style={{
                  fontSize: '12px',
                  color: 'var(--accent)',
                  background: 'rgba(56, 189, 248, 0.1)',
                  border: '1px solid rgba(56, 189, 248, 0.3)',
                  borderRadius: '6px',
                  padding: '6px 10px',
                }}
              >
                {(ed.aiTargetLabel ?? 'Apply Target')}: {selectionBadgeText}
              </div>
            ) : (
              <div
                style={{
                  display: 'flex',
                  flexDirection: 'column',
                  gap: '6px',
                  fontSize: '12px',
                  color: 'var(--fg-main)',
                }}
              >
                <div style={{ color: 'var(--fg-muted)', fontWeight: 500 }}>
                  {ed.aiTargetLabel ?? 'Apply Target'}:
                </div>
                <div style={{ display: 'flex', flexWrap: 'wrap', gap: '12px' }}>
                  <label style={{ display: 'flex', alignItems: 'center', gap: '4px', cursor: 'pointer' }}>
                    <input
                      data-testid="editor-ai-target-cursor"
                      type="radio"
                      name="editor-ai-apply-target"
                      value="cursor"
                      checked={applyTarget === 'cursor'}
                      onChange={() => onApplyTargetChange('cursor')}
                    />
                    <span>{ed.aiTargetCursor ?? 'Insert at cursor'}</span>
                  </label>
                  <label style={{ display: 'flex', alignItems: 'center', gap: '4px', cursor: 'pointer' }}>
                    <input
                      data-testid="editor-ai-target-append"
                      type="radio"
                      name="editor-ai-apply-target"
                      value="append"
                      checked={applyTarget === 'append'}
                      onChange={() => onApplyTargetChange('append')}
                    />
                    <span>{ed.aiTargetAppend ?? 'Append to end of file'}</span>
                  </label>
                  <label style={{ display: 'flex', alignItems: 'center', gap: '4px', cursor: 'pointer' }}>
                    <input
                      data-testid="editor-ai-target-full-file"
                      type="radio"
                      name="editor-ai-apply-target"
                      value="full_file"
                      checked={applyTarget === 'full_file'}
                      onChange={() => onApplyTargetChange('full_file')}
                    />
                    <span>{ed.aiTargetFullFile ?? 'Replace entire file'}</span>
                  </label>
                </div>
                {applyTarget === 'full_file' && (
                  <div
                    data-testid="editor-ai-full-file-warning"
                    style={{
                      fontSize: '11px',
                      color: '#fbbf24',
                      background: 'rgba(251, 191, 36, 0.1)',
                      border: '1px solid rgba(251, 191, 36, 0.35)',
                      borderRadius: '6px',
                      padding: '6px 10px',
                    }}
                  >
                    {ed.aiReplaceFullFileWarning ??
                      'Caution: Replaces the entire editor buffer with the proposal above.'}
                  </div>
                )}
              </div>
            )}

            {error && <div style={{ color: '#fda4af', fontSize: '12px' }}>{error}</div>}

            <div style={{ display: 'flex', justifyContent: 'flex-end', gap: '8px' }}>
              <button className="btn-secondary" onClick={onBackToPrompt}>
                {ed.aiBackToPrompt ?? 'Back'}
              </button>
              <button className="btn-secondary" onClick={onClose}>
                {t.common.cancel}
              </button>
              <button
                data-testid="editor-ai-apply-btn"
                className="btn-primary"
                onClick={onApply}
                disabled={isReadOnly}
              >
                <Sparkles size={13} />
                <span>{ed.applyAiEdit}</span>
              </button>
            </div>
          </>
        )}
      </div>
    </div>
  );
};
