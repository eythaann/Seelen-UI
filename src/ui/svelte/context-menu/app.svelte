<script lang="ts">
  import { Widget } from "@seelen-ui/lib";
  import { state as menuState } from "./state.svelte";
  import MenuItem from "./MenuItem.svelte";
  import Submenu from "./Submenu.svelte";

  const widget = Widget.getCurrent();
  let container: HTMLDivElement | undefined = $state();

  $effect(() => {
    widget.ready();
  });

  function handleKeyDown(e: KeyboardEvent) {
    if (!widget.visible || !container) return;
    if (e.key === "Escape") {
      widget.hide();
      return;
    }
    if (e.key !== "ArrowDown" && e.key !== "ArrowUp") {
      return;
    }

    const buttons = Array.from(
      container.querySelectorAll<HTMLButtonElement>("button.menu-item:not(:disabled)"),
    );
    if (!buttons.length) return;

    e.preventDefault();
    const activeEl = document.activeElement as HTMLElement | null;
    const activeMenuItem = activeEl?.matches("button.menu-item")
      ? (activeEl as HTMLButtonElement)
      : activeEl?.closest(".menu-item-row")?.querySelector<HTMLButtonElement>("button.menu-item") ?? null;
    const currentIdx = activeMenuItem ? buttons.indexOf(activeMenuItem) : -1;
    const delta = e.key === "ArrowDown" ? 1 : -1;
    const nextIdx = currentIdx === -1
      ? delta > 0 ? 0 : buttons.length - 1
      : (currentIdx + delta + buttons.length) % buttons.length;
    buttons[nextIdx]?.focus();
  }
</script>

<svelte:window onkeydown={handleKeyDown} />

<div bind:this={container} class="slu-std-popover context-menu" role="menu">
  {#each menuState.data?.items || [] as item}
    {#if item.type === "Separator"}
      <hr />
    {:else if item.type === "Header"}
      <div class="menu-header">{item.label}</div>
    {:else if item.type === "Item"}
      <MenuItem {item} />
    {:else if item.type === "Submenu"}
      <Submenu {item} />
    {/if}
  {/each}
</div>
