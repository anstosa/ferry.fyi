"use strict";

const assert = require("node:assert/strict");
const fs = require("node:fs");
const process = require("node:process");
const { compileFunction } = require("node:vm");
const ts = require("typescript");

const ROOT = process.env.REPO_ROOT ?? "/fixture";
const paths = {
  locations: `${ROOT}/server/lib/terminalLocations.ts`,
  objects: `${ROOT}/shared/lib/objects.ts`,
  publicTerminals: `${ROOT}/server/services/public/terminals.ts`,
  snapshot: `${ROOT}/server/ssr/publicSnapshot.ts`,
  validation: `${ROOT}/shared/lib/ssrValidation.ts`,
};

// collect syntax nodes in source traversal order
function collect(root, predicate) {
  const matches = [];
  // retain every reviewed match from this one parsed authority
  function visit(node) {
    // append only nodes satisfying the exact structural predicate
    if (predicate(node)) {
      matches.push(node);
    }
    ts.forEachChild(node, visit);
  }
  visit(root);
  return matches;
}

// parse one current typescript authority
function parse(filename) {
  return ts.createSourceFile(
    filename,
    fs.readFileSync(filename, "utf8"),
    ts.ScriptTarget.ES2022,
    true
  );
}

// extract one exact variable statement by declaration name
function variable(filename, name) {
  const source = parse(filename);
  const matches = collect(
    source,
    (node) =>
      ts.isVariableStatement(node) &&
      node.declarationList.declarations.some(
        (declaration) => declaration.name.getText(source) === name
      )
  );
  assert.equal(matches.length, 1, `${name} declaration drifted`);
  return matches[0].getText(source);
}

// extract the home Object.values expression without reimplementing its ordering
function homeValuesExpression() {
  const source = parse(paths.snapshot);
  const matches = collect(
    source,
    (node) =>
      ts.isCallExpression(node) &&
      node.expression.getText(source) === "Object.values(all).map" &&
      node.arguments.length === 1 &&
      node.arguments[0].getText(source) === "toTerminalSummary"
  );
  assert.equal(matches.length, 1, "home terminal values expression drifted");
  return matches[0].getText(source);
}

// compile only exact source declarations with closed injected cache reads
function actualBoundary() {
  const validators = [
    "hasOwn",
    "object",
    "finite",
    "string",
    "nullable",
    "exact",
    "fields",
    "id",
    "terminalLocation",
    "terminalSummary",
  ]
    .map((name) => variable(paths.validation, name))
    .join("\n");
  const source = `
    let sourceTerminals;
    let sourceDocks;
    const Terminal = { getAll: async () => sourceTerminals };
    const readPublicDocks = async () => sourceDocks;
    ${variable(paths.objects, "entries")}
    ${variable(paths.locations, "applyTerminalDocks")}
    ${variable(paths.publicTerminals, "getPublicTerminals")}
    ${variable(paths.snapshot, "toTerminalSummary")}
    ${validators}
    const homeValues = (all) => ${homeValuesExpression()};
    const observe = async (terminals, docks) => {
      sourceTerminals = terminals;
      sourceDocks = docks;
      const all = await getPublicTerminals();
      const values = homeValues(all);
      return values.every(terminalSummary) ? JSON.stringify(values) : "REJECT";
    };
    module.exports = { observe };
  `;
  const compiled = ts.transpileModule(source, {
    fileName: paths.snapshot,
    compilerOptions: {
      module: ts.ModuleKind.CommonJS,
      target: ts.ScriptTarget.ES2022,
    },
    reportDiagnostics: true,
  });
  // reject syntax drift before evaluating extracted source
  if (compiled.diagnostics?.length) {
    throw new Error(ts.formatDiagnostics(compiled.diagnostics, ROOT, "\n"));
  }
  const record = { exports: {} };
  compileFunction(compiled.outputText, ["module", "exports", "require"], {
    filename: paths.snapshot,
  })(record, record.exports, (name) =>
    assert.fail(`closed source import: ${name}`)
  );
  return record.exports;
}

const { observe } = actualBoundary();

