import { type VirtualDesktops, WegTemporalItemsVisibility, type WindowIdentity } from "@seelen-ui/lib/types";
import { windowsOnActiveWorkspaces } from "libs/ui/svelte/utils/workspaceFilter.ts";
import type { AppOrFileWegItem } from "../types.ts";

/**
 * Windows grouped under a dock item. A window with a umid only belongs to the item with that
 * umid. A window without one is matched by the path of its process: against the relaunch
 * command of the item, or its path when the item has no umid. An item with a umid and no
 * relaunch command was created from a window that has that umid, and the process can own
 * other windows without it (e.g. the Run dialog and the folders of explorer.exe).
 *
 * on change of this function update src\background\widgets\weg\cli.rs too.
 */
export function getWindowsForItem<
  W extends { umid: string | null; process: { path: string | null } },
>(item: Pick<AppOrFileWegItem, "umid" | "path" | "relaunch">, windows: W[]): W[] {
  const itemCommand = item.relaunch?.command.toLowerCase();
  const itemPath = item.umid ? undefined : item.path.toLowerCase();

  return windows.filter((w) => {
    if (w.umid) {
      return item.umid === w.umid;
    }
    const winPath = w.process.path?.toLowerCase() ?? "";
    return winPath !== "" && (itemCommand === winPath || itemPath === winPath);
  });
}

/** Windows that belong to a dock placed on `monitorId`, honoring the temporal items visibility setting. */
export function selectDockWindows<W extends { id: WindowIdentity; monitor: string }>(
  windows: W[],
  visibility: WegTemporalItemsVisibility,
  monitorId: string | null | undefined,
  virtualDesktops: VirtualDesktops,
): W[] {
  switch (visibility) {
    case WegTemporalItemsVisibility.OnMonitor:
      return windows.filter((w) => w.monitor === monitorId);
    case WegTemporalItemsVisibility.OnWorkspace:
      // only the active workspace of the dock's own monitor
      return windowsOnActiveWorkspaces(
        windows.filter((w) => w.monitor === monitorId),
        virtualDesktops,
      );
    default:
      return windows;
  }
}
