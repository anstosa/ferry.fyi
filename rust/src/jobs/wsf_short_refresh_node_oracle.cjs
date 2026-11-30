"use strict";

const assert = require("node:assert/strict");
const fs = require("node:fs");
const path = require("node:path");
const process = require("node:process");
const { compileFunction } = require("node:vm");
const { DateTime } = require("luxon");
const ts = require("typescript");

const root = path.resolve(__dirname, "../../..");

// extract exact top-level variable declarations from one production module
const extractDeclarations = (relativePath, names) => {
  const filename = path.join(root, relativePath);
  const parsed = ts.createSourceFile(
    filename,
    fs.readFileSync(filename, "utf8"),
    ts.ScriptTarget.ES2022,
    true,
    ts.ScriptKind.TS
  );
  const declarations = parsed.statements
    .filter(ts.isVariableStatement)
    .flatMap((statement) => [...statement.declarationList.declarations]);
  // require one exact source declaration for every dependency
  return names.map((name) => {
    const matches = declarations.filter(
      (declaration) => declaration.name.getText(parsed) === name
    );
    assert.equal(matches.length, 1, `${relativePath}:${name}`);
    return `const ${matches[0].getText(parsed)};`;
  });
};

// transpile and close over only explicitly supplied inert dependencies
const compileActual = (declarations, returned, parameters = []) => {
  const compiled = ts.transpileModule(
    [...declarations, `return ${returned};`].join("\n"),
    {
      compilerOptions: { target: ts.ScriptTarget.ES2022 },
      reportDiagnostics: true,
    }
  );
  assert.deepEqual(compiled.diagnostics, []);
  return compileFunction(compiled.outputText, parameters);
};

const mathDeclarations = extractDeclarations("shared/lib/math.ts", [
  "round",
  "constrain",
]);
const projectedTimingDeclarations = extractDeclarations(
  "shared/lib/projectedTiming.ts",
  ["EARLY_DEPARTURE_TOLERANCE_SECONDS"]
);
const gpsDeclarations = extractDeclarations("server/lib/wsf/gpsDelay.ts", [
  "EARTH_LATITUDE_MILES",
  "MIN_ROUTE_MILES",
  "LOW_CONFIDENCE_DISTANCE_MILES",
  "MAX_SCHEDULE_MATCH_SECONDS",
  "MAX_DOCK_DISTANCE_MILES",
  "getDockDistanceMiles",
  "resolveVesselDepartureTime",
  "findTerminalLocation",
  "getTimeDistance",
  "findGpsDelayLeg",
  "projectProgress",
  "getConfidence",
  "calculateGpsDelayForLeg",
  "calculateGpsDelay",
]);
const gpsActual = compileActual(
  [...mathDeclarations, ...projectedTimingDeclarations, ...gpsDeclarations],
  "{ resolveVesselDepartureTime, findGpsDelayLeg, calculateGpsDelayForLeg }"
)();

const capacityActual = compileActual(
  extractDeclarations("server/lib/wsf/updateCapacity.ts", [
    "rawCapacityCount",
    "getReportedCapacityComponent",
    "getReportedAvailableCapacity",
  ]),
  "{ getReportedAvailableCapacity }"
)();

const dateDeclarations = [
  ...extractDeclarations("shared/lib/identity.ts", ["isNull"]),
  ...extractDeclarations("server/lib/wsf/date.ts", ["wsfDateToTimestamp"]),
];
const vesselDeclarations = [
  ...extractDeclarations("server/lib/wsf/updateVessels.ts", [
    "API_VESSELS",
    "API_LOCATIONS",
    "pruneLeaderboardVesselHistory",
    "persistCorrectedDeparture",
    "updateVesselStatus",
  ]),
  ...extractDeclarations("shared/lib/objects.ts", ["values"]),
];

let activeLocations = [];
let activeSchedules = [];
let activeTerminals = [];
let activeVessels = new Map();
let events = [];
let lastSummary = "";
let snapshotCalls = 0;
let pruneCalls = 0;

