import { convertFileSrc } from "@tauri-apps/api/core";
import DOMPurify from "dompurify";
import { cx } from "libs/ui/react/utils/styling.ts";
import { useEffect } from "preact/hooks";
import { BackgroundByLayersV2 } from "libs/ui/react/components/BackgroundByLayers/infra.tsx";

import type { BaseProps } from "../types";
import { getWallpaperStyles } from "../utils.ts";
import cs from "../index.module.css";

// only letters and numbers are kept in the key; dots become dashes (e.g. `waves.svg` -> `waves-svg`)
function assetKeyToVar(key: string): string {
  return key.replace(/\./g, "-").replace(/[^a-zA-Z0-9-]/g, "");
}

// remote assets keep their url; local ones are served through the tauri asset protocol
function resolveAssetUrl(location: string): string {
  return location.includes("://") ? location : convertFileSrc(location);
}

// exposes each wallpaper asset as a `--wallpaper-asset--<key>: url(...)` css variable
function getAssetStyles(assets: Record<string, string> | undefined): string {
  return Object.entries(assets ?? {})
    .map(([key, location]) => `--wallpaper-asset--${assetKeyToVar(key)}: url("${resolveAssetUrl(location)}")`)
    .join("; ");
}

export function ThemedWallpaper({
  definition,
  config,
  onLoad,
}: Pick<BaseProps, "definition" | "config" | "onLoad">) {
  useEffect(() => {
    onLoad?.();
  }, []);

  if (!definition || !config) {
    return (
      <div className={cx(cs.wallpaper, cs.defaultWallpaper)}>
        <BackgroundByLayersV2 />
      </div>
    );
  }

  const safeHtml = DOMPurify.sanitize(definition.html || "");
  const safeCss = (definition.css || "").replace(/<\/style/gi, "<\\/style");

  const wallpaperStyle = [getAssetStyles(definition.assets), getWallpaperStyles(config)]
    .filter(Boolean)
    .join("; ");

  return (
    <div id={definition.id} className={cs.wallpaper} style={wallpaperStyle}>
      <style>{`@scope { ${safeCss} }`}</style>
      <BackgroundByLayersV2 />
      <div dangerouslySetInnerHTML={{ __html: safeHtml }} />
    </div>
  );
}
