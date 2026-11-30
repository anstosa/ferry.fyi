"use strict";

const assert = require("node:assert/strict");
const { createHash } = require("node:crypto");
const fs = require("node:fs");
const path = require("node:path");
const process = require("node:process");
const { compileFunction } = require("node:vm");
const { DataTypes, Model, Op, Sequelize, Transaction } = require("sequelize");
const ts = require("typescript");

const root = process.env.REPO_ROOT;
assert.ok(root, "explicit source root required");

// parse one reviewed TypeScript source without executing application imports
function parse(relative) {
  return ts.createSourceFile(
    path.join(root, relative),
    fs.readFileSync(path.join(root, relative), "utf8"),
    ts.ScriptTarget.ES2022,
    true
  );
}

// select one exact top-level variable declaration
function declaration(source, name) {
  const matches = source.statements.filter(
    (node) =>
      ts.isVariableStatement(node) &&
      node.declarationList.declarations.some(
        (item) => item.name.getText(source) === name
      )
  );
  assert.equal(matches.length, 1, name);
  return matches[0].getText(source);
}

// compile only reviewed declarations with a closed inert binding set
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

// compile the exact current moderation service without loading its imports
function actualModeration(bindings) {
  const source = parse("server/lib/admin/leaderboardModeration.ts");
  const names = [
    "checkinAttributes",
    "toCheckin",
    "getLeaderboardSubjectState",
    "ensureProfile",
    "setLeaderboardProfileHidden",
    "resetLeaderboardProfile",
    "deleteLeaderboardCheckin",
    "getLeaderboardMetrics",
    "rebuildLeaderboardAggregates",
  ];
  return compile(
    [
      ...names.map((name) => declaration(source, name)),
      `return { ${names.join(", ")} };`,
    ].join("\n"),
    bindings
  );
}

// initialize one actual model against an inert installed Sequelize owner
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
  return compile(statements.map((node) => node.getText(source)).join("\n"), {
    DataTypes,
    Model,
    db: sequelize,
  })[name];
}

// return SQL text from either installed query representation
function queryText(sql) {
  return typeof sql === "string" ? sql : sql.query;
}

// return ordered bind values from either installed query representation
function queryBinds(sql, options) {
  return (typeof sql === "string" ? options.bind : sql.bind) ?? [];
}

// build one source-equivalent loaded profile object
function profileRow(subject, hidden, trace) {
  return {
    displayName: "Fixture Rider",
    notificationsEnabled: true,
    optedOut: hidden,
    subject,
    useFullName: false,
    verboseNotificationsEnabled: true,
    // preserve the installed instance update side effect for source sequencing
    async update(values, options) {
      trace.push(`profile-update:${values.optedOut}:${options.transaction.id}`);
      this.optedOut = values.optedOut;
      return this;
    },
  };
}

