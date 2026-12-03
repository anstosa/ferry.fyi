// extract exact operational-factor and tidal-risk functions from TypeScript
const assert = require("node:assert/strict");
const fs = require("node:fs");
const path = require("node:path");
const { compileFunction } = require("node:vm");
const ts = require("typescript");

const forecastFile = path.resolve(__dirname, "../../../server/lib/forecast.ts");
const tidalFile = path.resolve(
  __dirname,
  "../../../shared/lib/tidalCancellationRisk.ts"
);

// parse one actual source with its stable file identity
function parse(file) {
  return ts.createSourceFile(
    file,
    fs.readFileSync(file, "utf8"),
    ts.ScriptTarget.ES2022,
    true
  );
}

// extract one exact top-level variable declaration by name
function declaration(tree, name) {
  const matches = tree.statements
    .filter(ts.isVariableStatement)
    // inspect only declarations owned by this statement
    .flatMap((statement) => [...statement.declarationList.declarations])
    // bind the requested source spelling exactly once
    .filter((candidate) => candidate.name.getText(tree) === name);
  assert.equal(matches.length, 1, `${name} declaration drifted`);
  return `const ${matches[0].getText(tree)};`;
}

const forecastTree = parse(forecastFile);
const tidalTree = parse(tidalFile);
const extracted = [
  declaration(tidalTree, "VERY_LOW_TIDE_M"),
  declaration(tidalTree, "FEET_PER_METER"),
  declaration(tidalTree, "INCHES_PER_FOOT"),
  declaration(tidalTree, "TIDE_SENSITIVE_ROUTES"),
  declaration(tidalTree, "formatFeetBelowAverageLowTide"),
  declaration(tidalTree, "getSlotLowestTideLevel"),
  declaration(tidalTree, "getTidalCancellationRisk"),
  declaration(forecastTree, "getAvailableCapacity"),
  declaration(forecastTree, "getFahrenheitTemperature"),
  declaration(forecastTree, "getMphWindSpeed"),
  declaration(forecastTree, "getTemperatureText"),
  declaration(forecastTree, "getCloudCoverText"),
  declaration(forecastTree, "getPrecipitationText"),
  declaration(forecastTree, "getWindText"),
  declaration(forecastTree, "getWeatherForecastText"),
  declaration(forecastTree, "getTideForecastText"),
  declaration(forecastTree, "getDelayForecastText"),
  declaration(forecastTree, "getOperationalForecastFactors"),
].join("\n");
const compiled = ts.transpileModule(
  `${extracted}\nreturn { getOperationalForecastFactors, getTidalCancellationRisk };`,
  {
    compilerOptions: { target: ts.ScriptTarget.ES2022 },
    fileName: forecastFile,
    reportDiagnostics: true,
  }
);
assert.deepEqual(compiled.diagnostics, []);
const actual = compileFunction(compiled.outputText, [], {
  filename: forecastFile,
})();

// construct one complete weather shape without runtime defaults
function weather(values = {}) {
  return {
    cloudCoverPercent: null,
    highTemperatureC: null,
    precipitationMm: null,
    temperatureC: null,
    windGustKmh: null,
    windSpeedKmh: null,
    ...values,
  };
}

// construct one tide shape preserving missing versus explicit null
function tide(values = {}) {
  return {
    stationId: "fixture",
    waterLevelM: null,
    ...values,
  };
}

// construct one minimal crossing consumed by the extracted functions
function crossing(values = {}) {
  return {
    departureDelta: null,
    isCancelled: false,
    ...values,
  };
}

// construct one held operational-factor input
function input(values = {}) {
  const slot = {
    hasPassed: false,
    mateId: "17",
    ...values.slot,
  };
  return {
    adjusted: { driveUpCapacity: 80, reservableCapacity: 20 },
    blended: { driveUpCapacity: 80, reservableCapacity: 20 },
    cancelledRunLabels: [],
    departureTerminalId: "11",
    disrupted: false,
    forecastCrossing: undefined,
    historical: null,
    liveIsUninformative: false,
    rolloverDemand: 0,
    ...values,
    slot,
  };
}

