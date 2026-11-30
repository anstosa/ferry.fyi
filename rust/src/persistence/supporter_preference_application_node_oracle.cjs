"use strict";

const assert = require("node:assert/strict");
const fs = require("node:fs");
const path = require("node:path");
const { compileFunction } = require("node:vm");
const { DataTypes, Model, Sequelize, Transaction } = require("sequelize");
const utils = require("sequelize/lib/utils");
const ts = require("typescript");

const root = path.resolve(__dirname, "../../..");
const fixed = new Date(123);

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

// Observe the actual preference service with installed Sequelize and a held transaction.
async function observe() {
  const sequelize = new Sequelize("postgres://fake:fake@127.0.0.1:1/fake", {
    dialect: "postgres",
    logging: false,
  });
  const SupporterCustomer = actualModel(sequelize, "SupporterCustomer");
  const subject = "fixture-subject";
  const id = "00000000-0000-4000-8000-000000000007";
  const transaction = new Transaction(sequelize);
  const trace = [];
  const statements = [];
  let customer;
  let failUpdate = false;
  let failCommit = false;
  let failStatus = false;
  // create one existing model row without database access
  const resetCustomer = () =>
    SupporterCustomer.build(
      {
        id,
        subject,
        adsEnabled: false,
        detachedAt: null,
        runtimeProjectionGeneration: "9007199254740993",
        createdAt: fixed,
        updatedAt: new Date(0),
      },
      { isNewRecord: false, raw: true }
    );
  customer = resetCustomer();
  // execute only the installed SQL generator paths with inert returned rows
  sequelize.query = async (sql, options) => {
    assert.equal(options.transaction, transaction);
    const text = typeof sql === "string" ? sql : sql.query;
    const binds = (typeof sql === "string" ? options.bind : sql.bind) ?? [];
    if (text.startsWith("UPDATE")) {
      trace.push("update");
      statements.push(["update", text, binds]);
      if (failUpdate) throw Error("update");
      return [options.instance, 1];
    }
    assert.ok(text.startsWith("SELECT"));
    trace.push("lock");
    statements.push(["lock", text, binds]);
    return customer;
  };
  const supporter = parse("server/lib/supporter.ts");
  const { setSupporterAdsEnabled } = compile(
    [
      "SupporterAuthorizationError",
      "findLockedCustomer",
      "setSupporterAdsEnabled",
    ]
      .map((name) => declaration(supporter, name))
      .join("\n"),
    {
      SupporterCustomer,
      getOrCreateSupporterCustomer: async (value, issued) => {
        assert.equal(value, subject);
        assert.equal(issued, 1.5);
        trace.push("admit");
        return customer;
      },
      db: {
        transaction: async (callback) => {
          trace.push("begin");
          try {
            await callback(transaction);
          } catch (error) {
            trace.push("rollback");
            throw error;
          }
          trace.push("commit");
          if (failCommit) throw Error("commit");
        },
      },
      getSupporterStatus: async (value, issued) => {
        assert.equal(value, subject);
        assert.equal(issued, 1.5);
        trace.push("status");
        if (failStatus) throw Error("status");
        return {
          adsEnabled: customer.adsEnabled,
          revision: customer.runtimeProjectionGeneration,
        };
      },
    }
  );
  const originalNow = utils.now;
  utils.now = () => fixed;
  try {
    // a changed setting advances only the exact dirty fields and refreshes once
    assert.deepEqual(await setSupporterAdsEnabled(subject, 1.5, true), {
      adsEnabled: true,
      revision: "9007199254740994",
    });
    assert.deepEqual(trace.splice(0), [
      "admit",
      "begin",
      "lock",
      "update",
      "commit",
      "status",
    ]);
    for (const [name, statement, binds] of statements.splice(0)) {
      console.log(
        `SUPPORTER_PREFERENCE_SQL\t${name}\t${statement}\t${JSON.stringify(binds)}`
      );
    }
    // an unchanged setting commits without writing
    await setSupporterAdsEnabled(subject, 1.5, true);
    assert.deepEqual(trace.splice(0), [
      "admit",
      "begin",
      "lock",
      "commit",
      "status",
    ]);
    // detached mapping rejects without reaching status
    customer = null;
    await assert.rejects(
      setSupporterAdsEnabled(subject, 1.5, true),
      /authorization is no longer valid/
    );
    assert.deepEqual(trace.splice(0), ["admit", "begin", "lock", "rollback"]);
    // failure in the callback rolls back and does not refresh
    customer = resetCustomer();
    failUpdate = true;
    await assert.rejects(setSupporterAdsEnabled(subject, 1.5, true), /update/);
    assert.deepEqual(trace.splice(0), [
      "admit",
      "begin",
      "lock",
      "update",
      "rollback",
    ]);
    failUpdate = false;
    // failed commit cannot report success or attempt another update
    customer = resetCustomer();
    failCommit = true;
    await assert.rejects(setSupporterAdsEnabled(subject, 1.5, true), /commit/);
    assert.deepEqual(trace.splice(0), [
      "admit",
      "begin",
      "lock",
      "update",
      "commit",
    ]);
    failCommit = false;
    // a later status failure does not replay or roll back the committed preference
    customer = resetCustomer();
    failStatus = true;
    await assert.rejects(setSupporterAdsEnabled(subject, 1.5, true), /status/);
    assert.deepEqual(trace.splice(0), [
      "admit",
      "begin",
      "lock",
      "update",
      "commit",
      "status",
    ]);
  } finally {
    utils.now = originalNow;
    await sequelize.close();
  }
  console.log("Actual supporter preference: 6 source cases");
}

observe().catch((error) => {
  console.error(error);
  process.exitCode = 1;
});
