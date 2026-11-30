"use strict";

const assert = require("node:assert/strict");
const fs = require("node:fs");
const process = require("node:process");
const readline = require("node:readline");
const { compileFunction } = require("node:vm");
const { DateTime } = require("luxon");
const ts = require("typescript");

const OBSERVED_MILLIS = 1775000000000;

// format compiler diagnostics without importing either application module
function diagnostics(filename, values) {
  return ts.formatDiagnosticsWithColorAndContext(values, {
    getCanonicalFileName: (value) => value,
    getCurrentDirectory: () => "/fixture",
    getNewLine: () => "\n",
  });
}

// collect every nested AST node satisfying one closed predicate
function collect(root, predicate) {
  const matches = [];
  // inspect every child because declarations are nested in the loader closure
  function visit(node) {
    // retain only nodes accepted by the caller's exact predicate
    if (predicate(node)) {
      matches.push(node);
    }
    ts.forEachChild(node, visit);
  }
  visit(root);
  return matches;
}

// locate one exact variable initializer by name
function initializer(parsed, name) {
  const matches = collect(
    parsed,
    (node) =>
      ts.isVariableDeclaration(node) &&
      node.name.getText(parsed) === name &&
      node.initializer
  );
  assert.equal(matches.length, 1, `${name} boundary drifted`);
  return matches[0].initializer.getText(parsed);
}

// locate one exact class declaration by name
function classDeclaration(parsed, name) {
  const matches = collect(
    parsed,
    (node) => ts.isClassDeclaration(node) && node.name?.text === name
  );
  assert.equal(matches.length, 1, `${name} class drifted`);
  return matches[0].getText(parsed);
}

// extract only the selected fare branch body through its notices statement
function fareStatements(parsed) {
  const branches = collect(
    parsed,
    (node) =>
      ts.isIfStatement(node) &&
      node.expression.getText(parsed) === 'match.route.view === "fare"'
  );
  assert.equal(branches.length, 1, "fare view branch drifted");
  const branch = branches[0];
  assert.ok(ts.isBlock(branch.thenStatement), "fare body drifted");
  const statements = branch.thenStatement.statements;
  assert.equal(statements.length, 4, "fare statement count drifted");
  assert.ok(
    statements[0].getText(parsed).startsWith("const tripDate"),
    "fare request date drifted"
  );
  assert.ok(
    statements[1].getText(parsed).startsWith("const fare = await from"),
    "fare service boundary drifted"
  );
  assert.ok(ts.isIfStatement(statements[2]), "fare outcome branch drifted");
  assert.equal(
    statements[3].getText(parsed),
    "sources.notices = noticeSource(await notices());",
    "fare notice order drifted"
  );
  return statements.map((statement) => statement.getText(parsed)).join("\n");
}

// compile the reviewed branch, timestamp view, and public fare validator only
function compileProjection() {
  const publicFile = "/fixture/publicSnapshot.ts";
  const publicText = fs.readFileSync(publicFile, "utf8");
  const publicAst = ts.createSourceFile(
    publicFile,
    publicText,
    ts.ScriptTarget.ES2022,
    true
  );
  const validationFile = "/fixture/ssrValidation.ts";
  const validationText = fs.readFileSync(validationFile, "utf8");
  const validationAst = ts.createSourceFile(
    validationFile,
    validationText,
    ts.ScriptTarget.ES2022,
    true
  );
  const source = `
${classDeclaration(publicAst, "PublicSsrTransientFailure")}
const iso = ${initializer(publicAst, "iso")};
const hasOwn = ${initializer(validationAst, "hasOwn")};
const object = ${initializer(validationAst, "object")};
const finite = ${initializer(validationAst, "finite")};
const string = ${initializer(validationAst, "string")};
const nullable = ${initializer(validationAst, "nullable")};
const array = ${initializer(validationAst, "array")};
const date = ${initializer(validationAst, "date")};
const oneOf = ${initializer(validationAst, "oneOf")};
const exact = ${initializer(validationAst, "exact")};
const fields = ${initializer(validationAst, "fields")};
const freshness = ${initializer(validationAst, "freshness")};
const fareRequest = ${initializer(validationAst, "fareRequest")};
const defaultFareRate = ${initializer(validationAst, "defaultFareRate")};
const defaultFareRateComparison = ${initializer(validationAst, "defaultFareRateComparison")};
const defaultFareRates = ${initializer(validationAst, "defaultFareRates")};
const fares = ${initializer(validationAst, "fares")};
async function project(fare) {
  const match = { query: { values: { date: "2026-04-01" } }, route: { view: "fare" } };
  const input = { fixedClock: new Date(OBSERVED_MILLIS) };
  const selected = { mate: { id: "14" }, terminal: { id: "5" } };
  const services = { getFareCatalog: async () => fare };
  const observedAt = new Date(OBSERVED_MILLIS).toISOString();
  const sources = {};
  let noticeCalls = 0;
  const dateFor = () => "2026-04-01";
  const from = async (_key, operation) => operation();
  const source = (_key, value, sourceUpdatedAt = null) => ({
    outcome: "value",
    observedAt,
    sourceUpdatedAt: iso(sourceUpdatedAt),
    value,
  });
  const notices = async () => {
    noticeCalls += 1;
    return { announcements: [], maintenance: { enabled: false, message: "" } };
  };
  const noticeSource = (value) => value;
  try {
    ${fareStatements(publicAst)}
  } catch (error) {
    assert.ok(error instanceof PublicSsrTransientFailure, "unexpected fare failure");
    assert.equal(noticeCalls, 0, "operational failure reached notices");
    return "ERROR:fares";
  }
  assert.equal(noticeCalls, 1, "successful fare branch skipped notices");
  if (sources.fares.outcome === "value" && !fares(sources.fares.value)) {
    return "ERROR:invalid-source-value";
  }
  const serialized = JSON.stringify(sources.fares);
  assert.deepEqual(JSON.parse(serialized), sources.fares, "source JSON is not structural");
  return serialized;
}
module.exports = { project };
`;
  const result = ts.transpileModule(source, {
    fileName: "/fixture/extracted.ts",
    compilerOptions: {
      module: ts.ModuleKind.CommonJS,
      target: ts.ScriptTarget.ES2022,
    },
    reportDiagnostics: true,
  });
  // syntax or unsupported source drift must fail rather than substitute logic
  if (result.diagnostics?.length) {
    throw new Error(diagnostics("/fixture/extracted.ts", result.diagnostics));
  }
  const moduleRecord = { exports: {} };
  compileFunction(
    result.outputText,
    ["module", "exports", "DateTime", "OBSERVED_MILLIS", "assert"],
    { filename: "/fixture/extracted.js" }
  )(
    moduleRecord,
    moduleRecord.exports,
    DateTime,
    OBSERVED_MILLIS,
    assert
  );
  return moduleRecord.exports.project;
}

