import type { WlanBssEntry } from "@seelen-ui/lib/types";

/**
 * Retain BSSIDs across empty or partial driver cache flushes for three 2-second
 * scan cycles before expiring networks that are genuinely gone (#2127).
 */
export const WIFI_STALE_AFTER_MS = 6_000;

export interface CachedWlanEntry {
  entry: WlanBssEntry;
  lastSeenMs: number;
}

export interface WlanMergeResult {
  cache: Map<string, CachedWlanEntry>;
  entries: WlanBssEntry[];
}

export interface GroupedWlanEntries {
  connected: [WlanBssEntry, ...WlanBssEntry[]] | undefined;
  known: [WlanBssEntry, ...WlanBssEntry[]][];
  unknown: [WlanBssEntry, ...WlanBssEntry[]][];
  hidden: WlanBssEntry[];
}

/** Matches the four Wi-Fi signal icon buckets used by `WlanEntry.svelte`. */
export function signalBars(signal: number): number {
  if (signal > 75) return 4;
  if (signal > 50) return 3;
  if (signal > 25) return 2;
  return 1;
}

/**
 * Merges a WLAN scan snapshot by BSSID without letting an empty or partial
 * snapshot (common when drivers flush their BSS cache on `WlanScan`) wipe the
 * list. Entries missing from snapshots expire once older than `staleAfterMs`.
 */
export function mergeWlanEntries(
  previous: ReadonlyMap<string, CachedWlanEntry>,
  payload: readonly WlanBssEntry[],
  nowMs: number,
  staleAfterMs = WIFI_STALE_AFTER_MS,
): WlanMergeResult {
  const next = new Map<string, CachedWlanEntry>();
  const hasConnectedInPayload = payload.some((entry) => entry.connected);

  for (const [bssid, cached] of previous) {
    if (nowMs - cached.lastSeenMs < staleAfterMs) {
      next.set(
        bssid,
        hasConnectedInPayload && cached.entry.connected
          ? { ...cached, entry: { ...cached.entry, connected: false } }
          : cached,
      );
    }
  }

  for (const entry of payload) {
    next.set(entry.bssid, { entry, lastSeenMs: nowMs });
  }

  return {
    cache: next,
    entries: Array.from(next.values(), (cached) => cached.entry),
  };
}

function compareBssEntries(a: WlanBssEntry, b: WlanBssEntry): number {
  if (a.connected !== b.connected) {
    return Number(b.connected) - Number(a.connected);
  }
  const barDiff = signalBars(b.signal) - signalBars(a.signal);
  if (barDiff !== 0) return barDiff;
  return a.bssid.localeCompare(b.bssid);
}

/**
 * Groups WLAN entries by SSID and sorts deterministically by signal bars
 * descending, then SSID (or BSSID for hidden networks) ascending so small RSSI
 * fluctuations between scans do not reorder the popup list (#2127).
 */
export function groupAndSortWlanEntries(entries: readonly WlanBssEntry[]): GroupedWlanEntries {
  const hidden = entries.filter((e) => !e.ssid).toSorted(compareBssEntries);

  const grouped: Record<string, [WlanBssEntry, ...WlanBssEntry[]]> = {};
  for (const entry of entries) {
    if (!entry.ssid) continue;
    const existing = grouped[entry.ssid];
    if (!existing) {
      grouped[entry.ssid] = [entry];
      continue;
    }
    existing.push(entry);
    existing.sort(compareBssEntries);
  }

  const sorted = Object.values(grouped).toSorted((a, b) => {
    const barsA = Math.max(...a.map((e) => signalBars(e.signal)));
    const barsB = Math.max(...b.map((e) => signalBars(e.signal)));
    if (barsB !== barsA) return barsB - barsA;
    return a[0].ssid!.localeCompare(b[0].ssid!);
  });

  const connected = sorted.find((group) => group.some((e) => e.connected));
  const known = sorted.filter(
    (group) => group.every((e) => !e.connected) && group.some((e) => e.known),
  );
  const unknown = sorted.filter(
    (group) => group.every((e) => !e.connected) && group.every((e) => !e.known),
  );

  return { connected, known, unknown, hidden };
}
