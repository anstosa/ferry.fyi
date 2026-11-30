"use strict";

const fs = require("node:fs");
const process = require("node:process");
const vm = require("node:vm");
const ts = require("typescript");
const { DateTime } = require("luxon");

const forecastSource = fs.readFileSync("server/lib/forecast.ts", "utf8");
const sourceFile = ts.createSourceFile(
  "forecast.ts",
  forecastSource,
  ts.ScriptTarget.Latest,
  true,
  ts.ScriptKind.TS
);

// extract one exact top-level variable declaration by name
const declarationSource = (name) => {
  const matches = sourceFile.statements.filter(
    (statement) =>
      ts.isVariableStatement(statement) &&
      statement.declarationList.declarations.some(
        (declaration) => ts.isIdentifier(declaration.name) && declaration.name.text === name
      )
  );
  // ambiguous or missing declarations invalidate the oracle boundary
  if (matches.length !== 1) {
    throw new Error(`forecast helper declaration drifted: ${name}`);
  }
  return matches[0].getText(sourceFile);
};

const names = [
  "HOLIDAY_WINDOW_DAYS",
  "isHolidayDate",
  "isHolidayWindowDate",
  "getHistoricalCrossingCandidates",
  "getComparableCrossingsFromCandidates",
];
const projectionSource = `${names.map(declarationSource).join("\n")}
module.exports = { getHistoricalCrossingCandidates, getComparableCrossingsFromCandidates };`;
const transpiled = ts.transpileModule(projectionSource, {
  compilerOptions: {
    module: ts.ModuleKind.CommonJS,
    target: ts.ScriptTarget.ES2022,
  },
  reportDiagnostics: true,
});

// reject syntax diagnostics rather than testing a partial extraction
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
  module: moduleRecord,
  exports: moduleRecord.exports,
});
const helpers = moduleRecord.exports;

// convert one fixed UTC spelling to exact epoch seconds
const seconds = (iso) => DateTime.fromISO(iso, { zone: "utc" }).toSeconds();

const NOW = seconds("2026-01-05T20:00:00Z");
const rows = [
  ["dup-a", seconds("2025-01-06T18:00:00Z"), false],
  ["dup-b", seconds("2025-01-06T18:00:00Z"), false],
  ["noon", seconds("2025-01-06T20:00:00Z"), false],
  ["plus-two", seconds("2025-01-06T22:00:00Z"), false],
  ["plus-three", seconds("2025-01-06T23:00:00Z"), false],
  ["tuesday", seconds("2025-01-07T20:00:00Z"), false],
  ["christmas", seconds("2025-12-25T19:00:00Z"), false],
  ["new-year", seconds("2025-01-01T19:00:00Z"), false],
  ["christmas-window", seconds("2025-12-23T19:00:00Z"), false],
  ["new-year-window", seconds("2025-12-30T19:00:00Z"), false],
  ["future", seconds("2026-01-06T20:00:00Z"), false],
  ["equal-now", NOW, false],
  ["cancelled", seconds("2025-01-06T20:00:00Z"), true],
  ["nan", Number.NaN, false],
  ["fold-a", seconds("2025-11-02T08:30:00Z"), false],
  ["fold-b", seconds("2025-11-02T09:30:00Z"), false],
  ["late", seconds("2025-01-07T07:00:00Z"), false],
  ["early", seconds("2025-01-06T10:00:00Z"), false],
].map(([occurrence, departureTime, isCancelled]) => ({
  occurrence,
  departureTime,
  isCancelled,
}));
const holidays = {
  2025: new Set(["2025-01-01", "2025-12-25"]),
  2026: new Set(["2026-01-01", "2026-12-25"]),
};
const targets = [
  ["normal-noon", seconds("2026-01-05T20:00:00Z")],
  ["normal-ten", seconds("2026-01-05T18:00:00Z")],
  ["late-no-wrap", seconds("2026-01-06T07:00:00Z")],
  ["early-no-wrap", seconds("2026-01-05T08:00:00Z")],
  ["holiday-cross-name", seconds("2026-12-25T19:00:00Z")],
  ["window-cross-name", seconds("2026-12-24T19:00:00Z")],
  ["ordinary-tuesday", seconds("2026-01-06T20:00:00Z")],
  ["dst-fold", seconds("2026-11-01T09:30:00Z")],
  ["invalid", Number.NaN],
  ["ordinary-thursday-one", seconds("2026-01-08T09:00:00Z")],
  ["normal-fourteen", seconds("2026-01-05T22:00:00Z")],
];

