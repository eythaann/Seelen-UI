import { invoke, SeelenCommand, Widget } from "@seelen-ui/lib";
import {
  type Alignment,
  type AppJumpList,
  type ContextMenu,
  type ContextMenuItem,
  type JumpListCategory,
  JumpListCategoryKind,
  type JumpListEntry,
  type UserAppWindow,
  type WidgetId,
} from "@seelen-ui/lib/types";
import { convertFileSrc } from "@tauri-apps/api/core";
import { emitTo } from "@tauri-apps/api/event";
import type { AppOrFileWegItem } from "./types.ts";
import { AppContextMenuController } from "./jumpListMenu.ts";
import { dockStateActions } from "./state/items.svelte.ts";
import { fullSettings } from "./state/settings.svelte.ts";
import { iconPackManager } from "libs/ui/svelte/components/Icon/index.ts";
import { prefersDarkColorScheme } from "libs/ui/svelte/runes/DarkMode.svelte.ts";

const onAppMenuClick = "weg::app_menu_click";
const UPDATE_CONTEXT_MENU_EVENT = "context-menu::update";
const CONTEXT_MENU_READY_EVENT = "context-menu::ready";

const appContextMenu = new AppContextMenuController();

let pendingMenuId: string | null = null;
let pendingAppItem: AppOrFileWegItem | null = null;
let pendingAppWindows: UserAppWindow[] = [];
let pendingTranslator: ((key: string) => string) | null = null;
let pendingAlign: { alignX?: Alignment; alignY?: Alignment } = {};

Widget.self.webview.listen<{ identifier?: unknown; label?: unknown }>(
  CONTEXT_MENU_READY_EVENT,
  ({ payload }) => {
    const flushed = appContextMenu.onMenuReady(payload?.identifier, payload?.label);
    if (flushed) {
      emitTo(flushed.label, UPDATE_CONTEXT_MENU_EVENT, flushed.menu).catch(() => {});
    }
  },
);

Widget.self.webview.listen(onAppMenuClick, async ({ payload }) => {
  const { key, value } = payload as { key: string; value?: unknown };
  const item = pendingAppItem;
  const windows = pendingAppWindows;
  if (!item) return;

  if (key === "unpin") {
    appContextMenu.clearEntries();
    if (windows.length) {
      dockStateActions.unpinApp(item.id);
    } else {
      dockStateActions.remove(item.id);
    }
  } else if (key === "pin") {
    appContextMenu.clearEntries();
    dockStateActions.pinApp(item.id);
  } else if (key === "run") {
    appContextMenu.clearEntries();
    launchItem(item, false);
  } else if (key === "open_location") {
    appContextMenu.clearEntries();
    if (item.path) {
      invoke(SeelenCommand.SelectFileOnExplorer, { path: item.path });
    }
  } else if (key === "run_as") {
    appContextMenu.clearEntries();
    launchItem(item, true);
  } else if (key === "copy_hwnd") {
    appContextMenu.clearEntries();
    navigator.clipboard.writeText(JSON.stringify(windows.map((w) => w.id.split("_")[0])));
  } else if (key === "close") {
    appContextMenu.clearEntries();
    windows.forEach((w) => invoke(SeelenCommand.WegCloseApp, { id: w.id }));
  } else if (key === "kill") {
    appContextMenu.clearEntries();
    windows.forEach((w) => invoke(SeelenCommand.WegKillApp, { id: w.id }));
  } else if (key === "edit_app_icon") {
    appContextMenu.clearEntries();
    const entry = iconPackManager.value.getIconEntry({ path: item.path, umid: item.umid });
    invoke(SeelenCommand.TriggerWidget, {
      payload: {
        id: "@seelen/icon-editor" as WidgetId,
        customArgs: { entry },
      },
    });
  } else if (key === "jump_list_launch") {
    const entry = appContextMenu.resolveLaunchEntry(value);
    if (entry) {
      invoke(SeelenCommand.LaunchJumpListEntry, {
        entry,
        appPath: item.relaunch?.command || item.path || null,
        appArgs: item.relaunch?.args ?? null,
        appUmid: item.umid ?? null,
      });
    }
  } else if (key === "jump_list_remove") {
    const menuId = pendingMenuId;
    const entry = appContextMenu.resolveRemovableEntry(value);
    if (!entry || !menuId) return;
    const removed = await invoke(SeelenCommand.RemoveJumpListEntry, { entry }).catch(() => false);
    if (removed && pendingMenuId === menuId && pendingAppItem === item && pendingTranslator) {
      const refreshed = await invoke(SeelenCommand.GetAppJumpList, {
        path: item.relaunch?.command || item.path || null,
        umid: item.umid,
      }).catch(() => null);
      if (pendingMenuId !== menuId || pendingAppItem !== item || !pendingTranslator) return;
      const { menu: updated, entries } = buildUserApplicationContextMenu(
        pendingTranslator,
        item,
        pendingAppWindows,
        refreshed,
        pendingAlign.alignX,
        pendingAlign.alignY,
        menuId,
      );
      if (!appContextMenu.setEntries(menuId, entries)) return;
      const dispatch = appContextMenu.queueOrSendUpdate(menuId, updated);
      if (dispatch) {
        await emitTo(dispatch.label, UPDATE_CONTEXT_MENU_EVENT, dispatch.menu).catch(() => {});
      }
    }
  }
});

