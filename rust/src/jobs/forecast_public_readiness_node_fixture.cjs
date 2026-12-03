// compare public forecast readiness with the actual TypeScript declarations
const assert = require("node:assert/strict");
const fs = require("node:fs");
const path = require("node:path");
const { compileFunction } = require("node:vm");
const ts = require("typescript");
const { DateTime, Settings } = require("luxon");

const root = path.resolve(__dirname, "../../..");
const sourcePath = path.join(root, "server/services/public/schedules.ts");

// extract exact top-level declarations without importing server dependencies
function extract(names) {
  const source = ts.createSourceFile(
    sourcePath,
    fs.readFileSync(sourcePath, "utf8"),
    ts.ScriptTarget.ES2022,
    true
  );
  const declarations = source.statements
    .filter(ts.isVariableStatement)
    .flatMap((statement) => [...statement.declarationList.declarations]);
  // require one exact declaration for each held source function
  return names.map((name) => {
    const matches = declarations.filter(
      (declaration) => declaration.name.getText(source) === name
    );
    assert.equal(matches.length, 1, name);
    return `const ${matches[0].getText(source)};`;
  });
}

const compiled = ts.transpileModule(
  [
    ...extract(["isFutureDate", "isScheduleForecastReady"]),
    "return { isFutureDate, isScheduleForecastReady };",
  ].join("\n"),
  {
    compilerOptions: { target: ts.ScriptTarget.ES2022 },
    reportDiagnostics: true,
  }
);
assert.deepEqual(compiled.diagnostics, []);
const { isFutureDate, isScheduleForecastReady } = compileFunction(
  compiled.outputText,
  ["DateTime"]
)(DateTime);

// build one source-shaped schedule while retaining omitted model fields
function schedule(date, slots, sourceUpdatedAt, forecastSourceUpdatedAt) {
  const value = { date, slots };
  // preserve undefined separately from a present nullable model value
  if (sourceUpdatedAt !== undefined) value.sourceUpdatedAt = sourceUpdatedAt;
  // preserve undefined separately from a present nullable audit stamp
  if (forecastSourceUpdatedAt !== undefined) {
    value.forecastSourceUpdatedAt = forecastSourceUpdatedAt;
  }
  return value;
}

// execute one case with DateTime.local pinned to the supplied instant
function emit(name, now, value) {
  Settings.now = () => now;
  const ready = isScheduleForecastReady(value);
  const refresh = isFutureDate(value.date) && !ready;
  console.log(`case;${name};${ready};${refresh}`);
}

const vehicleMissing = [{ allowsVehicles: true }];
const vehicleEstimated = [{ allowsVehicles: true, estimate: {} }];
const passengerMissing = [{ allowsVehicles: false }];
const ordinaryNow = 1795521600000;

console.log("forecast public readiness oracle begin");
emit("future-missing", ordinaryNow, schedule("2026-11-25", vehicleMissing));
emit("future-estimated", ordinaryNow, schedule("2026-11-25", vehicleEstimated));
emit("passenger-only", ordinaryNow, schedule("2026-11-25", passengerMissing));
emit("empty-slots", ordinaryNow, schedule("2026-11-25", []));
emit(
  "finite-stamp",
  ordinaryNow,
  schedule("2026-11-25", vehicleMissing, 42, 42)
);
emit(
  "signed-zero-stamp",
  ordinaryNow,
  schedule("2026-11-25", vehicleMissing, -0, 0)
);
emit(
  "null-stamp",
  ordinaryNow,
  schedule("2026-11-25", vehicleMissing, null, null)
);
emit(
  "nan-stamp",
  ordinaryNow,
  schedule("2026-11-25", vehicleMissing, Number.NaN, Number.NaN)
);
emit(
  "infinite-stamp",
  ordinaryNow,
  schedule(
    "2026-11-25",
    vehicleMissing,
    Number.POSITIVE_INFINITY,
    Number.POSITIVE_INFINITY
  )
);
emit("past-missing", ordinaryNow, schedule("2026-11-23", vehicleMissing));
emit("same-day-missing", ordinaryNow, schedule("2026-11-24", vehicleMissing));
emit(
  "spring-before-midnight",
  1772956799999,
  schedule("2026-03-08", vehicleMissing)
);
emit(
  "spring-at-midnight",
  1772956800000,
  schedule("2026-03-08", vehicleMissing)
);
emit(
  "fall-before-midnight",
  1793516399999,
  schedule("2026-11-01", vehicleMissing)
);
emit("fall-at-midnight", 1793516400000, schedule("2026-11-01", vehicleMissing));
emit("invalid-canonical", ordinaryNow, schedule("2026-02-30", vehicleMissing));

