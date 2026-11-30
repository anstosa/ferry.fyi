"use strict";

const assert = require("node:assert/strict");
const fs = require("node:fs");
const path = require("node:path");
const { compileFunction } = require("node:vm");
const {
  DataTypes,
  Model,
  Sequelize,
  UniqueConstraintError,
} = require("sequelize");
const utils = require("sequelize/lib/utils");
const ts = require("typescript");

const root = path.resolve(__dirname, "../../..");
const firstId = "00000000-0000-4000-8000-000000000007";
const secondId = "00000000-0000-4000-8000-000000000009";
const eventId = "fixture-event";
const providerProjectKey = "revenuecat-primary";
const bodyHash = "a".repeat(64);
const eventModelDate = new Date("2026-11-25T12:30:00.000Z");
const reconcileModelDate = new Date("2026-11-25T12:31:00.000Z");
const targetModelDate = new Date("2026-11-25T12:32:00.000Z");

// read one exact current typescript source file
function parse(relative) {
  const filename = path.join(root, relative);
  return ts.createSourceFile(
    filename,
    fs.readFileSync(filename, "utf8"),
    ts.ScriptTarget.ES2022,
    true
  );
}

// extract one exact top-level source declaration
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

// transpile reviewed declarations with only explicit inert bindings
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
  compileFunction(result.outputText, ["exports", ...Object.keys(bindings)])(
    exports,
    ...Object.values(bindings)
  );
  return exports;
}

// initialize one installed sequelize model without opening a connection
function actualModel(sequelize, relative, name) {
  const source = parse(relative);
  const init = source.statements.filter(
    (node) =>
      ts.isExpressionStatement(node) &&
      ts.isCallExpression(node.expression) &&
      node.expression.expression.getText(source) === `${name}.init`
  );
  assert.equal(init.length, 1, `${name}.init`);
  return compile(
    [declaration(source, name), init[0].getText(source)].join("\n"),
    { DataTypes, Model, db: sequelize }
  )[name];
}

// compile only the reviewed source functions used by webhook ingestion
function actualIngestFunctions(bindings) {
  const source = parse("server/lib/supporter.ts");
  const names = [
    "requestSupporterReconcileInTransaction",
    "requestSupporterReconcile",
    "ingestRevenueCatWebhook",
  ];
  return compile(
    `${names.map((name) => declaration(source, name)).join("\n")}\nexport { ${names.join(", ")} };`,
    bindings
  );
}

// replace fixture literals only after the installed generator renders them
function preparedEventRead(text) {
  return text
    .replace(`'${eventId}'`, "$1")
    .replace(`'${providerProjectKey}'`, "$2");
}

// replace one customer fixture literal in the installed primary-key read
function preparedCustomerRead(text) {
  return text.replace(`'${secondId}'`, "$1");
}

// replace reconcile fixture literals in exact where-clause order
function preparedReconcileRead(text) {
  return text
    .replace(`'${secondId}'`, "$1")
    .replace("'production'", "$2")
    .replace(`'${providerProjectKey}'`, "$3");
}

