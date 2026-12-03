// capture the actual weather/tide context queries without opening providers
const assert = require("node:assert/strict");
const fs = require("node:fs");
const path = require("node:path");
const { compileFunction } = require("node:vm");
const { DateTime } = require("luxon");
const ts = require("typescript");

const root = path.resolve(__dirname, "../../..");

// parse the original TypeScript without importing effectful model modules
function declarations(relative, names) {
  const file = path.join(root, relative);
  const source = ts.createSourceFile(
    file,
    fs.readFileSync(file, "utf8"),
    ts.ScriptTarget.ES2022,
    true
  );
  const byName = new Map();
  // pick the exact declaration even if it is inside updateEstimates
  function visit(node) {
    // only explicitly selected variables enter the isolated oracle
    if (ts.isVariableDeclaration(node) && ts.isIdentifier(node.name)) {
      const name = node.name.text;
      // a second definition would make the extraction ambiguous
      if (names.includes(name)) {
        assert.ok(!byName.has(name), name);
        byName.set(name, node.getText(source));
      }
    }
    ts.forEachChild(node, visit);
  }
  visit(source);
  assert.equal(byName.size, names.length);
  return names.map((name) => `const ${byName.get(name)};`);
}

const source = [
  ...declarations("server/lib/weather/capacityAdjustment.ts", [
    "MAX_WEATHER_FORECAST_AGE_HOURS",
    "mapAdjustmentRule",
    "mapForecastWeather",
    "createWeatherAdjustmentContext",
  ]),
  ...declarations("server/lib/tides/context.ts", [
    "mapForecastTide",
    "createTideForecastContext",
  ]),
  "const selectTerminals = (schedule) => {",
  ...declarations("server/lib/forecast.ts", ["tideTerminalIds"]),
  "return tideTerminalIds; };",
  "return { createWeatherAdjustmentContext, createTideForecastContext, selectTerminals };",
].join("\n");
const compiled = ts.transpileModule(source, {
  compilerOptions: { target: ts.ScriptTarget.ES2022 },
  reportDiagnostics: true,
});
assert.deepEqual(compiled.diagnostics, []);

// preserve exact binary64 and NaN in one query value
function bits(value) {
  // NaNs form one JavaScript Set key irrespective of payload
  if (Number.isNaN(value)) {
    return "nan";
  }
  const bytes = Buffer.alloc(8);
  bytes.writeDoubleBE(value);
  return bytes.toString("hex");
}

// preserve the Set iteration order in the query membership protocol
function hours(values) {
  return values.map(bits).join(",");
}

const Op = { in: Symbol("in"), gte: Symbol("gte") };
const trace = [];
let releaseForecasts;
const WeatherForecast = {
  // leave the first weather read unsettled until the rules query has started
  findAll({ where }) {
    trace.push(
      `weather;${where.terminalId};${bits(where.fetchedAt[Op.gte])};${hours(where.forecastFor[Op.in])}`
    );
    return new Promise((resolve) => {
      releaseForecasts = resolve;
    });
  },
};
const WeatherCapacityAdjustment = {
  // settle both weather sources only after the second original query opens
  async findAll({ where }) {
    assert.equal(typeof releaseForecasts, "function");
    trace.push(`rules;${where.departureId};${where.arrivalId}`);
    releaseForecasts([]);
    return [];
  },
};
const TideForecast = {
  // record the exact held tide query shape without returning any external data
  async findAll({ where }) {
    trace.push(`tide;${where.terminalId};${hours(where.forecastFor[Op.in])}`);
    return [];
  },
};
const dependencies = {
  Op,
  WeatherForecast,
  WeatherCapacityAdjustment,
  TideForecast,
};
const oracle = compileFunction(
  compiled.outputText,
  Object.keys(dependencies)
)(...Object.values(dependencies));

const schedule = {
  terminalId: "11",
  mateId: "17",
  slots: ["17", "11", "9", "17", "11"].map((mateId) => ({ mateId })),
};
const slotTimes = [-0, 3600.5, NaN, 0, NaN].map((value) => ({
  // hours are held inputs so the fixture can exercise Set equality exactly
  startOf: (unit) => {
    assert.equal(unit, "hour");
    return { toSeconds: () => value };
  },
}));

// run the original contexts in the original schedule order
async function main() {
  const now = DateTime.fromMillis(1772978400125, {
    zone: "America/Los_Angeles",
  });
  await oracle.createWeatherAdjustmentContext({
    now,
    schedule,
    slotTimes,
    terminal: { id: "11" },
  });
  // original updateEstimates awaits each terminal's context before the next
  for (const terminalId of oracle.selectTerminals(schedule)) {
    await oracle.createTideForecastContext({ slotTimes, terminalId });
  }
  assert.equal(trace.length, 5);
  console.log(trace.join("\n"));
}

// fail closed on extraction or invocation drift
main().catch((error) => {
  console.error(error);
  process.exitCode = 1;
});
