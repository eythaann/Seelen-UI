<script lang="ts">
  import { invoke, SeelenCommand } from "@seelen-ui/lib";
  import type { MediaPlayer } from "@seelen-ui/lib/types";
  import { Icon } from "./Icon/index.ts";
  import { t } from "../utils/i18n.ts";
  import { MediaCommand } from "libs/ui/utils/MediaCommand.ts";

  const commands = {
    previous: SeelenCommand.MediaPrev,
    togglePlayPause: SeelenCommand.MediaTogglePlayPause,
    next: SeelenCommand.MediaNext,
  } as const;

  let { session }: { session: MediaPlayer } = $props();
  const controls = $derived(session.controls);
  const playPauseLabel = $derived($t(session.playing ? "media.pause" : "media.play"));
  let pending = $state(false);
  let failed = $state(false);
  const command = new MediaCommand((state) => {
    pending = state.pending;
    failed = state.failed;
  });

  $effect(() => {
    command.setTarget(session.umid);
  });

  async function send(action: keyof typeof commands) {
    if (pending || !controls[action]) return;
    await command.run(() => invoke(commands[action], { id: session.umid }));
  }
</script>

<div class="media-transport" aria-busy={pending}>
  <div class="media-session-actions">
    <button
      data-skin="transparent"
      disabled={pending || !controls.previous}
      aria-label={$t("media.previous")}
      title={$t(controls.previous ? "media.previous" : "media.unsupported")}
      onclick={() => send("previous")}
    >
      <Icon iconName="IoPlaySkipBack" />
    </button>
    <button
      data-skin="transparent"
      disabled={pending || !controls.togglePlayPause}
      aria-label={playPauseLabel}
      title={controls.togglePlayPause ? playPauseLabel : $t("media.unsupported")}
      onclick={() => send("togglePlayPause")}
    >
      <Icon iconName={session.playing ? "IoPause" : "IoPlay"} />
    </button>
    <button
      data-skin="transparent"
      disabled={pending || !controls.next}
      aria-label={$t("media.next")}
      title={$t(controls.next ? "media.next" : "media.unsupported")}
      onclick={() => send("next")}
    >
      <Icon iconName="IoPlaySkipForward" />
    </button>
  </div>
  {#if failed}
    <span class="media-transport-error" role="status">{$t("media.command_failed")}</span>
  {/if}
</div>
