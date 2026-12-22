import { invoke, SeelenCommand } from "@seelen-ui/lib";
import { Icon } from "libs/ui/react/components/Icon/index.tsx";
import { Button, Select, Switch, Tooltip } from "antd";
import { useTranslation } from "react-i18next";

import { EnvConfig } from "../shared/config/infra.ts";
import cs from "./infra.module.css";

import {
  $backupStatus,
  getBackupSyncEnabled,
  getDrpc,
  getSeasonEvents,
  getStreamingMode,
  getUpdaterSettings,
  patchUpdaterSettings,
  setBackupSyncEnabled,
  setDrpc,
  setSeasonEvents,
  setStreamingMode,
} from "./application.ts";

import { SettingsGroup, SettingsOption, SettingsSubGroup } from "../../components/SettingsBox/index.tsx";
import { UpdateChannel } from "@seelen-ui/lib/types";
import { SessionView } from "./session/infra.tsx";
import { session } from "../../state/session.ts";

const installInfo = await invoke(SeelenCommand.GetInstallationInformation);
const isDevMode = installInfo.isDev;
const isFixed = installInfo.isFixedRuntime;
// Only the NSIS installer build self-updates through the Tauri updater; every other distribution
// (MSIX via the Store, Steam, portable) updates by other means.
const isNsisInstall = installInfo.bundledUsing === "Nsis";

export function Information() {
  const drpc = getDrpc();
  const streamingMode = getStreamingMode();
  const seasonEvents = getSeasonEvents();
  const updaterSettings = getUpdaterSettings();
  const backupSyncEnabled = getBackupSyncEnabled();
  const backupStatus = $backupStatus.value;

  const { t } = useTranslation();

  function onToggleDrpc(value: boolean) {
    setDrpc(value);
  }

  function onToggleStreamingMode(value: boolean) {
    setStreamingMode(value);
  }

  function onChangeUpdateChannel(channel: UpdateChannel) {
    patchUpdaterSettings({ channel });
  }

  function onToggleBackupSync(value: boolean) {
    setBackupSyncEnabled(value);
  }

  const lastSyncLabel = backupStatus.lastSync
    ? new Date(backupStatus.lastSync).toLocaleString()
    : t("extras.backup_never_synced");

  return (
    <div className={cs.info}>
      <div className={cs.sessionContainer}>
        <SessionView />
      </div>

      <SettingsGroup>
        <SettingsSubGroup label="Seelen UI">
          <SettingsOption
            label={t("extras.version")}
            description={isFixed ? t("extras.version_fixed") : false}
            action={
              <span className={cs.version}>
                v{EnvConfig.version} {isDevMode && "(dev)"} ({installInfo.bundledUsing.toLowerCase()})
                {isFixed && " (fixed)"}
              </span>
            }
          />

          {!isFixed && isNsisInstall && (
            <SettingsOption
              label={t("update.channel")}
              action={
                <Select
                  value={updaterSettings.channel}
                  onChange={onChangeUpdateChannel}
                  options={Object.values(UpdateChannel).map((c) => ({
                    value: c,
                    label: c,
                  }))}
                />
              }
            />
          )}
        </SettingsSubGroup>
      </SettingsGroup>

      {session.value && (
        <SettingsGroup>
          <SettingsSubGroup
            label={
              <SettingsOption
                label={t("extras.backup_group")}
                action={<span className={cs.version}>{lastSyncLabel}</span>}
              />
            }
          >
            <SettingsOption
              label={t("extras.backup_sync")}
              description={t("extras.backup_sync_description")}
              action={<Switch value={backupSyncEnabled} onChange={onToggleBackupSync} />}
            />
          </SettingsSubGroup>
        </SettingsGroup>
      )}

      <SettingsGroup>
        <SettingsOption
          label={t("extras.discord_rpc")}
          description={t("extras.discord_rpc_description")}
          action={<Switch value={drpc} onChange={onToggleDrpc} />}
        />

        <SettingsOption
          label={t("extras.streaming_mode")}
          description={t("extras.streaming_mode_description")}
          action={<Switch value={streamingMode} onChange={onToggleStreamingMode} />}
        />

        <SettingsOption
          label={t("extras.season_events")}
          description={t("extras.season_events_description")}
          action={<Switch value={seasonEvents} onChange={setSeasonEvents} />}
        />
      </SettingsGroup>

      <SettingsGroup>
        <SettingsOption>
          <b style={{ display: "flex", alignItems: "center", gap: "4px" }}>
            {t("extras.clear_icons")}
            <Tooltip title={t("extras.clear_icons_tooltip")}>
              <Icon iconName="LuCircleHelp" />
            </Tooltip>
          </b>
          <Button
            type="dashed"
            danger
            onClick={() => invoke(SeelenCommand.StateDeleteCachedIcons)}
            style={{ width: "50px" }}
          >
            <Icon iconName="IoReload" size={12} />
          </Button>
        </SettingsOption>
      </SettingsGroup>

      <SettingsGroup>
        <SettingsOption>
          <b>{t("extras.relaunch")}</b>
          <Button type="dashed" onClick={() => invoke(SeelenCommand.AppRestart)} style={{ width: "50px" }}>
            <Icon iconName="IoReload" size={12} />
          </Button>
        </SettingsOption>
        <SettingsOption>
          <b>{t("extras.exit")}</b>
          <Button type="dashed" danger onClick={() => invoke(SeelenCommand.AppExit)} style={{ width: "50px" }}>
            <Icon iconName="IoClose" />
          </Button>
        </SettingsOption>
      </SettingsGroup>
    </div>
  );
}
