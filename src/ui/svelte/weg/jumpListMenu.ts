import type { ContextMenu, JumpListEntry } from "@seelen-ui/lib/types";

/**
 * Coordinates dock-wide application context menu requests, dock-owned Jump List
 * entry tokens, and the context-menu readiness handshake for async Jump List updates.
 */
export class AppContextMenuController {
  private requestSeq = 0;
  private activeMenuId: string | null = null;
  private readyMenuLabel: string | null = null;
  private deferredUpdate: ContextMenu | null = null;
  private entriesByToken = new Map<string, JumpListEntry>();

  /** Starts a new dock-wide context-menu request, invalidating any earlier one on any dock item. */
  beginRequest(): number {
    this.activeMenuId = null;
    this.readyMenuLabel = null;
    this.deferredUpdate = null;
    this.entriesByToken.clear();
    return ++this.requestSeq;
  }

  /** Returns whether `seq` is still the latest dock-wide context-menu request. */
  isCurrentRequest(seq: number): boolean {
    return seq === this.requestSeq;
  }

  /** Cancels `seq` if it is still active (e.g. when its dock item unmounts). */
  cancelRequest(seq: number): void {
    if (seq === this.requestSeq) {
      this.requestSeq++;
      this.activeMenuId = null;
      this.readyMenuLabel = null;
      this.deferredUpdate = null;
      this.entriesByToken.clear();
    }
  }

  /** Registers a newly created context menu and its dock-owned Jump List entries. */
  openMenu(menuId: string, entries: Map<string, JumpListEntry>): void {
    this.activeMenuId = menuId;
    this.readyMenuLabel = null;
    this.deferredUpdate = null;
    this.entriesByToken = entries;
  }

  /** Replaces the dock-owned Jump List entries for the currently active menu. */
  setEntries(menuId: string, entries: Map<string, JumpListEntry>): boolean {
    if (this.activeMenuId !== menuId) {
      return false;
    }
    this.entriesByToken = entries;
    return true;
  }

  /** Clears registered Jump List entries once a menu-closing action is invoked. */
  clearEntries(): void {
    this.entriesByToken.clear();
  }

  /** Resolves and consumes a dock-owned Jump List entry token for launch. */
  resolveLaunchEntry(token: unknown): JumpListEntry | null {
    if (typeof token !== "string") {
      return null;
    }
    const entry = this.entriesByToken.get(token) ?? null;
    if (entry) {
      this.entriesByToken.clear();
    }
    return entry;
  }

  /** Resolves a dock-owned removable Jump List entry token without closing the menu. */
  resolveRemovableEntry(token: unknown): JumpListEntry | null {
    if (typeof token !== "string") {
      return null;
    }
    const entry = this.entriesByToken.get(token);
    return entry?.removable ? entry : null;
  }

  /**
   * Records that the context-menu webview has received `onTrigger` for `identifier`
   * and returns any deferred Jump List update waiting to be delivered.
   */
  onMenuReady(identifier: unknown, label: unknown): { label: string; menu: ContextMenu } | null {
    if (
      typeof identifier !== "string" ||
      typeof label !== "string" ||
      !label ||
      identifier !== this.activeMenuId
    ) {
      return null;
    }
    this.readyMenuLabel = label;
    if (this.deferredUpdate?.identifier === identifier) {
      const menu = this.deferredUpdate;
      this.deferredUpdate = null;
      return { label, menu };
    }
    return null;
  }

  /**
   * Returns `{ label, menu }` when the context menu is already ready to receive an update,
   * or buffers `updated` until `onMenuReady` fires.
   */
  queueOrSendUpdate(menuId: string, updated: ContextMenu): { label: string; menu: ContextMenu } | null {
    if (this.activeMenuId !== menuId) {
      return null;
    }
    if (this.readyMenuLabel) {
      this.deferredUpdate = null;
      return { label: this.readyMenuLabel, menu: updated };
    }
    this.deferredUpdate = updated;
    return null;
  }
}
