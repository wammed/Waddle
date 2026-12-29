import React, { useState, useEffect } from 'react';
import {
  Folder,
  GitBranch,
  Check,
  Copy,
  Sparkles,
  Layers,
  ShieldAlert,
  ShieldCheck,
  BookOpen,
  Terminal,
  RefreshCw,
} from 'lucide-react';
import { AppConfig, GitStatus, SystemInfo, ProjectRulesInfo, ShellIntegrationStatus } from '../types';
import { useI18n, translations } from '../i18n';
import type { Translations } from '../i18n/translations';
import { TauriApi } from '../services/tauriApi';
import { getAiProviderStatusLabel } from '../services/aiSettingsState';
import {
  AiConnectionBadgeState,
  AiConnectionStatusSnapshot,
  createInitialAiConnectionSnapshot,
  getAiConnectionTarget,
  resolveDisplayedAiConnectionStatus,
} from '../services/aiConnectionStatus';
export { getAiProviderStatusLabel };

interface StatusBarProps {
  cwd: string;
  gitStatus: GitStatus;
  config: AppConfig;
  systemInfo: SystemInfo | null;
  shellIntegration?: ShellIntegrationStatus;
  onOpenAiCommand: () => void;
  onOpenSettings: () => void;
  onToggleGitPopover?: () => void;
  isGitPopoverOpen?: boolean;
  isAiActive?: boolean;
  aiConnectionStatus?: AiConnectionStatusSnapshot;
  onCheckAiConnection?: () => void;
}

export interface ShellIntegrationBadgeInfo {
  label: string;
  color: string;
  tooltip: string;
}

export function getShellIntegrationBadgeInfo(
  config: AppConfig,
  shellIntegration?: ShellIntegrationStatus,
  t: Translations = translations['en-US']
): ShellIntegrationBadgeInfo {
  const configuredMode = config.terminal?.shell_integration ?? 'auto';
  if (configuredMode === 'off') {
    return {
      label: 'Shell: Off',
      color: '#94a3b8',
      tooltip: t.statusBar.shellIntegrationOffTooltip,
    };
  }

  if (!shellIntegration) {
    return {
      label: 'Shell: Auto',
      color: '#94a3b8',
      tooltip: t.statusBar.shellIntegrationAutoTooltip,
    };
  }

  const shellLabel = shellIntegration.shell_kind.toUpperCase();
  const reasonSuffix = shellIntegration.reason ? ` - ${shellIntegration.reason}` : '';

  switch (shellIntegration.state) {
    case 'active':
      return {
        label: 'Shell: Active',
        color: '#a6e3a1',
        tooltip: `Shell Integration: Active (${shellLabel})${reasonSuffix}`,
      };
    case 'disabled':
      return {
        label: 'Shell: Off',
        color: '#94a3b8',
        tooltip: `Shell Integration: Disabled (${shellLabel})${reasonSuffix}`,
      };
    case 'unsupported':
      return {
        label: 'Shell: Unsupported',
        color: '#f9e2af',
        tooltip: `Shell Integration: Unsupported (${shellLabel})${reasonSuffix}`,
      };
    case 'fallback':
      return {
        label: 'Shell: Fallback',
        color: '#f9e2af',
        tooltip: `Shell Integration: Fallback (${shellLabel})${reasonSuffix}`,
      };
  }
}

export interface AiConnectionBadgeInfo {
  state: AiConnectionBadgeState;
  label: string;
  isChecking: boolean;
  endpoint: string;
  tooltip: string;
}

export function getAiConnectionBadgeInfo(
  snapshot: AiConnectionStatusSnapshot,
  ai: AppConfig['ai'],
  statusBarTranslations: Translations['statusBar']
): AiConnectionBadgeInfo {
  const resolved = resolveDisplayedAiConnectionStatus(snapshot, ai);
  const stateLabel =
    resolved.state === 'online'
      ? statusBarTranslations.aiStatusOnline
      : resolved.state === 'offline'
        ? statusBarTranslations.aiStatusOffline
        : statusBarTranslations.aiStatusUnknown;
  const displayLabel = resolved.isChecking
    ? statusBarTranslations.aiStatusChecking
    : stateLabel;
  const lastCheckedTime =
    resolved.lastCheckedAt !== null
      ? new Date(resolved.lastCheckedAt).toLocaleTimeString([], {
          hour: '2-digit',
          minute: '2-digit',
          second: '2-digit',
        })
      : statusBarTranslations.aiConnectionNotChecked;

  const tooltipLines = [
    statusBarTranslations.aiConnectionTooltipHeader(displayLabel),
    statusBarTranslations.aiConnectionEndpoint(resolved.target.endpoint),
    statusBarTranslations.aiConnectionLastChecked(lastCheckedTime),
  ];

  if (resolved.state === 'online' && resolved.latencyMs !== null) {
    tooltipLines.push(statusBarTranslations.aiConnectionLatency(resolved.latencyMs));
  }
  if (resolved.state === 'offline' && resolved.lastError) {
    tooltipLines.push(statusBarTranslations.aiConnectionError(resolved.lastError));
  }
  tooltipLines.push(statusBarTranslations.aiConnectionClickHint);

  return {
    state: resolved.state,
    label: displayLabel,
    isChecking: resolved.isChecking,
    endpoint: resolved.target.endpoint,
    tooltip: tooltipLines.join('\n'),
  };
}

