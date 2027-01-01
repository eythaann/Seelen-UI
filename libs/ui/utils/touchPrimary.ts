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
  fetchNative?: () => Promise<boolean>;
}

/**
 * Tracks whether touch is currently the primary input.
 *
 * Uses the initial native seed (`window.__SLU_TOUCH_PRIMARY__`) when injected by the backend,
 * subscribes to live `TouchPrimaryChanged` events via Seelen's unified event channel, and
 * re-fetches `IsTouchPrimary` right after subscribing (double-check pattern so transitions
 * missed during mount or `WidgetWebview.reload()` never leave touch mode stuck).
 * Falls back to `(hover: hover) and (pointer: fine)` when no native value is injected.
 */
export function watchTouchPrimary(
  onChange: (isTouchPrimary: boolean) => void,
  env: TouchPrimaryEnv = defaultTouchPrimaryEnv(),
): boolean {
  if (typeof env.injected === "boolean") {
    let eventReceived = false;
    env.listenNative?.((next) => {
      eventReceived = true;
      onChange(next);
    });
    void env.fetchNative?.().then((current) => {
      if (!eventReceived) {
        onChange(current);
      }
    });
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
      void import("@seelen-ui/lib").then(({ SeelenEvent, subscribe }) => {
        subscribe(SeelenEvent.TouchPrimaryChanged, (event) => {
          onChange(event.payload);
        });
      });
    },
    fetchNative: async () => {
      const { invoke, SeelenCommand } = await import("@seelen-ui/lib");
      return invoke(SeelenCommand.IsTouchPrimary);
    },
  };
}
