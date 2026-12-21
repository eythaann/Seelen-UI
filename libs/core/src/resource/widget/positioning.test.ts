import { deepEqual } from "node:assert/strict";
import { test } from "node:test";
import { Alignment, type PhysicalMonitor } from "@seelen-ui/types";
import { adjustPositionByPlacement, fitIntoMonitor, monitors } from "./positioning.ts";

// secondary monitor on the left, primary on the right
const secondary = { id: "secondary", isPrimary: false, rect: { left: -1920, top: 0, right: 0, bottom: 1080 } };
const primary = { id: "primary", isPrimary: true, rect: { left: 0, top: 0, right: 1920, bottom: 1080 } };

const size = { width: 400, height: 600 };

monitors.value = [secondary, primary] as PhysicalMonitor[];

test("a centered popup stays on the monitor of its anchor", () => {
  const originX = Alignment.Center;
  const originY = Alignment.Start;
  deepEqual(
    adjustPositionByPlacement({ frame: { x: 60, y: 40, ...size }, originX, originY }),
    { x: 0, y: 40, ...size },
  );
  deepEqual(
    adjustPositionByPlacement({ frame: { x: -1860, y: 40, ...size }, originX, originY }),
    { x: -1920, y: 40, ...size },
  );
  deepEqual(
    adjustPositionByPlacement({ frame: { x: -60, y: 40, ...size }, originX, originY }),
    { x: -400, y: 40, ...size },
  );
});

test("an end aligned popup anchored to the far edge stays on that monitor", () => {
  deepEqual(
    adjustPositionByPlacement({
      frame: { x: 0, y: 1080, ...size },
      originX: Alignment.End,
      originY: Alignment.End,
    }),
    { x: -400, y: 480, ...size },
  );
});

test("a popup that already fits is not moved", () => {
  deepEqual(
    adjustPositionByPlacement({ frame: { x: 960, y: 40, ...size }, originX: Alignment.Center }),
    { x: 760, y: 40, ...size },
  );
});

test("fitIntoMonitor uses the frame when there is no anchor, or it is out of all the monitors", () => {
  const frame = { x: -100, y: 40, ...size };
  deepEqual(fitIntoMonitor(frame), { x: -400, y: 40, ...size });
  deepEqual(fitIntoMonitor(frame, { x: 9999, y: 9999 }), { x: -400, y: 40, ...size });
  deepEqual(fitIntoMonitor(frame, { x: 10, y: 40 }), { x: 0, y: 40, ...size });
});
