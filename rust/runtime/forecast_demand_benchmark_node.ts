#!/usr/bin/env node

import { performance } from "node:perf_hooks";

import {
  createDemandShockHistoryIndex,
  getDemandShockAdjustment,
} from "../../server/lib/forecastDemandShock.ts";

const DAY_SECONDS = 24 * 60 * 60;
const HISTORY_DAYS = 730;
const SLOT_HOURS = Object.freeze([8, 9, 10, 12, 13, 14, 15]);
const TARGET_HOURS = Object.freeze([13, 14, 14, 15]);
const TOTAL_CAPACITIES = Object.freeze([188, 200, 220]);
const AS_OF_SECONDS = Date.parse("2026-11-13T12:00:00-08:00") / 1_000;
const AS_OF_DAY_START_SECONDS = Date.parse("2026-11-13T00:00:00-08:00") / 1_000;

// calculate one deterministic occupied share from the frozen fixture
function occupiedShare(dayIndex, slotIndex) {
  const ageDays = HISTORY_DAYS - 1 - dayIndex;
  // model the frozen fixture's recent regime shift
  if (ageDays <= 20) {
    // model its stronger finalized same-day demand
    if (ageDays === 0 && slotIndex <= 2) {
      return 0.94;
    }
    return 0.82 + ((dayIndex + slotIndex) % 5) * 0.015;
  }
  return 0.62 + ((dayIndex * SLOT_HOURS.length + slotIndex) % 9) * 0.01;
}

// build one synthetic crossing from the frozen fixture
function crossing(dayIndex, slotIndex) {
  const rowIndex = dayIndex * SLOT_HOURS.length + slotIndex;
  const dayStart =
    AS_OF_DAY_START_SECONDS - (HISTORY_DAYS - 1 - dayIndex) * DAY_SECONDS;
  const totalCapacity = TOTAL_CAPACITIES[rowIndex % TOTAL_CAPACITIES.length];
  const occupiedVehicles = Math.round(
    totalCapacity * occupiedShare(dayIndex, slotIndex)
  );
  const availableVehicles = totalCapacity - occupiedVehicles;
  const reservableCapacity =
    rowIndex % 3 === 0 ? Math.min(18, availableVehicles) : 0;
  return {
    arrivalId: "14",
    departureDelta: (rowIndex % 4) * 60,
    departureId: "5",
    departureTime: dayStart + SLOT_HOURS[slotIndex] * 60 * 60,
    driveUpCapacity: availableVehicles - reservableCapacity,
    isCancelled: rowIndex % 257 === 0,
    reservableCapacity,
    totalCapacity,
  };
}

// build the frozen 48-target batch
function targets() {
  return Array.from({ length: 48 }, (_, targetIndex) => {
    const dayOffset = Math.floor(targetIndex / TARGET_HOURS.length);
    const hour = TARGET_HOURS[targetIndex % TARGET_HOURS.length];
    return {
      arrivalId: "14",
      departureId: "5",
      departureTime:
        AS_OF_DAY_START_SECONDS + dayOffset * DAY_SECONDS + hour * 60 * 60,
      targetCapacity: TOTAL_CAPACITIES[targetIndex % TOTAL_CAPACITIES.length],
    };
  });
}

// build the frozen 16 estimator base samples
function baseSamples() {
  return Array.from({ length: 16 }, (_, sampleIndex) => {
    const reservableCapacity = sampleIndex % 4 === 0 ? 10 : 0;
    const occupiedVehicles = 146 + (sampleIndex % 5) * 2;
    return {
      driveUpCapacity: 200 - occupiedVehicles - reservableCapacity,
      reservableCapacity,
      weight: 1 + (sampleIndex % 3) * 0.25,
    };
  });
}

// build all 5,110 frozen crossings once outside measurement
function buildForecastDemandShockFixture() {
  const history = [];
  // retain source service-day order
  for (let dayIndex = 0; dayIndex < HISTORY_DAYS; dayIndex += 1) {
    // retain source slot order within each service day
    for (let slotIndex = 0; slotIndex < SLOT_HOURS.length; slotIndex += 1) {
      history.push(crossing(dayIndex, slotIndex));
    }
  }
  return {
    asOf: AS_OF_SECONDS,
    baseSamples: baseSamples(),
    history,
    targets: targets(),
  };
}

