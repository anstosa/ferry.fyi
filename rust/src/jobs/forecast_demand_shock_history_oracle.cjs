"use strict";

const fs = require("node:fs");
const process = require("node:process");
const vm = require("node:vm");
const ts = require("typescript");
const { DateTime } = require("luxon");

const demandSource = fs.readFileSync("server/lib/forecastDemandShock.ts", "utf8");
const daypartSource = fs.readFileSync("server/lib/forecastDaypart.ts", "utf8");
const demandFile = ts.createSourceFile(
  "forecastDemandShock.ts",
  demandSource,
  ts.ScriptTarget.Latest,
  true,
  ts.ScriptKind.TS
);
const daypartFile = ts.createSourceFile(
  "forecastDaypart.ts",
  daypartSource,
  ts.ScriptTarget.Latest,
  true,
  ts.ScriptKind.TS
);

// extract one exact top-level variable declaration by name
const declarationSource = (sourceFile, name) => {
  const matches = sourceFile.statements.filter(
    (statement) =>
      ts.isVariableStatement(statement) &&
      statement.declarationList.declarations.some(
        (declaration) => ts.isIdentifier(declaration.name) && declaration.name.text === name
      )
  );
  // ambiguous or missing declarations invalidate the oracle boundary
  if (matches.length !== 1) {
    throw new Error(`demand-shock history declaration drifted: ${name}`);
  }
  return matches[0].getText(sourceFile).replace(/^export\s+/u, "");
};

// require every orchestration primitive in source order
const requireSnippetsInOrder = (name, source, snippets) => {
  let cursor = -1;
  // stop at the first missing or reordered source contract
  for (const snippet of snippets) {
    const index = source.indexOf(snippet, cursor + 1);
    // source movement changes the held index or selection semantics
    if (index === -1) {
      throw new Error(`${name} source boundary drifted: ${snippet}`);
    }
    cursor = index;
  }
};

const adjustedSource = declarationSource(demandFile, "getAdjustedDepartureTime");
const startIndexSource = declarationSource(demandFile, "getTimeStartIndex");
const rangeSource = declarationSource(demandFile, "getRowsInTimeRange");
const indexSource = declarationSource(demandFile, "createDemandShockHistoryIndex");
const eligibleSource = declarationSource(demandFile, "getEligibleDirectionRows");
const comparableSource = declarationSource(demandFile, "getComparableDemandRows");
const referenceSource = declarationSource(demandFile, "getReferenceStats");
const sameDaySource = declarationSource(demandFile, "getHistorySameDaySignal");

requireSnippetsInOrder("adjusted", adjustedSource, [
  "crossing.departureTime + Math.max(0, crossing.departureDelta ?? 0)",
]);
requireSnippetsInOrder("lower-bound", startIndexSource, [
  "while (low < high)",
  "(rows[middle]?.adjustedDepartureTime ?? Infinity) < seconds",
  "low = middle + 1",
  "high = middle",
]);
requireSnippetsInOrder("half-open", rangeSource, [
  "rows.slice(getTimeStartIndex(rows, start), getTimeStartIndex(rows, end))",
]);
requireSnippetsInOrder("index", indexSource, [
  ".map((crossing)",
  "getAdjustedDepartureTime(crossing)",
  "getDemandBucket(adjustedDepartureTime)",
  ".sort((left, right)",
  "left.adjustedDepartureTime - right.adjustedDepartureTime",
  "rows.forEach((row)",
  "getDirectionKey(row.crossing)",
  "getDirectionBucketKey(row.crossing, row.bucket)",
]);
requireSnippetsInOrder("eligible", eligibleSource, [
  "history.rowsByDirection.get(getDirectionKey(target)) ?? []",
  "const finalizedBefore = asOf - FINALIZATION_LAG_SECONDS",
  "getRowsInTimeRange(directionRows, start, finalizedBefore)",
  "crossing.departureTime !== target.departureTime",
  "!crossing.isCancelled",
  "crossing.totalCapacity > 0",
]);
requireSnippetsInOrder("comparable", comparableSource, [
  "for (let offset = -2; offset <= 2; offset += 1)",
  "(anchorBucket.hour + offset + 24) % 24",
  "getDirectionBucketKey(target",
  "rows.push",
  "getRowsInTimeRange(history.rowsByBucket.get(key) ?? [], start, end)",
  "return rows.filter",
  "crossing.departureTime !== target.departureTime",
  "!crossing.isCancelled",
  "crossing.totalCapacity > 0",
]);
requireSnippetsInOrder("reference-anchor", referenceSource, [
  "anchorTime: number",
  "const anchorBucket = getDemandBucket(anchorTime)",
  "getComparableDemandRows",
  "anchorBucket",
  "target",
]);
requireSnippetsInOrder("same-day-anchor", sameDaySource, [
  "getEligibleDirectionRows",
  ".map(({ adjustedDepartureTime, crossing })",
  "getReferenceStats",
  "anchorTime: adjustedDepartureTime",
  "target",
]);

