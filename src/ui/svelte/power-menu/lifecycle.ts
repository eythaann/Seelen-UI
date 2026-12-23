import type { Widget } from "@seelen-ui/lib";

/**
 * The power menu is a fullscreen overlay: recreating its window on every open
 * flickers the whole screen (#2107). The window is created once at startup, kept
 * hidden until it is triggered and never destroyed after being hidden.
 */
export const initOptions: NonNullable<Parameters<Widget["init"]>[0]> = {
  normalizeDevicePixelRatio: true,
  hideOnFocusLoss: true,
  closeOnHide: false,
};

/** The window is created hidden at startup, so ready() must not show it. */
export const readyOptions: NonNullable<Parameters<Widget["ready"]>[0]> = {
  show: false,
};
