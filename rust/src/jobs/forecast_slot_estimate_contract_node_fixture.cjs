"use strict";

const fs = require("node:fs");
const process = require("node:process");
const vm = require("node:vm");
const ts = require("typescript");

const parse = (path) =>
  ts.createSourceFile(
    path,
    fs.readFileSync(path, "utf8"),
    ts.ScriptTarget.Latest,
    true,
    ts.ScriptKind.TS
  );
const forecastFile = parse("server/lib/forecast.ts");
const mathFile = parse("shared/lib/math.ts");
const forecastSource = forecastFile.getFullText();

// extract one exact top-level variable declaration
const declarationSource = (sourceFile, name) => {
  const matches = sourceFile.statements.filter(
    (statement) =>
      ts.isVariableStatement(statement) &&
      statement.declarationList.declarations.some(
        (declaration) =>
          ts.isIdentifier(declaration.name) && declaration.name.text === name
      )
  );
  if (matches.length !== 1) {
    throw new Error(`estimate contract declaration drifted: ${name}`);
  }
  return matches[0].getText(sourceFile).replace(/^export\s+/u, "");
};

const assemblyStart = forecastSource.indexOf(
  "  let estimate: CrossingEstimate = {"
);
const assemblyEnd = forecastSource.indexOf(
  "\n};\n\n// exported functions",
  assemblyStart
);
if (assemblyStart < 0 || assemblyEnd < 0) {
  throw new Error("estimate contract assembly boundary drifted");
}
const assemblyBody = forecastSource.slice(assemblyStart, assemblyEnd);
const rolloverDeclaration = forecastSource.match(
  /^const CANCELLED_CAPACITY_ROLLOVER_SHARE = .*;$/mu
)?.[0];
if (!rolloverDeclaration) {
  throw new Error("estimate contract rollover declaration drifted");
}

const source = [
  declarationSource(mathFile, "round"),
  declarationSource(mathFile, "constrain"),
  declarationSource(forecastFile, "DELAY_DISRUPTION_SECONDS"),
  declarationSource(forecastFile, "getFullRisk"),
  declarationSource(forecastFile, "reconcileForecastCoherence"),
  declarationSource(forecastFile, "getForecastedOccupiedCapacity"),
  declarationSource(forecastFile, "isDisrupted"),
  declarationSource(forecastFile, "getConfidence"),
  declarationSource(forecastFile, "getSource"),
  rolloverDeclaration,
  `const build = ({ rolloverAdjusted, constrained, next, historical, forecastCrossing,
    originalCrossing, reconcile, totalCapacity, factors }) => {
    const adjusted = rolloverAdjusted;
    const blended = rolloverAdjusted;
    const cancelledRunLabels = [];
    const departureTerminalId = "5";
    const disrupted = isDisrupted(originalCrossing);
    const getOperationalForecastFactors = () => factors;
    const liveIsUninformative = forecastCrossing === undefined && originalCrossing !== undefined;
    const rolloverDemand = next;
    const slot = { crossing: originalCrossing };
    let nextRolloverDemand = next;
${assemblyBody}
  };`,
  "module.exports = { build };",
].join("\n");
const transpiled = ts.transpileModule(source, {
  compilerOptions: {
    module: ts.ModuleKind.CommonJS,
    target: ts.ScriptTarget.ES2022,
  },
  reportDiagnostics: true,
});
if (transpiled.diagnostics?.length) {
  throw new Error(
    ts.formatDiagnosticsWithColorAndContext(transpiled.diagnostics, {
      getCanonicalFileName: (fileName) => fileName,
      getCurrentDirectory: () => process.cwd(),
      getNewLine: () => "\n",
    })
  );
}
const moduleRecord = { exports: {} };
vm.runInNewContext(transpiled.outputText, {
  module: moduleRecord,
  exports: moduleRecord.exports,
});
const { build } = moduleRecord.exports;

// encode optional binary64 fields while preserving signed zero
const numberToken = (value) => {
  if (value === null || value === undefined) return "n";
  if (Number.isNaN(value)) return "nan";
  const buffer = new ArrayBuffer(8);
  const view = new DataView(buffer);
  view.setFloat64(0, value, false);
  return `x${view.getBigUint64(0, false).toString(16).padStart(16, "0")}`;
};
const factorToken = (factors) =>
  factors === undefined
    ? "u"
    : factors
        .map((factor) => `${factor.label}|${factor.impact}|${factor.detail}`)
        .join(";;");
