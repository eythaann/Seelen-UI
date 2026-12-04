import { type VirtualDesktops, WegTemporalItemsVisibility, type WindowIdentity } from "@seelen-ui/lib/types";
import { windowsOnActiveWorkspaces } from "libs/ui/svelte/utils/workspaceFilter.ts";

/** Windows that belong to a dock placed on `monitorId`, honoring the temporal items visibility setting. */
export function selectDockWindows<W extends { id: WindowIdentity; monitor: string; isElevationPrompt?: boolean }>(
  windows: W[],
  visibility: WegTemporalItemsVisibility,
  monitorId: string | null | undefined,
  virtualDesktops: VirtualDesktops,
): W[] {
  // the elevation prompt must be reachable from every dock
  const onMonitor = (w: W) => w.monitor === monitorId || !!w.isElevationPrompt;
  switch (visibility) {
    case WegTemporalItemsVisibility.OnMonitor:
      return windows.filter(onMonitor);
    case WegTemporalItemsVisibility.OnWorkspace:
      // only the active workspace of the dock's own monitor
      return windowsOnActiveWorkspaces(windows.filter(onMonitor), virtualDesktops);
    default:
      return windows;
  }
}
