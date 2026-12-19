import assert from "node:assert/strict";
import { test } from "node:test";
import type { Settings } from "@seelen-ui/lib/types";
import { desktopCorners } from "./desktopCorner.ts";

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