// execute actual source branches and installed sequelize sql without effects
async function observe() {
  const sequelize = new Sequelize("postgres://x:x@127.0.0.1:1/x", {
    dialect: "postgres",
    logging: false,
  });
  sequelize.connectionManager.getConnection = async () =>
    assert.fail("database connection forbidden");
  const RevenueCatWebhookEvent = actualModel(
    sequelize,
    "server/models/RevenueCatWebhookEvent.ts",
    "RevenueCatWebhookEvent"
  );
  const RevenueCatWebhookEventTarget = actualModel(
    sequelize,
    "server/models/RevenueCatWebhookEventTarget.ts",
    "RevenueCatWebhookEventTarget"
  );
  const SupporterCustomer = actualModel(
    sequelize,
    "server/models/SupporterCustomer.ts",
    "SupporterCustomer"
  );
  const SupporterReconcileWork = actualModel(
    sequelize,
    "server/models/SupporterReconcileWork.ts",
    "SupporterReconcileWork"
  );
  const trace = [];
  const statements = new Map();
  const transaction = {
    LOCK: { UPDATE: "UPDATE" },
    connection: {},
    id: "fixture",
    savepoints: [],
    sequelize,
  };
  let sourceDates = [];
  let modelDates = [];
  let eventMissing = false;
  let eventConflict = false;
  let eventRecoveryPresent = true;
  let eventHash = bodyHash;
  let eventReads = 0;
  let customers = new Map();
  let lockedWork = null;
  let uniqueConflict = null;

  // sample explicit source dates independently from model timestamps
  class SourceDate extends Date {
    constructor(...args) {
      // preserve dates used to construct inert rows
      if (args.length > 0) {
        super(...args);
        return;
      }
      const value = sourceDates.shift();
      assert(value, "unexpected source Date");
      trace.push(`clock:${value.getTime()}`);
      super(value.getTime());
    }
  }

  // build one complete inert webhook event instance
  const eventRow = () =>
    RevenueCatWebhookEvent.build(
      {
        appId: "fixture-app",
        attemptCount: 0,
        bodyHash: eventHash,
        createdAt: eventModelDate,
        environment: "production",
        errorCode: null,
        eventId,
        eventTimestamp: new Date("2026-11-25T12:00:00.000Z"),
        eventType: "RENEWAL",
        nextAttemptAt: new Date("2026-11-25T12:00:00.001Z"),
        processedAt: null,
        providerProjectKey,
        status: "pending",
        updatedAt: eventModelDate,
      },
      { isNewRecord: false, raw: true }
    );

  // build one complete inert supporter customer instance
  const customerRow = (id) =>
    SupporterCustomer.build(
      {
        adsEnabled: false,
        createdAt: eventModelDate,
        detachedAt: null,
        id,
        runtimeProjectionGeneration: "0",
        subject: null,
        updatedAt: eventModelDate,
      },
      { isNewRecord: false, raw: true }
    );

  // build one complete inert locked reconcile-work instance
  const workRow = () =>
    SupporterReconcileWork.build(
      {
        attemptCount: 0,
        claimedGeneration: "0",
        completedAt: null,
        completedGeneration: "0",
        createdAt: eventModelDate,
        customerId: secondId,
        environment: "production",
        errorCode: null,
        leaseExpiresAt: null,
        leaseToken: null,
        nextAttemptAt: new Date("2026-11-25T11:00:00.000Z"),
        providerProjectKey,
        requestedAt: null,
        requestedGeneration: "9007199254740993",
        startedAt: null,
        state: "idle",
        updatedAt: eventModelDate,
      },
      { isNewRecord: false, raw: true }
    );

  // preserve only the public managed transaction boundary
  const managedDb = {
    async transaction(callback) {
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
  };

  const source = actualIngestFunctions({
    Date: SourceDate,
    REVENUECAT_PROVIDER_PROJECT_KEY: providerProjectKey,
    RevenueCatWebhookEvent,
    RevenueCatWebhookEventTarget,
    SupporterCustomer,
    SupporterReconcileWork,
    db: managedDb,
  });
  const originalNow = utils.now;
  utils.now = () => {
    const value = modelDates.shift();
    assert(value, "unexpected model timestamp");
    trace.push(`model-clock:${value.getTime()}`);
    return value;
  };
  sequelize.query = async (sql, options = {}) => {
    const text = typeof sql === "string" ? sql : sql.query;
    const binds = (typeof sql === "string" ? options.bind : sql.bind) ?? [];
    assert.equal(options.transaction?.id, transaction.id);
    // preserve installed nested savepoints used by both findorcreate calls
    if (text.startsWith("SAVEPOINT")) {
      trace.push("savepoint");
      return undefined;
    }
    // preserve nested rollback evidence for a failed insert operation
    if (text.startsWith("ROLLBACK TO SAVEPOINT")) {
      trace.push("rollback-savepoint");
      return undefined;
    }
    // return absence or presence for the webhook event lookup
    if (
      text.startsWith("SELECT") &&
      text.includes('FROM "RevenueCatWebhookEvents"')
    ) {
      const recovery = eventReads++ > 0;
      trace.push(recovery ? "event-recovery" : "event-find");
      if (!statements.has("event-find")) {
        statements.set("event-find", {
          binds,
          text: preparedEventRead(text),
        });
      }
      if (!recovery) return eventMissing ? null : eventRow();
      return eventRecoveryPresent ? eventRow() : null;
    }
    // preserve installed exception wrappers for event and reconcile creates
    if (options.type === "INSERT" && text.includes("pg_temp.testfunc")) {
      const inner = text.match(
        /BEGIN (INSERT INTO .*?) RETURNING \* INTO response;/s
      );
      assert(inner, "missing installed insert body");
      if (inner[1].includes('"RevenueCatWebhookEvents"')) {
        trace.push(eventConflict ? "event-insert-conflict" : "event-insert");
        const key = inner[1].includes('"processedAt"')
          ? "event-terminal-insert-source"
          : "event-insert-source";
        if (!statements.has(key)) {
          statements.set(key, { binds, text: inner[1] });
        }
        if (eventConflict) throw uniqueConflict;
        return [options.instance, 1];
      }
      assert.fail(`unexpected findorcreate insert: ${inner[1]}`);
    }
    // return the source primary-key customer projection
    if (
      text.startsWith("SELECT") &&
      text.includes('FROM "SupporterCustomers"')
    ) {
      const id = text.includes(firstId) ? firstId : secondId;
      trace.push(`customer:${id}`);
      if (id === secondId && !statements.has("customer-find")) {
        statements.set("customer-find", {
          binds,
          text: preparedCustomerRead(text),
        });
      }
      return customers.get(id) ?? null;
    }
    // return the exact installed reconcile-work read
    if (
      text.startsWith("SELECT") &&
      text.includes('FROM "SupporterReconcileWorks"')
    ) {
      const locked = text.includes("FOR UPDATE");
      trace.push(locked ? "work-lock" : "work-find");
      if (locked && !statements.has("work-lock")) {
        statements.set("work-lock", {
          binds,
          text: preparedReconcileRead(text),
        });
      }
      return lockedWork;
    }
    // capture the installed reconcile dirty-field update
    if (text.startsWith('UPDATE "SupporterReconcileWorks"')) {
      trace.push("work-update");
      if (!statements.has("work-update")) {
        statements.set("work-update", { binds, text });
      }
      return [options.instance, 1];
    }
    // capture the direct event-target model insert
    if (text.startsWith('INSERT INTO "RevenueCatWebhookEventTargets"')) {
      trace.push("target-insert");
      if (!statements.has("target-insert-source")) {
        statements.set("target-insert-source", { binds, text });
      }
      return [options.instance, 1];
    }
    assert.fail(`unexpected webhook inbox SQL: ${text}`);
  };

  // configure one source case without sharing clocks or model instances
  const configure = ({
    dates,
    model,
    missing = false,
    conflict = false,
    recovered = true,
    hash = bodyHash,
    customerEntries = [],
    work = null,
  }) => {
    sourceDates = dates.map((value) => new Date(value));
    modelDates = model.map((value) => new Date(value));
    eventMissing = missing;
    eventConflict = conflict;
    eventRecoveryPresent = recovered;
    eventHash = hash;
    eventReads = 0;
    customers = new Map(customerEntries);
    lockedWork = work;
    uniqueConflict = new UniqueConstraintError({
      fields: { eventId, providerProjectKey },
      message: "synthetic unique conflict",
    });
    transaction.savepoints.length = 0;
  };

  const first = "2026-11-25T12:00:00.001Z";
  const second = "2026-11-25T12:00:00.002Z";
  const third = "2026-11-25T12:00:00.003Z";
  const fourth = "2026-11-25T12:00:00.004Z";
  const baseEnvelope = {
    appId: "fixture-app",
    environment: "production",
    eventId,
    eventTimestamp: new Date("2026-11-25T12:00:00.000Z"),
    eventType: "RENEWAL",
  };

  // zero-target creation evaluates both explicit dates and terminal defaults
  configure({
    dates: [first, second],
    model: [eventModelDate],
    missing: true,
  });
  let result = await source.ingestRevenueCatWebhook(
    { ...baseEnvelope, appUserIds: [] },
    bodyHash
  );
  assert.deepEqual(result, { duplicate: false, eventId });
  assert.deepEqual(trace.splice(0), [
    "begin",
    `clock:${Date.parse(first)}`,
    `clock:${Date.parse(second)}`,
    "savepoint",
    "event-find",
    `model-clock:${eventModelDate.getTime()}`,
    "event-insert",
    "commit",
  ]);

  // nonzero creation processes sorted customers and reuses its transaction
  configure({
    dates: [first, second, third, fourth],
    model: [eventModelDate, reconcileModelDate, targetModelDate],
    missing: true,
    customerEntries: [[secondId, customerRow(secondId)]],
    work: workRow(),
  });
  result = await source.ingestRevenueCatWebhook(
    { ...baseEnvelope, appUserIds: [firstId, secondId] },
    bodyHash
  );
  assert.deepEqual(result, { duplicate: false, eventId });
  assert.deepEqual(trace.splice(0), [
    "begin",
    `clock:${Date.parse(first)}`,
    "savepoint",
    "event-find",
    `model-clock:${eventModelDate.getTime()}`,
    "event-insert",
    `customer:${firstId}`,
    `customer:${secondId}`,
    `clock:${Date.parse(second)}`,
    "savepoint",
    "work-find",
    "work-lock",
    `clock:${Date.parse(third)}`,
    `clock:${Date.parse(fourth)}`,
    `model-clock:${reconcileModelDate.getTime()}`,
    "work-update",
    `model-clock:${targetModelDate.getTime()}`,
    "target-insert",
    "commit",
  ]);

  // exact duplicates return before customer selection
  configure({ dates: [first], model: [] });
  result = await source.ingestRevenueCatWebhook(
    { ...baseEnvelope, appUserIds: [secondId] },
    bodyHash
  );
  assert.deepEqual(result, { duplicate: true, eventId });
  assert.deepEqual(trace.splice(0), [
    "begin",
    `clock:${Date.parse(first)}`,
    "savepoint",
    "event-find",
    "commit",
  ]);

  // body collisions reject before customer selection and roll back
  configure({ dates: [first], model: [], hash: "b".repeat(64) });
  await assert.rejects(
    source.ingestRevenueCatWebhook(
      { ...baseEnvelope, appUserIds: [secondId] },
      bodyHash
    ),
    /RevenueCat event id reused with a different body/
  );
  assert.deepEqual(trace.splice(0), [
    "begin",
    `clock:${Date.parse(first)}`,
    "savepoint",
    "event-find",
    "rollback",
  ]);

  // installed findorcreate rereads after a composite unique race
  configure({
    dates: [first],
    model: [eventModelDate],
    missing: true,
    conflict: true,
  });
  result = await source.ingestRevenueCatWebhook(
    { ...baseEnvelope, appUserIds: [secondId] },
    bodyHash
  );
  assert.deepEqual(result, { duplicate: true, eventId });
  assert.deepEqual(trace.splice(0), [
    "begin",
    `clock:${Date.parse(first)}`,
    "savepoint",
    "event-find",
    `model-clock:${eventModelDate.getTime()}`,
    "event-insert-conflict",
    "event-recovery",
    "commit",
  ]);

  // absent conflict recovery preserves the exact original unique error
  configure({
    dates: [first],
    model: [eventModelDate],
    missing: true,
    conflict: true,
    recovered: false,
  });
  const originalConflict = uniqueConflict;
  await assert.rejects(
    source.ingestRevenueCatWebhook(
      { ...baseEnvelope, appUserIds: [secondId] },
      bodyHash
    ),
    (error) => error === originalConflict
  );
  assert.equal(trace.splice(0).at(-1), "rollback");

  utils.now = originalNow;
  await sequelize.close();

  // emit deterministic complete installed statement evidence
  for (const name of [
    "event-find",
    "event-insert-source",
    "event-terminal-insert-source",
    "customer-find",
    "work-lock",
    "work-update",
    "target-insert-source",
  ]) {
    const statement = statements.get(name);
    assert(statement, name);
    console.log(
      `REVENUECAT_WEBHOOK_INBOX_SQL\t${name}\t${statement.text}\t${JSON.stringify(statement.binds)}`
    );
  }
  console.log("Actual RevenueCat webhook inbox: 6 source cases");
}

observe().catch((error) => {
  console.error(error);
  process.exitCode = 1;
});
