import { Widget } from "@seelen-ui/lib";
import { HideMode, WegAttentionReveal, WidgetStatus, WindowAttention } from "@seelen-ui/lib/types";
import { listen } from "@tauri-apps/api/event";
import { virtualDesktops } from "./getters.svelte.ts";
import { PREVIEW_WIDGET_ID, settingsState } from "./settings.svelte.ts";
import { systemState } from "./system.svelte.ts";
import { widgetStatuses, windowsState } from "./windows.svelte.ts";
import { isThisWebviewFocused, isTouchPrimary } from "libs/ui/svelte/utils";

const isSwitchingWorkspace = $derived(virtualDesktops.value.switching);

/** a window shown on this dock asks for attention and the user wants to see it */
const isRevealedByAttention = $derived.by(() => {
  const reveal = settingsState.value.revealOnAttention;
  if (reveal === WegAttentionReveal.Never) return false;

  return windowsState.dockWindows.some((w) =>
    reveal === WegAttentionReveal.WhileFlashing
      ? w.attention === WindowAttention.Flashing
      : w.attention === WindowAttention.Highlighted
  );
});

let _hiddenByAutohide = $state(false);
let _isDraggingItem = $state(false);

/**
 * The window preview popup is a separate webview: moving the cursor from a dock item onto it
 * drops the dock's `:hover`, so without this the dock would slide away under an open preview.
 * Kept in sync with `PREVIEW_VISIBILITY_EVENT` in `weg-preview/state.svelte.ts`.
 */
const PREVIEW_VISIBILITY_EVENT = "weg-preview::visibility-changed";
let _isOwnPreviewOpen = $state(false);
listen<{ owner: string | null; visible: boolean }>(PREVIEW_VISIBILITY_EVENT, ({ payload }) => {
  _isOwnPreviewOpen = payload.visible && payload.owner === Widget.self.windowId;
});

/**
 * A preview that is disabled, crashed or restarting can vanish without emitting a hidden event,
 * so it only counts while the popup widget is enabled and ready. A reloaded popup also announces
 * itself as hidden on startup, which clears a stale flag.
 */
const isOwnPreviewShown = $derived(
  _isOwnPreviewOpen &&
    settingsState.isPreviewWidgetEnabled &&
    widgetStatuses.value.some((w) => w.widgetId === PREVIEW_WIDGET_ID && w.status === WidgetStatus.Ready),
);

export const dockShouldBeHidden = {
  get value() {
    return _hiddenByAutohide;
  },
};

export function setDockIsDraggingItem(isDragging: boolean): void {
  _isDraggingItem = isDragging;
}

export const dockIsDragging = {
  get value() {
    return _isDraggingItem;
  },
};

$effect.root(() => {
  let timeout: ReturnType<typeof setTimeout> | null = null;

  $effect(() => {
    if (isSwitchingWorkspace) {
      if (timeout) {
        clearTimeout(timeout);
        timeout = null;
      }
      return;
    }

    const { delayToHide, delayToShow, hideMode, position } = settingsState;
    const isMouseOverEdge = systemState.mouseAtEdge === position;

    let hidden = false;
    let flush = false;

    switch (hideMode) {
      case HideMode.Never:
        hidden = false;
        flush = true;
        break;
      case HideMode.Always:
        hidden = !isTouchPrimary.value && !isThisWebviewFocused.value && !isMouseOverEdge;
        flush = isTouchPrimary.value;
        break;
      case HideMode.OnOverlap:
        hidden = !isTouchPrimary.value &&
          windowsState.isDockOverlapped &&
          !isThisWebviewFocused.value &&
          !isMouseOverEdge;
        flush = isTouchPrimary.value;
        break;
    }

    if (_isDraggingItem || isOwnPreviewShown) {
      hidden = false;
      flush = true;
    }

    if (hidden && isRevealedByAttention) {
      hidden = false;
    }

    if (hidden) {
      timeout = setTimeout(() => {
        _hiddenByAutohide = true;
      }, delayToHide);
    } else {
      if (flush) {
        _hiddenByAutohide = false;
      } else {
        timeout = setTimeout(() => {
          _hiddenByAutohide = false;
        }, delayToShow);
      }
    }

    return () => {
      if (timeout) {
        clearTimeout(timeout);
        timeout = null;
      }
    };
  });
});
