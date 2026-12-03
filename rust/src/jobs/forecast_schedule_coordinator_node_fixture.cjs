// execute original updateEstimates and buildSlotForecast with held observations
const assert = require("node:assert/strict");
const fs = require("node:fs");
const path = require("node:path");
const { compileFunction } = require("node:vm");
const { DateTime, Settings } = require("luxon");
const ts = require("typescript");

const root = path.resolve(__dirname, "../../..");
const now = 1782154800;
const first = now + 3600.25;
const second = now + 7200.5;
const third = now + 10800.75;

// parse only original source or the pinned isolated fixture's static dependency list
function tree(relative) {
  return ts.createSourceFile(
    relative,
    fs.readFileSync(path.join(root, relative), "utf8"),
    ts.ScriptTarget.ES2022,
    true
  );
}

// find an exact top-level variable declaration rather than accepting partial source
function declaration(source, name) {
  const matches = source.statements
    .filter(ts.isVariableStatement)
    .flatMap((statement) => [...statement.declarationList.declarations])
    .filter((item) => item.name.getText(source) === name);
  assert.equal(matches.length, 1, name);
  return matches[0];
}

// retain the actual typed declarations for transplantation without effectful imports
function extract(relative, names) {
  const source = tree(relative);
  return names.map(
    (name) => `const ${declaration(source, name).getText(source)};`
  );
}

// reuse the proven static list of real dependencies without executing its old cases
function extractSlotDependencies() {
  const fixture = tree("rust/src/jobs/forecast_slot_pipeline_node_fixture.cjs");
  const joined = declaration(fixture, "source").initializer;
  assert.ok(ts.isCallExpression(joined));
  const join = joined.expression;
  assert.ok(ts.isPropertyAccessExpression(join));
  assert.equal(join.name.text, "join");
  const list = join.expression;
  assert.ok(ts.isArrayLiteralExpression(list));
  assert.equal(
    list.elements.at(-1).text,
    "return { build: buildSlotForecast, isDisrupted };"
  );
  // require exactly the known extract-call shape for each dependency group
  return list.elements.slice(0, -1).flatMap((spread) => {
    assert.ok(
      ts.isSpreadElement(spread) && ts.isCallExpression(spread.expression)
    );
    const call = spread.expression;
    assert.equal(call.expression.getText(fixture), "extract");
    assert.equal(call.arguments.length, 2);
    const [file, names] = call.arguments;
    assert.ok(ts.isStringLiteral(file) && ts.isArrayLiteralExpression(names));
    return extract(
      file.text,
      names.elements.map((name) => {
        assert.ok(ts.isStringLiteral(name));
        return name.text;
      })
    );
  });
}

const source = [
  ...extractSlotDependencies(),
  ...extract("server/lib/forecastDaypart.ts", ["getForecastDaypart"]),
  ...extract("server/lib/forecast.ts", [
    "ESTIMATE_COMPOSITE_YEARS",
    "getSlotVehicleCapacity",
    "getLowestTideLevel",
    "getSlotTide",
    "getHighTemperatureC",
    "getSlotWeather",
    "createForecastTelemetry",
    "runDemandShockMode",
    "updateEstimates",
  ]),
  ...extract("server/lib/forecastIsolation.ts", ["createForecastSnapshots"]),
  "return { updateEstimates, createForecastSnapshots };",
].join("\n");
const compiled = ts.transpileModule(source, {
  compilerOptions: { target: ts.ScriptTarget.ES2022 },
  reportDiagnostics: true,
});
assert.deepEqual(compiled.diagnostics, []);

// build an original report with the same generated and private fields
function crossing(time, driveUpCapacity, reservableCapacity, isCancelled) {
  return {
    driveUpCapacity,
    reservableCapacity,
    isCancelled,
    departureTime: time,
    totalCapacity: 100,
    capacityReportingStartedAt: now - 7200,
    capacityReportUpdatedAt: now - 1801,
  };
}

// preserve original estimates and weather that the main loop will overwrite selectively
function slot(time, report) {
  return {
    time,
    estimate: { driveUpCapacity: 91, reservableCapacity: 6 },
    weather: { highTemperatureC: 99, temperatureC: 99 },
    crossing: report,
    mateId: "14",
    hasPassed: false,
    vessel: { vehicleCapacity: 130, tallVehicleCapacity: 30 },
  };
}

