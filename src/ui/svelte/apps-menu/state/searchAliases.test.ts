import assert from "node:assert/strict";
import { test } from "node:test";
import type { StartMenuItem } from "@seelen-ui/lib/types";
import { getAppSearchKeywords } from "./searchAliases.ts";

function item(overrides: Partial<StartMenuItem> = {}): StartMenuItem {
  return {
    path: "C:\\ProgramData\\Microsoft\\Windows\\Start Menu\\Programs\\Accessories\\Firefox.lnk",
    umid: null,
    toast_activator: null,
    target: "C:\\Program Files\\Mozilla Firefox\\firefox.exe",
    display_name: "Firefox",
    ...overrides,
  };
}

test("getAppSearchKeywords maps rdp to Remote Desktop Connection by display name", () => {
  const conn = item({
    path: "C:\\Windows\\System32\\mstsc.exe",
    target: "C:\\Windows\\System32\\mstsc.exe",
    display_name: "Remote Desktop Connection",
  });
  assert.equal(getAppSearchKeywords(conn), "rdp");
});

test("getAppSearchKeywords matches the localized Remote Desktop name", () => {
  const localized = item({
    path: "C:\\Windows\\System32\\mstsc.exe",
    target: null,
    display_name: "Remote Desktop-Verbindung",
  });
  assert.equal(getAppSearchKeywords(localized), "rdp");
});

test("getAppSearchKeywords matches mstsc by executable stem", () => {
  const byExecutable = item({
    path: "C:\\Windows\\System32\\mstsc.exe",
    target: "C:\\Windows\\System32\\mstsc.exe",
    display_name: "Some Localized Title",
  });
  assert.equal(getAppSearchKeywords(byExecutable), "rdp");
});

test("getAppSearchKeywords returns empty for regular apps", () => {
  assert.equal(getAppSearchKeywords(item()), "");
});
