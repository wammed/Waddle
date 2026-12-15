import type {
  CommandState,
  ExecutionCommandOrigin,
  ExecutionRecord,
  ExecutionSource,
  TerminalEvent,
  TerminalEventKind,
  TrustLevel,
} from '../types';
import {
  type CommandOrigin,
  type CommandTrustLevel,
  OscExecutionTracker,
  type Osc7CwdEvent,
  type OscInconsistencyEvent,
  type OscTrackerPhase,
  type TrackedCommandRecord,
} from './oscParser';
import { maskSecrets } from './secretMasker';

export const DEFAULT_MAX_EXECUTION_RECORDS = 200;
export const DEFAULT_MAX_TERMINAL_EVENTS = 500;

export interface ExecutionContextOverride {
  source: ExecutionSource;
  agentRunId?: string | null;
  expectedCommand?: string | null;
}

export interface ExecutionTrackerCallbacks {
  onTerminalEvent?: (event: TerminalEvent) => void;
  onExecutionStart?: (record: ExecutionRecord) => void;
  onExecutionUpdate?: (record: ExecutionRecord) => void;
  onExecutionComplete?: (record: ExecutionRecord) => void;
  onCwdChange?: (event: Osc7CwdEvent) => void;
  onFallbackChanged?: (oscSupported: boolean) => void;
  onInconsistency?: (event: OscInconsistencyEvent) => void;
}

export interface ExecutionTrackerOptions {
  paneId: string;
  terminalId: string;
  sessionId: string;
  expectedNonce?: string | null;
  localHostname?: string | null;
  initialCwd?: string;
  maxRecords?: number;
  maxEvents?: number;
  historyRecordingEnabled?: boolean;
  now?: () => number;
  callbacks?: ExecutionTrackerCallbacks;
}

function cloneRecord(record: ExecutionRecord): ExecutionRecord {
  return {
    ...record,
    related_events: [...record.related_events],
  };
}

function cloneEvent(event: TerminalEvent): TerminalEvent {
  return { ...event };
}

function appendUniqueEventId(list: string[], eventId: string): void {
  if (!list.includes(eventId)) {
    list.push(eventId);
  }
}

/**
 * Bridges per-pane OSC 133 / 633;E / 7 lifecycle tracking to canonical
 * Step 2.1 `ExecutionRecord` and `TerminalEvent` streams, including
 * Ctrl+C interrupts, PTY process exits, and non-OSC fallback tracking.
 */
export class ExecutionTracker {
  private readonly paneId: string;
  private readonly terminalId: string;
  private readonly sessionId: string;
  private readonly maxRecords: number;
  private readonly maxEvents: number;
  private readonly now: () => number;
  private readonly callbacks: ExecutionTrackerCallbacks;
  private readonly oscTracker: OscExecutionTracker;

  private fallbackCwd: string;
  private eventSeq = 0;
  private fallbackSeq = 0;
  private pendingRelatedEvents: string[] = [];
  private pendingOverride: ExecutionContextOverride | null = null;
  private interruptedCommandId: string | null = null;
  private historyRecordingEnabled: boolean;
  private activeRecord: ExecutionRecord | null = null;
  private lastCompletedRecord: ExecutionRecord | null = null;
  private recentFallbackRecord: ExecutionRecord | null = null;
  private records: ExecutionRecord[] = [];
  private events: TerminalEvent[] = [];

  constructor(options: ExecutionTrackerOptions) {
    this.paneId = options.paneId;
    this.terminalId = options.terminalId;
    this.sessionId = options.sessionId;
    this.fallbackCwd = options.initialCwd ?? '';
    this.maxRecords = options.maxRecords ?? DEFAULT_MAX_EXECUTION_RECORDS;
    this.maxEvents = options.maxEvents ?? DEFAULT_MAX_TERMINAL_EVENTS;
    this.historyRecordingEnabled = options.historyRecordingEnabled ?? true;
    this.now = options.now ?? (() => Date.now());
    this.callbacks = options.callbacks ?? {};

    this.oscTracker = new OscExecutionTracker({
      expectedNonce: options.expectedNonce ?? null,
      localHostname: options.localHostname ?? null,
      now: this.now,
      callbacks: {
        onPhaseChange: (phase) => this.handlePhaseChange(phase),
        onCwdChange: (event) => this.handleCwdChange(event),
        onCommandStart: (info) => this.handleCommandStart(info),
        onCommandUpdate: (info) => this.handleCommandUpdate(info),
        onCommandComplete: (tracked) => this.handleCommandComplete(tracked),
        onInconsistency: (event) => this.handleInconsistency(event),
        onFallbackChanged: (oscSupported) => this.handleFallbackChanged(oscSupported),
      },
    });
  }

