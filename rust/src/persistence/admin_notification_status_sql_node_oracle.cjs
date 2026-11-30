"use strict";

const assert = require("node:assert/strict");
const { createHash } = require("node:crypto");
const fs = require("node:fs");
const path = require("node:path");
const { compileFunction } = require("node:vm");
const { DataTypes, Model, Sequelize } = require("sequelize");
const utils = require("sequelize/lib/utils");
const ts = require("typescript");

const root = path.resolve(__dirname, "../../..");
const fixed = new Date("2026-11-25T12:34:56.789Z");
class FixedDate extends Date {
  // Freeze only source-owned default Date construction.
  constructor(value) {
    super(value === undefined ? fixed.getTime() : value);
  }
}

// Parse one exact source authority.
function parse(relative) {
  const filename = path.join(root, relative);
  return ts.createSourceFile(
    filename,
    fs.readFileSync(filename, "utf8"),
    ts.ScriptTarget.ES2022,
    true
  );
}

// Select one reviewed top-level declaration.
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

// Execute reviewed TypeScript with only closed inert bindings.
function compile(text, bindings) {
  const output = ts.transpileModule(text, {
    compilerOptions: {
      module: ts.ModuleKind.CommonJS,
      target: ts.ScriptTarget.ES2022,
      useDefineForClassFields: false,
    },
    reportDiagnostics: true,
  });
  assert.equal(output.diagnostics?.length ?? 0, 0);
  const exports = {};
  return (
    compileFunction(output.outputText, ["exports", ...Object.keys(bindings)])(
      exports,
      ...Object.values(bindings)
    ) ?? exports
  );
}

// Initialize both actual installed Sequelize models without an application DB.
function actualModels(sequelize) {
  const bindings = { DataTypes, Model, db: sequelize };
  const models = {};
  // initialize each exact model owner
  for (const [relative, name] of [
    ["server/models/NotificationControl.ts", "NotificationControl"],
    ["server/models/NotificationRuntimeStatus.ts", "NotificationRuntimeStatus"],
  ]) {
    const source = parse(relative);
    const init = source.statements.filter(
      (node) =>
        ts.isExpressionStatement(node) &&
        node.expression.expression?.getText(source) === `${name}.init`
    );
    assert.equal(init.length, 1, name);
    models[name] = compile(
      [declaration(source, name), init[0].getText(source)].join("\n"),
      bindings
    )[name];
  }
  return models;
}

// Load the actual policy and status services with their exact declarations.
function actualServices(
  sequelize,
  NotificationControl,
  NotificationRuntimeStatus
) {
  const policySource = parse("server/lib/admin/notificationPolicy.ts");
  const policy = compile(
    [
      ...[
        "notificationControlKey",
        "getNotificationPolicy",
        "setNotificationsPaused",
        "canSendNotification",
      ].map((name) => declaration(policySource, name)),
      "return { getNotificationPolicy, setNotificationsPaused, canSendNotification };",
    ].join("\n"),
    { NotificationControl }
  );
  const statusSource = parse("server/lib/admin/notificationStatus.ts");
  return {
    ...policy,
    ...compile(
      [
        ...[
          "NOTIFICATION_STATUS_TTL_MS",
          "defaultStatus",
          "isExpired",
          "resetExpired",
          "getLockedStatus",
          "updateStatus",
          "toDashboard",
          "getNotificationDashboard",
          "notificationQueued",
          "notificationDequeued",
          "notificationFinished",
        ].map((name) => declaration(statusSource, name)),
        "return { getNotificationDashboard, notificationQueued, notificationDequeued, notificationFinished };",
      ].join("\n"),
      {
        Date: FixedDate,
        db: sequelize,
        getNotificationPolicy: policy.getNotificationPolicy,
        NotificationRuntimeStatus,
      }
    ),
  };
}

// Reduce SQL to its full normalized statement plus logical binds.
function emit(label, statement) {
  process.stdout.write(
    `ADMIN_NOTIFICATION_SQL\t${label}\t${statement.text}\t${JSON.stringify(statement.binds)}\n`
  );
}

