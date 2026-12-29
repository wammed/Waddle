import React, { useState } from 'react';
import {
  AlertCircle,
  Sparkles,
  X,
  Play,
  CornerDownLeft,
  Loader2,
  ChevronDown,
  ChevronUp,
} from 'lucide-react';
import {
  TerminalContext,
  WatchdogAlert,
  WatchdogDiagnosisResult,
  WatchdogDiagnosisTrigger,
} from '../types';
import { TauriApi } from '../services/tauriApi';
import { useI18n } from '../i18n';
import { DangerousCommandModal, isDangerousCommand } from './DangerousCommandModal';
import { formatWatchdogFailureDetails } from '../services/watchdogService';

export type WatchdogDiagnoseFn = (params: {
  clusterId?: string | null;
  record?: WatchdogAlert['record'];
  trigger: WatchdogDiagnosisTrigger;
  cwd?: string;
  shell?: string;
  userNote?: string;
}) => Promise<WatchdogDiagnosisResult>;

interface AiErrorBannerProps {
  alert: WatchdogAlert;
  context: TerminalContext;
  autoAnalyze?: boolean;
  diagnoseFn?: WatchdogDiagnoseFn;
  onDismiss: () => void;
  onInsertCommand: (command: string) => void;
  onExecuteCommand: (command: string, confirmed?: boolean) => void;
}

