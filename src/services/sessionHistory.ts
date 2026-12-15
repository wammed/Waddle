import { LegacySessionHistoryEntry, SessionCommandRecord } from '../types';
import { maskSecrets } from './secretMasker';
import { isTauri, TauriApi } from './tauriApi';

const STORAGE_KEY = 'waddle_session_history_records';
const MAX_RECORDS = 100;
const MAX_SNIPPET_LEN = 500;

class SessionHistoryManager {
  private records: SessionCommandRecord[] = [];

  constructor() {
    this.load();
  }

  private load(): void {
    try {
      const raw = localStorage.getItem(STORAGE_KEY);
      if (raw) {
        const parsed = JSON.parse(raw);
        if (Array.isArray(parsed)) {
          // Clamp records count and sanitize snippet length and credentials for existing legacy data
          this.records = parsed.slice(0, MAX_RECORDS).map((rec: SessionCommandRecord) => ({
            ...rec,
            command: rec.command ? maskSecrets(rec.command).maskedText : '',
            outputSnippet: rec.outputSnippet
              ? maskSecrets(rec.outputSnippet.slice(0, MAX_SNIPPET_LEN)).maskedText
              : undefined,
          }));
        }
      }
    } catch {
      this.records = [];
    }
  }

  private save(): void {
    try {
      localStorage.setItem(STORAGE_KEY, JSON.stringify(this.records.slice(0, MAX_RECORDS)));
      window.dispatchEvent(new CustomEvent('waddle-session-history-updated'));
    } catch (e: any) {
      console.warn('Failed to save session command history, attempting quota recovery:', e);
      try {
        // In case of QuotaExceededError, prune older records to half capacity
        this.records = this.records.slice(0, Math.floor(MAX_RECORDS / 2));
        localStorage.setItem(STORAGE_KEY, JSON.stringify(this.records));
        window.dispatchEvent(new CustomEvent('waddle-session-history-updated'));
      } catch (retryErr) {
        console.error('Failed to save session history even after pruning:', retryErr);
      }
    }
  }

  public getRecords(): SessionCommandRecord[] {
    return [...this.records];
  }

  public addRecord(item: {
    command: string;
    cwd: string;
    exitCode?: number;
    durationMs?: number;
    outputSnippet?: string;
    paneId?: string;
  }): SessionCommandRecord {
    const cmd = item.command.trim();
    if (!cmd) {
      throw new Error('Command cannot be empty');
    }

    const record: SessionCommandRecord = {
      id: `cmd_${Date.now()}_${Math.random().toString(36).slice(2, 7)}`,
      command: maskSecrets(cmd).maskedText,
      cwd: item.cwd || '~',
      timestamp: Date.now(),
      exitCode: item.exitCode,
      durationMs: item.durationMs,
      outputSnippet: item.outputSnippet
        ? maskSecrets(item.outputSnippet.slice(0, MAX_SNIPPET_LEN)).maskedText
        : undefined,
      paneId: item.paneId,
    };

    // Insert at front (newest first)
    this.records.unshift(record);
    if (this.records.length > MAX_RECORDS) {
      this.records.length = MAX_RECORDS;
    }
    this.save();
    return record;
  }

  public deleteRecord(id: string): void {
    this.records = this.records.filter((r) => r.id !== id);
    this.save();
  }

  public clearRecords(): void {
    this.records = [];
    this.save();
  }

  public clearLocalStateWithoutPersisting(): void {
    this.records = [];
    try {
      const storage =
        typeof localStorage !== 'undefined'
          ? localStorage
          : typeof window !== 'undefined'
            ? window.localStorage
            : undefined;
      storage?.removeItem?.(STORAGE_KEY);
      if (typeof window !== 'undefined' && typeof window.dispatchEvent === 'function') {
        window.dispatchEvent(new CustomEvent('waddle-session-history-updated'));
      }
    } catch {
      // ignore storage cleanup errors
    }
  }
}

export const sessionHistory = new SessionHistoryManager();

/**
 * One-shot migration from legacy `localStorage` session history (`D-P0-07` Step 2.5):
 * sends entries to Rust `HistoryStore::migrate_legacy_records` for authoritative SecretMasker
 * re-masking and removes the `localStorage` key only after Rust persistence succeeds.
 */
export async function migrateLegacySessionHistoryToSqlite(): Promise<number> {
  const storage =
    typeof localStorage !== 'undefined'
      ? localStorage
      : typeof window !== 'undefined'
        ? window.localStorage
        : undefined;
  if (!isTauri() || !storage) {
    return 0;
  }

  let raw: string | null = null;
  try {
    raw = storage.getItem(STORAGE_KEY);
  } catch {
    return 0;
  }
  if (!raw) {
    return 0;
  }

  let parsed: unknown;
  try {
    parsed = JSON.parse(raw);
  } catch {
    return 0;
  }
  if (!Array.isArray(parsed)) {
    return 0;
  }

  const entries: LegacySessionHistoryEntry[] = [];
  for (const item of parsed) {
    if (!item || typeof item !== 'object') continue;
    const rec = item as Partial<SessionCommandRecord>;
    if (typeof rec.id !== 'string' || typeof rec.command !== 'string') continue;
    if (!rec.id.trim() || !rec.command.trim()) continue;
    entries.push({
      id: rec.id,
      command: rec.command,
      cwd: typeof rec.cwd === 'string' && rec.cwd ? rec.cwd : '~',
      timestamp: typeof rec.timestamp === 'number' && Number.isFinite(rec.timestamp)
        ? Math.trunc(rec.timestamp)
        : Date.now(),
      duration_ms: typeof rec.durationMs === 'number' && rec.durationMs >= 0
        ? Math.trunc(rec.durationMs)
        : null,
      exit_code: typeof rec.exitCode === 'number' && Number.isFinite(rec.exitCode)
        ? Math.trunc(rec.exitCode)
        : null,
      output_snippet: typeof rec.outputSnippet === 'string' ? rec.outputSnippet : null,
      pane_id: typeof rec.paneId === 'string' ? rec.paneId : null,
    });
  }

  const migrated = await TauriApi.historyMigrateLegacy(entries);
  sessionHistory.clearLocalStateWithoutPersisting();
  return migrated;
}
