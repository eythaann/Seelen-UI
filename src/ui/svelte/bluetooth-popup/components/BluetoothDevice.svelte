<script lang="ts">
  import type { BluetoothDevice, DevicePairingNeededAction } from "@seelen-ui/lib/types";
  import { invoke, SeelenCommand } from "@seelen-ui/lib";
  import Icon from "libs/ui/svelte/components/Icon/Icon.svelte";
  import { t } from "../i18n";
  import { getBatteryIconName, getIconNameForBTDevice } from "libs/ui/svelte/utils/bluetoothIcons";
  import { BluetoothOperation, globalState } from "../state.svelte";

  interface Props {
    device: BluetoothDevice;
  }
  let { device }: Props = $props();

  let selected = $derived(globalState.selectedDeviceId === device.id);
  let loading = $derived(globalState.loadingDeviceId === device.id);
  let error = $state<unknown>(null);

  let pairingAction = $state<DevicePairingNeededAction | null>(null);

  let pinInput = $state("");
  let usernameInput = $state("");
  let passwordInput = $state("");

  $effect(() => {
    if (!selected) {
      handleCancelPair();
      error = null;
    }
  });

  async function withLoading(operation: BluetoothOperation, fn: () => Promise<void>) {
    globalState.loadingDeviceId = device.id;
    globalState.loadingOperation = operation;
    error = null;
    try {
      await fn();
    } catch (e) {
      console.error(e);
      error = e;
    } finally {
      if (globalState.loadingDeviceId === device.id) {
        globalState.loadingDeviceId = null;
        globalState.loadingOperation = null;
      }
    }
  }

  async function handleConnect() {
    await withLoading(BluetoothOperation.Connecting, async () => {
      await invoke(SeelenCommand.ConnectBluetoothDevice, { id: device.id });
    });
  }

  async function handleDisconnect() {
    await withLoading(BluetoothOperation.Disconnecting, async () => {
      await invoke(SeelenCommand.DisconnectBluetoothDevice, { id: device.id });
    });
  }

  async function handleForget() {
    await withLoading(BluetoothOperation.Unpairing, async () => {
      await invoke(SeelenCommand.ForgetBluetoothDevice, { id: device.id });
    });
  }

  async function handleTriggerPair() {
    if (pairingAction) {
      await withLoading(BluetoothOperation.Pairing, async () => {
        await invoke(SeelenCommand.ConfirmBluetoothDevicePairing, {
          id: device.id,
          answer: {
            accept: true,
            pin: pinInput || null,
            username: usernameInput || null,
            password: passwordInput || null,
            address: null,
          },
        });
        pairingAction = null;
      });
    } else {
      await withLoading(BluetoothOperation.Pairing, async () => {
        pairingAction = await invoke(SeelenCommand.RequestPairBluetoothDevice, {
          id: device.id,
        });
      });
    }

    pinInput = "";
    usernameInput = "";
    passwordInput = "";
  }

  async function handleCancelPair() {
    if (pairingAction) {
      await invoke(SeelenCommand.ConfirmBluetoothDevicePairing, {
        id: device.id,
        answer: {
          accept: false,
          pin: null,
          username: null,
          password: null,
          address: null,
        },
      }).catch((e) => {
        console.error("Cancel pairing error:", e);
      });
    }

    pairingAction = null;
    pinInput = "";
    usernameInput = "";
    passwordInput = "";
  }

  function getPairingMessage(): string {
    if (!pairingAction) return "";
    switch (pairingAction.needs) {
      case "ProvidePin":
        return $t("provide_pin");
      case "ConfirmPinMatch":
        return $t("confirm_pin");
      case "DisplayPin":
        return $t("display_pin");
      case "ConfirmOnly":
        return $t("confirm_only");
      case "ProvidePasswordCredential":
        return $t("provide_password");
      case "ProvideAddress":
        return $t("provide_address");
      case "None":
        return "";
    }
  }

  function showPairingFields(): boolean {
    if (!selected || !pairingAction || loading) {
      return false;
    }
    const action = pairingAction;
    return (
      action.needs === "ProvidePin" ||
      action.needs === "ConfirmPinMatch" ||
      action.needs === "DisplayPin" ||
      action.needs === "ProvidePasswordCredential"
    );
  }

  function getDeviceTooltip(): string {
    if (device.appearance) {
      return `${device.appearance.category} - ${device.appearance.subcategory}`;
    }
    return `${device.class.major} - ${device.class.minor}`;
  }

  function formatAddress(address: number): string {
    return address
      .toString(16)
      .padStart(12, "0")
      .match(/.{1,2}/g)!
      .join(":")
      .toUpperCase();
  }

  const showExtraInfo = $derived(selected && globalState.isDevtoolsEnabled);
  const extraInfo = $derived.by(() => {
    const info = [{ label: "Address", value: formatAddress(device.address) }];
    if (device.classRaw != null) {
      info.push({ label: "Class", value: `0x${device.classRaw.toString(16).toUpperCase()}` });
    }
    if (device.appearanceRaw != null) {
      info.push({
        label: "Appearance",
        value: `0x${device.appearanceRaw.toString(16).toUpperCase()}`,
      });
    }
    return info;
  });
