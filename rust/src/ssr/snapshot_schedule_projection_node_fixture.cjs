"use strict";

const assert = require("node:assert/strict");
const { Buffer } = require("node:buffer");
const fs = require("node:fs");
const process = require("node:process");
const { compileFunction } = require("node:vm");
const ts = require("typescript");

const slotCases = [
  ["required-only", "missing", "missing", "missing", "missing", "missing", "missing"],
  ["explicit-null-crossing", "null", "null", "null", "missing", "missing", "missing"],
  ["live-numeric-crossing", "live", "finite", "numeric-live", "missing", "missing", "missing"],
  ["nullish-crossing-fields", "missing", "missing", "numeric-null", "missing", "missing", "missing"],
  ["string-identifiers", "null", "null", "string-missing", "missing", "missing", "missing"],
  ["nonfinite", "nonfinite", "nonfinite", "nonfinite", "missing", "missing", "missing"],
  ["signed-zero", "zero", "zero", "null-strings", "missing", "missing", "missing"],
  ["escaped-scalars", "escaped", "finite", "escaped", "missing", "missing", "missing"],
  ["filtered-slot-values", "live", "nonfinite", "string-missing", "missing", "missing", "missing"],
  ["zero-with-live-crossing", "missing", "zero", "numeric-live", "missing", "missing", "missing"],
  ["finite-nullish-crossing", "zero", "finite", "numeric-null", "missing", "missing", "missing"],
  ["fractional-identifiers", "live", "missing", "fractional-id", "missing", "missing", "missing"],
  ["complete-components", "live", "finite", "numeric-live", "complete", "complete", "finite"],
  ["explicit-null-components", "missing", "missing", "missing", "null", "null", "null"],
  ["minimal-components", "missing", "missing", "missing", "minimal", "minimal", "nulls"],
  ["empty-factors", "missing", "missing", "missing", "empty-factors", "missing", "missing"],
  ["optional-nonfinite-components", "missing", "missing", "missing", "optional-nonfinite", "optionals-nonfinite", "nonfinite"],
  ["alternate-enums", "escaped", "finite", "escaped", "alternate-enums", "complete", "nulls"],
  ["unlikely-risk", "zero", "zero", "null-strings", "unlikely-risk", "signed-zero", "finite"],
  ["estimate-drive-missing", "missing", "missing", "missing", "invalid-drive-missing", "missing", "missing"],
  ["estimate-drive-nonfinite", "missing", "missing", "missing", "invalid-drive-nonfinite", "missing", "missing"],
  ["estimate-reserve-missing", "missing", "missing", "missing", "invalid-reservable-missing", "missing", "missing"],
  ["estimate-reserve-nonfinite", "missing", "missing", "missing", "invalid-reservable-nonfinite", "missing", "missing"],
  ["tide-zero-weather-nonfinite", "missing", "zero", "missing", "minimal", "signed-zero", "nonfinite"],
  ["weather-nulls", "missing", "missing", "missing", "minimal", "minimal", "nulls"],
];
const scheduleCases = [
  ["schedule-full", "full", "live", "finite", "numeric-live", "complete", "complete", "finite"],
  ["schedule-source-null", "source-null", "missing", "missing", "missing", "minimal", "minimal", "nulls"],
  ["schedule-source-missing", "source-missing", "null", "null", "null", "null", "null", "null"],
  ["schedule-source-nonfinite", "source-nonfinite", "nonfinite", "nonfinite", "nonfinite", "optional-nonfinite", "optionals-nonfinite", "nonfinite"],
  ["schedule-valid-nonfinite", "valid-nonfinite", "zero", "zero", "null-strings", "empty-factors", "signed-zero", "finite"],
  ["schedule-two-slots", "two-slots", "escaped", "finite", "escaped", "alternate-enums", "complete", "nulls"],
];
// prefix each shared row with the typed projection boundary it exercises
const cases = [
  ...slotCases.map((row) => ["slot", ...row]),
  ...scheduleCases.map((row) => ["schedule", ...row]),
];

