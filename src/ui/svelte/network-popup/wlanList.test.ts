import assert from "node:assert/strict";
import { test } from "node:test";
import type { WlanBssEntry } from "@seelen-ui/lib/types";
import {
  type CachedWlanEntry,
  groupAndSortWlanEntries,
  mergeWlanEntries,
  signalBars,
  WIFI_STALE_AFTER_MS,
} from "./wlanList.ts";

function bss(overrides: Partial<WlanBssEntry> & { bssid: string }): WlanBssEntry {
  return {
    ssid: "HomeWiFi",
    channelFrequency: 5_180_000,
    channel: 36,
    band: "5GHz",
    signal: 80,
    rssi: -55,
    phyType: "802.11ax (Wi-Fi 6)",
    bandwidth: "80MHz",
    known: false,
    secured: true,
    auth: "WPA2-Personal",
    cipher: "AES-CCMP",
    connected: false,
    ...overrides,
  };
}

test("signalBars matches WlanEntry icon thresholds", () => {
  assert.equal(signalBars(76), 4);
  assert.equal(signalBars(75), 3);
  assert.equal(signalBars(51), 3);
  assert.equal(signalBars(50), 2);
  assert.equal(signalBars(26), 2);
  assert.equal(signalBars(25), 1);
});

test("mergeWlanEntries preserves cached entries across empty and partial scans", () => {
  const apA = bss({ bssid: "aa:aa", ssid: "Alpha", signal: 80 });
  const apB = bss({ bssid: "bb:bb", ssid: "Beta", signal: 60 });

  const initial = mergeWlanEntries(new Map<string, CachedWlanEntry>(), [apA, apB], 1_000);
  assert.deepEqual(initial.entries.map((e) => e.bssid), ["aa:aa", "bb:bb"]);

  // Driver flushed its BSS cache right after WlanScan
  const flushed = mergeWlanEntries(initial.cache, [], 1_012);
  assert.deepEqual(flushed.entries.map((e) => e.bssid), ["aa:aa", "bb:bb"]);

  // Partial refill updates Alpha and keeps Beta until staleAfterMs passes
  const apAUpdated = bss({ bssid: "aa:aa", ssid: "Alpha", signal: 85 });
  const partial = mergeWlanEntries(flushed.cache, [apAUpdated], 1_225);
  assert.equal(partial.entries.length, 2);
  assert.equal(partial.cache.get("aa:aa")?.entry.signal, 85);
  assert.equal(partial.cache.get("bb:bb")?.entry.signal, 60);
});

test("mergeWlanEntries expires missing entries after staleAfterMs", () => {
  const apA = bss({ bssid: "aa:aa", ssid: "Alpha" });
  const apB = bss({ bssid: "bb:bb", ssid: "Beta" });

  const initial = mergeWlanEntries(new Map(), [apA, apB], 1_000);
  const refreshed = mergeWlanEntries(initial.cache, [apA], 4_000);
  assert.equal(refreshed.entries.length, 2);

  const expired = mergeWlanEntries(refreshed.cache, [], 1_000 + WIFI_STALE_AFTER_MS);
  assert.deepEqual(expired.entries.map((e) => e.bssid), ["aa:aa"]);

  const allExpired = mergeWlanEntries(expired.cache, [], 4_000 + WIFI_STALE_AFTER_MS);
  assert.equal(allExpired.entries.length, 0);
});

test("groupAndSortWlanEntries keeps order stable across small signal jitter", () => {
  const first = groupAndSortWlanEntries([
    bss({ bssid: "11:11", ssid: "Zulu", signal: 82 }),
    bss({ bssid: "22:22", ssid: "Alpha", signal: 78 }),
    bss({ bssid: "33:33", ssid: "Echo", signal: 60, known: true }),
    bss({ bssid: "44:44", ssid: "Home", signal: 90, connected: true }),
    bss({ bssid: "55:55", ssid: null, signal: 40 }),
  ]);

  const jittered = groupAndSortWlanEntries([
    bss({ bssid: "11:11", ssid: "Zulu", signal: 77 }),
    bss({ bssid: "22:22", ssid: "Alpha", signal: 86 }),
    bss({ bssid: "33:33", ssid: "Echo", signal: 60, known: true }),
    bss({ bssid: "44:44", ssid: "Home", signal: 90, connected: true }),
    bss({ bssid: "55:55", ssid: null, signal: 40 }),
  ]);

  assert.equal(first.connected?.[0].ssid, "Home");
  assert.deepEqual(first.known.map((g) => g[0].ssid), ["Echo"]);
  assert.deepEqual(first.unknown.map((g) => g[0].ssid), ["Alpha", "Zulu"]);
  assert.deepEqual(jittered.unknown.map((g) => g[0].ssid), ["Alpha", "Zulu"]);
  assert.deepEqual(first.hidden.map((e) => e.bssid), ["55:55"]);
});

test("mergeWlanEntries clears stale connected flag when another BSSID connects", () => {
  const oldHome = bss({ bssid: "aa:aa", ssid: "Home", connected: true, known: true });
  const newOffice = bss({ bssid: "bb:bb", ssid: "Office", connected: true, known: true });

  const initial = mergeWlanEntries(new Map(), [oldHome], 1_000);
  const switched = mergeWlanEntries(initial.cache, [newOffice], 1_500);

  assert.equal(switched.cache.get("aa:aa")?.entry.connected, false);
  assert.equal(switched.cache.get("bb:bb")?.entry.connected, true);
});

test("groupAndSortWlanEntries keeps connected AP first even if a cached peer is stronger", () => {
  const weakerConnected = bss({ bssid: "bb:bb", ssid: "Corp", signal: 40, connected: true, known: true });
  const strongerUnconnected = bss({ bssid: "aa:aa", ssid: "Corp", signal: 90, connected: false, known: true });

  const grouped = groupAndSortWlanEntries([strongerUnconnected, weakerConnected]);
  assert.equal(grouped.connected?.[0].bssid, "bb:bb");
  assert.equal(grouped.connected?.[0].connected, true);
});
