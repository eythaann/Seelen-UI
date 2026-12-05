<script lang="ts">
  import { invoke, SeelenCommand } from "@seelen-ui/lib";
  import { CanvasSize, type WegPluginItem as WegPluginPayload, type WidgetId } from "@seelen-ui/lib/types";
  import type { PluginWegItem } from "../../types.ts";
  import { t } from "../../i18n/index.ts";
  import { getEditCustomIconEntry, getEmptyTrashBinEntry, getMenuForItem } from "../../generalMenu.ts";
  import { evalActionSanboxed, triggerWidget } from "../../pluginEval.svelte.ts";
  import { resolveScopes } from "libs/ui/svelte/utils/scopes.svelte.ts";
  import { prefersDarkColorScheme } from "libs/ui/svelte/runes/DarkMode.svelte.ts";
  import { SpecificIcon } from "libs/ui/svelte/components/Icon/index.ts";

  import { settingsState } from "../../state/settings.svelte.ts";
  import {
    compileSandboxed,
    evalSanboxed,
    evalToStr,
    getSystemTokens,
    getThemeTokens,
  } from "libs/ui/svelte/utils/sandbox.ts";

  interface Props {
    item: PluginWegItem;
    payload: WegPluginPayload;
  }

  let { item, payload }: Props = $props();

  let canvas = $state<HTMLCanvasElement | null>(null);
  let canvasWidth = $state(0);
  let canvasHeight = $state(0);
  const canDraw = $derived(canvasWidth > 0 && canvasHeight > 0);

  let userSourceName = $derived.by(() => {
    const allByWidget = settingsState.allByWidget;
    const userMenuConfig = allByWidget["@seelen/user-menu" as WidgetId];
    return userMenuConfig?.displayNameSource as string;
  });

  const scopeResult = $derived(resolveScopes(payload.scopes, { userSourceName }));
  const scope = $derived({
    ...scopeResult.data,
    position: settingsState.position, // @deprecated remove after v3
    dock: { position: settingsState.position },
    t: (...args: [string, Record<string, string>]) => $t(...args),
  });

  const renderExec = $derived(compileSandboxed(payload.render));
  const tooltipExec = $derived(compileSandboxed(payload.tooltip));
  const badgeExec = $derived(compileSandboxed(payload.badge));
  const onClickExec = $derived(compileSandboxed(payload.onClick));

  const tooltipText = $derived(evalToStr(evalSanboxed(tooltipExec, scope)));
  const badgeText = $derived(evalToStr(evalSanboxed(badgeExec, scope)));

  const customIconKey = $derived(
    payload.noCanvas ? evalToStr(evalSanboxed(renderExec, scope)) : null,
  );

  const hasTrashBinScope = $derived(payload.scopes.some((s) => s.toLowerCase() === "trashbin"));

  function handleClick() {
    evalActionSanboxed(onClickExec, {
      trigger: (widgetId: WidgetId) => triggerWidget(widgetId, item.id),
    });
  }

  function handleContextMenu(e: MouseEvent) {
    e.stopPropagation();
    const alignX = settingsState.popupAlignX;
    const alignY = settingsState.popupAlignY;

    const menu = getMenuForItem($t, item);

    if (customIconKey) {
      menu.items.unshift(getEditCustomIconEntry($t, customIconKey), { type: "Separator" });
    }

    if (hasTrashBinScope) {
      menu.items.unshift(getEmptyTrashBinEntry($t), { type: "Separator" });
    }

    invoke(SeelenCommand.TriggerContextMenu, {
      menu: { ...menu, alignX, alignY },
      forwardTo: null,
    });
  }

  // during mount (e.g. inside the drag overlay portal) layout may not be
  // flushed yet, leaving the canvas size at 0; wait for the
  // ResizeObserver to report the real size before drawing.
  //
  // the size is taken in device pixels, so the bitmap matches the pixels the
  // canvas covers on screen; a size rounded from css pixels gets stretched
  // (blurred) when the item size or the monitor scale is fractional.
  $effect(() => {
    if (!canvas) return;
    const observer = new ResizeObserver(([entry]) => {
      if (!entry) return;
      const size = entry.devicePixelContentBoxSize?.[0];
      if (size) {
        canvasWidth = size.inlineSize;
        canvasHeight = size.blockSize;
      } else {
        canvasWidth = Math.round(entry.contentRect.width * window.devicePixelRatio);
        canvasHeight = Math.round(entry.contentRect.height * window.devicePixelRatio);
      }
    });
    observer.observe(canvas, { box: "device-pixel-content-box" });
    return () => observer.disconnect();
  });

  $effect(() => {
    if (payload.noCanvas || !renderExec || !canvas || !canDraw) {
      return;
    }

    // sub to all settings changes, like theme changes, etc.
    let _sub = settingsState.all;

    canvas.width = canvasWidth;
    canvas.height = canvasHeight;

    const computed = getComputedStyle(canvas);
    evalSanboxed(renderExec, {
      ...scope,
      isDarkMode: prefersDarkColorScheme.value,
      systemTokens: getSystemTokens(computed),
      themeTokens: getThemeTokens(computed),
      canvas: {
        getContext: (contextId: string) => canvas!.getContext(contextId),
        width: canvas.width,
        height: canvas.height,
      },
    });
  });
</script>

{#if !scopeResult.fetching}
  <div class="weg-item-overlay">
    <div
      id={item.id}
      role="button"
      tabindex="0"
      data-plugin-id={item.plugin}
      class="weg-item"
      class:weg-item-medium={payload.canvasSize === CanvasSize.Medium}
      class:weg-item-large={payload.canvasSize === CanvasSize.Large}
      data-tooltip={tooltipText}
      data-tooltip-origin-y={settingsState.tooltipOrigin.y}
      data-tooltip-origin-x={settingsState.tooltipOrigin.x}
      data-tooltip-align-x={settingsState.popupAlignX}
      data-tooltip-align-y={settingsState.popupAlignY}
      onclick={handleClick}
      oncontextmenu={handleContextMenu}
      onkeypress={() => {}}
    >
      {#if payload.noCanvas}
        <SpecificIcon class="weg-item-icon" name={customIconKey || ""} />
      {:else}
        <canvas bind:this={canvas} class="weg-item-canvas"></canvas>
      {/if}
    </div>

    {#if badgeText}
      <div class="weg-item-badge">{badgeText}</div>
    {/if}
  </div>
{/if}

<style>
  .weg-item-canvas {
    width: 100%;
    height: 100%;
  }
</style>