// Execute actual source owners and installed model paths without network or DB access.
async function observe() {
  const sequelize = new Sequelize("postgres://x:x@127.0.0.1:1/x", {
    dialect: "postgres",
    logging: false,
  });
  sequelize.connectionManager.getConnection = async () =>
    assert.fail("database connection forbidden");
  const { NotificationControl, NotificationRuntimeStatus } =
    actualModels(sequelize);
  const service = actualServices(
    sequelize,
    NotificationControl,
    NotificationRuntimeStatus
  );
  const statements = [];
  const trace = [];
  const transaction = {
    LOCK: { UPDATE: "UPDATE" },
    id: "fixture",
    async commit() {},
    async rollback() {},
  };
  sequelize.transaction = async (callback) => {
    // Sequelize findOrCreate requests an unmanaged internal transaction.
    if (typeof callback !== "function") {
      return transaction;
    }
    trace.push("begin");
    try {
      const result = await callback(transaction);
      trace.push("commit");
      return result;
    } catch (error) {
      trace.push("rollback");
      throw error;
    }
  };
  let controlPaused = false;
  const statusRow = (values = {}) =>
    NotificationRuntimeStatus.build(
      {
        channel: "push",
        expiresAt: new Date(fixed.getTime() + 60_000),
        inFlightCount: 3,
        queuedCount: 2,
        requestResult: "failed",
        createdAt: fixed,
        updatedAt: fixed,
        ...values,
      },
      { isNewRecord: false, raw: true }
    );
  let status = statusRow();
  const originalNow = utils.now;
  utils.now = () => fixed;
  sequelize.query = async (sql, options) => {
    const text = typeof sql === "string" ? sql : sql.query;
    const binds = (typeof sql === "string" ? options.bind : sql.bind) ?? [];
    statements.push({ text, binds });
    // return the exact singleton control fixture
    if (text.includes('FROM "NotificationControls"')) {
      return NotificationControl.build(
        {
          key: "global",
          paused: controlPaused,
          createdAt: fixed,
          updatedAt: fixed,
        },
        { isNewRecord: false, raw: true }
      );
    }
    // apply the control update to later reads
    if (text.includes('UPDATE "NotificationControls"')) {
      controlPaused = binds[0];
      return [options.instance, 1];
    }
    // return the current channel aggregate
    if (text.includes('FROM "NotificationRuntimeStatuses"')) {
      return status;
    }
    // acknowledge one inert aggregate update
    if (text.includes('UPDATE "NotificationRuntimeStatuses"')) {
      return [options.instance, 1];
    }
    assert.fail(`unexpected installed statement: ${text}`);
  };
  try {
    const dashboard = await service.getNotificationDashboard();
    assert.equal(dashboard.queued, 2);
    assert.equal(dashboard.inFlight, 3);
    assert.equal(dashboard.requestResult, "failed");
    assert.equal(await service.canSendNotification(), true);
    assert.deepEqual(await service.setNotificationsPaused(false), {
      paused: false,
    });
    assert.deepEqual(await service.setNotificationsPaused(true), {
      paused: true,
    });
    status = statusRow({ requestResult: null });
    await service.notificationQueued();
    status = statusRow({ queuedCount: -4, requestResult: null });
    await service.notificationDequeued();
    status = statusRow({
      inFlightCount: 0,
      queuedCount: 5,
      requestResult: null,
    });
    await service.notificationFinished("unavailable");
    assert.deepEqual(trace, [
      "begin",
      "commit",
      "begin",
      "commit",
      "begin",
      "commit",
    ]);
    process.stdout.write(
      `ADMIN_NOTIFICATION_SOURCE\t${JSON.stringify({ dashboard, paused: controlPaused })}\n`
    );

    const unique = new Map();
    // retain the final complete statement per operation class
    for (const statement of statements) {
      const key = statement.text.startsWith("SELECT")
        ? statement.text.includes("FOR UPDATE")
          ? "status-lock"
          : statement.text.includes("NotificationControls")
            ? "control-select"
            : "status-select"
        : statement.text.includes("NotificationControls")
          ? "control-update"
          : statement.text.includes('SET "queuedCount"=$1') &&
              !statement.text.includes('"inFlightCount"')
            ? "status-queued"
            : statement.text.includes('"requestResult"')
              ? "status-finished"
              : "status-dequeued";
      unique.set(key, statement);
    }
    // emit the closed operation set in stable order
    for (const label of [
      "control-select",
      "control-update",
      "status-select",
      "status-lock",
      "status-queued",
      "status-dequeued",
      "status-finished",
    ]) {
      assert.ok(unique.has(label), label);
      emit(label, unique.get(label));
    }

    // Capture both actual model inserts from forced absent paths.
    let insert;
    sequelize.query = async (sql, options) => {
      const text = typeof sql === "string" ? sql : sql.query;
      const binds = (typeof sql === "string" ? options.bind : sql.bind) ?? [];
      insert = { text, binds };
      return [options.instance, 1];
    };
    await NotificationControl.create({ key: "global", paused: false });
    emit("control-insert", insert);
    await NotificationRuntimeStatus.create({
      channel: "push",
      expiresAt: null,
      inFlightCount: 0,
      queuedCount: 0,
      requestResult: null,
    });
    emit("status-insert", insert);

    // Capture the complete expired reset statement independently.
    status = NotificationRuntimeStatus.build(
      {
        channel: "push",
        expiresAt: fixed,
        inFlightCount: 3,
        queuedCount: 2,
        requestResult: "failed",
        createdAt: fixed,
        updatedAt: fixed,
      },
      { isNewRecord: false, raw: true }
    );
    sequelize.query = async (sql, options) => {
      const text = typeof sql === "string" ? sql : sql.query;
      const binds = (typeof sql === "string" ? options.bind : sql.bind) ?? [];
      insert = { text, binds };
      return [options.instance, 1];
    };
    await status.update(
      {
        expiresAt: null,
        inFlightCount: 0,
        queuedCount: 0,
        requestResult: null,
      },
      { transaction }
    );
    emit("status-reset", insert);
  } finally {
    utils.now = originalNow;
  }
}

// Pin all installed runtime bytes used by the oracle.
function runtimeFiles() {
  const files = Object.keys(require.cache)
    .filter((file) => file.startsWith(`${root}/node_modules/`))
    .sort();
  const digest = createHash("sha256");
  // bind every loaded runtime file into one digest
  for (const file of files) {
    // bind the relative filename and exact content bytes
    digest.update(file.slice(root.length + 1));
    digest.update("\0");
    digest.update(createHash("sha256").update(fs.readFileSync(file)).digest());
  }
  process.stdout.write(
    `ADMIN_NOTIFICATION_RUNTIME\t${files.length}\t${digest.digest("hex")}\n`
  );
}

observe()
  .then(runtimeFiles)
  .catch((error) => {
    console.error(error);
    process.exitCode = 1;
  });
