// Target of the `react` alias of the React apps build (`scripts/build/builders/react.ts`): `preact/compat`
// plus the React APIs it lacks but dependencies import (e.g. `react-router` imports `useOptimistic`).
export * from "preact/compat";
export { default } from "preact/compat";
export { useOptimistic } from "./useOptimistic.ts";
