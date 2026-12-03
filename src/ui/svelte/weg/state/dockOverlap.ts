import { type Rect, WegOverlapCheck, type WindowIdentity } from "@seelen-ui/lib/types";

interface OverlapCandidate {
  id: WindowIdentity;
  monitor: string;
  isIconic: boolean;
  rect: Rect | null;
}

function overlapsHitbox(hitbox: Rect, w: OverlapCandidate, monitorId: string | null | undefined): boolean {
  if (w.monitor !== monitorId || w.isIconic || !w.rect) return false;
  const b = w.rect;
  return !(hitbox.right <= b.left || hitbox.left >= b.right || hitbox.bottom <= b.top || hitbox.top >= b.bottom);
}

/** Whether the dock hitbox on `monitorId` is overlapped, according to the chosen `check` mode. */
export function isDockOverlapped(
  check: WegOverlapCheck,
  hitbox: Rect,
  monitorId: string | null | undefined,
  interactables: OverlapCandidate[],
  foregroundId: WindowIdentity,
): boolean {
  if (check === WegOverlapCheck.FocusedWindow) {
    const focused = interactables.find((w) => w.id === foregroundId);
    return !!focused && overlapsHitbox(hitbox, focused, monitorId);
  }

  // If foreground is not in interactable windows, return false directly, this handled start menu or desktop focus cases.
  if (check !== WegOverlapCheck.AnyWindowIgnoringFocus && !interactables.some((w) => w.id === foregroundId)) {
    return false;
  }

  return interactables.some((w) => overlapsHitbox(hitbox, w, monitorId));
}
