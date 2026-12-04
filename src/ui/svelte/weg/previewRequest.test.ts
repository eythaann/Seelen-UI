import assert from "node:assert/strict";
import { test } from "node:test";
import { PreviewRequestTracker } from "./previewRequest.ts";

function deferred<T = void>() {
  let resolve!: (value: T | PromiseLike<T>) => void;
  let reject!: (reason?: unknown) => void;
  const promise = new Promise<T>((res, rej) => {
    resolve = res;
    reject = rej;
  });
  return { promise, resolve, reject };
}

test("dismiss invalidates an in-progress pre-IPC trigger attempt", () => {
  let dismissCalls = 0;
  const tracker = new PreviewRequestTracker(() => {
    dismissCalls++;
    return Promise.resolve();
  });

  const token = tracker.beginTrigger();
  assert.equal(tracker.isCurrent(token), true);

  tracker.dismiss();
  assert.equal(tracker.isCurrent(token), false);
  assert.equal(dismissCalls, 1);
});

test("newer trigger supersedes an older pre-IPC trigger attempt", () => {
  const tracker = new PreviewRequestTracker(() => Promise.resolve());

  const first = tracker.beginTrigger();
  const second = tracker.beginTrigger();
  assert.equal(tracker.isCurrent(first), false);
  assert.equal(tracker.isCurrent(second), true);
});

test("dismiss sends a follow-up dismiss after an in-flight trigger IPC settles", async () => {
  let dismissCalls = 0;
  const tracker = new PreviewRequestTracker(() => {
    dismissCalls++;
    return Promise.resolve();
  });

  const ipc = deferred<void>();
  tracker.beginTrigger();
  const tracked = tracker.trackTrigger(ipc.promise);

  tracker.dismiss();
  assert.equal(dismissCalls, 1);

  ipc.resolve();
  await tracked;
  // Let the follow-up Promise.allSettled continuation run.
  await Promise.resolve();
  assert.equal(dismissCalls, 2);
});

test("dismiss still sends a follow-up dismiss if the in-flight trigger IPC rejects", async () => {
  let dismissCalls = 0;
  const tracker = new PreviewRequestTracker(() => {
    dismissCalls++;
    return Promise.resolve();
  });

  const ipc = deferred<void>();
  tracker.beginTrigger();
  const tracked = tracker.trackTrigger(ipc.promise);

  tracker.dismiss();
  assert.equal(dismissCalls, 1);

  ipc.reject(new Error("boom"));
  await assert.rejects(tracked, /boom/);
  await Promise.resolve();
  assert.equal(dismissCalls, 2);
});

test("a newer trigger started after dismiss suppresses the stale follow-up dismiss", async () => {
  let dismissCalls = 0;
  const tracker = new PreviewRequestTracker(() => {
    dismissCalls++;
    return Promise.resolve();
  });

  const firstIpc = deferred<void>();
  tracker.beginTrigger();
  const trackedFirst = tracker.trackTrigger(firstIpc.promise);

  tracker.dismiss();
  assert.equal(dismissCalls, 1);

  const secondToken = tracker.beginTrigger();
  assert.equal(tracker.isCurrent(secondToken), true);

  firstIpc.resolve();
  await trackedFirst;
  await Promise.resolve();
  assert.equal(dismissCalls, 1);
});

test("dismiss waits for all overlapping in-flight trigger IPCs before follow-up dismiss", async () => {
  let dismissCalls = 0;
  const tracker = new PreviewRequestTracker(() => {
    dismissCalls++;
    return Promise.resolve();
  });

  const ipc1 = deferred<void>();
  const ipc2 = deferred<void>();
  tracker.beginTrigger();
  const t1 = tracker.trackTrigger(ipc1.promise);
  tracker.beginTrigger();
  const t2 = tracker.trackTrigger(ipc2.promise);

  tracker.dismiss();
  assert.equal(dismissCalls, 1);

  ipc1.resolve();
  await t1;
  await Promise.resolve();
  assert.equal(dismissCalls, 1);

  ipc2.resolve();
  await t2;
  await Promise.resolve();
  assert.equal(dismissCalls, 2);
});
