"use strict";

const assert = require("node:assert/strict");
const fs = require("node:fs");
const path = require("node:path");
const { compileFunction } = require("node:vm");
const { DateTime } = require("luxon");
const ts = require("typescript");

const root = path.resolve(__dirname, "../../..");
const sourceFile = path.join(root, "server/lib/holidays.ts");

// extract exact source declarations without loading provider effects
function declarations(names) {
  const tree = ts.createSourceFile(
    sourceFile,
    fs.readFileSync(sourceFile, "utf8"),
    ts.ScriptTarget.ES2022,
    true
  );
  const variables = tree.statements
    .filter(ts.isVariableStatement)
    .flatMap((statement) => [...statement.declarationList.declarations]);
  return names.map((name) => {
    const matches = variables.filter(
      (node) => node.name.getText(tree) === name
    );
    assert.equal(matches.length, 1, name);
    return `const ${matches[0].getText(tree)};`;
  });
}

const source = [
  ...declarations([
    "WASHINGTON_SUBDIVISION",
    "FIXED_HOLIDAY_DATES",
    "isPublicHoliday",
    "isWashingtonHoliday",
    "getFixedHolidayDate",
    "getHolidayDates",
  ]),
  "return { isWashingtonHoliday, getHolidayDates };",
].join("\n");
const compiled = ts.transpileModule(source, {
  compilerOptions: { target: ts.ScriptTarget.ES2022 },
  reportDiagnostics: true,
});
assert.deepEqual(compiled.diagnostics, []);
const actual = compileFunction(compiled.outputText, ["DateTime"])(DateTime);

// project only values reachable through the source's indexed year lookup
function normalize(year, payload) {
  try {
    // preserve the explicit source response guard
    if (!Array.isArray(payload)) {
      throw new Error("Holiday API returned invalid holiday list");
    }
    const dates = new Set(
      payload.filter(actual.isWashingtonHoliday).flatMap((holiday) => {
        return actual.getHolidayDates(holiday, year);
      })
    );
    const reachable = [...dates]
      .filter((value) => typeof value === "string")
      .filter((value) => {
        const parsed = DateTime.fromISO(value, { setZone: true });
        return (
          parsed.isValid && parsed.toISODate() === value && parsed.year === year
        );
      })
      .sort();
    return `ok;${reachable.join(",")}`;
  } catch (error) {
    return `error;${error.message}`;
  }
}

// build the original provider record fields
function holiday(types, global, counties, date, name) {
  return { types, global, counties, date, name };
}

const publicType = () => ["Public"];
const cases = [
  [
    "federal-alias",
    2022,
    [
      holiday(
        publicType(),
        true,
        null,
        "2021-12-31",
        "New Year's Day (observed)"
      ),
      holiday(
        publicType(),
        true,
        null,
        "2022-07-04",
        "Christmas and Independence Day"
      ),
    ],
  ],
  [
    "washington-string-includes",
    2026,
    [
      holiday(
        "NonPublicSuffix",
        false,
        "prefix US-WA suffix",
        "2026-02-03",
        false
      ),
    ],
  ],
  [
    "excluded-short-circuit",
    2026,
    [
      holiday(["Bank"], false, {}, "2026-01-02", {}),
      holiday(publicType(), false, ["US-OR"], "2026-01-03", ""),
    ],
  ],
  ["truthy-global", 2026, [holiday(publicType(), [], 4, "2026-03-04", [])]],
  [
    "unreachable-dates",
    2026,
    [
      holiday(publicType(), true, null, "2025-12-31", ""),
      holiday(publicType(), true, null, "2026-2-03", ""),
      holiday(publicType(), true, null, 3, ""),
      holiday(publicType(), true, null, "2026-02-30", ""),
      holiday(publicType(), true, null, "2026-02-03T00:00:00", ""),
    ],
  ],
  [
    "name-array",
    2026,
    [holiday(publicType(), true, null, "2025-11-10", ["Veterans Day"])],
  ],
  ["empty", 2026, []],
  [
    "invalid-year-no-alias",
    Number.NaN,
    [holiday(publicType(), true, null, "2026-01-01", "")],
  ],
  [
    "invalid-year-alias",
    Number.NaN,
    [holiday(publicType(), true, null, "2026-12-25", "Christmas")],
  ],
  ["invalid-list", 2026, {}],
  ["null-entry", 2026, [null]],
  ["missing-types", 2026, [{}]],
  ["null-types", 2026, [{ types: null }]],
  ["numeric-types", 2026, [{ types: 4 }]],
  ["bad-counties", 2026, [holiday(publicType(), false, 4, "2026-01-01", "")]],
  ["bad-name", 2026, [holiday(publicType(), true, null, "2026-01-01", {})]],
  [
    "filter-precedence",
    2026,
    [holiday(publicType(), true, null, "2026-01-01", {}), { types: 4 }],
  ],
];

// retain exact source case order for the Rust differential
for (const [name, year, payload] of cases) {
  console.log(`${name};${normalize(year, payload)}`);
}
