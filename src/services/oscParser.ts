import type { Terminal } from '@xterm/xterm';
import { maskSecrets } from './secretMasker';

export const OSC_133_MAX_LEN = 4096;
export const OSC_7_MAX_LEN = 4096;
export const OSC_633_E_MAX_LEN = 16384;
export const EXECUTION_OUTPUT_MAX_LEN = 32768;
export const OSC_STREAM_BUFFER_LIMIT = 20480;
export const OSC_FALLBACK_THRESHOLD = 3;

export type OscTrackerPhase = 'IDLE' | 'PROMPT' | 'INPUT' | 'EXECUTING';
export type CommandOrigin = 'osc633' | 'osc133_cmdline_url' | 'input_tracking';
export type CommandTrustLevel = 'confirmed' | 'inferred' | 'unknown';
export type TrackedCommandStatus = 'completed' | 'failed' | 'unknown';

export type Osc133Subcommand = 'A' | 'B' | 'C' | 'D';

export interface Osc133Event {
  subcommand: Osc133Subcommand;
  exitCode?: number;
  cmdline?: string;
  cmdlineTruncated?: boolean;
  params: Record<string, string>;
}

export interface Osc633CommandEvent {
  subcommand: 'E';
  command: string;
  maskedCommand: string;
  truncated: boolean;
  nonce?: string;
  nonceMatched: boolean;
  trust: CommandTrustLevel;
  inconsistent: boolean;
}

export interface Osc7CwdEvent {
  cwd: string;
  host: string;
}

export interface TrackedCommandRecord {
  id: string;
  generation: number;
  command: string;
  maskedCommand: string;
  commandOrigin: CommandOrigin;
  commandTruncated: boolean;
  trust: CommandTrustLevel;
  status: TrackedCommandStatus;
  exitCode?: number;
  output: string;
  outputTruncated: boolean;
  inconsistent: boolean;
  inconsistencyReason?: string;
  startedAt: number;
  finishedAt: number;
  cwd?: string;
}

export interface OscInconsistencyEvent {
  reason: string;
  phase: OscTrackerPhase;
  generation: number;
  payload: string;
  lastCompletedCommandId?: string;
}

export interface OscTrackerCallbacks {
  onPhaseChange?: (phase: OscTrackerPhase, generation: number) => void;
  onCwdChange?: (event: Osc7CwdEvent) => void;
  onCommandStart?: (info: {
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
  }) => void;
  onCommandUpdate?: (info: {
    id: string;
    generation: number;
    command: string;
    maskedCommand: string;
    commandOrigin: CommandOrigin;
    trust: CommandTrustLevel;
    inconsistent: boolean;
    inconsistencyReason?: string;
  }) => void;
  onCommandComplete?: (record: TrackedCommandRecord) => void;
  onInconsistency?: (event: OscInconsistencyEvent) => void;
  onFallbackChanged?: (oscSupported: boolean) => void;
}

export interface OscExecutionTrackerOptions {
  expectedNonce?: string | null;
  localHostname?: string | null;
  now?: () => number;
  callbacks?: OscTrackerCallbacks;
}

function clampStringEnd(text: string, maxLen: number): { value: string; truncated: boolean } {
  if (text.length <= maxLen) {
    return { value: text, truncated: false };
  }
  return {
    value: text.slice(text.length - maxLen),
    truncated: true,
  };
}

function clampStringStart(text: string, maxLen: number): { value: string; truncated: boolean } {
  if (text.length <= maxLen) {
    return { value: text, truncated: false };
  }
  return {
    value: text.slice(0, maxLen),
    truncated: true,
  };
}

function parseKeyValueParams(parts: string[]): Record<string, string> {
  const params: Record<string, string> = {};
  for (const part of parts) {
    if (!part) continue;
    const eqIdx = part.indexOf('=');
    if (eqIdx > 0) {
      const k = part.slice(0, eqIdx).trim();
      const v = part.slice(eqIdx + 1);
      if (k) {
        params[k] = v;
      }
    }
  }
  return params;
}

function safeDecodeURIComponent(raw: string): string | null {
  try {
    return decodeURIComponent(raw);
  } catch {
    return null;
  }
}

/**
 * Single-pass Left-to-Right decoder compatible with VS Code OSC 633;E escaping.
 * Avoids double decoding: `\\x3b` -> literal `\x3b`, `\x3b` -> `;`.
 */
