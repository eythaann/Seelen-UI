import { equal } from "node:assert/strict";
import { test } from "node:test";
import { isUninstallerShortcut } from "./uninstallers.ts";

const MENU = "C:\\ProgramData\\Microsoft\\Windows\\Start Menu\\Programs\\";

test("isUninstallerShortcut detects shortcuts named as uninstallers", () => {
  equal(isUninstallerShortcut(`${MENU}Foo\\Uninstall Foo.lnk`), true);
  equal(isUninstallerShortcut(`${MENU}Foo\\uninstall.lnk`), true);
  equal(isUninstallerShortcut("C:\\Program Files\\Foo\\unins000.exe"), true);
});

test("isUninstallerShortcut detects shortcuts pointing to an uninstaller", () => {
  equal(isUninstallerShortcut(`${MENU}Foo\\Foo Uninstall.lnk`, "C:\\Program Files\\Foo\\unins000.exe"), true);
  equal(isUninstallerShortcut(`${MENU}Foo\\Remove Foo.lnk`, "C:\\Program Files\\Foo\\Uninstall.exe"), true);
});

test("isUninstallerShortcut keeps apps having the word in their name", () => {
  equal(
    isUninstallerShortcut(
      `${MENU}Bulk Crap Uninstaller.lnk`,
      "C:\\Program Files\\BCUninstaller\\BCUninstaller.exe",
    ),
    false,
  );
  equal(isUninstallerShortcut(`${MENU}Geek Uninstaller.lnk`), false);
  equal(isUninstallerShortcut(`${MENU}Foo\\Foo.lnk`, "C:\\Program Files\\Uninstall Tools\\foo.exe"), false);
});
