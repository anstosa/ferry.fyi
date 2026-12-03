"use strict";

const STALE_SECONDS = 30 * 60;
const EARLY_HOURS = 4;

// retain the source's nullish capacity addition
const available = (crossing) =>
  crossing.driveUpCapacity + (crossing.reservableCapacity ?? 0);

// retain falsey timestamp and strict age behavior
const stale = (crossing, now) => {
  // missing and falsey timestamps are stale before age arithmetic
  if (!crossing.capacityReportUpdatedAt) {
    return true;
  }
  return now - crossing.capacityReportUpdatedAt > STALE_SECONDS;
};

// retain shared existence, future-sailing, and cancellation guards
const classifiable = (crossing, slotTime, now) => {
  // shared guards reject absent, passed, and cancelled sailings
  if (!crossing || slotTime <= now || crossing.isCancelled) {
    return false;
  }
  return true;
};

// project the current legacy classifier without loading server models
const legacy = (crossing, slotTime, now, totalCapacity) => {
  // apply shared guards before capacity inspection
  if (!classifiable(crossing, slotTime, now)) {
    return false;
  }
  const hours = (slotTime - now) / 3600;
  // full rows become placeholders strictly after four hours
  if (available(crossing) >= totalCapacity && hours > EARLY_HOURS) {
    return true;
  }
  return available(crossing) >= totalCapacity && stale(crossing, now);
};

// project the current durable reporting-state classifier
const stateful = (crossing, slotTime, now, totalCapacity) => {
  // apply shared guards before capacity inspection
  if (!classifiable(crossing, slotTime, now)) {
    return false;
  }
  // preserve partial live reports regardless of reporting state
  if (available(crossing) < totalCapacity) {
    return false;
  }
  // non-finite reporting state identifies a never-started placeholder
  if (!Number.isFinite(crossing.capacityReportingStartedAt)) {
    return true;
  }
  return stale(crossing, now);
};

const NOW = 1_750_000_000;
const base = {
  capacityReportUpdatedAt: NOW - 60,
  capacityReportingStartedAt: NOW - 7200,
  driveUpCapacity: 120,
  isCancelled: false,
  reservableCapacity: 0,
};
const cases = [
  [legacy, base, NOW + 4 * 3600, false],
  [legacy, base, NOW + 4 * 3600 + 1, true],
  [legacy, { ...base, capacityReportUpdatedAt: NOW - 1800 }, NOW + 1800, false],
  [legacy, { ...base, capacityReportUpdatedAt: NOW - 1801 }, NOW + 1800, true],
  [stateful, { ...base, capacityReportingStartedAt: null }, NOW + 900, true],
  [stateful, { ...base, driveUpCapacity: 119 }, NOW + 900, false],
  [stateful, { ...base, driveUpCapacity: 121, capacityReportingStartedAt: null }, NOW + 900, true],
  [stateful, { ...base, capacityReportUpdatedAt: undefined }, NOW + 900, true],
  [stateful, { ...base, capacityReportUpdatedAt: NOW + 60 }, NOW + 900, false],
  [stateful, { ...base, capacityReportUpdatedAt: 0 }, NOW + 900, true],
  [stateful, base, NOW, false],
  [stateful, { ...base, isCancelled: true }, NOW + 900, false],
  [stateful, undefined, NOW + 900, false],
  [stateful, { ...base, capacityReportingStartedAt: Number.POSITIVE_INFINITY }, NOW + 900, true],
  [stateful, { ...base, reservableCapacity: null }, NOW + 900, false],
  [stateful, { ...base, driveUpCapacity: 100, reservableCapacity: 20 }, NOW + 900, false],
];

// validate every closed source fixture without providers or environment state
for (const [classifier, crossing, slotTime, expected] of cases) {
  const actual = classifier(crossing, slotTime, NOW, 120);
  // stop on the first parity mismatch
  if (actual !== expected) {
    throw new Error(`capacity classifier mismatch: ${actual} !== ${expected}`);
  }
}

process.stdout.write("forecast capacity reporting oracle: 16 cases passed\n");