  public getOscTracker(): OscExecutionTracker {
    return this.oscTracker;
  }

  public getPhase(): OscTrackerPhase {
    return this.oscTracker.getPhase();
  }

  public isOscSupported(): boolean {
    return this.oscTracker.isOscSupported();
  }

  public setHistoryRecordingEnabled(enabled: boolean): void {
    this.historyRecordingEnabled = enabled;
    if (!enabled) {
      this.activeRecord = null;
      this.recentFallbackRecord = null;
    }
  }

  public isHistoryRecordingEnabled(): boolean {
    return this.historyRecordingEnabled;
  }

  public getCwd(): string {
    return this.oscTracker.getCwd() ?? this.fallbackCwd;
  }

  public setFallbackCwd(cwd: string): void {
    this.fallbackCwd = cwd;
  }

  public setExpectedNonce(nonce: string | null): void {
    this.oscTracker.setExpectedNonce(nonce);
  }

  public setLocalHostname(hostname: string | null): void {
    this.oscTracker.setLocalHostname(hostname);
  }

  public prepareNextExecution(override: ExecutionContextOverride): void {
    this.pendingOverride = { ...override };
    this.oscTracker.setExpectedExecutedCommand(override.expectedCommand ?? null);
  }

  public feedPtyOutput(chunk: string): { plainText: string } {
    return this.oscTracker.feedPtyOutput(chunk);
  }

  public markInterrupted(): void {
    if (this.activeRecord) {
      this.interruptedCommandId = this.activeRecord.id;
    }
  }

  public handleProcessExit(processExitCode?: number): void {
    let abortedTracked: TrackedCommandRecord | null = null;
    if (this.activeRecord) {
      this.interruptedCommandId = this.activeRecord.id;
      abortedTracked = this.oscTracker.abortActiveCommand('process_exit');
    }

    const abortedId = abortedTracked?.id ?? null;
    const hasExitCode = typeof processExitCode === 'number' && Number.isFinite(processExitCode);
    const exitEvent = this.emitEvent('process_exit', {
      command_id: abortedId,
      exit_code: hasExitCode ? processExitCode : null,
      cwd: this.getCwd() || null,
      trust: hasExitCode ? 'confirmed' : 'unknown',
      detail: 'pty_process_exit',
    });

    if (abortedId && this.lastCompletedRecord && this.lastCompletedRecord.id === abortedId) {
      appendUniqueEventId(this.lastCompletedRecord.related_events, exitEvent.id);
      this.callbacks.onExecutionUpdate?.(cloneRecord(this.lastCompletedRecord));
    }
  }

