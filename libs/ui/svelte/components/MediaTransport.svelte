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
  const controls = $derived(session.availableControls);
  // players without a toggle command may still expose explicit play and pause
  const enabled = $derived({
    previous: controls.previous,
    togglePlayPause: controls.togglePlayPause || (session.playing ? controls.pause : controls.play),
    next: controls.next,
  });
  const playPauseLabel = $derived($t(session.playing ? "media.pause" : "media.play"));
  let pending = $state(false);
  const command = new MediaCommand((state) => {
    pending = state.pending;
  });

  $effect(() => {
    command.setTarget(session.umid);
  });

  async function send(action: keyof typeof commands) {
    if (pending || !enabled[action]) return;
    await command.run(() => invoke(commands[action], { id: session.umid }));
  }
</script>

<div class="media-transport" aria-busy={pending}>
  <div class="media-session-actions">
    <button
      data-skin="transparent"
      disabled={pending || !enabled.previous}
      aria-label={$t("media.previous")}
      title={$t("media.previous")}
      onclick={() => send("previous")}
    >
      <Icon iconName="IoPlaySkipBack" />
    </button>
    <button
      data-skin="transparent"
      disabled={pending || !enabled.togglePlayPause}
      aria-label={playPauseLabel}
      title={playPauseLabel}
      onclick={() => send("togglePlayPause")}
    >
      <Icon iconName={session.playing ? "IoPause" : "IoPlay"} />
    </button>
    <button
      data-skin="transparent"
      disabled={pending || !enabled.next}
      aria-label={$t("media.next")}
      title={$t("media.next")}
      onclick={() => send("next")}
    >
      <Icon iconName="IoPlaySkipForward" />
    </button>
  </div>
</div>

<style>
  .media-transport {
    display: flex;
    flex-direction: column;
    align-items: center;
    gap: var(--spacing-2xs);

    .media-session-actions {
      display: flex;
      align-items: center;
      justify-content: center;
      gap: var(--spacing-2xs);
    }
  }
</style>
