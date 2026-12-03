"use strict";

const assert = require("node:assert/strict");
const fs = require("node:fs");
const path = require("node:path");
const { compileFunction } = require("node:vm");
const { DataTypes, Model, Sequelize } = require("sequelize");
const utils = require("sequelize/lib/utils");
const ts = require("typescript");

const root = path.resolve(__dirname, "../../..");
const fixed = new Date("2026-11-25T12:34:56.789Z");

// Parse one reviewed source without importing the application database.
function parse(relative) {
  const filename = path.join(root, relative);
  return ts.createSourceFile(
    filename,
    fs.readFileSync(filename, "utf8"),
    ts.ScriptTarget.ES2022,
    true
  );
}

// Select one exact top-level class or variable declaration.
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

// Execute only selected actual declarations with explicit inert dependencies.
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
  return compileFunction(result.outputText, [
    "exports",
    ...Object.keys(bindings),
  ])(exports, ...Object.values(bindings));
}

// Execute one complete reviewed TypeScript module with a closed dependency map.
function loadModule(relative, dependencies) {
  const filename = path.join(root, relative);
  const result = ts.transpileModule(fs.readFileSync(filename, "utf8"), {
    compilerOptions: {
      esModuleInterop: true,
      module: ts.ModuleKind.CommonJS,
      resolveJsonModule: true,
      target: ts.ScriptTarget.ES2022,
    },
    fileName: filename,
    reportDiagnostics: true,
  });
  assert.equal(result.diagnostics?.length ?? 0, 0);
  const module = { exports: {} };
  // Reject any runtime import outside the reviewed module closure.
  function load(specifier) {
    assert.ok(Object.hasOwn(dependencies, specifier), specifier);
    return dependencies[specifier];
  }
  compileFunction(
    result.outputText,
    ["exports", "require", "module", "__filename", "__dirname"],
    { filename }
  )(module.exports, load, module, filename, path.dirname(filename));
  return module.exports;
}

// Initialize the actual model against an inert PostgreSQL dialect instance.
function actualModel(sequelize) {
  const source = parse("server/models/UserSettings.ts");
  const init = source.statements.filter(
    (node) =>
      ts.isExpressionStatement(node) &&
      ts.isCallExpression(node.expression) &&
      node.expression.expression.getText(source) === "UserSettings.init"
  );
  assert.equal(init.length, 1);
  return compile(
    [
      declaration(source, "UserSettings"),
      init[0].getText(source),
      "return UserSettings;",
    ].join("\n"),
    { DataTypes, Model, db: sequelize }
  );
}

// Bind only the actual find/create and metadata-migration source functions.
function actualSource(
  UserSettings,
  normalizeAppMetadata,
  changed,
  sanitizers = {}
) {
  const source = parse("server/controllers/api/user.ts");
  return compile(
    [
      declaration(source, "getUserSettings"),
      declaration(source, "getNormalizedAppMetadata"),
      declaration(source, "normalizeFavoriteRouteIds"),
      declaration(source, "sanitizeAppMetadata"),
      declaration(source, "sanitizeUserUpdate"),
      declaration(source, "serializeUserSettings"),
      "return { getUserSettings, getNormalizedAppMetadata, sanitizeUserUpdate, serializeUserSettings };",
    ].join("\n"),
    {
      UserSettings,
      getAlertRules: sanitizers.getAlertRules ?? ((value) => value),
      getAlertSubscriptions:
        sanitizers.getAlertSubscriptions ?? ((value) => value),
      getStringList: sanitizers.getStringList ?? ((value) => value),
      isObject: (value) => typeof value === "object" && value !== null,
      normalizeAppMetadata,
      hasAppMetadataChanged: () => changed,
    }
  );
}

// Prove source defaults and metadata migration effect ordering without persistence.
async function observeSource() {
  const trace = [];
  const settings = {
    appMetadata: { legacy: true },
    async update(value) {
      trace.push(["update", value]);
      this.appMetadata = value.appMetadata;
    },
  };
  const UserSettings = {
    async findOrCreate(options) {
      trace.push(["findOrCreate", options]);
      return [settings, false];
    },
  };
  const service = actualSource(
    UserSettings,
    (value) => {
      trace.push(["normalize", value]);
      return { tickets: ["saved"] };
    },
    true
  );
  const loaded = await service.getUserSettings("auth0|subject");
  assert.equal(loaded, settings);
  const normalized = await service.getNormalizedAppMetadata(loaded);
  assert.deepEqual(normalized, { tickets: ["saved"] });
  assert.equal(trace[0][0], "findOrCreate");
  assert.deepEqual(trace[0][1], {
    defaults: {
      appMetadata: {},
      favoriteRouteIds: [],
      subject: "auth0|subject",
    },
    where: { subject: "auth0|subject" },
  });
  assert.deepEqual(
    trace.map(([name]) => name),
    ["findOrCreate", "normalize", "update"]
  );
  const clean = actualSource(UserSettings, (value) => value, false);
  trace.length = 0;
  await clean.getNormalizedAppMetadata(settings);
  assert.deepEqual(
    trace.map(([name]) => name),
    []
  );
  process.stdout.write(
    "USER_SETTINGS_SOURCE\tfind-create-normalize-dirty-update\tclean-no-update\n"
  );
}

