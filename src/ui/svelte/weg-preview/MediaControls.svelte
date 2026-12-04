<script lang="ts">
  import type { UserAppWindow } from "@seelen-ui/lib/types";
  import MediaTransport from "libs/ui/svelte/components/MediaTransport.svelte";
  import { mediaState } from "./mediaState.svelte.ts";
  import { matchingSession } from "libs/ui/utils/media.ts";

  let { windows }: { windows: UserAppWindow[] } = $props();
  // Windows allows a single media session per app, so the controls are shown once for the whole app.
  const session = $derived(
    windows.map((window) => matchingSession(window, mediaState.sessions)).find((session) => !!session),
  );
</script>

{#if session}
  <div class="weg-preview-media">
    <MediaTransport {session} />
  </div>
{/if}