// execute every source branch once and retain its exact model options
async function observeSource() {
  const trace = [];
  const captured = {
    checkinCounts: [],
    checkinDestroys: [],
    checkins: undefined,
    findOrCreate: undefined,
    presenceDestroy: undefined,
    presences: undefined,
    profileCount: undefined,
    profileKey: undefined,
  };
  const transaction = { id: "source-transaction" };
  const checkin = {
    entityId: "7",
    get: () => 42,
    kind: "terminal",
    occurredAt: new Date("2026-11-25T12:34:56.000Z"),
    sailingId: null,
  };
  const presence = {
    exitedAt: null,
    lastCreditedAt: new Date("2026-11-25T12:30:00.000Z"),
    terminalId: "7",
  };
  const existing = profileRow("auth0|subject", false, trace);
  const LeaderboardCheckin = {
    // capture each exact count selector in source invocation order
    async count(options) {
      trace.push("checkin-count");
      captured.checkinCounts.push(options);
      return 2;
    },
    // capture each transaction-scoped destroy
    async destroy(options) {
      trace.push(`checkin-destroy:${Object.keys(options.where)[0]}`);
      captured.checkinDestroys.push(options);
      return 1;
    },
    // capture the exact bounded owner page
    async findAll(options) {
      trace.push("checkins");
      captured.checkins = options;
      return [checkin];
    },
  };
  const LeaderboardProfile = {
    // capture the exact primary-key lookup
    async findByPk(subject) {
      trace.push("profile");
      captured.profileKey = subject;
      return existing;
    },
    // capture find-or-create without replacing its transaction
    async findOrCreate(options) {
      trace.push("profile-find-or-create");
      captured.findOrCreate = options;
      return [existing, false];
    },
    // capture the exact opted-out count selector
    async count(options) {
      trace.push("profile-count");
      captured.profileCount = options;
      return 1;
    },
  };
  const LeaderboardTerminalPresence = {
    // capture the subject-scoped presence destroy
    async destroy(options) {
      trace.push("presence-destroy");
      captured.presenceDestroy = options;
      return 1;
    },
    // capture the exact ordered presence projection
    async findAll(options) {
      trace.push("presences");
      captured.presences = options;
      return [presence];
    },
  };
  const db = {
    // preserve callback transaction ownership and commit position
    async transaction(callback) {
      trace.push("begin");
      const value = await callback(transaction);
      trace.push("commit");
      return value;
    },
  };
  const service = actualModeration({
    LeaderboardCheckin,
    LeaderboardProfile,
    LeaderboardTerminalPresence,
    Op,
    db,
  });

  const state = await service.getLeaderboardSubjectState("auth0|subject", {
    limit: 500.9,
    offset: -3,
  });
  assert.equal(state.checkins[0].id, "42");
  assert.equal(state.checkinsTotal, 2);
  assert.equal(state.terminalPresence[0].terminalId, "7");
  assert.deepEqual(trace.splice(0), [
    "profile",
    "checkin-count",
    "checkins",
    "presences",
  ]);
  assert.equal(captured.checkins.limit, 100);
  assert.equal(captured.checkins.offset, 0);

  const metrics = await service.getLeaderboardMetrics();
  assert.deepEqual(metrics, {
    optedOutProfiles: 1,
    participants: 2,
    terminalCheckins: 2,
    vesselCheckins: 2,
  });
  assert.deepEqual(trace.splice(0), [
    "checkin-count",
    "checkin-count",
    "checkin-count",
    "profile-count",
  ]);

  await service.setLeaderboardProfileHidden("auth0|subject", true);
  assert.deepEqual(trace.splice(0), [
    "begin",
    "profile-find-or-create",
    "profile-update:true:source-transaction",
    "commit",
  ]);
  await service.resetLeaderboardProfile("auth0|subject");
  assert.deepEqual(trace.splice(0), [
    "begin",
    "checkin-destroy:subject",
    "presence-destroy",
    "commit",
  ]);
  await service.deleteLeaderboardCheckin("17");
  assert.deepEqual(trace.splice(0), ["begin", "checkin-destroy:id", "commit"]);
  await service.rebuildLeaderboardAggregates();
  assert.deepEqual(trace.splice(0), ["checkin-count"]);
  assert.equal(captured.findOrCreate.transaction, transaction);
  assert.equal(captured.checkinDestroys[0].transaction, transaction);
  assert.equal(captured.presenceDestroy.transaction, transaction);
  assert.equal(captured.checkinDestroys[1].transaction, transaction);
  process.stdout.write(
    "ADMIN_LEADERBOARD_SOURCE\treads-issued-in-source-order\t" +
      "transaction-callbacks-preserved\treset-checkins-before-presences\n"
  );
  return captured;
}

// observe a complete installed Sequelize statement and its ordered binds
async function captureQuery(queries, run, response) {
  const previous = run.sequelize.query;
  run.sequelize.query = async (sql, options) => {
    queries.push({ binds: queryBinds(sql, options), sql: queryText(sql) });
    return response(options);
  };
  try {
    await run.operation();
  } finally {
    run.sequelize.query = previous;
  }
}

// render bind values without losing booleans, empty strings, or timestamp identity
function bindTrace(values) {
  return JSON.stringify(
    values.map((value) =>
      value instanceof Date ? `DATE:${value.toISOString()}` : value
    )
  );
}

// print one actual installed statement and its exact ordered binds
function printSql(label, query) {
  process.stdout.write(
    `ADMIN_LEADERBOARD_SOURCE_SQL\t${label}\t${query.sql}\t${bindTrace(query.binds)}\n`
  );
}

