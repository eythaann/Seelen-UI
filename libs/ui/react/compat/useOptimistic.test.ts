import assert from "node:assert/strict";
import { test } from "node:test";
import { applyOptimistic, resolveOptimistic, settleOptimistic } from "./useOptimistic.ts";

test("shows the real state when there is no optimistic value", () => {
  assert.equal(resolveOptimistic(null, 1), 1);
});

test("shows the optimistic value while the real state did not change", () => {
  const entry = applyOptimistic(null, 1, 5);
  assert.equal(resolveOptimistic(entry, 1), 5);
});

test("drops the optimistic value once the real state changes", () => {
  const entry = applyOptimistic(null, 1, 5);
  assert.equal(resolveOptimistic(entry, 2), 2);
});

test("compares the real state by identity, not by content", () => {
  const real = { count: 1 };
  const entry = applyOptimistic(null, real, { count: 5 });
  assert.deepEqual(resolveOptimistic(entry, real), { count: 5 });
  assert.deepEqual(resolveOptimistic(entry, { count: 1 }), { count: 1 });
});

test("applies an updater function to the current value without a reducer", () => {
  const entry = applyOptimistic<number, (n: number) => number>(null, 1, (n) => n + 10);
  assert.equal(resolveOptimistic(entry, 1), 11);
});

test("stacks actions on top of the previous optimistic value", () => {
  const add = (state: number[], item: number) => [...state, item];
  const real = [1];
  const first = applyOptimistic(null, real, 2, add);
  const second = applyOptimistic(first, real, 3, add);
  assert.deepEqual(resolveOptimistic(second, real), [1, 2, 3]);
});

test("starts again from the real state once it changed", () => {
  const add = (state: number[], item: number) => [...state, item];
  const stale = applyOptimistic(null, [1], 2, add);
  const fresh = applyOptimistic(stale, [1, 2], 3, add);
  assert.deepEqual(resolveOptimistic(fresh, fresh.base), [1, 2, 3]);
});

test("keeps the optimistic entry while the real state did not change", () => {
  const entry = applyOptimistic(null, 0, 5);
  assert.equal(settleOptimistic(entry, 0), entry);
});

test("does not bring back an old optimistic value when the real state returns to its base", () => {
  // real state 0 -> optimistic 5 -> real 2 -> real 0 again: shows 0, not the stale 5
  let entry = settleOptimistic(applyOptimistic(null, 0, 5), 0);
  entry = settleOptimistic(entry, 2);
  assert.equal(entry, null);
  entry = settleOptimistic(entry, 0);
  assert.equal(resolveOptimistic(entry, 0), 0);
});