// return the held vessel response without performing a request
const wsfRequest = async (url) => {
  assert.equal(
    url,
    "https://www.wsdot.wa.gov/ferries/api/vessels/rest/vessellocations"
  );
  return activeLocations;
};

const Schedule = {
  // expose current held schedules through the production cache shape
  getAll() {
    return Object.fromEntries(
      activeSchedules.map((schedule, index) => [String(index), schedule])
    );
  },
};

const Terminal = {
  // expose current held terminals through the production cache shape
  getAll() {
    return Object.fromEntries(
      activeTerminals.map((terminal, index) => [String(index), terminal])
    );
  },
};

const Vessel = {
  // preserve exact string lookup semantics for held cache entries
  getByIndex(id) {
    return activeVessels.get(id);
  },
};

const logger = {
  // keep source logging inert
  info() {},
};

// capture only the aggregate summary produced by the source function
const formatLogBlock = (_title, blocks) => {
  lastSummary = blocks[0].lines.join(",");
  return "held-log";
};

// keep terminal formatting outside the observation surface
const formatTerminalList = () => [];

// record skipped health if source control flow unexpectedly takes that branch
const recordSkippedLeaderboardVesselStatusRefresh = () => {
  events.push("skipped");
};

// record the post-correction snapshot barrier without persistence
const ingestLeaderboardVesselStatusRefresh = async (locations, options) => {
  snapshotCalls += 1;
  events.push(`snapshot:${locations.length}:${options.receivedAtMs}`);
};

// record post-snapshot pruning without persistence
const pruneLeaderboardVesselVerificationSnapshots = async ({ nowMs }) => {
  pruneCalls += 1;
  events.push(`prune:${nowMs}`);
};

const vesselActual = compileActual(
  [
    ...mathDeclarations,
    ...projectedTimingDeclarations,
    ...gpsDeclarations,
    ...dateDeclarations,
    ...vesselDeclarations,
  ],
  "{ updateVesselStatus }",
  [
    "DateTime",
    "Schedule",
    "Terminal",
    "Vessel",
    "wsfRequest",
    "logger",
    "formatLogBlock",
    "formatTerminalList",
    "recordSkippedLeaderboardVesselStatusRefresh",
    "ingestLeaderboardVesselStatusRefresh",
    "pruneLeaderboardVesselVerificationSnapshots",
  ]
)(
  DateTime,
  Schedule,
  Terminal,
  Vessel,
  wsfRequest,
  logger,
  formatLogBlock,
  formatTerminalList,
  recordSkippedLeaderboardVesselStatusRefresh,
  ingestLeaderboardVesselStatusRefresh,
  pruneLeaderboardVesselVerificationSnapshots
);

// encode one WSF timestamp for a synthetic fixture
const wsfDate = (seconds) => `/Date(${seconds * 1000}-0700)/`;

// build one consumed vessel-location payload
const location = (vesselId, overrides = {}) => ({
  ArrivingTerminalID: 20,
  AtDock: false,
  DepartingTerminalID: 10,
  Eta: wsfDate(4_000),
  EtaBasis: "GPS",
  Heading: 90,
  InService: true,
  Latitude: 0,
  LeftDock: wsfDate(2_900),
  Longitude: 0.25,
  Mmsi: 1_000 + vesselId,
  ScheduledDeparture: wsfDate(10_000),
  Speed: 12,
  TimeStamp: wsfDate(12_000),
  VesselID: vesselId,
  ...overrides,
});

// build one mutable held cache vessel
const cachedVessel = (id, departureDelta, isAtDock) => ({
  departureDelta,
  id: String(id),
  info: { ada: `ada-${id}` },
  isAtDock,
  // capture the exact source mutation before saving
  update(data) {
    events.push(`update:${id}`);
    this.lastData = data;
    Object.assign(this, data);
  },
  // capture source save ordering
  save() {
    events.push(`save:${id}`);
  },
});

