<script lang="ts">
  import type { ContextMenuCallbackPayload, ContextMenuItem } from "@seelen-ui/lib/types";
  import { Icon } from "libs/ui/svelte/components/Icon";
  import { emitTo } from "@tauri-apps/api/event";
  import { closeContextMenuChain, isAssetIcon, state as gState } from "./state.svelte";

  interface MenuItemProps {
    item: Extract<ContextMenuItem, { type: "Item" }>;
  }

  let { item }: MenuItemProps = $props();

  // Optimistic state for checked
  let internalChecked = $state(false);

  $effect.pre(() => {
    internalChecked = !!item.checked;
  });

  function handleClick() {
    const target = gState.forwardTo || gState.owner;
    if (!target) {
      console.warn("Context menu has no target to emit to");
      return;
    }

    if (item.disabled) {
      return;
    }

    const hasCheckbox = typeof item.checked === "boolean";
    if (hasCheckbox) {
      // Toggle optimistic state
      internalChecked = !internalChecked;
    }

    emitTo<ContextMenuCallbackPayload>(target, item.callbackEvent, {
      key: item.key,
      value: item.value ?? null,
      checked: hasCheckbox ? internalChecked : null,
      meta: gState.data?.meta ?? null,
    });

    if (!hasCheckbox) {
      closeContextMenuChain();
    }
  }

  function handleSecondaryClick(e: MouseEvent) {
    e.stopPropagation();
    const action = item.secondaryAction;
    const target = gState.forwardTo || gState.owner;
    if (!action || !target || item.disabled) {
      return;
    }

    emitTo<ContextMenuCallbackPayload>(target, action.callbackEvent, {
      key: action.key,
      value: action.value ?? null,
      checked: null,
      meta: gState.data?.meta ?? null,
    });
  }
</script>

{#snippet menuButton()}
  <button
    class="menu-item"
    class:danger={Boolean(item.danger)}
    disabled={Boolean(item.disabled)}
    title={item.tooltip ?? undefined}
    data-skin="transparent"
    onclick={handleClick}
  >
    {#if typeof item.checked === "boolean"}
      <input type="checkbox" data-skin="default" checked={internalChecked} />
    {/if}
    {#if isAssetIcon(item.icon)}
      <img class="menu-item-img-icon" src={item.icon} alt="" />
    {:else}
      <Icon iconName={item.icon as any} />
    {/if}
    <span class="menu-item-label">{item.label}</span>
  </button>
{/snippet}

{#if item.secondaryAction}
  {@const secondary = item.secondaryAction}
  <div class="menu-item-row" data-disabled={item.disabled || undefined}>
    {@render menuButton()}
    <button
      type="button"
      class="menu-item-secondary"
      data-skin="transparent"
      title={secondary.tooltip ?? undefined}
      aria-label={secondary.tooltip ?? secondary.key}
      disabled={Boolean(item.disabled)}
      onclick={handleSecondaryClick}
    >
      <Icon iconName={secondary.icon as any} />
    </button>
  </div>
{:else}
  {@render menuButton()}
{/if}
