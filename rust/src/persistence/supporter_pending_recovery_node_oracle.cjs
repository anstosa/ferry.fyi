"use strict";

const assert = require("node:assert/strict");
const fs = require("node:fs");
const path = require("node:path");
const { compileFunction } = require("node:vm");
const { DataTypes, Model, Sequelize, Op } = require("sequelize");
const ts = require("typescript");

const root = path.resolve(__dirname, "../../..");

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

// Initialize the actual current Sequelize model declarations with an inert instance.
function actualModel(sequelize, name) {
  const model = parse(`server/models/${name}.ts`);
  const init = model.statements.filter(
    (node) =>
      ts.isExpressionStatement(node) &&
      ts.isCallExpression(node.expression) &&
      node.expression.expression.getText(model) === `${name}.init`
  );
  assert.equal(init.length, 1);
  return compile(
    [declaration(model, name), init[0].getText(model)].join("\n"),
    {
      DataTypes,
      Model,
      db: sequelize,
    }
  )[name];
}

// Observe the actual bounded recovery queries and sequential source effect ordering.
async function observe() {
  const sequelize = new Sequelize("postgres://fake:fake@127.0.0.1:1/fake", {
    dialect: "postgres",
    logging: false,
  });
  const SupporterReconcileWork = actualModel(
    sequelize,
    "SupporterReconcileWork"
  );
  const RevenueCatWebhookEvent = actualModel(
    sequelize,
    "RevenueCatWebhookEvent"
  );
  const source = parse("server/lib/supporter.ts");
  const trace = [];
  const queries = [];
  const work = [
    {
      customerId: "one",
      environment: "production",
      providerProjectKey: "project",
    },
    { customerId: "two", environment: "sandbox", providerProjectKey: "other" },
  ];
  const events = [{ eventId: "event-one" }, { eventId: "event-two" }];
  let failEvent = false;
  let failQuery = null;
  let empty = false;
  // the source samples one Date before the two independent searches
  class SourceDate extends Date {
    constructor(...args) {
      if (!args.length) trace.push("clock");
      super(...(args.length ? args : [100]));
    }
  }
  // capture actual installed Sequelize query generation without a live database
  sequelize.query = async (sql, options) => {
    const statement = typeof sql === "string" ? sql : sql.query;
    assert.equal(options.transaction, undefined);
    const label = statement.includes('"SupporterReconcileWorks"')
      ? "works"
      : "events";
    trace.push(label);
    queries.push([
      label,
      statement,
      (typeof sql === "string" ? options.bind : sql.bind) ?? [],
    ]);
    // reflect source database rejections before any subsequent operation
    if (label === failQuery) throw Error(label);
    return empty ? [] : label === "works" ? work : events;
  };
  const { processPendingSupporterWork } = compile(
    declaration(source, "processPendingSupporterWork"),
    {
      SupporterReconcileWork,
      RevenueCatWebhookEvent,
      Date: SourceDate,
      Op,
      runSupporterReconcile: async (key) => {
        assert.deepEqual(
          key,
          work.find((row) => row.customerId === key.customerId)
        );
        trace.push("run:" + key.customerId);
        if (key.customerId === "one") throw Error("provider");
        return false;
      },
      processRevenueCatWebhookEvent: async (id) => {
        trace.push("event:" + id);
        if (failEvent) throw Error("event");
      },
    }
  );
  try {
    await processPendingSupporterWork();
    assert.deepEqual(trace.splice(0), [
      "clock",
      "works",
      "run:one",
      "run:two",
      "events",
      "event:event-one",
      "event:event-two",
    ]);
    assert.equal(queries.length, 2);
    for (const [label, sql, binds] of queries.splice(0))
      console.log(
        `SUPPORTER_RECOVERY_SQL\t${label}\t${JSON.stringify(sql)}\t${JSON.stringify(binds)}`
      );
    failEvent = true;
    await assert.rejects(processPendingSupporterWork(), /event/);
    assert.deepEqual(trace.splice(0), [
      "clock",
      "works",
      "run:one",
      "run:two",
      "events",
      "event:event-one",
    ]);
    failEvent = false;
    failQuery = "works";
    await assert.rejects(processPendingSupporterWork(), /works/);
    assert.deepEqual(trace.splice(0), ["clock", "works"]);
    failQuery = "events";
    await assert.rejects(processPendingSupporterWork(), /events/);
    assert.deepEqual(trace.splice(0), [
      "clock",
      "works",
      "run:one",
      "run:two",
      "events",
    ]);
    failQuery = null;
    empty = true;
    await processPendingSupporterWork();
    assert.deepEqual(trace.splice(0), ["clock", "works", "events"]);
  } finally {
    await sequelize.close();
  }
  console.log("Actual pending supporter recovery: 5 source cases");
}
observe().catch((error) => {
  console.error(error);
  process.exitCode = 1;
});