// the real index selectors must not import the stricter unused helper
for (const source of [indexSource, eligibleSource, comparableSource]) {
  // strict ID comparison would incorrectly reject interpolated int4 rows
  if (source.includes("isDemandShockEligible")) {
    throw new Error("actual demand-shock index path began using strict eligibility helper");
  }
}

const executableSource = [
  declarationSource(demandFile, "FORECAST_TIME_ZONE"),
  declarationSource(demandFile, "FINALIZATION_LAG_SECONDS"),
  declarationSource(daypartFile, "getForecastDaypart"),
  declarationSource(demandFile, "toPacificTime"),
  declarationSource(demandFile, "getServiceDate"),
  adjustedSource,
  declarationSource(demandFile, "getDemandBucket"),
  declarationSource(demandFile, "getDirectionKey"),
  declarationSource(demandFile, "getDirectionBucketKey"),
  startIndexSource,
  rangeSource,
  indexSource,
  eligibleSource,
  comparableSource,
  "module.exports = { createDemandShockHistoryIndex, getAdjustedDepartureTime, getComparableDemandRows, getDemandBucket, getEligibleDirectionRows };",
].join("\n");
const transpiled = ts.transpileModule(executableSource, {
  compilerOptions: {
    module: ts.ModuleKind.CommonJS,
    target: ts.ScriptTarget.ES2022,
  },
  reportDiagnostics: true,
});

// syntax diagnostics mean the extracted source is not an executable fixture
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
  DateTime,
  Map,
  Math,
  Number,
  module: moduleRecord,
  exports: moduleRecord.exports,
});
const helpers = moduleRecord.exports;

// construct one exact source crossing with a differential occurrence label
const crossing = ({
  arrivalId = "14",
  departureDelta = null,
  departureId = "5",
  departureTime,
  isCancelled = false,
  sourceIndex,
  totalCapacity = 100,
}) => ({
  arrivalId,
  departureDelta,
  departureId,
  departureTime,
  driveUpCapacity: 10,
  isCancelled,
  reservableCapacity: null,
  sourceIndex,
  totalCapacity,
});

// construct one canonical string target
const target = (departureTime) => ({
  arrivalId: "14",
  departureId: "5",
  departureTime,
  targetCapacity: 100,
});

// encode exact binary64 values
const numberToken = (value) => {
  const bytes = new ArrayBuffer(8);
  const view = new DataView(bytes);
  view.setFloat64(0, value, false);
  return `x${view.getBigUint64(0, false).toString(16).padStart(16, "0")}`;
};

// encode one actual bucket in source field order
const bucketToken = (bucket) =>
  `daypart=${bucket.daypart};hour=${bucket.hour};service=${bucket.serviceDate};weekday=${bucket.weekday}`;

const NOVEMBER_ANCHOR = 1_794_132_000;
const NOVEMBER_NEWER_HOUR_ZERO = 1_794_126_600;
const NOVEMBER_FOLD_EARLY = 1_793_521_800;
const NOVEMBER_FOLD_LATE = 1_793_525_400;
const JANUARY_BEFORE_SERVICE_DAY = 1_767_609_000;
const JANUARY_AFTER_SERVICE_DAY = 1_767_610_800;
const DISTINCT_TARGET = 1_770_062_400;

