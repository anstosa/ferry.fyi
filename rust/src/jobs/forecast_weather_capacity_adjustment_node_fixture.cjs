"use strict";

const assert = require("node:assert/strict");
const fs = require("node:fs");
const { compileFunction } = require("node:vm");
const ts = require("typescript");

const CAPACITY_PATH =
  process.env.CAPACITY_ADJUSTMENT_FILE ??
  "server/lib/weather/capacityAdjustment.ts";
const MATH_PATH = process.env.MATH_FILE ?? "shared/lib/math.ts";

// extract only reviewed top-level declarations
function declarations(filename, names) {
  const source = fs.readFileSync(filename, "utf8");
  const tree = ts.createSourceFile(
    filename,
    source,
    ts.ScriptTarget.ES2022,
    true,
    ts.ScriptKind.TS
  );
  const available = tree.statements
    .filter(ts.isVariableStatement)
    .flatMap((statement) => [...statement.declarationList.declarations]);
  // require one exact declaration for every allowlisted name
  return names.map((name) => {
    const matches = available.filter(
      (declaration) => declaration.name.getText(tree) === name
    );
    assert.equal(matches.length, 1, name);
    return `const ${matches[0].getText(tree)};`;
  });
}

const mathNames = ["round", "constrain"];
const capacityNames = [
  "GLOBAL_MAX_WEATHER_ADJUSTMENT_SPACES",
  "MIN_ADJUSTMENT_SAMPLE_SIZE",
  "getPrecipitationBucket",
  "getWindBucket",
  "getGustBucket",
  "getCloudBucket",
  "getTemperatureBucket",
  "getWeatherBuckets",
  "capAdjustmentSpaces",
  "getRuleAdjustment",
  "applyWeatherAdjustment",
  "getContextAdjustmentRules",
  "getWeatherAdjustedCapacity",
];
const source = [
  "const build = () => {",
  ...declarations(MATH_PATH, mathNames),
  ...declarations(CAPACITY_PATH, capacityNames),
  `return { ${capacityNames.join(",")} };`,
  "};",
  "module.exports = build();",
].join("\n");
const compiled = ts.transpileModule(source, {
  compilerOptions: {
    module: ts.ModuleKind.CommonJS,
    target: ts.ScriptTarget.ES2022,
  },
  fileName: CAPACITY_PATH,
  reportDiagnostics: true,
});
assert.deepEqual(compiled.diagnostics, []);
const record = { exports: {} };
compileFunction(compiled.outputText, ["module", "exports", "require"], {
  filename: CAPACITY_PATH,
})(record, record.exports, (name) => assert.fail(`closed import: ${name}`));
const actual = record.exports;

const HOUR = 1775001600;
const BASE_WEATHER = {
  cloudCoverPercent: 50,
  precipitationMm: 1,
  temperatureC: 10,
  windGustKmh: 30,
  windSpeedKmh: 20,
};

// construct one held rule row
function rule(
  weatherBucket,
  capacityType,
  adjustmentSpaces,
  maxAdjustmentSpaces,
  sampleSize,
  isEnabled
) {
  return {
    adjustmentSpaces,
    capacityType,
    isEnabled,
    maxAdjustmentSpaces,
    sampleSize,
    weatherBucket,
  };
}

// encode one exact binary64 value
function numberToken(value) {
  const bytes = Buffer.allocUnsafe(8);
  bytes.writeDoubleBE(value);
  return bytes.toString("hex");
}

// encode one source capacity pair
function pairToken(value) {
  return `${numberToken(value.driveUpCapacity)},${
    value.reservableCapacity === null
      ? "null"
      : numberToken(value.reservableCapacity)
  }`;
}

// build the two maps exactly like the returned-row context owner
function context(forecastRows, ruleRows) {
  const forecastsByHour = new Map();
  // later forecast rows replace the same hour
  for (const row of forecastRows) {
    forecastsByHour.set(row.forecastFor, row.weather);
  }
  const adjustmentsByBucket = new Map();
  // each bucket retains its original rule row order
  for (const row of ruleRows) {
    const rules = adjustmentsByBucket.get(row.weatherBucket) ?? [];
    adjustmentsByBucket.set(row.weatherBucket, [...rules, row]);
  }
  return { adjustmentsByBucket, forecastsByHour };
}

