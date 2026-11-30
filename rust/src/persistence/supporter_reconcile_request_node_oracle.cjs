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
const customerId = "00000000-0000-4000-8000-000000000007";
const providerProjectKey = "fixture-project";
const createModelDate = new Date("2026-11-25T12:30:00.000Z");
const updateModelDate = new Date("2026-11-25T12:34:56.789Z");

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

// initialize the installed sequelize model without opening a connection
function actualModel(sequelize) {
  const source = parse("server/models/SupporterReconcileWork.ts");
  const init = source.statements.filter(
    (node) =>
      ts.isExpressionStatement(node) &&
      ts.isCallExpression(node.expression) &&
      node.expression.expression.getText(source) ===
        "SupporterReconcileWork.init"
  );
  assert.equal(init.length, 1);
  return compile(
    [
      declaration(source, "SupporterReconcileWork"),
      init[0].getText(source),
    ].join("\n"),
    { DataTypes, Model, db: sequelize }
  ).SupporterReconcileWork;
}

// compile only the two reviewed reconcile request source functions
function actualRequestFunctions(bindings) {
  const source = parse("server/lib/supporter.ts");
  const names = [
    "requestSupporterReconcileInTransaction",
    "requestSupporterReconcile",
  ];
  return compile(
    `${names.map((name) => declaration(source, name)).join("\n")}\nexport { ${names.join(", ")} };`,
    bindings
  );
}

// replace fixture literals only after the installed query generator renders them
function preparedCompositeRead(text) {
  return text
    .replace(`'${customerId}'`, "$1")
    .replace("'production'", "$2")
    .replace(`'${providerProjectKey}'`, "$3");
}