const isoCases = [
  ["year-reduced-past", ordinaryNow, "2026"],
  ["compact-month-past", ordinaryNow, "202611"],
  ["compact-date-future", ordinaryNow, "20261125"],
  ["hyphen-month-past", ordinaryNow, "2026-11"],
  ["signed-expanded-future", ordinaryNow, "+002026-11-25"],
  ["signed-compact-future", ordinaryNow, "+0020261125"],
  ["week-expanded-future", ordinaryNow, "2026-W48-3"],
  ["week-compact-future", ordinaryNow, "2026W483"],
  ["week-default-day-past", ordinaryNow, "2026-W48"],
  ["ordinal-expanded-future", ordinaryNow, "2026-329"],
  ["ordinal-compact-future", ordinaryNow, "2026329"],
  ["datetime-local-future", ordinaryNow, "2026-11-25T23:59:00"],
  ["datetime-compact-future", ordinaryNow, "20261125T2359"],
  ["lowercase-time-z-future", ordinaryNow, "2026-11-25t23:59z"],
  ["hour-only-future", ordinaryNow, "2026-11-25T12"],
  ["mixed-date-left-future", ordinaryNow, "2026-1125"],
  ["mixed-date-right-future", ordinaryNow, "202611-25"],
  ["midnight-24-rolls-forward", ordinaryNow, "2026-11-25T24:00"],
  [
    "long-fraction-future",
    ordinaryNow,
    "2026-11-25T23:59:59.123456789012345678901234567890",
  ],
  ["comma-fraction-future", ordinaryNow, "2026-11-25T00:00:00,123"],
  ["utc-rolls-to-current", ordinaryNow, "2026-11-25T00:30Z"],
  ["plus-14-rolls-to-current", ordinaryNow, "2026-11-25T00:30+14:00"],
  ["minus-14-rolls-forward", ordinaryNow, "2026-11-25T23:30-14:00"],
  ["numeric-offset-future", ordinaryNow, "2026-11-25T23:30-0800"],
  ["offset-24-rolls-back", ordinaryNow, "2026-11-25T00:30+24:00"],
  ["offset-minute-99-rolls-back", ordinaryNow, "2026-11-25T00:30+05:99"],
  [
    "pacific-named-zone-future",
    ordinaryNow,
    "2026-11-25T12:00[America/Los_Angeles]",
  ],
  ["utc-named-zone-future", ordinaryNow, "2026-11-25T12:00[UTC]"],
  [
    "named-zone-overrides-offset-current",
    ordinaryNow,
    "2026-11-25T00:30+0100[UTC]",
  ],
  [
    "pacific-zone-overrides-offset-future",
    ordinaryNow,
    "2026-11-25T00:30+0100[America/Los_Angeles]",
  ],
  ["etc-gmt-current", ordinaryNow, "2026-11-25T00:30[Etc/GMT]"],
  ["etc-utc-current", ordinaryNow, "2026-11-25T00:30[Etc/UTC]"],
  ["etc-gmt-plus-8-future", ordinaryNow, "2026-11-25T00:30[Etc/GMT+8]"],
  ["etc-gmt-minus-14-current", ordinaryNow, "2026-11-25T00:30[Etc/GMT-14]"],
  ["time-only-current", ordinaryNow, "23:59"],
  ["time-only-utc-current", ordinaryNow, "23:59Z"],
  ["time-only-plus-14-future", ordinaryNow, "23:59+14:00"],
  ["time-only-pacific-current", ordinaryNow, "23:59[America/Los_Angeles]"],
  [
    "spring-nonexistent-future",
    1772956799999,
    "2026-03-08T02:30[America/Los_Angeles]",
  ],
  [
    "fall-ambiguous-future",
    1793516399999,
    "2026-11-01T01:30[America/Los_Angeles]",
  ],
  ["clip-limit-invalid", ordinaryNow, "+275760-09-13"],
  ["clip-day-before-future", ordinaryNow, "+275760-09-12"],
  ["clip-utc-edge-future", ordinaryNow, "+275760-09-13T00:00Z"],
  [
    "clip-named-pacific-day-before-future",
    ordinaryNow,
    "+275760-09-12T00:00[America/Los_Angeles]",
  ],
  [
    "clip-named-pacific-overflow",
    ordinaryNow,
    "+275760-09-13T00:00[America/Los_Angeles]",
  ],
  ["clip-named-utc-edge-future", ordinaryNow, "+275760-09-13T00:00[UTC]"],
  ["clip-la-summer-guess-valid", 1782864000000, "+275760-09-12T17:00"],
  ["clip-la-winter-guess-invalid", ordinaryNow, "+275760-09-12T17:00"],
  [
    "clip-named-la-summer-guess-valid",
    1782864000000,
    "+275760-09-12T17:00[America/Los_Angeles]",
  ],
  [
    "clip-named-la-winter-guess-invalid",
    ordinaryNow,
    "+275760-09-12T17:00[America/Los_Angeles]",
  ],
  ["clip-offset-overflow-invalid", ordinaryNow, "+275760-09-14T00:00+99:99"],
  ["invalid-week", ordinaryNow, "2026-W99"],
  ["invalid-weekday", ordinaryNow, "2026-W48-0"],
  ["invalid-ordinal", ordinaryNow, "2026-366"],
  ["invalid-ordinal-zero", ordinaryNow, "2026-000"],
  ["invalid-midnight-fraction", ordinaryNow, "2026-11-25T24:00:00.001"],
  ["invalid-minute", ordinaryNow, "2026-11-25T23:60"],
  ["unparsable", ordinaryNow, "not-a-date"],
  ["empty", ordinaryNow, ""],
  ["leading-t-time", ordinaryNow, "T23:59Z"],
  ["space-time-separator", ordinaryNow, "2026-11-25 23:59"],
  ["empty-time-extension", ordinaryNow, "2026-11-25T"],
  ["signed-ordinal-unparsable", ordinaryNow, "+002026-329"],
  ["signed-week-unparsable", ordinaryNow, "+002026-W48-3"],
  ["ambiguous-four-digits-is-year", ordinaryNow, "1125"],
  [
    "fraction-rounds-to-invalid-second",
    ordinaryNow,
    "2026-11-25T00:00:00.99999999999999999999999999",
  ],
  [
    "fraction-rounds-to-invalid-midnight",
    ordinaryNow,
    "2026-11-24T24:00:00.000999999999999999999999999999",
  ],
  ["zero-week-date-uses-today", ordinaryNow, "0000-W00T24:00"],
  ["zero-weekday-uses-today", ordinaryNow, "0000-W00-0T24:00"],
  ["nonzero-weekday-retains-zero-week", ordinaryNow, "0000-W00-1T24:00"],
];

// retain the installed parser's precedence, normalization and invalid-date behavior
for (const [name, now, date] of isoCases) {
  emit(name, now, schedule(date, vehicleMissing));
}
console.log("forecast public readiness oracle end");