// Prove actual normalization preserves unknown rule fields across stored and submitted merges.
function observeRuleExtensions() {
  const subscriptions = loadModule("shared/lib/alertSubscriptions.ts", {
    luxon: require("luxon"),
  });
  const metadata = loadModule("server/lib/alertMetadata.ts", {
    "shared/data/wsf-core.json": require(
      path.join(root, "shared/data/wsf-core.json")
    ),
    "shared/lib/alertSubscriptions": subscriptions,
    "shared/lib/objects": {
      isObject(value) {
        return typeof value === "object" && value !== null;
      },
    },
  });
  const rule = {
    unknownFirst: "first",
    channels: ["delays"],
    unknownBetween: "between",
    daysOfWeek: [1],
    endTime: "07:30",
    id: "rule-1",
    nickname: "  Harbor  ",
    routeKey: "14:5",
    startTime: "06:00",
    terminalIds: ["14"],
    nestedExtra: { z: 1, 10: "ten", 2: "two", a: 2 },
  };
  const stored = metadata.normalizeAppMetadata({ alertRules: [rule] });
  assert.deepEqual(Object.keys(stored.alertRules[0]), [
    "unknownFirst",
    "channels",
    "unknownBetween",
    "daysOfWeek",
    "endTime",
    "id",
    "routeKey",
    "startTime",
    "terminalIds",
    "nestedExtra",
    "nickname",
  ]);
  assert.deepEqual(Object.keys(stored.alertRules[0].nestedExtra), [
    "2",
    "10",
    "z",
    "a",
  ]);
  assert.equal(stored.alertRules[0].nickname, "Harbor");
  const ticketsOnly = metadata.normalizeAppMetadata({
    ...stored,
    tickets: ["saved"],
  });
  assert.equal(
    JSON.stringify(ticketsOnly.alertRules[0]),
    JSON.stringify(stored.alertRules[0])
  );
  const source = actualSource(
    {},
    metadata.normalizeAppMetadata,
    false,
    metadata
  );
  const favoriteInput = ["é", "e\u0301", "é", "Z", "a", "A", "ä"];
  const favoriteExpected = ["a", "A", "ä", "é", "e\u0301", "Z"];
  assert.deepEqual(
    source.sanitizeUserUpdate({ favoriteRouteIds: favoriteInput })
      .favoriteRouteIds,
    favoriteExpected
  );
  assert.deepEqual(
    source.serializeUserSettings(
      { favoriteRouteIds: favoriteInput, subject: "auth0|subject" },
      stored,
      { active: false }
    ).favoriteRouteIds,
    favoriteExpected
  );
  const sanitized = source.sanitizeUserUpdate({
    app_metadata: {
      alertRules: [
        {
          ...rule,
          unknownFirst: "submitted",
          nestedExtra: { z: 3, 10: "TEN", 2: "TWO", a: 4 },
        },
      ],
    },
  });
  assert.equal(sanitized.app_metadata.alertRules[0].unknownFirst, "submitted");
  assert.deepEqual(Object.keys(sanitized.app_metadata.alertRules[0]), [
    "unknownFirst",
    "channels",
    "unknownBetween",
    "daysOfWeek",
    "endTime",
    "id",
    "routeKey",
    "startTime",
    "terminalIds",
    "nestedExtra",
    "nickname",
  ]);
  const submitted = metadata.normalizeAppMetadata({
    ...stored,
    ...sanitized.app_metadata,
  });
  assert.equal(submitted.alertRules[0].nestedExtra[2], "TWO");
  assert.deepEqual(Object.keys(submitted.alertRules[0].nestedExtra), [
    "2",
    "10",
    "z",
    "a",
  ]);
  const response = source.serializeUserSettings(
    { favoriteRouteIds: [], subject: "auth0|subject" },
    submitted,
    { active: false }
  );
  assert.equal(
    JSON.stringify(response.app_metadata.alertRules[0]),
    JSON.stringify(submitted.alertRules[0])
  );
  process.stdout.write(
    "USER_SETTINGS_EXTENSIONS\tpersisted-order\tnickname-movement\tnested-integer-order\tpartial-merge\tsubmitted-replacement\tresponse-order\n"
  );
}

// Replace only one reviewed subject literal with the held positional bind.
function bindSubject(sql) {
  const count = sql.split("'auth0|subject'").length - 1;
  assert.equal(count, 1);
  return sql.replace("'auth0|subject'", "$1");
}

// Project sensitive values to typed bind kinds while asserting their exact contents.
function logicalBinds(kind, binds) {
  assert.ok(Array.isArray(binds));
  const last = binds.at(-1);
  assert.equal(last, "auth0|subject");
  // Each update clock is the penultimate bind before the subject.
  assert.equal(typeof binds.at(-2), "string");
  if (kind === "metadata") {
    assert.deepEqual(JSON.parse(binds[0]), { tickets: ["new"] });
    return ["jsonb-object", "timestamp", "auth0|subject"];
  }
  if (kind === "favorites") {
    assert.deepEqual(JSON.parse(binds[0]), ["route-a"]);
    return ["jsonb-array", "timestamp", "auth0|subject"];
  }
  assert.equal(kind, "both");
  assert.deepEqual(JSON.parse(binds[0]), { fcmToken: null });
  assert.deepEqual(JSON.parse(binds[1]), ["route-a", "route-b"]);
  return ["jsonb-object", "jsonb-array", "timestamp", "auth0|subject"];
}

