// `react` entry point for the React builds: preact/compat + React 19 APIs it does not implement yet.
// Dependencies like react-router 8 import these hooks unconditionally.

export * from "preact/compat";
export { default } from "preact/compat";

/**
 * Preact has no transitions (`startTransition` runs synchronously), so an optimistic value would be
 * replaced by the committed one right away: always return the passthrough state.
 */
export function useOptimistic(passthrough, _reducer) {
  return [passthrough, () => {}];
}
