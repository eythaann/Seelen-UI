import type { AppOrFileWegItem } from "../types";
import { invoke, SeelenCommand } from "@seelen-ui/lib";
import { convertFileSrc } from "@tauri-apps/api/core";
import { notifications, trayIcons } from "./getters.svelte.ts";
import { BadgeGlyph, type SysTrayIcon, type UserAppWindow } from "@seelen-ui/lib/types";
import type { IconName } from "libs/ui/icons";
import { isShortcutPath, matchBlinkingTrayIcon } from "./trayBlink.ts";

function getGlyphIconName(glyph: BadgeGlyph) {
  switch (glyph) {
    case BadgeGlyph.Activity:
      return "TbRefresh";
    case BadgeGlyph.Alarm:
      return "IoAlarm";
    case BadgeGlyph.Alert:
    case BadgeGlyph.Attention:
      return "IoAlert";
    case BadgeGlyph.Available:
      return "var(--color-green-400)";
    case BadgeGlyph.Away:
      return "var(--color-orange-400)";
    case BadgeGlyph.Busy:
      return "var(--color-red-400)";
    case BadgeGlyph.Error:
      return "IoClose";
    case BadgeGlyph.NewMessage:
      return "IoMail";
    case BadgeGlyph.Paused:
      return "IoPause";
    case BadgeGlyph.Playing:
      return "IoPlay";
    case BadgeGlyph.Unavailable:
      return "IoBan";
    case BadgeGlyph.None:
    case BadgeGlyph.Unknown:
      return "";
  }
}

type Badge =
  | { type: "count"; count: number }
  | { type: "color"; color: string }
  | { type: "icon"; name: IconName }
  | { type: "image"; src: string };

let shortcutTargets = $state<Record<string, string | null>>({});
const inFlightShortcutLookups = new Map<string, Promise<string | null>>();

function normalizeShortcutKey(path: string): string {
  return path.trim().toLowerCase();
}

export function resolveShortcutTarget(path: string, forceRefresh = false): Promise<string | null> {
  if (!isShortcutPath(path)) {
    return Promise.resolve(null);
  }
  const key = normalizeShortcutKey(path);
  if (!forceRefresh && key in shortcutTargets) {
    return Promise.resolve(shortcutTargets[key] ?? null);
  }
  const existing = inFlightShortcutLookups.get(key);
  if (existing) {
    return existing;
  }
  const pending = invoke(SeelenCommand.WegResolveShortcutTarget, { path })
    .then((target) => {
      const resolved = target ?? null;
      if (shortcutTargets[key] !== resolved) {
        shortcutTargets = { ...shortcutTargets, [key]: resolved };
      }
      return resolved;
    })
    .catch(() => null)
    .finally(() => {
      if (inFlightShortcutLookups.get(key) === pending) {
        inFlightShortcutLookups.delete(key);
      }
    });
  inFlightShortcutLookups.set(key, pending);
  return pending;
}

export function findBlinkingTrayIcon(
  item: AppOrFileWegItem,
  windows: UserAppWindow[],
  resolvedTargetPath?: string | null,
): SysTrayIcon | null {
  const key = isShortcutPath(item.path) ? normalizeShortcutKey(item.path) : null;
  const target = resolvedTargetPath !== undefined ? resolvedTargetPath : key ? shortcutTargets[key] : null;
  return matchBlinkingTrayIcon(item, windows, trayIcons.value, target);
}

export function isTrayBlinkingForItem(item: AppOrFileWegItem, windows: UserAppWindow[]): boolean {
  return findBlinkingTrayIcon(item, windows) !== null;
}

export function getBadge(item: AppOrFileWegItem, windows: UserAppWindow[]): Badge | null {
  const badgeValue = windows.find((w) => w.badgeValue)?.badgeValue;
  if (badgeValue) {
    if (typeof badgeValue === "number") {
      return { type: "count", count: Math.min(badgeValue, 99) };
    }

    const iconName = getGlyphIconName(badgeValue);
    if (iconName) {
      if (iconName.startsWith("var")) {
        return { type: "color", color: iconName };
      }
      return { type: "icon", name: iconName as IconName };
    }
  }

  const winWithBadge = windows
    .toSorted((a, b) => b.badgeUpdatedAt - a.badgeUpdatedAt)
    .find((a) => a.badgeIconPath);
  if (winWithBadge && winWithBadge.badgeIconPath && winWithBadge.badgeUpdatedAt) {
    return {
      type: "image",
      src: convertFileSrc(winWithBadge.badgeIconPath) + `?v=${winWithBadge.badgeUpdatedAt}`,
    };
  }

  const notificationsCount = notifications.value.filter((n) => n.appUmid === item.umid).length;
  if (notificationsCount) {
    return { type: "count", count: Math.min(notificationsCount, 99) };
  }

  return null;
}
