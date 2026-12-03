"use strict";

const assert = require("node:assert/strict");
const crypto = require("node:crypto");
const fs = require("node:fs");
const path = require("node:path");
const { compileFunction } = require("node:vm");
const ts = require("typescript");
const { DataTypes, Model, Op, Sequelize } = require("sequelize");

const ROOT = path.resolve(__dirname, "../../..");
const RUST_SOURCE = path.join(
  ROOT,
  "rust/src/persistence/admin_feature_policy_sql.rs"
);

// Parse one exact TypeScript owner into its current syntax tree.
function parse(relativePath) {
  const filename = path.join(ROOT, relativePath);
  return ts.createSourceFile(
    filename,
    fs.readFileSync(filename, "utf8"),
    ts.ScriptTarget.ES2022,
    true
  );
}

// Load one actual TypeScript module against a closed explicit dependency set.
function loadTypeScript(relativePath, dependencies) {
  const filename = path.join(ROOT, relativePath);
  const result = ts.transpileModule(fs.readFileSync(filename, "utf8"), {
    compilerOptions: {
      esModuleInterop: true,
      module: ts.ModuleKind.CommonJS,
      target: ts.ScriptTarget.ES2022,
      useDefineForClassFields: false,
    },
    fileName: filename,
    reportDiagnostics: true,
  });
  // syntax failures invalidate rather than weaken the source oracle.
  if (result.diagnostics?.length) {
    throw new Error(
      result.diagnostics
        .map((diagnostic) =>
          ts.flattenDiagnosticMessageText(diagnostic.messageText, "\n")
        )
        .join("\n")
    );
  }
  const module = { exports: {} };
  // admit only dependencies explicitly reviewed for this source owner.
  function load(specifier) {
    // undeclared runtime imports fail closed before any observation.
    if (!Object.hasOwn(dependencies, specifier)) {
      throw new Error(`unreviewed feature-policy dependency: ${specifier}`);
    }
    return dependencies[specifier];
  }
  compileFunction(
    result.outputText,
    ["exports", "require", "module", "__filename", "__dirname"],
    { filename }
  )(module.exports, load, module, filename, path.dirname(filename));
  return module.exports;
}

// Compile one actual Sequelize model without importing the live database owner.
function actualModel(sequelize, name) {
  const source = parse(`server/models/${name}.ts`);
  const statements = source.statements.filter(
    (node) =>
      (ts.isClassDeclaration(node) && node.name?.text === name) ||
      (ts.isExpressionStatement(node) &&
        ts.isCallExpression(node.expression) &&
        node.expression.expression.getText(source) === `${name}.init`)
  );
  assert.equal(statements.length, 2, name);
  const result = ts.transpileModule(
    statements.map((node) => node.getText(source)).join("\n"),
    {
      compilerOptions: {
        module: ts.ModuleKind.CommonJS,
        target: ts.ScriptTarget.ES2015,
        useDefineForClassFields: false,
      },
      reportDiagnostics: true,
    }
  );
  assert.equal(result.diagnostics?.length ?? 0, 0);
  const exports = {};
  compileFunction(result.outputText, ["exports", "DataTypes", "Model", "db"])(
    exports,
    DataTypes,
    Model,
    sequelize
  );
  return exports[name];
}

// Retain SQL text and positional binds from either Sequelize representation.
function capturedQuery(sql) {
  return typeof sql === "string"
    ? { bind: undefined, sql }
    : { bind: sql.bind, sql: sql.query };
}

// Extract one reviewed Rust raw or ordinary string constant.
function rustSql(name) {
  const source = fs.readFileSync(RUST_SOURCE, "utf8");
  const raw = new RegExp(
    `pub const ${name}: &str\\s*=\\s*r#"([\\s\\S]*?)"#;`
  ).exec(source);
  // prefer the exact raw constant used for SQL statements.
  if (raw) {
    return raw[1];
  }
  const ordinary = new RegExp(
    `pub const ${name}: &str\\s*=\\s*"([^"]*)";`
  ).exec(source);
  // every compared constant must remain directly reviewable.
  if (!ordinary) {
    throw new Error(`missing Rust SQL constant ${name}`);
  }
  return ordinary[1];
}

// Replace exactly one installed literal with one reviewed positional bind.
function bindLiteral(sql, literal, placeholder) {
  const pieces = sql.split(literal);
  // multiple or absent occurrences indicate source query drift.
  if (pieces.length !== 2) {
    throw new Error(`unexpected literal count for ${literal}: ${sql}`);
  }
  return pieces.join(placeholder);
}

// Hash complete normalized SQL without flooding the bounded observation protocol.
function sqlDigest(sql) {
  return crypto.createHash("sha256").update(sql).digest("hex").slice(0, 16);
}

