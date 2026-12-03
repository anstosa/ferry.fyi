"use strict";

const assert = require("node:assert/strict");
const fs = require("node:fs");
const process = require("node:process");
const { compileFunction } = require("node:vm");
const ts = require("typescript");

const ROOT = process.env.REPO_ROOT ?? "/fixture";
const filename = `${ROOT}/server/ssr/publicSnapshot.ts`;

// collect syntax nodes in current source order
function collect(root, predicate) {
  const matches = [];
  // visit every descendant of the reviewed source authority
  function visit(node) {
    // retain only exact structural matches
    if (predicate(node)) {
      matches.push(node);
    }
    ts.forEachChild(node, visit);
  }
  visit(root);
  return matches;
}

// extract and compile the actual leaderboard directory expression
function actualProjection() {
  const source = ts.createSourceFile(
    filename,
    fs.readFileSync(filename, "utf8"),
    ts.ScriptTarget.ES2022,
    true
  );
  const indexEntities = collect(
    source,
    (node) =>
      ts.isVariableDeclaration(node) &&
      node.name.getText(source) === "entities" &&
      node.initializer &&
      ts.isArrayLiteralExpression(node.initializer)
  );
  assert.equal(indexEntities.length, 1, "leaderboard index entities drifted");
  const detailEntity = collect(
    source,
    (node) =>
      ts.isVariableDeclaration(node) &&
      node.name.getText(source) === "entity" &&
      node.initializer?.getText(source) ===
        'required(entities[entityId], "leaderboard")'
  );
  assert.equal(detailEntity.length, 1, "leaderboard detail lookup drifted");
  const detailLabels = collect(
    source,
    (node) =>
      ts.isPropertyAssignment(node) &&
      node.name.getText(source) === "entity" &&
      node.initializer.getText(source) ===
        "{ id: entityId, kind, label: entity.name }"
  );
  assert.equal(detailLabels.length, 1, "leaderboard detail label drifted");
  const text = `
    const project = (all, vessels) => {
      const entities = ${indexEntities[0].initializer.getText(source)};
      return JSON.stringify(entities);
    };
    module.exports = { project };
  `;
  const compiled = ts.transpileModule(text, {
    fileName: filename,
    compilerOptions: {
      module: ts.ModuleKind.CommonJS,
      target: ts.ScriptTarget.ES2022,
    },
    reportDiagnostics: true,
  });
  // reject source syntax drift before executing the expression
  if (compiled.diagnostics?.length) {
    throw new Error(ts.formatDiagnostics(compiled.diagnostics, ROOT, "\n"));
  }
  const record = { exports: {} };
  compileFunction(compiled.outputText, ["module", "exports"], {
    filename,
  })(record, record.exports);
  return record.exports.project;
}

const project = actualProjection();

// build one complete source object whose unrelated fields are unusable
function terminal(id) {
  return {
    id,
    location: {
      latitude: Number.NaN,
      longitude: undefined,
    },
    name: `Terminal ${id}`,
    privateTerminal: true,
  };
}

// build one complete source object whose unrelated status is unusable
function vessel(id) {
  return {
    id,
    name: `Vessel ${id}`,
    privateVessel: true,
    speed: undefined,
    status: { heading: Number.NaN },
  };
}

// retain actual object creation order separately for each directory
function directories() {
  const terminals = {};
  const vessels = {};
  // numeric own keys enumerate first while ordinary keys retain insertion order
  for (const id of ["B", "20", "2", "01", "4294967295", "4294967294"]) {
    terminals[id] = terminal(id);
    vessels[id] = vessel(id);
  }
  return { terminals, vessels };
}

const CASES = ["empty", "current-order"];

// execute one closed actual source observation
function runCase(name) {
  // project the complete ordered current directories
  if (name === "current-order") {
    const current = directories();
    return project(current.terminals, current.vessels);
  }
  // preserve the exact empty-array result
  if (name === "empty") {
    return project({}, {});
  }
  assert.fail(`unknown case: ${name}`);
}

// expose deterministic input and observation modes
function main() {
  // inputs mode avoids evaluating the source expression
  if (process.argv[2] === "--inputs") {
    process.stdout.write(`${CASES.join("\n")}\n`);
    return;
  }
  assert.equal(process.argv[2], "--observe", "expected --inputs or --observe");
  // emit every exact observation in declared order
  for (const name of CASES) {
    process.stdout.write(
      `LIVE_LEADERBOARD_DIRECTORIES\t${name}\t${runCase(name)}\n`
    );
  }
}

main();
