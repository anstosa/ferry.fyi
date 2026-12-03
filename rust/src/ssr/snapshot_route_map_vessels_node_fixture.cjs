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
  "not-found",
  "refreshing",
  "warming",
  "unicode",
  "directory-error",
];

// collect each nested AST node satisfying one predicate
function collect(root, predicate) {
  const matches = [];
  // preserve source traversal order while inspecting the loader-local branch
  function visit(node) {
    // retain only reviewed boundary nodes
    if (predicate(node)) {
      matches.push(node);
    }
    ts.forEachChild(node, visit);
  }
  visit(root);
  return matches;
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
  // reject syntax diagnostics before executing extracted source
  if (result.diagnostics?.length) {
    throw new Error(ts.formatDiagnostics(result.diagnostics, "/fixture", "\n"));
  }
  const record = { exports: {} };
  compileFunction(result.outputText, ["module", "exports", "require"], {
    filename,
  })(record, record.exports, (name) => assert.fail(`closed import: ${name}`));
  return record.exports;
}

// extract the exact public vessel projection and map status branch
function actualBoundary() {
  const filename =
    process.env.PUBLIC_SNAPSHOT_FILE ?? "/fixture/publicSnapshot.ts";
  const text = fs.readFileSync(filename, "utf8");
  const parsed = ts.createSourceFile(
    filename,
    text,
    ts.ScriptTarget.ES2022,
    true
  );
  const contractFilename =
    process.env.SSR_CONTRACT_FILE ?? "/fixture/ssr.ts";
  const contract = ts.createSourceFile(
    contractFilename,
    fs.readFileSync(contractFilename, "utf8"),
    ts.ScriptTarget.ES2022,
    true
  );
  const publicVessel = collect(
    contract,
    (node) =>
      ts.isTypeAliasDeclaration(node) && node.name.text === "PublicSsrVessel"
  );
  assert.equal(publicVessel.length, 1, "public vessel contract drifted");
  const vesselFields = collect(
    publicVessel[0].type,
    (node) => ts.isLiteralTypeNode(node) && ts.isStringLiteral(node.literal)
  )
    .map((node) => node.literal.text)
    .sort();
  assert.deepEqual(vesselFields, [
    "abbreviation",
    "heading",
    "id",
    "inMaintenance",
    "inService",
    "isAtDock",
    "location",
    "name",
    "speed",
  ]);
  const scheduleFilename =
    process.env.SCHEDULE_SERVICE_FILE ?? "/fixture/schedules.ts";
  const schedule = ts.createSourceFile(
    scheduleFilename,
    fs.readFileSync(scheduleFilename, "utf8"),
    ts.ScriptTarget.ES2022,
    true
  );
  const scheduleResult = collect(
    schedule,
    (node) =>
      ts.isTypeAliasDeclaration(node) && node.name.text === "PublicScheduleResult"
  );
  assert.equal(scheduleResult.length, 1, "schedule status contract drifted");
  const statuses = collect(
    scheduleResult[0].type,
    (node) =>
      ts.isLiteralTypeNode(node) && ts.isStringLiteral(node.literal)
  )
    .map((node) => node.literal.text)
    .sort();
  assert.deepEqual(statuses, ["available", "not-found", "refreshing", "warming"]);
  const projections = collect(
    parsed,
    (node) =>
      ts.isVariableDeclaration(node) &&
      node.name.getText(parsed) === "toPublicSsrVessel" &&
      node.initializer
  );
  assert.equal(projections.length, 1, "public vessel projection drifted");
  const branches = collect(
    parsed,
    (node) =>
      ts.isIfStatement(node) &&
      node.getText(parsed).includes("const assignedVesselIds = new Set") &&
      node.expression.getText(parsed).includes("routeSchedule.status")
  );
  assert.equal(branches.length, 1, "map vessel status branch drifted");
  const projection = `const ${projections[0].name.getText(parsed)} = ${projections[0].initializer.getText(parsed)};`;
  const branch = branches[0].getText(parsed);
  const source = `
    ${projection}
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
      const from = async (_key, operation) => operation();
      ${branch}
      return sources.vessels;
    };
  `;
  return compileSource(filename, source, ["observe"]).observe;
}

