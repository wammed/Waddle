import React, { useEffect } from 'react';
import { SlidersHorizontal, X } from 'lucide-react';
import { useI18n } from '../i18n';
import { PipelineBuilderPanel } from './PipelineBuilderPanel';

export interface PipelineBuilderModalProps {
  isOpen: boolean;
  onClose: () => void;
  onExecute: (pipelineCommand: string) => void;
  initialCommand?: string;
}

export const PipelineBuilderModal: React.FC<PipelineBuilderModalProps> = ({
  isOpen,
  onClose,
  onExecute,
  initialCommand,
}) => {
  const { language } = useI18n();
  const isJa = language === 'ja';

  useEffect(() => {
    const handleKeyDown = (e: KeyboardEvent) => {
      if (e.key === 'Escape' && isOpen) {
        onClose();
      }
    };
    window.addEventListener('keydown', handleKeyDown);
    return () => window.removeEventListener('keydown', handleKeyDown);
  }, [isOpen, onClose]);

  if (!isOpen) return null;

  return (
    <div
      className="pipeline-modal-backdrop"
      style={{
        position: 'fixed',
        top: 0,
        left: 0,
        right: 0,
        bottom: 0,
        backgroundColor: 'rgba(0, 0, 0, 0.65)',
        backdropFilter: 'blur(4px)',
        zIndex: 9999,
        display: 'flex',
        alignItems: 'center',
        justifyContent: 'center',
        padding: '24px',
      }}
      onClick={onClose}
    >
      <div
        className="pipeline-modal-shell"
        style={{
          width: '880px',
          maxWidth: '96vw',
          maxHeight: '88vh',
          backgroundColor: '#181825',
          border: '1px solid #313244',
          borderRadius: '12px',
          boxShadow: '0 20px 50px rgba(0, 0, 0, 0.5)',
          display: 'flex',
          flexDirection: 'column',
          overflow: 'hidden',
          color: '#cdd6f4',
        }}
        onClick={(e) => e.stopPropagation()}
      >
        {/* Header */}
        <div
          style={{
            padding: '16px 20px',
            borderBottom: '1px solid #313244',
            display: 'flex',
            alignItems: 'center',
            justifyContent: 'space-between',
            background: 'linear-gradient(90deg, #1e1e2e, #181825)',
            flexShrink: 0,
          }}
        >
          <div style={{ display: 'flex', alignItems: 'center', gap: '10px' }}>
            <SlidersHorizontal size={20} color="#89b4fa" />
            <div>
              <div style={{ fontWeight: 600, fontSize: '15px', color: '#cdd6f4' }}>
                {isJa
                  ? 'ビジュアル パイプライン ビルダー (Visual Pipeline Builder)'
                  : 'Visual Pipeline Builder'}
              </div>
              <div style={{ fontSize: '11px', color: '#a6adc8' }}>
                {isJa
                  ? 'Linuxコマンドをパイプ (|) で視覚的に繋げて複雑な集計・加工処理を構築'
                  : 'Visually chain Linux commands with pipes (|) to build data processing pipelines'}
              </div>
            </div>
          </div>

          <button
            type="button"
            onClick={onClose}
            aria-label="Close"
            style={{
              background: 'transparent',
              border: 'none',
              color: '#6c7086',
              cursor: 'pointer',
              padding: '4px',
              display: 'flex',
              borderRadius: '4px',
            }}
          >
            <X size={18} />
          </button>
        </div>

        <PipelineBuilderPanel
          initialCommand={initialCommand}
          onExecute={(pipelineCommand) => {
            onExecute(pipelineCommand);
            onClose();
          }}
        />
      </div>
    </div>
  );
};