// Capture installed SELECT, INSERT, dirty UPDATE, and no-op behavior without a socket.
async function observeSql() {
  const sequelize = new Sequelize(
    "postgres://fixture:fixture@127.0.0.1:1/fixture",
    { dialect: "postgres", logging: false }
  );
  sequelize.connectionManager.getConnection = async () =>
    assert.fail("database connection forbidden");
  const UserSettings = actualModel(sequelize);
  const tx = { id: "fixture", commit: async () => {} };
  sequelize.transaction = async () => tx;
  const calls = [];
  sequelize.query = async (sql, options) => {
    calls.push({ sql, options });
    // Model reads accept the one built fixture row.
    if (typeof sql === "string") {
      return UserSettings.build(
        {
          appMetadata: {},
          favoriteRouteIds: [],
          subject: "auth0|subject",
          createdAt: fixed,
          updatedAt: fixed,
        },
        { isNewRecord: false, raw: true }
      );
    }
    return [options.instance, 1];
  };
  await UserSettings.findOne({ where: { subject: "auth0|subject" } });
  const selectCall = calls.pop();
  assert.equal(typeof selectCall.sql, "string");

  UserSettings.findOne = async () => null;
  const source = actualSource(UserSettings, (value) => value, false);
  const originalNow = utils.now;
  utils.now = () => fixed;
  try {
    await source.getUserSettings("auth0|subject");
    const createCall = calls.pop();
    assert.equal(typeof createCall.sql, "object");
    assert.equal(createCall.options.type, "INSERT");

    const updates = [];
    for (const [kind, values] of [
      ["metadata", { appMetadata: { tickets: ["new"] } }],
      ["favorites", { favoriteRouteIds: ["route-a"] }],
      [
        "both",
        {
          appMetadata: { fcmToken: null },
          favoriteRouteIds: ["route-a", "route-b"],
        },
      ],
    ]) {
      const row = UserSettings.build(
        {
          appMetadata: {},
          favoriteRouteIds: [],
          subject: "auth0|subject",
          createdAt: fixed,
          updatedAt: new Date(0),
        },
        { isNewRecord: false, raw: true }
      );
      row._previousDataValues = { ...row.dataValues };
      row._changed = new Set();
      await row.update(values);
      const call = calls.pop();
      assert.equal(typeof call.sql, "object");
      updates.push([kind, call.sql]);
    }

    const clean = UserSettings.build(
      {
        appMetadata: { tickets: ["same"], fcmToken: null },
        favoriteRouteIds: ["route-a"],
        subject: "auth0|subject",
        createdAt: fixed,
        updatedAt: fixed,
      },
      { isNewRecord: false, raw: true }
    );
    clean._previousDataValues = { ...clean.dataValues };
    clean._changed = new Set();
    const before = calls.length;
    await clean.update({
      appMetadata: { fcmToken: null, tickets: ["same"] },
      favoriteRouteIds: ["route-a"],
    });
    assert.equal(calls.length, before);

    process.stdout.write(
      `USER_SETTINGS_SQL\tselect\t${bindSubject(selectCall.sql)}\t${JSON.stringify(["auth0|subject"])}\n`
    );
    const created = createCall.options.instance.get({ plain: true });
    assert.deepEqual(created.appMetadata, {});
    assert.deepEqual(created.favoriteRouteIds, []);
    assert.equal(created.subject, "auth0|subject");
    assert.equal(created.createdAt.getTime(), fixed.getTime());
    assert.equal(created.updatedAt.getTime(), fixed.getTime());
    assert.match(createCall.sql.query, /unique_violation/);
    process.stdout.write(
      `USER_SETTINGS_SQL\tcreate\tINSERT INTO "UserSettings" ("appMetadata","favoriteRouteIds","subject","createdAt","updatedAt") VALUES ($1,$2,$3,$4,$4) ON CONFLICT ("subject") DO NOTHING RETURNING "appMetadata","favoriteRouteIds","subject","createdAt","updatedAt";\t${JSON.stringify(["jsonb-object", "jsonb-array", "auth0|subject", "same-timestamp"])}\n`
    );
    for (const [kind, statement] of updates) {
      process.stdout.write(
        `USER_SETTINGS_SQL\t${kind}\t${statement.query}\t${JSON.stringify(logicalBinds(kind, statement.bind))}\n`
      );
    }
    process.stdout.write("USER_SETTINGS_SQL\tnoop\tno-query\tno-clock\n");
  } finally {
    utils.now = originalNow;
  }
}

async function main() {
  await observeSource();
  observeRuleExtensions();
  await observeSql();
}

main().catch((error) => {
  console.error(error);
  process.exitCode = 1;
});
