import { deepEqual, equal } from "node:assert/strict";
import { test } from "node:test";
import type { FavPinnedItem } from "./mod.svelte.ts";
import { removeStalePins } from "./stalePins.ts";

const isValid = (id: string) => !id.startsWith("gone");
const app = (itemId: string): FavPinnedItem => ({ type: "app", itemId });
const folder = (...itemIds: string[]): FavPinnedItem => ({ type: "folder", itemId: "folder", name: "Dev", itemIds });

test("removeStalePins returns the same array when every pin is valid", () => {
  const pinned = [app("a"), folder("b", "c")];
  equal(removeStalePins(pinned, isValid), pinned);
});

test("removeStalePins removes a stale app", () => {
  deepEqual(removeStalePins([app("a"), app("gone"), app("b")], isValid), [app("a"), app("b")]);
});

test("removeStalePins removes a stale app inside a folder keeping the order", () => {
  deepEqual(removeStalePins([folder("a", "gone", "b"), app("c")], isValid), [folder("a", "b"), app("c")]);
});

test("removeStalePins replaces a folder left with one app by that app", () => {
  deepEqual(removeStalePins([app("a"), folder("gone", "b"), app("c")], isValid), [app("a"), app("b"), app("c")]);
});

test("removeStalePins removes a folder left empty", () => {
  deepEqual(removeStalePins([folder("gone1", "gone2"), app("a")], isValid), [app("a")]);
});
