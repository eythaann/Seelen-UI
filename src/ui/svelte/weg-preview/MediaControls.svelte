<script lang="ts">
  import type { UserAppWindow } from "@seelen-ui/lib/types";
  import MediaTransport from "libs/ui/svelte/components/MediaTransport.svelte";
  import { mediaState } from "./mediaState.svelte.ts";
  import { matchingSession } from "libs/ui/utils/media.ts";

  let { window }: { window: UserAppWindow } = $props();
  const session = $derived(matchingSession(window, mediaState.sessions));
</script>

{#if session}
  <div class="weg-preview-media">
    <MediaTransport {session} />
  </div>
{/if}
