import assert from "node:assert/strict";
import { test } from "node:test";
import { type TouchPrimaryQuery, watchTouchPrimary } from "./touchPrimary.ts";

function fakeMediaQuery(initialMatches: boolean): {
  query: TouchPrimaryQuery;
  emit: (matches: boolean) => void;
} {
  let listener: ((event: { matches: boolean }) => void) | null = null;
  return {
    query: {
      matches: initialMatches,
      addEventListener: (_type, cb) => {
        listener = cb;
      },
    },
    emit: (matches) => {
      listener?.({ matches });
    },
  };
}

test("prefers native injected false over broken WebView2 coarse-pointer media query", () => {
  let matchQueryCalled = false;
  const nativeListeners: Array<(value: boolean) => void> = [];
  const updates: boolean[] = [];

  const initial = watchTouchPrimary((next) => updates.push(next), {
    injected: false,
    matchHoverFine: () => {
      matchQueryCalled = true;
      return fakeMediaQuery(false).query;
    },
    listenNative: (cb) => {
      nativeListeners.push(cb);
    },
  });

  assert.equal(initial, false);
  assert.equal(matchQueryCalled, false);
  assert.equal(nativeListeners.length, 1);

  for (const cb of nativeListeners) {
    cb(true);
    cb(false);
  }
  assert.deepEqual(updates, [true, false]);
});

test("syncs live native value after subscribing without overwriting a newer event", async () => {
  const nativeListeners: Array<(value: boolean) => void> = [];
  const updates: boolean[] = [];
  let resolveFetch: (value: boolean) => void = () => {};
  const fetchPromise = new Promise<boolean>((resolve) => {
    resolveFetch = resolve;
  });

  const initial = watchTouchPrimary((next) => updates.push(next), {
    injected: true,
    listenNative: (cb) => {
      nativeListeners.push(cb);
    },
    fetchNative: () => fetchPromise,
  });

  assert.equal(initial, true);

  for (const cb of nativeListeners) {
    cb(false);
  }
  resolveFetch(true);
  await Promise.resolve();
  await Promise.resolve();
  assert.deepEqual(updates, [false]);
});

test("applies fetched native value when no event arrived during mount or reload", async () => {
  const updates: boolean[] = [];

  const initial = watchTouchPrimary((next) => updates.push(next), {
    injected: true,
    listenNative: () => {},
    fetchNative: () => Promise.resolve(false),
  });

  assert.equal(initial, true);
  await Promise.resolve();
  await Promise.resolve();
  assert.deepEqual(updates, [false]);
});

test("falls back to matchMedia when no native flag is injected", () => {
  const mq = fakeMediaQuery(true);
  const updates: boolean[] = [];

  const initial = watchTouchPrimary((next) => updates.push(next), {
    injected: undefined,
    matchHoverFine: () => mq.query,
  });

  assert.equal(initial, false);
  mq.emit(false);
  mq.emit(true);
  assert.deepEqual(updates, [true, false]);
});