// project source options through current installed Sequelize query generation
async function observeSql(captured) {
  const sequelize = new Sequelize(
    "postgres://fixture:fixture@127.0.0.1:1/fixture",
    { dialect: "postgres", logging: false }
  );
  sequelize.connectionManager.getConnection = async () =>
    assert.fail("database connection forbidden");
  const LeaderboardCheckin = actualModel(sequelize, "LeaderboardCheckin");
  const LeaderboardProfile = actualModel(sequelize, "LeaderboardProfile");
  const LeaderboardTerminalPresence = actualModel(
    sequelize,
    "LeaderboardTerminalPresence"
  );
  const queries = [];

  const runs = [
    [
      "profile_by_pk",
      () => LeaderboardProfile.findByPk(captured.profileKey),
      () => null,
    ],
    [
      "subject_count",
      () => LeaderboardCheckin.count(captured.checkinCounts[0]),
      () => ({ count: "2" }),
    ],
    ["checkins", () => LeaderboardCheckin.findAll(captured.checkins), () => []],
    [
      "presences",
      () => LeaderboardTerminalPresence.findAll(captured.presences),
      () => [],
    ],
    [
      "kind_count_terminal",
      () => LeaderboardCheckin.count(captured.checkinCounts[1]),
      () => ({ count: "2" }),
    ],
    [
      "kind_count_vessel",
      () => LeaderboardCheckin.count(captured.checkinCounts[2]),
      () => ({ count: "2" }),
    ],
    [
      "participant_count",
      () => LeaderboardCheckin.count(captured.checkinCounts[3]),
      () => ({ count: "2" }),
    ],
    [
      "opted_out_count",
      () => LeaderboardProfile.count(captured.profileCount),
      () => ({ count: "1" }),
    ],
    [
      "nonempty_count",
      () => LeaderboardCheckin.count(captured.checkinCounts[4]),
      () => ({ count: "2" }),
    ],
  ];
  // retain exact source operation order and require one SQL statement per read
  for (const [label, operation, response] of runs) {
    const start = queries.length;
    await captureQuery(queries, { operation, sequelize }, response);
    assert.equal(queries.length, start + 1, label);
    printSql(label, queries[start]);
  }

  const sourceTransaction = captured.findOrCreate.transaction;
  const outer = new Transaction(sequelize);
  const nested = new Transaction(sequelize, { transaction: outer });
  const savepoint = {
    binds: [],
    sql: sequelize.dialect.queryGenerator.startTransactionQuery(nested),
  };
  assert.equal(nested.parent, outer);
  printSql("profile_savepoint", savepoint);
  // retain the caller transaction while returning the installed nested scope
  sequelize.transaction = async (options) => {
    assert.equal(options.transaction, sourceTransaction);
    return nested;
  };
  const existingProfile = LeaderboardProfile.build(
    {
      automaticCheckinsEnabled: false,
      createdAt: new Date("2026-11-25T12:00:00.000Z"),
      displayName: "Fixture Rider",
      notificationsEnabled: true,
      optedOut: false,
      subject: "auth0|subject",
      supporterBadgePreferenceSet: false,
      supporterBadgeVisible: true,
      updatedAt: new Date("2026-11-25T12:00:00.000Z"),
      useFullName: false,
      verboseNotificationsEnabled: true,
    },
    { isNewRecord: false, raw: true }
  );
  const findStart = queries.length;
  await captureQuery(
    queries,
    {
      operation: () => LeaderboardProfile.findOrCreate(captured.findOrCreate),
      sequelize,
    },
    () => existingProfile
  );
  assert.equal(queries.length, findStart + 1);
  printSql("profile_select", queries[findStart]);

  const createStart = queries.length;
  await captureQuery(
    queries,
    {
      operation: () =>
        LeaderboardProfile.create(captured.findOrCreate.defaults, {
          exception: true,
          returning: true,
          transaction: sourceTransaction,
        }),
      sequelize,
    },
    (options) => [options.instance, 1]
  );
  assert.equal(queries.length, createStart + 1);
  printSql("profile_insert", queries[createStart]);

  const updateRow = LeaderboardProfile.build(
    {
      automaticCheckinsEnabled: false,
      createdAt: new Date("2026-11-25T12:00:00.000Z"),
      displayName: "Fixture Rider",
      notificationsEnabled: true,
      optedOut: false,
      subject: "auth0|subject",
      supporterBadgePreferenceSet: false,
      supporterBadgeVisible: true,
      updatedAt: new Date("2026-11-25T12:00:00.000Z"),
      useFullName: false,
      verboseNotificationsEnabled: true,
    },
    { isNewRecord: false, raw: true }
  );
  updateRow.set("optedOut", true);
  updateRow.set("updatedAt", new Date("2026-11-25T12:45:00.123Z"));
  const updateStart = queries.length;
  await captureQuery(
    queries,
    {
      operation: () =>
        updateRow.save({
          fields: ["optedOut", "updatedAt"],
          hooks: false,
          transaction: sourceTransaction,
        }),
      sequelize,
    },
    (options) => [options.instance, 1]
  );
  assert.equal(queries.length, updateStart + 1);
  printSql("profile_update", queries[updateStart]);

  const destroys = [
    [
      "checkins_delete_subject",
      LeaderboardCheckin,
      captured.checkinDestroys[0],
    ],
    [
      "presences_delete_subject",
      LeaderboardTerminalPresence,
      captured.presenceDestroy,
    ],
    ["checkin_delete_id", LeaderboardCheckin, captured.checkinDestroys[1]],
  ];
  // generate every transaction-scoped delete with installed model metadata
  for (const [label, model, options] of destroys) {
    const start = queries.length;
    await captureQuery(
      queries,
      { operation: () => model.destroy(options), sequelize },
      () => 1
    );
    assert.equal(queries.length, start + 1, label);
    printSql(label, queries[start]);
  }
  await sequelize.close();
}

