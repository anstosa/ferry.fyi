"use strict";

const fs = require("node:fs");
const process = require("node:process");
const vm = require("node:vm");
const ts = require("typescript");

const forecastSource = fs.readFileSync("server/lib/forecast.ts", "utf8");
const mathSource = fs.readFileSync("shared/lib/math.ts", "utf8");
const helperStart = forecastSource.indexOf("const getFullRisk = (");
const helperEnd = forecastSource.indexOf("// formatted count", helperStart);

// fail closed before compiling anything except the current helper block
if (helperStart < 0 || helperEnd < 0) {
  throw new Error("forecast coherence source boundaries drifted");
}

const helperSource = forecastSource.slice(helperStart, helperEnd);
const projectionSource = `${mathSource}\n${helperSource}\nmodule.exports = { getFullRisk, reconcileForecastCoherence };`;
const transpiled = ts.transpileModule(projectionSource, {
  compilerOptions: {
    module: ts.ModuleKind.CommonJS,
    target: ts.ScriptTarget.ES2022,
  },
  reportDiagnostics: true,
});

// reject syntax diagnostics instead of testing a changed extraction
if (transpiled.diagnostics?.length) {
  const diagnosticText = ts.formatDiagnosticsWithColorAndContext(
    transpiled.diagnostics,
    {
      getCanonicalFileName: (fileName) => fileName,
      getCurrentDirectory: () => process.cwd(),
      getNewLine: () => "\n",
    }
  );
  throw new Error(diagnosticText);
}

const moduleRecord = { exports: {} };
vm.runInNewContext(transpiled.outputText, {
  module: moduleRecord,
  exports: moduleRecord.exports,
});
const helpers = moduleRecord.exports;

// encode binary64 bits while treating unspecified NaN payloads as one class
const numberToken = (value) => {
  if (value === null || value === undefined) {
    return "n";
  }
  // NaN payload and sign bits are not part of the ECMAScript numeric contract
  if (Number.isNaN(value)) {
    return "nan";
  }
  const buffer = new ArrayBuffer(8);
  const view = new DataView(buffer);
  view.setFloat64(0, value, false);
  return `x${view.getBigUint64(0, false).toString(16).padStart(16, "0")}`;
};

// construct one complete caller-owned estimate fixture
const estimate = (
  marker,
  driveUpCapacity,
  reservableCapacity,
  fullProbability
) => ({
  confidence: "medium",
  driveUpCapacity,
  fullProbability,
  fullRisk: "unlikely",
  marker,
  metadata: [3, 1, 4],
  reservableCapacity,
  source: "live",
});

// encode all fields needed to prove rewriting and unrelated-field preservation
const estimateToken = (value) =>
  [
    `drive=${numberToken(value.driveUpCapacity)}`,
    `reserve=${numberToken(value.reservableCapacity)}`,
    `prob=${numberToken(value.fullProbability)}`,
    `risk=${value.fullRisk}`,
    `marker=${value.marker}`,
    `confidence=${value.confidence}`,
    `source=${value.source}`,
  ].join(";");

// reconcile and encode one named exact-source fixture
const coherenceLine = (
  name,
  driveUpCapacity,
  reservableCapacity,
  fullProbability,
  totalCapacity
) => {
  const reconciled = helpers.reconcileForecastCoherence(
    estimate(name, driveUpCapacity, reservableCapacity, fullProbability),
    totalCapacity
  );
  return `coherence/${name}=${estimateToken(reconciled)}`;
};

// build deterministic fixtures from the transpiled current TypeScript bodies
const buildLines = () => [
  `risk/zero=${helpers.getFullRisk(0)}`,
  `risk/two-tenths=${helpers.getFullRisk(0.2)}`,
  `risk/half=${helpers.getFullRisk(0.5)}`,
  `risk/eight-tenths=${helpers.getFullRisk(0.8)}`,
  `risk/above-eight-tenths=${helpers.getFullRisk(0.8000000000000002)}`,
  `risk/nan=${helpers.getFullRisk(Number.NaN)}`,
  `risk/negative-zero=${helpers.getFullRisk(-0)}`,
  `risk/infinity=${helpers.getFullRisk(Number.POSITIVE_INFINITY)}`,
  coherenceLine("zero", 0, null, undefined, 100),
  coherenceLine("negative-available", -1, null, 0.1, 100),
  coherenceLine("below-tenth", 9.999, 0, 0.9, 100),
  coherenceLine("exact-tenth", 10, 0, 0.9, 100),
  coherenceLine("exact-thirty-five", 35, null, 0.9, 100),
  coherenceLine("above-thirty-five", 35.00000000000001, null, 0.9, 100),
  coherenceLine("missing-probability", 20, null, undefined, 100),
  coherenceLine("round-tie", 5, null, 0.145, 100),
  coherenceLine("nan-probability", 20, null, Number.NaN, 100),
  coherenceLine("nan-capacity", Number.NaN, null, 0.555, 100),
  coherenceLine("nan-total", 20, null, 0.555, Number.NaN),
  coherenceLine(
    "infinite-capacity",
    Number.POSITIVE_INFINITY,
    null,
    0.555,
    Number.POSITIVE_INFINITY
  ),
  coherenceLine("zero-total", 20, null, 0.1, 0),
  coherenceLine("negative-zero-total", 20, null, 0.1, -0),
  coherenceLine("negative-total", 20, null, 0.1, -100),
  coherenceLine("signed-zero", 20, null, -0, 100),
  coherenceLine("positive-infinity", 5, null, Number.POSITIVE_INFINITY, 100),
  coherenceLine("negative-infinity", 5, null, Number.NEGATIVE_INFINITY, 100),
];

const lines = buildLines();

// reject accidental fixture loss before emitting or reporting success
if (lines.length !== 26) {
  throw new Error(`forecast coherence fixture count drifted: ${lines.length}`);
}

// emit only the protocol when the cross-language checker requests it
if (process.argv.includes("--emit")) {
  process.stdout.write(`${lines.join("\n")}\n`);
} else {
  process.stdout.write(
    `forecast coherence oracle: ${lines.length} exact-source cases passed\n`
  );
}
