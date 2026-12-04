import type { UserAppWindow } from "@seelen-ui/lib/types";

/**
 * Returns whether clicking a multi-window dock item should cycle its windows
 * (`true`) or open the window preview popup (`false`).
 *
 * Bare click shows the preview when `@seelen/weg-preview` is enabled, `Ctrl+Click`
 * always cycles windows (matching the Windows taskbar), and bare click falls back
 * to cycling when `@seelen/weg-preview` is disabled.
 */
export function shouldCycleWindowsOnClick(ctrlKey: boolean, previewEnabled: boolean): boolean {
  return ctrlKey || !previewEnabled;
}

/**
 * Chooses which open window of a dock item to focus next when cycling.
 *
 * Checks `rapidLastCycledId` first so rapid clicks keep advancing even while the OS
 * foreground event lags on the previous window, then falls back to `activeId` (wrapping
 * in dock order). When neither matches an open window, picks the most recently
 * foregrounded window so clicking an unfocused app returns to its last active window.
 */
export function pickNextWindowToFocus<T extends Pick<UserAppWindow, "id" | "lastForegroundAt">>(
  windows: readonly T[],
  activeId: string | null | undefined,
  rapidLastCycledId?: string | null,
): T | null {
  if (windows.length === 0) return null;
  if (windows.length === 1) return windows[0]!;

  for (const currentId of [rapidLastCycledId, activeId]) {
    if (!currentId) continue;
    const idx = windows.findIndex((w) => w.id === currentId);
    if (idx !== -1) {
      return windows[(idx + 1) % windows.length]!;
    }
  }

  let best = windows[0]!;
  for (let i = 1; i < windows.length; i++) {
    const candidate = windows[i]!;
    if (candidate.lastForegroundAt > best.lastForegroundAt) {
      best = candidate;
    }
  }
  return best;
}
