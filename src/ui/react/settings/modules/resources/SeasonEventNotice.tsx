import { ResourceText } from "libs/ui/react/components/ResourceText/index.tsx";
import { Alert } from "antd";
import { useTranslation } from "react-i18next";

import { runningSeasonEvent } from "../../state/resources.ts";

/**
 * Banner shown on the theme/wallpaper pages while a seasonal event is taking them over.
 * Renders nothing when no event is active.
 */
export function SeasonEventNotice() {
  const { t } = useTranslation();
  const event = runningSeasonEvent.value;
  if (!event) {
    return null;
  }

  return (
    <Alert
      type="info"
      showIcon
      icon={
        <span
          style={{ display: "inline-flex", width: 22, height: 22 }}
          // the event ships its own svg markup
          dangerouslySetInnerHTML={{ __html: event.iconSvg }}
        />
      }
      title={<ResourceText text={event.title} />}
      description={
        <>
          <div>
            <ResourceText text={event.message} />
          </div>
          <div style={{ marginTop: 4, opacity: 0.8 }}>{t("resources.season_event_locked")}</div>
        </>
      }
      style={{ marginBottom: 12 }}
    />
  );
}