// build a complete serialized model with private fields outside the summary allow-list
function terminal(id, name, latitude, longitude) {
  const value = {
    abbreviation: `A${id}`,
    bulletins: [{ bodyHTML: "private bulletin" }],
    cameras: [{ id: "private camera" }],
    hasElevator: true,
    hasFood: true,
    hasOverheadLoading: true,
    hasRestroom: true,
    hasWaitingRoom: true,
    id,
    info: { ada: "private ada", parking: "private parking" },
    location: {
      address: {
        city: id === "B" ? 'City "B"\n東京' : null,
        line1: `Line ${id}`,
        line2: undefined,
        state: null,
        zip: "",
      },
      latitude,
      link: id === "B" ? "" : id === "01" ? null : undefined,
      longitude,
    },
    mates: [{ id: "private mate" }],
    name,
    popularity: 100,
    routes: { private: true },
    terminalUrl: "https://private.example/terminal",
    vesselWatchUrl: "https://private.example/vessel",
    waitTimes: [{ description: "private wait" }],
  };
  // model serialization returns the complete public terminal before dock overlay
  Object.defineProperty(value, "serialize", {
    value: () => value,
  });
  return value;
}

// build cache insertion order separately from ecmascript own-key enumeration order
function orderedDirectory() {
  const directory = {};
  // assignment order is authoritative only for non-index property names
  for (const [id, latitude] of [
    ["B", 47.1],
    ["20", 47.2],
    ["2", 47.3],
    ["01", 47.4],
    ["4294967295", 47.5],
    ["4294967294", 47.6],
  ]) {
    directory[id] = terminal(
      id,
      `Name ${id}`,
      latitude,
      -122.0 - latitude / 100.0
    );
  }
  return directory;
}

// execute one exact current source case
async function runCase(name) {
  // retain the complete ordering and dock-overlay observation
  if (name === "available-order") {
    return observe(orderedDirectory(), {
      B: { latitude: 47.98, longitude: -122.35 },
    });
  }
  // retain nullish normalization while proving private fields are omitted
  if (name === "nullish-private") {
    return observe({ B: terminal("B", "Nullish", 47.9, -122.3) }, {});
  }
  // a validated dock replaces both invalid provider coordinates
  if (name === "dock-rescues-invalid") {
    return observe(
      { rescue: terminal("rescue", "Rescue", null, undefined) },
      { rescue: { latitude: 47.8, longitude: -122.4 } }
    );
  }
  // required absent latitude fails the current terminal-summary validator
  if (name === "absent-latitude") {
    const value = terminal("invalid", "Invalid", 47.9, -122.3);
    delete value.location.latitude;
    return observe({ invalid: value }, {});
  }
  // required null longitude fails the current terminal-summary validator
  if (name === "null-longitude") {
    return observe({ invalid: terminal("invalid", "Invalid", 47.9, null) }, {});
  }
  // nonfinite provider latitude fails the current terminal-summary validator
  if (name === "nonfinite-latitude") {
    return observe(
      { invalid: terminal("invalid", "Invalid", Number.NaN, -122.3) },
      {}
    );
  }
  // nonfinite dock latitude also fails after the actual overlay
  if (name === "nonfinite-dock") {
    return observe(
      { dock: terminal("dock", "Dock", 47.9, -122.3) },
      { dock: { latitude: Number.POSITIVE_INFINITY, longitude: -122.4 } }
    );
  }
  // an empty cache remains a valid empty home source value
  if (name === "empty") {
    return observe({}, {});
  }
  assert.fail(`unknown case: ${name}`);
}

const CASES = [
  "available-order",
  "nullish-private",
  "dock-rescues-invalid",
  "absent-latitude",
  "null-longitude",
  "nonfinite-latitude",
  "nonfinite-dock",
  "empty",
];

// expose deterministic case names and source observations
async function main() {
  // list cases without evaluating the source boundary
  if (process.argv[2] === "--inputs") {
    process.stdout.write(`${CASES.join("\n")}\n`);
    return;
  }
  assert.equal(process.argv[2], "--observe", "expected --inputs or --observe");
  // emit source cases in the exact declared order
  for (const name of CASES) {
    process.stdout.write(
      `LIVE_HOME_DIRECTORY\t${name}\t${await runCase(name)}\n`
    );
  }
}

main().catch((error) => {
  process.stderr.write(`${error.stack ?? error}\n`);
  process.exitCode = 1;
});
