/**
 * Tracks an open child context menu spawned by `@seelen/apps-menu` so Escape,
 * primary/outside clicks inside the launcher, or hiding the launcher all
 * dismiss the menu instead of leaving it orphaned on screen (#2165).
 */
export interface ContextMenuDismissController {
  /** Records an opened menu instance and returns its generation token. */
  markOpened: (instanceId: string) => number;
  /** Clears state when the active menu closes (optionally guarded by instance id and token). */
  markClosed: (instanceId?: string, token?: number) => void;
  /** Returns `true` if an open menu was dismissed. */
  dismiss: () => boolean;
  /** Dismisses an open menu unless the pointer is right-clicking an item that will reopen a menu. */
  handlePointerDown: (button: number, targetsMenuTrigger?: boolean) => boolean;
  /** First Escape dismisses the open menu and keeps the launcher open. */
  handleEscape: () => boolean;
  isOpen: () => boolean;
}

export function createContextMenuDismissController(
  sendDismiss: (instanceId: string) => void,
): ContextMenuDismissController {
  let activeId: string | null = null;
  let activeToken = 0;

  function dismiss(): boolean {
    if (!activeId) return false;
    const id = activeId;
    activeId = null;
    sendDismiss(id);
    return true;
  }

  return {
    markOpened(instanceId: string): number {
      if (activeId && activeId !== instanceId) {
        sendDismiss(activeId);
      }
      activeId = instanceId;
      activeToken += 1;
      return activeToken;
    },
    markClosed(instanceId?: string, token?: number) {
      if (token !== undefined && token !== activeToken) {
        return;
      }
      if (!instanceId || activeId === instanceId) {
        activeId = null;
      }
    },
    dismiss,
    handlePointerDown(button: number, targetsMenuTrigger = true): boolean {
      if (button === 2 && targetsMenuTrigger) return false;
      return dismiss();
    },
    handleEscape(): boolean {
      return dismiss();
    },
    isOpen(): boolean {
      return activeId !== null;
    },
  };
}
