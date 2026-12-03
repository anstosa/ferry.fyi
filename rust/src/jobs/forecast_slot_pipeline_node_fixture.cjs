// execute the actual complete held buildSlotForecast pipeline before publication
const assert = require("node:assert/strict");
const fs = require("node:fs");
const path = require("node:path");
const { compileFunction } = require("node:vm");
const { DateTime } = require("luxon");
const ts = require("typescript");

const root = path.resolve(__dirname, "../../..");
const now = DateTime.fromISO("2026-03-01T18:00:00Z");
const slotTime = now.plus({ hours: 1 });
const hour = slotTime.startOf("hour").toSeconds();

// capture exact declared functions without importing provider or database modules
function extract(relative, names) {
  const filename = path.join(root, relative);
  const source = ts.createSourceFile(
    filename,
    fs.readFileSync(filename, "utf8"),
    ts.ScriptTarget.ES2022,
    true
  );
  const declarations = source.statements
    .filter(ts.isVariableStatement)
    // consider original top-level variable declarations only
    .flatMap((statement) => [...statement.declarationList.declarations]);
  // resolve every named dependency exactly once
  return names.map((name) => {
    // verify the actual declared name
    const matches = declarations.filter(
      (item) => item.name.getText(source) === name
    );
    assert.equal(matches.length, 1, name);
    return `const ${matches[0].getText(source)};`;
  });
}

const source = [
  ...extract("shared/lib/math.ts", ["round", "constrain"]),
  ...extract("shared/lib/tidalCancellationRisk.ts", [
    "VERY_LOW_TIDE_M",
    "FEET_PER_METER",
    "INCHES_PER_FOOT",
    "TIDE_SENSITIVE_ROUTES",
    "formatFeetBelowAverageLowTide",
    "getSlotLowestTideLevel",
    "getTidalCancellationRisk",
  ]),
  ...extract("server/lib/weather/capacityAdjustment.ts", [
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
  ]),
  ...extract("server/lib/forecast.ts", [
    "CANCELLED_CAPACITY_ROLLOVER_SHARE",
    "CAPACITY_REPORT_STALE_SECONDS",
    "LEGACY_EARLY_PLACEHOLDER_CAPACITY_HOURS",
    "DELAY_DISRUPTION_SECONDS",
    "getAvailableCapacity",
    "getFullRisk",
    "reconcileForecastCoherence",
    "constrainCapacityPair",
    "getForecastedOccupiedCapacity",
    "addCancelledRolloverDemand",
    "getLiveWeight",
    "hasStaleCapacityReport",
    "shouldClassifyFullLiveCapacity",
    "isUninformativeFullLiveCapacityLegacy",
    "isUninformativeFullLiveCapacityStateful",
    "selectUninformativeFullLiveCapacityClassifier",
    "blendCapacity",
    "isDisrupted",
    "getConfidence",
    "getSource",
    "getFahrenheitTemperature",
    "getMphWindSpeed",
    "getTemperatureText",
    "getCloudCoverText",
    "getPrecipitationText",
    "getWindText",
    "getWeatherForecastText",
    "getTideForecastText",
    "getDelayForecastText",
    "getOperationalForecastFactors",
    "buildSlotForecast",
  ]),
  "return { build: buildSlotForecast, isDisrupted };",
].join("\n");
const compiled = ts.transpileModule(source, {
  compilerOptions: { target: ts.ScriptTarget.ES2022 },
  reportDiagnostics: true,
});
assert.deepEqual(compiled.diagnostics, []);
const { build, isDisrupted } = compileFunction(compiled.outputText, [])();

// construct original live report fields with a fresh observed timestamp
function crossing(driveUpCapacity, reservableCapacity, fields = {}) {
  return {
    driveUpCapacity,
    reservableCapacity,
    capacityReportUpdatedAt: now.toSeconds(),
    capacityReportingStartedAt: now.toSeconds() - 600,
    isCancelled: false,
    ...fields,
  };
}

