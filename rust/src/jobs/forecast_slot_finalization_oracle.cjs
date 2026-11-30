"use strict";

const fs = require("node:fs");
const process = require("node:process");
const vm = require("node:vm");
const ts = require("typescript");

const forecastSource = fs.readFileSync("server/lib/forecast.ts", "utf8");
const mathSource = fs.readFileSync("shared/lib/math.ts", "utf8");
const riskStart = forecastSource.indexOf("const getFullRisk = (");
const riskEnd = forecastSource.indexOf("// formatted count", riskStart);
const occupiedStart = forecastSource.indexOf("const getForecastedOccupiedCapacity = (");
const occupiedEnd = forecastSource.indexOf("// cancelled demand rollover", occupiedStart);
const finalStart = forecastSource.indexOf(
  "  const preCoherenceProbability = estimate.fullProbability ?? 0;"
);
const finalEnd = forecastSource.indexOf("\n};\n\n// exported functions", finalStart);
const rolloverDeclaration = forecastSource.match(
  /^const CANCELLED_CAPACITY_ROLLOVER_SHARE = .*;$/mu
)?.[0];

// fail closed when any exact helper or contiguous caller boundary drifts
if (
  riskStart < 0 ||
  riskEnd < 0 ||
  occupiedStart < 0 ||
  occupiedEnd < 0 ||
  finalStart < 0 ||
  finalEnd < 0 ||
  !rolloverDeclaration
) {
  throw new Error("forecast slot finalization source boundaries drifted");
}

const riskAndCoherenceSource = forecastSource.slice(riskStart, riskEnd);
const occupiedSource = forecastSource.slice(occupiedStart, occupiedEnd);
const finalBody = forecastSource.slice(finalStart, finalEnd);
const wrapperSource = `
const finalizeForecastSlot = ({ estimate, historical, reconcile, slot, totalCapacity, constrained, nextRolloverDemand }) => {
${finalBody}
};`;
const projectionSource = `${mathSource}\n${rolloverDeclaration}\n${riskAndCoherenceSource}\n${occupiedSource}\n${wrapperSource}\nmodule.exports = { finalizeForecastSlot, getForecastedOccupiedCapacity };`;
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

// construct one complete already-built candidate fixture
const estimate = (
  marker,
  driveUpCapacity,
  reservableCapacity,
  fullProbability,
  fullRisk
) => ({
  confidence: "medium",
  driveUpCapacity,
  fullProbability,
  fullRisk,
  marker,
  reservableCapacity,
  source: "live",
});

// encode the final result and unrelated candidate fields in stable order
const resultToken = (value) =>
  [
    `rewritten=${Number(value.coherenceRewritten)}`,
    `next=${numberToken(value.nextRolloverDemand)}`,
    `pre=${numberToken(value.preCoherenceProbability)}`,
    `drive=${numberToken(value.estimate.driveUpCapacity)}`,
    `reserve=${numberToken(value.estimate.reservableCapacity)}`,
    `prob=${numberToken(value.estimate.fullProbability)}`,
    `risk=${value.estimate.fullRisk ?? "u"}`,
    `marker=${value.estimate.marker}`,
    `confidence=${value.estimate.confidence}`,
    `source=${value.estimate.source}`,
  ].join(";");

// execute the exact extracted finalization body for one named fixture
const finalizationLine = ({
  name,
  driveUpCapacity,
  reservableCapacity,
  fullProbability,
  fullRisk,
  historicalFullRisk,
  reconcile,
  crossing,
  constrained,
  totalCapacity,
  nextRolloverDemand,
}) => {
  const result = helpers.finalizeForecastSlot({
    estimate: estimate(
      name,
      driveUpCapacity,
      reservableCapacity,
      fullProbability,
      fullRisk
    ),
    historical:
      historicalFullRisk === undefined
        ? null
        : { fullRisk: historicalFullRisk },
    reconcile,
    slot: { crossing },
    totalCapacity,
    constrained,
    nextRolloverDemand,
  });
  return `final/${name}=${resultToken(result)}`;
};

const openCrossing = {
  driveUpCapacity: 77,
  isCancelled: false,
  reservableCapacity: 11,
};
const cancelledCrossing = { ...openCrossing, isCancelled: true };
const ordinaryCapacity = { driveUpCapacity: 30, reservableCapacity: 10 };
const zeroCapacity = { driveUpCapacity: 0, reservableCapacity: null };
const excessiveCapacity = { driveUpCapacity: 120, reservableCapacity: 10 };
const nanCapacity = { driveUpCapacity: Number.NaN, reservableCapacity: null };

