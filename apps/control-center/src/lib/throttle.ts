export interface TrailingThrottle<T extends unknown[]> {
  call: (...args: T) => void;
  flush: (...args: T) => void;
  cancel: () => void;
}

/**
 * Leading + guaranteed trailing throttle for smooth real-time sliders and color pickers.
 * Fires immediately on the first call after cooldown, coalesces intermediate calls, and
 * always delivers the final value at the end of the interval (or immediately via `flush`).
 */
export function createTrailingThrottle<T extends unknown[]>(
  fn: (...args: T) => void,
  intervalMs: number
): TrailingThrottle<T> {
  let timer: ReturnType<typeof setTimeout> | null = null;
  let lastEmitAt = 0;
  let pendingArgs: T | null = null;

  function emit(args: T) {
    lastEmitAt = performance.now();
    pendingArgs = null;
    fn(...args);
  }

  return {
    call(...args: T) {
      const now = performance.now();
      const elapsed = now - lastEmitAt;
      if (elapsed >= intervalMs && timer === null) {
        emit(args);
        return;
      }
      pendingArgs = args;
      if (timer === null) {
        const delay = Math.max(0, intervalMs - elapsed);
        timer = setTimeout(() => {
          timer = null;
          if (pendingArgs !== null) {
            emit(pendingArgs);
          }
        }, delay);
      }
    },
    flush(...args: T) {
      if (timer !== null) {
        clearTimeout(timer);
        timer = null;
      }
      emit(args);
    },
    cancel() {
      if (timer !== null) {
        clearTimeout(timer);
        timer = null;
      }
      pendingArgs = null;
    },
  };
}
