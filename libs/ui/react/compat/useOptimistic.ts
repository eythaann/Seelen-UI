import { useCallback, useRef, useState } from "preact/hooks";

/** An optimistic value, valid while the real (passthrough) state it was derived from is still current. */
export interface OptimisticEntry<S> {
  base: S;
  value: S;
}

export type OptimisticReducer<S, A> = (state: S, action: A) => S;

/**
 * React 19's `useOptimistic`, missing in `preact/compat`. Preact has no async transitions to tie the
 * optimistic value to, so it is shown until the real state changes (the update it anticipated landing),
 * which is when React would drop it too.
 */
export function useOptimistic<S, A = S>(
  passthrough: S,
  reducer?: OptimisticReducer<S, A>,
): [S, (action: A) => void] {
  // A ref, not state: a stale entry must be dropped during the render that sees the real state change,
  // or it would show again if the real state later went back to the same value.
  const entry = useRef<OptimisticEntry<S> | null>(null);
  const [, rerender] = useState(0);
  const latest = useRef({ passthrough, reducer });
  latest.current = { passthrough, reducer };
  entry.current = settleOptimistic(entry.current, passthrough);

  const addOptimistic = useCallback((action: A) => {
    entry.current = applyOptimistic(entry.current, latest.current.passthrough, action, latest.current.reducer);
    rerender((n) => n + 1);
  }, []);

  return [resolveOptimistic(entry.current, passthrough), addOptimistic];
}

/** Drops the optimistic entry for good once the real state it was based on is no longer current. */
export function settleOptimistic<S>(entry: OptimisticEntry<S> | null, passthrough: S): OptimisticEntry<S> | null {
  return entry !== null && Object.is(entry.base, passthrough) ? entry : null;
}

/** The value to show: the optimistic one while based on the current real state, else the real state. */
export function resolveOptimistic<S>(entry: OptimisticEntry<S> | null, passthrough: S): S {
  return entry !== null && Object.is(entry.base, passthrough) ? entry.value : passthrough;
}

/**
 * Applies an optimistic action on top of what is currently shown. Without a reducer the action is the new
 * value, or an updater function of the current one (as React does).
 */
export function applyOptimistic<S, A>(
  entry: OptimisticEntry<S> | null,
  passthrough: S,
  action: A,
  reducer?: OptimisticReducer<S, A>,
): OptimisticEntry<S> {
  const current = resolveOptimistic(entry, passthrough);
  let value: S;
  if (reducer) {
    value = reducer(current, action);
  } else if (typeof action === "function") {
    value = (action as (state: S) => S)(current);
  } else {
    value = action as unknown as S;
  }
  return { base: passthrough, value };
}