</script>

<div
  class="bt-device"
  class:bt-device-selected={selected}
  onclick={() => {
    if (!selected) {
      globalState.selectedDeviceId = device.id;
    }
  }}
  role="button"
  tabindex="0"
  onkeydown={(e) => {
    if (e.key === "Enter" || e.key === " ") {
      globalState.selectedDeviceId = device.id;
    }
  }}
>
  <div class="bt-device-info">
    <Icon iconName={device.connected ? "TbBluetoothConnected" : "TbBluetooth"} />
    <span class="bt-device-name">{device.name}</span>

    {#if device.isLowEnergy}
      <Icon iconName="MdOutlineEnergySavingsLeaf" title={$t("lowenergy")} />
    {/if}

    <Icon iconName={getIconNameForBTDevice(device) as any} title={getDeviceTooltip()} />

    {#if device.batteryLevel != null}
      <span class="bt-device-battery" title={`${device.batteryLevel}%`}>
        <Icon iconName={getBatteryIconName(device.batteryLevel) as any} />
      </span>
    {/if}
  </div>

  {#if showExtraInfo}
    <ul class="bt-device-extra-info">
      {#each extraInfo as info (info.label)}
        <li><b>{info.label}</b> {info.value}</li>
      {/each}
    </ul>
  {/if}

  {#if selected}
    {#if loading}
      <div class="bt-device-loading">{$t(globalState.loadingOperation ?? "pairing")}</div>
    {/if}

    {#if showPairingFields()}
      <div class="bt-device-pairing">
        <div class="bt-device-pairing-message">
          {getPairingMessage()}
        </div>

        {#if pairingAction?.needs === "ProvidePin"}
          <input
            type="text"
            data-skin="default"
            class:error
            bind:value={pinInput}
            placeholder="PIN"
          />
        {/if}

        {#if pairingAction?.needs === "ConfirmPinMatch" || pairingAction?.needs === "DisplayPin"}
          <div class="bt-device-pin-display">
            {pairingAction.pin || ""}
          </div>
        {/if}

        {#if pairingAction?.needs === "ProvidePasswordCredential"}
          <input
            type="text"
            data-skin="default"
            class:error
            bind:value={usernameInput}
            placeholder={$t("username")}
          />
          <input
            type="password"
            data-skin="default"
            class:error
            bind:value={passwordInput}
            placeholder={$t("password")}
          />
        {/if}
      </div>
    {/if}

    {#if !loading}
      <div class="bt-device-actions">
        {#if device.paired}
          {#if device.canConnect}
            <button data-skin="solid" onclick={handleConnect} disabled={loading}>
              {$t("connect")}
            </button>
          {/if}

          {#if device.canDisconnect}
            <button data-skin="default" onclick={handleDisconnect} disabled={loading}>
              {$t("disconnect")}
            </button>
          {/if}

          <button data-skin="default" onclick={handleForget} disabled={loading}>
            {$t("unpair")}
          </button>
        {:else}
          {#if pairingAction}
            <button data-skin="default" onclick={handleCancelPair} disabled={loading}>
              {$t("cancel")}
            </button>
          {/if}

          <button data-skin="solid" onclick={handleTriggerPair} disabled={loading}>
            {pairingAction ? $t("confirm") : $t("pair")}
          </button>
        {/if}
      </div>
    {/if}

    {#if error}
      <div class="bt-device-error">
        {$t("pairing_failed")}
      </div>
    {/if}
  {/if}
</div>
