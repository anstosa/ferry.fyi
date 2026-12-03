// compare whole public schedule JSON with the actual TypeScript projection
"use strict";

const assert = require("node:assert/strict");
const fs = require("node:fs");
const path = require("node:path");
const { compileFunction } = require("node:vm");
const ts = require("typescript");

const root = path.resolve(__dirname, "../../..");
const sourcePath = path.join(root, "server/lib/publicScheduleProjection.ts");
const sourceText = fs.readFileSync(sourcePath, "utf8");
const source = ts.createSourceFile(
  sourcePath,
  sourceText,
  ts.ScriptTarget.ES2022,
  true
);
const projectionNames = [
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

// extract one exact top-level projection declaration
function declaration(name) {
  const matches = [];
  // inspect only top-level variable declarations
  for (const statement of source.statements) {
    // ignore imports and unrelated declarations
    if (!ts.isVariableStatement(statement)) {
      continue;
    }
    // preserve the complete source statement for the requested declaration
    for (const item of statement.declarationList.declarations) {
      // retain only the exact declaration name
      if (item.name.getText(source) === name) {
        matches.push(statement.getText(source));
      }
    }
  }
  assert.equal(matches.length, 1, `projection declaration drifted: ${name}`);
  return matches[0];
}

// compile the closed declaration set without importing server dependencies
function loadProjection() {
  const declarations = [];
  // preserve source declaration order as part of the executable closure
  for (const name of projectionNames) {
    declarations.push(declaration(name));
  }
  declarations.push("module.exports = { toPublicSchedule };");
  const compiled = ts.transpileModule(declarations.join("\n"), {
    compilerOptions: {
      module: ts.ModuleKind.CommonJS,
      target: ts.ScriptTarget.ES2022,
    },
    fileName: sourcePath,
    reportDiagnostics: true,
  });
  // reject syntax drift instead of running a repaired fixture
  if (compiled.diagnostics?.length) {
    throw new Error(
      ts.formatDiagnosticsWithColorAndContext(compiled.diagnostics, {
        getCanonicalFileName: (value) => value,
        getCurrentDirectory: () => root,
        getNewLine: () => "\n",
      })
    );
  }
  const moduleRecord = { exports: {} };
  compileFunction(compiled.outputText, ["module", "exports", "require"], {
    filename: sourcePath,
  })(moduleRecord, moduleRecord.exports, (name) => {
    assert.fail(`closed schedule projection imported ${name}`);
  });
  return moduleRecord.exports.toPublicSchedule;
}

const toPublicSchedule = loadProjection();

// build one complete source vessel with every supported nested field
function completeVessel() {
  return {
    abbreviation: 'S"Q\\\n',
    arrivingTerminalId: 14,
    beam: "78 ft",
    classId: "Olympic",
    departingTerminalId: 5,
    departedTime: 1_795_521_590,
    departureDelta: -0,
    dockedTime: 1_795_521_500.25,
    estimatedArrivalTime: 1_795_525_200,
    gpsDelay: {
      confidence: "high",
      delaySeconds: 125,
      explanation: 'wind\nheld "loading"',
      signals: {
        dockDelaySeconds: null,
        etaDelaySeconds: 90,
        progress: 0.375,
        scheduledArrivalTime: 1_795_525_100,
        scheduledDepartureTime: 1_795_521_600,
      },
      source: "gps",
    },
    hasCarDeckRestroom: true,
    hasElevator: true,
    hasGalley: false,
    hasRestroom: true,
    hasWiFi: false,
    heading: 271.5,
    horsepower: 8_000,
    id: "144",
    ignoredVesselField: "private",
    inMaintenance: false,
    inService: true,
    info: {
      ada: "Elevator \u2028 and \u2029 accessible restroom",
      crossing: "Seattle to Bainbridge 😀",
      privateNote: "ignore",
    },
    isAdaAccessible: true,
    isAtDock: false,
    length: "362 ft",
    location: { latitude: 47.602, longitude: -122.339, private: true },
    maxClearance: 16.5,
    mmsi: 367_712_660,
    name: "Suquamish",
    passengerCapacity: 1_500,
    scheduledDepartureTime: 1_795_521_600,
    speed: 17.75,
    tallVehicleCapacity: 60,
    vehicleCapacity: 144,
    vesselWatchUrl: 'https://ferry.fyi/vessels/144?x=\\"',
    weight: 4_400,
    yearBuilt: 2018,
    yearRebuilt: 2025,
  };
}

// build the complete live slot used to cover every nested projector
function completeSlot() {
  return {
    allowsPassengers: true,
    allowsVehicles: true,
    arrivalTime: 1_795_525_200,
    cancellationReason: "tidal",
    crossing: {
      arrivalId: 14,
      capacityReportUpdatedAt: 1_795_521_530.5,
      departureDelta: -0,
      departureId: 5,
      departureTime: 1_795_521_600,
      driveUpCapacity: 45,
      hasDriveUp: true,
      hasReservations: true,
      ignoredCrossingField: "private",
      isCancelled: false,
      reservableCapacity: 99,
      totalCapacity: 144,
      vesselId: "144",
      vesselName: 'Suquamish "One"',
    },
    estimate: {
      confidence: "high",
      driveUpCapacity: 41.5,
      factors: [
        {
          detail: 'holiday "rush"\nexpected',
          ignoredFactorField: true,
          impact: "higher",
          label: "Holiday 😀",
        },
      ],
      fullProbability: 0.625,
      fullRisk: "likely",
      ignoredEstimateField: "private",
      reservableCapacity: null,
      routeClass: "high-variance",
      sampleSize: 128,
      source: "blended",
    },
    hasPassed: false,
    ignoredSlotField: "private",
    mateId: "14",
    tide: {
      arrivalStationId: "9447130",
      arrivalWaterLevelM: null,
      ignoredTideField: "private",
      lowestWaterLevelM: -0,
      stationId: "9447130",
      waterLevelM: 1.25,
    },
    time: 1_795_521_600,
    vessel: completeVessel(),
    vesselPosition: 2,
    weather: {
      cloudCoverPercent: 75,
      highTemperatureC: 9.5,
      ignoredWeatherField: "private",
      precipitationMm: 0.25,
      temperatureC: 7.125,
      windGustKmh: 40,
      windSpeedKmh: 25,
    },
    wuid: 'Tue-08-00-"north"',
  };
}

// build the exact seven-field vessel used by live and historical fallbacks
function partialVessel(id, speed, capacity) {
  return {
    abbreviation: "Unknown",
    id,
    ignoredPartialField: "private",
    name: "Unknown vessel",
    speed,
    tallVehicleCapacity: -0,
    vehicleCapacity: capacity,
    vesselWatchUrl: "",
  };
}

// build one partial slot with nullish and non-finite projection inputs
function partialSlot() {
  return {
    allowsPassengers: false,
    allowsVehicles: true,
    arrivalTime: Number.NaN,
    cancellationReason: "",
    crossing: {
      arrivalId: "014",
      capacityReportUpdatedAt: Number.NaN,
      departureDelta: null,
      departureId: 5,
      departureTime: 1_795_530_000,
      driveUpCapacity: Number.NaN,
      hasDriveUp: false,
      hasReservations: false,
      isCancelled: true,
      reservableCapacity: 0,
      totalCapacity: Number.POSITIVE_INFINITY,
      vesselName: null,
    },
    estimate: {
      driveUpCapacity: Number.NaN,
      factors: [],
      fullProbability: Number.NaN,
      reservableCapacity: null,
      sampleSize: Number.POSITIVE_INFINITY,
    },
    hasPassed: true,
    mateId: "5",
    tide: {
      arrivalStationId: "",
      arrivalWaterLevelM: null,
      lowestWaterLevelM: Number.NEGATIVE_INFINITY,
      stationId: "9444900",
      waterLevelM: null,
    },
    time: -0,
    vessel: partialVessel("live-partial", Number.NaN, 0),
    vesselPosition: Number.POSITIVE_INFINITY,
    weather: {
      cloudCoverPercent: null,
      highTemperatureC: Number.NaN,
      precipitationMm: -0,
      temperatureC: null,
      windGustKmh: Number.POSITIVE_INFINITY,
      windSpeedKmh: 0,
    },
    wuid: "partial\nslot",
  };
}

// project and stringify one whole schedule case
function line(name, schedule) {
  return `case;${name};${JSON.stringify(toPublicSchedule(schedule))}`;
}

const cases = [
  [
    "live-complete",
    {
      date: "2026-11-24",
      ignoredScheduleField: "private",
      key: "5-14-2026-11-24",
      mateId: "14",
      slots: [completeSlot()],
      sourceUpdatedAt: 1_795_521_599.125,
      terminalId: "5",
      validRange: { from: 1_795_478_400, to: 1_795_564_800 },
    },
  ],
  [
    "live-partial-nullish",
    {
      date: "2026-11-25",
      key: "14-5-2026-11-25",
      mateId: "5",
      slots: [partialSlot()],
      sourceUpdatedAt: null,
      terminalId: "14",
      validRange: null,
    },
  ],
  [
    "live-partial-missing",
    {
      date: '2026-11-26\n"escaped"',
      key: "5-14-missing",
      mateId: "14",
      slots: [
        {
          allowsPassengers: true,
          allowsVehicles: false,
          hasPassed: false,
          mateId: "14",
          time: 1e21,
          vessel: partialVessel("missing", 0.000001, 64),
          wuid: "Thu-00-00",
        },
      ],
      sourceUpdatedAt: Number.NaN,
      terminalId: "5",
      validRange: { from: Number.NEGATIVE_INFINITY, to: Number.NaN },
    },
  ],
  [
    "historical-mixed",
    {
      date: "2026-11-20",
      key: "5-14-2026-11-20",
      mateId: "14",
      slots: [
        {
          allowsPassengers: true,
          allowsVehicles: true,
          crossing: completeSlot().crossing,
          hasPassed: true,
          mateId: "14",
          time: 1_795_176_000,
          vessel: completeVessel(),
          wuid: "Fri-08-00",
        },
        {
          allowsPassengers: true,
          allowsVehicles: true,
          crossing: {
            arrivalId: "14",
            capacityReportUpdatedAt: null,
            departureDelta: null,
            departureId: "5",
            departureTime: 1_795_179_600,
            driveUpCapacity: null,
            hasDriveUp: null,
            hasReservations: null,
            isCancelled: null,
            reservableCapacity: null,
            totalCapacity: null,
            vesselId: null,
          },
          hasPassed: true,
          mateId: "14",
          time: 1_795_179_600,
          vessel: partialVessel("historical", 0, null),
          wuid: "Fri-09-00",
        },
      ],
      terminalId: "5",
      validRange: null,
    },
  ],
  [
    "live-produced-nullable",
    {
      date: "2026-11-27",
      key: "5-14-2026-11-27",
      mateId: "14",
      slots: [
        {
          allowsPassengers: true,
          allowsVehicles: true,
          crossing: {
            arrivalId: "14",
            capacityReportUpdatedAt: null,
            departureDelta: null,
            departureId: "5",
            departureTime: 1_795_608_000,
            hasDriveUp: false,
            hasReservations: undefined,
            isCancelled: true,
            reservableCapacity: null,
            totalCapacity: 0,
          },
          estimate: {
            driveUpCapacity: null,
            reservableCapacity: undefined,
          },
          hasPassed: false,
          mateId: "14",
          time: 1_795_608_000,
          vessel: completeVessel(),
          wuid: "Fri-08-00",
        },
        {
          allowsPassengers: true,
          allowsVehicles: true,
          crossing: {
            arrivalId: "14",
            departureDelta: 0,
            departureId: "5",
            departureTime: 1_795_611_600,
            driveUpCapacity: 0,
            hasDriveUp: undefined,
            hasReservations: false,
            isCancelled: false,
            reservableCapacity: undefined,
            totalCapacity: null,
          },
          estimate: {
            driveUpCapacity: 0,
            reservableCapacity: null,
          },
          hasPassed: false,
          mateId: "14",
          time: 1_795_611_600,
          vessel: completeVessel(),
          wuid: "Fri-09-00",
        },
      ],
      sourceUpdatedAt: 1_795_607_900,
      terminalId: "5",
      validRange: null,
    },
  ],
];

console.log("public schedule wire oracle begin");
// emit one stable line per source-shaped whole schedule
for (const [name, schedule] of cases) {
  console.log(line(name, schedule));
}
console.log("public schedule wire oracle end");
