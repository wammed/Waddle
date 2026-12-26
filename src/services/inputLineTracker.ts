export const BRACKETED_PASTE_START = '\x1b[200~';
export const BRACKETED_PASTE_END = '\x1b[201~';

export interface InputLineState {
  line: string;
  inBracketedPaste: boolean;
}

export type InputLineEvent =
  | { type: 'none' }
  | { type: 'submit'; command: string | null }
  | { type: 'interrupt' };

export interface ConsumeInputResult {
  state: InputLineState;
  event: InputLineEvent;
}

export function createInputLineState(): InputLineState {
  return {
    line: '',
    inBracketedPaste: false,
  };
}

function normalizePastedText(text: string): string {
  return text.replace(/[\r\n]/g, ' ');
}

/**
 * Appends pasted text written directly to the PTY (e.g. Ctrl+V or context menu Paste)
 * so manual input tracking includes it without altering PTY output.
 */
export function appendPastedText(state: InputLineState, text: string): InputLineState {
  if (!text) return state;
  return {
    ...state,
    line: state.line + normalizePastedText(text),
  };
}

function consumePlainInput(line: string, data: string): ConsumeInputResult {
  if (data === '\r' || data === '\n') {
    const trimmed = line.trim();
    return {
      state: { line: '', inBracketedPaste: false },
      event: { type: 'submit', command: trimmed.length > 0 ? trimmed : null },
    };
  }
  if (data === '\u007f' || data === '\b') {
    return {
      state: { line: line.slice(0, -1), inBracketedPaste: false },
      event: { type: 'none' },
    };
  }
  if (data.includes('\x03')) {
    return {
      state: { line: '', inBracketedPaste: false },
      event: { type: 'interrupt' },
    };
  }
  if (!data.startsWith('\x1b')) {
    return {
      state: { line: line + normalizePastedText(data), inBracketedPaste: false },
      event: { type: 'none' },
    };
  }
  return {
    state: { line, inBracketedPaste: false },
    event: { type: 'none' },
  };
}

/**
 * Tracks manual terminal input from xterm `onData` chunks, including single- and
 * multi-chunk bracketed paste payloads while continuing to ignore non-paste ESC sequences.
 */
export function consumeTerminalInput(state: InputLineState, data: string): ConsumeInputResult {
  if (!state.inBracketedPaste && !data.includes(BRACKETED_PASTE_START)) {
    return consumePlainInput(state.line, data);
  }

  let { line, inBracketedPaste } = state;
  let remaining = data;
  let event: InputLineEvent = { type: 'none' };

  while (remaining.length > 0) {
    if (inBracketedPaste) {
      const endIdx = remaining.indexOf(BRACKETED_PASTE_END);
      if (endIdx === -1) {
        line += normalizePastedText(remaining);
        remaining = '';
      } else {
        line += normalizePastedText(remaining.slice(0, endIdx));
        inBracketedPaste = false;
        remaining = remaining.slice(endIdx + BRACKETED_PASTE_END.length);
      }
    } else {
      const startIdx = remaining.indexOf(BRACKETED_PASTE_START);
      if (startIdx === -1) {
        const plain = consumePlainInput(line, remaining);
        line = plain.state.line;
        inBracketedPaste = plain.state.inBracketedPaste;
        event = plain.event;
        remaining = '';
      } else {
        if (startIdx > 0) {
          const prefix = remaining.slice(0, startIdx);
          if (!prefix.startsWith('\x1b')) {
            line += normalizePastedText(prefix);
          }
        }
        inBracketedPaste = true;
        remaining = remaining.slice(startIdx + BRACKETED_PASTE_START.length);
      }
    }
  }

  return {
    state: { line, inBracketedPaste },
    event,
  };
}
