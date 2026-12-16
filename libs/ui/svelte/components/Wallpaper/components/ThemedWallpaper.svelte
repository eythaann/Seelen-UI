<script lang="ts">
  import { convertFileSrc } from "@tauri-apps/api/core";
  import BackgroundByLayers from "../../BackgroundByLayers/BackgroundByLayers.svelte";
  import type { BaseProps } from "../types";
  import { getWallpaperStyles } from "../utils";
  import wallState from "../state.svelte";
  import Default from "./Default.svelte";
  import DOMPurify from "dompurify";

  let { definition, config, onLoad }: Pick<BaseProps, "definition" | "config" | "onLoad"> = $props();

  let styleEl = $state<HTMLStyleElement>();

  let safeHtml = $derived(DOMPurify.sanitize(definition?.html || ""));
  let safeCss = $derived(definition?.css?.replace(/<\/style/gi, "<\\/style") || "");

  // only letters and numbers are kept in the key; dots become dashes (e.g. `waves.svg` -> `waves-svg`)
  function assetKeyToVar(key: string): string {
    return key.replace(/\./g, "-").replace(/[^a-zA-Z0-9-]/g, "");
  }

  // remote assets keep their url; local ones are served through the tauri asset protocol
  function resolveAssetUrl(location: string): string {
    return location.includes("://") ? location : convertFileSrc(location);
  }

  // exposes each wallpaper asset as a `--wallpaper-asset--<key>: url(...)` css variable
  let assetStyles = $derived(
    Object.entries(definition?.assets ?? {})
      .map(([key, location]) => `--wallpaper-asset--${assetKeyToVar(key)}: url("${resolveAssetUrl(location)}")`)
      .join("; "),
  );

  let wallpaperStyle = $derived(
    [assetStyles, config ? getWallpaperStyles(config) : ""].filter(Boolean).join("; ") || undefined,
  );

  $effect(() => {
    if (!styleEl) return;
    styleEl.textContent = `@scope { ${safeCss} }`;
  });

  let onLoadCalled = false;
  $effect(() => {
    if (!onLoad || onLoadCalled) return;
    if (!definition || definition.type !== "MediaPlayer" || !wallState.player?.thumbnail) {
      onLoadCalled = true;
      onLoad();
    } else if (!wallState.fetchingThumbnail) {
      onLoadCalled = true;
      onLoad();
    }
  });
</script>

{#if !definition || (definition.type === "MediaPlayer" && !wallState.player)}
  <div id="@default/wallpaper" class={["wallpaper", "default-wallpaper"]}>
    <Default />
  </div>
{:else}
  <div id={definition.id} class="wallpaper" style={wallpaperStyle}>
    <style bind:this={styleEl}></style>
    <BackgroundByLayers />
    {@html safeHtml}
  </div>
{/if}

<style>
  .wallpaper {
    position: relative;
    width: 100%;
    height: 100%;
  }
</style>
