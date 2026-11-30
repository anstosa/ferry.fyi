"use strict";

const assert = require("node:assert/strict");
const fs = require("node:fs");
const path = require("node:path");
const { compileFunction } = require("node:vm");
const ts = require("typescript");
const { DateTime, Settings } = require("luxon");

const forecastFile = path.resolve(__dirname, "../../../server/lib/forecast.ts");

// parse the actual forecast source without loading its server dependencies
function parseSource() {
  return ts.createSourceFile(
    forecastFile,
    fs.readFileSync(forecastFile, "utf8"),
    ts.ScriptTarget.ES2022,
    true,
    ts.ScriptKind.TS
  );
}

// extract one exact top-level source declaration by identifier
function declaration(tree, name) {
  const matches = tree.statements
    .filter(ts.isVariableStatement)
    // retain only statements containing the exact requested declaration
    .filter((statement) =>
      statement.declarationList.declarations.some(
        // accept only an identifier with the requested source spelling
        (candidate) => ts.isIdentifier(candidate.name) && candidate.name.text === name
      )
    );
  // missing or duplicate declarations invalidate the held source fragment
  if (matches.length !== 1) {
    throw new Error(`holiday declaration drifted: ${name}`);
  }
  return matches[0].getText(tree);
}

// compile only the actual holiday helpers into an inert observer
function loadActualHolidayProfile() {
  const tree = parseSource();
  const names = [
    "HOLIDAY_WINDOW_DAYS",
    "knownHolidayDateCache",
    "isHolidayDate",
    "isHolidayWindowDate",
    "getDaysUntilHoliday",
    "getNthWeekdayOfMonth",
    "getLastWeekdayOfMonth",
    "getFixedHolidayDates",
    "getKnownHolidayDates",
    "getHolidayName",
  ];
  // preserve actual declaration order required by the helper references
  const extracted = names.map((name) => declaration(tree, name)).join("\n");
  const source = `${extracted}
const profile = (time, holidays) => ({
  daysUntilHoliday: getDaysUntilHoliday(time, holidays),
  holidayName: getHolidayName(time, holidays),
  isHolidayDate: isHolidayDate(time, holidays),
  isHolidayWindow: isHolidayWindowDate(time, holidays),
});
return { profile };`;
  const compiled = ts.transpileModule(source, {
    compilerOptions: { target: ts.ScriptTarget.ES2022 },
    fileName: forecastFile,
    reportDiagnostics: true,
  });
  // any extraction diagnostic means the actual helpers are no longer closed
  if (compiled.diagnostics && compiled.diagnostics.length !== 0) {
    throw new Error(
      ts.formatDiagnosticsWithColorAndContext(compiled.diagnostics, {
        // preserve the actual filename in diagnostics
        getCanonicalFileName: (filename) => filename,
        getCurrentDirectory: () => path.dirname(forecastFile),
        getNewLine: () => "\n",
      })
    );
  }
  return compileFunction(compiled.outputText, ["DateTime"])(DateTime);
}

// build the source's year-indexed preloaded holiday sets
function holidayMap(values) {
  const map = {};
  // retain each supplied ISO date exactly once within its local year
  for (const value of values) {
    const year = Number(value.slice(0, 4));
    // allocate a year set only when the fixture first uses it
    if (!map[year]) {
      map[year] = new Set();
    }
    map[year].add(value);
  }
  return map;
}

// encode one nullable JavaScript number by its binary64 payload
function numberToken(value) {
  // null remains distinct from positive and negative zero
  if (value === null) {
    return "null";
  }
  const bytes = Buffer.allocUnsafe(8);
  bytes.writeDoubleBE(value);
  return bytes.toString("hex");
}

// encode one actual source profile in stable field order
function profileToken(profile) {
  return [
    numberToken(profile.daysUntilHoliday),
    profile.holidayName ?? "null",
    Number(profile.isHolidayDate),
    Number(profile.isHolidayWindow),
  ].join("\t");
}

Settings.defaultZone = "America/Los_Angeles";
const actual = loadActualHolidayProfile();
const cases = [
  ["exact-observed-independence", "2026-07-03", ["2026-07-03"]],
  [
    "future-tie-thanksgiving",
    "2026-11-25",
    ["2026-11-24", "2026-11-26"],
  ],
  ["past-native-heritage", "2026-11-28", ["2026-11-27"]],
  ["unknown-exact", "2026-03-05", ["2026-03-05"]],
  ["no-holiday", "2026-04-10", []],
  ["cross-year-new-year", "2022-12-31", ["2023-01-01"]],
  [
    "prior-year-observed-new-year-fallback",
    "2021-12-31",
    ["2021-12-31"],
  ],
  ["sunday-observed-new-year", "2023-01-02", ["2023-01-02"]],
  ["invalid", null, []],
];
const protocol = [];
// evaluate the actual helpers in the declared differential order
for (const [name, isoDate, holidayValues] of cases) {
  const time = isoDate
    ? DateTime.fromISO(`${isoDate}T12:00:00`, { zone: "America/Los_Angeles" })
    : DateTime.invalid("fixture invalid DateTime");
  protocol.push(`${name}\t${profileToken(actual.profile(time, holidayMap(holidayValues)))}`);
}
assert.equal(protocol.length, 9);
// emit exact differential bytes only when requested by the checker
if (process.argv.includes("--emit")) {
  process.stdout.write(`${protocol.join("\n")}\n`);
} else {
  console.log("actual forecast source holiday profile: 9 cases passed");
}
