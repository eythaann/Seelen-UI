import { invoke, SeelenCommand, Widget } from "@seelen-ui/lib";
import {
  type Alignment,
  type AppJumpList,
  type ContextMenu,
  type ContextMenuItem,
  JumpListCategoryKind,
  type JumpListEntry,
  type UserAppWindow,
  type WidgetId,
} from "@seelen-ui/lib/types";
import { convertFileSrc } from "@tauri-apps/api/core";
import { emit } from "@tauri-apps/api/event";
import type { AppOrFileWegItem } from "./types.ts";
import { dockStateActions } from "./state/items.svelte.ts";
import { fullSettings } from "./state/settings.svelte.ts";
import { iconPackManager } from "libs/ui/svelte/components/Icon/index.ts";
import { prefersDarkColorScheme } from "libs/ui/svelte/runes/DarkMode.svelte.ts";

const identifier = crypto.randomUUID();
const onAppMenuClick = "weg::app_menu_click";
const UPDATE_CONTEXT_MENU_EVENT = "context-menu::update";
/** Max time to wait for the Jump List before opening the menu without it (it is added once ready). */
const JUMP_LIST_WAIT_MS = 120;

interface MenuArgs {
  t: (key: string) => string;
  item: AppOrFileWegItem;
  windows: UserAppWindow[];
  alignX?: Alignment;
  alignY?: Alignment;
  jumpList: AppJumpList | null;
}

let current: MenuArgs | null = null;
let requestId = 0;

Widget.self.webview.listen(onAppMenuClick, async ({ payload }) => {
  const { key, value } = payload as { key: string; value?: unknown };
  if (!current) return;
  const { item, windows } = current;

  if (key === "unpin") {
    if (windows.length) {
      dockStateActions.unpinApp(item.id);
    } else {
      dockStateActions.remove(item.id);
    }
  } else if (key === "pin") {
    dockStateActions.pinApp(item.id);
  } else if (key === "run") {
    launchItem(item, false);
  } else if (key === "open_location") {
    invoke(SeelenCommand.SelectFileOnExplorer, { path: item.path });
  } else if (key === "run_as") {
    launchItem(item, true);
  } else if (key === "copy_hwnd") {
    navigator.clipboard.writeText(JSON.stringify(windows.map((w) => w.id.split("_")[0])));
  } else if (key === "close") {
    windows.forEach((w) => invoke(SeelenCommand.WegCloseApp, { id: w.id }));
  } else if (key === "kill") {
    windows.forEach((w) => invoke(SeelenCommand.WegKillApp, { id: w.id }));
  } else if (key === "edit_app_icon") {
    const entry = iconPackManager.value.getIconEntry({ path: item.path, umid: item.umid });
    invoke(SeelenCommand.TriggerWidget, {
      payload: {
        id: "@seelen/icon-editor" as WidgetId,
        customArgs: { entry },
      },
    });
  } else if (key === "jump_list_launch") {
    invoke(SeelenCommand.LaunchJumpListEntry, {
      entry: value as JumpListEntry,
      appPath: item.relaunch?.command || item.path || null,
      appArgs: item.relaunch?.args ?? null,
      appUmid: item.umid ?? null,
    });
  } else if (key === "jump_list_remove") {
    const entry = value as JumpListEntry;
    const menu = current;
    const removed = await invoke(SeelenCommand.RemoveJumpListEntry, { entry }).then(() => true, console.error);
    if (!removed || current !== menu || !menu.jumpList) return;
    menu.jumpList = {
      ...menu.jumpList,
      categories: menu.jumpList.categories.map((c) => ({
        ...c,
        items: c.items.filter((e) => e.id !== entry.id),
      })),
    };
    emit(UPDATE_CONTEXT_MENU_EVENT, buildUserApplicationContextMenu(menu));
  }
});

/**
 * Opens the dock app context menu. The Jump List is included if it loads fast enough,
 * otherwise the menu opens right away and is updated in place once the Jump List is ready.
 */
export async function openUserApplicationContextMenu(args: Omit<MenuArgs, "jumpList">) {
  const request = ++requestId;
  const jumpListPromise = invoke(SeelenCommand.GetAppJumpList, {
    path: args.item.relaunch?.command || args.item.path || null,
    umid: args.item.umid,
  }).catch(() => null);
  const timeout = new Promise<undefined>((resolve) => setTimeout(resolve, JUMP_LIST_WAIT_MS));
  const jumpList = await Promise.race([jumpListPromise, timeout]);
  if (request !== requestId) return;

  const menu: MenuArgs = { ...args, jumpList: jumpList ?? null };
  current = menu;
  invoke(SeelenCommand.TriggerContextMenu, {
    menu: buildUserApplicationContextMenu(menu),
    forwardTo: null,
  }).catch(console.error);

  if (jumpList === undefined) {
    menu.jumpList = await jumpListPromise;
    if (current === menu && menu.jumpList?.categories.length) {
      emit(UPDATE_CONTEXT_MENU_EVENT, buildUserApplicationContextMenu(menu));
    }
  }
}

function buildUserApplicationContextMenu({ t, item, windows, alignX, alignY, jumpList }: MenuArgs): ContextMenu {
  const items: ContextMenuItem[] = [];

  for (const category of jumpList?.categories ?? []) {
    if (!category.items.length) continue;
    items.push({ type: "Header", label: category.title || t(JUMP_LIST_LABELS[category.kind]) });
    for (const entry of category.items) {
      items.push({
        type: "Item",
        key: "jump_list_launch",
        value: entry,
        icon: entry.iconPath ? convertFileSrc(entry.iconPath) : JUMP_LIST_ICONS[category.kind],
        label: entry.title,
        tooltip: entry.description || entry.targetPath || entry.title,
        callbackEvent: onAppMenuClick,
        secondaryAction: entry.source.type === "Automatic"
          ? {
            key: "jump_list_remove",
            value: entry,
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

  return { identifier, items, alignX, alignY };
}

const JUMP_LIST_LABELS: Record<JumpListCategoryKind, string> = {
  [JumpListCategoryKind.Pinned]: "app_menu.jump_list_pinned",
  [JumpListCategoryKind.Recent]: "app_menu.jump_list_recent",
  [JumpListCategoryKind.Frequent]: "app_menu.jump_list_frequent",
  [JumpListCategoryKind.Tasks]: "app_menu.jump_list_tasks",
  [JumpListCategoryKind.Custom]: "app_menu.jump_list_tasks",
};

const JUMP_LIST_ICONS: Record<JumpListCategoryKind, string> = {
  [JumpListCategoryKind.Pinned]: "RiPushpinLine",
  [JumpListCategoryKind.Recent]: "IoTimeOutline",
  [JumpListCategoryKind.Frequent]: "IoTimeOutline",
  [JumpListCategoryKind.Tasks]: "IoFlashOutline",
  [JumpListCategoryKind.Custom]: "IoDocumentOutline",
};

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
