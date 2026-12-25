import assert from "node:assert/strict";
import { test } from "node:test";
import type { WlanBssEntry } from "@seelen-ui/lib/types";
import { compareGroups, mergeScan, MISSING_TIMEOUT_MS } from "./scan.ts";

function network(overrides: Partial<WlanBssEntry>): WlanBssEntry {
  return {
    ssid: "Home",
    bssid: "00:00:00:00:00:01",
    channelFrequency: 5_180_000,
    channel: 36,
    band: "5GHz",
    signal: 80,
    rssi: -50,
    phyType: "802.11ax (Wi-Fi 6)",
    bandwidth: null,
    known: false,
    secured: true,
    auth: "WPA2-Personal",
    cipher: "AES-CCMP",
    connected: false,
    ...overrides,
  };
}

const home = network({ ssid: "Home", bssid: "a" });
const cafe = network({ ssid: "Cafe", bssid: "b" });

function ssids(seen: ReturnType<typeof mergeScan>) {
  return seen.map(({ entry }) => entry.ssid).toSorted();
}

test("an empty or partial report does not remove the networks already listed", () => {
  let seen = mergeScan([], [home, cafe], 0);
  seen = mergeScan(seen, [], 2000);
  assert.deepEqual(ssids(seen), ["Cafe", "Home"]);
  seen = mergeScan(seen, [cafe], 2200);
  assert.deepEqual(ssids(seen), ["Cafe", "Home"]);
});

test("a network missing for too long is removed", () => {
  let seen = mergeScan([], [home, cafe], 0);
  seen = mergeScan(seen, [cafe], MISSING_TIMEOUT_MS - 1);
  assert.deepEqual(ssids(seen), ["Cafe", "Home"]);
  seen = mergeScan(seen, [cafe], MISSING_TIMEOUT_MS);
  assert.deepEqual(ssids(seen), ["Cafe"]);
});

test("a network in the report replaces its previous state", () => {
  let seen = mergeScan([], [network({ bssid: "a", connected: true })], 0);
  seen = mergeScan(seen, [network({ bssid: "a", connected: false, signal: 30 })], 100);
  assert.equal(seen.length, 1);
  assert.equal(seen[0]!.entry.connected, false);
  assert.equal(seen[0]!.entry.signal, 30);
});

test("a missing network stays connected only until another one is", () => {
  let seen = mergeScan([], [network({ ssid: "Home", bssid: "a", connected: true })], 0);
  seen = mergeScan(seen, [], 100);
  assert.equal(seen[0]!.entry.connected, true);

  seen = mergeScan(seen, [network({ ssid: "Cafe", bssid: "b", connected: true })], 200);
  assert.deepEqual(
    seen.filter(({ entry }) => entry.connected).map(({ entry }) => entry.ssid),
    ["Cafe"],
  );
});

test("small signal changes do not reorder the networks", () => {
  const order = (homeSignal: number, cafeSignal: number) =>
    [[network({ ssid: "Home", signal: homeSignal })], [network({ ssid: "Cafe", signal: cafeSignal })]]
      .toSorted(compareGroups)
      .map((group) => group[0]!.ssid);

  assert.deepEqual(order(90, 88), ["Cafe", "Home"]);
  assert.deepEqual(order(88, 90), ["Cafe", "Home"]);
  assert.deepEqual(order(90, 40), ["Home", "Cafe"]);
});
