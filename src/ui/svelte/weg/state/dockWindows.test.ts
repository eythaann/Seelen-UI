import assert from "node:assert/strict";
import { test } from "node:test";
import { type VirtualDesktops, WegTemporalItemsVisibility } from "@seelen-ui/lib/types";
import { getWindowsForItem, selectDockWindows } from "./dockWindows.ts";

function workspace(id: string, windows: string[]) {
  return { id, name: null, icon: null, wallpaper: null, windows };
}

// monitor-a shows ws-a1 (window 1) and hides ws-a2 (window 2)
// monitor-b shows ws-b1 (window 3) and hides ws-b2 (window 4)
const vd = {
  monitors: {
    "monitor-a": {
      workspaces: [[workspace("ws-a1", ["1"]), workspace("ws-a2", ["2"])]],
      active_workspace: "ws-a1",
    },
    "monitor-b": {
      workspaces: [[workspace("ws-b1", ["3"]), workspace("ws-b2", ["4"])]],
      active_workspace: "ws-b1",
    },
  },
  pinned: [],
  switching: false,
} as unknown as VirtualDesktops;

const windows = [
  { id: "1", monitor: "monitor-a" },
  { id: "2", monitor: "monitor-a" },
  { id: "3", monitor: "monitor-b" },
  { id: "4", monitor: "monitor-b" },
];

const ids = (list: { id: string }[]) => list.map((w) => w.id);

test("All shows every window", () => {
  const result = selectDockWindows(windows, WegTemporalItemsVisibility.All, "monitor-a", vd);
  assert.deepEqual(ids(result), ["1", "2", "3", "4"]);
});

test("OnMonitor shows only the windows on the dock's monitor, on any workspace", () => {
  const result = selectDockWindows(windows, WegTemporalItemsVisibility.OnMonitor, "monitor-a", vd);
  assert.deepEqual(ids(result), ["1", "2"]);
});

test("OnWorkspace shows only the active workspace of the dock's monitor", () => {
  const onA = selectDockWindows(windows, WegTemporalItemsVisibility.OnWorkspace, "monitor-a", vd);
  const onB = selectDockWindows(windows, WegTemporalItemsVisibility.OnWorkspace, "monitor-b", vd);
  assert.deepEqual(ids(onA), ["1"]);
  assert.deepEqual(ids(onB), ["3"]);
});

test("OnWorkspace follows a workspace switch", () => {
  const switched = structuredClone(vd);
  switched.monitors["monitor-a"]!.active_workspace = "ws-a2";

  const result = selectDockWindows(windows, WegTemporalItemsVisibility.OnWorkspace, "monitor-a", switched);
  assert.deepEqual(ids(result), ["2"]);
});

test("OnWorkspace keeps pinned windows of the dock's monitor only", () => {
  const pinned = { ...vd, pinned: ["2", "4"] };

  const result = selectDockWindows(windows, WegTemporalItemsVisibility.OnWorkspace, "monitor-a", pinned);
  assert.deepEqual(ids(result), ["1", "2"]);
});

const EXPLORER = String.raw`C:\Windows\explorer.exe`;
const folder = { id: "folder", umid: null, process: { path: EXPLORER } };
const runDialog = {
  id: "run",
  umid: "Microsoft.Windows.Shell.RunDialog",
  process: { path: EXPLORER },
};

test("a window with umid only belongs to the item with that umid", () => {
  const byPath = { umid: null, path: EXPLORER, relaunch: null };
  const byUmid = { umid: runDialog.umid, path: EXPLORER, relaunch: null };
  assert.deepEqual(ids(getWindowsForItem(byPath, [folder, runDialog])), ["folder"]);
  assert.deepEqual(ids(getWindowsForItem(byUmid, [folder, runDialog])), ["run"]);
});

test("an item with umid does not take by its path the windows without umid", () => {
  const item = { umid: runDialog.umid, path: EXPLORER, relaunch: null };
  assert.deepEqual(getWindowsForItem(item, [folder]), []);
});

test("an item with umid takes the windows without umid of its relaunch command", () => {
  const item = {
    umid: "Microsoft.Windows.Explorer",
    path: String.raw`C:\Pinned\File Explorer.lnk`,
    relaunch: { command: String.raw`C:\WINDOWS\explorer.exe`, args: null, workingDir: null, icon: null },
  };
  assert.deepEqual(ids(getWindowsForItem(item, [folder, runDialog])), ["folder"]);
});
