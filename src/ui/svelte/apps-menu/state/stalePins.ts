import type { FavPinnedItem } from "./mod.svelte.ts";

/**
 * Drops the pinned entries whose app no longer exists, also inside folders.
 *
 * A folder left with a single app is replaced by that app, and an empty one is removed. Returns the
 * same array when nothing changed, so callers can skip persisting it.
 */
export function removeStalePins(pinned: FavPinnedItem[], isValid: (itemId: string) => boolean): FavPinnedItem[] {
  let changed = false;

  const result = pinned.flatMap((pin): FavPinnedItem[] => {
    if (pin.type === "app") {
      if (isValid(pin.itemId)) return [pin];
      changed = true;
      return [];
    }

    const itemIds = pin.itemIds.filter(isValid);
    if (itemIds.length >= 2 && itemIds.length === pin.itemIds.length) {
      return [pin];
    }

    changed = true;
    if (itemIds.length >= 2) return [{ ...pin, itemIds }];
    return itemIds.map((itemId) => ({ type: "app", itemId }));
  });

  return changed ? result : pinned;
}
