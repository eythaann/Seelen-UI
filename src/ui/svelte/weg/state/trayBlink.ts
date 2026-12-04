import type { SysTrayIcon, UserAppWindow } from "@seelen-ui/lib/types";
import type { AppOrFileWegItem } from "../types.ts";

export function matchBlinkingTrayIcon<T extends Pick<SysTrayIcon, "isBlinking" | "executablePath">>(
  item: Pick<AppOrFileWegItem, "path" | "relaunch">,
  windows: Pick<UserAppWindow, "process">[],
  icons: readonly T[],
): T | null {
  const candidates = new Set<string>();
  const addPath = (path?: string | null) => {
    const normalized = path?.trim().toLowerCase();
    if (normalized) {
      candidates.add(normalized);
    }
  };
  addPath(item.path);
  addPath(item.relaunch?.command);
  for (const win of windows) {
    addPath(win.process.path);
  }
  if (candidates.size === 0) {
    return null;
  }
  return (
    icons.find(
      (icon) => icon.isBlinking && candidates.has(icon.executablePath.trim().toLowerCase()),
    ) ?? null
  );
}
