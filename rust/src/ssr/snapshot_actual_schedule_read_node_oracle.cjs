"use strict";

const assert = require("node:assert/strict");
const fs = require("node:fs");
const path = require("node:path");
const { compileFunction } = require("node:vm");
const ts = require("typescript");

const root = path.resolve(__dirname, "../../..");
const firstStagePath = path.join(
  root,
  "server/lib/publicScheduleProjection.ts"
);
const servicePath = path.join(root, "server/services/public/schedules.ts");
const snapshotPath = path.join(root, "server/ssr/publicSnapshot.ts");
const timestampValue = 1800000100.25;

// locate one exact exported variable declaration by name
function declaration(source, name) {
  const matches = source.statements
    .filter(ts.isVariableStatement)
    .flatMap((statement) => [...statement.declarationList.declarations])
    .filter((item) => item.name.getText(source) === name);
  assert.equal(matches.length, 1, `${name} declaration drifted`);
  return `const ${matches[0].getText(source)};`;
}

// compile the exact passive schedule service boundary with closed dependencies
function loadService(dependencies) {
  const source = ts.createSourceFile(
    servicePath,
    fs.readFileSync(servicePath, "utf8"),
    ts.ScriptTarget.ES2022,
    true
  );
  const compiled = ts.transpileModule(
    [
      declaration(source, "getCachedPublicSchedule"),
      declaration(source, "getPublicSsrSchedule"),
      "return getPublicSsrSchedule;",
    ].join("\n"),
    {
      compilerOptions: { target: ts.ScriptTarget.ES2022 },
      fileName: servicePath,
      reportDiagnostics: true,
    }
  );
  assert.deepEqual(compiled.diagnostics, []);
  const names = Object.keys(dependencies);
  return compileFunction(
    compiled.outputText,
    names
  )(...names.map((name) => dependencies[name]));
}

// compile only the exact five schedule projector declarations
function loadProjection() {
  const source = ts.createSourceFile(
    snapshotPath,
    fs.readFileSync(snapshotPath, "utf8"),
    ts.ScriptTarget.ES2022,
    true
  );
  const names = [
    "toPublicSsrEstimate",
    "toPublicSsrTide",
    "toPublicSsrWeather",
    "toPublicSsrScheduleSlot",
    "toPublicSsrSchedule",
  ];
  const definitions = source.statements.filter(
    (statement) =>
      ts.isVariableStatement(statement) &&
      statement.declarationList.declarations.some((item) =>
        names.includes(item.name.getText(source))
      )
  );
  assert.deepEqual(
    definitions.map((statement) =>
      statement.declarationList.declarations[0].name.getText(source)
    ),
    names,
    "schedule projector boundary drifted"
  );
  const compiled = ts.transpileModule(
    `${definitions.map((statement) => statement.getText(source)).join("\n")}\nreturn toPublicSsrSchedule;`,
    {
      compilerOptions: { target: ts.ScriptTarget.ES2022 },
      fileName: snapshotPath,
      reportDiagnostics: true,
    }
  );
  assert.deepEqual(compiled.diagnostics, []);
  return compileFunction(compiled.outputText)();
}

// compile the exact first-stage public schedule projection without substitutes
function loadFirstStageProjection() {
  const source = ts.createSourceFile(
    firstStagePath,
    fs.readFileSync(firstStagePath, "utf8"),
    ts.ScriptTarget.ES2022,
    true
  );
  const names = [
    "hasPublicScheduleSlots",
    "getPublicScheduleInput",
    "toPublicFactor",
    "toPublicCrossing",
    "toPublicEstimate",
    "toPublicGpsDelay",
    "toPublicVessel",
    "toPublicTide",
    "toPublicWeather",
    "toPublicSlot",
    "toPublicSchedule",
  ];
  const compiled = ts.transpileModule(
    `${names.map((name) => declaration(source, name)).join("\n")}\nreturn toPublicSchedule;`,
    {
      compilerOptions: { target: ts.ScriptTarget.ES2022 },
      fileName: firstStagePath,
      reportDiagnostics: true,
    }
  );
  assert.deepEqual(compiled.diagnostics, []);
  return compileFunction(compiled.outputText)();
}