// build one schedule used by rollover, leg and correction logic
const statusSchedule = (rejectCorrection) => {
  const crossing = {
    departureDelta: null,
    // expose a held correction promise with deterministic settlement
    update(data) {
      events.push("correct:1");
      // reject only the selected correction-barrier scenario
      if (rejectCorrection) {
        return Promise.reject(new Error("correction-failed"));
      }
      Object.assign(this, data);
      return Promise.resolve();
    },
  };
  const slots = [
    {
      arrivalTime: 4_000,
      crossing,
      time: 2_800,
      vessel: { id: "1" },
    },
    {
      arrivalTime: 11_200,
      time: 10_000,
      vessel: { id: "1" },
    },
  ];
  return {
    mateId: "20",
    slots,
    terminalId: "10",
    // match the production schedule cache lookup
    getSlot(time) {
      return slots.find((slot) => slot.time === time);
    },
  };
};

// execute one complete or correction-rejected production status refresh
const runVesselScenario = async (rejectCorrection) => {
  events = [];
  lastSummary = "";
  snapshotCalls = 0;
  pruneCalls = 0;
  activeSchedules = [statusSchedule(rejectCorrection)];
  activeTerminals = [
    { id: "10", location: { latitude: 0, longitude: 0 } },
    { id: "20", location: { latitude: 0, longitude: 1 } },
  ];
  const vesselOne = cachedVessel(1, 11, true);
  const vesselTwo = cachedVessel(2, 77, false);
  activeVessels = new Map([
    ["1", vesselOne],
    ["2", vesselTwo],
  ]);
  activeLocations = [
    location(1),
    location(99),
    location(2, {
      ArrivingTerminalID: 40,
      AtDock: true,
      DepartingTerminalID: 30,
      Eta: undefined,
      EtaBasis: null,
      LeftDock: undefined,
      ScheduledDeparture: undefined,
    }),
  ];
  const originalNow = Date.now;
  Date.now = () => 12_000_000;
  let error = null;
  // observe the actual async barrier result
  try {
    await vesselActual.updateVesselStatus();
  } catch (caught) {
    error = caught;
  } finally {
    Date.now = originalNow;
  }
  return {
    error,
    events: [...events],
    lastSummary,
    pruneCalls,
    snapshotCalls,
    vesselTwo,
  };
};

// observe actual capacity helpers over ordered nested provider groups
const capacityLine = () => {
  const terminals = [
    {
      TerminalID: 10,
      DepartingSpaces: [
        {
          SpaceForArrivalTerminals: [
            {
              ArrivalTerminalIDs: [5, 1],
              DisplayDriveUpSpace: true,
              DisplayReservableSpace: true,
              DriveUpSpaceCount: 12,
              ReservableSpaceCount: 3,
            },
            {
              ArrivalTerminalIDs: [7],
              DisplayDriveUpSpace: false,
              DisplayReservableSpace: true,
              ReservableSpaceCount: 4,
            },
          ],
        },
      ],
    },
    {
      TerminalID: 20,
      DepartingSpaces: [
        {
          SpaceForArrivalTerminals: [
            {
              ArrivalTerminalIDs: [9, 8],
              DisplayDriveUpSpace: true,
              DisplayReservableSpace: true,
              DriveUpSpaceCount: 2,
            },
          ],
        },
      ],
    },
  ];
  const groups = terminals.flatMap((terminal) =>
    terminal.DepartingSpaces.flatMap(
      (departure) => departure.SpaceForArrivalTerminals
    )
  );
  const arrivals = groups
    .map((group) => group.ArrivalTerminalIDs.join(","))
    .join("|");
  const reports = groups
    .map((group) => capacityActual.getReportedAvailableCapacity(group))
    .map((value) => (value === null ? "null" : String(value)))
    .join("|");
  return `capacity\tterminals=10,20\tgroups=${groups.length}\tarrivals=${arrivals}\treported=${reports}`;
};