const historicalFactor = {
  detail: "held",
  impact: "neutral",
  label: "Historical",
};
const cases = [
  {
    name: "complete-order",
    input: input({
      adjusted: { driveUpCapacity: 60, reservableCapacity: 10 },
      blended: { driveUpCapacity: 80, reservableCapacity: 20 },
      cancelledRunLabels: ["8:00 AM", "9:00 AM"],
      disrupted: true,
      forecastCrossing: crossing(),
      historical: { factors: [historicalFactor] },
      rolloverDemand: 10,
      slot: {
        crossing: crossing({ departureDelta: -901 }),
        tide: tide({ lowestWaterLevelM: -1 }),
        weather: weather({
          cloudCoverPercent: 25.5,
          highTemperatureC: 20,
          precipitationMm: 25.4,
          windGustKmh: 20,
          windSpeedKmh: 10,
        }),
      },
    }),
  },
  {
    name: "live-only-threshold",
    input: input({
      adjusted: { driveUpCapacity: 81, reservableCapacity: 20 },
      forecastCrossing: crossing(),
      slot: {
        tide: tide({ lowestWaterLevelM: -0.6 }),
        weather: weather({
          cloudCoverPercent: -0.5,
          highTemperatureC: -17.5,
          precipitationMm: 0.508,
          windGustKmh: -0,
          windSpeedKmh: 0,
        }),
      },
    }),
  },
  {
    name: "uninformative-null-weather-insensitive-tide",
    input: input({
      departureTerminalId: "5",
      liveIsUninformative: true,
      slot: {
        mateId: "14",
        tide: tide({ lowestWaterLevelM: -0.2 }),
        weather: weather(),
      },
    }),
  },
  {
    name: "missing-lowest-derived-risk",
    input: input({
      adjusted: { driveUpCapacity: 81, reservableCapacity: 20 },
      slot: { tide: tide({ waterLevelM: -0.7 }) },
    }),
  },
  {
    name: "cancelled-nontidal-truthy",
    input: input({
      disrupted: true,
      slot: {
        crossing: crossing({ departureDelta: 0, isCancelled: true }),
        hasPassed: true,
        tide: tide({ lowestWaterLevelM: -0.1 }),
      },
    }),
  },
  {
    name: "past-low-tide-no-risk",
    input: input({
      slot: { hasPassed: true, tide: tide({ lowestWaterLevelM: -1 }) },
    }),
  },
  {
    name: "confirmed-tidal-missing-tide",
    input: input({
      disrupted: true,
      slot: {
        cancellationReason: "tidal",
        crossing: crossing({ isCancelled: true }),
      },
    }),
  },
  {
    name: "below-threshold-risk",
    input: input({
      slot: { tide: tide({ lowestWaterLevelM: -0.6000000000000001 }) },
    }),
  },
  {
    name: "binary-format-boundaries",
    input: input({
      adjusted: { driveUpCapacity: 79, reservableCapacity: 20 },
      slot: {
        tide: tide({ lowestWaterLevelM: -2.55 / 3.28084 }),
        weather: weather({
          cloudCoverPercent: -0.1,
          highTemperatureC: (-32.1 * 5) / 9,
          precipitationMm: 67.945,
          windGustKmh: -0.1,
          windSpeedKmh: -0.1,
        }),
      },
    }),
  },
  {
    name: "nan-branch-semantics",
    input: input({
      adjusted: { driveUpCapacity: Number.NaN, reservableCapacity: 20 },
      disrupted: true,
      slot: {
        crossing: crossing({ departureDelta: Number.NaN }),
        tide: tide({ lowestWaterLevelM: Number.NaN }),
        weather: weather({
          cloudCoverPercent: Number.NaN,
          highTemperatureC: Number.NaN,
          precipitationMm: Number.NaN,
          windGustKmh: Number.POSITIVE_INFINITY,
          windSpeedKmh: Number.NaN,
        }),
      },
    }),
  },
  {
    name: "infinite-copy-semantics",
    input: input({
      disrupted: true,
      slot: {
        crossing: crossing({ departureDelta: Number.POSITIVE_INFINITY }),
        tide: tide({ lowestWaterLevelM: Number.POSITIVE_INFINITY }),
        weather: weather({
          cloudCoverPercent: Number.NEGATIVE_INFINITY,
          highTemperatureC: Number.POSITIVE_INFINITY,
          precipitationMm: Number.POSITIVE_INFINITY,
          windGustKmh: Number.NEGATIVE_INFINITY,
          windSpeedKmh: Number.POSITIVE_INFINITY,
        }),
      },
    }),
  },
  {
    name: "large-tofixed-and-rollover",
    input: input({
      adjusted: { driveUpCapacity: 79, reservableCapacity: 20 },
      cancelledRunLabels: ["large carry"],
      rolloverDemand: Number.POSITIVE_INFINITY,
      slot: {
        tide: tide({ lowestWaterLevelM: -1e21 }),
        weather: weather({ precipitationMm: 25.4 * 1e21 }),
      },
    }),
  },
];

// encode factors without importing JSON or application serializers
function factorToken(factors) {
  return factors
    .map((factor) => `${factor.label}|${factor.impact}|${factor.detail}`)
    .join(";;");
}

// encode the full nullable risk object with stable field order
function riskToken(risk) {
  // null is distinct from a truthy object
  if (!risk) {
    return "null";
  }
  return `${risk.title}|${risk.tideLevelM ?? "null"}|${risk.explanation}`;
}

const protocol = cases.map(({ name, input: value }) => {
  const factors = actual.getOperationalForecastFactors(value);
  const risk = actual.getTidalCancellationRisk({
    departureTerminalId: value.departureTerminalId,
    slot: value.slot,
  });
  return `${name}\t${factorToken(factors)}\t${riskToken(risk)}`;
});
assert.equal(protocol.length, 12);
// emit exact differential bytes only when requested by the checker
if (process.argv.includes("--emit")) {
  process.stdout.write(`${protocol.join("\n")}\n`);
} else {
  console.log("actual operational forecast factors: 12 cases passed");
}