// encode one binary64 value for byte-exact cross-runtime comparison
function floatToken(value) {
  const bytes = new ArrayBuffer(8);
  const view = new DataView(bytes);
  view.setFloat64(0, value, false);
  return view.getBigUint64(0, false).toString(16).padStart(16, "0");
}

// encode one nullable production demand-shock signal
function signalToken(signal) {
  // retain null as a distinct structural token
  if (signal === null) {
    return "-";
  }
  return [
    signal.baseOccupiedShare === null
      ? "-"
      : floatToken(signal.baseOccupiedShare),
    floatToken(signal.effectiveSampleSize),
    floatToken(signal.occupiedShareDelta),
    floatToken(signal.observedOccupiedShare),
    floatToken(signal.rawResidual),
    floatToken(signal.referenceOccupiedShare),
    String(signal.sampleSize),
    signal.targetOccupiedShare === null
      ? "-"
      : floatToken(signal.targetOccupiedShare),
  ].join(",");
}

// encode every returned property in stable target order
function adjustmentTokens(adjustments) {
  return adjustments.map((adjustment, index) =>
    [
      String(index),
      floatToken(adjustment.occupiedShareDelta),
      signalToken(adjustment.recentRegime),
      signalToken(adjustment.sameDay),
    ].join("|")
  );
}

// execute the fixed 48-target production adjustment batch
function executeBatch(fixture, history) {
  return fixture.targets.map((target) =>
    getDemandShockAdjustment({
      asOf: fixture.asOf,
      baseSamples: fixture.baseSamples,
      history,
      target,
    })
  );
}

// require one positive integer command argument
function positiveInteger(value, name) {
  const parsed = Number.parseInt(value ?? "");
  // reject missing, partial and nonpositive counts
  if (
    !Number.isSafeInteger(parsed) ||
    parsed <= 0 ||
    String(parsed) !== value
  ) {
    throw new Error(`invalid ${name}`);
  }
  return parsed;
}

// verify or measure only the two frozen production subphases
function main() {
  const fixture = buildForecastDemandShockFixture();
  const goldenIndex = createDemandShockHistoryIndex(fixture.history);
  const goldenTokens = adjustmentTokens(executeBatch(fixture, goldenIndex));
  const mode = process.argv[3] ?? "verify";
  // emit a byte-exact oracle without timing work
  if (mode === "verify") {
    process.stdout.write(`${goldenTokens.join("\n")}\n`);
    return;
  }
  // accept only the explicit timing mode
  if (mode !== "time") {
    throw new Error("expected verify or time mode");
  }
  const warmups = positiveInteger(process.argv[4], "warmups");
  const samples = positiveInteger(process.argv[5], "samples");
  // warm both phases and retain parity outside measurement
  for (let index = 0; index < warmups; index += 1) {
    const history = createDemandShockHistoryIndex(fixture.history);
    const actual = adjustmentTokens(executeBatch(fixture, history));
    // reject optimizer or source drift before sampling
    if (actual.join("\n") !== goldenTokens.join("\n")) {
      throw new Error(`warmup output mismatch at ${index}`);
    }
  }
  const historyIndexBuildNs = [];
  const reusedIndexAdjustmentBatchNs = [];
  // measure one fresh index and its corresponding fixed adjustment batch
  for (let index = 0; index < samples; index += 1) {
    const indexStart = performance.now();
    const history = createDemandShockHistoryIndex(fixture.history);
    const indexEnd = performance.now();
    const batchStart = performance.now();
    const actual = executeBatch(fixture, history);
    const batchEnd = performance.now();
    // verify every measured output after stopping both phase timers
    if (adjustmentTokens(actual).join("\n") !== goldenTokens.join("\n")) {
      throw new Error(`measured output mismatch at ${index}`);
    }
    historyIndexBuildNs.push(Math.round((indexEnd - indexStart) * 1_000_000));
    reusedIndexAdjustmentBatchNs.push(
      Math.round((batchEnd - batchStart) * 1_000_000)
    );
  }
  process.stdout.write(
    `${JSON.stringify({
      history_index_build_ns: historyIndexBuildNs,
      reused_index_adjustment_batch_ns: reusedIndexAdjustmentBatchNs,
    })}\n`
  );
}

main();