export function decodeOsc633Command(escaped: string): { command: string; truncated: boolean } {
  let truncated = false;
  let src = escaped;
  if (src.length > OSC_633_E_MAX_LEN) {
    src = src.slice(0, OSC_633_E_MAX_LEN);
    truncated = true;
  }

  let out = '';
  for (let i = 0; i < src.length; i++) {
    if (out.length >= OSC_633_E_MAX_LEN) {
      truncated = true;
      break;
    }

    const ch = src[i];
    if (ch !== '\\') {
      if (ch !== '\x00') {
        out += ch;
      }
      continue;
    }

    if (i + 1 >= src.length) {
      out += '\\';
      break;
    }

    const next = src[i + 1];
    if (next === '\\') {
      out += '\\';
      i += 1;
      continue;
    }

    if ((next === 'x' || next === 'X') && i + 3 < src.length) {
      const hex = src.slice(i + 2, i + 4);
      if (/^[0-9a-fA-F]{2}$/.test(hex)) {
        const code = Number.parseInt(hex, 16);
        if (code !== 0) {
          out += String.fromCharCode(code);
        }
        i += 3;
        continue;
      }
    }

    // Preserve unknown escape literals without throwing
    out += '\\';
  }

  return { command: out, truncated };
}

/**
 * Parses OSC 133 payload: `<A|B|C|D>[;<exitCode>][;k=v...]`.
 */
export function parseOsc133(payload: string): Osc133Event | null {
  if (!payload || payload.length > OSC_133_MAX_LEN) {
    return null;
  }

  const parts = payload.split(';');
  const subcmd = parts[0]?.trim();

  if (subcmd === 'A' || subcmd === 'B') {
    return {
      subcommand: subcmd,
      params: parseKeyValueParams(parts.slice(1)),
    };
  }

  if (subcmd === 'C') {
    const params = parseKeyValueParams(parts.slice(1));
    let cmdline: string | undefined;
    let cmdlineTruncated = false;

    if (typeof params.cmdline_url === 'string') {
      const decoded = safeDecodeURIComponent(params.cmdline_url);
      if (decoded !== null) {
        const cleaned = decoded.replace(/\x00/g, '');
        const clamped = clampStringStart(cleaned, OSC_633_E_MAX_LEN);
        cmdline = clamped.value;
        cmdlineTruncated = clamped.truncated;
      }
    }

    return {
      subcommand: 'C',
      cmdline,
      cmdlineTruncated,
      params,
    };
  }

  if (subcmd === 'D') {
    const rest = parts.slice(1);
    let exitCode: number | undefined;
    let paramStartIdx = 0;

    if (rest.length > 0 && !rest[0].includes('=')) {
      const rawCode = rest[0].trim();
      paramStartIdx = 1;
      if (/^[0-9]{1,3}$/.test(rawCode)) {
        const parsed = Number.parseInt(rawCode, 10);
        if (parsed >= 0 && parsed <= 255) {
          exitCode = parsed;
        }
      }
    }

    return {
      subcommand: 'D',
      exitCode,
      params: parseKeyValueParams(rest.slice(paramStartIdx)),
    };
  }

  return null;
}

/**
 * Parses OSC 633 payload, handling only `633;E;<escaped>[;<nonce>]`.
 */
export function parseOsc633(
  payload: string,
  expectedNonce?: string | null
): Osc633CommandEvent | null {
  if (!payload) {
    return null;
  }

  const firstSemi = payload.indexOf(';');
  const subcmd = (firstSemi === -1 ? payload : payload.slice(0, firstSemi)).trim();
  if (subcmd !== 'E' || firstSemi === -1) {
    return null;
  }

  const afterE = payload.slice(firstSemi + 1);
  // 633;E;<escaped_command>[;<nonce>] - semicolon in command is escaped as \x3b
  const secondSemi = afterE.indexOf(';');
  const rawEscaped = secondSemi === -1 ? afterE : afterE.slice(0, secondSemi);
  const rawNonce = secondSemi === -1 ? undefined : afterE.slice(secondSemi + 1).trim();

  const { command, truncated } = decodeOsc633Command(rawEscaped);
  const maskedCommand = maskSecrets(command).maskedText;

  let nonceMatched = true;
  let inconsistent = false;
  let trust: CommandTrustLevel = 'confirmed';

  if (expectedNonce) {
    if (rawNonce && rawNonce === expectedNonce) {
      nonceMatched = true;
      trust = 'confirmed';
    } else {
      nonceMatched = false;
      inconsistent = true;
      trust = 'unknown';
    }
  }

  return {
    subcommand: 'E',
    command,
    maskedCommand,
    truncated,
    nonce: rawNonce || undefined,
    nonceMatched,
    trust,
    inconsistent,
  };
}

