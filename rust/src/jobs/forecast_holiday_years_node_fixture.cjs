"use strict";

const assert = require("node:assert/strict");
const fs = require("node:fs");
const path = require("node:path");
const { compileFunction } = require("node:vm");
const { DateTime, Settings } = require("luxon");
const ts = require("typescript");

const root = path.resolve(__dirname, "../../..");
const forecastFile = path.join(root, "server/lib/forecast.ts");

// extract the exact source declaration without loading server models or providers
function holidayYearsSource() {
  const tree = ts.createSourceFile(
    forecastFile,
    fs.readFileSync(forecastFile, "utf8"),
    ts.ScriptTarget.ES2022,
    true,
    ts.ScriptKind.TS
  );
  const matches = tree.statements
    .filter(ts.isVariableStatement)
    .filter((statement) =>
      statement.declarationList.declarations.some(
        (candidate) =>
          ts.isIdentifier(candidate.name) &&
          candidate.name.text === "getHolidayYears"
      )
    );
  assert.equal(matches.length, 1);
  return `${matches[0].getText(tree)}\nreturn getHolidayYears;`;
}

const compiled = ts.transpileModule(holidayYearsSource(), {
  compilerOptions: { target: ts.ScriptTarget.ES2022 },
  fileName: forecastFile,
  reportDiagnostics: true,
});
assert.deepEqual(compiled.diagnostics, []);
const getHolidayYears = compileFunction(compiled.outputText, ["DateTime"])(
  DateTime
);

const edge2024 = 1735689599;
const edge2025 = 1735689600;
const edge2026 = 1767225600;
const cases = [
  {
    name: "utc-edge",
    zone: "UTC",
    slots: [edge2024, edge2025, NaN, edge2024],
    crossings: [edge2026, NaN, edge2025],
  },
  {
    name: "pacific-edge",
    zone: "America/Los_Angeles",
    slots: [edge2024, edge2025, NaN, edge2024],
    crossings: [edge2026, NaN, edge2025],
  },
  { name: "empty", zone: "UTC", slots: [], crossings: [] },
];

// encode Set number identity without JSON rewriting NaN to null
function encode(years) {
  if (years.length === 0) {
    return "-";
  }
  return years
    .map((year) => (Number.isNaN(year) ? "invalid" : String(year)))
    .join(",");
}

// run each source case with an explicit server-local zone
for (const testCase of cases) {
  Settings.defaultZone = testCase.zone;
  const schedule = { slots: testCase.slots.map((time) => ({ time })) };
  const crossings = testCase.crossings.map((departureTime) => ({
    departureTime,
  }));
  console.log(
    `${testCase.name};${encode(getHolidayYears(schedule, crossings))}`
  );
}
