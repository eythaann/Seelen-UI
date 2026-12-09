<script lang="ts">
  import { invoke, SeelenCommand } from "@seelen-ui/lib";
  import { type UserAppWindow, WegMiddleClickAction, WindowAttention } from "@seelen-ui/lib/types";
  import { FileIcon } from "libs/ui/svelte/components/Icon/index.ts";
  import { t } from "../../i18n/index.ts";
  import type { AppOrFileWegItem } from "../../types.ts";
  import { settingsState } from "../../state/settings.svelte.ts";
  import { focused, windowsState } from "../../state/windows.svelte.ts";
  import {
    beginAppContextMenuRequest,
    cancelAppContextMenuRequest,
    getUserApplicationContextMenu,
    isCurrentAppContextMenuRequest,
    launchItem,
    updateAppContextMenuJumpList,
  } from "../../appMenu.ts";
  import {
    dismissPreviewWidget,
    hoverPreviewDelay,
    onHoverPreviewItemLeave,
    triggerPreviewWidget,
  } from "../../previewWidget.ts";
  import { pickNextWindowToFocus, shouldCycleWindowsOnClick } from "../../windowCycle.ts";
  import { CssHandled } from "libs/ui/svelte/utils/animations.ts";
  import { getBadge } from "../../state/badge.svelte.ts";
  import Icon from "libs/ui/svelte/components/Icon/Icon.svelte";
  import { onDestroy } from "svelte";

  interface Props {
    item: AppOrFileWegItem;
    windows: UserAppWindow[];
  }

  let { item, windows }: Props = $props();

  const settings = $derived(settingsState.value as any);

  const badge = $derived(getBadge(item, windows));

  const itemLabel = $derived(
    settings?.showWindowTitle && windows.length ? windows[0]!.title : null,
  );
  const isFocused = $derived(windows.some((w) => w.id === focused.value?.id));
  const isFlashing = $derived(windows.some((w) => w.attention === WindowAttention.Flashing));
  const needsAttention = $derived(
    isFlashing || windows.some((w) => w.attention === WindowAttention.Highlighted),
  );

  let itemEl: HTMLDivElement | null = $state(null);
  let hoverTimer: ReturnType<typeof setTimeout> | undefined;
  function cancelHover() {
    clearTimeout(hoverTimer);
  }
  function onPointerEnter(e: PointerEvent) {
    cancelHover();
    if (e.pointerType !== "mouse" || windows.length === 0 || e.buttons !== 0) return;
    hoverTimer = setTimeout(() => {
      if (itemEl && windows.length > 0) triggerPreviewWidget(itemEl, windows, true).catch(console.error);
    }, hoverPreviewDelay());
  }
  function onPointerLeave() {
    cancelHover();
    if (itemEl) onHoverPreviewItemLeave(itemEl);
  }
  onDestroy(() => {
    cancelHover();
    if (lastContextMenuSeq !== null) {
      cancelAppContextMenuRequest(lastContextMenuSeq);
    }
  });

  const RAPID_CYCLE_MS = 600;
  let lastCycled: { id: string; at: number } | null = null;

  function onClick(e: MouseEvent) {
    cancelHover();
    if (windows.length > 1) {
      if (shouldCycleWindowsOnClick(e.ctrlKey, settingsState.isPreviewWidgetEnabled)) {
        const now = performance.now();
        const rapidId = lastCycled && now - lastCycled.at < RAPID_CYCLE_MS ? lastCycled.id : null;
        const next = pickNextWindowToFocus(windows, windowsState.delayedFocused?.id, rapidId);
        if (next) {
          lastCycled = { id: next.id, at: now };
          dismissPreviewWidget();
          invoke(SeelenCommand.WegToggleWindowState, {
            id: next.id,
            wasFocused: false,
          });
        }
      } else {
        lastCycled = null;
        triggerPreviewWidget(itemEl!, windows);
      }
      return;
    }

    lastCycled = null;
    const win = windows[0];
    if (!win) {
      launchItem(item, false);
    } else {
      dismissPreviewWidget();
      invoke(SeelenCommand.WegToggleWindowState, {
        id: win.id,
        wasFocused: windowsState.delayedFocused?.id === win.id,
      });
    }
  }

  function onAuxClick(e: MouseEvent) {
    if (e.button !== 1) return;
    if (settings?.middleClickAction === WegMiddleClickAction.OpenNewInstance) {
      launchItem(item, false);
    } else {
      const win = windows[0];
      if (win) invoke(SeelenCommand.WegCloseApp, { id: win.id });
    }
  }

  const FAST_JUMP_LIST_MS = 120;
  let lastContextMenuSeq: number | null = null;

  async function onContextMenu(e: MouseEvent) {
    e.stopPropagation();
    const seq = beginAppContextMenuRequest();
    lastContextMenuSeq = seq;
    const alignX = settingsState.popupAlignX;
    const alignY = settingsState.popupAlignY;
    const targetPath = item.relaunch?.command || item.path || null;

    const jumpListPromise = invoke(SeelenCommand.GetAppJumpList, {
      path: targetPath,
      umid: item.umid,
    }).catch(() => null);

    const quick = await Promise.race([
      jumpListPromise.then((jumpList) => ({ timedOut: false as const, jumpList })),
      new Promise<{ timedOut: true }>((resolve) => setTimeout(() => resolve({ timedOut: true }), FAST_JUMP_LIST_MS)),
    ]);

    if (!isCurrentAppContextMenuRequest(seq)) return;

    const menu = getUserApplicationContextMenu(
      $t,
      item,
      windows,
      quick.timedOut ? null : quick.jumpList,
      alignX,
      alignY,
    );
    invoke(SeelenCommand.TriggerContextMenu, {
      menu,
      forwardTo: null,
    }).catch(console.error);

    if (quick.timedOut) {
      jumpListPromise.then((jumpList) => {
        if (isCurrentAppContextMenuRequest(seq) && jumpList?.categories.length) {
          updateAppContextMenuJumpList(menu.identifier, jumpList);
        }
      });
    }
  }