// execute actual source branches and installed sequelize sql without external effects
async function observe() {
  const sequelize = new Sequelize("postgres://x:x@127.0.0.1:1/x", {
    dialect: "postgres",
    logging: false,
  });
  sequelize.connectionManager.getConnection = async () =>
    assert.fail("database connection forbidden");
  const SupporterReconcileWork = actualModel(sequelize);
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
  let lockedWork = null;
  let createMissing = false;
  let insertConflict = false;
  let recoveryPresent = true;
  let unlockedReads = 0;
  let uniqueConflict = null;
  let updateFailure = false;

  // sample explicit source dates independently from model timestamps
  class SourceDate extends Date {
    constructor(...args) {
      // preserve explicit dates used to construct inert rows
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

  // build a complete inert locked model instance
  const row = ({
    errorCode = "old-error",
    leaseExpiresAt = null,
    nextAttemptAt = new Date("2026-11-25T11:00:00.000Z"),
    requestedAt = null,
    requestedGeneration = "9007199254740993",
    state = "idle",
  } = {}) =>
    SupporterReconcileWork.build(
      {
        attemptCount: 0,
        claimedGeneration: "0",
        completedAt: null,
        completedGeneration: "0",
        createdAt: createModelDate,
        customerId,
        environment: "production",
        errorCode,
        leaseExpiresAt,
        leaseToken: null,
        nextAttemptAt,
        providerProjectKey,
        requestedAt,
        requestedGeneration,
        startedAt: null,
        state,
        updatedAt: createModelDate,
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

  const request = actualRequestFunctions({
    Date: SourceDate,
    REVENUECAT_PROVIDER_PROJECT_KEY: providerProjectKey,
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
    // preserve the installed nested savepoint used by findorcreate
    if (text.startsWith("SAVEPOINT")) {
      trace.push("savepoint");
      return undefined;
    }
    // preserve rollback evidence only for a failed nested operation
    if (text.startsWith("ROLLBACK TO SAVEPOINT")) {
      trace.push("rollback-savepoint");
      return undefined;
    }
    // return absence or presence for the initial unlocked lookup
    if (
      text.startsWith("SELECT") &&
      text.includes('FROM "SupporterReconcileWorks"') &&
      !text.includes("FOR UPDATE")
    ) {
      const recoveryRead = unlockedReads++ > 0;
      trace.push(recoveryRead ? "recovery-find" : "find");
      // retain one deterministic installed initial read
      if (!statements.has("find")) {
        statements.set("find", { binds, text: preparedCompositeRead(text) });
      }
      // the first missing read advances to the insert attempt
      if (!recoveryRead) {
        return createMissing ? null : (lockedWork ?? row());
      }
      return recoveryPresent ? lockedWork : null;
    }
    // preserve the actual postgres findorcreate exception wrapper
    if (options.type === "INSERT") {
      const inner = text.match(
        /BEGIN (INSERT INTO .*?) RETURNING \* INTO response;/s
      );
      assert(inner, "missing installed insert body");
      // retain one complete installed insert body
      if (!statements.has("insert-source")) {
        statements.set("insert-source", { binds, text: inner[1] });
      }
      // expose the installed unique recovery branch
      if (insertConflict) {
        trace.push("insert-conflict");
        throw uniqueConflict;
      }
      trace.push("insert");
      return [options.instance, 1];
    }
    // return the exact locked composite row
    if (text.startsWith("SELECT") && text.includes("FOR UPDATE")) {
      trace.push("lock");
      statements.set("lock", { binds, text: preparedCompositeRead(text) });
      return lockedWork;
    }
    // capture installed dirty-field order and typed bind serialization
    if (text.startsWith('UPDATE "SupporterReconcileWorks"')) {
      trace.push("update");
      // retain the complete first dirty-field case for differential evidence
      if (!statements.has("update")) {
        statements.set("update", { binds, text });
      }
      // isolate the source update rejection path
      if (updateFailure) throw new Error("update");
      return [options.instance, 1];
    }
    assert.fail(`unexpected reconcile request SQL: ${text}`);
  };

  // configure one source case without sharing clocks or dirty model state
  const configure = ({
    dates,
    model,
    work,
    missing = false,
    conflict = false,
    recovered = true,
    failUpdate = false,
  }) => {
    sourceDates = dates.map((value) => new Date(value));
    modelDates = model.map((value) => new Date(value));
    lockedWork = work;
    createMissing = missing;
    insertConflict = conflict;
    recoveryPresent = recovered;
    unlockedReads = 0;
    uniqueConflict = new UniqueConstraintError({
      fields: { customerId, environment: "production", providerProjectKey },
      message: "synthetic unique conflict",
    });
    updateFailure = failUpdate;
    transaction.savepoints.length = 0;
  };

  const first = "2026-11-25T12:00:00.000Z";
  const second = "2026-11-25T12:00:00.002Z";
  const third = "2026-11-25T12:00:00.003Z";
  const fourth = "2026-11-25T12:00:00.004Z";

  // idle caller path skips the lease clock and keeps bigint precision
  configure({
    dates: [first, second, third],
    model: [updateModelDate],
    work: row(),
  });
  let generation = await request.requestSupporterReconcileInTransaction(
    customerId,
    "production",
    providerProjectKey,
    transaction
  );
  assert.equal(generation, "9007199254740994");
  assert.deepEqual(trace.splice(0), [
    `clock:${Date.parse(first)}`,
    "savepoint",
    "find",
    "lock",
    `clock:${Date.parse(second)}`,
    `clock:${Date.parse(third)}`,
    `model-clock:${updateModelDate.getTime()}`,
    "update",
  ]);

  // active running lease samples a distinct clock and keeps running
  configure({
    dates: [first, second, third, fourth],
    model: [updateModelDate],
    work: row({
      errorCode: null,
      leaseExpiresAt: new Date("2026-11-25T12:00:00.003Z"),
      nextAttemptAt: new Date(third),
      requestedAt: new Date(fourth),
      state: "running",
    }),
  });
  generation = await request.requestSupporterReconcileInTransaction(
    customerId,
    "production",
    providerProjectKey,
    transaction
  );
  assert.equal(generation, "9007199254740994");
  assert.deepEqual(trace.splice(0), [
    `clock:${Date.parse(first)}`,
    "savepoint",
    "find",
    "lock",
    `clock:${Date.parse(second)}`,
    `clock:${Date.parse(third)}`,
    `clock:${Date.parse(fourth)}`,
    `model-clock:${updateModelDate.getTime()}`,
    "update",
  ]);

  // missing lease short-circuits its clock and moves running work to pending
  configure({
    dates: [first, second, third],
    model: [updateModelDate],
    work: row({ leaseExpiresAt: null, state: "running" }),
  });
  await request.requestSupporterReconcileInTransaction(
    customerId,
    "production",
    providerProjectKey,
    transaction
  );
  assert.equal(
    trace.splice(0).filter((effect) => effect.startsWith("clock:")).length,
    3
  );

  // absent work after findorcreate preserves the source error and skips clocks
  configure({ dates: [first], model: [], work: null });
  await assert.rejects(
    request.requestSupporterReconcileInTransaction(
      customerId,
      "production",
      providerProjectKey,
      transaction
    ),
    /Supporter reconcile work was unavailable/
  );
  assert.deepEqual(trace.splice(0), [
    `clock:${Date.parse(first)}`,
    "savepoint",
    "find",
    "lock",
  ]);

  // source update rejection stays inside caller transaction ownership
  configure({
    dates: [first, second, third],
    model: [updateModelDate],
    work: row(),
    failUpdate: true,
  });
  await assert.rejects(
    request.requestSupporterReconcileInTransaction(
      customerId,
      "production",
      providerProjectKey,
      transaction
    ),
    /update/
  );
  assert.equal(trace.splice(0).at(-1), "update");

  // public caller branch reuses transaction custody without begin or commit
  configure({
    dates: [first, second, third],
    model: [updateModelDate],
    work: row(),
  });
  generation = await request.requestSupporterReconcile(
    customerId,
    "production",
    providerProjectKey,
    transaction
  );
  assert.equal(generation, "9007199254740994");
  const callerTrace = trace.splice(0);
  assert.equal(callerTrace.at(0), `clock:${Date.parse(first)}`);
  assert.equal(callerTrace.at(-1), "update");
  assert(!callerTrace.includes("begin"));
  assert(!callerTrace.includes("commit"));

  // managed success owns begin and commit around the same helper
  configure({
    dates: [first, second, third],
    model: [updateModelDate],
    work: row(),
  });
  generation = await request.requestSupporterReconcile(
    customerId,
    "production"
  );
  assert.equal(generation, "9007199254740994");
  const managedTrace = trace.splice(0);
  assert.equal(managedTrace.at(0), "begin");
  assert.equal(managedTrace.at(-1), "commit");

  // managed rejection owns rollback and never retries
  configure({
    dates: [first, second, third],
    model: [updateModelDate],
    work: row(),
    failUpdate: true,
  });
  await assert.rejects(
    request.requestSupporterReconcile(
      customerId,
      "production",
      providerProjectKey
    ),
    /update/
  );
  const failedTrace = trace.splice(0);
  assert.equal(failedTrace.at(0), "begin");
  assert.equal(failedTrace.at(-1), "rollback");
  assert.equal(failedTrace.filter((effect) => effect === "begin").length, 1);

  // unique insert conflict rereads before the subsequent locked source read
  configure({
    dates: [first, second, third],
    model: [createModelDate, updateModelDate],
    work: row(),
    missing: true,
    conflict: true,
  });
  generation = await request.requestSupporterReconcileInTransaction(
    customerId,
    "production",
    providerProjectKey,
    transaction
  );
  assert.equal(generation, "9007199254740994");
  assert.deepEqual(trace.splice(0), [
    `clock:${Date.parse(first)}`,
    "savepoint",
    "find",
    `model-clock:${createModelDate.getTime()}`,
    "insert-conflict",
    "recovery-find",
    "lock",
    `clock:${Date.parse(second)}`,
    `clock:${Date.parse(third)}`,
    `model-clock:${updateModelDate.getTime()}`,
    "update",
  ]);

  // absent conflict recovery preserves the exact original unique error
  configure({
    dates: [first],
    model: [createModelDate],
    work: null,
    missing: true,
    conflict: true,
    recovered: false,
  });
  const originalConflict = uniqueConflict;
  await assert.rejects(
    request.requestSupporterReconcileInTransaction(
      customerId,
      "production",
      providerProjectKey,
      transaction
    ),
    (error) => error === originalConflict
  );
  assert.deepEqual(trace.splice(0), [
    `clock:${Date.parse(first)}`,
    "savepoint",
    "find",
    `model-clock:${createModelDate.getTime()}`,
    "insert-conflict",
    "recovery-find",
  ]);

  // missing initial row proves create defaults and a separate model clock
  configure({
    dates: [first, second, third],
    model: [createModelDate, updateModelDate],
    work: row({ requestedGeneration: "0" }),
    missing: true,
  });
  generation = await request.requestSupporterReconcileInTransaction(
    customerId,
    "production",
    providerProjectKey,
    transaction
  );
  assert.equal(generation, "1");
  assert.deepEqual(trace.splice(0), [
    `clock:${Date.parse(first)}`,
    "savepoint",
    "find",
    `model-clock:${createModelDate.getTime()}`,
    "insert",
    "lock",
    `clock:${Date.parse(second)}`,
    `clock:${Date.parse(third)}`,
    `model-clock:${updateModelDate.getTime()}`,
    "update",
  ]);

  utils.now = originalNow;
  await sequelize.close();

  // emit deterministic complete statement evidence for the checker
  for (const name of ["find", "insert-source", "lock", "update"]) {
    const statement = statements.get(name);
    assert(statement, name);
    console.log(
      `SUPPORTER_RECONCILE_REQUEST_SQL\t${name}\t${statement.text}\t${JSON.stringify(statement.binds)}`
    );
  }
  console.log("Actual supporter reconcile request: 11 source cases");
}

observe().catch((error) => {
  console.error(error);
  process.exitCode = 1;
});
