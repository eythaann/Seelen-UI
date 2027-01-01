import assert from "node:assert/strict";
import { test } from "node:test";
import { createContextMenuDismissController } from "./contextMenuDismiss.ts";

test("dismisses active menu once and clears state", () => {
  const dismissed: string[] = [];
  const controller = createContextMenuDismissController((id) => dismissed.push(id));

  assert.equal(controller.dismiss(), false);
  controller.markOpened("menu-1");
  assert.equal(controller.isOpen(), true);
  assert.equal(controller.dismiss(), true);
  assert.equal(controller.isOpen(), false);
  assert.equal(controller.dismiss(), false);
  assert.deepEqual(dismissed, ["menu-1"]);
});

test("opening a different menu instance dismisses the previous one", () => {
  const dismissed: string[] = [];
  const controller = createContextMenuDismissController((id) => dismissed.push(id));

  controller.markOpened("item-menu");
  controller.markOpened("folder-menu");
  assert.deepEqual(dismissed, ["item-menu"]);
  assert.equal(controller.dismiss(), true);
  assert.deepEqual(dismissed, ["item-menu", "folder-menu"]);
});

test("right-click dismisses on empty space while leaving item triggers alone", () => {
  const dismissed: string[] = [];
  const controller = createContextMenuDismissController((id) => dismissed.push(id));

  controller.markOpened("menu-1");
  assert.equal(controller.handlePointerDown(2, true), false);
  assert.equal(controller.isOpen(), true);
  assert.equal(controller.handlePointerDown(2, false), true);
  assert.equal(controller.isOpen(), false);
  assert.deepEqual(dismissed, ["menu-1"]);

  controller.markOpened("menu-2");
  assert.equal(controller.handlePointerDown(0, true), true);
  assert.equal(controller.isOpen(), false);
  assert.deepEqual(dismissed, ["menu-1", "menu-2"]);
});

test("Escape consumes the key to close only the open context menu", () => {
  const dismissed: string[] = [];
  const controller = createContextMenuDismissController((id) => dismissed.push(id));

  assert.equal(controller.handleEscape(), false);
  controller.markOpened("menu-1");
  assert.equal(controller.handleEscape(), true);
  assert.equal(controller.handleEscape(), false);
  assert.deepEqual(dismissed, ["menu-1"]);
});

test("markClosed ignores stale tokens and mismatched instance ids", () => {
  const dismissed: string[] = [];
  const controller = createContextMenuDismissController((id) => dismissed.push(id));

  const firstToken = controller.markOpened("menu-1");
  controller.markClosed("other");
  assert.equal(controller.isOpen(), true);
  const secondToken = controller.markOpened("menu-1");
  controller.markClosed("menu-1", firstToken);
  assert.equal(controller.isOpen(), true);
  controller.markClosed("menu-1", secondToken);
  assert.equal(controller.isOpen(), false);
  assert.deepEqual(dismissed, []);
});
