"use strict";

const fs = require("node:fs");
const Module = require("node:module");
const path = require("node:path");
const ts = require("typescript");

const SOURCE_PATH = path.resolve("server/lib/sailingChance.ts");

// compile and execute the canonical TypeScript module without provider effects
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

// encode one binary64 result without decimal formatting ambiguity
function bits(value) {
  const bytes = Buffer.allocUnsafe(8);
  bytes.writeDoubleBE(value);
  return bytes.readBigUInt64BE().toString(16).padStart(16, "0");
}

// encode one nullable binary64 field
function optionalBits(value) {
  return value === null || value === undefined ? "null" : bits(value);
}

// encode one nullable probability vector
function optionalVector(values) {
  // encode each nullable probability in order
  return values.map(optionalBits).join(",");
}

// encode one required probability vector
function requiredVector(values) {
  // encode each timing probability in order
  return values.map(bits).join(",");
}

// encode one chance result in generated response field order
function chanceLine(name, estimate) {
  const { chance, spacesAtArrivalRange } = estimate;
  const depletion = chance.depletionRateRange
    ? [
        bits(chance.depletionRateRange.minimum),
        bits(chance.depletionRateRange.mostLikely),
        bits(chance.depletionRateRange.maximum),
      ].join(",")
    : "null";
  const spaces = spacesAtArrivalRange
    ? [bits(spacesAtArrivalRange.minimum), bits(spacesAtArrivalRange.maximum)].join(",")
    : "null";
  return [
    `chance:${name}`,
    chance.basis,
    optionalBits(chance.capacityProbability),
    depletion,
    optionalBits(chance.forecastFullProbability),
    optionalVector(chance.probabilities),
    requiredVector(chance.timingProbabilities),
    spaces,
  ].join("|");
}

// construct the minimal canonical capacity value consumed by this module
function capacity(state) {
  return {
    anchorAgeSeconds: null,
    anchorAt: null,
    confidence: "low",
    fillAt: null,
    fillRange: null,
    modelVersion: "fill-linear-v1",
    observedSpacesAtAnchor: null,
    predictedSpacesAtArrival: null,
    priorKind: null,
    state,
  };
}

// construct one exact point travel prior
function pointUncertainty(arrivalAt) {
  return {
    earliestArrivalAt: arrivalAt,
    latestArrivalAt: arrivalAt,
    modelVersion: "triangular-travel-v1",
    widthSeconds: 0,
  };
}

const canonical = loadCanonicalModule();
const lines = [];

// cover normal, widened, and invalid travel provider inputs
for (const [name, input] of [
  ["drive-no-traffic", { durationSeconds: 600, mode: "drive", routeRequestedAt: 1000, staticDurationSeconds: 300, trafficAware: false }],
  ["walk-traffic", { durationSeconds: 600, mode: "walk", routeRequestedAt: 1000, staticDurationSeconds: null, trafficAware: true }],
  ["invalid", { durationSeconds: Number.NaN, mode: "walk", routeRequestedAt: Number.POSITIVE_INFINITY, staticDurationSeconds: -1, trafficAware: true }],
]) {
  const value = canonical.createTravelUncertainty(input);
  lines.push(
    [`uncertainty:${name}`, bits(value.earliestArrivalAt), bits(value.latestArrivalAt), value.modelVersion, bits(value.widthSeconds)].join("|")
  );
}

const point = pointUncertainty(1060);
const spread = canonical.createTravelUncertainty({
  durationSeconds: 600,
  mode: "drive",
  routeRequestedAt: 1000,
  staticDurationSeconds: 480,
  trafficAware: true,
});

// cover every result branch and the strict point-mass boundary
for (const [name, input] of [
  ["ineligible", { arrivalAt: 1060, capacity: capacity("available"), eligibilityReason: "cancelled", latestArrivalAt: 2000, mode: "drive", rateDistribution: { anchorAt: 1000, spacesAtAnchor: 2, minimum: 1, mostLikely: 1, maximum: 1 }, travelUncertainty: point }],
  ["already-full", { arrivalAt: 1060, capacity: capacity("already-full"), eligibilityReason: null, latestArrivalAt: 2000, mode: "drive", rateDistribution: null, travelUncertainty: point }],
  ["walk", { arrivalAt: 1060, capacity: capacity("already-full"), eligibilityReason: null, forecastFullProbability: 1, latestArrivalAt: 1060, mode: "walk", rateDistribution: null, travelUncertainty: point }],
  ["unknown", { arrivalAt: 1060, capacity: null, eligibilityReason: null, latestArrivalAt: 2000, mode: "drive", rateDistribution: null, travelUncertainty: point }],
  ["forecast", { arrivalAt: 1060, capacity: null, eligibilityReason: null, forecastFullProbability: 0.25, latestArrivalAt: 1060, mode: "drive", rateDistribution: null, travelUncertainty: point }],
  ["point-equal", { arrivalAt: 1060, capacity: capacity("available"), eligibilityReason: null, latestArrivalAt: 2000, mode: "drive", rateDistribution: { anchorAt: 1000, spacesAtAnchor: 1, minimum: 1, mostLikely: 1, maximum: 1 }, travelUncertainty: point }],
  ["point-above", { arrivalAt: 1060, capacity: capacity("available"), eligibilityReason: null, latestArrivalAt: 2000, mode: "drive", rateDistribution: { anchorAt: 1000, spacesAtAnchor: 2, minimum: 1, mostLikely: 1, maximum: 1 }, travelUncertainty: point }],
  ["triangular", { arrivalAt: 1600, capacity: capacity("available"), eligibilityReason: null, latestArrivalAt: 1900, mode: "drive", rateDistribution: { anchorAt: 1300, spacesAtAnchor: 20, minimum: 1, mostLikely: 2, maximum: 4 }, travelUncertainty: spread }],
]) {
  lines.push(chanceLine(name, canonical.estimateSailingChance(input)));
}

process.stdout.write(`${lines.join("\n")}\n`);