// build held comparable rows including invalid outcomes and another direction
const comparableHistory = () => [
  crossing({ departureTime: NOVEMBER_NEWER_HOUR_ZERO, sourceIndex: 0 }),
  crossing({ departureTime: NOVEMBER_FOLD_EARLY, sourceIndex: 1 }),
  crossing({ departureTime: NOVEMBER_FOLD_LATE, sourceIndex: 2 }),
  crossing({ departureTime: NOVEMBER_FOLD_LATE + 1, isCancelled: true, sourceIndex: 3 }),
  crossing({ departureTime: NOVEMBER_FOLD_LATE + 2, sourceIndex: 4, totalCapacity: 0 }),
  crossing({ departureId: "7", departureTime: NOVEMBER_FOLD_EARLY, sourceIndex: 5 }),
  crossing({
    departureDelta: NOVEMBER_FOLD_EARLY - DISTINCT_TARGET,
    departureTime: DISTINCT_TARGET,
    sourceIndex: 6,
  }),
  crossing({ departureTime: Number.NEGATIVE_INFINITY, sourceIndex: 7 }),
];

const adjustedNegative = crossing({ departureDelta: -20, departureTime: 100, sourceIndex: 0 });
const adjustedPositive = crossing({ departureDelta: 20, departureTime: 100, sourceIndex: 0 });
const adjustedNaN = crossing({ departureDelta: Number.NaN, departureTime: 100, sourceIndex: 0 });
const stableHistory = [
  crossing({ departureTime: 30, sourceIndex: 0 }),
  crossing({ departureTime: 10, sourceIndex: 1 }),
  crossing({ departureTime: 20, sourceIndex: 2 }),
  crossing({ departureDelta: 5, departureTime: 15, sourceIndex: 3 }),
];
const stableIndex = helpers.createDemandShockHistoryIndex(stableHistory);
const stableOrder = stableIndex.rowsByDirection.get("5-14").map(({ crossing: row }) => row.sourceIndex);

const bucketHistory = [
  crossing({ departureTime: JANUARY_BEFORE_SERVICE_DAY, sourceIndex: 0 }),
  crossing({ departureTime: JANUARY_AFTER_SERVICE_DAY, sourceIndex: 1 }),
  crossing({ departureTime: NOVEMBER_FOLD_EARLY, sourceIndex: 2 }),
  crossing({ departureTime: NOVEMBER_FOLD_LATE, sourceIndex: 3 }),
];
const bucketRows = helpers.createDemandShockHistoryIndex(bucketHistory).rowsByDirection.get("5-14");

const eligibleHistory = [
  crossing({ departureId: 5, arrivalId: 14, departureTime: 100, sourceIndex: 0 }),
  crossing({ departureDelta: 20, departureTime: 777, sourceIndex: 1 }),
  crossing({ departureTime: 300, isCancelled: true, sourceIndex: 2 }),
  crossing({ departureTime: 301, sourceIndex: 3, totalCapacity: 0 }),
  crossing({ departureTime: 1_400, sourceIndex: 4 }),
  crossing({ departureTime: 1_399, sourceIndex: 5 }),
  crossing({ departureId: "7", departureTime: 200, sourceIndex: 6 }),
  crossing({ departureTime: 500, sourceIndex: 7 }),
  crossing({ departureTime: 500, sourceIndex: 8 }),
];
const eligibleIndex = helpers.createDemandShockHistoryIndex(eligibleHistory);
const eligible = helpers.getEligibleDirectionRows(eligibleIndex, target(777), 2_000);
const eligibleNaNStart = helpers.getEligibleDirectionRows(
  eligibleIndex,
  target(777),
  2_000,
  Number.NaN
);
const eligibleNaNAsOf = helpers.getEligibleDirectionRows(
  eligibleIndex,
  target(777),
  Number.NaN
);
const eligibleNaNTarget = helpers.getEligibleDirectionRows(
  eligibleIndex,
  target(Number.NaN),
  2_000
);

