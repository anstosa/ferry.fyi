"use strict";

const assert = require("node:assert/strict");
const fs = require("node:fs");
const process = require("node:process");
const { compileFunction } = require("node:vm");
const ts = require("typescript");

const OBSERVED_AT = "2026-03-31T23:33:20.000Z";
const CASES = [
  "available-order",
  "empty-ids",
  "no-match",
  "unrelated-absent-speed",
  "unicode",
  "absent-speed",
  "null-speed",
  "nonfinite-heading",
  "null-heading",
  "null-is-at-dock",
  "null-location",
  "not-found",
  "refreshing",
  "warming",
  "source-error",
];

// collect nested source nodes satisfying one exact predicate
function collect(root, predicate) {
  const matches = [];
  // retain source traversal order while walking one parsed authority
  function visit(node) {
    // keep every reviewed match for exact cardinality checks
    if (predicate(node)) {
      matches.push(node);
    }
    ts.forEachChild(node, visit);
  }
  visit(root);
  return matches;
}

// return one exact variable statement by declaration name
function variableStatement(source, name) {
  const declarations = collect(
    source,
    (node) =>
      ts.isVariableDeclaration(node) && node.name.getText(source) === name
  );
  assert.equal(declarations.length, 1, `${name} declaration drifted`);
  const statement = declarations[0].parent.parent;
  assert.ok(
    ts.isVariableStatement(statement),
    `${name} is not a variable statement`
  );
  return statement.getText(source);
}

// compile only reviewed source text without importing the application module
function compileSource(filename, source, exports) {
  const result = ts.transpileModule(
    `${source}\nmodule.exports = { ${exports.join(", ")} };`,
    {
      fileName: filename,
      compilerOptions: {
        module: ts.ModuleKind.CommonJS,
        target: ts.ScriptTarget.ES2022,
      },
      reportDiagnostics: true,
    }
  );
  // reject syntax drift before evaluating extracted source
  if (result.diagnostics?.length) {
    throw new Error(ts.formatDiagnostics(result.diagnostics, "/fixture", "\n"));
  }
  const record = { exports: {} };
  compileFunction(result.outputText, ["module", "exports", "require"], {
    filename,
  })(record, record.exports, (name) => assert.fail(`closed import: ${name}`));
  return record.exports;
}

