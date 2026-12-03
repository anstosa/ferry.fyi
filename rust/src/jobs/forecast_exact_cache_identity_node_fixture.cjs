// execute the actual forecast-only snapshot functions over identity edge cases
const assert = require("node:assert/strict");
const fs = require("node:fs");
const path = require("node:path");
const { compileFunction } = require("node:vm");
const ts = require("typescript");

const root = path.resolve(__dirname, "../../..");
const sourcePath = path.join(root, "server/lib/forecastIsolation.ts");

// extract exact top-level declarations without loading worker or model modules
function extract(names) {
  const source = ts.createSourceFile(
    sourcePath,
    fs.readFileSync(sourcePath, "utf8"),
    ts.ScriptTarget.ES2022,
    true
  );
  const declarations = source.statements
    .filter(ts.isVariableStatement)
    // only original top-level variables may satisfy the requested names
    .flatMap((statement) => [...statement.declarationList.declarations]);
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
    ...extract(["createForecastSnapshots", "applyForecastSnapshots"]),
    "return { createForecastSnapshots, applyForecastSnapshots };",
  ].join("\n"),
  {
    compilerOptions: { target: ts.ScriptTarget.ES2022 },
    reportDiagnostics: true,
  }
);
assert.deepEqual(compiled.diagnostics, []);
const { createForecastSnapshots, applyForecastSnapshots } = compileFunction(
  compiled.outputText,
  []
)();

const omitted = Symbol("omitted");

// preserve omitted, null and every Number identity in a stable token
function number(value) {
  // undefined and null are distinct strict-equality primitives
  if (value === undefined) return "u";
  if (value === null) return "n";
  if (Number.isNaN(value)) return "nan";
  if (value === Infinity) return "+inf";
  if (value === -Infinity) return "-inf";
  if (Object.is(value, -0)) return "-z";
  if (Object.is(value, 0)) return "+z";
  const bytes = Buffer.alloc(8);
  bytes.writeDoubleBE(value);
  return bytes.toString("hex");
}

// create the three forecast-owned values with one shared numeric marker
function fields(marker) {
  // undefined represents an absent forecast-owned property
  if (marker === undefined) return {};
  return {
    estimate: { driveUpCapacity: marker },
    tide: { waterLevelM: marker },
    weather: { temperatureC: marker },
  };
}

// create one live slot with an unrelated sentinel that must never change
function slot(time, marker) {
  return { time, unrelated: "keep", ...fields(marker) };
}

// create a schedule while retaining true property omission
function schedule(key, revision, slots) {
  const value = { key, slots, unrelated: "schedule-keep" };
  // omission must remain distinguishable from an explicit null
  if (revision !== omitted) value.sourceUpdatedAt = revision;
  return value;
}

// create a snapshot while retaining true property omission
function snapshot(key, revision, slots) {
  const value = { key, slots };
  // omission must remain distinguishable from an explicit null
  if (revision !== omitted) value.sourceUpdatedAt = revision;
  return value;
}

// encode all mutable and unrelated fields after one application
function encodeSchedule(value) {
  return [
    value.key,
    number(value.sourceUpdatedAt),
    value.unrelated,
    ...value.slots.map((entry) =>
      [
        number(entry.time),
        number(entry.estimate?.driveUpCapacity),
        number(entry.tide?.waterLevelM),
        number(entry.weather?.temperatureC),
        entry.unrelated,
      ].join(",")
    ),
  ].join(";");
}

// run one merge fixture and print its complete resulting live schedule
function applyCase(name, live, snapshots) {
  applyForecastSnapshots([live], snapshots);
  console.log(`${name};${encodeSchedule(live)}`);
}

console.log("forecast exact cache identity begin");
// capture must retain source order, exact revision shape and optional fields
for (const captured of createForecastSnapshots([
  schedule("capture-u", omitted, [slot(NaN, 1)]),
  schedule("capture-n", null, [slot(-0, undefined)]),
  schedule("capture-z", -0, [slot(Infinity, 3)]),
])) {
  console.log(
    `capture;${encodeSchedule({ ...captured, unrelated: "snapshot", slots: captured.slots.map((entry) => ({ ...entry, unrelated: "slot" })) })}`
  );
}

applyCase("matching", schedule("route", 12, [slot(100, 1), slot(200, 2)]), [
  snapshot("route", 12, [slot(100, 9)]),
]);
applyCase("undefined-null", schedule("route", omitted, [slot(100, 1)]), [
  snapshot("route", null, [slot(100, 9)]),
]);
applyCase("null-clear", schedule("route", null, [slot(100, 1)]), [
  snapshot("route", null, [slot(100, undefined)]),
]);
applyCase("nan-revision", schedule("route", NaN, [slot(100, 1)]), [
  snapshot("route", NaN, [slot(100, 9)]),
]);
applyCase("signed-zero", schedule("route", 0, [slot(-0, 1)]), [
  snapshot("route", -0, [slot(0, 9)]),
]);
applyCase("nan-time-last-duplicates", schedule("route", null, [slot(NaN, 1)]), [
  snapshot("route", null, [slot(NaN, 5)]),
  snapshot("route", null, [slot(NaN, 8), slot(NaN, 9)]),
]);
applyCase("infinity", schedule("route", Infinity, [slot(-Infinity, 1)]), [
  snapshot("route", Infinity, [slot(-Infinity, 9)]),
]);
applyCase("last-schedule-mismatch", schedule("route", 4, [slot(100, 1)]), [
  snapshot("route", 4, [slot(100, 8)]),
  snapshot("route", 5, [slot(100, 9)]),
]);
applyCase("missing", schedule("route", 4, [slot(100, 1)]), [
  snapshot("other", 4, [slot(100, 9)]),
]);
console.log("forecast exact cache identity end");