</script>

<div
  bind:this={itemEl}
  role="menu"
  tabindex="0"
  class="weg-item-overlay"
  onpointerenter={onPointerEnter}
  onpointerleave={onPointerLeave}
  onpointerdown={cancelHover}
>
  <div
    role="menuitem"
    tabindex="0"
    class="weg-item"
    data-tooltip={windows.length ? undefined : item.displayName}
    data-tooltip-origin-y={settingsState.tooltipOrigin.y}
    data-tooltip-origin-x={settingsState.tooltipOrigin.x}
    data-tooltip-align-x={settingsState.popupAlignX}
    data-tooltip-align-y={settingsState.popupAlignY}
    onclick={onClick}
    onauxclick={onAuxClick}
    oncontextmenu={onContextMenu}
    onkeypress={() => {}}
  >
    <FileIcon class="weg-item-icon" path={item.relaunch?.icon || item.path} umid={item.umid} />
    {#if itemLabel}
      <div class="weg-item-title">{itemLabel}</div>
    {/if}

    {#if needsAttention}
      <div
        class="weg-item-attention-indicator"
        class:weg-item-attention-indicator-flashing={isFlashing}
      >
      </div>
    {/if}
  </div>

  {#if badge}
    <div class="weg-item-badge" transition:CssHandled>
      {#if badge.type === "count"}
        {badge.count}
      {:else if badge.type === "color"}
        <div class="weg-item-badge-color" style:background-color={badge.color}></div>
      {:else if badge.type === "icon"}
        <Icon name={badge.name} />
      {:else if badge.type === "image"}
        <img src={badge.src} alt="" />
      {/if}
    </div>
  {/if}

  {#if settings?.showInstanceCounter && windows.length > 1}
    <div class="weg-item-instance-counter-badge" transition:CssHandled>
      {windows.length}
    </div>
  {/if}

  {#if !settings?.showWindowTitle}
    <div
      class="weg-item-open-sign"
      class:weg-item-open-sign-active={windows.length > 0}
      class:weg-item-open-sign-focused={isFocused}
      class:weg-item-open-sign-attention={needsAttention}
    >
    </div>
  {/if}
</div>

<style>
  .weg-item-badge-color {
    width: 100%;
    height: 100%;
  }
</style>