/**
 * Parses and validates OSC 7 (`file://<host><percent-encoded-path>`).
 */
export function parseOsc7(payload: string, localHostname?: string | null): Osc7CwdEvent | null {
  if (!payload || payload.length > OSC_7_MAX_LEN) {
    return null;
  }

  if (!payload.startsWith('file://')) {
    return null;
  }

  const withoutScheme = payload.slice('file://'.length);
  const slashIdx = withoutScheme.indexOf('/');
  if (slashIdx === -1) {
    return null;
  }

  const host = withoutScheme.slice(0, slashIdx);
  const rawPath = withoutScheme.slice(slashIdx);

  const hostLower = host.toLowerCase();
  const localLower = localHostname?.trim().toLowerCase();
  const isLocalHost =
    hostLower === '' ||
    hostLower === 'localhost' ||
    (Boolean(localLower) && hostLower === localLower);

  if (!isLocalHost) {
    return null;
  }

  const decodedPath = safeDecodeURIComponent(rawPath);
  if (decodedPath === null) {
    return null;
  }

  if (!decodedPath.startsWith('/') || /[\x00-\x1f\x7f]/.test(decodedPath)) {
    return null;
  }

  if (decodedPath.split('/').includes('..')) {
    return null;
  }

  const normalizedPath =
    decodedPath.length > 1 ? decodedPath.replace(/\/+$/, '') || '/' : decodedPath;

  return {
    cwd: normalizedPath,
    host,
  };
}

interface PendingCommandState {
  command: string;
  maskedCommand: string;
  truncated: boolean;
  trust: CommandTrustLevel;
  inconsistent: boolean;
  origin: CommandOrigin;
}

interface ActiveCommandState {
  id: string;
  generation: number;
  command: string;
  maskedCommand: string;
  commandOrigin: CommandOrigin;
  commandTruncated: boolean;
  trust: CommandTrustLevel;
  inconsistent: boolean;
  inconsistencyReason?: string;
  outputBuffer: string;
  startedAt: number;
  cwd?: string;
}

type StreamScannerMode = 'TEXT' | 'ESC' | 'OSC';

/**
 * Per-pane OSC 133 / 633;E / 7 state machine, boundary splitter, and fallback tracker.
 */
export class OscExecutionTracker {
  private phase: OscTrackerPhase = 'IDLE';
  private generation = 0;
  private currentCwd: string | undefined;
  private oscSupported = true;
  private oscCycleObserved = false;
  private manualCommandsWithoutOsc = 0;
  private expectedNonce: string | null;
  private localHostname: string | null;
  private expectedExecutedCommand: string | null = null;
  private readonly now: () => number;
  private callbacks: OscTrackerCallbacks;

  private pendingCommand: PendingCommandState | null = null;
  private manualCommandCandidate: string | null = null;
  private activeCommand: ActiveCommandState | null = null;
  private lastCompletedRecord: TrackedCommandRecord | null = null;
  private completedRecords: TrackedCommandRecord[] = [];
  private inconsistencies: OscInconsistencyEvent[] = [];

  // Incremental chunk-boundary stream scanner state
  private scanMode: StreamScannerMode = 'TEXT';
  private oscBuffer = '';
  private oscSawEscInBody = false;

  constructor(options: OscExecutionTrackerOptions = {}) {
    this.expectedNonce = options.expectedNonce ?? null;
    this.localHostname = options.localHostname ?? null;
    this.now = options.now ?? (() => Date.now());
    this.callbacks = options.callbacks ?? {};
  }

  public getPhase(): OscTrackerPhase {
    return this.phase;
  }

  public getGeneration(): number {
    return this.generation;
  }

  public getCwd(): string | undefined {
    return this.currentCwd;
  }

