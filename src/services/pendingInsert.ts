export interface PendingInsert {
  sessionId: string;
  command: string;
}

export interface ExecutePayloadDecision {
  payload: string;
  nextPendingInsert: null;
  usedInsertedPrompt: boolean;
}

/**
 * Records the most recent command inserted into a session prompt without executing it.
 * Overwrites any previous pending insert (single-slot tracking).
 */
export function recordPendingInsert(
  sessionId: string,
  command: string
): PendingInsert {
  return { sessionId, command };
}

/**
 * Decides what to write to the PTY for a Run action.
 * If the exact same command was just inserted into the same session prompt,
 * send only Enter ('\n') so the command (including any user edits) is not duplicated.
 * In all cases, clears the pending insert slot because execution changes prompt state.
 */
export function resolveExecutePayload(
  pending: PendingInsert | null,
  sessionId: string,
  command: string
): ExecutePayloadDecision {
  const matches =
    pending !== null &&
    pending.sessionId === sessionId &&
    pending.command === command;

  return {
    payload: matches ? '\n' : `${command}\n`,
    nextPendingInsert: null,
    usedInsertedPrompt: matches,
  };
}
