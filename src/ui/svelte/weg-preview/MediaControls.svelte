<script lang="ts">
  import type { UserAppWindow } from "@seelen-ui/lib/types";
  import MediaTransport from "libs/ui/svelte/components/MediaTransport.svelte";
  import { t } from "libs/ui/svelte/utils/i18n.ts";
  import { mediaState } from "./mediaState.svelte.ts";
  import { browsers, executableName, matchingSessions, retainMatchingSession } from "libs/ui/utils/media.ts";

  let { window }: { window: UserAppWindow } = $props();
  const sessions = $derived(mediaState.sessions);
  const matches = $derived(matchingSessions(window, sessions));
  let selection = $state<string | null>(null);
  let automaticSelection = $state<string | null>(null);
  $effect(() => {
    automaticSelection = retainMatchingSession(automaticSelection, matches);
  });
  const selected = $derived(selection ?? automaticSelection ?? "");
  const session = $derived(sessions.find((session) => session.umid === selected));
  const visible = $derived(
    matches.length > 0 || (sessions.length > 0 && browsers.has(executableName(window.process.path))),
  );
</script>

{#if visible}
  <div class="weg-preview-media">
    <select
      data-skin="default"
      aria-label={$t("media.source")}
      value={session?.umid ?? ""}
      onchange={(e) => selection = e.currentTarget.value}
    >
      <option value="">{$t("media.choose_source")}</option>
      {#each sessions as source (source.umid)}
        <option value={source.umid}>{source.owner.name} — {source.title || source.umid}</option>
      {/each}
    </select>
    {#if session}
      <MediaTransport {session} />
    {/if}
  </div>
{/if}
