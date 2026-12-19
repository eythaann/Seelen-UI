<script lang="ts">
  import { invoke, SeelenCommand } from "@seelen-ui/lib";
  import { desktopCorners } from "libs/ui/svelte/utils/desktopCorner.ts";
  import { t } from "../i18n/index.ts";
  import { currentMonitorId, settings } from "../state/getters.svelte.ts";
</script>

{#if desktopCorners(settings.value, currentMonitorId).bottom}
  <button
    class="weg-desktop-corner"
    aria-label={$t("show_desktop.label")}
    title={$t("show_desktop.label")}
    onclick={() => invoke(SeelenCommand.ShowDesktop)}
  ></button>
{/if}

<style>
  .weg-desktop-corner {
    position: fixed;
    right: 0;
    bottom: 0;
    width: 10px;
    height: min(32px, 100vh);
    padding: 0;
    border: none;
    background: transparent;
    z-index: 1;
    transition: background-color 120ms ease;
  }

  .weg-desktop-corner:hover,
  .weg-desktop-corner:focus-visible {
    background-color: rgb(255 255 255 / 25%);
    box-shadow: inset 1px 0 rgb(0 0 0 / 25%);
  }
</style>