// execute one held case through the extracted implementation
function executeCase(name) {
  const capacity =
    name === "disabled-clamp"
      ? { driveUpCapacity: 120, reservableCapacity: null }
      : name === "ordered-buckets"
        ? { driveUpCapacity: 0.4999999999999996, reservableCapacity: 0 }
        : name === "global-negative"
          ? { driveUpCapacity: 100, reservableCapacity: 0 }
          : name === "nullable-reserve"
            ? { driveUpCapacity: 20, reservableCapacity: null }
            : name === "nan-cap"
              ? { driveUpCapacity: 20, reservableCapacity: 0 }
              : name === "infinity"
                ? {
                    driveUpCapacity: Number.POSITIVE_INFINITY,
                    reservableCapacity: Number.POSITIVE_INFINITY,
                  }
                : { driveUpCapacity: 20, reservableCapacity: 10 };
  const liveCapacity =
    name === "disabled-clamp"
      ? { driveUpCapacity: 100, reservableCapacity: null }
      : name === "nullable-reserve"
        ? { driveUpCapacity: 100, reservableCapacity: 20 }
        : name === "infinity"
          ? {
              driveUpCapacity: Number.POSITIVE_INFINITY,
              reservableCapacity: Number.POSITIVE_INFINITY,
            }
          : { driveUpCapacity: 200, reservableCapacity: 200 };
  const firstWeather = { ...BASE_WEATHER, precipitationMm: 0 };
  const forecastRows =
    name === "missing-forecast"
      ? [{ forecastFor: HOUR + 3600, weather: BASE_WEATHER }]
      : name === "last-row-wins"
        ? [
            { forecastFor: HOUR, weather: firstWeather },
            { forecastFor: HOUR, weather: BASE_WEATHER },
          ]
        : [{ forecastFor: HOUR, weather: BASE_WEATHER }];
  let ruleRows;
  // choose exact ordered rows for each source case
  switch (name) {
    case "missing-rules":
    case "missing-forecast":
    case "missing-context":
    case "missing-terminal":
      ruleRows = [];
      break;
    case "disabled-clamp":
      ruleRows = [
        rule("precipitation:light", "driveUp", 60, 60, 100, false),
        rule("wind:breezy", "reservable", 60, 60, 7, true),
      ];
      break;
    case "individual-clamp":
      ruleRows = [rule("precipitation:light", "driveUp", 100, -10, 8, true)];
      break;
    case "global-positive":
      ruleRows = [
        rule("precipitation:light", "driveUp", 60, 75, 8, true),
        rule("wind:breezy", "driveUp", 60, 75, 8, true),
      ];
      break;
    case "global-negative":
      ruleRows = [
        rule("precipitation:light", "driveUp", -60, 75, 8, true),
        rule("wind:breezy", "driveUp", -60, 75, 8, true),
      ];
      break;
    case "nullable-reserve":
      ruleRows = [rule("temperature:mild", "unexpected", 10, 75, 8, true)];
      break;
    case "last-row-wins":
      ruleRows = [rule("precipitation:light", "driveUp", 5, 75, 8, true)];
      break;
    case "ordered-buckets":
      ruleRows = [
        rule("precipitation:light", "driveUp", 75, 75, 8, true),
        rule("gust:breezy", "driveUp", Number.EPSILON, 75, 8, true),
        rule("wind:breezy", "driveUp", -75, 75, 8, true),
      ];
      break;
    case "nan-cap":
      ruleRows = [rule("precipitation:light", "driveUp", 10, Number.NaN, Number.NaN, true)];
      break;
    case "infinity":
      ruleRows = [rule("precipitation:light", "driveUp", 0, 0, 8, false)];
      break;
    default:
      assert.fail(`unknown weather case: ${name}`);
  }
  const heldContext = context(forecastRows, ruleRows);
  const slotTime = {
    // retain the exact hour key without importing a timezone runtime
    startOf(unit) {
      assert.equal(unit, "hour");
      return { toSeconds: () => HOUR };
    },
  };
  const output = actual.getWeatherAdjustedCapacity({
    capacity,
    context: name === "missing-context" ? null : heldContext,
    liveCapacity,
    slotTime,
    terminal: name === "missing-terminal" ? null : {},
  });
  const custody = output === capacity ? "original" : "adjusted";
  return `${name}\t${custody}\t${pairToken(output)}`;
}

// encode all strict bucket thresholds
function bucketProtocol() {
  const values = [
    actual.getPrecipitationBucket(null),
    actual.getPrecipitationBucket(0),
    actual.getPrecipitationBucket(Number.MIN_VALUE),
    actual.getPrecipitationBucket(2.5),
    actual.getPrecipitationBucket(Number.NaN),
    actual.getWindBucket(null),
    actual.getWindBucket(14.999999999999998),
    actual.getWindBucket(15),
    actual.getWindBucket(35),
    actual.getWindBucket(Number.NaN),
    actual.getGustBucket(null),
    actual.getGustBucket(24.999999999999996),
    actual.getGustBucket(25),
    actual.getGustBucket(50),
    actual.getGustBucket(Number.NaN),
    actual.getCloudBucket(null),
    actual.getCloudBucket(24.999999999999996),
    actual.getCloudBucket(25),
    actual.getCloudBucket(75),
    actual.getCloudBucket(Number.NaN),
    actual.getTemperatureBucket(null),
    actual.getTemperatureBucket(7.999999999999999),
    actual.getTemperatureBucket(8),
    actual.getTemperatureBucket(22),
    actual.getTemperatureBucket(Number.NaN),
  ];
  return `buckets\t${values.join(",")}`;
}

const CASES = [
  "missing-terminal",
  "missing-context",
  "missing-forecast",
  "missing-rules",
  "disabled-clamp",
  "individual-clamp",
  "global-positive",
  "global-negative",
  "nullable-reserve",
  "last-row-wins",
  "ordered-buckets",
  "nan-cap",
  "infinity",
];

console.log(bucketProtocol());
// preserve exact differential case order
for (const name of CASES) {
  console.log(executeCase(name));
}
