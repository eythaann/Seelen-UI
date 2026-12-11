import { invoke, SeelenCommand, SeelenEvent, subscribe } from "@seelen-ui/lib";
import type { AppJumpList, Relaunch } from "@seelen-ui/lib/types";
import type { AppOrFileWegItem } from "../types.ts";

interface JumpListApp {
  path: string | null;
  umid: string | null;
  relaunch: Relaunch | null;
}

/** Jump Lists of the dock apps, by app. Loaded in background so the context menu never waits. */
const jumpLists = new Map<string, AppJumpList>();
const apps = new Map<string, JumpListApp>();

function appOf(item: AppOrFileWegItem): JumpListApp {
  return { path: item.path || null, umid: item.umid ?? null, relaunch: item.relaunch ?? null };
}

function keyOf(app: JumpListApp): string {
  return JSON.stringify(app);
}

async function fetchJumpList(key: string, app: JumpListApp) {
  const list = await invoke(SeelenCommand.GetAppJumpList, app).catch(console.error);
  if (list) {
    jumpLists.set(key, list);
  }
}

subscribe(SeelenEvent.JumpListsChanged, () => {
  apps.forEach((app, key) => fetchJumpList(key, app));
});

export const jumpListsState = {
  /** Starts loading the item's Jump List, once per app (later changes come from the backend). */
  load(item: AppOrFileWegItem) {
    const app = appOf(item);
    const key = keyOf(app);
    if (apps.has(key)) return;
    apps.set(key, app);
    fetchJumpList(key, app);
  },
  /** Reads the item's Jump List again, resolving once it's up to date. */
  async reload(item: AppOrFileWegItem) {
    const app = appOf(item);
    const key = keyOf(app);
    apps.set(key, app);
    await fetchJumpList(key, app);
  },
  get(item: AppOrFileWegItem): AppJumpList | undefined {
    return jumpLists.get(keyOf(appOf(item)));
  },
};