// Replace one generated managed timestamp with a stable logical bind marker.
function normalizedTimestamp(value) {
  assert.equal(typeof value, "string");
  assert.match(value, /^\d{4}-\d{2}-\d{2} \d{2}:\d{2}:\d{2}\.\d{3} \+00:00$/);
  return "timestamp";
}

// Verify and normalize the complete dirty-model update bind list.
function normalizedUpdateBinds(bind) {
  assert.ok(Array.isArray(bind));
  assert.equal(bind.length, 3);
  return [bind[0], normalizedTimestamp(bind[1]), bind[2]];
}

// Lower the exact installed multi-row insert to the reviewed array-bind form.
function normalizedAllowlistInsert(sql) {
  const match =
    /^INSERT INTO "FeatureFlagAllowlists" \("name","subject","createdAt","updatedAt"\) VALUES \('([^']+)','([^']+)','([^']+)','([^']+)'\),\('([^']+)','([^']+)','([^']+)','([^']+)'\) RETURNING "name","subject","createdAt","updatedAt";$/u.exec(
      sql
    );
  assert.ok(match, sql);
  const [, firstName, firstSubject, firstCreated, firstUpdated] = match;
  const [, , , , , secondName, secondSubject, secondCreated, secondUpdated] =
    match;
  assert.deepEqual(
    [
      firstName,
      firstSubject,
      firstCreated,
      firstUpdated,
      secondName,
      secondSubject,
      secondCreated,
      secondUpdated,
    ],
    [
      "leaderboards",
      "subject-a",
      firstCreated,
      firstCreated,
      "leaderboards",
      "subject-b",
      firstCreated,
      firstCreated,
    ]
  );
  normalizedTimestamp(firstCreated);
  return {
    logicalBinds: [firstName, [firstSubject, secondSubject], "timestamp"],
    sql: 'INSERT INTO "FeatureFlagAllowlists" ("name","subject","createdAt","updatedAt") SELECT $1, subject, $3, $3 FROM UNNEST($2::text[]) AS input(subject)',
  };
}

// Compare one normalized actual query to its exact Rust constant and emit evidence.
function observeSql(caseName, actual, constantName, logicalBinds) {
  const expected = rustSql(constantName);
  assert.equal(actual, expected, caseName);
  process.stdout.write(
    [
      "ADMIN_FEATURE_POLICY_SQL",
      caseName,
      sqlDigest(actual),
      JSON.stringify(logicalBinds),
    ].join("\t") + "\n"
  );
}

// Construct inert actual models and capture their installed statement text.
async function observeInstalledSql() {
  const sequelize = new Sequelize(
    "postgres://fixture:fixture@127.0.0.1:1/fixture",
    { dialect: "postgres", logging: false }
  );
  sequelize.connectionManager.getConnection = async () =>
    assert.fail("database connection forbidden");
  const FeatureFlag = actualModel(sequelize, "FeatureFlag");
  const FeatureFlagAllowlist = actualModel(sequelize, "FeatureFlagAllowlist");
  const queries = [];
  let selectRow = null;
  sequelize.query = async (sql, options) => {
    queries.push({ options, ...capturedQuery(sql) });
    // instance updates expect their instance and affected-row count.
    if (options.type === "UPDATE") {
      return [options.instance, 1];
    }
    // bulk deletion reports one affected row without executing SQL.
    if (options.type === "BULKDELETE") {
      return 1;
    }
    // bulk creation expects the returned rows collection.
    if (options.type === "INSERT") {
      return [[], 1];
    }
    // locked reload receives one exact persisted model row.
    if (options.plain) {
      return selectRow;
    }
    return [];
  };

  await FeatureFlagAllowlist.findAll({
    attributes: ["subject"],
    order: [["subject", "ASC"]],
    where: { name: "leaderboards" },
  });
  const allowlistRead = bindLiteral(queries.pop().sql, "'leaderboards'", "$1");
  observeSql(
    "allowlist-read",
    allowlistRead,
    "ADMIN_FEATURE_ALLOWLIST_READ_SQL",
    ["leaderboards"]
  );

  const transaction = { LOCK: { UPDATE: "UPDATE" } };
  const base = {
    createdAt: new Date(0),
    enabled: false,
    killSwitch: false,
    name: "leaderboards",
    serverPolicyGeneration: "7",
    updatedAt: new Date(0),
  };
  const locked = FeatureFlag.build(base, { isNewRecord: false, raw: true });
  selectRow = FeatureFlag.build(base, { isNewRecord: false, raw: true });
  await locked.reload({ lock: transaction.LOCK.UPDATE, transaction });
  const lockSql = bindLiteral(queries.pop().sql, "'leaderboards'", "$1");
  observeSql("flag-lock", lockSql, "ADMIN_FEATURE_LOCK_SQL", ["leaderboards"]);

  const enabled = FeatureFlag.build(base, { isNewRecord: false, raw: true });
  enabled._previousDataValues = { ...enabled.dataValues };
  enabled._changed = new Set();
  await enabled.update({ enabled: true, killSwitch: false }, { transaction });
  const enabledCall = queries.pop();
  const enabledBinds = normalizedUpdateBinds(enabledCall.bind);
  assert.deepEqual(enabledBinds, [true, "timestamp", "leaderboards"]);
  observeSql(
    "update-enabled",
    enabledCall.sql,
    "ADMIN_FEATURE_UPDATE_ENABLED_SQL",
    enabledBinds
  );

  const kill = FeatureFlag.build(base, { isNewRecord: false, raw: true });
  kill._previousDataValues = { ...kill.dataValues };
  kill._changed = new Set();
  await kill.update({ enabled: false, killSwitch: true }, { transaction });
  const killCall = queries.pop();
  const killBinds = normalizedUpdateBinds(killCall.bind);
  assert.deepEqual(killBinds, [true, "timestamp", "leaderboards"]);
  observeSql(
    "update-kill",
    killCall.sql,
    "ADMIN_FEATURE_UPDATE_KILL_SQL",
    killBinds
  );

  await FeatureFlagAllowlist.destroy({
    transaction,
    where: { name: "leaderboards" },
  });
  const deleted = bindLiteral(queries.pop().sql, "'leaderboards'", "$1");
  observeSql(
    "allowlist-delete",
    deleted,
    "ADMIN_FEATURE_DELETE_ALLOWLIST_SQL",
    ["leaderboards"]
  );

  await FeatureFlagAllowlist.bulkCreate(
    [
      { name: "leaderboards", subject: "subject-a" },
      { name: "leaderboards", subject: "subject-b" },
    ],
    { transaction }
  );
  const inserted = queries.pop().sql;
  const normalizedInsert = normalizedAllowlistInsert(inserted);
  observeSql(
    "allowlist-insert-normalized",
    normalizedInsert.sql,
    "ADMIN_FEATURE_INSERT_ALLOWLIST_SQL",
    normalizedInsert.logicalBinds
  );

  return { FeatureFlag, FeatureFlagAllowlist };
}