export function beginAppContextMenuRequest(): number {
  pendingMenuId = null;
  return appContextMenu.beginRequest();
}

export function isCurrentAppContextMenuRequest(seq: number): boolean {
  return appContextMenu.isCurrentRequest(seq);
}

export function cancelAppContextMenuRequest(seq: number): void {
  if (appContextMenu.isCurrentRequest(seq)) {
    pendingMenuId = null;
  }
  appContextMenu.cancelRequest(seq);
}

export function updateAppContextMenuJumpList(menuId: string, jumpList: AppJumpList): void {
  if (pendingMenuId !== menuId || !pendingAppItem || !pendingTranslator) {
    return;
  }
  const { menu: updated, entries } = buildUserApplicationContextMenu(
    pendingTranslator,
    pendingAppItem,
    pendingAppWindows,
    jumpList,
    pendingAlign.alignX,
    pendingAlign.alignY,
    menuId,
  );
  if (!appContextMenu.setEntries(menuId, entries)) {
    return;
  }
  const dispatch = appContextMenu.queueOrSendUpdate(menuId, updated);
  if (dispatch) {
    emitTo(dispatch.label, UPDATE_CONTEXT_MENU_EVENT, dispatch.menu).catch(() => {});
  }
}

export function getUserApplicationContextMenu(
  t: (key: string) => string,
  item: AppOrFileWegItem,
  windows: UserAppWindow[],
  jumpList: AppJumpList | null = null,
  alignX?: Alignment,
  alignY?: Alignment,
): ContextMenu {
  const menuId = crypto.randomUUID();
  pendingMenuId = menuId;
  pendingAppItem = item;
  pendingAppWindows = windows;
  pendingTranslator = t;
  pendingAlign = { alignX, alignY };

  const { menu, entries } = buildUserApplicationContextMenu(
    t,
    item,
    windows,
    jumpList,
    alignX,
    alignY,
    menuId,
  );
  appContextMenu.openMenu(menuId, entries);
  return menu;
}