const resultToken = (value) => {
  const estimate = value.estimate;
  return [
    `rewritten=${Number(value.coherenceRewritten)}`,
    `next=${numberToken(value.nextRolloverDemand)}`,
    `pre=${numberToken(value.preCoherenceProbability)}`,
    `confidence=${estimate.confidence ?? "u"}`,
    `drive=${numberToken(estimate.driveUpCapacity)}`,
    `factors=${factorToken(estimate.factors)}`,
    `prob=${numberToken(estimate.fullProbability)}`,
    `risk=${estimate.fullRisk ?? "u"}`,
    `reserve=${numberToken(estimate.reservableCapacity)}`,
    `route=${estimate.routeClass ?? "u"}`,
    `sample=${numberToken(estimate.sampleSize)}`,
    `source=${estimate.source ?? "u"}`,
  ].join(";");
};
const factor = (label) => [
  { detail: "held detail", impact: "neutral", label },
];
const historical = (fullProbability, fullRisk, routeClass, sampleSize) => ({
  fullProbability,
  fullRisk,
  routeClass,
  sampleSize,
});
const ordinaryHistory = historical(0.3, "unlikely", "high-variance", 5);
const candidateHistory = historical(0.9, "high", "standard", 8);
const open = {
  departureDelta: null,
  driveUpCapacity: 60,
  isCancelled: false,
  reservableCapacity: 20,
};
const cancelled = {
  departureDelta: null,
  driveUpCapacity: 77,
  isCancelled: true,
  reservableCapacity: 11,
};
const delayed = { ...open, departureDelta: 900 };
const cases = [
  [
    "live-history",
    {
      rolloverAdjusted: { driveUpCapacity: 30, reservableCapacity: 10 },
      constrained: { driveUpCapacity: 30, reservableCapacity: 10 },
      next: 2,
      historical: ordinaryHistory,
      forecastCrossing: open,
      originalCrossing: open,
      reconcile: false,
      totalCapacity: 100,
      factors: factor("operational"),
    },
  ],
  [
    "live-only",
    {
      rolloverAdjusted: { driveUpCapacity: 40, reservableCapacity: null },
      constrained: { driveUpCapacity: 40, reservableCapacity: null },
      next: 0,
      historical: null,
      forecastCrossing: open,
      originalCrossing: open,
      reconcile: false,
      totalCapacity: 100,
      factors: [],
    },
  ],
  [
    "candidate",
    {
      rolloverAdjusted: { driveUpCapacity: 50, reservableCapacity: 0 },
      constrained: { driveUpCapacity: 50, reservableCapacity: 0 },
      next: 0,
      historical: candidateHistory,
      forecastCrossing: open,
      originalCrossing: open,
      reconcile: true,
      totalCapacity: 100,
      factors: factor("candidate"),
    },
  ],
  [
    "cancelled",
    {
      rolloverAdjusted: { driveUpCapacity: 30, reservableCapacity: 10 },
      constrained: { driveUpCapacity: 20, reservableCapacity: 10 },
      next: 5,
      historical: candidateHistory,
      forecastCrossing: cancelled,
      originalCrossing: cancelled,
      reconcile: true,
      totalCapacity: 100,
      factors: factor("cancelled"),
    },
  ],
  [
    "suppressed",
    {
      rolloverAdjusted: { driveUpCapacity: 30, reservableCapacity: 10 },
      constrained: { driveUpCapacity: 30, reservableCapacity: 10 },
      next: 0,
      historical: ordinaryHistory,
      forecastCrossing: undefined,
      originalCrossing: delayed,
      reconcile: false,
      totalCapacity: 100,
      factors: factor("suppressed"),
    },
  ],
];
if (cases.length !== 5) {
  throw new Error("estimate contract fixture count drifted");
}
process.stdout.write(
  `${cases.map(([name, input]) => `${name}=${resultToken(build(input))}`).join("\n")}\n`
);
