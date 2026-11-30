"use strict";

const assert = require("node:assert/strict");
const { createHash } = require("node:crypto");
const fs = require("node:fs");
const path = require("node:path");
const { compileFunction } = require("node:vm");
const { DataTypes, Model, Op, Sequelize } = require("sequelize");
const utils = require("sequelize/lib/utils");
const ts = require("typescript");

const root = path.resolve(__dirname, "../../..");
const fixed = new Date("2026-11-25T12:34:56.789Z");

// read exact current source declarations without application imports
function parse(relative) {
  const filename = path.join(root, relative);
  return ts.createSourceFile(
    filename,
    fs.readFileSync(filename, "utf8"),
    ts.ScriptTarget.ES2022,
    true
  );
}

// extract one actual top-level declaration by exact name
function declaration(source, name) {
  const matches = source.statements.filter(
    (node) =>
      (ts.isClassDeclaration(node) && node.name?.text === name) ||
      (ts.isVariableStatement(node) &&
        node.declarationList.declarations.some(
          (item) => item.name.getText(source) === name
        ))
  );
  assert.equal(matches.length, 1, name);
  return matches[0].getText(source);
}

// transpile only reviewed actual declarations with closed inert dependencies
function compile(text, bindings) {
  const result = ts.transpileModule(text, {
    compilerOptions: {
      module: ts.ModuleKind.CommonJS,
      target: ts.ScriptTarget.ES2022,
      useDefineForClassFields: false,
    },
    reportDiagnostics: true,
  });
  assert.equal(result.diagnostics?.length ?? 0, 0);
  const exports = {};
  return (
    compileFunction(result.outputText, ["exports", ...Object.keys(bindings)])(
      exports,
      ...Object.values(bindings)
    ) ?? exports
  );
}

// Load the installed model and actual persistence source without application imports.
function actualOwners(sequelize) {
  const model = parse("server/models/NormalRouteVessel.ts");
  const init = model.statements.filter(
    (node) =>
      ts.isExpressionStatement(node) &&
      ts.isCallExpression(node.expression) &&
      node.expression.expression.getText(model) === "NormalRouteVessel.init"
  );
  assert.equal(init.length, 1);
  const { NormalRouteVessel } = compile(
    [declaration(model, "NormalRouteVessel"), init[0].getText(model)].join(
      "\n"
    ),
    { DataTypes, Model, db: sequelize }
  );
  const source = parse("server/lib/wsf/updateNormalRouteVessels.ts");
  const { persistRouteAssignments } = compile(
    [
      declaration(source, "persistRouteAssignments"),
      "export { persistRouteAssignments };",
    ].join("\n"),
    { NormalRouteVessel, Op }
  );
  return { NormalRouteVessel, persistRouteAssignments };
}

// One synthetic persisted assignment using the actual source's property order.
function assignment(
  vesselId,
  calculatedAt = 1795608000,
  vesselName = "Fixture"
) {
  return {
    calculatedAt,
    daysObserved: 2,
    inferenceNotes: "fixture",
    isNormal: false,
    observedDates: ["2026-11-25", "2026-11-26"],
    positions: [1, 2.5],
    routeId: "fixture-route",
    sailingsObserved: 3,
    sampleDays: 28,
    sampleEndDate: "2026-12-22",
    sampleStartDate: "2026-11-25",
    vesselId,
    vesselName,
  };
}

// Observe overlapping update/save and other exact Sequelize operations in memory.
async function observe() {
  const sequelize = new Sequelize("postgres://fake:fake@127.0.0.1:1/fake", {
    dialect: "postgres",
    logging: false,
  });
  const { NormalRouteVessel, persistRouteAssignments } =
    actualOwners(sequelize);
  const existing = NormalRouteVessel.build(
    {
      id: 7,
      ...assignment("fixture-existing", 1795607999, "Old fixture"),
      createdAt: fixed,
      updatedAt: fixed,
    },
    { isNewRecord: false, raw: true }
  );
  const unchanged = NormalRouteVessel.build(
    {
      id: 8,
      ...assignment("fixture-unchanged"),
      createdAt: fixed,
      updatedAt: fixed,
    },
    { isNewRecord: false, raw: true }
  );
  const calls = [];
  let nextRead = 0;
  let heldUpdate = null;
  let observedUpdates = 0;
  let finishedFirst = false;
  const originalNow = utils.now;
  let nowCalls = 0;
  utils.now = () => new Date(fixed.getTime() + nowCalls++);
  sequelize.query = async (sql, options) => {
    const text = typeof sql === "string" ? sql : sql.query;
    const binds = (typeof sql === "string" ? options.bind : sql.bind) ?? [];
    const snapshot = { text, binds: [...binds] };
    calls.push(snapshot);
    if (text.startsWith("SELECT")) {
      return [existing, unchanged, null][nextRead++];
    }
    if (text.startsWith("DELETE")) {
      return 1;
    }
    if (text.startsWith("UPDATE")) {
      observedUpdates++;
      // Keep the unawaited first update outstanding even after the awaited save settles.
      if (observedUpdates === 1) {
        await new Promise((resolve) => {
          heldUpdate = resolve;
        });
        finishedFirst = true;
      }
      return [options.instance, 1];
    }
    assert.ok(text.startsWith("INSERT"));
    return [options.instance, 1];
  };
  try {
    await persistRouteAssignments("fixture-route", []);
    await persistRouteAssignments("fixture-route", [
      assignment("fixture-existing"),
      assignment("fixture-unchanged"),
      assignment("fixture-new"),
    ]);
    assert.equal(observedUpdates, 2);
    assert.equal(finishedFirst, false);
    assert.equal(typeof heldUpdate, "function");
    heldUpdate();
    // Drain the detached source continuation without any provider/database effect.
    await new Promise((resolve) => setImmediate(resolve));
    assert.equal(finishedFirst, true);
    const labels = [
      "delete-all",
      "delete-stale",
      "find-existing",
      "detached-update",
      "awaited-save",
      "find-unchanged",
      "find-new",
      "create",
    ];
    assert.equal(calls.length, labels.length);
    for (const [index, label] of labels.entries()) {
      process.stdout.write(
        `NORMAL_VESSEL_SQL\t${label}\t${calls[index].text}\t${JSON.stringify(calls[index].binds)}\n`
      );
    }
    process.stdout.write(
      `NORMAL_VESSEL_SOURCE\t${nowCalls}\t2-updates-first-outlives-second\n`
    );
  } finally {
    utils.now = originalNow;
  }
}
// retain every loaded installed runtime file in one deterministic authority pin
function runtimeFiles() {
  const files = Object.keys(require.cache)
    .filter((file) => file.startsWith(`${root}/node_modules/`))
    .sort();
  const digest = createHash("sha256");
  // bind both relative name and exact contents of every loaded module
  for (const file of files) {
    digest.update(file.slice(root.length + 1));
    digest.update("\0");
    digest.update(createHash("sha256").update(fs.readFileSync(file)).digest());
  }
  process.stdout.write(
    `NORMAL_VESSEL_RUNTIME\t${files.length}\t${digest.digest("hex")}\n`
  );
}

observe()
  .then(runtimeFiles)
  .catch((error) => {
    console.error(error);
    process.exitCode = 1;
  });
