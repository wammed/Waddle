import type {
  ExecutionRecord,
  TerminalConfig,
  TerminalEvent,
  WatchdogAlert,
  WatchdogDiagnosisFailure,
  WatchdogDiagnosisResult,
  WatchdogDiagnosisTrigger,
  WatchdogIngestResponse,
} from '../types';

/** Master ON/OFF switch for Phase 5 Watchdog (default: enabled). */
export function isWatchdogEnabled(terminalConfig?: Partial<TerminalConfig> | null): boolean {
  return terminalConfig?.watchdog_enabled !== false;
}

/**
 * Auto-analyze sub-setting: only active when Watchdog master toggle is ON
 * AND `watchdog_auto_analyze` is not explicitly disabled.
 */
export function isWatchdogAutoAnalyzeEnabled(
  terminalConfig?: Partial<TerminalConfig> | null
): boolean {
  return isWatchdogEnabled(terminalConfig) && terminalConfig?.watchdog_auto_analyze !== false;
}

/**
 * Guards against sending unfinalized fallback-on-Enter records before a command completes.
 */
export function shouldIngestWatchdogRecord(
  record: ExecutionRecord,
  watchdogEnabled: boolean
): boolean {
  if (!watchdogEnabled) {
    return false;
  }
  return record.finished_at !== null && record.finished_at !== undefined;
}

export function buildWatchdogAlertFromIngest(
  response: WatchdogIngestResponse,
  record?: ExecutionRecord | null
): WatchdogAlert | null {
  if (response.status !== 'accepted' || !response.should_notify || !response.outcome) {
    return null;
  }
  if (response.outcome.notification_decision !== 'initial_alert') {
    return null;
  }
  const cluster = response.outcome.correlation_cluster;
  const req = response.diagnosis_request;
  const command =
    req?.distinct_commands_masked[0] ||
    cluster?.distinct_commands[0] ||
    record?.masked_command ||
    record?.command ||
    'command';
  const output =
    cluster?.representative_outputs_masked[0] ?? record?.output ?? '';

  return {
    clusterId: req?.cluster_id ?? cluster?.cluster_id ?? null,
    command,
    output,
    exitCode: record?.exit_code ?? null,
    trigger: 'fatal_pattern',
    record: record ?? null,
  };
}

/**
 * Evaluates a completed ExecutionRecord through the Rust Watchdog ingestion boundary
 * while enforcing client-side OFF short-circuiting and first-occurrence fatal gating.
 */
export async function processCompletedRecordForWatchdog(
  record: ExecutionRecord,
  watchdogEnabled: boolean,
  ingestFn: (record: ExecutionRecord) => Promise<WatchdogIngestResponse>,
  onAlert: (alert: WatchdogAlert) => void
): Promise<WatchdogIngestResponse | null> {
  if (!shouldIngestWatchdogRecord(record, watchdogEnabled)) {
    return null;
  }
  const response = await ingestFn(record);
  const alert = buildWatchdogAlertFromIngest(response, record);
  if (alert) {
    onAlert(alert);
  }
  return response;
}

/**
 * Evaluates a terminal process exit event through the Rust Watchdog ingestion boundary.
 */
export async function processTerminalEventForWatchdog(
  event: TerminalEvent,
  watchdogEnabled: boolean,
  ingestFn: (event: TerminalEvent) => Promise<WatchdogIngestResponse>,
  onAlert: (alert: WatchdogAlert) => void
): Promise<WatchdogIngestResponse | null> {
  if (!watchdogEnabled || event.kind !== 'process_exit') {
    return null;
  }
  const response = await ingestFn(event);
  const alert = buildWatchdogAlertFromIngest(response, null);
  if (alert) {
    onAlert(alert);
  }
  return response;
}

/**
 * Formats a structured Watchdog diagnosis failure for display without inventing
 * unverified "server stopped" assertions when no connection check proved it.
 */
export function formatWatchdogFailureDetails(
  failure: WatchdogDiagnosisFailure,
  fallbackExplanation: string,
  formatSummary: (kindLabel: string) => string = (kindLabel) =>
    `Watchdog diagnosis unavailable (${kindLabel})`
): { summary: string; cause: string; explanation: string } {
  const kindLabel = failure.kind.replace(/_/g, ' ');
  return {
    summary: formatSummary(kindLabel),
    cause: failure.message,
    explanation: fallbackExplanation,
  };
}

export async function runExplicitWatchdogDiagnosis(params: {
  watchdogEnabled: boolean;
  record?: ExecutionRecord | null;
  clusterId?: string | null;
  trigger?: WatchdogDiagnosisTrigger;
  cwd?: string;
  shell?: string;
  userNote?: string;
  disabledMessage?: string;
  runFn: (args: {
    clusterId?: string | null;
    record?: ExecutionRecord | null;
    trigger: WatchdogDiagnosisTrigger;
    cwd?: string;
    shell?: string;
    userNote?: string;
  }) => Promise<WatchdogDiagnosisResult>;
}): Promise<WatchdogDiagnosisResult> {
  const trigger = params.trigger ?? 'explicit_user_request';
  if (!params.watchdogEnabled) {
    return {
      status: 'failed',
      failure: {
        request_id: '',
        cluster_id: params.clusterId ?? '',
        kind: 'invalid_request',
        message: params.disabledMessage ?? 'Watchdog is disabled in terminal settings',
        claims_server_stopped: false,
        server_stopped_claim_permitted: false,
      },
    };
  }
  return params.runFn({
    clusterId: params.clusterId ?? null,
    record: params.record ?? null,
    trigger,
    cwd: params.cwd,
    shell: params.shell,
    userNote: params.userNote,
  });
}