// construct the complete cached-vessel branch with distinguishable private data
function completeVessel() {
  return {
    abbreviation: "TOK",
    arrivingTerminalId: 11,
    beam: "private beam",
    classId: "private class",
    departedTime: 100,
    departingTerminalId: 17,
    departureDelta: -30,
    dockedTime: 90,
    estimatedArrivalTime: 200,
    gpsDelay: undefined,
    hasCarDeckRestroom: true,
    hasElevator: true,
    hasGalley: false,
    hasRestroom: true,
    hasWiFi: false,
    heading: 270,
    horsepower: 16000,
    id: "18",
    inMaintenance: false,
    inService: true,
    info: { ada: "private ADA", crossing: "private crossing" },
    isAdaAccessible: true,
    isAtDock: false,
    length: "460 feet",
    location: undefined,
    maxClearance: 15.5,
    mmsi: 366772750,
    name: "Tokitae",
    passengerCapacity: 1500,
    scheduledDepartureTime: 1800000200,
    speed: 17,
    tallVehicleCapacity: 40,
    vehicleCapacity: 144,
    vesselWatchUrl: "https://ferry.fyi/vessels/18",
    weight: 4320,
    yearBuilt: 2014,
    yearRebuilt: null,
  };
}

// construct the actual partial live fallback branch
function fallbackVessel() {
  return {
    abbreviation: "WAL",
    id: "999",
    name: "Fallback vessel",
    speed: 12,
    tallVehicleCapacity: 7,
    vehicleCapacity: 88,
    vesselWatchUrl: "https://ferry.fyi/vessels/999",
  };
}

// construct the persisted unknown-vessel branch
function unknownHistoricalVessel() {
  return {
    abbreviation: "Unknown",
    id: "historical",
    name: "Unknown vessel",
    speed: 0,
    tallVehicleCapacity: 0,
    vehicleCapacity: 120,
    vesselWatchUrl: "",
  };
}

// construct the cache-owned schedule shape before the public projector runs
function liveSchedule(vessel = completeVessel(), arrivalStationId = "9447130") {
  return {
    date: "2027-01-15",
    key: "17-11-2027-01-15",
    mateId: "11",
    slots: [
      {
        allowsPassengers: true,
        allowsVehicles: true,
        arrivalTime: 1800000900,
        crossing: {
          arrivalId: "11",
          capacityReportUpdatedAt: null,
          departureDelta: null,
          departureId: "17",
          departureTime: 1800000000,
          driveUpCapacity: 100,
          hasDriveUp: true,
          hasReservations: false,
          isCancelled: false,
          reservableCapacity: null,
          totalCapacity: 144,
          vesselId: "18",
          vesselName: null,
        },
        estimate: {
          confidence: "high",
          driveUpCapacity: 100,
          factors: [
            { detail: "Heavy demand", impact: "higher", label: "Demand" },
          ],
          fullProbability: 0.75,
          fullRisk: "likely",
          reservableCapacity: 20,
          routeClass: "standard",
          sampleSize: 42,
          source: "blended",
        },
        hasPassed: false,
        mateId: "11",
        time: 1800000000,
        tide: {
          arrivalStationId,
          arrivalWaterLevelM: null,
          lowestWaterLevelM: -0.5,
          stationId: "9447130",
          waterLevelM: 1.25,
        },
        vessel,
        vesselPosition: 1,
        weather: {
          cloudCoverPercent: 80,
          highTemperatureC: null,
          precipitationMm: 2.5,
          temperatureC: 9,
          windGustKmh: null,
          windSpeedKmh: 20,
        },
        wuid: "Fri-12-00",
      },
    ],
    sourceUpdatedAt: null,
    terminalId: "17",
    validRange: { from: 1, to: 2 },
  };
}

// construct the persisted historical shape returned by the service
function historicalSchedule(vessel = unknownHistoricalVessel()) {
  return {
    date: "2020-01-15",
    key: "17-11-2020-01-15",
    mateId: "11",
    slots: [
      {
        allowsPassengers: true,
        allowsVehicles: true,
        crossing: {
          arrivalId: "11",
          capacityReportUpdatedAt: 1579089000,
          departureDelta: null,
          departureId: "17",
          departureTime: 1579089600,
          driveUpCapacity: 80,
          hasDriveUp: true,
          hasReservations: false,
          isCancelled: false,
          reservableCapacity: null,
          totalCapacity: 120,
          vesselId: null,
        },
        hasPassed: true,
        mateId: "11",
        time: 1579089600,
        vessel,
        wuid: "Wed-12-00",
      },
    ],
    terminalId: "17",
    validRange: null,
  };
}

