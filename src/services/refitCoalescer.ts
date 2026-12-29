export interface RefitCoalescer {
  schedule: () => void;
  cancel: () => void;
}

export const DEFAULT_REFIT_DEBOUNCE_MS = 120;

/**
 * Coalesces bursts of container resize events (e.g. sidebar/editor/file-tree
 * animations or layout switches) into a single trailing refit call once the
 * container size settles.
 */
export function createRefitCoalescer(
  onRefit: () => void,
  delayMs: number = DEFAULT_REFIT_DEBOUNCE_MS
): RefitCoalescer {
  let timer: ReturnType<typeof setTimeout> | null = null;

  const cancel = () => {
    if (timer !== null) {
      clearTimeout(timer);
      timer = null;
    }
  };

  const schedule = () => {
    cancel();
    timer = setTimeout(() => {
      timer = null;
      onRefit();
    }, delayMs);
  };

  return { schedule, cancel };
}
