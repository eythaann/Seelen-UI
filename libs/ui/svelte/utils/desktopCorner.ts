import type { Settings, WidgetId } from "@seelen-ui/lib/types";

export function desktopCorners(settings: Pick<Settings, "byWidget" | "monitorsV3">, monitorId: string) {
  const toolbar = settings.byWidget["@seelen/fancy-toolbar"];
  const dock = settings.byWidget["@seelen/weg"];
  const local = settings.monitorsV3[monitorId]?.byWidget;

  // Only bottom and right dock webviews reach this pixel. Otherwise keep the toolbar button.
  const position = toolbar.showDesktopPosition;
  const bottom = (position === "BottomRight" || position === "Both") &&
    toolbar.enabled && toolbar.position === "Top" &&
    local?.["@seelen/fancy-toolbar" as WidgetId]?.enabled !== false && dock.enabled &&
    local?.["@seelen/weg" as WidgetId]?.enabled !== false && (dock.position === "Bottom" || dock.position === "Right");
  const top = position !== "Disabled" && (position !== "BottomRight" || !bottom);
  return { top, bottom };
}