// Load only the exact current schedule-slot projector closure.
function loadProjection() {
  const filename = "/fixture/publicSnapshot.ts";
  const source = fs.readFileSync(filename, "utf8");
  const parsed = ts.createSourceFile(
    filename,
    source,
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
  const definitions = parsed.statements.filter(
    (statement) =>
      ts.isVariableStatement(statement) &&
      statement.declarationList.declarations.some(
        (declaration) =>
          names.includes(declaration.name.getText(parsed))
      )
  );
  const extractedNames = definitions.map((statement) =>
    statement.declarationList.declarations[0].name.getText(parsed)
  );
  assert.deepEqual(extractedNames, names, "schedule projector boundary drifted");
  const exact = definitions
    .map((statement) => statement.getText(parsed))
    .join("\n");
  const result = ts.transpileModule(
    `${exact}\nmodule.exports = { toPublicSsrScheduleSlot, toPublicSsrSchedule };`,
    {
      fileName: filename,
      compilerOptions: {
        module: ts.ModuleKind.CommonJS,
        target: ts.ScriptTarget.ES2022,
      },
      reportDiagnostics: true,
    }
  );
  // reject syntax drift instead of silently changing the closed fixture
  if (result.diagnostics?.length) {
    throw new Error(
      ts.formatDiagnosticsWithColorAndContext(result.diagnostics, {
        getCanonicalFileName: (value) => value,
        getCurrentDirectory: () => "/fixture",
        getNewLine: () => "\n",
      })
    );
  }
  const moduleRecord = { exports: {} };
  compileFunction(result.outputText, ["module", "exports", "require"], {
    filename,
  })(moduleRecord, moduleRecord.exports, (name) => {
    assert.fail(`closed projector imported runtime dependency: ${name}`);
  });
  return moduleRecord.exports;
}

const {
  toPublicSsrSchedule: projectSchedule,
  toPublicSsrScheduleSlot: projectSlot,
} = loadProjection();

// Build one source vessel for a shared fixture mode.
function vesselFixture(mode) {
  const vessel = {
    abbreviation: "SUQ",
    id: "75",
    internalVesselField: "private",
    name: "Suquamish",
    speed: 18,
    tallVehicleCapacity: 60,
    vehicleCapacity: 120,
    vesselWatchUrl: "https://ferry.fyi/vessels/75",
  };
  // preserve the same optional and scalar edge states as the Rust fixture
  switch (mode) {
    case "missing":
      break;
    case "live":
      vessel.isAtDock = true;
      vessel.scheduledDepartureTime = 1_785_000_000;
      break;
    case "null":
      vessel.isAtDock = null;
      vessel.scheduledDepartureTime = null;
      break;
    case "nonfinite":
      vessel.isAtDock = null;
      vessel.scheduledDepartureTime = Number.NaN;
      vessel.speed = Number.POSITIVE_INFINITY;
      vessel.vehicleCapacity = Number.NEGATIVE_INFINITY;
      break;
    case "zero":
      vessel.isAtDock = false;
      vessel.scheduledDepartureTime = -0;
      vessel.speed = -0;
      break;
    case "escaped":
      vessel.abbreviation = 'S\\"Q';
      vessel.id = "vessel\n75";
      vessel.name = "Suquamish 😀";
      vessel.vesselWatchUrl = "https://ferry.fyi/vessels/75?x=\\";
      break;
    default:
      assert.fail(`bad vessel mode: ${mode}`);
  }
  return vessel;
}

// Build one optional source crossing for a shared fixture mode.
function crossingFixture(mode) {
  // missing and explicit null both stop at the TypeScript truthy guard
  if (mode === "missing") {
    return undefined;
  }
  if (mode === "null") {
    return null;
  }
  const crossing = {
    arrivalId: 14,
    createdAt: "private",
    departureDelta: null,
    departureId: 5,
    departureTime: 1_785_000_000,
    driveUpCapacity: 57,
    hasDriveUp: true,
    hasReservations: false,
    isCancelled: false,
    totalCapacity: 141,
  };
  // change only the current crossing allow-list fields
  switch (mode) {
    case "numeric-null":
      crossing.capacityReportUpdatedAt = null;
      crossing.reservableCapacity = null;
      crossing.vesselId = null;
      break;
    case "numeric-live":
      crossing.capacityReportUpdatedAt = 1_784_999_999;
      crossing.departureDelta = 60;
      crossing.reservableCapacity = 20;
      crossing.vesselId = "75";
      crossing.vesselName = "Suquamish";
      break;
    case "string-missing":
      crossing.arrivalId = "014";
      crossing.departureId = "005";
      break;
    case "null-strings":
      crossing.reservableCapacity = -0;
      crossing.vesselId = null;
      crossing.vesselName = null;
      break;
    case "nonfinite":
      crossing.arrivalId = Number.NaN;
      crossing.capacityReportUpdatedAt = Number.NEGATIVE_INFINITY;
      crossing.departureDelta = Number.NEGATIVE_INFINITY;
      crossing.departureId = Number.POSITIVE_INFINITY;
      crossing.departureTime = Number.NaN;
      crossing.driveUpCapacity = Number.POSITIVE_INFINITY;
      crossing.reservableCapacity = Number.NaN;
      crossing.totalCapacity = Number.NEGATIVE_INFINITY;
      crossing.vesselId = "nan-vessel";
      break;
    case "escaped":
      crossing.arrivalId = 'arrival\\"';
      crossing.departureId = "departure\n5";
      crossing.vesselId = "vessel\\75";
      crossing.vesselName = "Ferry 😀";
      break;
    case "fractional-id":
      crossing.arrivalId = 1e21;
      crossing.departureId = -0;
      break;
    default:
      assert.fail(`bad crossing mode: ${mode}`);
  }
  return crossing;
}

// Build one optional estimate with exact required-field validity rules.
function estimateFixture(mode) {
  // missing and explicit null both stop at the slot estimate truthy guard
  if (mode === "missing") {
    return undefined;
  }
  if (mode === "null") {
    return null;
  }
  const estimate = {
    driveUpCapacity: 57,
    internalEstimateField: "private",
    reservableCapacity: null,
  };
  // cover required rejection, empty arrays, finite guards and every enum family
  switch (mode) {
    case "minimal":
      break;
    case "complete":
      estimate.confidence = "high";
      estimate.factors = [
        {
          detail: "Heavy recent demand",
          impact: "higher",
          internalFactorField: "private",
          label: "Demand",
        },
        {
          detail: "Normal service",
          impact: "neutral",
          internalFactorField: "private",
          label: "Service",
        },
      ];
      estimate.fullProbability = 0.82;
      estimate.fullRisk = "high";
      estimate.reservableCapacity = 20;
      estimate.routeClass = "standard";
      estimate.sampleSize = 20;
      estimate.source = "historical";
      break;
    case "empty-factors":
      estimate.confidence = "low";
      estimate.factors = [];
      estimate.fullRisk = "low";
      estimate.routeClass = "high-variance";
      estimate.source = "live";
      break;
    case "alternate-enums":
      estimate.confidence = "medium";
      estimate.factors = [
        {
          detail: "Lower historical demand",
          impact: "lower",
          internalFactorField: "private",
          label: "History",
        },
      ];
      estimate.fullRisk = "likely";
      estimate.routeClass = "reservation";
      estimate.source = "disruption";
      break;
    case "unlikely-risk":
      estimate.fullRisk = "unlikely";
      estimate.source = "blended";
      break;
    case "invalid-drive-missing":
      delete estimate.driveUpCapacity;
      break;
    case "invalid-drive-nonfinite":
      estimate.driveUpCapacity = Number.NaN;
      break;
    case "invalid-reservable-missing":
      delete estimate.reservableCapacity;
      break;
    case "invalid-reservable-nonfinite":
      estimate.reservableCapacity = Number.POSITIVE_INFINITY;
      break;
    case "optional-nonfinite":
      estimate.fullProbability = Number.NaN;
      estimate.sampleSize = Number.NEGATIVE_INFINITY;
      break;
    default:
      assert.fail(`bad estimate mode: ${mode}`);
  }
  return estimate;
}

// Build one optional tide with exact string, null, and finite guards.
function tideFixture(mode) {
  // missing and explicit null both stop at the slot tide truthy guard
  if (mode === "missing") {
    return undefined;
  }
  if (mode === "null") {
    return null;
  }
  const tide = {
    internalTideField: "private",
    stationId: "9447659",
    waterLevelM: null,
  };
  // exercise only fields copied by the current tide projector
  switch (mode) {
    case "minimal":
      break;
    case "complete":
      tide.arrivalStationId = "9447130";
      tide.arrivalWaterLevelM = null;
      tide.lowestWaterLevelM = -0.5;
      tide.waterLevelM = 0.1;
      break;
    case "optionals-nonfinite":
      tide.arrivalStationId = null;
      tide.arrivalWaterLevelM = Number.NaN;
      tide.lowestWaterLevelM = Number.POSITIVE_INFINITY;
      tide.waterLevelM = Number.NEGATIVE_INFINITY;
      break;
    case "signed-zero":
      tide.arrivalStationId = "zero-station";
      tide.arrivalWaterLevelM = -0;
      tide.lowestWaterLevelM = null;
      tide.waterLevelM = -0;
      break;
    default:
      assert.fail(`bad tide mode: ${mode}`);
  }
  return tide;
}

// Build one optional weather object without adding value defaults.
function weatherFixture(mode) {
  // missing and explicit null both stop at the slot weather truthy guard
  if (mode === "missing") {
    return undefined;
  }
  if (mode === "null") {
    return null;
  }
  const weather = { internalWeatherField: "private" };
  // assign all six required fields for each typed fixture
  switch (mode) {
    case "nulls":
      Object.assign(weather, {
        cloudCoverPercent: null,
        highTemperatureC: null,
        precipitationMm: null,
        temperatureC: null,
        windGustKmh: null,
        windSpeedKmh: null,
      });
      break;
    case "finite":
      Object.assign(weather, {
        cloudCoverPercent: 25,
        highTemperatureC: 20,
        precipitationMm: 0,
        temperatureC: 15,
        windGustKmh: null,
        windSpeedKmh: 10,
      });
      break;
    case "nonfinite":
      Object.assign(weather, {
        cloudCoverPercent: Number.NaN,
        highTemperatureC: Number.POSITIVE_INFINITY,
        precipitationMm: Number.NEGATIVE_INFINITY,
        temperatureC: -0,
        windGustKmh: null,
        windSpeedKmh: 0,
      });
      break;
    default:
      assert.fail(`bad weather mode: ${mode}`);
  }
  return weather;
}

// Build one complete typed source slot for the current projector allow-list.
function slotFixture(
  vesselMode,
  slotMode,
  crossingMode,
  estimateMode,
  tideMode,
  weatherMode
) {
  const slot = {
    allowsPassengers: true,
    allowsVehicles: false,
    crossing: crossingFixture(crossingMode),
    estimate: estimateFixture(estimateMode),
    hasPassed: false,
    internalSlotField: "private",
    mateId: "14",
    time: 1_785_000_000,
    tide: tideFixture(tideMode),
    vessel: vesselFixture(vesselMode),
    weather: weatherFixture(weatherMode),
    wuid: "fixture-slot",
  };
  // vary only the slot fields owned by the bounded Rust projection
  switch (slotMode) {
    case "missing":
      break;
    case "null":
      slot.arrivalTime = null;
      slot.vesselPosition = null;
      break;
    case "finite":
      slot.arrivalTime = 1_785_003_600;
      slot.cancellationReason = "tidal";
      slot.vesselPosition = 1;
      break;
    case "nonfinite":
      slot.arrivalTime = Number.POSITIVE_INFINITY;
      slot.cancellationReason = "weather";
      slot.time = Number.NEGATIVE_INFINITY;
      slot.vesselPosition = Number.NaN;
      break;
    case "zero":
      slot.arrivalTime = -0;
      slot.cancellationReason = "tidal";
      slot.vesselPosition = 0;
      break;
    default:
      assert.fail(`bad slot mode: ${slotMode}`);
  }
  return slot;
}

// Prove one projected slot contains only its explicit public allow-lists.
function assertSlotAllowlist(output) {
  assert.equal(output.internalSlotField, undefined);
  assert.equal(output.vessel.internalVesselField, undefined);
  // a present crossing must retain only its explicit allow-list
  if (output.crossing !== undefined) {
    assert.equal(output.crossing.createdAt, undefined);
  }
  // present estimates retain neither estimate nor factor private fields
  if (output.estimate !== undefined) {
    assert.equal(output.estimate.internalEstimateField, undefined);
    assert.equal(output.estimate.factors?.[0]?.internalFactorField, undefined);
  }
  // present tide and weather values retain only their explicit allow-lists
  if (output.tide !== undefined) {
    assert.equal(output.tide.internalTideField, undefined);
  }
  if (output.weather !== undefined) {
    assert.equal(output.weather.internalWeatherField, undefined);
  }
}

// Emit one current TypeScript slot observation as exact JSON bytes.
function observeSlot([
  id,
  vesselMode,
  slotMode,
  crossingMode,
  estimateMode,
  tideMode,
  weatherMode,
]) {
  const output = projectSlot(
    slotFixture(
      vesselMode,
      slotMode,
      crossingMode,
      estimateMode,
      tideMode,
      weatherMode
    )
  );
  assertSlotAllowlist(output);
  return `${id}\t${Buffer.from(JSON.stringify(output), "utf8").toString("hex")}`;
}

// Build one complete outer schedule fixture around the shared slot builder.
function scheduleFixture(
  scheduleMode,
  vesselMode,
  slotMode,
  crossingMode,
  estimateMode,
  tideMode,
  weatherMode
) {
  const first = slotFixture(
    vesselMode,
    slotMode,
    crossingMode,
    estimateMode,
    tideMode,
    weatherMode
  );
  const slots = [first];
  // the two-slot case proves source-order mapping through the same writer
  if (scheduleMode === "two-slots") {
    slots.push({ ...first, time: first.time + 60, wuid: "fixture-slot-2" });
  }
  const schedule = {
    date: "2026-08-31",
    internalScheduleField: "private",
    key: "5-14-2026-08-31",
    mateId: "14",
    slots,
    terminalId: "5",
    validRange: null,
  };
  let timestamp = 1_785_000_000;
  // vary only the outer fields owned by the current schedule projector
  switch (scheduleMode) {
    case "full":
    case "two-slots":
      schedule.sourceUpdatedAt = 1_784_999_999;
      schedule.validRange = { from: 1_784_990_000, to: 1_785_090_000 };
      break;
    case "source-null":
      schedule.sourceUpdatedAt = null;
      break;
    case "source-missing":
      break;
    case "source-nonfinite":
      schedule.sourceUpdatedAt = Number.POSITIVE_INFINITY;
      timestamp = Number.NEGATIVE_INFINITY;
      break;
    case "valid-nonfinite":
      schedule.validRange = {
        from: Number.NaN,
        to: Number.POSITIVE_INFINITY,
      };
      break;
    default:
      assert.fail(`bad schedule mode: ${scheduleMode}`);
  }
  return { schedule, timestamp };
}

// Emit one current TypeScript outer schedule observation as exact JSON bytes.
function observeSchedule([
  id,
  scheduleMode,
  vesselMode,
  slotMode,
  crossingMode,
  estimateMode,
  tideMode,
  weatherMode,
]) {
  const output = projectSchedule(
    scheduleFixture(
      scheduleMode,
      vesselMode,
      slotMode,
      crossingMode,
      estimateMode,
      tideMode,
      weatherMode
    )
  );
  assert.equal(output.schedule.internalScheduleField, undefined);
  // every mapped slot must satisfy the same recursive allow-list
  for (const slot of output.schedule.slots) {
    assertSlotAllowlist(slot);
  }
  return `${id}\t${Buffer.from(JSON.stringify(output), "utf8").toString("hex")}`;
}

// Dispatch one shared row to its typed projection boundary.
function observe([kind, ...row]) {
  // reject unknown fixture kinds rather than silently choosing a boundary
  if (kind === "slot") {
    return observeSlot(row);
  }
  assert.equal(kind, "schedule");
  return observeSchedule(row);
}

// Emit either the shared matrix or exact-source observations.
function main() {
  // keep the shared case order stable for both implementations
  if (process.argv[2] === "--inputs") {
    process.stdout.write(`${cases.map((row) => row.join("\t")).join("\n")}\n`);
    return;
  }
  assert.equal(process.argv[2], "--observe");
  process.stdout.write(`${cases.map(observe).join("\n")}\n`);
}

main();