  public noteManualCommandInput(command: string): void {
    const trimmed = command.trim();
    if (!trimmed) return;

    this.oscTracker.noteManualCommandInput(trimmed);

    if (!this.historyRecordingEnabled) {
      return;
    }

    if (!this.oscTracker.isOscSupported()) {
      const override = this.consumeOverride();
      this.oscTracker.setExpectedExecutedCommand(null);
      const ts = this.now();
      const id = `fallback_cmd_${++this.fallbackSeq}_${ts}`;
      const maskedCommand = maskSecrets(trimmed).maskedText;
      const cwd = this.getCwd();

      const startEvent = this.emitEvent('command_start', {
        command_id: id,
        exit_code: null,
        cwd: cwd || null,
        trust: 'inferred',
        detail: 'input_tracking_fallback',
      });

      const record: ExecutionRecord = {
        id,
        pane_id: this.paneId,
        terminal_id: this.terminalId,
        session_id: this.sessionId,
        source: override.source,
        agent_run_id: override.agentRunId,
        command: trimmed,
        masked_command: maskedCommand,
        command_origin: 'input_tracking',
        status: 'unknown',
        trust: 'inferred',
        related_events: [startEvent.id],
        cwd,
        started_at: ts,
        finished_at: null,
        exit_code: null,
        output: '',
        truncated: false,
        osc133: false,
        inconsistent: false,
        inconsistency_reason: null,
      };

      this.pushRecord(record);
      this.recentFallbackRecord = record;
      this.lastCompletedRecord = record;
      this.callbacks.onExecutionComplete?.(cloneRecord(record));
    }
  }

  public getActiveRecord(): ExecutionRecord | null {
    return this.activeRecord ? cloneRecord(this.activeRecord) : null;
  }

  public getRecords(): ExecutionRecord[] {
    return this.records.map(cloneRecord);
  }

  public getLastCompletedRecord(): ExecutionRecord | null {
    return this.lastCompletedRecord ? cloneRecord(this.lastCompletedRecord) : null;
  }

  public getEvents(): TerminalEvent[] {
    return this.events.map(cloneEvent);
  }

  private consumeOverride(): { source: ExecutionSource; agentRunId: string | null } {
    const override = this.pendingOverride;
    this.pendingOverride = null;
    if (!override) {
      return { source: 'user', agentRunId: null };
    }
    return {
      source: override.source,
      agentRunId: override.agentRunId ?? null,
    };
  }

  private pushRecord(record: ExecutionRecord): void {
    this.records.push(record);
    if (this.records.length > this.maxRecords) {
      this.records.shift();
    }
  }

  private emitEvent(
    kind: TerminalEventKind,
    fields: {
      command_id: string | null;
      exit_code: number | null;
      cwd: string | null;
      trust: TrustLevel;
      detail: string | null;
    }
  ): TerminalEvent {
    const timestamp_ms = this.now();
    const event: TerminalEvent = {
      id: `evt_${++this.eventSeq}_${timestamp_ms}`,
      kind,
      terminal_id: this.terminalId,
      session_id: this.sessionId,
      pane_id: this.paneId,
      command_id: fields.command_id,
      timestamp_ms,
      exit_code: fields.exit_code,
      cwd: fields.cwd,
      trust: fields.trust,
      detail: fields.detail,
    };
    this.events.push(event);
    if (this.events.length > this.maxEvents) {
      this.events.shift();
    }
    this.callbacks.onTerminalEvent?.(cloneEvent(event));
    return event;
  }

  private handlePhaseChange(phase: OscTrackerPhase): void {
    if (phase === 'PROMPT') {
      const event = this.emitEvent('prompt_start', {
        command_id: null,
        exit_code: null,
        cwd: this.getCwd() || null,
        trust: 'confirmed',
        detail: 'osc_133_a',
      });
      this.pendingRelatedEvents = [event.id];
    } else if (phase === 'INPUT') {
      const event = this.emitEvent('command_input', {
        command_id: null,
        exit_code: null,
        cwd: this.getCwd() || null,
        trust: 'confirmed',
        detail: 'osc_133_b',
      });
      this.pendingRelatedEvents.push(event.id);
    }
  }

  private handleCwdChange(event: Osc7CwdEvent): void {
    this.emitEvent('cwd_changed', {
      command_id: this.activeRecord?.id ?? null,
      exit_code: null,
      cwd: event.cwd,
      trust: 'confirmed',
      detail: event.host,
    });
    this.callbacks.onCwdChange?.(event);
  }

