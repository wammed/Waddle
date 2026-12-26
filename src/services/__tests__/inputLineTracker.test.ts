import { describe, it, expect } from 'vitest';
import {
  BRACKETED_PASTE_END,
  BRACKETED_PASTE_START,
  appendPastedText,
  consumeTerminalInput,
  createInputLineState,
} from '../inputLineTracker';

describe('inputLineTracker', () => {
  it('accumulates normal typing, handles backspace, and emits trimmed command on Enter', () => {
    let state = createInputLineState();

    for (const ch of 'ls -lx') {
      const res = consumeTerminalInput(state, ch);
      state = res.state;
      expect(res.event).toEqual({ type: 'none' });
    }
    expect(state.line).toBe('ls -lx');

    let res = consumeTerminalInput(state, '\u007f');
    state = res.state;
    expect(state.line).toBe('ls -l');

    res = consumeTerminalInput(state, 'a');
    state = res.state;
    res = consumeTerminalInput(state, '\b');
    state = res.state;
    expect(state.line).toBe('ls -l');

    res = consumeTerminalInput(state, '\r');
    expect(res.event).toEqual({ type: 'submit', command: 'ls -l' });
    expect(res.state).toEqual({ line: '', inBracketedPaste: false });
  });

  it('captures bracketed paste arriving in a single chunk', () => {
    let state = createInputLineState();
    state = consumeTerminalInput(state, 'ls ').state;

    const paste = `${BRACKETED_PASTE_START}/nonexistent-waddle-102${BRACKETED_PASTE_END}`;
    const pasted = consumeTerminalInput(state, paste);
    expect(pasted.event).toEqual({ type: 'none' });
    expect(pasted.state).toEqual({
      line: 'ls /nonexistent-waddle-102',
      inBracketedPaste: false,
    });

    const submitted = consumeTerminalInput(pasted.state, '\r');
    expect(submitted.event).toEqual({
      type: 'submit',
      command: 'ls /nonexistent-waddle-102',
    });
    expect(submitted.state.line).toBe('');
  });

  it('replaces CR and LF inside bracketed paste with spaces', () => {
    const paste = `${BRACKETED_PASTE_START}echo one\necho two\r\necho three${BRACKETED_PASTE_END}`;
    const res = consumeTerminalInput(createInputLineState(), paste);
    expect(res.event).toEqual({ type: 'none' });
    expect(res.state).toEqual({
      line: 'echo one echo two  echo three',
      inBracketedPaste: false,
    });
  });

  it('tracks multi-chunk bracketed paste across start marker, payload, and end marker', () => {
    let state = consumeTerminalInput(createInputLineState(), 'ls ').state;

    let res = consumeTerminalInput(state, BRACKETED_PASTE_START);
    state = res.state;
    expect(state.inBracketedPaste).toBe(true);
    expect(state.line).toBe('ls ');

    res = consumeTerminalInput(state, '/nonexistent-');
    state = res.state;
    expect(state.inBracketedPaste).toBe(true);
    expect(state.line).toBe('ls /nonexistent-');

    res = consumeTerminalInput(state, 'waddle-102');
    state = res.state;
    expect(state.inBracketedPaste).toBe(true);
    expect(state.line).toBe('ls /nonexistent-waddle-102');

    res = consumeTerminalInput(state, BRACKETED_PASTE_END);
    state = res.state;
    expect(state.inBracketedPaste).toBe(false);
    expect(state.line).toBe('ls /nonexistent-waddle-102');

    res = consumeTerminalInput(state, '\n');
    expect(res.event).toEqual({
      type: 'submit',
      command: 'ls /nonexistent-waddle-102',
    });
  });

  it('handles bracketed paste combined with trailing Enter or prefix text', () => {
    let res = consumeTerminalInput(
      createInputLineState(),
      `ls ${BRACKETED_PASTE_START}/tmp/a${BRACKETED_PASTE_END}\r`
    );
    expect(res.event).toEqual({ type: 'submit', command: 'ls /tmp/a' });
    expect(res.state).toEqual({ line: '', inBracketedPaste: false });

    res = consumeTerminalInput(
      createInputLineState(),
      `\x1b[A${BRACKETED_PASTE_START}pwd${BRACKETED_PASTE_END}`
    );
    expect(res.event).toEqual({ type: 'none' });
    expect(res.state).toEqual({ line: 'pwd', inBracketedPaste: false });

    res = consumeTerminalInput(
      createInputLineState(),
      `${BRACKETED_PASTE_START}echo a${BRACKETED_PASTE_END} ${BRACKETED_PASTE_START}&& echo b${BRACKETED_PASTE_END}`
    );
    expect(res.event).toEqual({ type: 'none' });
    expect(res.state).toEqual({ line: 'echo a && echo b', inBracketedPaste: false });
  });

  it('ignores non-paste ESC sequences such as arrow keys', () => {
    let state = consumeTerminalInput(createInputLineState(), 'echo hi').state;

    for (const seq of ['\x1b[A', '\x1b[B', '\x1b[C', '\x1b[D', '\x1b[1;5D', '\x1bOH']) {
      const res = consumeTerminalInput(state, seq);
      state = res.state;
      expect(res.event).toEqual({ type: 'none' });
      expect(state.line).toBe('echo hi');
      expect(state.inBracketedPaste).toBe(false);
    }
  });

  it('emits interrupt and clears buffered line on Ctrl+C outside paste', () => {
    const state = consumeTerminalInput(createInputLineState(), 'sleep 100').state;
    const res = consumeTerminalInput(state, '\x03');
    expect(res.event).toEqual({ type: 'interrupt' });
    expect(res.state).toEqual({ line: '', inBracketedPaste: false });
  });

  it('appends text from direct writePty paste paths and normalizes newlines', () => {
    let state = consumeTerminalInput(createInputLineState(), 'ls ').state;
    state = appendPastedText(state, '/nonexistent-waddle-102');
    expect(state.line).toBe('ls /nonexistent-waddle-102');

    state = appendPastedText(state, '\n--color=never\r\n');
    expect(state.line).toBe('ls /nonexistent-waddle-102 --color=never  ');

    const submitted = consumeTerminalInput(state, '\r');
    expect(submitted.event).toEqual({
      type: 'submit',
      command: 'ls /nonexistent-waddle-102 --color=never',
    });

    const unchanged = appendPastedText(createInputLineState(), '');
    expect(unchanged).toEqual({ line: '', inBracketedPaste: false });
  });
});
