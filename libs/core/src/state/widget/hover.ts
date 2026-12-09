import type { Rect } from "@seelen-ui/types";
import { debounce, type DebouncedFunction } from "../../utils/async.ts";

/** A hover popup hides after the cursor stays out of it (and its anchor) this long. */
const HOVER_OUT_GRACE_MS = 150;

interface HoverPointer {
  subscribe(onMove: (x: number, y: number) => void): Promise<() => void>;
  position(): Promise<{ x: number; y: number }>;
}

/**
 * Dismissal of a popup opened by a `Hover` trigger: hides it once the cursor leaves the popup,
 * its anchor and the gap between them.
 *
 * The listener only exists while armed (a hover-triggered popup is visible), so idle popups cost nothing.
 */
export class HoverDismissal {
  private stopListening: (() => void) | null = null;
  private readonly hideDelayed: DebouncedFunction<() => void>;

  constructor(
    private readonly popupRect: () => Rect,
    private readonly hide: () => Promise<void>,
    private readonly pointer: HoverPointer,
  ) {
    this.hideDelayed = debounce(() => {
      this.stop();
      this.hide().catch(console.error);
    }, HOVER_OUT_GRACE_MS);
  }

  /** Arms (or re-anchors) the dismissal. */
  start(anchor: Rect | null): void {
    this.stop();
    let active = true;
    let movedSinceSample = false;
    // Already broadcasted by the backend at ~10fps, in physical pixels.
    const unlisten = this.pointer.subscribe((x, y) => {
      if (!active) return;
      movedSinceSample = true;
      this.checkPosition(x, y, anchor);
    });
    this.stopListening = (): void => {
      active = false;
      unlisten.then((unsubscribe) => unsubscribe()).catch(console.error);
    };

    // Listen first, then sample: the cursor may already be stationary outside a slow-opening popup.
    unlisten.then(async () => {
      if (!active) return;
      movedSinceSample = false;
      const { x, y } = await this.pointer.position();
      if (active && !movedSinceSample) this.checkPosition(x, y, anchor);
    }).catch(console.error);
  }

  private checkPosition(x: number, y: number, anchor: Rect | null): void {
    if (isInsideHoverBridge(x, y, this.popupRect(), anchor)) {
      this.hideDelayed.cancel();
    } else if (!this.hideDelayed.pending()) {
      this.hideDelayed();
    }
  }

  /** Releases the listener. */
  stop(): void {
    this.hideDelayed.cancel();
    this.stopListening?.();
    this.stopListening = null;
  }
}

/** Inside the bounding box of the popup and its anchor, so the gap between them is crossable. */
export function isInsideHoverBridge(x: number, y: number, popup: Rect, anchor: Rect | null): boolean {
  const left = anchor ? Math.min(popup.left, anchor.left) : popup.left;
  const top = anchor ? Math.min(popup.top, anchor.top) : popup.top;
  const right = anchor ? Math.max(popup.right, anchor.right) : popup.right;
  const bottom = anchor ? Math.max(popup.bottom, anchor.bottom) : popup.bottom;
  return x >= left && x <= right && y >= top && y <= bottom;
}