// validate the migration table and unique-presence ownership without applying it
async function observeMigration() {
  const migration = require(
    path.join(root, "server/migrations/20260723000100-create-leaderboards.js")
  );
  const calls = [];
  const context = {
    // capture complete create-table ownership without database I/O
    async createTable(name, columns) {
      calls.push(["table", name, Object.keys(columns)]);
    },
    // capture the only chronology uniqueness boundary
    async addIndex(table, columns, options) {
      calls.push(["index", table, columns, options]);
    },
  };
  await migration.up(context, DataTypes);
  assert.deepEqual(
    calls.map((call) => call[1]),
    [
      "LeaderboardProfiles",
      "LeaderboardTerminalPresences",
      "LeaderboardTerminalPresences",
      "LeaderboardCheckins",
      "LeaderboardCheckins",
      "LeaderboardCheckins",
    ]
  );
  assert.deepEqual(calls[2], [
    "index",
    "LeaderboardTerminalPresences",
    ["subject", "terminalId"],
    { unique: true },
  ]);
  process.stdout.write(
    "ADMIN_LEADERBOARD_MIGRATION\tprofiles-checkins-presences\t" +
      "subject-terminal-unique\n"
  );
}

// hash every installed JavaScript runtime file loaded by the closed oracle
function observeRuntimeFiles() {
  const marker = `${root}/node_modules/`;
  const files = Object.keys(require.cache)
    .filter((file) => file.startsWith(marker))
    .sort();
  const aggregate = createHash("sha256");
  // bind each relative name and content hash into one deterministic runtime pin
  for (const file of files) {
    const relative = file.slice(root.length + 1);
    const content = createHash("sha256").update(fs.readFileSync(file)).digest();
    aggregate.update(relative);
    aggregate.update("\0");
    aggregate.update(content);
  }
  process.stdout.write(
    `ADMIN_LEADERBOARD_RUNTIME\t${files.length}\t${aggregate.digest("hex")}\n`
  );
}

// execute the complete closed source and installed SQL observation
async function main() {
  const captured = await observeSource();
  await observeSql(captured);
  await observeMigration();
  observeRuntimeFiles();
}

main().catch((error) => {
  process.stderr.write(`${error.stack ?? error}\n`);
  process.exitCode = 1;
});