// extract the exact map branch, public projection, source wrapper and vessel validator
function actualBoundary() {
  const snapshotFilename =
    process.env.PUBLIC_SNAPSHOT_FILE ?? "/fixture/publicSnapshot.ts";
  const snapshot = ts.createSourceFile(
    snapshotFilename,
    fs.readFileSync(snapshotFilename, "utf8"),
    ts.ScriptTarget.ES2022,
    true
  );
  const validationFilename =
    process.env.SSR_VALIDATION_FILE ?? "/fixture/ssrValidation.ts";
  const validation = ts.createSourceFile(
    validationFilename,
    fs.readFileSync(validationFilename, "utf8"),
    ts.ScriptTarget.ES2022,
    true
  );
  const projections = collect(
    snapshot,
    (node) =>
      ts.isVariableDeclaration(node) &&
      node.name.getText(snapshot) === "toPublicSsrVessel" &&
      node.initializer
  );
  assert.equal(projections.length, 1, "public vessel projection drifted");
  const branches = collect(
    snapshot,
    (node) =>
      ts.isIfStatement(node) &&
      node.getText(snapshot).includes("const assignedVesselIds = new Set") &&
      node.expression.getText(snapshot).includes("routeSchedule.status")
  );
  assert.equal(branches.length, 1, "map vessel status branch drifted");
  const transientClasses = collect(
    snapshot,
    (node) =>
      ts.isClassDeclaration(node) &&
      node.name?.text === "PublicSsrTransientFailure"
  );
  assert.equal(transientClasses.length, 1, "transient source error drifted");
  const fromDeclarations = collect(
    snapshot,
    (node) =>
      ts.isVariableDeclaration(node) &&
      node.name.getText(snapshot) === "from" &&
      node.initializer
  );
  assert.equal(fromDeclarations.length, 1, "source wrapper drifted");
  const validatorNames = [
    "hasOwn",
    "object",
    "finite",
    "string",
    "exact",
    "fields",
    "id",
    "point",
    "vessel",
  ];
  const validators = validatorNames
    .map((name) => variableStatement(validation, name))
    .join("\n");
  const projection = `const ${projections[0].name.getText(snapshot)} = ${projections[0].initializer.getText(snapshot)};`;
  const source = `
    ${transientClasses[0].getText(snapshot)}
    ${variableStatement(snapshot, "required")}
    ${projection}
    ${validators}
    const monotonicClock = () => 0;
    const sourceDurationsMs = {};
    const from = ${fromDeclarations[0].initializer.getText(snapshot)};
    const observe = async ({ routeSchedule, services }) => {
      const sources = {};
      const source = (_key, value) => ({
        outcome: "value",
        observedAt: ${JSON.stringify(OBSERVED_AT)},
        sourceUpdatedAt: null,
        value,
      });
      const empty = () => ({
        outcome: "empty",
        observedAt: ${JSON.stringify(OBSERVED_AT)},
        sourceUpdatedAt: null,
        value: [],
      });
      const unavailable = () => ({
        outcome: "authoritatively-unavailable",
        observedAt: ${JSON.stringify(OBSERVED_AT)},
        reason: "source-unavailable",
        sourceUpdatedAt: null,
      });
      const transientlyUnavailable = (reason) => ({
        outcome: "transiently-unavailable",
        observedAt: ${JSON.stringify(OBSERVED_AT)},
        reason,
        sourceUpdatedAt: null,
      });
      ${branches[0].getText(snapshot)}
      const result = sources.vessels;
      if (
        (result.outcome === "value" || result.outcome === "empty") &&
        !result.value.every(vessel)
      ) {
        throw new Error("invalid-vessel");
      }
      return result;
    };
  `;
  return compileSource(snapshotFilename, source, [
    "observe",
    "PublicSsrTransientFailure",
  ]);
}

const { observe, PublicSsrTransientFailure } = actualBoundary();

// construct the source service's complete record with private operational fields
function vessel(id, name, speed) {
  return {
    abbreviation: name,
    gpsDelay: { confidence: "high", delaySeconds: 99 },
    heading: undefined,
    id,
    inMaintenance: false,
    inService: true,
    isAtDock: undefined,
    location: undefined,
    mmsi: 366000001,
    name,
    speed,
    vesselWatchUrl: "https://private.example/vessel",
    yearBuilt: 1972,
  };
}

// build the source Object.values state in actual own-property order
function orderedDirectory() {
  const directory = {};
  directory.B = vessel("B", "B", 0);
  directory.B.heading = 0;
  directory.B.isAtDock = false;
  directory.B.location = { latitude: 47.602, longitude: -122.338 };
  directory["20"] = vessel("20", "twenty", 20);
  directory["2"] = vessel("2", "two", 2);
  directory["01"] = vessel("01", "leading", 1);
  directory["4294967295"] = vessel("4294967295", "sentinel", 15);
  directory["4294967294"] = vessel("4294967294", "max-index", 14);
  return directory;
}