export const AiErrorBanner: React.FC<AiErrorBannerProps> = ({
  alert,
  context,
  autoAnalyze = true,
  diagnoseFn = TauriApi.watchdogRunDiagnosis,
  onDismiss,
  onInsertCommand,
  onExecuteCommand,
}) => {
  const { t } = useI18n();
  const [loading, setLoading] = useState(false);
  const [result, setResult] = useState<WatchdogDiagnosisResult | null>(alert.initialResult ?? null);
  const [unexpectedError, setUnexpectedError] = useState<string | null>(null);
  const [expanded, setExpanded] = useState(Boolean(alert.initialResult));
  const [confirmCmd, setConfirmCmd] = useState<string | null>(null);

  React.useEffect(() => {
    setResult(alert.initialResult ?? null);
    setUnexpectedError(null);
    setExpanded(Boolean(alert.initialResult));
  }, [alert]);

  const handleDiagnose = async (trigger: WatchdogDiagnosisTrigger) => {
    setLoading(true);
    setUnexpectedError(null);
    try {
      const res = await diagnoseFn({
        clusterId: alert.clusterId ?? null,
        record: alert.record ?? null,
        trigger,
        cwd: context.cwd,
        shell: context.shell,
      });
      setResult(res);
      setExpanded(true);
    } catch (err) {
      setUnexpectedError(String(err));
      setExpanded(true);
    } finally {
      setLoading(false);
    }
  };

  React.useEffect(() => {
    if (
      autoAnalyze &&
      alert.trigger === 'fatal_pattern' &&
      !result &&
      !unexpectedError &&
      !loading
    ) {
      void handleDiagnose('fatal_pattern');
    }
  }, [autoAnalyze, alert]);

  React.useEffect(() => {
    const handleKeyDown = (e: KeyboardEvent) => {
      if (e.key === 'Escape') {
        e.preventDefault();
        onDismiss();
      }
    };
    window.addEventListener('keydown', handleKeyDown);
    return () => window.removeEventListener('keydown', handleKeyDown);
  }, [onDismiss]);

  const report = result?.status === 'succeeded' ? result.report : null;
  const failure = result?.status === 'failed' ? result.failure : null;
  const primarySuggestedCommand =
    report?.suggested_actions.find((a) => Boolean(a.command_suggestion))?.command_suggestion ??
    null;
  const hasDiagnosisOutput = Boolean(result || unexpectedError);

  const failureDetails = failure
    ? formatWatchdogFailureDetails(
        failure,
        t.errorBanner.checkConnection,
        t.errorBanner.diagnosisUnavailable
      )
    : unexpectedError
      ? {
          summary: t.errorBanner.analysisFailed,
          cause: unexpectedError,
          explanation: t.errorBanner.checkConnection,
        }
      : null;

  return (
    <div className="error-banner" data-testid="watchdog-error-banner">
      <div className="error-banner-content">
        <AlertCircle size={16} color="#f43f5e" />
        <span>{t.errorBanner.detected(alert.command)}</span>
        {loading && (
          <span
            style={{
              fontSize: '11px',
              color: '#fda4af',
              display: 'flex',
              alignItems: 'center',
              gap: '4px',
              marginLeft: '8px',
            }}
          >
            <Loader2 size={12} className="animate-spin" />
            {t.errorBanner.autoAnalyzing}
          </span>
        )}
      </div>

      <div style={{ display: 'flex', alignItems: 'center', gap: '8px' }}>
        {primarySuggestedCommand && !expanded && (
          <button
            className="btn-primary"
            style={{
              background: 'linear-gradient(135deg, #10b981 0%, #059669 100%)',
              color: '#fff',
              padding: '3px 9px',
              fontSize: '11px',
              fontWeight: 700,
              display: 'flex',
              alignItems: 'center',
              gap: '4px',
              border: 'none',
              borderRadius: '6px',
            }}
            onClick={() => {
              if (isDangerousCommand(primarySuggestedCommand)) {
                setConfirmCmd(primarySuggestedCommand);
              } else {
                onExecuteCommand(primarySuggestedCommand);
                onDismiss();
              }
            }}
            title={t.errorBanner.quickFixTooltip}
          >
            <Play size={10} fill="#fff" />
            {t.errorBanner.quickFixLabel}
          </button>
        )}

        {!hasDiagnosisOutput ? (
          <button
            className="btn-primary"
            style={{
              background: 'linear-gradient(135deg, #f43f5e 0%, #e11d48 100%)',
              color: '#fff',
              padding: '4px 10px',
              fontSize: '12px',
            }}
            onClick={() => void handleDiagnose('explicit_user_request')}
            disabled={loading}
          >
            {loading ? (
              <Loader2 size={13} className="animate-spin" />
            ) : (
              <Sparkles size={13} />
            )}
            <span>{t.errorBanner.investigateBtn}</span>
          </button>
        ) : (
          <button
            className="btn-secondary"
            style={{ padding: '4px 8px', fontSize: '11px' }}
            onClick={() => setExpanded(!expanded)}
          >
            {expanded ? <ChevronUp size={14} /> : <ChevronDown size={14} />}
            <span>{expanded ? t.common.close : t.errorBanner.details}</span>
          </button>
        )}

        <button
          onClick={onDismiss}
          style={{
            background: 'transparent',
            border: 'none',
            color: '#94a3b8',
            cursor: 'pointer',
            display: 'flex',
            alignItems: 'center',
          }}
        >
          <X size={15} />
        </button>
      </div>

      {/* Expanded Diagnosis Box */}
      {hasDiagnosisOutput && expanded && (
        <div
          style={{
            position: 'absolute',
            top: '115%',
            left: 0,
            right: 0,
            background: 'rgba(19, 23, 34, 0.98)',
            border: '1px solid rgba(244, 63, 94, 0.4)',
            borderRadius: '10px',
            padding: '14px',
            boxShadow: '0 12px 30px rgba(0, 0, 0, 0.8)',
            display: 'flex',
            flexDirection: 'column',
            gap: '10px',
            fontSize: '13px',
            zIndex: 50,
          }}
        >
          {report ? (
            <>
              <div style={{ fontWeight: 700, color: '#fda4af' }}>
                {t.errorBanner.cause} {report.probable_cause}
              </div>

              {report.evidence_facts.length > 0 && (
                <div style={{ color: '#cbd5e1', fontSize: '12px' }}>
                  <ul style={{ margin: '4px 0 0 18px', padding: 0 }}>
                    {report.evidence_facts.map((fact, idx) => (
                      <li key={idx}>{fact}</li>
                    ))}
                  </ul>
                </div>
              )}

              {report.uncertainties.length > 0 && (
                <div style={{ color: '#fbbf24', fontSize: '12px', lineHeight: 1.5 }}>
                  <strong>{t.errorBanner.uncertainties}</strong> {report.uncertainties.join(' / ')}
                </div>
              )}

              {report.suggested_actions.map((action, idx) => (
                <div
                  key={idx}
                  style={{
                    display: 'flex',
                    flexDirection: 'column',
                    gap: '6px',
                    background: 'rgba(0, 0, 0, 0.45)',
                    border: '1px solid rgba(16, 185, 129, 0.35)',
                    borderRadius: '6px',
                    padding: '8px 12px',
                  }}
                >
                  <div style={{ fontWeight: 600, color: '#e2e8f0', fontSize: '12px' }}>
                    {action.title}
                  </div>
                  <div style={{ color: '#94a3b8', fontSize: '12px' }}>{action.rationale}</div>
                  {action.command_suggestion && (
                    <div
                      style={{
                        display: 'flex',
                        alignItems: 'center',
                        justifyContent: 'space-between',
                        gap: '8px',
                      }}
                    >
                      <code style={{ color: '#34d399', fontFamily: 'var(--font-mono)' }}>
                        {action.command_suggestion}
                      </code>
                      <div style={{ display: 'flex', gap: '6px' }}>
                        <button
                          className="btn-secondary"
                          style={{ padding: '4px 8px', fontSize: '11px' }}
                          onClick={() => {
                            onInsertCommand(action.command_suggestion!);
                            onDismiss();
                          }}
                          title={t.errorBanner.insertFix}
                        >
                          <CornerDownLeft size={12} />
                          <span>{t.errorBanner.insertFix}</span>
                        </button>
                        <button
                          className="btn-primary"
                          style={{
                            padding: '4px 10px',
                            fontSize: '11px',
                            background: '#10b981',
                            color: '#000',
                          }}
                          onClick={() => {
                            const cmd = action.command_suggestion!;
                            if (isDangerousCommand(cmd)) {
                              setConfirmCmd(cmd);
                            } else {
                              onExecuteCommand(cmd);
                              onDismiss();
                            }
                          }}
                          title={t.errorBanner.runFix}
                        >
                          <Play size={12} />
                          <span>{t.errorBanner.runFix}</span>
                        </button>
                      </div>
                    </div>
                  )}
                </div>
              ))}
            </>
          ) : failureDetails ? (
            <>
              <div style={{ fontWeight: 700, color: '#fda4af' }}>{failureDetails.summary}</div>
              <div style={{ color: '#cbd5e1' }}>
                <strong>{t.errorBanner.cause}</strong> {failureDetails.cause}
              </div>
              <div style={{ color: '#94a3b8', fontSize: '12px', lineHeight: 1.5 }}>
                {failureDetails.explanation}
              </div>
            </>
          ) : null}
        </div>
      )}

      {confirmCmd && (
        <DangerousCommandModal
          isOpen={true}
          command={confirmCmd}
          onConfirmExecute={() => {
            onExecuteCommand(confirmCmd, true);
            setConfirmCmd(null);
            onDismiss();
          }}
          onSafeInsert={() => {
            onInsertCommand(confirmCmd);
            setConfirmCmd(null);
            onDismiss();
          }}
          onClose={() => setConfirmCmd(null)}
        />
      )}
    </div>
  );
};