  public isOscSupported(): boolean {
    return this.oscSupported;
  }

  public getCompletedRecords(): TrackedCommandRecord[] {
    return [...this.completedRecords];
  }

  public getLastCompletedRecord(): TrackedCommandRecord | null {
    return this.lastCompletedRecord;
  }

  public getInconsistencies(): OscInconsistencyEvent[] {
    return [...this.inconsistencies];
  }

  public setExpectedNonce(nonce: string | null): void {
    this.expectedNonce = nonce;
  }

  public setLocalHostname(hostname: string | null): void {
    this.localHostname = hostname;
  }

  public setExpectedExecutedCommand(command: string | null): void {
    this.expectedExecutedCommand = command;
  }

  public noteManualCommandInput(command: string): void {
    const trimmed = command.trim();
    if (!trimmed) return;
    this.manualCommandCandidate = trimmed;

    if (!this.oscCycleObserved && this.oscSupported) {
      this.manualCommandsWithoutOsc += 1;
      if (this.manualCommandsWithoutOsc >= OSC_FALLBACK_THRESHOLD) {
        this.oscSupported = false;
        this.callbacks.onFallbackChanged?.(false);
      }
    }
  }

  private setPhase(nextPhase: OscTrackerPhase): void {
    this.phase = nextPhase;
    this.callbacks.onPhaseChange?.(nextPhase, this.generation);
  }

  private recordInconsistency(reason: string, payload: string, markLastRecordUnknown = false): void {
    const event: OscInconsistencyEvent = {
      reason,
      phase: this.phase,
      generation: this.generation,
      payload,
      lastCompletedCommandId: this.lastCompletedRecord?.id,
    };
    this.inconsistencies.push(event);
    if (markLastRecordUnknown && this.lastCompletedRecord) {
      this.lastCompletedRecord.status = 'unknown';
      this.lastCompletedRecord.exitCode = undefined;
      this.lastCompletedRecord.inconsistent = true;
      this.lastCompletedRecord.inconsistencyReason = reason;
    }
    this.callbacks.onInconsistency?.(event);
  }

  public handleOsc633(payload: string): void {
    try {
      const event = parseOsc633(payload, this.expectedNonce);
      if (!event) return;

      // Fish 4.x (mark-prompt ON) emits OSC 133;C right before fish_preexec emits OSC 633;E.
      // Attach verified 633;E to the just-started execution if no output arrived yet.
      if (
        this.phase === 'EXECUTING' &&
        this.activeCommand &&
        this.activeCommand.commandOrigin !== 'osc633' &&
        this.activeCommand.outputBuffer.length === 0
      ) {
        if (event.nonceMatched) {
          this.activeCommand.command = event.command;
          this.activeCommand.maskedCommand = event.maskedCommand;
          this.activeCommand.commandOrigin = 'osc633';
          this.activeCommand.commandTruncated = event.truncated;
          this.activeCommand.trust = event.trust;
          if (
            this.expectedExecutedCommand !== null &&
            event.command !== this.expectedExecutedCommand
          ) {
            this.activeCommand.inconsistent = true;
            this.activeCommand.inconsistencyReason = 'expected_command_mismatch';
            this.activeCommand.trust = 'unknown';
          }
          this.callbacks.onCommandUpdate?.({
            id: this.activeCommand.id,
            generation: this.activeCommand.generation,
            command: this.activeCommand.command,
            maskedCommand: this.activeCommand.maskedCommand,
            commandOrigin: this.activeCommand.commandOrigin,
            trust: this.activeCommand.trust,
            inconsistent: this.activeCommand.inconsistent,
            inconsistencyReason: this.activeCommand.inconsistencyReason,
          });
          return;
        }

        this.recordInconsistency('osc_633_nonce_mismatch_during_exec', payload, false);
        return;
      }

      this.pendingCommand = {
        command: event.command,
        maskedCommand: event.maskedCommand,
        truncated: event.truncated,
        trust: event.trust,
        inconsistent: event.inconsistent,
        origin: 'osc633',
      };
    } catch {
      // Never throw out of OSC handler
    }
  }

  public handleOsc7(payload: string): void {
    try {
      const event = parseOsc7(payload, this.localHostname);
      if (!event) return;
      this.currentCwd = event.cwd;
      this.callbacks.onCwdChange?.(event);
    } catch {
      // Never throw out of OSC handler
    }
  }

