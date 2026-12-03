"use strict";

const assert = require("node:assert/strict");
const fs = require("node:fs");
const path = require("node:path");
const { compileFunction } = require("node:vm");
const { DataTypes, Model, Op, Sequelize } = require("sequelize");
const utils = require("sequelize/lib/utils");
const ts = require("typescript");

const root = path.resolve(__dirname, "../../..");

// read one current source file without importing application startup effects
function parse(relative) {
  const filename = path.join(root, relative);
  return ts.createSourceFile(
    filename,
    fs.readFileSync(filename, "utf8"),
    ts.ScriptTarget.ES2022,
    true
  );
}

// extract one exact current top-level declaration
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

// compile only reviewed declarations against closed inert dependencies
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

// initialize the exact installed Sequelize model declaration
function actualModel(sequelize, name) {
  const source = parse(`server/models/${name}.ts`);
  const init = source.statements.filter(
    (node) =>
      ts.isExpressionStatement(node) &&
      ts.isCallExpression(node.expression) &&
      node.expression.expression.getText(source) === `${name}.init`
  );
  assert.equal(init.length, 1, name);
  return compile(
    [declaration(source, name), init[0].getText(source)].join("\n"),
    { DataTypes, Model, db: sequelize }
  )[name];
}

// observe the actual processor with no database, provider, network or credentials
async function observe() {
  const sequelize = new Sequelize("postgres://fake:fake@127.0.0.1:1/fake", {
    dialect: "postgres",
    logging: false,
  });
  const RevenueCatWebhookEvent = actualModel(
    sequelize,
    "RevenueCatWebhookEvent"
  );
  const RevenueCatWebhookEventTarget = actualModel(
    sequelize,
    "RevenueCatWebhookEventTarget"
  );
  const SupporterReconcileWork = actualModel(
    sequelize,
    "SupporterReconcileWork"
  );
  const supporter = parse("server/lib/supporter.ts");
  const trace = [];
  const statements = [];
  const customerId = "00000000-0000-4000-8000-000000000007";
  const eventId = "event-fixture";
  const project = "revenuecat-primary";
  const sourceDates = [];
  const sourceNow = [];
  const modelDates = [];
  let event;
  let targets = [];
  let work;
  let remaining = 0;
  let runFailure = false;
  let rejectTargetSuccess = false;
  let rejectTargetFailure = false;

  // preserve no-argument Date and Date.now as distinct source boundaries
  class SourceDate extends Date {
    constructor(...args) {
      if (args.length === 0) {
        trace.push("source-date");
        assert.ok(sourceDates.length > 0);
      }
      super(...(args.length ? args : [sourceDates.shift()]));
    }

    static now() {
      trace.push("source-now");
      assert.ok(sourceNow.length > 0);
      return sourceNow.shift();
    }
  }

  const { processRevenueCatWebhookEvent } = compile(
    declaration(supporter, "processRevenueCatWebhookEvent"),
    {
      Date: SourceDate,
      Op,
      RECONCILE_RETRY_MS: 30_000,
      REVENUECAT_PROVIDER_PROJECT_KEY: project,
      RevenueCatWebhookEvent,
      RevenueCatWebhookEventTarget,
      SupporterReconcileWork,
      runSupporterReconcile: async (key) => {
        trace.push(`run:${key.customerId}`);
        if (runFailure) throw Error("run");
      },
    }
  );

  // build one exact persisted event instance
  const buildEvent = (overrides = {}) =>
    RevenueCatWebhookEvent.build(
      {
        appId: null,
        attemptCount: 4,
        bodyHash: "0".repeat(64),
        environment: "production",
        errorCode: "old",
        eventId,
        eventTimestamp: new Date(0),
        eventType: "INITIAL_PURCHASE",
        nextAttemptAt: new Date(0),
        processedAt: null,
        providerProjectKey: project,
        status: "pending",
        createdAt: new Date(0),
        updatedAt: new Date(0),
        ...overrides,
      },
      { isNewRecord: false, raw: true }
    );

  // build one exact persisted target instance
  const buildTarget = (overrides = {}) =>
    RevenueCatWebhookEventTarget.build(
      {
        completedAt: null,
        customerId,
        environment: "production",
        errorCode: null,
        eventId,
        providerProjectKey: project,
        requiredGeneration: "9007199254740993",
        status: "pending",
        createdAt: new Date(0),
        updatedAt: new Date(0),
        ...overrides,
      },
      { isNewRecord: false, raw: true }
    );

  // build one exact persisted reconcile-work instance
  const buildWork = (overrides = {}) =>
    SupporterReconcileWork.build(
      {
        attemptCount: 0,
        claimedGeneration: "9007199254740993",
        completedAt: new Date(0),
        completedGeneration: "9007199254740993",
        customerId,
        environment: "production",
        errorCode: null,
        leaseExpiresAt: null,
        leaseToken: null,
        nextAttemptAt: new Date(0),
        providerProjectKey: project,
        requestedAt: new Date(0),
        requestedGeneration: "9007199254740993",
        startedAt: null,
        state: "succeeded",
        createdAt: new Date(0),
        updatedAt: new Date(0),
        ...overrides,
      },
      { isNewRecord: false, raw: true }
    );

  // capture exact installed SQL and emulate only reviewed query results
  sequelize.query = async (query, options) => {
    const sql = typeof query === "string" ? query : query.query;
    const binds = (typeof query === "string" ? options.bind : query.bind) ?? [];
    statements.push([sql, binds]);
    if (sql.startsWith("SELECT count(")) {
      trace.push("count");
      return { count: remaining };
    }
    if (sql.startsWith("SELECT") && sql.includes('"RevenueCatWebhookEvents"')) {
      trace.push("event-read");
      return event;
    }
    if (
      sql.startsWith("SELECT") &&
      sql.includes('"RevenueCatWebhookEventTargets"')
    ) {
      trace.push("targets-read");
      return targets;
    }
    if (sql.startsWith("SELECT") && sql.includes('"SupporterReconcileWorks"')) {
      trace.push("work-read");
      return work;
    }
    assert.ok(sql.startsWith("UPDATE"), sql);
    if (sql.includes('"RevenueCatWebhookEvents"')) {
      trace.push("event-update");
      return [options.instance, 1];
    }
    assert.ok(sql.includes('"RevenueCatWebhookEventTargets"'), sql);
    if (options.instance.status === "succeeded") {
      trace.push("target-success");
      if (rejectTargetSuccess) throw Error("target success");
    } else {
      trace.push("target-failure");
      if (rejectTargetFailure) throw Error("target failure");
    }
    return [options.instance, 1];
  };

  const originalNow = utils.now;
  utils.now = () => {
    trace.push("model");
    assert.ok(modelDates.length > 0);
    return new Date(modelDates.shift());
  };

  // reset one source case without changing the captured model implementation
  const reset = () => {
    trace.length = 0;
    statements.length = 0;
    sourceDates.length = 0;
    sourceNow.length = 0;
    modelDates.length = 0;
    event = buildEvent();
    targets = [];
    work = null;
    remaining = 0;
    runFailure = false;
    rejectTargetSuccess = false;
    rejectTargetFailure = false;
  };

  // emit deterministic SQL and trace evidence for one completed source case
  const emit = (label) => {
    console.log(
      `REVENUECAT_PROCESSOR_TRACE\t${label}\t${JSON.stringify(trace)}`
    );
    for (const [sql, binds] of statements)
      console.log(
        `REVENUECAT_PROCESSOR_SQL\t${label}\t${JSON.stringify(sql)}\t${JSON.stringify(binds)}`
      );
  };

  try {
    reset();
    event = null;
    await processRevenueCatWebhookEvent(eventId);
    emit("missing");

    reset();
    event = buildEvent({ status: "succeeded" });
    await processRevenueCatWebhookEvent(eventId);
    emit("succeeded");

    reset();
    targets = [buildTarget()];
    work = buildWork();
    modelDates.push(10, 20, 30);
    sourceDates.push(21, 22);
    await processRevenueCatWebhookEvent(eventId);
    assert.equal(event.status, "succeeded");
    assert.equal(targets[0].status, "succeeded");
    emit("complete");

    reset();
    event = buildEvent({ status: "processing" });
    targets = [
      buildTarget({ status: "failed", errorCode: "reconcile_failed" }),
    ];
    runFailure = true;
    remaining = 1;
    modelDates.push(40, 50, 60);
    sourceNow.push(1000);
    await processRevenueCatWebhookEvent(eventId);
    assert.equal(event.nextAttemptAt.getTime(), 31_000);
    emit("unchanged-failure");

    reset();
    targets = [buildTarget()];
    work = null;
    remaining = 1;
    modelDates.push(70, 80);
    sourceNow.push(2000);
    await processRevenueCatWebhookEvent(eventId);
    emit("missing-work");

    reset();
    targets = [buildTarget()];
    work = buildWork();
    remaining = 1;
    rejectTargetSuccess = true;
    modelDates.push(90, 91, 92, 93);
    sourceDates.push(90);
    sourceNow.push(3000);
    await processRevenueCatWebhookEvent(eventId);
    assert.equal(targets[0].status, "failed");
    assert.equal(targets[0].completedAt.getTime(), 90);
    emit("success-rejected");

    reset();
    targets = [buildTarget()];
    runFailure = true;
    rejectTargetFailure = true;
    modelDates.push(100, 101);
    await assert.rejects(
      processRevenueCatWebhookEvent(eventId),
      /target failure/
    );
    emit("failure-rejected");

    reset();
    targets = [
      buildTarget({ customerId: "00000000-0000-4000-8000-000000000008" }),
      buildTarget(),
    ];
    work = buildWork({ completedGeneration: "9007199254740992" });
    remaining = 2;
    modelDates.push(110, 111);
    sourceNow.push(4000);
    await processRevenueCatWebhookEvent(eventId);
    assert.deepEqual(
      trace.filter((item) => item.startsWith("run:")),
      [
        "run:00000000-0000-4000-8000-000000000008",
        "run:00000000-0000-4000-8000-000000000007",
      ]
    );
    emit("target-order");
  } finally {
    utils.now = originalNow;
    await sequelize.close();
  }
  console.log("Actual RevenueCat webhook processor: 8 source cases");
}

observe().catch((error) => {
  console.error(error);
  process.exitCode = 1;
});
