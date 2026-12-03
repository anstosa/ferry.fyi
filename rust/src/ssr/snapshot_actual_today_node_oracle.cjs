"use strict";

const assert = require("node:assert/strict");
const {
  createPublicSsrSnapshotLoader,
} = require("../../../server/ssr/publicSnapshot.ts");

const fixedClock = new Date("2026-07-28T18:00:00Z");

// Build the complete actual Terminal shape consumed by toTerminal.
function terminal(id, mateIds) {
  return {
    abbreviation: id,
    bulletins: [],
    cameras: [],
    hasElevator: false,
    hasFood: false,
    hasOverheadLoading: false,
    hasRestroom: true,
    hasWaitingRoom: false,
    id,
    info: {},
    location: {
      address: null,
      latitude: 47.9,
      link: null,
      longitude: -122.3,
    },
    mates: mateIds.map((mateId) => ({
      abbreviation: mateId,
      id: mateId,
      name: `Terminal ${mateId}`,
    })),
    name: `Terminal ${id}`,
    popularity: 0.5,
    routes: {},
    terminalUrl: null,
    vesselWatchUrl: null,
    waitTimes: [],
  };
}

// Observe the actual full Today loader using only inert injected services.
async function observe(mateIds, expectedMate) {
  const trace = [];
  const all = Object.fromEntries(
    ["5", ...mateIds].map((id) => [id, terminal(id, id === "5" ? mateIds : [])])
  );
  let scheduleIndex = 0;
  const load = createPublicSsrSnapshotLoader({
    monotonicClock: () => 0,
    services: {
      async getAdCreative() {
        assert.fail("Today does not read ads");
      },
      async getCameraFrames() {
        assert.fail("Today does not read frames");
      },
      async getContent() {
        trace.push("notices");
        return {
          announcements: [],
          crawlerPolicy: { aiCrawlers: "allow", disallowPaths: [] },
          leaderboardIndexingEnabled: true,
          leaderboardSharingEnabled: true,
          maintenance: { enabled: false, message: "" },
        };
      },
      async getFareCatalog() {
        assert.fail("Today does not read fares");
      },
      async getLeaderboard() {
        assert.fail("Today does not read leaderboards");
      },
      async getPublicLeaderboardsEnabled() {
        assert.fail("Today does not read features");
      },
      async getSchedule(request) {
        const name =
          scheduleIndex++ === 0 ? "schedule-current" : "schedule-next";
        trace.push(name);
        assert.equal(request.departingId, "5");
        assert.equal(request.arrivingId, expectedMate);
        return { status: "not-found" };
      },
      async getTerminals() {
        trace.push("terminals");
        return all;
      },
      async getVessels() {
        assert.fail("Today does not read vessels");
      },
      async getWsfStatus() {
        trace.push("wsf");
        return { coreReady: true, offline: false, warming: false };
      },
    },
  });
  const result = await load({
    absoluteUrl: "https://ferry.fyi/today",
    contentRevision: "fixture",
    fixedClock,
    release: { commit: "fixture", deployedAt: fixedClock.toISOString() },
  });
  assert.equal(result.classification, "snapshot");
  assert.equal(result.snapshot.sources.route.value.mate.id, expectedMate);
  assert.deepEqual(trace, [
    "terminals",
    "schedule-current",
    "schedule-next",
    "wsf",
    "notices",
  ]);
  return trace;
}

// Freeze preferred eligible order and first-mate fallback against the actual loader.
async function main() {
  for (const [name, mates, expected] of [
    ["preferred-246", ["14", "246", "10"], "246"],
    ["preferred-10", ["14", "10", "246"], "10"],
    ["fallback-first", ["14"], "14"],
  ]) {
    const trace = await observe(mates, expected);
    process.stdout.write(
      `ACTUAL_TODAY_CASE ${name}\t${expected}\t${trace.join(",")}\n`
    );
  }
}

main().catch((error) => {
  console.error(error);
  process.exitCode = 1;
});
