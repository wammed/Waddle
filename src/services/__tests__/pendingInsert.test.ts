import { describe, it, expect } from 'vitest';
import {
  recordPendingInsert,
  resolveExecutePayload,
  type PendingInsert,
} from '../pendingInsert';

describe('pendingInsert', () => {
  it('1. runs normally when there is no pending insert', () => {
    const decision = resolveExecutePayload(null, 'sess-1', 'ls -la');
    expect(decision).toEqual({
      payload: 'ls -la\n',
      nextPendingInsert: null,
      usedInsertedPrompt: false,
    });
  });

  it('2. sends only Enter when running the same command in the same session after Insert, and clears pending insert', () => {
    const pending = recordPendingInsert('sess-1', 'split -l 10 file.txt');
    const decision = resolveExecutePayload(pending, 'sess-1', 'split -l 10 file.txt');
    expect(decision).toEqual({
      payload: '\n',
      nextPendingInsert: null,
      usedInsertedPrompt: true,
    });
  });

  it('3. sends full command when running a different command than the pending insert, and clears pending insert', () => {
    const pending = recordPendingInsert('sess-1', 'cmd-a');
    const decision = resolveExecutePayload(pending, 'sess-1', 'cmd-b');
    expect(decision).toEqual({
      payload: 'cmd-b\n',
      nextPendingInsert: null,
      usedInsertedPrompt: false,
    });
  });

  it('4. sends full command when running in a different session than the pending insert, and clears pending insert', () => {
    const pending = recordPendingInsert('sess-1', 'cmd-a');
    const decision = resolveExecutePayload(pending, 'sess-2', 'cmd-a');
    expect(decision).toEqual({
      payload: 'cmd-a\n',
      nextPendingInsert: null,
      usedInsertedPrompt: false,
    });
  });

  it('5. Insert A -> Run B -> Run A sends full command for A because Run B cleared pending insert', () => {
    let pending: PendingInsert | null = recordPendingInsert('sess-1', 'cmd-a');

    const runB = resolveExecutePayload(pending, 'sess-1', 'cmd-b');
    expect(runB.payload).toBe('cmd-b\n');
    expect(runB.usedInsertedPrompt).toBe(false);
    pending = runB.nextPendingInsert;
    expect(pending).toBeNull();

    const runA = resolveExecutePayload(pending, 'sess-1', 'cmd-a');
    expect(runA).toEqual({
      payload: 'cmd-a\n',
      nextPendingInsert: null,
      usedInsertedPrompt: false,
    });
  });

  it('6. Insert A -> Insert B -> Run B sends only Enter because B overwrote A', () => {
    let pending = recordPendingInsert('sess-1', 'cmd-a');
    pending = recordPendingInsert('sess-1', 'cmd-b');

    const runB = resolveExecutePayload(pending, 'sess-1', 'cmd-b');
    expect(runB).toEqual({
      payload: '\n',
      nextPendingInsert: null,
      usedInsertedPrompt: true,
    });
  });
});