// Construct one externally controlled promise for source start-order observations.
function deferred() {
  let resolve;
  const promise = new Promise((settle) => {
    resolve = settle;
  });
  return { promise, resolve };
}

// Load actual feature service source against explicit inert policy dependencies.
function actualFeatureService(FeatureFlag, FeatureFlagAllowlist, policy) {
  return loadTypeScript("server/lib/leaderboardFlags.ts", {
    "~/lib/leaderboardAutomaticPolicy": policy,
    "~/models/FeatureFlag": { FeatureFlag },
    "~/models/FeatureFlagAllowlist": { FeatureFlagAllowlist },
  });
}

// Prove the actual admin read starts both branches before either promise settles.
async function observeReadStarts() {
  const flag = deferred();
  const allowlist = deferred();
  const trace = [];
  const FeatureFlag = {
    findOrCreate() {
      trace.push("flag-start");
      return flag.promise;
    },
  };
  const FeatureFlagAllowlist = {
    findAll() {
      trace.push("allowlist-start");
      return allowlist.promise;
    },
  };
  const service = actualFeatureService(FeatureFlag, FeatureFlagAllowlist, {
    AUTOMATIC_LEADERBOARD_CHECKINS_FLAG: "automaticLeaderboardCheckins",
    LEADERBOARDS_FLAG: "leaderboards",
    advanceServerPolicyGeneration: async () =>
      assert.fail("unexpected generation"),
    withLeaderboardAutomaticPolicyTransaction: async () =>
      assert.fail("unexpected transaction"),
  });
  const pending = service.getFeatureFlagState("leaderboards");
  assert.deepEqual(trace, ["flag-start", "allowlist-start"]);
  flag.resolve([{ enabled: true, killSwitch: false }]);
  allowlist.resolve([{ subject: "a" }, { subject: "b" }]);
  const state = await pending;
  assert.deepEqual(state.subjects, ["a", "b"]);
  process.stdout.write(
    `ADMIN_FEATURE_POLICY_SQL\tread-starts\t${trace.join(",")}\n`
  );
}

// Load actual automatic-policy source with inert unused model dependencies.
function actualAutomaticPolicy(db, FeatureFlag) {
  const emptyModel = {
    findAll: async () => [],
    findOne: async () => null,
    findOrCreate: async () => assert.fail("unexpected optional create"),
  };
  return loadTypeScript("server/lib/leaderboardAutomaticPolicy.ts", {
    sequelize: { Op },
    "~/lib/db": { db },
    "~/models/FeatureFlag": { FeatureFlag },
    "~/models/FeatureFlagAllowlist": { FeatureFlagAllowlist: emptyModel },
    "~/models/LeaderboardAutomaticCandidateReceipt": {
      LeaderboardAutomaticCandidateReceipt: emptyModel,
    },
    "~/models/LeaderboardAutomaticEnrollment": {
      LeaderboardAutomaticEnrollment: emptyModel,
    },
    "~/models/LeaderboardCheckin": { LeaderboardCheckin: emptyModel },
    "~/models/LeaderboardProfile": { LeaderboardProfile: emptyModel },
    "~/models/LeaderboardTerminalPresence": {
      LeaderboardTerminalPresence: emptyModel,
    },
  });
}

