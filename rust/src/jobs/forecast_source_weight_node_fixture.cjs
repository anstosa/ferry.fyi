"use strict";

const assert = require("node:assert/strict");
const fs = require("node:fs");
const path = require("node:path");
const { compileFunction } = require("node:vm");
const { DateTime, Interval, Settings } = require("luxon");
const ts = require("typescript");

const root = path.resolve(__dirname, "../../..");

// extract selected top-level declarations in their actual source order
function declarations(relative, names) {
  const file = path.join(root, relative);
  const tree = ts.createSourceFile(
    file,
    fs.readFileSync(file, "utf8"),
    ts.ScriptTarget.ES2022,
    true
  );
  const selected = new Set(names);
  const matches = tree.statements
    .filter(ts.isVariableStatement)
    .filter((statement) =>
      statement.declarationList.declarations.some(
        (node) => ts.isIdentifier(node.name) && selected.has(node.name.text)
      )
    );
  // every requested source declaration must be present exactly once
  for (const name of selected) {
    assert.equal(
      matches.filter((statement) =>
        statement.declarationList.declarations.some(
          (node) => ts.isIdentifier(node.name) && node.name.text === name
        )
      ).length,
      1,
      name
    );
  }
  return matches.map((statement) =>
    statement.getText(tree).replace(/^export\s+/, "")
  );
}

const mathNames = ["constrain", "round"];
const demandNames = [
  "SCHOOL_BREAK_PRESSURE",
  "SPORTS_EVENT_PRESSURE",
  "SUMMER_WEEKEND_PRESSURE",
  "GATEWAY_TERMINAL_IDS",
  "RECREATION_TERMINAL_IDS",
  "getThirdMonday",
  "isGenericSchoolBreak",
  "getSchoolBreakPressure",
  "isGatewayToRecreation",
  "isRecreationToGateway",
  "getSportsEventPressure",
  "getSummerWeekendPressure",
  "getDemandCalendarProfile",
];
const forecastNames = [
  "HOLIDAY_WINDOW_DAYS",
  "MIN_WEIGHT",
  "ZENITH",
  "knownHolidayDateCache",
  "normalizeDegrees",
  "toRadians",
  "toDegrees",
  "isDaylight",
  "getMonthDistance",
  "getRecencyWeight",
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
  "getCachedDemandProfile",
  "getHolidayWeight",
  "getSampleWeight",
  "getDemandCalendarWeight",
];
const source = [
  ...declarations("shared/lib/math.ts", mathNames),
  ...declarations("server/lib/demandCalendar.ts", demandNames),
  ...declarations("server/lib/forecast.ts", forecastNames),
  "return { getCachedDemandProfile, getSampleWeight };",
].join("\n");
const compiled = ts.transpileModule(source, {
  compilerOptions: { target: ts.ScriptTarget.ES2022 },
  reportDiagnostics: true,
});
assert.deepEqual(compiled.diagnostics, []);
const { getCachedDemandProfile, getSampleWeight } = compileFunction(
  compiled.outputText,
  ["DateTime", "Interval"]
)(DateTime, Interval);

// encode exact IEEE output without decimal reformatting
function bits(value) {
  // preserve invalid numeric identity
  if (Number.isNaN(value)) {
    return "nan";
  }
  const bytes = Buffer.alloc(8);
  bytes.writeDoubleBE(value);
  return bytes.toString("hex");
}

// retain the source's year-indexed holiday map contract
function holidayMap(values) {
  const map = {};
  // group dates by their source year
  for (const value of values) {
    const year = Number(value.slice(0, 4));
    map[year] ??= new Set();
    map[year].add(value);
  }
  return map;
}

// construct the minimal source route context and canonical crossing fields
function runCase(input) {
  const target = DateTime.fromISO(input.target);
  const crossingTime = DateTime.fromISO(input.crossing);
  const holidays = holidayMap(input.holidays ?? []);
  const route = {
    arrivalId: input.arrivalId ?? "14",
    departureId: input.departureId ?? "5",
    demandProfileCache: new Map(),
    events: input.events ?? [],
    sampleWeightCache: new Map(),
  };
  const crossing = {
    arrivalId: route.arrivalId,
    departureId: route.departureId,
    departureTime: crossingTime.toSeconds(),
  };
  const terminal = input.terminal ? { location: input.terminal } : null;
  const targetProfile = getCachedDemandProfile(target, holidays, route);
  const first = getSampleWeight(
    target,
    crossing,
    terminal,
    holidays,
    targetProfile,
    route
  );
  // a mutated profile source cannot run again for one cached departure key
  route.events = [
    {
      eventType: "sports",
      startsAt: crossing.departureTime,
      endsAt: crossing.departureTime + 1,
      pressure: 99,
      title: "mutated",
    },
  ];
  const second = getSampleWeight(
    target,
    crossing,
    terminal,
    holidays,
    targetProfile,
    route
  );
  return [
    input.name,
    target.toSeconds(),
    crossing.departureTime,
    bits(first),
    bits(second),
  ].join(";");
}

Settings.defaultZone = "America/Los_Angeles";
const cases = [
  {
    name: "neutral-two-weeks",
    target: "2026-07-20T08:30:00",
    crossing: "2026-07-06T08:30:00",
  },
  {
    name: "spring-dst-week",
    target: "2026-03-09T08:00:00",
    crossing: "2026-03-02T08:00:00",
  },
  {
    name: "fall-dst-week",
    target: "2026-11-02T08:00:00",
    crossing: "2026-10-26T08:00:00",
  },
  {
    name: "sports-mismatch",
    target: "2026-07-20T08:00:00",
    crossing: "2026-07-13T08:00:00",
    events: [
      {
        eventType: "sports",
        startsAt: DateTime.fromISO("2026-07-20T10:00:00").toSeconds(),
        endsAt: DateTime.fromISO("2026-07-20T12:00:00").toSeconds(),
        pressure: 0.2,
        title: "Seattle Mariners",
      },
    ],
  },
  {
    name: "holiday-mismatch",
    target: "2026-07-04T08:00:00",
    crossing: "2026-06-20T08:00:00",
    holidays: ["2026-07-04"],
  },
  {
    name: "terminal-daylight-mismatch",
    target: "2026-12-15T08:00:00",
    crossing: "2026-12-08T18:00:00",
    terminal: { latitude: 47.6026, longitude: -122.3382 },
  },
  {
    name: "summer-weekend-match",
    target: "2026-07-18T10:00:00",
    crossing: "2026-07-11T10:00:00",
    departureId: "14",
    arrivalId: "5",
  },
  {
    name: "all-modifiers-match",
    target: "2026-07-04T09:00:00",
    crossing: "2026-06-27T09:00:00",
    holidays: ["2026-06-27", "2026-07-04"],
    terminal: { latitude: 47.6026, longitude: -122.3382 },
    events: [
      {
        eventType: "sports",
        startsAt: DateTime.fromISO("2026-07-04T11:00:00").toSeconds(),
        endsAt: DateTime.fromISO("2026-07-04T13:00:00").toSeconds(),
        pressure: 0.2,
        title: "Seattle Mariners",
      },
      {
        eventType: "sports",
        startsAt: DateTime.fromISO("2026-06-27T11:00:00").toSeconds(),
        endsAt: DateTime.fromISO("2026-06-27T13:00:00").toSeconds(),
        pressure: 0.2,
        title: "Seattle Mariners",
      },
    ],
  },
];

// emit each fixed parity case
for (const input of cases) {
  console.log(runCase(input));
}
