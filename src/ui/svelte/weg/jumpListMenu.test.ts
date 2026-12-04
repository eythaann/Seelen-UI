import assert from "node:assert/strict";
import { test } from "node:test";
import type { ContextMenu, JumpListEntry } from "@seelen-ui/lib/types";
import { AppContextMenuController } from "./jumpListMenu.ts";

function makeEntry(id: string, removable = true): JumpListEntry {
  return {
    id,
    title: `Title ${id}`,
    description: null,
    targetPath: `C:\\Work\\${id}.txt`,
    arguments: null,
    workingDir: null,
    iconPath: null,
    removable,
    source: {
      type: "Automatic",
      appId: "test-app",
      streamName: "1",
      entryPath: `C:\\Work\\${id}.txt`,
    },
  };
}

function makeMenu(identifier: string): ContextMenu {
  return { identifier, items: [] };
}

test("dock-wide request counter invalidates an older right-click from another dock item", () => {
  const controller = new AppContextMenuController();
  const seqA = controller.beginRequest();
  const seqB = controller.beginRequest();

  assert.equal(controller.isCurrentRequest(seqA), false);
  assert.equal(controller.isCurrentRequest(seqB), true);

  // Destroying item A must not cancel item B's active request.
  controller.cancelRequest(seqA);
  assert.equal(controller.isCurrentRequest(seqB), true);

  // Destroying item B cancels its own active request.
  controller.cancelRequest(seqB);
  assert.equal(controller.isCurrentRequest(seqB), false);
});

test("only dock-owned entry tokens resolve for launch and remove; forged payloads are rejected", () => {
  const controller = new AppContextMenuController();
  const removable = makeEntry("doc1", true);
  const task = makeEntry("task1", false);
  const entries = new Map<string, JumpListEntry>([
    ["tok-doc", removable],
    ["tok-task", task],
  ]);

  controller.beginRequest();
  controller.openMenu("menu-1", entries);

  // Forged JumpListEntry object injected via event payload must be rejected.
  assert.equal(controller.resolveLaunchEntry(makeEntry("evil")), null);
  assert.equal(controller.resolveLaunchEntry("unknown-token"), null);
  assert.equal(controller.resolveRemovableEntry(makeEntry("evil")), null);

  // Non-removable entries cannot be removed via jump_list_remove.
  assert.equal(controller.resolveRemovableEntry("tok-task"), null);
  assert.equal(controller.resolveRemovableEntry("tok-doc"), removable);

  // Valid launch token resolves once and clears entries to prevent replay after menu closes.
  assert.equal(controller.resolveLaunchEntry("tok-doc"), removable);
  assert.equal(controller.resolveLaunchEntry("tok-doc"), null);
  assert.equal(controller.resolveLaunchEntry("tok-task"), null);
});

test("Jump List update arriving before context-menu ready is buffered and flushed on ready", () => {
  const controller = new AppContextMenuController();
  controller.beginRequest();
  controller.openMenu("menu-1", new Map());

  const updated = makeMenu("menu-1");
  assert.equal(controller.queueOrSendUpdate("menu-1", updated), null);

  // Ready notification for an unrelated identifier is ignored.
  assert.equal(controller.onMenuReady("other-menu", "ctx-label"), null);

  // Ready notification for menu-1 flushes the buffered update directly to its label.
  assert.deepEqual(controller.onMenuReady("menu-1", "ctx-label"), {
    label: "ctx-label",
    menu: updated,
  });

  // Subsequent updates (e.g. after removing an item) dispatch immediately.
  const refreshed = makeMenu("menu-1");
  assert.deepEqual(controller.queueOrSendUpdate("menu-1", refreshed), {
    label: "ctx-label",
    menu: refreshed,
  });
});

test("starting a new request drops any buffered update from the previous menu", () => {
  const controller = new AppContextMenuController();
  controller.beginRequest();
  controller.openMenu("menu-1", new Map());
  controller.queueOrSendUpdate("menu-1", makeMenu("menu-1"));

  controller.beginRequest();
  assert.equal(controller.onMenuReady("menu-1", "ctx-label"), null);
  assert.equal(controller.queueOrSendUpdate("menu-1", makeMenu("menu-1")), null);
});
