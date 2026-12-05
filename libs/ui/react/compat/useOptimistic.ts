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
  const [entry, setEntry] = useState<OptimisticEntry<S> | null>(null);
  const latest = useRef({ passthrough, reducer });
  latest.current = { passthrough, reducer };

  const addOptimistic = useCallback((action: A) => {
    setEntry((prev) => applyOptimistic(prev, latest.current.passthrough, action, latest.current.reducer));
  }, []);

  return [resolveOptimistic(entry, passthrough), addOptimistic];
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