  public handleOsc133(payload: string): void {
    try {
      const event = parseOsc133(payload);
      if (!event) return;

      switch (event.subcommand) {
        case 'A': {
          this.generation += 1;
          if (this.phase === 'EXECUTING' && this.activeCommand) {
            this.finalizeActiveCommand(undefined, true, 'osc_133_a_before_d');
          }
          this.pendingCommand = null;
          this.setPhase('PROMPT');
          break;
        }
        case 'B': {
          this.setPhase('INPUT');
          break;
        }
        case 'C': {
          if (this.phase === 'EXECUTING' && this.activeCommand) {
            this.finalizeActiveCommand(undefined, true, 'osc_133_c_before_d');
          }

          let command = '';
          let maskedCommand = '';
          let commandOrigin: CommandOrigin = 'input_tracking';
          let commandTruncated = false;
          let trust: CommandTrustLevel = 'inferred';
          let inconsistent = false;
          let inconsistencyReason: string | undefined;

          if (this.pendingCommand) {
            command = this.pendingCommand.command;
            maskedCommand = this.pendingCommand.maskedCommand;
            commandOrigin = 'osc633';
            commandTruncated = this.pendingCommand.truncated;
            trust = this.pendingCommand.trust;
            inconsistent = this.pendingCommand.inconsistent;
            if (inconsistent) {
              inconsistencyReason = 'osc_633_nonce_mismatch';
            }
            this.pendingCommand = null;
          } else if (typeof event.cmdline === 'string') {
            command = event.cmdline;
            maskedCommand = maskSecrets(command).maskedText;
            commandOrigin = 'osc133_cmdline_url';
            commandTruncated = Boolean(event.cmdlineTruncated);
            trust = 'confirmed';
          } else if (this.manualCommandCandidate) {
            command = this.manualCommandCandidate;
            maskedCommand = maskSecrets(command).maskedText;
            commandOrigin = 'input_tracking';
            trust = 'inferred';
          }
          this.manualCommandCandidate = null;

          if (
            this.expectedExecutedCommand !== null &&
            command !== this.expectedExecutedCommand
          ) {
            inconsistent = true;
            inconsistencyReason = 'expected_command_mismatch';
            trust = 'unknown';
          }

          const startedAt = this.now();
          const id = `osc_cmd_${this.generation}_${startedAt}_${this.completedRecords.length}`;
          this.activeCommand = {
            id,
            generation: this.generation,
            command,
            maskedCommand,
            commandOrigin,
            commandTruncated,
            trust,
            inconsistent,
            inconsistencyReason,
            outputBuffer: '',
            startedAt,
            cwd: this.currentCwd,
          };

          this.setPhase('EXECUTING');
          this.callbacks.onCommandStart?.({
            id,
            generation: this.generation,
            command,
            maskedCommand,
            commandOrigin,
            trust,
            inconsistent,
            inconsistencyReason,
            startedAt: this.activeCommand.startedAt,
            cwd: this.activeCommand.cwd,
          });
          break;
        }
        case 'D': {
          if (this.phase !== 'EXECUTING' || !this.activeCommand) {
            // Isolated D or duplicate D from child output spoofing
            const markPreviousUnknown =
              this.lastCompletedRecord !== null && this.phase === 'IDLE';
            this.recordInconsistency('isolated_or_duplicate_osc_133_d', payload, markPreviousUnknown);
            return;
          }

          const wasFallback = !this.oscSupported;
          if (!this.oscCycleObserved || wasFallback) {
            this.oscCycleObserved = true;
            this.oscSupported = true;
            this.manualCommandsWithoutOsc = 0;
            if (wasFallback) {
              this.callbacks.onFallbackChanged?.(true);
            }
          }

          this.finalizeActiveCommand(event.exitCode, false);
          this.setPhase('IDLE');
          break;
        }
      }
    } catch {
      // Never throw out of OSC handler
    }
  }

  /**
   * Aborts an in-flight command when an external lifecycle event (e.g., PTY exit)
   * terminates execution before OSC 133;D arrives.
   */
  public abortActiveCommand(reason: string): TrackedCommandRecord | null {
    if (!this.activeCommand) {
      return null;
    }
    this.finalizeActiveCommand(undefined, true, reason);
    this.setPhase('IDLE');
    return this.lastCompletedRecord;
  }

