"use strict";

const fs = require("node:fs");
const process = require("node:process");
const vm = require("node:vm");
const ts = require("typescript");

const forecastSource = fs.readFileSync("server/lib/forecast.ts", "utf8");
const forecastFile = ts.createSourceFile(
  "forecast.ts",
  forecastSource,
  ts.ScriptTarget.Latest,
  true,
  ts.ScriptKind.TS
);

// extract one exact top-level variable declaration by name
const declarationSource = (name) => {
  const matches = forecastFile.statements.filter(
    (statement) =>
      ts.isVariableStatement(statement) &&
      statement.declarationList.declarations.some(
        (declaration) => ts.isIdentifier(declaration.name) && declaration.name.text === name
      )
  );
  // ambiguous or missing declarations invalidate the oracle boundary
  if (matches.length !== 1) {
    throw new Error(`forecast schedule read declaration drifted: ${name}`);
  }
  return matches[0].getText(forecastFile).replace(/^export\s+/u, "");
};

// require every exact orchestration boundary in source order
const requireSnippetsInOrder = (name, source, snippets) => {
  let cursor = -1;
  // stop at the first missing source contract
  for (const snippet of snippets) {
    const index = source.indexOf(snippet, cursor + 1);
    // missing or reordered text means the real TypeScript authority changed
    if (index === -1) {
      throw new Error(`${name} orchestration drifted: ${snippet}`);
    }
    cursor = index;
  }
};

// require one exact number of Promise.all settlement boundaries
const requirePromiseAllCount = (name, source, count) => {
  const observed = source.match(/Promise\.all/gu)?.length ?? 0;
  // added or removed settlement groups change snapshot and failure semantics
  if (observed !== count) {
    throw new Error(`${name} Promise.all count drifted: ${observed}`);
  }
};

const historySource = declarationSource("findHistoricalRecordSummary");
const demandSource = declarationSource("findDemandEvents");
const calibrationSource = declarationSource("findForecastCalibrations");
const updateSource = declarationSource("updateEstimates");

requireSnippetsInOrder("history", historySource, [
  "await Promise.all",
  "Crossing.count({ where })",
  'Crossing.min("departureTime", { where })',
  'Crossing.max("departureTime", { where })',
]);
requireSnippetsInOrder("demand", demandSource, [
  "DemandEvent.findAll",
  "[Op.gte]: startTime",
  "[Op.lte]: endTime",
  "if (isMissingOptionalTableError(error))",
  "return [];",
  "throw error;",
]);
requireSnippetsInOrder("calibration", calibrationSource, [
  "ForecastCalibration.findAll",
  'order: [["year", "DESC"]]',
  "calibrations.forEach",
  "if (!calibrationByDaypart.has(calibration.daypart))",
  "calibrationByDaypart.set(calibration.daypart, calibration)",
  "if (isMissingOptionalTableError(error))",
  "throw error;",
]);
requireSnippetsInOrder("update", updateSource, [
  "if (isEmpty(schedule.slots))",
  "schedule.slots[0]?.time",
  "schedule.slots[schedule.slots.length - 1]?.time ?? firstTime",
  ".minus({ years: ESTIMATE_COMPOSITE_YEARS })",
  "Terminal.getByIndex(schedule.terminalId)",
  "const [crossings, historicalRecordSummary] = await Promise.all",
  "Crossing.findAll",
  "departureTime: { [Op.gte]: startTime }",
  "findHistoricalRecordSummary(crossingWhere)",
  "const demandEvents = await findDemandEvents",
  ".plus({ days: 1 }).toSeconds()",
  "const persistedCalibrations = await findForecastCalibrations",
]);
requirePromiseAllCount("history", historySource, 1);
requirePromiseAllCount("update", updateSource, 1);

const executableSource = [
  declarationSource("HISTORY_YEAR_SECONDS"),
  declarationSource("getHistoricalRecordSummaryFromRange"),
  declarationSource("isMissingOptionalTableError"),
  "module.exports = { getHistoricalRecordSummaryFromRange, isMissingOptionalTableError };",
].join("\n");
const transpiled = ts.transpileModule(executableSource, {
  compilerOptions: {
    module: ts.ModuleKind.CommonJS,
    target: ts.ScriptTarget.ES2022,
  },
  reportDiagnostics: true,
});

// syntax diagnostics mean the extracted source is not a valid executable fixture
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
const helpers = moduleRecord.exports;

// encode exact binary64 results while normalizing NaN payloads
const numberToken = (value) => {
  // JavaScript does not expose one contractual NaN payload
  if (Number.isNaN(value)) {
    return "nan";
  }
  const bytes = new ArrayBuffer(8);
  const view = new DataView(bytes);
  view.setFloat64(0, value, false);
  return `x${view.getBigUint64(0, false).toString(16).padStart(16, "0")}`;
};

const summaryCases = [
  ["empty-zero", 0, 1, 2],
  ["empty-null-min", 2, null, 2],
  ["clamp-zero-range", 2, 10, 10],
  ["ceil-over-year", 2, 0, 31_557_601],
  ["clamp-negative-range", 2, 2, 1],
  ["nan-count", Number.NaN, 0, 1],
  ["nan-range", 2, Number.NaN, 1],
];
const optionalCases = [
  ["exact-parent", { parent: { code: "42P01" } }],
  ["other-parent", { parent: { code: "42P02" } }],
  ["no-parent", { code: "42P01" }],
];
const lines = [];

// preserve exact numeric fixture declaration order
for (const [name, totalSailings, earliestDeparture, latestDeparture] of summaryCases) {
  const summary = helpers.getHistoricalRecordSummaryFromRange({
    earliestDeparture,
    latestDeparture,
    totalSailings,
  });
  lines.push(
    `supported/summary/${name}=history=${numberToken(summary.historyYears)};total=${numberToken(summary.totalSailings)}`
  );
}
// preserve exact parent SQLSTATE fixture declaration order
for (const [name, error] of optionalCases) {
  lines.push(`supported/optional/${name}=${Number(helpers.isMissingOptionalTableError(error))}`);
}

// an unexpected count indicates lost differential or structural coverage
if (lines.length !== 10) {
  throw new Error(`forecast schedule read fixture count drifted: ${lines.length}`);
}

// emit only the protocol when the checker requests it
if (process.argv.includes("--emit")) {
  process.stdout.write(`${lines.join("\n")}\n`);
} else {
  process.stdout.write(
    "forecast schedule read prepare oracle: 10 differential cases and exact AST boundaries passed\n"
  );
}
