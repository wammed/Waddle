import { describe, it, expect, vi, beforeEach, afterEach } from 'vitest';
import { createRefitCoalescer, DEFAULT_REFIT_DEBOUNCE_MS } from '../refitCoalescer';

describe('createRefitCoalescer (Part B)', () => {
  beforeEach(() => {
    vi.useFakeTimers();
  });

  afterEach(() => {
    vi.useRealTimers();
  });

  it('coalesces repeated resize notifications into a single trailing refit call', () => {
    const onRefit = vi.fn();
    const coalescer = createRefitCoalescer(onRefit, DEFAULT_REFIT_DEBOUNCE_MS);

    // Simulate a 250ms panel animation firing ResizeObserver every 50ms
    for (let i = 0; i < 6; i += 1) {
      coalescer.schedule();
      vi.advanceTimersByTime(50);
    }

    expect(onRefit).not.toHaveBeenCalled();

    // Advance remaining settle time after final resize frame
    vi.advanceTimersByTime(DEFAULT_REFIT_DEBOUNCE_MS - 50);
    expect(onRefit).toHaveBeenCalledTimes(1);
  });

  it('fires separately for distinct resizes separated by more than the debounce window', () => {
    const onRefit = vi.fn();
    const coalescer = createRefitCoalescer(onRefit, 100);

    coalescer.schedule();
    vi.advanceTimersByTime(100);
    expect(onRefit).toHaveBeenCalledTimes(1);

    coalescer.schedule();
    vi.advanceTimersByTime(40);
    coalescer.schedule();
    vi.advanceTimersByTime(99);
    expect(onRefit).toHaveBeenCalledTimes(1);

    vi.advanceTimersByTime(1);
    expect(onRefit).toHaveBeenCalledTimes(2);
  });

  it('cancels any pending refit cleanly on unmount or divider drag completion', () => {
    const onRefit = vi.fn();
    const coalescer = createRefitCoalescer(onRefit, 120);

    coalescer.schedule();
    vi.advanceTimersByTime(80);
    coalescer.cancel();
    vi.advanceTimersByTime(200);

    expect(onRefit).not.toHaveBeenCalled();
  });
});