// construct the ordered fixture including a repeated sailing-time key
const schedule = {
  key: "held-schedule",
  sourceUpdatedAt: now + 0.125,
  terminalId: "5",
  mateId: "14",
  slots: [
    slot(first, crossing(first, 30, 10, true)),
    slot(second, crossing(second, 70, 10, false)),
    slot(third, undefined),
    slot(second, crossing(second, 70, 10, false)),
  ],
};

// hold weather observations returned by the isolated query boundary
function weather(temperatureC) {
  return {
    cloudCoverPercent: null,
    precipitationMm: null,
    temperatureC,
    windGustKmh: null,
    windSpeedKmh: null,
  };
}

// compute an actual Luxon hour from a held fixture clock
function hour(seconds) {
  return DateTime.fromSeconds(seconds).startOf("hour").toSeconds();
}

let yields = 0;
let labels = 0;
Settings.defaultZone = "UTC";
Settings.now = () => now * 1000;
// count label formatting on the original path without replacing Luxon text
const observeLabel = DateTime.prototype.toFormat;
DateTime.prototype.toFormat = function (...args) {
  // other formatting is not a cancellation label
  if (args[0] === "h:mm a") {
    labels += 1;
  }
  return observeLabel.apply(this, args);
};

const terminal = { id: "5" };
const held = {
  DateTime,
  Date: { now: Settings.now },
  getCapacityReportingGate: () => "on",
  getDemandShockMode: () => "off",
  yieldEstimateRefresh: async () => {
    yields += 1;
  },
  isEmpty: (array) => array.length === 0,
  Terminal: {
    getByIndex: (id) => {
      assert.equal(id, "5");
      return terminal;
    },
  },
  Crossing: { findAll: async () => [] },
  Op: { gte: Symbol("gte") },
  findHistoricalRecordSummary: async () => ({
    historyYears: 2,
    totalSailings: 400,
  }),
  findDemandEvents: async () => [17],
  findForecastCalibrations: async () => new Map([["all", { fullBias: 0.9 }]]),
  getHolidayDateMap: async () => new Map(),
  getHistoricalCrossingCandidates: (rows) => {
    assert.deepEqual(rows, []);
    return rows;
  },
  createDemandShockHistoryIndex: () =>
    assert.fail("off must not build a candidate index"),
  getComparableCrossingsFromCandidates: (_time, rows) => {
    assert.deepEqual(rows, []);
    return rows;
  },
  getHistoricalEstimate: (_time, rows) => {
    assert.deepEqual(rows, []);
    return null;
  },
  createWeatherAdjustmentContext: async () => ({
    forecastsByHour: new Map([
      [hour(first), weather(40)],
      [hour(first), weather(8)],
      [hour(second), weather(17)],
    ]),
    adjustmentsByBucket: new Map(),
  }),
  createTideForecastContext: async () => ({ forecastsByHour: new Map() }),
  logger: { info: () => undefined },
  formatLogBlock: () => "",
};
const { updateEstimates, createForecastSnapshots } = compileFunction(
  compiled.outputText,
  Object.keys(held)
)(...Object.values(held));

// retain the exact bits of every compared JavaScript number
function bits(value) {
  // optional projection remains distinguishable from a numeric zero
  if (value === undefined || value === null) {
    return "-";
  }
  const result = Buffer.alloc(8);
  result.writeDoubleBE(value);
  return result.toString("hex");
}

// execute one complete real outer schedule and emit stable pre-cache facts
async function main() {
  await updateEstimates([schedule]);
  const [result] = createForecastSnapshots([schedule]);
  console.log(
    [result.key, bits(result.sourceUpdatedAt), yields, labels].join("\t")
  );
  // retain each source-ordered slot before the cache applies last-row wins
  for (const slot of result.slots) {
    const { estimate } = slot;
    console.log(
      [
        bits(slot.time),
        estimate.source ?? "-",
        bits(estimate.driveUpCapacity),
        bits(estimate.reservableCapacity),
        bits(estimate.fullProbability),
        bits(slot.weather?.temperatureC),
        bits(slot.weather?.highTemperatureC),
        estimate.factors?.find(
          (factor) =>
            factor.label === "High demand due to previous cancellation"
        )?.detail ?? "-",
      ].join("\t")
    );
  }
}

// fail the oracle on any original-source or fixture observation mismatch
main().catch((error) => {
  console.error(error);
  process.exitCode = 1;
});
