import { SeelenEvent, subscribe, Widget } from "@seelen-ui/lib";
import { signal } from "@preact/signals";
import { watchTouchPrimary } from "../../utils/touchPrimary.ts";

export const $is_this_webview_focused = signal(false);
subscribe(SeelenEvent.GlobalFocusChanged, ({ payload: { id, ownerId } }) => {
  $is_this_webview_focused.value = Widget.self.windowId === id || Widget.self.windowId === ownerId;
});

export const $is_touch_primary = signal(
  watchTouchPrimary((next) => {
    $is_touch_primary.value = next;
  }),
);
