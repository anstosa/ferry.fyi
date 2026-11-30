// replay the actual forecast and weather promise groups without importing database code
const assert = require("node:assert/strict");
const fs = require("node:fs");
const path = require("node:path");
const { compileFunction } = require("node:vm");
const ts = require("typescript");

// parse a source module without evaluating its database imports
function parse(relativePath) {
  const file = path.resolve(__dirname, "../../../server/lib", relativePath);
  return ts.createSourceFile(
    file,
    fs.readFileSync(file, "utf8"),
    ts.ScriptTarget.ES2022,
    true
  );
}

const tree = parse("forecast.ts");

// select one original top-level initializer by exact name
function declaration(name, sourceTree = tree) {
  const declarations = sourceTree.statements
    .filter(ts.isVariableStatement)
    .flatMap((statement) => [...statement.declarationList.declarations]);
  const selected = declarations.filter(
    (node) => node.name.getText(sourceTree) === name
  );
  assert.equal(selected.length, 1, name);
  return selected[0];
}

const groups = [];

// locate the original outer group rather than reconstructing its promise topology
function visit(node) {
  // only this destructured result identifies the original estimator group
  if (
    ts.isVariableDeclaration(node) &&
    node.name.getText(tree) === "[crossings, historicalRecordSummary]"
  ) {
    groups.push(node.getText(tree));
  }
  ts.forEachChild(node, visit);
}
visit(declaration("updateEstimates").initializer);
assert.equal(groups.length, 1);
const source = [
  "HISTORY_YEAR_SECONDS",
  "getHistoricalRecordSummaryFromRange",
  "findHistoricalRecordSummary",
].map((name) => `const ${declaration(name).getText(tree)};`);
source.push(`return async (crossingWhere, startTime) => {
  const ${groups[0]};
  return [crossings, historicalRecordSummary];
};`);
const compiled = ts.transpileModule(source.join("\n"), {
  compilerOptions: { target: ts.ScriptTarget.ES2022 },
  reportDiagnostics: true,
});
assert.deepEqual(compiled.diagnostics, []);
const loadGroup = compileFunction(compiled.outputText, ["Crossing", "Op"]);

const weatherTree = parse("weather/capacityAdjustment.ts");
const weatherSource = [
  "MAX_WEATHER_FORECAST_AGE_HOURS",
  "createWeatherAdjustmentContext",
].map(
  (name) => `const ${declaration(name, weatherTree).getText(weatherTree)};`
);
weatherSource.push("return createWeatherAdjustmentContext;");
const weatherCompiled = ts.transpileModule(weatherSource.join("\n"), {
  compilerOptions: { target: ts.ScriptTarget.ES2022 },
  reportDiagnostics: true,
});
assert.deepEqual(weatherCompiled.diagnostics, []);
const loadWeather = compileFunction(weatherCompiled.outputText, [
  "WeatherForecast",
  "WeatherCapacityAdjustment",
  "Op",
]);

// allocate one genuine deferred Promise for each independent model call
function deferred() {
  let reject;
  const promise = new Promise((_, rejectPromise) => {
    reject = rejectPromise;
  });
  return { promise, reject };
}

// separate array items are distinct source event-loop deliveries
async function replay(name, keys, startGroup, deliveries) {
  const requests = Object.fromEntries(keys.map((key) => [key, deferred()]));
  const starts = [];
  // record genuine invocation order independently from settlement order
  function start(key) {
    starts.push(key);
    return requests[key].promise;
  }
  const result = startGroup(start).catch((error) => error.message);
  assert.deepEqual(starts, keys);
  // drain the native reaction queue between separately visible settlements
  for (const delivery of deliveries) {
    // reject every operation in this delivery before the source awaits resume
    for (const key of delivery) {
      requests[key].reject(new Error(key));
    }
    await new Promise(setImmediate);
  }
  console.log(`${name};${await result}`);
}

// compare direct and nested failures both within and across delivery turns
async function main() {
  const history = ["crossings", "count", "minimum", "maximum"];
  // invoke the actual nested group with inert source-model methods
  const startHistory = (start) =>
    loadGroup(
      {
        findAll: () => start("crossings"),
        count: () => start("count"),
        min: () => start("minimum"),
        max: () => start("maximum"),
      },
      { gte: Symbol("gte") }
    )({ departureId: "5", arrivalId: "14" }, 0);
  await replay("same-count-crossings", history, startHistory, [
    ["count", "crossings"],
  ]);
  await replay("separate-count-crossings", history, startHistory, [
    ["count"],
    ["crossings"],
  ]);
  await replay("same-maximum-minimum", history, startHistory, [
    ["maximum", "minimum"],
  ]);
  const weather = ["forecast", "rules"];
  const heldTime = { toSeconds: () => 0 };
  // invoke the original flat group without exercising successful weather processing
  const startWeather = (start) =>
    loadWeather(
      { findAll: () => start("forecast") },
      { findAll: () => start("rules") },
      { gte: Symbol("gte"), in: Symbol("in") }
    )({
      now: { minus: () => heldTime },
      schedule: { terminalId: "5", mateId: "14" },
      slotTimes: [{ startOf: () => heldTime }],
      terminal: {},
    });
  await replay("weather-same-rules-forecast", weather, startWeather, [
    ["rules", "forecast"],
  ]);
  await replay("weather-same-forecast-rules", weather, startWeather, [
    ["forecast", "rules"],
  ]);
  await replay("weather-separate-rules-forecast", weather, startWeather, [
    ["rules"],
    ["forecast"],
  ]);
}
main().catch((error) => {
  console.error(error);
  process.exitCode = 1;
});
