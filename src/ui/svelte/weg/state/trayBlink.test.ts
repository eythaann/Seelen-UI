import assert from "node:assert/strict";
import { test } from "node:test";
import { isShortcutPath, matchBlinkingTrayIcon } from "./trayBlink.ts";

test("matchBlinkingTrayIcon matches by item path case-insensitively", () => {
  const icon = {
    sessionId: "wechat_1",
    isBlinking: true,
    executablePath: "c:\\program files\\tencent\\wechat\\wechat.exe",
  };
  const found = matchBlinkingTrayIcon(
    { path: " C:\\Program Files\\Tencent\\WeChat\\WeChat.exe ", relaunch: null },
    [],
    [icon],
  );
  assert.equal(found, icon);
});

test("matchBlinkingTrayIcon matches by relaunch command or open window process path", () => {
  const icon = {
    sessionId: "wecom_1",
    isBlinking: true,
    executablePath: "C:\\Apps\\WXWork\\WXWork.exe",
  };
  assert.equal(
    matchBlinkingTrayIcon(
      { path: "C:\\Users\\Alice\\Desktop\\WXWork.lnk", relaunch: null },
      [],
      [icon],
      "c:\\apps\\wxwork\\wxwork.exe",
    ),
    icon,
  );
  assert.equal(
    matchBlinkingTrayIcon(
      { path: "C:\\Apps\\Launcher.exe", relaunch: { command: "c:\\apps\\wxwork\\wxwork.exe" } as any },
      [],
      [icon],
    ),
    icon,
  );
  assert.equal(
    matchBlinkingTrayIcon(
      { path: "", relaunch: null },
      [{ process: { id: 10, path: "C:\\Apps\\WXWork\\WXWork.exe" } }],
      [icon],
    ),
    icon,
  );
});

test("isShortcutPath detects .lnk paths case-insensitively", () => {
  assert.equal(isShortcutPath("C:\\Users\\Alice\\Desktop\\WeChat.lnk"), true);
  assert.equal(isShortcutPath("  C:\\Users\\Alice\\Desktop\\WeChat.LNK  "), true);
  assert.equal(isShortcutPath("C:\\Apps\\WeChat.exe"), false);
  assert.equal(isShortcutPath(null), false);
});

test("matchBlinkingTrayIcon skips non-blinking icons and empty candidates", () => {
  const idle = {
    sessionId: "wechat_idle",
    isBlinking: false,
    executablePath: "C:\\Apps\\WeChat.exe",
  };
  const blinking = {
    sessionId: "wechat_blink",
    isBlinking: true,
    executablePath: "C:\\Apps\\WeChat.exe",
  };
  assert.equal(
    matchBlinkingTrayIcon({ path: "C:\\Apps\\WeChat.exe", relaunch: null }, [], [idle]),
    null,
  );
  assert.equal(
    matchBlinkingTrayIcon({ path: "C:\\Apps\\WeChat.exe", relaunch: null }, [], [idle, blinking]),
    blinking,
  );
  assert.equal(
    matchBlinkingTrayIcon(
      { path: "   ", relaunch: null },
      [],
      [{ sessionId: "blank", isBlinking: true, executablePath: "" }],
    ),
    null,
  );
});
