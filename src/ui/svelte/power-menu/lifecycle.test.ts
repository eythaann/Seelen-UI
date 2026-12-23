import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { test } from "node:test";
import { initOptions, readyOptions } from "./lifecycle.ts";

test("the power menu window is never destroyed after being hidden", () => {
  // the window is a fullscreen overlay, recreating it flickers the screen (#2107)
  assert.equal(initOptions.closeOnHide, false);
});

test("the power menu window is created hidden at startup", () => {
  assert.equal(readyOptions.show, false);
});

test("the power menu stays non-lazy so its window is created on startup", () => {
  const metadata = readFileSync(
    new URL("../../../static/widgets/power-menu/metadata.yml", import.meta.url),
    "utf-8",
  );
  assert.equal(/^lazy:\s*true/m.test(metadata), false);
});