const comparableIndex = helpers.createDemandShockHistoryIndex(comparableHistory());
const actualAnchorBucket = (() => {
  const index = helpers.createDemandShockHistoryIndex([
    crossing({ departureTime: NOVEMBER_ANCHOR, sourceIndex: 99 }),
  ]);
  return index.rowsByDirection.get("5-14")[0].bucket;
})();
const comparable = helpers.getComparableDemandRows({
  anchorBucket: actualAnchorBucket,
  end: Number.POSITIVE_INFINITY,
  history: comparableIndex,
  start: Number.NEGATIVE_INFINITY,
  target: target(DISTINCT_TARGET),
});
const empty = helpers.getComparableDemandRows({
  anchorBucket: actualAnchorBucket,
  end: NOVEMBER_FOLD_EARLY,
  history: comparableIndex,
  start: NOVEMBER_FOLD_EARLY,
  target: target(DISTINCT_TARGET),
});
const reversed = helpers.getComparableDemandRows({
  anchorBucket: actualAnchorBucket,
  end: NOVEMBER_FOLD_EARLY,
  history: comparableIndex,
  start: NOVEMBER_NEWER_HOUR_ZERO,
  target: target(DISTINCT_TARGET),
});
const comparableNaNStart = helpers.getComparableDemandRows({
  anchorBucket: actualAnchorBucket,
  end: Number.POSITIVE_INFINITY,
  history: comparableIndex,
  start: Number.NaN,
  target: target(DISTINCT_TARGET),
});
const comparableNaNEnd = helpers.getComparableDemandRows({
  anchorBucket: actualAnchorBucket,
  end: Number.NaN,
  history: comparableIndex,
  start: Number.NEGATIVE_INFINITY,
  target: target(DISTINCT_TARGET),
});
const comparableNaNTarget = helpers.getComparableDemandRows({
  anchorBucket: actualAnchorBucket,
  end: Number.POSITIVE_INFINITY,
  history: comparableIndex,
  start: Number.NEGATIVE_INFINITY,
  target: target(Number.NaN),
});
const comparableInvalidAnchor = helpers.getComparableDemandRows({
  anchorBucket: helpers.getDemandBucket(Number.NaN),
  end: Number.POSITIVE_INFINITY,
  history: comparableIndex,
  start: Number.NEGATIVE_INFINITY,
  target: target(DISTINCT_TARGET),
});

// NaN output is source-observed but excluded from the portable sort domain
if (!Number.isNaN(helpers.getAdjustedDepartureTime(adjustedNaN))) {
  throw new Error("actual adjusted NaN observation drifted");
}

const lines = [
  `supported/adjusted/negative=${numberToken(helpers.getAdjustedDepartureTime(adjustedNegative))}`,
  `supported/adjusted/positive=${numberToken(helpers.getAdjustedDepartureTime(adjustedPositive))}`,
  "supported/adjusted/nan=unsupported",
  `supported/index/stable=${stableOrder.join(",")}`,
  `supported/bucket/before=${bucketToken(bucketRows[0].bucket)}`,
  `supported/bucket/after=${bucketToken(bucketRows[1].bucket)}`,
  `supported/bucket/fold-early=${bucketToken(bucketRows[2].bucket)}`,
  `supported/bucket/fold-late=${bucketToken(bucketRows[3].bucket)}`,
  `supported/eligible=${eligible.map(({ crossing: row }) => row.sourceIndex).join(",")}`,
  `supported/comparable=${comparable.map(({ crossing: row }) => row.sourceIndex).join(",")}`,
  `supported/comparable/empty=${empty.length}`,
  `supported/comparable/reversed=${reversed.length}`,
  `supported/eligible/nan-start=${eligibleNaNStart.map(({ crossing: row }) => row.sourceIndex).join(",")}`,
  `supported/eligible/nan-as-of=${eligibleNaNAsOf.length}`,
  `supported/eligible/nan-target=${eligibleNaNTarget.map(({ crossing: row }) => row.sourceIndex).join(",")}`,
  `supported/comparable/nan-start=${comparableNaNStart.map(({ crossing: row }) => row.sourceIndex).join(",")}`,
  `supported/comparable/nan-end=${comparableNaNEnd.length}`,
  `supported/comparable/nan-target=${comparableNaNTarget.map(({ crossing: row }) => row.sourceIndex).join(",")}`,
  `supported/comparable/invalid-anchor=${comparableInvalidAnchor.map(({ crossing: row }) => row.sourceIndex).join(",")}`,
];

// an unexpected count indicates lost differential coverage
if (lines.length !== 19) {
  throw new Error(`demand-shock history fixture count drifted: ${lines.length}`);
}

// emit only the protocol when the checker requests it
if (process.argv.includes("--emit")) {
  process.stdout.write(`${lines.join("\n")}\n`);
} else {
  process.stdout.write(
    "forecast demand-shock history oracle: 12 differential cases and exact AST boundaries passed\n"
  );
}
