import { Alignment, type Frame, type PhysicalMonitor } from "@seelen-ui/types";
import { invoke, subscribe } from "../../handlers/mod.ts";
import { SeelenCommand } from "../../handlers/commands.ts";
import { SeelenEvent } from "../../handlers/events.ts";

interface args {
  frame: Frame;
  originX?: Alignment | null;
  originY?: Alignment | null;
}

/** Only exported to be set by the tests, use `initMonitorsState` instead. */
export const monitors = {
  value: [] as PhysicalMonitor[],
};

export async function initMonitorsState(): Promise<void> {
  monitors.value = await invoke(SeelenCommand.SystemGetMonitors);
  subscribe(SeelenEvent.SystemMonitorsChanged, ({ payload }) => {
    monitors.value = payload;
  });
}

function monitorFromPoint(x: number, y: number): PhysicalMonitor | undefined {
  return monitors.value.find(
    (m) => m.rect.left <= x && x < m.rect.right && m.rect.top <= y && y < m.rect.bottom,
  );
}

function primaryMonitor(): PhysicalMonitor | undefined {
  return monitors.value.find((m) => m.isPrimary);
}

export function adjustPositionByPlacement({
  frame: { x, y, width, height },
  originX,
  originY,
}: args): Frame {
  // The monitor is decided by the anchor, as the aligned frame can start on the monitor next to it.
  // With `End` the frame ends at the anchor, so an anchor on the far edge belongs to this monitor.
  const anchor = {
    x: originX === Alignment.End ? x - 1 : x,
    y: originY === Alignment.End ? y - 1 : y,
  };

  if (originX === Alignment.Center) {
    x -= width / 2;
  } else if (originX === Alignment.End) {
    x -= width;
  }

  if (originY === Alignment.Center) {
    y -= height / 2;
  } else if (originY === Alignment.End) {
    y -= height;
  }

  const newFrame = fitIntoMonitor({ x, y, width, height }, anchor);
  return {
    x: Math.round(newFrame.x),
    y: Math.round(newFrame.y),
    width: Math.round(newFrame.width),
    height: Math.round(newFrame.height),
  };
}

/**
 * Moves (and shrinks if needed) the frame to be fully inside of a monitor.
 * @param anchor Point that decides the monitor, by default the top left corner of the frame.
 */
export function fitIntoMonitor(
  { x, y, width, height }: Frame,
  anchor: { x: number; y: number } = { x, y },
): Frame {
  const monitor = monitorFromPoint(Math.round(anchor.x), Math.round(anchor.y)) ||
    monitorFromPoint(Math.round(x), Math.round(y)) ||
    primaryMonitor();
  if (monitor) {
    width = Math.min(width, monitor.rect.right - monitor.rect.left);
    height = Math.min(height, monitor.rect.bottom - monitor.rect.top);

    const x2 = x + width;
    const y2 = y + height;

    // check left edge
    if (x < monitor.rect.left) {
      x = monitor.rect.left;
    }

    // check top edge
    if (y < monitor.rect.top) {
      y = monitor.rect.top;
    }

    // check right edge
    if (x2 > monitor.rect.right) {
      x = monitor.rect.right - width;
    }

    // check bottom edge
    if (y2 > monitor.rect.bottom) {
      y = monitor.rect.bottom - height;
    }
  }

  return {
    x,
    y,
    width,
    height,
  };
}
