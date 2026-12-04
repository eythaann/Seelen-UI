import { getCurrentWebview } from "@tauri-apps/api/webview";
import type { WidgetTriggerPayload } from "@seelen-ui/types";
import { SeelenEvent } from "../../../handlers/mod.ts";

import { Widget_1 } from "./1_rect.ts";

type unsubscriber = () => void;

const _triggerSubs = new Set<(args: WidgetTriggerPayload) => void>();
let listenerReady: Promise<unknown> | undefined;
function registerTrigger(cb: (args: WidgetTriggerPayload) => void): unsubscriber {
  if (!listenerReady) {
    listenerReady = getCurrentWebview().listen<WidgetTriggerPayload>(SeelenEvent.WidgetTriggered, ({ payload }) => {
      _triggerSubs.forEach((cb) => cb(payload));
    }).catch((error) => {
      listenerReady = undefined;
      console.error("Could not register widget trigger listener", error);
    });
  }
  _triggerSubs.add(cb);
  return () => {
    _triggerSubs.delete(cb);
  };
}

export abstract class Widget_2 extends Widget_1 {
  protected get triggerListenerReady(): Promise<unknown> | undefined {
    return listenerReady;
  }

  public onTrigger(cb: (args: WidgetTriggerPayload) => void): unsubscriber {
    return registerTrigger(cb);
  }
}