export interface StatusBarAiIndicatorProps {
  config: AppConfig;
  aiConnectionStatus?: AiConnectionStatusSnapshot;
  isAiActive?: boolean;
  onOpenSettings: () => void;
  onCheckAiConnection?: () => void;
  statusBarTranslations: Translations['statusBar'];
}

export const StatusBarAiIndicator: React.FC<StatusBarAiIndicatorProps> = ({
  config,
  aiConnectionStatus,
  isAiActive = false,
  onOpenSettings,
  onCheckAiConnection,
  statusBarTranslations,
}) => {
  const effectiveSnapshot =
    aiConnectionStatus ??
    createInitialAiConnectionSnapshot(getAiConnectionTarget(config.ai));
  const badge = getAiConnectionBadgeInfo(
    effectiveSnapshot,
    config.ai,
    statusBarTranslations
  );

  return (
    <div className="ai-status-group" data-testid="statusbar-ai-group">
      <button
        type="button"
        className={`status-item ai-status-indicator ai-state-${badge.state} ${isAiActive ? 'active' : ''}`}
        data-testid="statusbar-ai-provider"
        data-state={badge.state}
        onClick={onOpenSettings}
        title={statusBarTranslations.aiSettingsTooltip}
      >
        <span className={`pulse-dot ai-dot-${badge.state} ${isAiActive ? 'active' : ''}`} />
        <span className="ai-provider-label">{getAiProviderStatusLabel(config.ai)}</span>
      </button>

      <button
        type="button"
        className={`ai-connection-badge ai-badge-${badge.state}${badge.isChecking ? ' checking' : ''}`}
        data-testid="statusbar-ai-connection-badge"
        data-state={badge.state}
        data-checking={badge.isChecking ? 'true' : 'false'}
        aria-busy={badge.isChecking}
        disabled={badge.isChecking}
        onClick={(e) => {
          e.stopPropagation();
          onCheckAiConnection?.();
        }}
        title={badge.tooltip}
      >
        {badge.isChecking ? (
          <RefreshCw size={10} className="animate-spin" aria-hidden="true" />
        ) : (
          <span className={`ai-badge-dot ai-dot-${badge.state}`} aria-hidden="true" />
        )}
        <span>{badge.label}</span>
      </button>
    </div>
  );
};

