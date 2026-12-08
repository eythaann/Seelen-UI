<script lang="ts">
  import { Widget } from "@seelen-ui/lib";
  import { NotificationsMode } from "@seelen-ui/lib/types";

  import { state as gState } from "./state/mod.svelte";
  import { RendererState } from "./state/placement.svelte";
  import { ConfigState } from "./state/config.svelte";
  import { debounce } from "lodash";
  import Notification from "../notifications/components/Notification.svelte";
  import Workspace from "./app/Workspace.svelte";
  import MediaDevices from "./app/MediaDevices.svelte";
  import MediaPlaying from "./app/MediaPlaying.svelte";
  import Brightness from "./app/Brightness.svelte";
  import ShortcutsState from "./app/ShortcutsState.svelte";

  $effect(() => {
    Widget.getCurrent().ready();
  });

  let lastChanged = $state<string | null>(null);
  let orientation = $derived(
    ["left", "right"].includes(ConfigState.config.placement) ? "vertical" : "horizontal",
  );

  let output = $derived.by(() => {
    return gState.mediaOutputs.find((o) => o.isDefaultMultimedia);
  });

  let recomendedPlayer = $derived.by(() => {
    return gState.mediaPlaying.find((p) => p.default);
  });

  let vd = $derived.by(() => {
    if (RendererState.primary) {
      return gState.workspaces.monitors[RendererState.primary.id] || null;
    }
    return null;
  });

  let activeWorkspaceData = $derived.by(() => {
    return vd?.workspaces
      .flatMap((row, rowIdx) => row.flatMap((workspace, colIdx) => ({ ...workspace, rowIdx, colIdx })))
      .find((workspace) => workspace.id == vd.active_workspace);
  });

  // Use [0] (newest) instead of .pop() (oldest) on a descending-sorted array.
  let notification = $derived.by(() => {
    const top = gState.notifications.toSorted((a, b) => Number(b.date - a.date))[0];
    // Also filter out stale notifications (older than 10 s) to avoid showing them as new
    // when a previously dismissed notification causes the top item to change.
    const isRecent = !!top && Date.now() - top.date < 10_000;
    return isRecent ? top : null;
  });

  let notificationId = $derived(notification?.id);
  let isDnd = $derived(gState.notificationsMode !== NotificationsMode.All);
  let volume = $derived(output?.volume || 0);
  let muted = $derived(output?.muted ?? false);
  let playingTitle = $derived(recomendedPlayer?.title);
  let brightnessLevels = $derived(
    new Map(RendererState.all.filter((m) => m.brightness != null).map((m) => [m.id, m.brightness])),
  );
  // the monitor whose brightness changed last
  let brightnessMonitorId = $state<string | null>(null);
  let brightnessMonitor = $derived.by(() => {
    const monitor = RendererState.all.find((m) => m.id === brightnessMonitorId);
    return monitor?.brightness != null ? monitor : null;
  });
  let activeWorkspace = $derived(vd?.active_workspace);
  let shortcutsPaused = $derived(gState.shortcutsPaused);

  // svelte-ignore state_referenced_locally
  const prev = {
    volume,
    muted,
    playingTitle,
    brightnessLevels,
    activeWorkspace,
    notificationId,
    shortcutsPaused,
  };

  const hideWithDelay = $derived(
    debounce(() => {
      RendererState.showing = false;
    }, ConfigState.config.timeToShow * 1000),
  );

  $effect(() => {
    let somethingChanged = false;

    // Guard with `output` so we never show an empty flyout when the device is removed.
    if (
      ConfigState.config.showVolumeChange &&
      (prev.volume.toFixed(2) !== volume.toFixed(2) || prev.muted !== muted) &&
      output
    ) {
      lastChanged = "mediaDevices";
      somethingChanged = true;
    }

    // Guard with `playing` so we never show an empty flyout when the player is closed.
    if (
      ConfigState.config.showMediaPlayerChange &&
      prev.playingTitle !== playingTitle &&
      recomendedPlayer &&
      !isDnd
    ) {
      lastChanged = "mediaPlaying";
      somethingChanged = true;
    }

    // Only monitors already known count, so a monitor being connected (or its brightness
    // becoming available) doesn't show the flyout.
    const changedBrightness = [...brightnessLevels].find(
      ([id, level]) => prev.brightnessLevels.has(id) && prev.brightnessLevels.get(id) !== level,
    );
    if (ConfigState.config.showBrightnessChange && changedBrightness) {
      brightnessMonitorId = changedBrightness[0];
      lastChanged = "brightness";
      somethingChanged = true;
    }

    // Guard with `activeWorkspaceData` so we never show an empty flyout on workspace edge cases.
    if (
      ConfigState.config.showWorkspaceChange &&
      prev.activeWorkspace !== activeWorkspace &&
      activeWorkspaceData
    ) {
      lastChanged = "workspace";
      somethingChanged = true;
    }

    // Guard with `notification` so we never show an empty flyout when the list becomes empty.
    if (
      ConfigState.config.showNotifications &&
      prev.notificationId !== notificationId &&
      notification &&
      !isDnd
    ) {
      lastChanged = "notification";
      somethingChanged = true;
    }

    if (prev.shortcutsPaused !== shortcutsPaused && shortcutsPaused !== null) {
      lastChanged = "shortcuts";
      somethingChanged = true;
    }

    if (somethingChanged) {
      RendererState.showing = true;
      hideWithDelay();
    }

    // Hide immediately when the currently displayed flyout loses its data source.
    if (
      (lastChanged === "mediaPlaying" && !recomendedPlayer) ||
      (lastChanged === "notification" && !notification)
    ) {
      hideWithDelay.cancel();
      RendererState.showing = false;
      lastChanged = null;
    }

    prev.volume = volume;
    prev.muted = muted;
    prev.playingTitle = playingTitle;
    prev.brightnessLevels = brightnessLevels;
    prev.activeWorkspace = activeWorkspace;
    prev.notificationId = notificationId;
    prev.shortcutsPaused = shortcutsPaused;
  });
</script>

<div
  class="flyout"
  data-placement={ConfigState.config.placement}
  data-showing={RendererState.showing}
>
  {#if lastChanged === "notification" && notification}
    <Notification {notification} />
  {/if}

  {#if lastChanged === "workspace" && activeWorkspaceData}
    <Workspace workspace={activeWorkspaceData} />
  {/if}

  {#if lastChanged === "mediaDevices" && output}
    <MediaDevices {output} {orientation} />
  {/if}

  {#if lastChanged === "brightness" && brightnessMonitor}
    <Brightness monitor={brightnessMonitor} {orientation} />
  {/if}

  {#if lastChanged === "mediaPlaying" && recomendedPlayer}
    <MediaPlaying playing={recomendedPlayer} />
  {/if}

  {#if lastChanged === "shortcuts" && shortcutsPaused !== null}
    <ShortcutsState paused={shortcutsPaused} />
  {/if}
</div>

<style>
  .flyout[data-showing="false"] {
    opacity: 0;
  }
</style>
