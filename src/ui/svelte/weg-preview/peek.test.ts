import assert from "node:assert/strict";
import { test } from "node:test";
import { PEEK_DWELL_MS, PeekController } from "./peek.ts";

function fakeTimers() {
  let next = 0;
  const pending = new Map<number, { cb: () => void; ms: number }>();
  return {
    pending,
    set(cb: () => void, ms: number) {
      pending.set(++next, { cb, ms });
      return next;
    },
    clear(handle: unknown) {
      pending.delete(handle as number);
    },
    fireAll() {
      while (pending.size) {
        const [handle, { cb }] = pending.entries().next().value!;
        pending.delete(handle);
        cb();
      }
    },
  };
}

function setup() {
  const calls: (string | null)[] = [];
  const timers = fakeTimers();
  const peek = new PeekController((id) => calls.push(id), timers);
  return { calls, timers, peek };
}

test("enter peeks after the dwell", () => {
  const { calls, timers, peek } = setup();
  peek.enter("a");
  assert.deepEqual(calls, []);
  assert.deepEqual([...timers.pending.values()].map((t) => t.ms), [PEEK_DWELL_MS]);
  assert.equal(PEEK_DWELL_MS, 400);
  timers.fireAll();
  assert.deepEqual(calls, ["a"]);
  assert.equal(peek.active, "a");
});

test("leave before the dwell never peeks", () => {
  const { calls, timers, peek } = setup();
  peek.enter("a");
  peek.leave("a");
  timers.fireAll();
  assert.deepEqual(calls, []);
  assert.equal(peek.active, null);
});

test("switching while peeking is instant", () => {
  const { calls, timers, peek } = setup();
  peek.enter("a");
  timers.fireAll();
  peek.leave("a");
  peek.enter("b");
  assert.deepEqual(calls, ["a", "b"]);
  timers.fireAll();
  assert.deepEqual(calls, ["a", "b"]);
  assert.equal(peek.active, "b");
});

test("leave while peeking ends the peek", () => {
  const { calls, timers, peek } = setup();
  peek.enter("a");
  timers.fireAll();
  peek.leave("a");
  timers.fireAll();
  assert.deepEqual(calls, ["a", null]);
  assert.equal(peek.active, null);
});

test("end only un-peeks an active peek", () => {
  const { calls, timers, peek } = setup();
  peek.end();
  assert.deepEqual(calls, []);
  peek.enter("a");
  timers.fireAll();
  peek.end();
  assert.deepEqual(calls, ["a", null]);
  assert.equal(peek.active, null);
});

test("end cancels a pending dwell", () => {
  const { calls, timers, peek } = setup();
  peek.enter("a");
  peek.end();
  timers.fireAll();
  assert.deepEqual(calls, []);
});

test("stale leave of another card is ignored", () => {
  const { calls, timers, peek } = setup();
  peek.enter("a");
  timers.fireAll();
  peek.leave("b");
  timers.fireAll();
  assert.equal(peek.active, "a");
  assert.deepEqual(calls, ["a"]);
});
