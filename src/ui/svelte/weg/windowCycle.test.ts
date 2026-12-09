import assert from "node:assert/strict";
import { test } from "node:test";
import { pickNextWindowToFocus, shouldCycleWindowsOnClick } from "./windowCycle.ts";

test("shouldCycleWindowsOnClick preserves preview on bare click when preview is enabled", () => {
  assert.equal(shouldCycleWindowsOnClick(false, true), false);
});

test("shouldCycleWindowsOnClick cycles on Ctrl+click when preview is enabled", () => {
  assert.equal(shouldCycleWindowsOnClick(true, true), true);
});

test("shouldCycleWindowsOnClick cycles on bare click and Ctrl+click when preview is disabled", () => {
  assert.equal(shouldCycleWindowsOnClick(false, false), true);
  assert.equal(shouldCycleWindowsOnClick(true, false), true);
});

test("pickNextWindowToFocus returns null for empty arrays and the sole window for single-window arrays", () => {
  assert.equal(pickNextWindowToFocus([], null), null);
  assert.equal(pickNextWindowToFocus([], "w1", "w1"), null);

  const single = [{ id: "w1", lastForegroundAt: 100 }];
  assert.equal(pickNextWindowToFocus(single, null), single[0]);
  assert.equal(pickNextWindowToFocus(single, "w1"), single[0]);
  assert.equal(pickNextWindowToFocus(single, "other", "w1"), single[0]);
});

test("pickNextWindowToFocus picks most recently foregrounded when app is unfocused", () => {
  const windows = [
    { id: "w1", lastForegroundAt: 100 },
    { id: "w2", lastForegroundAt: 500 },
    { id: "w3", lastForegroundAt: 300 },
  ];
  assert.equal(pickNextWindowToFocus(windows, "other")?.id, "w2");
  assert.equal(pickNextWindowToFocus(windows, null)?.id, "w2");
  assert.equal(pickNextWindowToFocus(windows, undefined)?.id, "w2");
});

test("pickNextWindowToFocus breaks equal lastForegroundAt ties in dock order", () => {
  const windows = [
    { id: "w1", lastForegroundAt: 0 },
    { id: "w2", lastForegroundAt: 0 },
    { id: "w3", lastForegroundAt: 0 },
  ];
  assert.equal(pickNextWindowToFocus(windows, null)?.id, "w1");
});

test("pickNextWindowToFocus cycles forward with wrap-around when focused", () => {
  const windows = [
    { id: "w1", lastForegroundAt: 100 },
    { id: "w2", lastForegroundAt: 500 },
    { id: "w3", lastForegroundAt: 300 },
  ];
  assert.equal(pickNextWindowToFocus(windows, "w1")?.id, "w2");
  assert.equal(pickNextWindowToFocus(windows, "w2")?.id, "w3");
  assert.equal(pickNextWindowToFocus(windows, "w3")?.id, "w1");
});

test("pickNextWindowToFocus uses rapidLastCycledId when OS focus lags, wraps around, and ignores stale windows", () => {
  const windows = [
    { id: "w1", lastForegroundAt: 100 },
    { id: "w2", lastForegroundAt: 500 },
    { id: "w3", lastForegroundAt: 300 },
  ];
  assert.equal(pickNextWindowToFocus(windows, "other", "w1")?.id, "w2");
  assert.equal(pickNextWindowToFocus(windows, null, "w3")?.id, "w1");
  assert.equal(pickNextWindowToFocus(windows, "other", "closed")?.id, "w2");
});

test("pickNextWindowToFocus prefers rapidLastCycledId over a lagging activeId", () => {
  const windows = [
    { id: "w1", lastForegroundAt: 100 },
    { id: "w2", lastForegroundAt: 500 },
    { id: "w3", lastForegroundAt: 300 },
  ];
  assert.equal(pickNextWindowToFocus(windows, "w1", "w2")?.id, "w3");
  assert.equal(pickNextWindowToFocus(windows, "w2", "w3")?.id, "w1");
});

test("pickNextWindowToFocus falls back to activeId when rapidLastCycledId is stale", () => {
  const windows = [
    { id: "w1", lastForegroundAt: 100 },
    { id: "w2", lastForegroundAt: 500 },
    { id: "w3", lastForegroundAt: 300 },
  ];
  assert.equal(pickNextWindowToFocus(windows, "w1", "closed")?.id, "w2");
  assert.equal(pickNextWindowToFocus(windows, "w3", "closed")?.id, "w1");
});