const firstStageProjectSchedule = loadFirstStageProjection();
const projectSchedule = loadProjection();
const trace = [];
let cachedSchedule;
let historical;
let historicalDate;
let coreReady;
let refreshActive;
const dependencies = {
  Schedule: {
    // preserve the production cache key before its cache read
    generateKey(departingId, arrivingId, date) {
      trace.push("generateKey");
      return `${departingId}-${arrivingId}-${date}`;
    },
    // return the one configured model without performing live I/O
    getByIndex() {
      trace.push("getByIndex");
      return cachedSchedule;
    },
  },
  // record the real cache conversion point while returning the reviewed fixture
  toPublicSchedule(schedule) {
    trace.push("toPublicSchedule");
    return firstStageProjectSchedule(schedule);
  },
  // retain the exact response timestamp separately from source freshness
  timestamp() {
    trace.push("timestamp");
    return timestampValue;
  },
  // select the actual current or historical branch
  isHistoricalDate() {
    trace.push("isHistoricalDate");
    return historicalDate;
  },
  // return only the configured persisted result
  async getHistoricalSchedule() {
    trace.push("getHistoricalSchedule");
    return historical;
  },
  // preserve the historical ready versus warming decision
  getWsfStatus() {
    trace.push("getWsfStatus");
    return { coreReady };
  },
  backgroundScheduleRefreshes: {
    // retain the exact current-miss refresh lookup
    has() {
      trace.push("refreshHas");
      return refreshActive;
    },
  },
};
const getPublicSsrSchedule = loadService(dependencies);
const input = { arrivingId: "11", date: "2027-01-15", departingId: "17" };

// execute one passive branch and prove its exact dependency order
async function readCase(configuration, expectedTrace) {
  cachedSchedule = configuration.cachedSchedule;
  historical = configuration.historical;
  historicalDate = configuration.historicalDate;
  coreReady = configuration.coreReady;
  refreshActive = configuration.refreshActive;
  trace.length = 0;
  const result = await getPublicSsrSchedule(input);
  assert.deepEqual(trace, expectedTrace);
  return result;
}

// render available payloads through the exact SSR projector and statuses verbatim
function output(name, result) {
  // project only values admitted by the source service
  if (result.status === "available") {
    const completeVesselCases = new Set([
      "live",
      "live-empty-arrival-station",
      "historical-cached-vessel",
    ]);
    assert.equal(
      result.schedule.slots[0].vessel.beam,
      completeVesselCases.has(name) ? "private beam" : undefined
    );
    const projected = projectSchedule(result);
    assert.equal(JSON.stringify(projected).includes("private"), false);
    console.log(`ACTUAL_SSR_SCHEDULE\t${name}\t${JSON.stringify(projected)}`);
    return;
  }
  const names = {
    "not-found": "NotFound",
    refreshing: "Refreshing",
    warming: "Warming",
  };
  console.log(`ACTUAL_SSR_SCHEDULE\t${name}\t${names[result.status]}`);
}

// run the five exact result families in the Rust fixture order
(async () => {
  console.log("actual SSR schedule oracle begin");
  output(
    "live",
    await readCase({ cachedSchedule: liveSchedule() }, [
      "generateKey",
      "getByIndex",
      "toPublicSchedule",
      "timestamp",
    ])
  );
  output(
    "historical",
    await readCase(
      {
        historical: firstStageProjectSchedule(historicalSchedule()),
        historicalDate: true,
      },
      [
        "generateKey",
        "getByIndex",
        "isHistoricalDate",
        "getHistoricalSchedule",
        "timestamp",
      ]
    )
  );
  output(
    "live-empty-arrival-station",
    await readCase({ cachedSchedule: liveSchedule(completeVessel(), "") }, [
      "generateKey",
      "getByIndex",
      "toPublicSchedule",
      "timestamp",
    ])
  );
  output(
    "live-fallback-vessel",
    await readCase({ cachedSchedule: liveSchedule(fallbackVessel()) }, [
      "generateKey",
      "getByIndex",
      "toPublicSchedule",
      "timestamp",
    ])
  );
  output(
    "historical-cached-vessel",
    await readCase(
      {
        historical: firstStageProjectSchedule(
          historicalSchedule(completeVessel())
        ),
        historicalDate: true,
      },
      [
        "generateKey",
        "getByIndex",
        "isHistoricalDate",
        "getHistoricalSchedule",
        "timestamp",
      ]
    )
  );
  output(
    "not-found",
    await readCase(
      { historical: null, historicalDate: true, coreReady: true },
      [
        "generateKey",
        "getByIndex",
        "isHistoricalDate",
        "getHistoricalSchedule",
        "getWsfStatus",
      ]
    )
  );
  output(
    "refreshing",
    await readCase({ historicalDate: false, refreshActive: true }, [
      "generateKey",
      "getByIndex",
      "isHistoricalDate",
      "refreshHas",
    ])
  );
  output(
    "warming",
    await readCase({ historicalDate: false, refreshActive: false }, [
      "generateKey",
      "getByIndex",
      "isHistoricalDate",
      "refreshHas",
    ])
  );
  console.log("actual SSR schedule oracle end");
})().catch((error) => {
  console.error(error);
  process.exitCode = 1;
});
