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