const observe = actualBoundary();

// construct one complete operational record with intentionally private extras
function vessel(id, name) {
  return {
    abbreviation: name,
    gpsDelay: { confidence: "high", delaySeconds: 99 },
    heading: undefined,
    id,
    inMaintenance: false,
    inService: true,
    isAtDock: undefined,
    location: undefined,
    name,
    speed: 12.5,
    yearBuilt: 1972,
  };
}

// build the final enumerable own-property state returned by the vessel service
function orderedDirectory() {
  const prototype = { inherited: vessel("assigned", "inherited") };
  const directory = Object.create(prototype);
  directory.B = vessel("assigned", "B");
  directory.B.heading = 0;
  directory.B.isAtDock = false;
  directory.B.location = { latitude: 47.602, longitude: -122.338 };
  directory["20"] = vessel("other", "twenty");
  directory["2"] = vessel("assigned", "two");
  directory["01"] = vessel("assigned", "leading");
  directory["4294967295"] = vessel("assigned", "sentinel");
  directory["4294967294"] = vessel("assigned", "max-index");
  Object.defineProperty(directory, "non-enumerable", {
    enumerable: false,
    value: vessel("assigned", "hidden"),
  });
  return directory;
}

// execute one actual TypeScript branch case and retain its read count
async function runCase(name) {
  let reads = 0;
  let routeSchedule;
  let directory = {};
  let directoryError = false;
  // exercise integer-key ordering, duplicate IDs and optional live state
  if (name === "available-order") {
    routeSchedule = {
      status: "available",
      schedule: {
        slots: [
          { vessel: { id: "assigned" } },
          { vessel: { id: "assigned" } },
          { vessel: { id: "" } },
        ],
      },
    };
    directory = orderedDirectory();
  // empty strings are filtered before the directory read
  } else if (name === "empty-ids") {
    routeSchedule = {
      status: "available",
      schedule: { slots: [{ vessel: { id: "" } }, { vessel: { id: "" } }] },
    };
  // directory keys do not select a value with a different record ID
  } else if (name === "no-match") {
    routeSchedule = {
      status: "available",
      schedule: { slots: [{ vessel: { id: "wanted" } }] },
    };
    directory = { wanted: vessel("other", "Other") };
  // preserve Unicode and JSON-significant public strings
  } else if (name === "unicode") {
    routeSchedule = {
      status: "available",
      schedule: { slots: [{ vessel: { id: "u" } }] },
    };
    directory = {
      "inherited-is-not-input": vessel("u", 'M/V "東京"   é'),
    };
  // a source failure must propagate instead of becoming empty
  } else if (name === "directory-error") {
    routeSchedule = {
      status: "available",
      schedule: { slots: [{ vessel: { id: "wanted" } }] },
    };
    directoryError = true;
  // the remaining case names are exact unavailable statuses
  } else {
    routeSchedule = { status: name };
  }
  const services = {
    getVessels: async () => {
      reads += 1;
      // surface the source error after recording the one attempted read
      if (directoryError) {
        throw new Error("directory");
      }
      return directory;
    },
  };
  try {
    const result = await observe({ routeSchedule, services });
    const expectedReads =
      name === "available-order" || name === "no-match" || name === "unicode"
        ? 1
        : 0;
    assert.equal(reads, expectedReads, `${name} directory reads`);
    return JSON.stringify(result);
  } catch (error) {
    assert.equal(name, "directory-error");
    assert.equal(error.message, "directory");
    assert.equal(reads, 1);
    return "ERROR:directory";
  }
}

// emit deterministic inputs or actual observations for the Rust checker
async function main() {
  const mode = process.argv[2];
  // inputs mode supplies the exact case order to the Rust oracle
  if (mode === "--inputs") {
    process.stdout.write(`${CASES.join("\n")}\n`);
    return;
  }
  assert.equal(mode, "--observe");
  // observation mode prints one stable line per actual TypeScript result
  for (const name of CASES) {
    process.stdout.write(`${name}\t${await runCase(name)}\n`);
  }
}

main().catch((error) => {
  process.stderr.write(`${error.stack ?? error}\n`);
  process.exitCode = 1;
});