// construct exact held candidate history fields
function historical(
  driveUpCapacity,
  reservableCapacity,
  fullProbability,
  fullRisk
) {
  return {
    driveUpCapacity,
    reservableCapacity,
    fullProbability,
    fullRisk,
    routeClass: "reservation",
    sampleSize: 7,
    factors: [
      { label: "fixture historical", detail: "kept first", impact: "neutral" },
    ],
  };
}

// create one model-owned rule without executing the model
function rule(capacityType, adjustmentSpaces) {
  return {
    capacityType,
    adjustmentSpaces,
    isEnabled: true,
    maxAdjustmentSpaces: 30,
    sampleSize: 12,
    weatherBucket: "precipitation:light",
  };
}

const weather = {
  highTemperatureC: 14,
  temperatureC: 8,
  cloudCoverPercent: 50,
  precipitationMm: 1,
  windSpeedKmh: 14,
  windGustKmh: 28,
};
const context = {
  adjustmentsByBucket: new Map([
    ["precipitation:light", [rule("driveUp", -10), rule("reservable", 6)]],
  ]),
  forecastsByHour: new Map([[hour, weather]]),
};
const missingDrivePassedCrossing = crossing(0, 30);
// preserve an actually absent live property for source arithmetic
delete missingDrivePassedCrossing.driveUpCapacity;
const candidates = [
  ["empty", {}],
  ["live", { crossing: crossing(60, 30), forecastContext: context, weather }],
  [
    "full-placeholder",
    { crossing: crossing(60, 40, { capacityReportingStartedAt: undefined }) },
  ],
  [
    "historical-candidate",
    {
      historical: historical(52, 18, 0.84, "high"),
      reconcile: true,
      rollover: 4.5,
    },
  ],
  [
    "blended-disruption",
    {
      crossing: crossing(43, 13, { departureDelta: 900 }),
      historical: historical(60, 12, 0.55, "likely"),
      reconcile: true,
      rollover: 4.5,
      forecastContext: context,
      weather,
      tide: { waterLevelM: -0.8, lowestWaterLevelM: -0.8 },
    },
  ],
  [
    "cancelled-passed",
    {
      crossing: crossing(40, 20, { isCancelled: true }),
      historical: historical(52, 18, 0.91, "high"),
      reconcile: true,
      passed: true,
      rollover: 5,
      forecastContext: context,
      weather,
      tide: { waterLevelM: 0, lowestWaterLevelM: 0 },
    },
  ],
  [
    "suppressed-historical",
    {
      crossing: crossing(22, 0),
      suppress: true,
      historical: historical(60, 20, 0.08, "low"),
      forecastContext: context,
      weather,
      rollover: 1,
    },
  ],
  [
    "empty-weather-hour",
    {
      crossing: crossing(40, 0),
      forecastContext: {
        ...context,
        forecastsByHour: new Map([[hour - 3600, weather]]),
      },
    },
  ],
  ["null-drive-passed", { crossing: crossing(null, 30), passed: true }],
  [
    "missing-drive-passed",
    { crossing: missingDrivePassedCrossing, passed: true },
  ],
  [
    "null-drive-weather",
    { crossing: crossing(null, 30), forecastContext: context, weather },
  ],
  [
    "null-drive-historical",
    {
      crossing: crossing(null, 30),
      historical: historical(52, 18, 0.84, "high"),
      passed: true,
    },
  ],
];

