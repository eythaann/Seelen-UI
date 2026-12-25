import type { WlanBssEntry } from "@seelen-ui/lib/types";

export const SCAN_INTERVAL_MS = 2000;

/** Time a network can be missing from the scans before being removed from the list. */
export const MISSING_TIMEOUT_MS = SCAN_INTERVAL_MS * 3;

export interface SeenWlanEntry {
  entry: WlanBssEntry;
  lastSeen: number;
}

/**
 * Merges a scan report into the known networks. Some drivers flush their cache when a scan starts,
 * so a report can be empty or partial: networks missing from it are kept until they time out.
 */
export function mergeScan(
  seen: SeenWlanEntry[],
  scanned: WlanBssEntry[],
  now: number,
): SeenWlanEntry[] {
  const bssids = new Set(scanned.map((entry) => entry.bssid));
  const hasConnected = scanned.some((entry) => entry.connected);

  const missing = seen
    .filter(({ entry, lastSeen }) => !bssids.has(entry.bssid) && now - lastSeen < MISSING_TIMEOUT_MS)
    // the report already has the current connection, the missing one is outdated
    .map((item) =>
      hasConnected && item.entry.connected ? { ...item, entry: { ...item.entry, connected: false } } : item
    );

  return [...scanned.map((entry) => ({ entry, lastSeen: now })), ...missing];
}

/** Signal strength as the 4 levels shown by the Wi-Fi icons, from 0 (none) to 3 (full). */
export function signalLevel(signal: number): 0 | 1 | 2 | 3 {
  if (signal > 75) return 3;
  if (signal > 50) return 2;
  if (signal > 25) return 1;
  return 0;
}

/**
 * Strongest first. Compares levels instead of the raw signal, as it varies a little on every scan
 * and the networks would be constantly swapping places.
 */
export function compareGroups(a: WlanBssEntry[], b: WlanBssEntry[]): number {
  const levelA = signalLevel(Math.max(...a.map((e) => e.signal)));
  const levelB = signalLevel(Math.max(...b.map((e) => e.signal)));
  return levelB - levelA || (a[0]?.ssid ?? "").localeCompare(b[0]?.ssid ?? "");
}