// observe stable sorting and the inclusive two-hour leg boundary
const gpsLegLine = () => {
  const terminals = [
    { id: "10", location: { latitude: 0, longitude: 0 } },
    { id: "20", location: { latitude: 0, longitude: 1 } },
  ];
  const base = {
    arrivalTerminalId: 20,
    departureTerminalId: 10,
    scheduledDepartureTime: 10_000,
    terminals,
    vesselId: "1",
  };
  const schedule = (time) => ({
    mateId: "20",
    slots: [{ arrivalTime: time + 1_000, time, vessel: { id: "1" } }],
    terminalId: "10",
  });
  const stable = gpsActual.findGpsDelayLeg({
    ...base,
    schedules: [schedule(9_400), schedule(10_600)],
  });
  const boundary = gpsActual.findGpsDelayLeg({
    ...base,
    schedules: [schedule(2_800)],
  });
  const beyond = gpsActual.findGpsDelayLeg({
    ...base,
    schedules: [schedule(2_799)],
  });
  return `gps-leg\tstable=${stable.scheduledDepartureTime}\tboundary=${boundary.scheduledDepartureTime}\tbeyond=${beyond}`;
};

// observe the actual early-departure rollover gate
const gpsRolloverLine = () => {
  const schedules = [statusSchedule(false)];
  const input = {
    arrivalTerminalId: 20,
    departedTime: 2_900,
    departureTerminalId: 10,
    isAtDock: false,
    scheduledDepartureTime: 10_000,
    schedules,
    vesselId: "1",
  };
  const resolved = gpsActual.resolveVesselDepartureTime(input);
  const late = gpsActual.resolveVesselDepartureTime({
    ...input,
    departedTime: 9_800,
  });
  return `gps-rollover\treported=10000\tresolved=${resolved}\tlate=${late}`;
};

// observe route progress, rounded delay and supporting-signal confidence
const gpsDelayLine = () => {
  const result = gpsActual.calculateGpsDelayForLeg({
    dockDelaySeconds: 20,
    etaDelaySeconds: 30,
    leg: {
      arrivalLocation: { latitude: 0, longitude: 1 },
      departureLocation: { latitude: 0, longitude: 0 },
      scheduledArrivalTime: 2_000,
      scheduledDepartureTime: 1_000,
    },
    now: 1_500,
    vesselLocation: { latitude: 0, longitude: 0.25 },
  });
  return `gps-delay\tprogress=${result.signals.progress}\tdelay=${result.delaySeconds}\tconfidence=${result.confidence}`;
};

// assemble the exact six-line oracle protocol
const main = async () => {
  const success = await runVesselScenario(false);
  assert.equal(success.error, null);
  const rejection = await runVesselScenario(true);
  assert.match(String(rejection.error), /^Error: correction-failed$/);
  assert.equal(rejection.snapshotCalls, 0);
  assert.equal(rejection.pruneCalls, 0);
  const lines = [
    capacityLine(),
    gpsLegLine(),
    gpsRolloverLine(),
    gpsDelayLine(),
    `vessel-success\tevents=${success.events.join(">")}\tsummary=${success.lastSummary}\tv2=delta:${success.vesselTwo.departureDelta},docked:${success.vesselTwo.dockedTime},status:${success.vesselTwo.statusUpdatedAt}`,
    `vessel-rejection\tevents=${rejection.events.join(">")}\terror=${rejection.error.message}\tsnapshot=${rejection.snapshotCalls}\tprune=${rejection.pruneCalls}`,
  ];
  assert.equal(lines.length, 6);
  // emit exact fixtures only on the checker path
  if (process.argv.includes("--emit")) {
    process.stdout.write(`${lines.join("\n")}\n`);
  } else {
    process.stdout.write(
      `wsf short refresh oracle: ${lines.length} observations passed\n`
    );
  }
};

main().catch((error) => {
  process.stderr.write(`${error.stack ?? error}\n`);
  process.exitCode = 1;
});