// construct one source-shaped freshness value in its producer order
function freshness(fetchedAt) {
  return {
    fetchedAt,
    policyVersion: "policy-\u2603",
    sourceCacheFlushDate: "flush-\u2028-one",
    validFrom: "2026-01-01",
    validThrough: "2026-12-31",
  };
}

// construct one source-shaped catalog with non-normalized provider values
function catalog(fetchedAt) {
  return {
    collectionDescription: 'Adults "all" \\ docks\n\u96ea',
    fares: [
      {
        amount: -12.75,
        category: "walk-on\u0000rider",
        directionIndependent: false,
        id: -0.5,
        label: "Adult \ud83d\udef3",
      },
    ],
    freshness: freshness(fetchedAt),
    kind: "catalog",
    request: {
      arrivingTerminalId: "14",
      departingTerminalId: "5",
      roundTrip: true,
      tripDate: "2026-04-01",
    },
  };
}

// construct one source-shaped authoritative no-fare record
function noFare(fetchedAt) {
  return {
    freshness: freshness(fetchedAt),
    kind: "no-fare",
    message: null,
    request: {
      arrivingTerminalId: "14",
      departingTerminalId: "5",
      roundTrip: true,
      tripDate: "2026-04-01",
    },
    sourceUrl: "https://example.test/fare?x=1&y=\u96ea",
  };
}

// construct optional source-shaped default enrichment in fixed category order
function defaultRates() {
  return {
    passenger: {
      oneWay: {
        amount: 9.25,
        freshness: freshness(1775000000.125),
        state: "current",
      },
      roundTrip: null,
    },
    standardVehicle: {
      oneWay: {
        amount: 0,
        freshness: freshness(1775000001),
        state: "no-fare",
      },
      roundTrip: {
        amount: 30.5,
        freshness: freshness(1775000002),
        state: "stale",
      },
    },
  };
}

// construct one exact loader service outcome for the requested protocol case
function outcome(name) {
  // unavailable outcomes retain their exact service reason literals
  if (
    [
      "generation-race",
      "invalid-request",
      "invalid-source",
      "policy",
      "upstream-unavailable",
    ].includes(name)
  ) {
    return { kind: "unavailable", reason: name };
  }
  const fetched = {
    "fractional-submillisecond": -0.0009,
    "negative-fraction": -0.9999,
    "outside-timeclip": 8640000000000.001,
    "pacific-lower-edge": -8640000000000,
    "pacific-upper-edge": 8640000000000,
  }[name];
  // no-fare cases preserve optional enrichment as an absent or present property
  if (name.startsWith("no-fare")) {
    const value = { kind: "no-fare", noFare: noFare(1775000003) };
    // only the enriched case owns the optional property
    if (name === "no-fare-defaults") {
      value.defaultRates = defaultRates();
    }
    return value;
  }
  const value = {
    catalog: catalog(fetched ?? 1775000000.125),
    kind: "catalog",
  };
  // mutate only the malformed or edge field selected by the case
  if (name === "catalog-defaults") {
    value.defaultRates = defaultRates();
  } else if (name === "leap-date") {
    value.catalog.request.tripDate = "2000-02-29";
    value.catalog.freshness.validFrom = "0000-02-29";
    value.catalog.freshness.fetchedAt = 1775000000;
  } else if (name === "invalid-date") {
    value.catalog.request.tripDate = "1900-02-29";
    value.catalog.freshness.fetchedAt = 1775000000;
  } else if (name === "invalid-real") {
    value.catalog.fares[0].amount = Number.NaN;
    value.catalog.freshness.fetchedAt = 1775000000;
  } else if (name === "invalid-negative-default") {
    value.defaultRates = defaultRates();
    value.defaultRates.passenger.oneWay.amount = -0.01;
    value.catalog.freshness.fetchedAt = 1775000000;
  } else if (name === "invalid-no-fare-default") {
    value.defaultRates = defaultRates();
    value.defaultRates.standardVehicle.oneWay.amount = 0.01;
    value.catalog.freshness.fetchedAt = 1775000000;
  }
  return value;
}

const project = compileProjection();

// emit exactly one line for each requested closed case in request order
async function main() {
  const input = readline.createInterface({
    input: process.stdin,
    crlfDelay: Infinity,
  });
  // await each branch so asynchronous statements cannot reorder protocol lines
  for await (const name of input) {
    process.stdout.write(`${await project(outcome(name))}\n`);
  }
}

main().catch((error) => {
  process.stderr.write(`${error.stack ?? error}\n`);
  process.exitCode = 1;
});