// execute one current TypeScript branch and validator observation
async function runCase(name) {
  let reads = 0;
  let routeSchedule;
  let directory = {};
  let sourceError = false;
  // select the exact current-cache ordering case
  if (name === "available-order") {
    routeSchedule = {
      status: "available",
      schedule: {
        slots: [
          { vessel: { id: "B" } },
          { vessel: { id: "2" } },
          { vessel: { id: "01" } },
          { vessel: { id: "4294967295" } },
          { vessel: { id: "4294967294" } },
        ],
      },
    };
    directory = orderedDirectory();
  } else if (name === "empty-ids") {
    // empty assignments stop before the service read
    routeSchedule = {
      status: "available",
      schedule: { slots: [{ vessel: { id: "" } }, { vessel: { id: "" } }] },
    };
  } else if (name === "no-match") {
    // directory keys never substitute for record value IDs
    routeSchedule = {
      status: "available",
      schedule: { slots: [{ vessel: { id: "wanted" } }] },
    };
    directory = { other: vessel("other", "Other", 1) };
  } else if (name === "unrelated-absent-speed") {
    // filtering happens before validation of incomplete unrelated records
    routeSchedule = {
      status: "available",
      schedule: { slots: [{ vessel: { id: "selected" } }] },
    };
    directory = {
      2: vessel("2", "unrelated", undefined),
      selected: vessel("selected", "selected", 0),
    };
  } else if (name === "unicode") {
    // public strings retain JSON-significant and non-ASCII characters
    routeSchedule = {
      status: "available",
      schedule: { slots: [{ vessel: { id: "u" } }] },
    };
    directory = { u: vessel("u", 'M/V "東京"   é', 12.5) };
  } else if (name === "absent-speed" || name === "null-speed") {
    // both required nullish states fail the exact finite validator
    const id = name === "absent-speed" ? "missing" : "null";
    routeSchedule = {
      status: "available",
      schedule: { slots: [{ vessel: { id } }] },
    };
    directory = {
      [id]: vessel(id, id, name === "absent-speed" ? undefined : null),
    };
  } else if (name === "nonfinite-heading") {
    // a selected nonfinite optional number fails the exact finite validator
    routeSchedule = {
      status: "available",
      schedule: { slots: [{ vessel: { id: "bad" } }] },
    };
    directory = { bad: vessel("bad", "bad", 1) };
    directory.bad.heading = Number.NaN;
  } else if (
    name === "null-heading" ||
    name === "null-is-at-dock" ||
    name === "null-location"
  ) {
    // explicit optional null is copied by projection and rejected by validation
    routeSchedule = {
      status: "available",
      schedule: { slots: [{ vessel: { id: "null-optional" } }] },
    };
    directory = {
      "null-optional": vessel("null-optional", "null-optional", 1),
    };
    // set only the exact null field selected by this case
    if (name === "null-heading") {
      directory["null-optional"].heading = null;
    } else if (name === "null-is-at-dock") {
      directory["null-optional"].isAtDock = null;
    } else {
      directory["null-optional"].location = null;
    }
  } else if (name === "source-error") {
    // the exact source wrapper classifies a rejected service read as transient
    routeSchedule = {
      status: "available",
      schedule: { slots: [{ vessel: { id: "selected" } }] },
    };
    sourceError = true;
  } else {
    // remaining names are exact unavailable schedule statuses
    routeSchedule = { status: name };
  }
  const services = {
    getVessels: async () => {
      reads += 1;
      // reject only the reviewed source-error case
      if (sourceError) {
        throw new Error("private source failure");
      }
      return directory;
    },
  };
  try {
    const result = await observe({ routeSchedule, services });
    const expectedReads = [
      "available-order",
      "no-match",
      "unrelated-absent-speed",
      "unicode",
      "absent-speed",
      "null-speed",
      "nonfinite-heading",
      "null-heading",
      "null-is-at-dock",
      "null-location",
    ].includes(name)
      ? 1
      : 0;
    assert.equal(reads, expectedReads, `${name} source reads`);
    return JSON.stringify(result);
  } catch (error) {
    // source rejection and schema rejection retain distinct production categories
    if (name === "source-error") {
      assert.ok(error instanceof PublicSsrTransientFailure);
      assert.equal(error.source, "vessels");
      assert.equal(reads, 1);
      return "ERROR:source";
    }
    assert.ok(
      [
        "absent-speed",
        "null-speed",
        "nonfinite-heading",
        "null-heading",
        "null-is-at-dock",
        "null-location",
      ].includes(name),
      `unexpected rejection for ${name}`
    );
    assert.equal(error.message, "invalid-vessel");
    assert.equal(reads, 1);
    return "ERROR:invalid-vessel";
  }
}

// emit stable actual observations for the volatile Rust comparison
async function main() {
  // emit every case in the reviewed shared order
  for (const name of CASES) {
    process.stdout.write(`LIVE-SSR\t${name}\t${await runCase(name)}\n`);
  }
}

main().catch((error) => {
  process.stderr.write(`${error.stack ?? error}\n`);
  process.exitCode = 1;
});
