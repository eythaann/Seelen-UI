import assert from "node:assert/strict";
import { test } from "node:test";
import { setImmediate } from "node:timers/promises";
import { inOrder, PEEK_DWELL_MS, PEEK_LEAVE_MS, PeekController } from "./peek.ts";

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

function setup(canPeek: () => boolean = () => true) {
  const calls: (string | null)[] = [];
  const timers = fakeTimers();
  const peek = new PeekController((id) => calls.push(id), timers, canPeek);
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
  assert.equal(PEEK_LEAVE_MS, 300);
  assert.deepEqual([...timers.pending.values()].map((t) => t.ms), [PEEK_LEAVE_MS]);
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

test("enter while peeking is not allowed never peeks", () => {
  const { calls, timers, peek } = setup(() => false);
  peek.enter("a");
  timers.fireAll();
  assert.deepEqual(calls, []);
  assert.equal(peek.active, null);
});

test("a dwell that ends after peeking stopped being allowed does not peek", () => {
  let allowed = true;
  const { calls, timers, peek } = setup(() => allowed);
  peek.enter("a");
  allowed = false;
  timers.fireAll();
  assert.deepEqual(calls, []);
  assert.equal(peek.active, null);
});

test("inOrder starts each call only after the previous one settled", async () => {
  const started: string[] = [];
  const pending: (() => void)[] = [];
  const run = inOrder((id: string) => {
    started.push(id);
    return new Promise<void>((resolve, reject) => pending.push(id === "a" ? () => reject(new Error("x")) : resolve));
  }, () => {});
  run("a");
  run("b");
  await setImmediate();
  assert.deepEqual(started, ["a"]);
  pending.shift()!();
  await setImmediate();
  assert.deepEqual(started, ["a", "b"]);
});

test("re-entering the peeked thumbnail sends the peek again", () => {
  // the backend may have ended it meanwhile (cursor briefly left the popup)
  const { calls, timers, peek } = setup();
  peek.enter("a");
  timers.fireAll();
  peek.leave("a");
  peek.enter("a");
  assert.deepEqual(calls, ["a", "a"]);
  assert.equal(peek.active, "a");
  assert.equal(timers.pending.size, 0);
});
