import { deepStrictEqual as assertEquals } from "node:assert/strict";
import { test } from "node:test";
import { executableName, matchingSession } from "libs/ui/utils/media.ts";

test("prefer exact app identity, not the system's default session", () => {
  const music = { umid: "NetEaseMusic" };
  const browser = { umid: "msedge.exe" };
  assertEquals(
    matchingSession({ umid: "neteasemusic", process: { path: "C:/cloudmusic.exe" } }, [browser, music]),
    music,
  );
});

test("executable identity accepts paths and ignores case", () => {
  const browser = { umid: "C:\\Program Files\\Edge\\msedge.exe" };
  assertEquals(executableName(browser.umid), "msedge.exe");
  assertEquals(matchingSession({ umid: null, process: { path: "D:/MSedge.EXE" } }, [browser]), browser);
});

test("unmatched app never inherits another app's media controls", () => {
  const unrelated = [{ umid: "msedge.exe" }, { umid: "cloudmusic.exe.backup" }];
  assertEquals(matchingSession({ umid: null, process: { path: "C:/cloudmusic.exe" } }, unrelated), undefined);
  assertEquals(matchingSession({ umid: null, process: { path: null } }, unrelated), undefined);
});
