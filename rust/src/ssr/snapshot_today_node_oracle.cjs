// observe canonical Today orchestration through the actual typescript loader
const assert = require("node:assert/strict");
const { createInterface } = require("node:readline");
const process = require("node:process");

const {
  createPublicSsrSnapshotLoader,
} = require("../../../server/ssr/publicSnapshot.ts");

// construct one terminal record accepted by the canonical public projection
function terminal(id, mateIds) {
  return {
    abbreviation: id,
    bulletins: [],
    cameras: [],
    hasElevator: false,
    hasFood: false,
    hasOverheadLoading: false,
    hasRestroom: true,
    hasWaitingRoom: true,
    id,
    info: {},
    location: { latitude: 47.9, longitude: -122.3 },
    mates: mateIds.map((mateId) => ({
      abbreviation: mateId,
      id: mateId,
      name: mateId,
    })),
    name: id,
    popularity: 1,
    routes: {},
    waitTimes: [],
  };
}

// construct the record-shaped terminal store used before grouped effects
function terminals(mateIds) {
  return Object.fromEntries(
    [
      terminal("5", mateIds),
      terminal("10", []),
      terminal("246", []),
      terminal("14", []),
    ].map((value) => [value.id, value])
  );
}

// construct one minimal canonical available schedule result
function available(date, arrivingId, clock, sourceUpdatedAt) {
  return {
    schedule: {
      date,
      key: `5-${arrivingId}-${date}`,
      mateId: arrivingId,
      slots: [],
      sourceUpdatedAt,
      terminalId: "5",
      validRange: null,
    },
    status: "available",
    timestamp: Math.floor(clock / 1000),
  };
}

// return one reviewed host, clock, mate, and source-status scenario
function scenario(name) {
  switch (name) {
    case "status-available-first-eligible":
      return {
        clock: Date.parse("2026-07-28T12:00:00.000Z"),
        current: "available",
        host: "https://howmanyboats.today/",
        mateIds: ["14", "246", "10"],
        next: "available",
        notices: {
          announcements: [],
          maintenance: { enabled: false, message: "" },
        },
        wsf: { coreReady: true, offline: false },
      };
    case "ferry-transient-priority":
      return {
        clock: Date.parse("2026-01-01T10:30:00.000Z"),
        current: "warming",
        host: "https://ferry.fyi/today",
        mateIds: ["14", "10", "246"],
        next: "refreshing",
        notices: {
          announcements: [{ body: "Open", id: "notice", title: "Update" }],
          maintenance: { enabled: false, message: "" },
        },
        wsf: { offline: true, warming: true },
      };
    case "spring-before-boundary":
      return {
        clock: Date.parse("2026-03-08T09:59:59.999Z"),
        current: "not-found",
        host: "https://howmanyboats.today/",
        mateIds: ["14"],
        next: "available",
        notices: {
          announcements: [],
          maintenance: { enabled: true, message: "" },
        },
        wsf: { coreReady: false, offline: false, warming: false },
      };
    case "spring-at-boundary":
      return {
        clock: Date.parse("2026-03-08T10:00:00.000Z"),
        current: "available",
        host: "https://ferry.fyi/today",
        mateIds: ["14"],
        next: "not-found",
        notices: {
          announcements: [],
          maintenance: { enabled: false, message: "Planned" },
        },
        wsf: { offline: false },
      };
    case "freshness-outer-edge":
      return {
        ...scenario("status-available-first-eligible"),
        sourceUpdatedAt: [-8640000000000, 8640000000000],
      };
    default:
      throw new Error(`unsupported scenario: ${name}`);
  }
}

// normalize one canonical source outcome for the typed rust comparison
function sourceOutcome(key, source) {
  return {
    key,
    outcome: source.outcome,
    reason: source.reason ?? null,
  };
}

// execute one real Today loader and project only orchestration-owned fields
async function observe(name, fullDocument) {
  const fixture = scenario(name);
  const calls = [];
  const scheduleRequests = [];
  const services = {
    async getContent() {
      calls.push("notices");
      return {
        announcements: fixture.notices.announcements,
        crawlerPolicy: { aiCrawlers: "disallow", disallowPaths: [] },
        leaderboardIndexingEnabled: false,
        leaderboardSharingEnabled: false,
        maintenance: fixture.notices.maintenance,
      };
    },
    async getSchedule(request) {
      calls.push(
        scheduleRequests.length === 0 ? "currentSchedule" : "nextSchedule"
      );
      scheduleRequests.push(request);
      const status = scheduleRequests.length === 1 ? fixture.current : fixture.next;
      // return the exact canonical status shape for this request
      return status === "available"
        ? available(
            request.date, request.arrivingId, fixture.clock,
            fixture.sourceUpdatedAt?.[scheduleRequests.length - 1] ?? Math.floor(fixture.clock / 1000)
          )
        : { status };
    },
    async getTerminals() {
      calls.push("terminals");
      return terminals(fixture.mateIds);
    },
    async getWsfStatus() {
      calls.push("wsf");
      return fixture.wsf;
    },
  };
  const load = createPublicSsrSnapshotLoader({ services });
  const result = await load({
    absoluteUrl: fixture.host,
    contentRevision: "ignored-today-revision",
    fixedClock: new Date(fixture.clock),
    release: { publishedAt: null, version: "ignored-today-release" },
  });
  assert.equal(result.classification, "snapshot");
  assert.equal(result.snapshot.routeId, "today");
  assert.deepEqual(calls, [
    "terminals",
    "currentSchedule",
    "nextSchedule",
    "wsf",
    "notices",
  ]);
  const snapshot = result.snapshot;
  // compare the actual full document separately from the existing phase control
  if (fullDocument) return JSON.stringify(snapshot);
  const sourceOrder = Object.keys(snapshot.sources);
  return JSON.stringify({
    canonicalHost: snapshot.canonicalHost,
    canonicalPath: snapshot.canonicalPath,
    hostProfile: snapshot.hostProfile,
    indexability: snapshot.indexability,
    metadata: snapshot.metadata,
    normalizedPath: snapshot.normalizedUrl.path,
    fixedClockMillis: fixture.clock,
    terminalId: snapshot.sources.route.value.terminal.id,
    mateId: snapshot.sources.route.value.mate.id,
    scheduleRequests,
    groupEffectOrder: calls.slice(1),
    sourceOrder,
    outcomes: sourceOrder.map((key) =>
      sourceOutcome(key, snapshot.sources[key])
    ),
    wsf: {
      coreReady: snapshot.sources.wsf.value.coreReady ?? null,
      offline: snapshot.sources.wsf.value.offline,
      warming: snapshot.sources.wsf.value.warming ?? null,
    },
    noticeAnnouncementCount:
      snapshot.sources.notices.value.announcements.length,
    noticeMaintenanceEnabled:
      snapshot.sources.notices.value.maintenance.enabled,
    noticeMaintenanceMessageEmpty:
      snapshot.sources.notices.value.maintenance.message === "",
  });
}

// stream one independently loaded observation per named scenario
async function main() {
  const [mode, ...unexpected] = process.argv.slice(3);
  assert.ok(mode === undefined || mode === "--document");
  assert.deepEqual(unexpected, []);
  const fullDocument = mode === "--document";
  const lines = createInterface({ input: process.stdin, crlfDelay: Infinity });
  // retain the caller's named scenario order
  for await (const name of lines) {
    process.stdout.write(`${await observe(name, fullDocument)}\n`);
  }
}

main().catch((error) => {
  process.stderr.write(`${error.stack ?? error}\n`);
  process.exitCode = 1;
});