  private finalizeActiveCommand(
    exitCode: number | undefined,
    forcedUnknown: boolean,
    forcedReason?: string
  ): void {
    const active = this.activeCommand;
    if (!active) return;
    this.activeCommand = null;

    const inconsistent = active.inconsistent || forcedUnknown || exitCode === undefined;
    const inconsistencyReason =
      active.inconsistencyReason ??
      forcedReason ??
      (exitCode === undefined ? 'missing_or_invalid_exit_code' : undefined);

    let status: TrackedCommandStatus;
    if (inconsistent || exitCode === undefined) {
      status = 'unknown';
    } else if (exitCode === 0) {
      status = 'completed';
    } else {
      status = 'failed';
    }

    const maskedFull = maskSecrets(active.outputBuffer).maskedText;
    const clampedOutput = clampStringEnd(maskedFull, EXECUTION_OUTPUT_MAX_LEN);

    const record: TrackedCommandRecord = {
      id: active.id,
      generation: active.generation,
      command: active.command,
      maskedCommand: active.maskedCommand,
      commandOrigin: active.commandOrigin,
      commandTruncated: active.commandTruncated,
      trust: inconsistent ? 'unknown' : active.trust,
      status,
      exitCode: inconsistent ? undefined : exitCode,
      output: clampedOutput.value,
      outputTruncated: clampedOutput.truncated,
      inconsistent,
      inconsistencyReason,
      startedAt: active.startedAt,
      finishedAt: this.now(),
      cwd: active.cwd,
    };

    this.lastCompletedRecord = record;
    this.completedRecords.push(record);
    this.expectedExecutedCommand = null;
    if (inconsistent && inconsistencyReason) {
      this.recordInconsistency(inconsistencyReason, '', false);
    }
    this.callbacks.onCommandComplete?.(record);
  }

  private appendOutputSlice(text: string): void {
    if (!text || this.phase !== 'EXECUTING' || !this.activeCommand) {
      return;
    }
    this.activeCommand.outputBuffer += text;
    // Keep up to 2x limit in transient buffer so SecretMasker runs across tail safely before clamping to 32KB
    const hardCap = EXECUTION_OUTPUT_MAX_LEN * 2;
    if (this.activeCommand.outputBuffer.length > hardCap) {
      this.activeCommand.outputBuffer = this.activeCommand.outputBuffer.slice(-hardCap);
    }
  }

  private dispatchRawOscPayload(rawPayload: string): { handled: boolean; rawSequence: string } {
    if (rawPayload.startsWith('133;')) {
      this.handleOsc133(rawPayload.slice('133;'.length));
      return { handled: true, rawSequence: '' };
    }
    if (rawPayload.startsWith('633;')) {
      this.handleOsc633(rawPayload.slice('633;'.length));
      return { handled: true, rawSequence: '' };
    }
    if (rawPayload.startsWith('7;')) {
      this.handleOsc7(rawPayload.slice('7;'.length));
      return { handled: true, rawSequence: '' };
    }
    return { handled: false, rawSequence: rawPayload };
  }