// Prove retry reopens and relocks parent before automatic on every attempt.
async function observeLockRetry() {
  const trace = [];
  const FeatureFlag = {
    async findOrCreate({ where }) {
      trace.push(`find:${where.name}`);
      return [
        {
          async reload() {
            trace.push(`lock:${where.name}`);
          },
        },
      ];
    },
  };
  const db = {
    async transaction(callback) {
      trace.push("begin");
      return await callback({ LOCK: { UPDATE: "UPDATE" } });
    },
  };
  const policy = actualAutomaticPolicy(db, FeatureFlag);
  let callbacks = 0;
  const result = await policy.withLeaderboardAutomaticPolicyTransaction(
    {},
    async () => {
      callbacks += 1;
      // the first callback simulates a PostgreSQL serialization rollback.
      if (callbacks === 1) {
        throw { code: "40001" };
      }
      return "settled";
    }
  );
  assert.equal(result, "settled");
  assert.equal(callbacks, 2);
  assert.deepEqual(trace, [
    "begin",
    "find:leaderboards",
    "lock:leaderboards",
    "find:automaticLeaderboardCheckins",
    "lock:automaticLeaderboardCheckins",
    "begin",
    "find:leaderboards",
    "lock:leaderboards",
    "find:automaticLeaderboardCheckins",
    "lock:automaticLeaderboardCheckins",
  ]);
  process.stdout.write(
    `ADMIN_FEATURE_POLICY_SQL\tlock-retry\t${trace.join(",")}\n`
  );
}

// Prove actual no-op and normalization branches before SQL lowering.
async function observeMutationBranches() {
  const events = [];
  const rows = [{ subject: "a" }, { subject: "b" }];
  const FeatureFlagAllowlist = {
    async findAll() {
      events.push("allowlist");
      return rows;
    },
    async destroy() {
      events.push("delete");
    },
    async bulkCreate(values) {
      events.push(`insert:${values.map((value) => value.subject).join(",")}`);
    },
  };
  const parentFlag = {
    enabled: true,
    killSwitch: false,
    async update() {
      events.push("update");
    },
  };
  const automaticFlag = {
    enabled: false,
    killSwitch: false,
    serverPolicyGeneration: 7,
    async update() {
      events.push("automatic-update");
    },
  };
  const policy = {
    AUTOMATIC_LEADERBOARD_CHECKINS_FLAG: "automaticLeaderboardCheckins",
    LEADERBOARDS_FLAG: "leaderboards",
    async advanceServerPolicyGeneration() {
      events.push("generation");
    },
    async withLeaderboardAutomaticPolicyTransaction(_, callback) {
      events.push("transaction");
      return await callback({
        automaticFlag,
        parentFlag,
        transaction: {},
      });
    },
  };
  const service = actualFeatureService({}, FeatureFlagAllowlist, policy);
  const unchanged = await service.updateFeatureFlagState("leaderboards", {
    enabled: true,
    subjects: ["b", "a"],
  });
  assert.deepEqual(unchanged.subjects, ["a", "b"]);
  assert.deepEqual(events, ["transaction", "allowlist"]);

  rows.splice(0, rows.length);
  events.splice(0, events.length);
  const supplementary = "\u{10000}";
  const privateUse = "\u{e000}";
  const changed = await service.updateFeatureFlagState("leaderboards", {
    enabled: false,
    subjects: [
      `\ufeff${privateUse}\ufeff`,
      "\u00a0\u00a0",
      `\u2003${supplementary}\u2003`,
      supplementary,
    ],
  });
  assert.deepEqual(changed.subjects, [supplementary, privateUse]);
  assert.deepEqual(events, [
    "transaction",
    "allowlist",
    "update",
    "delete",
    `insert:${supplementary},${privateUse}`,
    "generation",
  ]);
  process.stdout.write(
    `ADMIN_FEATURE_POLICY_SQL\tmutation-branches\tno-op;${events.join(",")}\n`
  );
}

// Run every exact source and installed-query observation in stable order.
async function main() {
  await observeInstalledSql();
  await observeReadStarts();
  await observeLockRetry();
  await observeMutationBranches();
}

main().catch((error) => {
  process.stderr.write(`${error.stack ?? error}\n`);
  process.exitCode = 1;
});
