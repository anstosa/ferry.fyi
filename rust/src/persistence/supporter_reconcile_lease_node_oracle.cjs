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

// Observe actual lease admission, fenced failure and provider sequencing without external effects.
async function observe() {
  const sequelize = new Sequelize("postgres://fake:fake@127.0.0.1:1/fake", {
    dialect: "postgres",
    logging: false,
  });
  const SupporterReconcileWork = actualModel(
    sequelize,
    "SupporterReconcileWork"
  );
  const transaction = new Transaction(sequelize);
  const customerId = "00000000-0000-4000-8000-000000000007";
  const token = "00000000-0000-4000-8000-000000000009";
  const generation = "9007199254740993";
  const key = {
    customerId,
    environment: "production",
    providerProjectKey: "project",
  };
  const trace = [];
  const statements = [];
  let row;
  let failProvider = false;
  let failProjection = false;
  let failFailure = false;
  let stale = false;
  // construct one actual installed model instance with exact bigint strings
  const reset = (overrides = {}) =>
    SupporterReconcileWork.build(
      {
        ...key,
        attemptCount: 5,
        claimedGeneration: "0",
        completedGeneration: "9007199254740992",
        completedAt: null,
        errorCode: null,
        leaseExpiresAt: null,
        leaseToken: null,
        nextAttemptAt: new Date(0),
        requestedAt: new Date(0),
        requestedGeneration: generation,
        startedAt: null,
        state: "pending",
        createdAt: new Date(0),
        updatedAt: new Date(0),
        ...overrides,
      },
      { isNewRecord: false, raw: true }
    );
  // source Date.now and no-argument construction are separate clock boundaries
  class SourceDate extends Date {
    constructor(...args) {
      if (args.length === 0) trace.push("clock");
      super(...(args.length ? args : [0]));
    }
    static now() {
      trace.push("failure-clock");
      return 1000;
    }
  }
  // capture exact installed SQL and logical binds without a connection
  sequelize.query = async (sql, options) => {
    const text = typeof sql === "string" ? sql : sql.query;
    const binds = (typeof sql === "string" ? options.bind : sql.bind) ?? [];
    if (text.startsWith("SELECT")) {
      assert.equal(options.transaction, transaction);
      trace.push("lock");
      statements.push(["lock", text, binds]);
      return row;
    }
    assert.ok(text.startsWith("UPDATE"));
    if (options.transaction === transaction) {
      trace.push("update");
      statements.push(["update", text, binds]);
      return [options.instance, 1];
    }
    assert.equal(options.transaction, undefined);
    trace.push("failure-update");
    statements.push(["failure", text, binds]);
    if (failFailure) throw Error("failure");
    return 1;
  };
  const supporter = parse("server/lib/supporter.ts");
  const {
    claimSupporterReconcile,
    failSupporterReconcile,
    runSupporterReconcile,
  } = compile(
    [
      "RECONCILE_LEASE_MS",
      "RECONCILE_RETRY_MS",
      "claimSupporterReconcile",
      "failSupporterReconcile",
      "runSupporterReconcile",
    ]
      .map((name) => declaration(supporter, name))
      .concat("export {claimSupporterReconcile,failSupporterReconcile};")
      .join("\n"),
    {
      SupporterReconcileWork,
      Date: SourceDate,
      REVENUECAT_PROVIDER_PROJECT_KEY: "project",
      randomUUID: () => {
        trace.push("uuid");
        return token;
      },
      db: {
        transaction: async (callback) => {
          trace.push("begin");
          try {
            const result = await callback(transaction);
            trace.push("commit");
            return result;
          } catch (error) {
            trace.push("rollback");
            throw error;
          }
        },
      },
      listRevenueCatSubscriptions: async (id, env) => {
        assert.equal(id, customerId);
        assert.equal(env, "production");
        trace.push("provider");
        if (failProvider) throw Error("provider");
        return ["fixture"];
      },
      commitSupporterReconcile: async (value) => {
        assert.deepEqual(value, {
          ...key,
          generation,
          leaseToken: token,
          subscriptions: ["fixture"],
        });
        trace.push("projection");
        if (failProjection) throw Error("projection");
        return !stale;
      },
    }
  );
  const originalNow = utils.now;
  utils.now = () => {
    trace.push("model");
    return fixed;
  };
  // emit each actual SQL and bind observation for the candidate checker
  const emit = (label) => {
    for (const [kind, sql, binds] of statements.splice(0))
      console.log(
        `SUPPORTER_LEASE_SQL\t${label}:${kind}\t${JSON.stringify(sql)}\t${JSON.stringify(binds)}`
      );
  };
  try {
    for (const selection of [
      null,
      reset({ completedGeneration: generation }),
      reset({ state: "running", leaseExpiresAt: new Date(1) }),
    ]) {
      row = selection;
      assert.equal(await runSupporterReconcile(key), false);
      assert.deepEqual(trace.splice(0), ["begin", "lock", "clock", "commit"]);
      statements.length = 0;
    }
    row = reset();
    assert.deepEqual(await claimSupporterReconcile(key), {
      generation,
      leaseToken: token,
    });
    assert.equal(row.leaseExpiresAt.getTime(), 60000);
    assert.deepEqual(trace.splice(0), [
      "begin",
      "lock",
      "clock",
      "uuid",
      "model",
      "update",
      "commit",
    ]);
    emit("pending");
    row = reset({
      state: "running",
      leaseExpiresAt: new Date(0),
      claimedGeneration: generation,
      startedAt: new Date(0),
    });
    assert.deepEqual(await claimSupporterReconcile(key), {
      generation,
      leaseToken: token,
    });
    assert.deepEqual(trace.splice(0), [
      "begin",
      "lock",
      "clock",
      "uuid",
      "model",
      "update",
      "commit",
    ]);
    emit("expired");
    await failSupporterReconcile({ ...key, leaseToken: token });
    assert.deepEqual(trace.splice(0), [
      "failure-clock",
      "model",
      "failure-update",
    ]);
    emit("failure");
    row = reset();
    stale = true;
    assert.equal(await runSupporterReconcile(key), false);
    assert.deepEqual(trace.splice(0), [
      "begin",
      "lock",
      "clock",
      "uuid",
      "model",
      "update",
      "commit",
      "provider",
      "projection",
    ]);
    statements.length = 0;
    stale = false;
    row = reset();
    failProvider = true;
    await assert.rejects(runSupporterReconcile(key), /provider/);
    assert.deepEqual(trace.splice(0), [
      "begin",
      "lock",
      "clock",
      "uuid",
      "model",
      "update",
      "commit",
      "provider",
      "failure-clock",
      "model",
      "failure-update",
    ]);
    statements.length = 0;
    failProvider = false;
    row = reset();
    failProjection = true;
    failFailure = true;
    await assert.rejects(runSupporterReconcile(key), /failure/);
    assert.deepEqual(trace.splice(0), [
      "begin",
      "lock",
      "clock",
      "uuid",
      "model",
      "update",
      "commit",
      "provider",
      "projection",
      "failure-clock",
      "model",
      "failure-update",
    ]);
  } finally {
    utils.now = originalNow;
    await sequelize.close();
  }
  console.log("Actual supporter reconcile lease: 9 source cases");
}
observe().catch((error) => {
  console.error(error);
  process.exitCode = 1;
});