function buildUserApplicationContextMenu(
  t: (key: string) => string,
  item: AppOrFileWegItem,
  windows: UserAppWindow[],
  jumpList: AppJumpList | null,
  alignX: Alignment | undefined,
  alignY: Alignment | undefined,
  identifier: string,
): { menu: ContextMenu; entries: Map<string, JumpListEntry> } {
  const items: ContextMenuItem[] = [];
  const entries = new Map<string, JumpListEntry>();

  if (jumpList?.categories.length) {
    for (const category of jumpList.categories) {
      if (!category.items.length) continue;
      items.push({
        type: "Header",
        label: categoryLabel(t, category),
      });

      const defaultIcon = categoryFallbackIcon(category.kind);
      for (const entry of category.items) {
        const entryToken = crypto.randomUUID();
        entries.set(entryToken, entry);
        items.push({
          type: "Item",
          key: "jump_list_launch",
          value: entryToken,
          icon: entry.iconPath ? convertFileSrc(entry.iconPath) : defaultIcon,
          label: entry.title,
          tooltip: entry.description || entry.targetPath || entry.title,
          callbackEvent: onAppMenuClick,
          secondaryAction: entry.removable
            ? {
              key: "jump_list_remove",
              value: entryToken,
              icon: "IoClose",
              tooltip: t("app_menu.jump_list_remove"),
              callbackEvent: onAppMenuClick,
            }
            : null,
        });
      }
    }
    if (items.length) {
      items.push({ type: "Separator" });
    }
  }

  if (!item.preventPinning) {
    if (item.pinned) {
      items.push({
        type: "Item",
        key: "unpin",
        icon: "RiUnpinLine",
        label: t("app_menu.unpin"),
        callbackEvent: onAppMenuClick,
      });
    } else {
      items.push({
        type: "Item",
        key: "pin",
        icon: "RiPushpinLine",
        label: t("app_menu.pin"),
        callbackEvent: onAppMenuClick,
      });
    }
    items.push({ type: "Separator" });
  }

  const foundIcon = iconPackManager.value.getIcon({ path: item.path, umid: item.umid });
  const iconSrc = (prefersDarkColorScheme.value ? foundIcon?.dark : foundIcon?.light) || foundIcon?.base;

  items.push(
    {
      type: "Item",
      key: "run",
      icon: iconSrc ?? "IoOpenOutline",
      label: item.displayName,
      callbackEvent: onAppMenuClick,
    },
    {
      type: "Item",
      key: "open_location",
      icon: "MdOutlineMyLocation",
      label: t("app_menu.open_file_location"),
      callbackEvent: onAppMenuClick,
    },
    {
      type: "Item",
      key: "run_as",
      icon: "MdOutlineAdminPanelSettings",
      label: t("app_menu.run_as"),
      callbackEvent: onAppMenuClick,
    },
    {
      type: "Item",
      key: "edit_app_icon",
      icon: "RiEditBoxLine",
      label: t("app_menu.edit_app_icon"),
      callbackEvent: onAppMenuClick,
    },
  );

  if (windows.length) {
    items.push({ type: "Separator" });

    if (fullSettings.value.devTools) {
      items.push({
        type: "Item",
        key: "copy_hwnd",
        icon: "AiOutlineCopy",
        label: t("app_menu.copy_handles"),
        callbackEvent: onAppMenuClick,
      });
    }

    items.push({
      type: "Item",
      key: "close",
      icon: "BiWindowClose",
      label: windows.length > 1 ? t("app_menu.close_multiple") : t("app_menu.close"),
      callbackEvent: onAppMenuClick,
      danger: true,
    });

    const settings = fullSettings.value.byWidget["@seelen/weg"];
    if (settings.showEndTask) {
      items.push({
        type: "Item",
        key: "kill",
        icon: "MdOutlineDangerous",
        label: windows.length > 1 ? t("app_menu.kill_multiple") : t("app_menu.kill"),
        callbackEvent: onAppMenuClick,
        danger: true,
      });
    }
  }

  return { menu: { identifier, items, alignX, alignY }, entries };
}

function categoryLabel(t: (key: string) => string, category: JumpListCategory): string {
  switch (category.kind) {
    case JumpListCategoryKind.Pinned:
      return t("app_menu.jump_list_pinned");
    case JumpListCategoryKind.Recent:
      return t("app_menu.jump_list_recent");
    case JumpListCategoryKind.Frequent:
      return t("app_menu.jump_list_frequent");
    case JumpListCategoryKind.Tasks:
      return t("app_menu.jump_list_tasks");
    case JumpListCategoryKind.Custom:
      return category.title || t("app_menu.jump_list_tasks");
  }
}

function categoryFallbackIcon(kind: JumpListCategoryKind): string {
  switch (kind) {
    case JumpListCategoryKind.Pinned:
      return "RiPushpinLine";
    case JumpListCategoryKind.Recent:
    case JumpListCategoryKind.Frequent:
      return "IoTimeOutline";
    case JumpListCategoryKind.Tasks:
      return "IoFlashOutline";
    case JumpListCategoryKind.Custom:
      return "IoDocumentOutline";
  }
}

export function launchItem(item: AppOrFileWegItem, elevated: boolean) {
  if (item.relaunch) {
    return invoke(SeelenCommand.Run, {
      program: item.relaunch.command,
      args: item.relaunch.args,
      workingDir: item.relaunch.workingDir,
      elevated,
    });
  }

  return invoke(SeelenCommand.Run, {
    program: item.umid ? `shell:AppsFolder\\${item.umid}` : item.path,
    args: null,
    workingDir: null,
    elevated,
  });
}
