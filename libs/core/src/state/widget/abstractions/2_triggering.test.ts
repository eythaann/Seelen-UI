import { doesNotReject, equal } from "node:assert/strict";
import { test } from "node:test";
import { clearMocks, mockWindows } from "@tauri-apps/api/mocks";
import { Webview } from "@tauri-apps/api/webview";
import { Widget_2 } from "./2_triggering.ts";

class TriggerWidget extends Widget_2 {
  waitForListener() {
    return this.triggerListenerReady;
  }
}

test("a rejected trigger listener settles readiness and allows a later registration", async (t) => {
  Object.defineProperty(globalThis, "window", { value: {}, configurable: true });
  try {
    mockWindows("main");
    const error = t.mock.method(console, "error", () => {});
    const listen = t.mock.method(Webview.prototype, "listen", async () => {
      throw new Error("listen failed");
    });
    const widget = new TriggerWidget();
    const unsubscribe = widget.onTrigger(() => {});
    const pending = widget.waitForListener();
    if (!pending) throw new Error("Listener registration did not start");
    await doesNotReject(pending);
    equal(error.mock.callCount(), 1);
    unsubscribe();
    listen.mock.mockImplementation(async () => () => {});
    widget.onTrigger(() => {});
    await widget.waitForListener();
    equal(listen.mock.callCount(), 2);
  } finally {
    clearMocks();
    Reflect.deleteProperty(globalThis, "window");
  }
});
