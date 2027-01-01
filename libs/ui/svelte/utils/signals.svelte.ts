import { SeelenEvent, subscribe, Widget } from "@seelen-ui/lib";
import { watchTouchPrimary } from "../../utils/touchPrimary.ts";

let _isThisWebviewFocused = $state(false);
subscribe(SeelenEvent.GlobalFocusChanged, ({ payload: { id, ownerId } }) => {
  _isThisWebviewFocused = Widget.self.windowId === id || Widget.self.windowId === ownerId;
});

export const isThisWebviewFocused = {
  get value() {
    return _isThisWebviewFocused;
  },
};

let _isTouchPrimary = $state(
  watchTouchPrimary((next) => {
    _isTouchPrimary = next;
  }),
);

export const isTouchPrimary = {
  get value() {
    return _isTouchPrimary;
  },
};