// build deterministic fixtures from the exact current caller segment
const buildLines = () => [
  `occupied/zero=${numberToken(helpers.getForecastedOccupiedCapacity(zeroCapacity, 100))}`,
  `occupied/ordinary=${numberToken(helpers.getForecastedOccupiedCapacity(ordinaryCapacity, 100))}`,
  `occupied/excessive=${numberToken(helpers.getForecastedOccupiedCapacity(excessiveCapacity, 100))}`,
  `occupied/nan=${numberToken(helpers.getForecastedOccupiedCapacity(nanCapacity, 100))}`,
  `occupied/negative-total=${numberToken(helpers.getForecastedOccupiedCapacity(zeroCapacity, -100))}`,
  `occupied/negative-zero-total=${numberToken(helpers.getForecastedOccupiedCapacity(zeroCapacity, -0))}`,
  finalizationLine({
    name: "disabled",
    driveUpCapacity: 10,
    reservableCapacity: 5,
    fullProbability: 0.9,
    fullRisk: "high",
    historicalFullRisk: "high",
    reconcile: false,
    crossing: openCrossing,
    constrained: ordinaryCapacity,
    totalCapacity: 100,
    nextRolloverDemand: 4,
  }),
  finalizationLine({
    name: "enabled-no-crossing",
    driveUpCapacity: 0,
    reservableCapacity: null,
    fullProbability: 0,
    fullRisk: "low",
    historicalFullRisk: "low",
    reconcile: true,
    crossing: undefined,
    constrained: zeroCapacity,
    totalCapacity: 100,
    nextRolloverDemand: 0,
  }),
  finalizationLine({
    name: "enabled-open-crossing",
    driveUpCapacity: 5,
    reservableCapacity: null,
    fullProbability: 0.145,
    fullRisk: "low",
    historicalFullRisk: "low",
    reconcile: true,
    crossing: openCrossing,
    constrained: ordinaryCapacity,
    totalCapacity: 100,
    nextRolloverDemand: 0,
  }),
  finalizationLine({
    name: "cancelled-skip-and-override",
    driveUpCapacity: 10,
    reservableCapacity: 5,
    fullProbability: 0.9,
    fullRisk: "high",
    historicalFullRisk: "high",
    reconcile: true,
    crossing: cancelledCrossing,
    constrained: ordinaryCapacity,
    totalCapacity: 100,
    nextRolloverDemand: 5,
  }),
  finalizationLine({
    name: "cancelled-full-rollover",
    driveUpCapacity: 10,
    reservableCapacity: 5,
    fullProbability: 0.9,
    fullRisk: "high",
    historicalFullRisk: "high",
    reconcile: false,
    crossing: cancelledCrossing,
    constrained: zeroCapacity,
    totalCapacity: 100,
    nextRolloverDemand: 0,
  }),
  finalizationLine({
    name: "cancelled-no-rollover",
    driveUpCapacity: 10,
    reservableCapacity: 5,
    fullProbability: 0.9,
    fullRisk: "high",
    historicalFullRisk: "high",
    reconcile: false,
    crossing: cancelledCrossing,
    constrained: excessiveCapacity,
    totalCapacity: 100,
    nextRolloverDemand: 2,
  }),
  finalizationLine({
    name: "risk-only-rewrite",
    driveUpCapacity: 10,
    reservableCapacity: null,
    fullProbability: 0.3,
    fullRisk: "unlikely",
    historicalFullRisk: "low",
    reconcile: false,
    crossing: openCrossing,
    constrained: ordinaryCapacity,
    totalCapacity: 100,
    nextRolloverDemand: 0,
  }),
  finalizationLine({
    name: "nan-pre-probability",
    driveUpCapacity: 10,
    reservableCapacity: null,
    fullProbability: Number.NaN,
    fullRisk: "low",
    historicalFullRisk: "low",
    reconcile: false,
    crossing: openCrossing,
    constrained: ordinaryCapacity,
    totalCapacity: 100,
    nextRolloverDemand: 0,
  }),
  finalizationLine({
    name: "signed-zero-probability",
    driveUpCapacity: 10,
    reservableCapacity: null,
    fullProbability: -0,
    fullRisk: "low",
    historicalFullRisk: "low",
    reconcile: false,
    crossing: openCrossing,
    constrained: ordinaryCapacity,
    totalCapacity: 100,
    nextRolloverDemand: 0,
  }),
  finalizationLine({
    name: "missing-risk",
    driveUpCapacity: 10,
    reservableCapacity: null,
    fullProbability: 0.3,
    fullRisk: undefined,
    historicalFullRisk: undefined,
    reconcile: false,
    crossing: openCrossing,
    constrained: ordinaryCapacity,
    totalCapacity: 100,
    nextRolloverDemand: 0,
  }),
  finalizationLine({
    name: "cancelled-nan-rollover",
    driveUpCapacity: 10,
    reservableCapacity: null,
    fullProbability: 0.3,
    fullRisk: "unlikely",
    historicalFullRisk: "unlikely",
    reconcile: false,
    crossing: cancelledCrossing,
    constrained: nanCapacity,
    totalCapacity: Number.NaN,
    nextRolloverDemand: 1,
  }),
];

const lines = buildLines();

// reject accidental fixture loss before emitting or reporting success
if (lines.length !== 17) {
  throw new Error(`forecast slot finalization fixture count drifted: ${lines.length}`);
}

// emit only the protocol when the cross-language checker requests it
if (process.argv.includes("--emit")) {
  process.stdout.write(`${lines.join("\n")}\n`);
} else {
  process.stdout.write(
    `forecast slot finalization oracle: ${lines.length} exact-source cases passed\n`
  );
}
