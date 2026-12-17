import { getCurrentWebview } from "@tauri-apps/api/webview";
import type { WidgetTriggerPayload } from "@seelen-ui/types";
import { SeelenEvent } from "../../../handlers/mod.ts";

import { Widget_1 } from "./1_rect.ts";

type unsubscriber = () => void;

const _triggerSubs = new Set<(args: WidgetTriggerPayload) => void>();
let _listenerRegistration: Promise<void> | undefined;

function registerTrigger(cb: (args: WidgetTriggerPayload) => void): unsubscriber {
  if (!_listenerRegistration) {
    _listenerRegistration = getCurrentWebview()
      .listen<WidgetTriggerPayload>(SeelenEvent.WidgetTriggered, ({ payload }) => {
        _triggerSubs.forEach((cb) => cb(payload));
      })
      .then(
        () => {},
        (error) => {
          // allow a later subscription to retry the registration
          _listenerRegistration = undefined;
          console.error("Could not register the widget trigger listener", error);
        },
      );
  }
  _triggerSubs.add(cb);
  return () => {
    _triggerSubs.delete(cb);
  };
}

export abstract class Widget_2 extends Widget_1 {
  public onTrigger(cb: (args: WidgetTriggerPayload) => void): unsubscriber {
    return registerTrigger(cb);
  }

  /**
   * Resolves once the trigger listener (if any) is registered. Pending triggers are delivered
   * as soon as the widget reports `Ready`, so it must not be reported before this.
   */
  protected async waitTriggerListener(): Promise<void> {
    await _listenerRegistration;
  }
}