  private supersedeMatchingFallback(oscRecord: ExecutionRecord): void {
    const fallback = this.recentFallbackRecord;
    if (!fallback || !oscRecord.osc133) return;
    const oscCmd = (oscRecord.masked_command || oscRecord.command || '').trim();
    const fbCmd = (fallback.masked_command || fallback.command || '').trim();
    if (!oscCmd || oscCmd !== fbCmd) return;
    const oscTs = oscRecord.started_at ?? this.now();
    const fbTs = fallback.started_at ?? 0;
    if (fbTs >= oscTs - 15_000 && fbTs <= oscTs + 5_000) {
      const idx = this.records.findIndex((r) => r.id === fallback.id);
      if (idx !== -1) {
        this.records.splice(idx, 1);
      }
      if (this.lastCompletedRecord?.id === fallback.id) {
        this.lastCompletedRecord = null;
      }
      this.recentFallbackRecord = null;
    }
  }

  private handleCommandStart(info: {
    id: string;
    generation: number;
    command: string;
    maskedCommand: string;
    commandOrigin: CommandOrigin;
    trust: CommandTrustLevel;
    inconsistent: boolean;
    inconsistencyReason?: string;
    startedAt: number;
    cwd?: string;
  }): void {
    if (!this.historyRecordingEnabled) {
      this.consumeOverride();
      return;
    }
    const override = this.consumeOverride();
    const cwd = info.cwd ?? this.getCwd();
    const effectiveTrust: TrustLevel = info.inconsistent ? 'unknown' : info.trust;

    const startEvent = this.emitEvent('command_start', {
      command_id: info.id,
      exit_code: null,
      cwd: cwd || null,
      trust: effectiveTrust,
      detail: info.commandOrigin,
    });

    const related = [...this.pendingRelatedEvents];
    appendUniqueEventId(related, startEvent.id);
    this.pendingRelatedEvents = [];

    const record: ExecutionRecord = {
      id: info.id,
      pane_id: this.paneId,
      terminal_id: this.terminalId,
      session_id: this.sessionId,
      source: override.source,
      agent_run_id: override.agentRunId,
      command: info.command || null,
      masked_command: info.maskedCommand || null,
      command_origin: info.commandOrigin as ExecutionCommandOrigin,
      status: 'running',
      trust: effectiveTrust,
      related_events: related,
      cwd,
      started_at: info.startedAt,
      finished_at: null,
      exit_code: null,
      output: '',
      truncated: false,
      osc133: true,
      inconsistent: info.inconsistent,
      inconsistency_reason: info.inconsistencyReason ?? null,
    };

    this.activeRecord = record;
    this.supersedeMatchingFallback(record);
    this.callbacks.onExecutionStart?.(cloneRecord(record));
  }

  private handleCommandUpdate(info: {
    id: string;
    generation: number;
    command: string;
    maskedCommand: string;
    commandOrigin: CommandOrigin;
    trust: CommandTrustLevel;
    inconsistent: boolean;
    inconsistencyReason?: string;
  }): void {
    if (!this.historyRecordingEnabled) {
      return;
    }
    if (!this.activeRecord || this.activeRecord.id !== info.id) {
      return;
    }

    this.activeRecord.command = info.command || null;
    this.activeRecord.masked_command = info.maskedCommand || null;
    this.activeRecord.command_origin = info.commandOrigin as ExecutionCommandOrigin;
    this.activeRecord.inconsistent = this.activeRecord.inconsistent || info.inconsistent;
    if (info.inconsistencyReason) {
      this.activeRecord.inconsistency_reason = info.inconsistencyReason;
    }
    this.activeRecord.trust = this.activeRecord.inconsistent ? 'unknown' : info.trust;
    this.supersedeMatchingFallback(this.activeRecord);

    this.callbacks.onExecutionUpdate?.(cloneRecord(this.activeRecord));
  }