// retain object occurrence order without collapsing duplicate timestamps
const ids = (crossings) => crossings.map(({ occurrence }) => occurrence).join(",");

// execute the exact extracted functions over the closed fixture matrix
const buildLines = () => {
  const candidates = helpers.getHistoricalCrossingCandidates(
    rows,
    DateTime.fromSeconds(NOW),
    holidays
  );
  const lines = [`candidates/valid=${ids(candidates.map(({ crossing }) => crossing))}`];
  // emit every target in declaration order
  for (const [name, target] of targets) {
    lines.push(
      `target/${name}=${ids(
        helpers.getComparableCrossingsFromCandidates(
          DateTime.fromSeconds(target),
          candidates,
          holidays
        )
      )}`
    );
  }
  const invalidNowCandidates = helpers.getHistoricalCrossingCandidates(
    rows,
    DateTime.fromSeconds(Number.NaN),
    holidays
  );
  lines.push(
    `candidates/invalid-now=${ids(
      invalidNowCandidates.map(({ crossing }) => crossing)
    )}`
  );
  lines.push(
    `invalid-now/normal-noon=${ids(
      helpers.getComparableCrossingsFromCandidates(
        DateTime.fromSeconds(NOW),
        invalidNowCandidates,
        holidays
      )
    )}`
  );
  return lines;
};

const lines = buildLines();

const roundedEarlier = 1775000000.000005;
const roundedLater = 1775000000.0000052;
const roundedEarlierTime = DateTime.fromSeconds(roundedEarlier);
const roundedLaterTime = DateTime.fromSeconds(roundedLater);
const roundedCandidates = helpers.getHistoricalCrossingCandidates(
  [{ occurrence: "rounded", departureTime: roundedEarlier, isCancelled: false }],
  roundedLaterTime,
  {}
);

// pin Luxon's rounded-millisecond comparison rather than raw second ordering
if (
  !(roundedEarlier < roundedLater) ||
  roundedEarlierTime.toMillis() !== roundedLaterTime.toMillis() ||
  roundedCandidates.length !== 0
) {
  throw new Error("Luxon rounded-millisecond future guard drifted");
}

const apiaBeforeSkip = DateTime.fromISO("2011-12-29T12:00", {
  zone: "Pacific/Apia",
});
const apiaAfterSkip = DateTime.fromISO("2011-12-31T12:00", {
  zone: "Pacific/Apia",
});

// pin calendar-day shifts that cannot be recreated with Gregorian adjacency
if (
  apiaBeforeSkip.plus({ days: 1 }).toISODate() !== "2011-12-31" ||
  apiaAfterSkip.minus({ days: 1 }).toISODate() !== "2011-12-31"
) {
  throw new Error("Luxon local calendar-day shift drifted");
}

// reject accidental loss of the eighteen-row and eleven-target matrix
if (rows.length !== 18 || targets.length !== 11 || lines.length !== 14) {
  throw new Error(
    `historical candidate fixture drifted: ${rows.length}/${targets.length}/${lines.length}`
  );
}

// emit only the comparison protocol when requested
if (process.argv.includes("--emit")) {
  process.stdout.write(`${lines.join("\n")}\n`);
} else {
  process.stdout.write(
    `forecast historical candidates oracle: ${rows.length} rows, ${targets.length} targets passed\n`
  );
}
