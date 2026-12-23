import { getRootContainer } from "libs/ui/react/utils/index.ts";
import { mount } from "svelte";
import App from "./app.svelte";
import { Widget } from "@seelen-ui/lib";
import { initOptions } from "./lifecycle.ts";

import "@seelen-ui/lib/styles/reset.css";

const widget = Widget.getCurrent();
await widget.init(initOptions);
await widget.window.setResizable(false);

mount(App, {
  target: getRootContainer(),
});
