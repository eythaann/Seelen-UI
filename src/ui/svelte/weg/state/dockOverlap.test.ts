import assert from "node:assert/strict";
import { test } from "node:test";
import { type Rect, WegOverlapCheck } from "@seelen-ui/lib/types";
import { isDockOverlapped } from "./dockOverlap.ts";

const hitbox: Rect = { left: 0, top: 900, right: 1000, bottom: 1000 };
const rect = (top: number, bottom: number): Rect => ({ left: 0, top, right: 1000, bottom });

const maximized = { id: "1", monitor: "m1", isIconic: false, rect: rect(0, 1000) };
const small = { id: "2", monitor: "m1", isIconic: false, rect: rect(0, 500) };
const otherMonitor = { id: "3", monitor: "m2", isIconic: false, rect: rect(0, 1000) };
const minimized = { id: "4", monitor: "m1", isIconic: true, rect: rect(0, 1000) };

const check = (mode: WegOverlapCheck, windows: (typeof maximized)[], foreground: string) =>
  isDockOverlapped(mode, hitbox, "m1", windows, foreground);

test("AnyWindow: overlapping window counts while an interactable has focus", () => {
  assert.equal(check(WegOverlapCheck.AnyWindow, [maximized, small], "2"), true);
});

test("AnyWindow: foreground outside interactables (desktop, Start) never overlaps", () => {
  assert.equal(check(WegOverlapCheck.AnyWindow, [maximized], "desktop"), false);
});

test("AnyWindowIgnoringFocus: overlapping window counts whatever has focus", () => {
  assert.equal(check(WegOverlapCheck.AnyWindowIgnoringFocus, [maximized], "desktop"), true);
  assert.equal(check(WegOverlapCheck.AnyWindowIgnoringFocus, [small], "desktop"), false);
});

test("FocusedWindow: only the foreground window counts", () => {
  assert.equal(check(WegOverlapCheck.FocusedWindow, [maximized, small], "2"), false);
  assert.equal(check(WegOverlapCheck.FocusedWindow, [maximized, small], "1"), true);
  assert.equal(check(WegOverlapCheck.FocusedWindow, [maximized], "desktop"), false);
});

test("windows on other monitors or minimized never count", () => {
  for (const mode of Object.values(WegOverlapCheck)) {
    assert.equal(check(mode, [otherMonitor, minimized], otherMonitor.id), false);
    assert.equal(check(mode, [otherMonitor, minimized], minimized.id), false);
  }
});