  private handleCommandComplete(tracked: TrackedCommandRecord): void {
    if (!this.historyRecordingEnabled) {
      this.activeRecord = null;
      this.interruptedCommandId = null;
      return;
    }
    const base = this.activeRecord;
    this.activeRecord = null;

    const wasInterrupted = this.interruptedCommandId === tracked.id;
    if (wasInterrupted) {
      this.interruptedCommandId = null;
    }

    let status: CommandState;
    let exitCode: number | null;
    let trust: TrustLevel;

    if (tracked.inconsistencyReason === 'process_exit') {
      status = 'interrupted';
      exitCode = null;
      trust = 'unknown';
    } else if (wasInterrupted && !tracked.inconsistent && tracked.exitCode === 130) {
      status = 'interrupted';
      exitCode = 130;
      trust = tracked.trust;
    } else if (
      wasInterrupted &&
      tracked.exitCode === undefined &&
      tracked.inconsistencyReason === 'osc_133_a_before_d'
    ) {
      status = 'interrupted';
      exitCode = null;
      trust = 'unknown';
    } else if (tracked.inconsistent || tracked.exitCode === undefined) {
      status = 'unknown';
      exitCode = null;
      trust = 'unknown';
    } else if (tracked.exitCode === 0) {
      status = 'completed';
      exitCode = 0;
      trust = tracked.trust;
    } else {
      status = 'failed';
      exitCode = tracked.exitCode;
      trust = tracked.trust;
    }

    const cwd = tracked.cwd ?? base?.cwd ?? this.getCwd();
    const record: ExecutionRecord = {
      id: tracked.id,
      pane_id: this.paneId,
      terminal_id: this.terminalId,
      session_id: this.sessionId,
      source: base?.source ?? 'user',
      agent_run_id: base?.agent_run_id ?? null,
      command: tracked.command || null,
      masked_command: tracked.maskedCommand || null,
      command_origin: tracked.commandOrigin as ExecutionCommandOrigin,
      status,
      trust,
      related_events: base ? [...base.related_events] : [],
      cwd,
      started_at: tracked.startedAt,
      finished_at: tracked.finishedAt,
      exit_code: exitCode,
      output: tracked.output,
      truncated: tracked.outputTruncated,
      osc133: true,
      inconsistent: tracked.inconsistent,
      inconsistency_reason: tracked.inconsistencyReason ?? null,
    };

    const endEvent = this.emitEvent('command_end', {
      command_id: record.id,
      exit_code: record.exit_code ?? null,
      cwd: record.cwd || null,
      trust: record.trust,
      detail: record.inconsistency_reason ?? record.status,
    });
    appendUniqueEventId(record.related_events, endEvent.id);

    this.supersedeMatchingFallback(record);
    this.pushRecord(record);
    this.lastCompletedRecord = record;
    this.callbacks.onExecutionComplete?.(cloneRecord(record));
  }

  private handleInconsistency(event: OscInconsistencyEvent): void {
    const targetCommandId = this.activeRecord?.id ?? event.lastCompletedCommandId ?? null;
    const incEvent = this.emitEvent('osc_inconsistency', {
      command_id: targetCommandId,
      exit_code: null,
      cwd: this.getCwd() || null,
      trust: 'unknown',
      detail: event.reason,
    });

    if (this.activeRecord && targetCommandId === this.activeRecord.id) {
      appendUniqueEventId(this.activeRecord.related_events, incEvent.id);
    } else if (this.lastCompletedRecord && this.lastCompletedRecord.id === targetCommandId) {
      appendUniqueEventId(this.lastCompletedRecord.related_events, incEvent.id);
      if (event.reason === 'isolated_or_duplicate_osc_133_d' && event.phase === 'IDLE') {
        this.lastCompletedRecord.status = 'unknown';
        this.lastCompletedRecord.exit_code = null;
        this.lastCompletedRecord.trust = 'unknown';
        this.lastCompletedRecord.inconsistent = true;
        this.lastCompletedRecord.inconsistency_reason = event.reason;
        this.callbacks.onExecutionUpdate?.(cloneRecord(this.lastCompletedRecord));
      }
    }

    this.callbacks.onInconsistency?.(event);
  }

  private handleFallbackChanged(oscSupported: boolean): void {
    if (!oscSupported) {
      this.emitEvent('shell_fallback', {
        command_id: null,
        exit_code: null,
        cwd: this.getCwd() || null,
        trust: 'inferred',
        detail: 'osc_133_unobserved_fallback',
      });
    }
    this.callbacks.onFallbackChanged?.(oscSupported);
  }
}
