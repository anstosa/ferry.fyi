"use strict";

const fs = require("node:fs");
const Module = require("node:module");
const path = require("node:path");
const ts = require("typescript");

const SOURCE_PATH = path.resolve("server/lib/fillTiming.ts");
const DEPARTURE_AT = 2_000_000_000;
const ANCHOR_AT = DEPARTURE_AT - 40 * 60;

// compile and execute the canonical TypeScript module without database effects
function loadCanonicalModule() {
  const source = fs.readFileSync(SOURCE_PATH, "utf8");
  const output = ts.transpileModule(source, {
    compilerOptions: {
      module: ts.ModuleKind.CommonJS,
      target: ts.ScriptTarget.ES2022,
    },
    fileName: SOURCE_PATH,
  }).outputText;
  const loaded = new Module(SOURCE_PATH, module);
  loaded.filename = SOURCE_PATH;
  loaded.paths = Module._nodeModulePaths(path.dirname(SOURCE_PATH));
  loaded._compile(output, SOURCE_PATH);
  return loaded.exports;
}

// encode one binary64 value without decimal formatting ambiguity
function bits(value) {
  const bytes = Buffer.allocUnsafe(8);
  bytes.writeDoubleBE(value);
  return bytes.readBigUInt64BE().toString(16).padStart(16, "0");
}

// encode one optional binary64 field
function optionalBits(value) {
  return value === null || value === undefined ? "null" : bits(value);
}

// build one authoritative active observation
function observation(receivedAt, driveUpSpaces, overrides = {}) {
  return {
    allocationGroupId: `group-${receivedAt}`,
    departureTime: DEPARTURE_AT,
    driveUpDisplayed: true,
    driveUpSpaces,
    isCancelled: false,
    maxSpaceCount: 120,
    pollId: `poll-${receivedAt}`,
    receivedAt,
    reportingStateAtReceipt: "active",
    sourceKind: "wsf-direct",
    usableForFillLabel: true,
    vesselId: "15",
    ...overrides,
  };
}

// encode every generated capacity and causal rate field
function resultLine(name, capacity, distribution) {
  const range = capacity.fillRange ?? {};
  const projection = capacity.projection ?? {};
  const rate = projection.rate ?? {};
  return [
    name,
    capacity.state,
    optionalBits(capacity.anchorAgeSeconds),
    optionalBits(capacity.anchorAt),
    capacity.confidence,
    optionalBits(capacity.fillAt),
    optionalBits(range.earliest),
    optionalBits(range.latest),
    optionalBits(capacity.observedSpacesAtAnchor),
    optionalBits(capacity.predictedSpacesAtArrival),
    capacity.priorKind ?? "null",
    optionalBits(rate.maximum),
    optionalBits(rate.minimum),
    optionalBits(rate.mostLikely),
    optionalBits(projection.totalSpaces),
    optionalBits(distribution?.anchorAt),
    optionalBits(distribution?.spacesAtAnchor),
    optionalBits(distribution?.minimum),
    optionalBits(distribution?.mostLikely),
    optionalBits(distribution?.maximum),
  ].join("|");
}

const canonical = loadCanonicalModule();
const anchorTwenty = DEPARTURE_AT - 20 * 60;
const predictedAnchor = DEPARTURE_AT - 10 * 60;
const directZero = observation(ANCHOR_AT, 0);
const tiedRepair = observation(ANCHOR_AT, 120, {
  allocationGroupId: directZero.allocationGroupId,
  pollId: directZero.pollId,
  reportingStateAtReceipt: "unknown",
  sourceKind: "repair-derived",
  usableForFillLabel: false,
});
const cases = [
  ["cold-zero-prior", { arrivalAt: DEPARTURE_AT - 20 * 60, asOf: ANCHOR_AT, departureEstimate: 0, observations: [observation(ANCHOR_AT, 30)], projectedDepartureAt: DEPARTURE_AT }],
  ["positive-departure", { arrivalAt: DEPARTURE_AT - 5 * 60, asOf: anchorTwenty, departureEstimate: 10, observations: [observation(anchorTwenty, 30)], projectedDepartureAt: DEPARTURE_AT }],
  ["direct-zero", { arrivalAt: ANCHOR_AT + 5 * 60, asOf: ANCHOR_AT, departureEstimate: 0, observations: [observation(ANCHOR_AT - 60, 3), directZero], projectedDepartureAt: DEPARTURE_AT }],
  ["tied-direct-authority", { arrivalAt: ANCHOR_AT + 5 * 60, asOf: ANCHOR_AT, departureEstimate: 0, observations: [tiedRepair, directZero], projectedDepartureAt: DEPARTURE_AT }],
  ["live-only", { arrivalAt: ANCHOR_AT + 5 * 60, asOf: ANCHOR_AT, departureEstimate: 40, observations: [observation(ANCHOR_AT - 120, 40), observation(ANCHOR_AT - 60, 35), observation(ANCHOR_AT, 30)], projectedDepartureAt: DEPARTURE_AT }],
  ["blended-live", { arrivalAt: DEPARTURE_AT - 20 * 60, asOf: ANCHOR_AT, departureEstimate: 0, observations: [observation(ANCHOR_AT - 900, 60), observation(ANCHOR_AT - 600, 50), observation(ANCHOR_AT - 300, 40), observation(ANCHOR_AT, 30)], projectedDepartureAt: DEPARTURE_AT }],
  ["predicted-full", { arrivalAt: predictedAnchor + 120, asOf: predictedAnchor + 60, departureEstimate: null, observations: [observation(predictedAnchor - 270, 10), observation(predictedAnchor - 120, 5), observation(predictedAnchor, 1)], projectedDepartureAt: DEPARTURE_AT }],
  ["repair-boundary", { arrivalAt: ANCHOR_AT + 300, asOf: ANCHOR_AT + 1, departureEstimate: 0, observations: [observation(ANCHOR_AT, 30), observation(ANCHOR_AT + 1, 120, { sourceKind: "repair-derived" })], projectedDepartureAt: DEPARTURE_AT }],
  ["stale", { arrivalAt: DEPARTURE_AT - 20 * 60, asOf: ANCHOR_AT + 181, departureEstimate: 0, observations: [observation(ANCHOR_AT, 30)], projectedDepartureAt: DEPARTURE_AT }],
  ["invalid-projection", { arrivalAt: DEPARTURE_AT - 20 * 60, asOf: ANCHOR_AT, departureEstimate: 0, observations: [observation(ANCHOR_AT, 30, { maxSpaceCount: 29 })], projectedDepartureAt: DEPARTURE_AT }],
];

// execute both exported functions over the identical causal fixture
for (const [name, input] of cases) {
  process.stdout.write(
    `${resultLine(name, canonical.predictFillTiming(input), canonical.getFillTimingRateDistribution(input))}\n`
  );
}
