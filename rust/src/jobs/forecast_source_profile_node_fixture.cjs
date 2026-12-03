// execute the actual TypeScript forecast profile without importing any model
const assert = require("node:assert/strict");
const fs = require("node:fs");
const path = require("node:path");
const { compileFunction } = require("node:vm");
const { DateTime, Interval } = require("luxon");
const ts = require("typescript");

const root = path.resolve(__dirname, "../../..");

// copy exact declarations and leave all external effects behind
function variables(relative, names) {
  const file = path.join(root, relative);
  const tree = ts.createSourceFile(
    file,
    fs.readFileSync(file, "utf8"),
    ts.ScriptTarget.ES2022,
    true
  );
  const declarations = tree.statements
    .filter(ts.isVariableStatement)
    .flatMap((statement) => [...statement.declarationList.declarations]);
  const selected = names
    ? names.map((name) => {
        const matches = declarations.filter(
          (node) => node.name.getText(tree) === name
        );
        assert.equal(matches.length, 1, name);
        return matches[0];
      })
    : declarations;
  return selected.map((node) => `const ${node.getText(tree)};`);
}

const source = [
  ...variables("shared/lib/math.ts", ["constrain", "round"]),
  ...variables("server/lib/demandCalendar.ts"),
  ...variables("server/lib/forecast.ts", [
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
    "getActiveEventTitle",
    "getSchoolBreakName",
    "isSportsTravelWindow",
    "getSeattleTeamName",
    "getSportsTeamName",
    "getDemandProfile",
  ]),
  "return getDemandProfile;",
].join("\n");
const compiled = ts.transpileModule(source, {
  compilerOptions: { target: ts.ScriptTarget.ES2022 },
  reportDiagnostics: true,
});
assert.deepEqual(compiled.diagnostics, []);
const profile = compileFunction(compiled.outputText, ["DateTime", "Interval"])(
  DateTime,
  Interval
);

// hold original event fields without starting a lookup
function event(eventType, startsAt, endsAt, pressure, title) {
  return { eventType, startsAt, endsAt, pressure, title };
}

// compare bits without collapsing negative zero or silently rounding fractions
function bits(value) {
  // invalid local fields have no ordinary number value
  if (Number.isNaN(value)) {
    return "nan";
  }
  const bytes = Buffer.alloc(8);
  bytes.writeDoubleBE(value);
  return bytes.toString("hex");
}

const monday = 1783364400.125;
const friday = 1783108800;
const spring = 1775415600;
const autumn = 1795802400;
const cases = [
  [
    "inclusive-name",
    monday,
    "5",
    "14",
    ["2026-07-05", "2026-07-07"],
    [
      event(
        "school-break",
        monday - 3600,
        monday,
        0.2,
        "WaShInGtOn\u00a0East\ufeffschool break"
      ),
      event(
        "sports",
        monday + 7200,
        monday + 12000,
        0.1,
        "Seattle Seahawks vs Seattle Mariners"
      ),
      event("sports", monday, monday, 0, "local"),
    ],
  ],
  [
    "escaped-school",
    monday,
    "5",
    "14",
    [],
    [
      event(
        "school-break",
        monday - 1,
        monday + 1,
        0.2,
        "wAsHiNgToN\\sSSCascade\\sSschool break"
      ),
    ],
  ],
  [
    "observed-name",
    friday,
    "14",
    "5",
    ["2026-07-03"],
    [
      event("school-break", friday - 3600, friday + 3600, 0.12, ""),
      event("school-break", friday - 3600, friday + 3600, 0.1, "not selected"),
      event("sports", friday - 25200, friday - 20000, 0.16, "Seattle Storm"),
    ],
  ],
  ["spring", spring, "5", "14", ["2026-04-04"], []],
  ["invalid", NaN, "5", "14", [], []],
  ["heritage", autumn, "5", "14", ["2026-11-27"], []],
  ["foreign-year", 1640980800, "5", "14", ["2021-12-31", "2022-01-01"], []],
];

// retain exact source order and the original Luxon local fields
for (const [name, seconds, departureId, arrivalId, days, events] of cases) {
  const time = DateTime.fromSeconds(seconds, { zone: "America/Los_Angeles" });
  const bucket = name === "foreign-year" ? 2022 : 2026;
  const output = profile(
    time,
    { [bucket]: new Set(days) },
    { departureId, arrivalId, events }
  );
  console.log(
    [
      name,
      bits(output.calendar.schoolBreakPressure),
      bits(output.calendar.sportsEventPressure),
      bits(output.calendar.summerWeekendPressure),
      bits(output.calendar.totalPressure),
      output.daysUntilHoliday === null ? "-" : bits(output.daysUntilHoliday),
      output.holidayName ?? "-",
      output.isHolidayDate,
      output.isHolidayWindow,
      output.schoolBreakName ?? "-",
      output.sportsTeamName ?? "-",
      ...[time.hour, time.minute, time.month, time.ordinal, time.offset].map(
        bits
      ),
    ].join(";")
  );
}