export const StatusBar: React.FC<StatusBarProps> = ({
  cwd,
  gitStatus,
  config,
  systemInfo,
  shellIntegration,
  onOpenAiCommand,
  onOpenSettings,
  onToggleGitPopover,
  isGitPopoverOpen,
  isAiActive = false,
  aiConnectionStatus,
  onCheckAiConnection,
}) => {
  const { t, language } = useI18n();
  const [copied, setCopied] = useState(false);
  const [activeRules, setActiveRules] = useState<ProjectRulesInfo | null>(null);

  useEffect(() => {
    if (!cwd) return;
    let isCancelled = false;
    TauriApi.getProjectRules(cwd, language).then((rules) => {
      if (!isCancelled) {
        setActiveRules(rules);
      }
    });
    return () => {
      isCancelled = true;
    };
  }, [cwd, language]);

  const handleCopyCwd = () => {
    if (cwd) {
      navigator.clipboard.writeText(cwd);
      setCopied(true);
      setTimeout(() => setCopied(false), 2000);
    }
  };

  const isGitEnabled = config.git?.enabled !== false;

  return (
    <footer className="statusbar-container">
      <div className="statusbar-left">
        <div
          className="status-item"
          onClick={handleCopyCwd}
          title={t.statusBar.copyPathTooltip}
        >
          <Folder size={13} />
          <span>{cwd || '~'}</span>
          {copied ? (
            <Check size={11} color="#10b981" />
          ) : (
            <Copy size={11} style={{ opacity: 0.5 }} />
          )}
        </div>

        {isGitEnabled && gitStatus.is_repo && (
          <div
            className={`status-item git-badge ${isGitPopoverOpen ? 'active' : ''}`}
            onClick={onToggleGitPopover}
            title={t.statusBar.gitRepoTooltip}
            style={{ cursor: 'pointer' }}
          >
            <GitBranch size={13} />
            <span>{gitStatus.branch || 'HEAD'}</span>

            {/* Non-GitHub Remote Restriction Badge */}
            {config.git?.restrict_to_github !== false && gitStatus.blocked_remote && (
              <span
                className="git-blocked-badge"
                title={`${t.settings.githubRestrictionDesc} (${gitStatus.blocked_remote})`}
              >
                <ShieldAlert size={11} />
                <span>{t.statusBar.blocked}</span>
              </span>
            )}

            {/* Ahead / Behind Remote */}
            {((gitStatus.ahead ?? 0) > 0 || (gitStatus.behind ?? 0) > 0) && (
              <span
                className="git-sync-badge"
                title={t.gitPopover.aheadBehind(
                  gitStatus.ahead ?? 0,
                  gitStatus.behind ?? 0
                )}
              >
                {(gitStatus.ahead ?? 0) > 0 && `↑${gitStatus.ahead}`}
                {(gitStatus.behind ?? 0) > 0 && `↓${gitStatus.behind}`}
              </span>
            )}

            {/* Merge Conflicts */}
            {(gitStatus.conflicted_count ?? 0) > 0 && (
              <span
                className="git-conflicted-badge"
                title={t.statusBar.gitConflicted(gitStatus.conflicted_count ?? 0)}
              >
                !{gitStatus.conflicted_count}
              </span>
            )}

            {/* Staged files */}
            {(gitStatus.staged_count ?? 0) > 0 && (
              <span
                className="git-staged-badge"
                title={`${gitStatus.staged_count} staged`}
              >
                +{gitStatus.staged_count}
              </span>
            )}

            {/* Modified files */}
            {gitStatus.modified_count > 0 && (
              <span
                className="git-modified"
                title={`${gitStatus.modified_count} ${t.statusBar.gitModified}`}
              >
                *{gitStatus.modified_count}
              </span>
            )}

            {/* Untracked files */}
            {gitStatus.untracked_count > 0 && (
              <span
                className="git-untracked"
                title={`${gitStatus.untracked_count} ${t.statusBar.gitUntracked}`}
              >
                ?{gitStatus.untracked_count}
              </span>
            )}
          </div>
        )}
      </div>

      <div className="statusbar-right">
        {/* Shell Integration Status Indicator (D-A1) */}
        {(() => {
          const badge = getShellIntegrationBadgeInfo(config, shellIntegration, t);
          return (
            <div
              className="status-item"
              data-testid="statusbar-shell-integration"
              onClick={onOpenSettings}
              title={badge.tooltip}
              style={{ color: badge.color, gap: '4px', cursor: 'pointer' }}
            >
              <Terminal size={12} />
              <span style={{ fontSize: '11px' }}>{badge.label}</span>
            </div>
          );
        })()}

        {/* Secret Masking Indicator */}
        {config.terminal?.mask_secrets !== false && (
          <div
            className="status-item"
            title={t.statusBar.secretMaskingActiveTooltip}
            style={{ color: '#a6e3a1', gap: '4px' }}
          >
            <ShieldCheck size={12} />
            <span style={{ fontSize: '11px' }}>Masking</span>
          </div>
        )}

        {/* Project & Global AI Rules Active Indicator */}
        {activeRules && config.ai?.enable_project_rules !== false && (() => {
          const isGlobal = activeRules.relative_path.startsWith('~');
          const localeTag =
            activeRules.filename?.includes('_ja') || (language === 'ja' && activeRules.filename !== 'rules.md')
              ? 'JA'
              : language === 'en-GB'
              ? 'UK'
              : 'US';
          const label = isGlobal ? 'Global Rules' : 'Private Rules';
          const tooltip = `${label} ${localeTag} (${activeRules.relative_path})`;

          return (
            <div
              className="status-item"
              title={tooltip}
              style={{ color: '#89b4fa', gap: '4px' }}
            >
              <BookOpen size={12} />
              <span style={{ fontSize: '11px' }}>{label}</span>
            </div>
          );
        })()}

        <div
          className="status-item"
          onClick={onOpenAiCommand}
          title={t.statusBar.aiPromptTooltip}
          style={{ gap: '4px' }}
        >
          <Sparkles size={12} color="#38bdf8" />
          <span style={{ fontSize: '11px' }}>AI Command</span>
        </div>

        {systemInfo && (
          <div className="status-item" title={`${systemInfo.os} - ${systemInfo.kernel}`}>
            <Layers size={13} />
            <span>{systemInfo.default_shell}</span>
          </div>
        )}

        <StatusBarAiIndicator
          config={config}
          aiConnectionStatus={aiConnectionStatus}
          isAiActive={isAiActive}
          onOpenSettings={onOpenSettings}
          onCheckAiConnection={onCheckAiConnection}
          statusBarTranslations={t.statusBar}
        />
      </div>
    </footer>
  );
};
