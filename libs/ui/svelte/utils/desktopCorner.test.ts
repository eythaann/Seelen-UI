import assert from "node:assert/strict";
import { test } from "node:test";
import type { Settings } from "@seelen-ui/lib/types";
import { desktopCornerEdgePoint, desktopCorners } from "./desktopCorner.ts";

function config(mode?: string, position = "Bottom", enabled = true) {
  return {
    byWidget: {
      "@seelen/fancy-toolbar": { enabled: true, position: "Top", showDesktopPosition: mode },
      "@seelen/weg": { enabled, position },
    },
    monitorsV3: {
      secondary: { byWidget: { "@seelen/weg": { enabled: false } } },
      disabled: { byWidget: { "@seelen/fancy-toolbar": { enabled: false } } },
    },
  } as unknown as Settings;
}

test("desktop corner visibility for existing settings and all four choices", () => {
  for (const [mode, top, bottom] of [
    [undefined, true, false],
    ["TopRight", true, false],
    ["BottomRight", false, true],
    ["Both", true, true],
    ["Disabled", false, false],
  ] as const) {
    assert.deepEqual(desktopCorners(config(mode), "main"), { top, bottom });
  }
});

test("preserve an available action when the dock cannot reach this monitor's corner", () => {
  const fallback = { top: true, bottom: false };
  for (const mode of ["BottomRight", "Both"]) {
    assert.equal(desktopCorners(config(mode, "Right"), "main").bottom, true);
    assert.deepEqual(desktopCorners(config(mode, "Top"), "main"), fallback);
    assert.deepEqual(desktopCorners(config(mode, "Left"), "main"), fallback);
    assert.deepEqual(desktopCorners(config(mode, "Bottom", false), "main"), fallback);
    assert.deepEqual(desktopCorners(config(mode), "secondary"), fallback);
    assert.equal(desktopCorners(config(mode), "disabled").bottom, false);
  }
  assert.deepEqual(desktopCorners(config("Disabled"), "secondary"), { top: false, bottom: false });
});

test("fractional-DPI corner recovery is limited to an outer pixel", () => {
  for (const scale of [1, 1.25, 1.5]) {
    const width = 100;
    const height = 40;
    const x = (width * scale - 1) / scale;
    const y = (height * scale - 1) / scale;
    assert.deepEqual(desktopCornerEdgePoint(x, y, width, height), [99, 39]);
  }
  assert.deepEqual(desktopCornerEdgePoint(99.6, 24, 100, 40), [99, 24]);
  assert.equal(desktopCornerEdgePoint(95, 35, 100, 40), null);
  assert.equal(desktopCornerEdgePoint(102, 39, 100, 40), null);
  assert.equal(desktopCornerEdgePoint(99, -1, 100, 40), null);
});
