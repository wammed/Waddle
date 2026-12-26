import React from 'react';
import {
  Sparkles,
  AlertTriangle,
  Copy,
  Check,
  CornerDownLeft,
  Play,
} from 'lucide-react';
import type { CommandSuggestion, ProjectRulesInfo } from '../types';
import { useI18n } from '../i18n';
import { isDangerousCommand } from './DangerousCommandModal';

export type ChatMode = 'chat' | 'command';

export function isSuggestionDangerous(
  suggestion: CommandSuggestion,
  command: string = suggestion.command
): boolean {
  return Boolean(suggestion.is_dangerous || isDangerousCommand(command));
}

export function dispatchCommandRun(
  command: string,
  suggestionDangerous: boolean,
  onRequireConfirm: (command: string) => void,
  onExecute: (command: string) => void
): void {
  if (suggestionDangerous || isDangerousCommand(command)) {
    onRequireConfirm(command);
  } else {
    onExecute(command);
  }
}

export function selectSuggestionAlternative(
  suggestion: CommandSuggestion,
  alternative: string
): CommandSuggestion {
  return { ...suggestion, command: alternative };
}

export function formatProjectRulesBadge(
  rules: ProjectRulesInfo,
  language?: string
): { label: string; localeTag: string; tooltip: string } {
  const isGlobal = rules.relative_path.startsWith('~');
  const localeTag =
    rules.filename?.includes('_ja') ||
    (language === 'ja' && rules.filename !== 'rules.md')
      ? 'JA'
      : language === 'en-GB'
      ? 'UK'
      : 'US';
  const label = isGlobal ? 'Global Rules' : 'Private Rules';
  const tooltip = `${label} ${localeTag} (${rules.relative_path})`;
  return { label, localeTag, tooltip };
}

export interface CommandSuggestionCardProps {
  suggestion: CommandSuggestion;
  copiedCommand: string | null;
  onCopy: (command: string) => void;
  onInsert: (command: string) => void;
  onRun: (command: string, suggestionDangerous: boolean) => void;
  onSelectAlternative: (alternative: string) => void;
}

export const CommandSuggestionCard: React.FC<CommandSuggestionCardProps> = ({
  suggestion,
  copiedCommand,
  onCopy,
  onInsert,
  onRun,
  onSelectAlternative,
}) => {
  const { t } = useI18n();
  const dangerous = isSuggestionDangerous(suggestion, suggestion.command);
  const isCopied = copiedCommand === suggestion.command;

  return (
    <div
      className={`copilot-cmd-card ${dangerous ? 'dangerous' : ''}`}
      data-testid="command-suggestion-card"
      data-dangerous={dangerous ? 'true' : 'false'}
    >
      <div className="copilot-cmd-card-header">
        <span className="copilot-cmd-card-title">
          <Sparkles size={12} />
          <span>{t.copilot.commandMode.resultTitle}</span>
        </span>
        {dangerous && (
          <span className="danger-tag" title={t.aiCommand.dangerousTooltip}>
            <AlertTriangle size={11} style={{ display: 'inline', marginRight: 4, verticalAlign: '-1px' }} />
            {t.aiCommand.dangerous}
          </span>
        )}
      </div>

      <div className={`command-preview copilot-cmd-preview ${dangerous ? 'dangerous' : ''}`}>
        <code>{suggestion.command}</code>
      </div>

      {suggestion.explanation && (
        <div className="explanation-text copilot-cmd-explanation">
          {suggestion.explanation}
        </div>
      )}

      {suggestion.alternatives && suggestion.alternatives.length > 0 && (
        <div className="copilot-cmd-alternatives">
          <span className="copilot-cmd-alternatives-label">{t.aiCommand.alternatives}</span>
          {suggestion.alternatives.map((alt, idx) => {
            const isSelected = alt === suggestion.command;
            return (
              <button
                key={`${alt}-${idx}`}
                type="button"
                aria-pressed={isSelected}
                className={`copilot-cmd-alt-btn ${isSelected ? 'active' : ''}`}
                onClick={() => onSelectAlternative(alt)}
              >
                $ {alt}
              </button>
            );
          })}
        </div>
      )}

      <div className="copilot-cmd-card-actions">
        <button
          type="button"
          className="action-btn"
          style={{ padding: '3px 8px', fontSize: '11px' }}
          onClick={() => onCopy(suggestion.command)}
          title={t.common.copy}
        >
          {isCopied ? <Check size={12} color="#10b981" /> : <Copy size={12} />}
          <span>{isCopied ? t.common.copied : t.common.copy}</span>
        </button>
        <button
          type="button"
          className="btn-secondary"
          style={{ padding: '3px 8px', fontSize: '11px', display: 'inline-flex', alignItems: 'center', gap: '4px' }}
          onClick={() => onInsert(suggestion.command)}
          title={t.aiCommand.insertTooltip}
        >
          <CornerDownLeft size={12} />
          <span>{t.aiCommand.insertBtn}</span>
        </button>
        <button
          type="button"
          className="btn-primary"
          style={{ padding: '3px 8px', fontSize: '11px', display: 'inline-flex', alignItems: 'center', gap: '4px' }}
          onClick={() => onRun(suggestion.command, suggestion.is_dangerous)}
          title={t.aiCommand.runBtn}
        >
          <Play size={12} />
          <span>{t.aiCommand.runBtn}</span>
        </button>
      </div>
    </div>
  );
};
