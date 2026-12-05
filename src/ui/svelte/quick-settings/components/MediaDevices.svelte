<script lang="ts">
  import { invoke, SeelenCommand } from "@seelen-ui/lib";
  import { Icon } from "libs/ui/svelte/components/Icon";
  import { state } from "../state.svelte";
  import { throttle } from "lodash";
  import { t } from "../i18n";

  let defaultOutput = $derived(state.mediaOutputs.find((d) => d.isDefaultMultimedia));
  let defaultInput = $derived(state.mediaInputs.find((d) => d.isDefaultMultimedia));

  const setVolumeThrottled = throttle((deviceId: string, level: number) => {
    invoke(SeelenCommand.SetVolumeLevel, {
      deviceId,
      sessionId: null,
      level,
    });
  }, 100);

  async function setDefaultDevice(id: string) {
    try {
      await invoke(SeelenCommand.MediaSetDefaultDevice, { id, role: "multimedia" });
      await invoke(SeelenCommand.MediaSetDefaultDevice, { id, role: "console" });
    } catch (e) {
      console.error(e);
    }
  }

  function toggleMute(deviceId: string) {
    invoke(SeelenCommand.MediaToggleMute, { deviceId, sessionId: null });
  }
</script>

{#if defaultInput || defaultOutput}
  <span class="quick-settings-label">{$t("default_multimedia_volume")}</span>
{/if}

{#if defaultOutput}
  {#if state.mediaOutputs.length > 1}
    <select
      class="quick-settings-device"
      data-skin="default"
      value={defaultOutput.id}
      aria-label={$t("output_device")}
      onchange={(e) => setDefaultDevice(e.currentTarget.value)}
    >
      {#each state.mediaOutputs as device (device.id)}
        <option value={device.id}>{device.name}</option>
      {/each}
    </select>
  {/if}
  <div class="quick-settings-item">
    <button data-skin="transparent" onclick={() => toggleMute(defaultOutput!.id)}>
      <Icon iconName={defaultOutput.muted ? "IoVolumeMuteOutline" : "IoVolumeHighOutline"} />
    </button>
    <input
      type="range"
      data-skin="flat"
      value={defaultOutput.volume * 100}
      oninput={(e) => {
        setVolumeThrottled(defaultOutput.id, Number(e.currentTarget.value) / 100);
      }}
      min={0}
      max={100}
      step={1}
    />
    <span class="quick-settings-percentage">
      {Math.round(defaultOutput.volume * 100)}%
    </span>
  </div>
{/if}

{#if defaultInput}
  {#if state.mediaInputs.length > 1}
    <select
      class="quick-settings-device"
      data-skin="default"
      value={defaultInput.id}
      aria-label={$t("input_device")}
      onchange={(e) => setDefaultDevice(e.currentTarget.value)}
    >
      {#each state.mediaInputs as device (device.id)}
        <option value={device.id}>{device.name}</option>
      {/each}
    </select>
  {/if}
  <div class="quick-settings-item">
    <button data-skin="transparent" onclick={() => toggleMute(defaultInput!.id)}>
      <Icon iconName={defaultInput.muted ? "BiMicrophoneOff" : "BiMicrophone"} />
    </button>
    <input
      type="range"
      data-skin="flat"
      value={defaultInput.volume * 100}
      oninput={(e) => {
        setVolumeThrottled(defaultInput.id, Number(e.currentTarget.value) / 100);
      }}
      min={0}
      max={100}
      step={1}
    />
    <span class="quick-settings-percentage">
      {Math.round(defaultInput.volume * 100)}%
    </span>
  </div>
{/if}
