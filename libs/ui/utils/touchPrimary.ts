export const TOUCH_PRIMARY_CHANGED_EVENT = "internal::touch-primary-changed";
export const TOUCH_PRIMARY_REQUEST_EVENT = "internal::touch-primary-request";

declare global {
  interface Window {
    __SLU_TOUCH_PRIMARY__?: boolean;
  }
}

export interface TouchPrimaryQuery {
  readonly matches: boolean;
  addEventListener: (type: "change", listener: (event: { matches: boolean }) => void) => void;
}

export interface TouchPrimaryEnv {
  injected?: boolean;
  matchHoverFine?: () => TouchPrimaryQuery;
  listenNative?: (onChange: (isTouchPrimary: boolean) => void) => void;
}

/**
 * Tracks whether touch is currently the primary input (touch digitizer without mouse hardware).
 *
 * On Windows touchscreen laptops and 2-in-1s whose firmware leaves `ConvertibleSlateMode` at `0`
 * in laptop posture, Chromium/WebView2 reports both `(hover: hover) and (pointer: fine)` and
 * `(any-hover: hover) and (any-pointer: fine)` as `false` even when a mouse or precision touchpad
 * is active, which otherwise disables dock/toolbar auto-hide and forces AppBar reservation.
 *
 * When the native backend injects `__SLU_TOUCH_PRIMARY__`, use it as the initial seed, subscribe
 * to live updates, and request the current native value right after the listener attaches so
 * transitions missed during mount or `WidgetWebview.reload()` never leave touch mode stuck.
 */
export function watchTouchPrimary(
  onChange: (isTouchPrimary: boolean) => void,
  env: TouchPrimaryEnv = defaultTouchPrimaryEnv(),
): boolean {
  if (typeof env.injected === "boolean") {
    env.listenNative?.(onChange);
    return env.injected;
  }

  const query = env.matchHoverFine?.();
  if (!query) {
    return false;
  }
  query.addEventListener("change", (e) => {
    onChange(!e.matches);
  });
  return !query.matches;
}

function defaultTouchPrimaryEnv(): TouchPrimaryEnv {
  return {
    injected: globalThis.window?.__SLU_TOUCH_PRIMARY__,
    matchHoverFine: () => globalThis.window.matchMedia("(hover: hover) and (pointer: fine)"),
    listenNative: (onChange) => {
      void import("@tauri-apps/api/event").then(async ({ emit, listen }) => {
        await listen<boolean>(TOUCH_PRIMARY_CHANGED_EVENT, (event) => {
          onChange(event.payload);
        });
        // Re-sync after subscribing so we don't miss transitions before listen() attached
        // or keep a stale initialization_script value across WidgetWebview.reload().
        await emit(TOUCH_PRIMARY_REQUEST_EVENT);
      });
    },
  };
}
