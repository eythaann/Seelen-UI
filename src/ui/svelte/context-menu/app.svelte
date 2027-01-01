<script lang="ts">
  import { Widget } from "@seelen-ui/lib";
  import { closeContextMenuChain, state } from "./state.svelte";
  import MenuItem from "./MenuItem.svelte";
  import Submenu from "./Submenu.svelte";

  function handleKeyDown(event: KeyboardEvent) {
    if (event.key === "Escape") {
      event.preventDefault();
      closeContextMenuChain();
    }
  }

  $effect(() => {
    Widget.getCurrent().ready();
  });
</script>

<svelte:window onkeydown={handleKeyDown} />
<div class="slu-std-popover context-menu">
  {#each state.data?.items || [] as item}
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