// execute one original slot build under caller-owned held observations
async function run(fixture) {
  return build({
    capacityGate: "on",
    cancelledRunLabels: ["7:10 AM", "8:20 AM"],
    departureTerminalId: "11",
    disrupted: isDisrupted(fixture.crossing),
    forecastCrossing: fixture.suppress ? undefined : fixture.crossing,
    historical: fixture.historical ?? null,
    liveIsUninformative: fixture.suppress ?? false,
    now,
    reconcile: fixture.reconcile ?? false,
    rolloverDemand: fixture.rollover ?? 0,
    slot: {
      crossing: fixture.crossing,
      hasPassed: fixture.passed ?? false,
      mateId: "17",
      tide: fixture.tide,
      weather: fixture.weather,
      cancellationReason: fixture.cancellationReason,
    },
    slotTime,
    terminal: { id: "11" },
    totalCapacity: 100,
    weatherAdjustmentContext: fixture.forecastContext ?? null,
  });
}

// retain exact numeric shape for cross-runtime use
function numeric(value) {
  // optional values must retain their original null shape
  if (value === null || value === undefined) {
    return value;
  }
  // NaN sign and payload are engine details, not JSON number semantics
  if (Number.isNaN(value)) {
    return "nan";
  }
  const bytes = Buffer.alloc(8);
  bytes.writeDoubleBE(value);
  return bytes.toString("hex");
}

// encode the generated estimate in its stable public field order
function encode(result) {
  // no source is absence rather than synthetic timetable data
  if (result === null) {
    return null;
  }
  const { estimate } = result;
  return {
    coherenceRewritten: result.coherenceRewritten,
    confidence: estimate.confidence,
    drive: numeric(estimate.driveUpCapacity),
    factors: estimate.factors,
    fullProbability: numeric(estimate.fullProbability),
    fullRisk: estimate.fullRisk,
    nextRolloverDemand: numeric(result.nextRolloverDemand),
    preCoherenceProbability: numeric(result.preCoherenceProbability),
    reserve: numeric(estimate.reservableCapacity),
    routeClass: estimate.routeClass,
    sampleSize: numeric(estimate.sampleSize),
    source: estimate.source,
  };
}

// run a repeatable full-path behavior corpus
async function main() {
  const outputs = new Map();
  // preserve stable case order for the Rust differential
  for (const [name, fixture] of candidates) {
    const result = await run(fixture);
    outputs.set(name, result);
    console.log(`${name};${JSON.stringify(encode(result))}`);
  }
  assert.equal(outputs.get("empty"), null);
  assert.equal(outputs.get("full-placeholder"), null);
  assert.equal(outputs.get("live").estimate.driveUpCapacity, 50);
  assert.equal(outputs.get("empty-weather-hour").estimate.driveUpCapacity, 40);
  assert.equal(
    outputs.get("historical-candidate").estimate.fullProbability,
    0.19
  );
  assert.equal(outputs.get("blended-disruption").estimate.source, "disruption");
  assert.equal(outputs.get("cancelled-passed").coherenceRewritten, false);
  assert.equal(outputs.get("cancelled-passed").estimate.driveUpCapacity, 40);
  assert.ok(outputs.get("cancelled-passed").nextRolloverDemand > 5);
  assert.equal(
    outputs.get("suppressed-historical").estimate.source,
    "historical"
  );
  assert.equal(outputs.get("null-drive-passed").estimate.driveUpCapacity, 0);
  assert.equal(
    outputs.get("null-drive-passed").estimate.reservableCapacity,
    30
  );
  assert.ok(
    Number.isNaN(outputs.get("missing-drive-passed").estimate.driveUpCapacity)
  );
  assert.equal(
    outputs.get("missing-drive-passed").estimate.reservableCapacity,
    30
  );
  assert.equal(outputs.get("null-drive-weather").estimate.driveUpCapacity, 0);
  assert.equal(
    outputs.get("null-drive-weather").estimate.reservableCapacity,
    30
  );
  assert.equal(
    outputs.get("null-drive-historical").estimate.driveUpCapacity,
    0
  );
  assert.equal(
    outputs.get("null-drive-historical").estimate.reservableCapacity,
    26
  );
}

// fail the verifier on source or outcome drift
main().catch((error) => {
  console.error(error);
  process.exitCode = 1;
});