  /**
   * Scans a PTY output chunk incrementally across chunk boundaries to:
   * 1. Slice `C..D` output accurately even when `D` and the next prompt share one chunk.
   * 2. Dispatch OSC 133 / 633 / 7 markers cleanly.
   * 3. Pass non-target sequences (`OSC 3008`, `OSC 11;?`, `OSC 0`, Kitty `\x1b_G`) untouched.
   */
  public feedPtyOutput(chunk: string): { plainText: string } {
    if (!chunk) {
      return { plainText: '' };
    }

    let plainText = '';
    let textSegmentStart = 0;

    const flushTextUpTo = (endIdx: number) => {
      if (endIdx > textSegmentStart) {
        const segment = chunk.slice(textSegmentStart, endIdx);
        plainText += segment;
        this.appendOutputSlice(segment);
      }
    };

    for (let i = 0; i < chunk.length; i++) {
      const ch = chunk[i];

      if (this.scanMode === 'TEXT') {
        if (ch === '\x1b') {
          flushTextUpTo(i);
          this.scanMode = 'ESC';
          textSegmentStart = i + 1;
        }
        continue;
      }

      if (this.scanMode === 'ESC') {
        if (ch === ']') {
          this.scanMode = 'OSC';
          this.oscBuffer = '';
          this.oscSawEscInBody = false;
          textSegmentStart = i + 1;
        } else {
          // Not an OSC start (e.g. CSI `\x1b[` or Kitty APC `\x1b_`); pass ESC + char transparently
          const rawEscSeq = `\x1b${ch}`;
          plainText += rawEscSeq;
          this.appendOutputSlice(rawEscSeq);
          this.scanMode = 'TEXT';
          textSegmentStart = i + 1;
        }
        continue;
      }

      // scanMode === 'OSC'
      if (this.oscSawEscInBody) {
        this.oscSawEscInBody = false;
        if (ch === '\\') {
          // ST (`\x1b\\`) terminator
          const { handled, rawSequence } = this.dispatchRawOscPayload(this.oscBuffer);
          if (!handled) {
            const passthrough = `\x1b]${rawSequence}\x1b\\`;
            plainText += passthrough;
            this.appendOutputSlice(passthrough);
          }
          this.oscBuffer = '';
          this.scanMode = 'TEXT';
          textSegmentStart = i + 1;
          continue;
        }
        if (ch === ']') {
          // Previous unterminated OSC aborted; start a fresh OSC sequence
          this.oscBuffer = '';
          this.scanMode = 'OSC';
          textSegmentStart = i + 1;
          continue;
        }
        this.oscBuffer += `\x1b${ch}`;
      } else if (ch === '\x07') {
        // BEL (`\x07`) terminator
        const { handled, rawSequence } = this.dispatchRawOscPayload(this.oscBuffer);
        if (!handled) {
          const passthrough = `\x1b]${rawSequence}\x07`;
          plainText += passthrough;
          this.appendOutputSlice(passthrough);
        }
        this.oscBuffer = '';
        this.scanMode = 'TEXT';
        textSegmentStart = i + 1;
        continue;
      } else if (ch === '\x1b') {
        this.oscSawEscInBody = true;
      } else {
        this.oscBuffer += ch;
      }

      if (this.oscBuffer.length > OSC_STREAM_BUFFER_LIMIT) {
        // Drop runaway unterminated OSC safely and recover to TEXT mode
        this.oscBuffer = '';
        this.oscSawEscInBody = false;
        this.scanMode = 'TEXT';
        textSegmentStart = i + 1;
      }
    }

    if (this.scanMode === 'TEXT') {
      flushTextUpTo(chunk.length);
    }

    return { plainText };
  }
}

export interface AttachOscHandlersOptions {
  /**
   * When true, xterm.js consumes OSC 133/633/7 sequences (returns true) without calling tracker
   * methods a second time (used when `tracker.feedPtyOutput()` already drives the state machine).
   */
  consumeOnly?: boolean;
}

/**
 * Registers synchronous OSC 133 / 633 / 7 handlers on an xterm.js Terminal instance.
 * Synchronous `boolean` (`true`) returns guarantee xterm's OscParser never pauses.
 */
export function attachOscHandlers(
  term: Pick<Terminal, 'parser'>,
  tracker: OscExecutionTracker,
  options: AttachOscHandlersOptions = {}
): { dispose: () => void } {
  const consumeOnly = Boolean(options.consumeOnly);

  const d133 = term.parser.registerOscHandler(133, (data: string): boolean => {
    try {
      if (!consumeOnly) {
        tracker.handleOsc133(data);
      }
    } catch {
      // Never fail xterm OscParser
    }
    return true;
  });

  const d633 = term.parser.registerOscHandler(633, (data: string): boolean => {
    try {
      if (!consumeOnly) {
        tracker.handleOsc633(data);
      }
    } catch {
      // Never fail xterm OscParser
    }
    return true;
  });

  const d7 = term.parser.registerOscHandler(7, (data: string): boolean => {
    try {
      if (!consumeOnly) {
        tracker.handleOsc7(data);
      }
    } catch {
      // Never fail xterm OscParser
    }
    return true;
  });

  return {
    dispose: () => {
      try {
        d133.dispose();
      } catch {
        // ignore
      }
      try {
        d633.dispose();
      } catch {
        // ignore
      }
      try {
        d7.dispose();
      } catch {
        // ignore
      }
    },
  };
}
