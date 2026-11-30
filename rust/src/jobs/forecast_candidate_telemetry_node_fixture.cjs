// execute the original aggregate candidate telemetry functions over held values
const assert = require("node:assert/strict");
const fs = require("node:fs");
const path = require("node:path");
const { compileFunction } = require("node:vm");
const ts = require("typescript");

const root = path.resolve(__dirname, "../../..");
const filename = path.join(root, "server/lib/forecast.ts");
const parsed = ts.createSourceFile(
  filename,
  fs.readFileSync(filename, "utf8"),
  ts.ScriptTarget.ES2022,
  true
);

// extract one actual top-level variable declaration by exact name
function declaration(name) {
  const matches = parsed.statements
    .filter(ts.isVariableStatement)
    // preserve only original declaration nodes
    .flatMap((statement) => [...statement.declarationList.declarations])
    .filter((item) => item.name.getText(parsed) === name);
  assert.equal(matches.length, 1, name);
  return `const ${matches[0].getText(parsed)};`;
}

const source = [
  declaration("MIN_TELEMETRY_COMPONENT_DELTA"),
  declaration("createForecastTelemetry"),
  declaration("getProbabilityBin"),
  declaration("recordCandidateTelemetry"),
  "return { createForecastTelemetry, recordCandidateTelemetry };",
].join("\n");
const compiled = ts.transpileModule(source, {
  compilerOptions: { target: ts.ScriptTarget.ES2022 },
  reportDiagnostics: true,
});
assert.deepEqual(compiled.diagnostics, []);
const { createForecastTelemetry, recordCandidateTelemetry } = compileFunction(
  compiled.outputText,
  []
)();

// construct only fields consumed from one optional component
function signal(occupiedShareDelta) {
  return { occupiedShareDelta };
}

// construct one held historical adjustment
function historical(occupiedShareDelta, recentRegime, sameDay) {
  return {
    demandShockAdjustment: { occupiedShareDelta, recentRegime, sameDay },
  };
}

// construct one complete result projection consumed by telemetry
function result(coherenceRewritten, before, after) {
  return {
    coherenceRewritten,
    preCoherenceProbability: before,
    estimate: { fullProbability: after },
  };
}

const epsilon = Number.EPSILON;
const cases = [
  ["empty", null, result(false, 0, 0), 100],
  ["coherence-null-after", null, result(true, 0.2, null), 100],
  [
    "negative-zero",
    historical(-0, undefined, undefined),
    result(false, 0.5, 0.8),
    100,
  ],
  [
    "below-material",
    historical(0.018, signal(0.009), signal(0.009)),
    result(false, 0.19999999999999998, 0.49999999999999994),
    100,
  ],
  [
    "material-threshold",
    historical(0.01, signal(0.01), signal(-0.01)),
    result(false, 0.20000000000000004, 0.5000000000000001),
    100,
  ],
  [
    "cap-boundary",
    historical(0.25 + epsilon, signal(0.25 + epsilon), undefined),
    result(false, 0.8, 0.8000000000000002),
    40,
  ],
  [
    "above-cap",
    historical(0.25 + 2 * epsilon, signal(0.25 + 2 * epsilon), undefined),
    result(false, -Infinity, Infinity),
    -0,
  ],
  [
    "nan",
    historical(NaN, signal(NaN), signal(NaN)),
    result(true, NaN, NaN),
    100,
  ],
  [
    "positive-infinity",
    historical(Infinity, signal(Infinity), signal(-Infinity)),
    result(false, Infinity, -Infinity),
    2,
  ],
  [
    "negative-infinity-capacity",
    historical(-Infinity, undefined, signal(0.02)),
    result(false, -0, -0),
    -Infinity,
  ],
];

// preserve binary64 payload and signed zero across runtimes
function number(value) {
  const bytes = Buffer.alloc(8);
  bytes.writeDoubleBE(value);
  return bytes.toString("hex");
}

// encode every telemetry number in declared field order
function encode(value) {
  return [
    value.acceptedAllOpenRows,
    value.appliedRecentRegimeSignals,
    value.appliedSameDaySignals,
    value.appliedSignals,
    value.cappedSignals,
    value.coherenceRewrites,
    value.eligibleRecentRegimeSignals,
    value.eligibleSameDaySignals,
    value.maxAbsoluteSpaces,
    ...value.probabilityAfter,
    ...value.probabilityBefore,
    value.staleAllOpenRows,
    value.suppressedAllOpenRows,
    value.totalAbsoluteSpaces,
  ]
    .map(number)
    .join(";");
}

// execute each input from fresh aggregate state
for (const [name, candidate, output, capacity] of cases) {
  const telemetry = createForecastTelemetry();
  recordCandidateTelemetry(telemetry, candidate, output, capacity);
  console.log(`${name};${encode(telemetry)}`);
}
