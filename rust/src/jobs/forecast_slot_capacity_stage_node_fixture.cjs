// harvest the actual blend through rollover prefix inside buildSlotForecast
const assert = require("node:assert/strict");
const fs = require("node:fs");
const path = require("node:path");
const { compileFunction } = require("node:vm");
const { DateTime } = require("luxon");
const ts = require("typescript");

const root = path.resolve(__dirname, "../../..");
const now = 1_775_000_000_000;
const slotTime = now + 3_600_000;

// resolve exact actual declarations without loading the server
function extract(relative, names) {
  const filename = path.join(root, relative);
  const tree = ts.createSourceFile(
    filename,
    fs.readFileSync(filename, "utf8"),
    ts.ScriptTarget.ES2022,
    true
  );
  const vars = tree.statements
    .filter(ts.isVariableStatement)
    // inspect actual top-level declarations
    .flatMap((declaration) => [...declaration.declarationList.declarations]);
  // capture only the declared fixture dependencies
  return names.map((name) => {
    // match exact source declaration spelling
    const selected = vars.filter((value) => value.name.getText(tree) === name);
    assert.equal(selected.length, 1, name);
    return {
      value: selected[0],
      text: `const ${selected[0].getText(tree)};`,
      tree,
    };
  });
}

const pieces = extract("server/lib/forecast.ts", [
  "buildSlotForecast",
  "blendCapacity",
  "getLiveWeight",
  "constrainCapacityPair",
  "addCancelledRolloverDemand",
  "CAPACITY_REPORT_STALE_SECONDS",
  "LEGACY_EARLY_PLACEHOLDER_CAPACITY_HOURS",
  "getAvailableCapacity",
  "hasStaleCapacityReport",
  "shouldClassifyFullLiveCapacity",
  "isUninformativeFullLiveCapacityLegacy",
  "isUninformativeFullLiveCapacityStateful",
  "selectUninformativeFullLiveCapacityClassifier",
]);
const [{ value, tree }] = pieces;
const block = value.initializer.body;
assert.ok(ts.isBlock(block));
const end = block.statements.findIndex(
  // the next phase creates the fully labeled estimate
  (statement) =>
    statement.getText(tree).startsWith("let estimate: CrossingEstimate =")
);
assert.ok(end > 0);
const prefix = block.statements
  .slice(0, end)
  // preserve exact original statement order and logic
  .map((statement) => statement.getText(tree))
  .join("\n");
assert.match(prefix, /return null/);
assert.match(prefix, /await getWeatherAdjustedCapacity/);

const source =
  [
    ...extract("shared/lib/math.ts", ["round", "constrain"]),
    ...pieces.slice(1),
    // emit the exact supporting declarations
  ]
    .map(({ text }) => text)
    .join("\n") +
  `
return async ({ history, live, suppressed, passed, demand, weather, gate = "off" }) => {
  const trace = [];
  const historical = history;
  const slot = { crossing: live, hasPassed: passed };
  const forecastCrossing = suppressed ? undefined : live;
  const slotTime = DateTime.fromMillis(slotEpoch, { zone: "utc" });
  const now = DateTime.fromMillis(nowEpoch, { zone: "utc" });
  const totalCapacity = 100;
  const capacityGate = gate;
  const rolloverDemand = demand;
  const weatherAdjustmentContext = {};
  const terminal = null;
  // capture the normal weather request before simplifying its held result
  const getWeatherAdjustedCapacity = async request => {
    trace.push(request);
    // preserve the original rejected promise without a replacement estimate
    if (typeof weather === "string") throw new Error(weather);
    return weather;
  };
  try {
${prefix.replace("return null;", "return { trace, output: null };")}
    return { trace, output: { blended, adjusted, constrained, rolloverAdjusted, nextRolloverDemand } };
  } catch (error) {
    return { trace, error: error.message };
  }
};`;
const compiled = ts.transpileModule(source, {
  compilerOptions: { target: ts.ScriptTarget.ES2022 },
  reportDiagnostics: true,
});
assert.deepEqual(compiled.diagnostics, []);
const run = compileFunction(compiled.outputText, [
  "assert",
  "DateTime",
  "nowEpoch",
  "slotEpoch",
])(assert, DateTime, now, slotTime);

// encode the original binary64 fields without decimal rounding
function num(value) {
  const bytes = Buffer.alloc(8);
  bytes.writeDoubleBE(value);
  return bytes.toString("hex");
}

// encode one exact nullable capacity pair
function token(pair) {
  return `${num(pair.driveUpCapacity)},${pair.reservableCapacity == null ? "null" : num(pair.reservableCapacity)}`;
}

// construct one held capacity pair shared by both projections
function pair(driveUpCapacity, reservableCapacity) {
  return { driveUpCapacity, reservableCapacity };
}

// run the shared case inventory under the actual source prefix
async function main() {
  const normal = pair(60, 30);
  const history = pair(65, 20);
  const cases = [
    ["empty", { demand: 10, weather: pair(1, null) }],
    [
      "placeholder",
      {
        live: pair(60, 40),
        gate: "on",
        demand: 10,
        weather: "weather not eligible",
      },
    ],
    ["live", { live: normal, demand: 20.5, weather: pair(55, 12) }],
    [
      "suppressed",
      {
        live: pair(22, null),
        history,
        suppressed: true,
        demand: 35,
        weather: pair(80, 30),
      },
    ],
    [
      "cancelled",
      {
        live: { ...pair(20, 7), isCancelled: true },
        passed: true,
        demand: 10,
        weather: "weather not eligible",
      },
    ],
    ["blended", { live: normal, history, demand: 0, weather: pair(90, 80) }],
    [
      "signed",
      {
        live: pair(-0, 0),
        history,
        suppressed: true,
        passed: true,
        demand: -0,
        weather: "weather not eligible",
      },
    ],
    [
      "weather-failure",
      { live: normal, demand: 10, weather: "weather fixture unavailable" },
    ],
  ];
  // preserve fixture order across both implementations
  for (const [name, fixture] of cases) {
    const { output, trace, error } = await run(fixture);
    const body = error
      ? `error:${error}`
      : output === null
        ? "none"
        : `blend=${token(output.blended)};adjusted=${token(output.adjusted)};constrained=${token(output.constrained)};rolled=${token(output.rolloverAdjusted)};next=${num(output.nextRolloverDemand)}`;
    // retain the actual requested clock and capacity ceilings
    const calls = trace.map(({ capacity, liveCapacity, slotTime: clock }) =>
      [
        token(capacity),
        num(liveCapacity.driveUpCapacity),
        num(liveCapacity.reservableCapacity),
        num(clock.toMillis()),
      ].join(",")
    );
    console.log(`${name};${body};weather=${calls.join("|")}`);
  }
}

// fail the process on scope or parity drift
main().catch((error) => {
  console.error(error);
  process.exitCode = 1;
});
