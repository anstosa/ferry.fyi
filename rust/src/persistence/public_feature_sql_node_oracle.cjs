"use strict";

const assert = require("node:assert/strict");
const fs = require("node:fs");
const process = require("node:process");
const { compileFunction } = require("node:vm");
const ts = require("typescript");
const { DataTypes, Model, Sequelize } = require("sequelize");

const root = process.env.REPO_ROOT;
assert.ok(root, "explicit source root required");

// parse reviewed source without importing the application or its database
function parse(file) {
  return ts.createSourceFile(
    file,
    fs.readFileSync(`${root}/${file}`, "utf8"),
    ts.ScriptTarget.ES2022,
    true
  );
}

// select one exact top-level source declaration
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

// execute only the reviewed declarations with closed dependencies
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

// bind the actual public service and policy declarations to inert FeatureFlag operations
function actualFlags(FeatureFlag) {
  const policy = parse("server/lib/leaderboardAutomaticPolicy.ts");
  const flags = parse("server/lib/leaderboardFlags.ts");
  const publicService = parse("server/services/public/leaderboards.ts");
  return compile(
    [
      declaration(policy, "LEADERBOARDS_FLAG"),
      declaration(policy, "AUTOMATIC_LEADERBOARD_CHECKINS_FLAG"),
      ...[
        "AUTOMATIC_CHECKINS_FLAG",
        "getFlag",
        "isPublicFeatureEnabled",
        "leaderboardsEnabled",
        "automaticLeaderboardCheckinsEnabled",
        "getLeaderboardFlags",
      ].map((name) => declaration(flags, name)),
      declaration(publicService, "publicLeaderboardsEnabled"),
      "return { getFlag, getLeaderboardFlags, publicLeaderboardsEnabled, automaticLeaderboardCheckinsEnabled };",
    ].join("\n"),
    { FeatureFlag }
  );
}

// initialize only the actual installed public flag model with no application connection
function actualModel() {
  const sequelize = new Sequelize(
    "postgres://fixture:fixture@127.0.0.1:1/fixture",
    { dialect: "postgres", logging: false }
  );
  sequelize.connectionManager.getConnection = async () =>
    assert.fail("database connection forbidden");
  const source = parse("server/models/FeatureFlag.ts");
  const statements = source.statements.filter(
    (node) =>
      (ts.isClassDeclaration(node) && node.name?.text === "FeatureFlag") ||
      (ts.isExpressionStatement(node) &&
        ts.isCallExpression(node.expression) &&
        node.expression.expression.getText(source) === "FeatureFlag.init")
  );
  assert.equal(statements.length, 2);
  const { FeatureFlag } = compile(
    statements.map((node) => node.getText(source)).join("\n"),
    { DataTypes, Model, db: sequelize }
  );
  return { sequelize, FeatureFlag };
}

// capture actual installed SELECT and INSERT model defaults without executing a query
async function observeSql() {
  const { sequelize, FeatureFlag } = actualModel();
  const flags = actualFlags(FeatureFlag);
  const tx = { id: "fixture", commit: async () => {} };
  sequelize.transaction = async () => tx;
  const known = FeatureFlag.build({
    name: "leaderboards",
    enabled: true,
    killSwitch: false,
    serverPolicyGeneration: 3,
  });
  let select;
  sequelize.query = async (sql, options) => {
    assert.equal(options.model, FeatureFlag);
    select = sql;
    return known;
  };
  assert.equal(await flags.getFlag("leaderboards"), known);
  assert.ok(select.includes('"FeatureFlags"'));
  process.stdout.write(`FEATURE_SQL\t${select}\n`);
  FeatureFlag.findOne = async () => null;
  let create;
  sequelize.query = async (sql, options) => {
    assert.equal(options.type, "INSERT");
    assert.equal(options.transaction.id, tx.id);
    assert.ok(
      (typeof sql === "string" ? sql : sql.query).includes('"FeatureFlags"')
    );
    const values = options.instance.get({ plain: true });
    assert.equal(values.name, "automaticLeaderboardCheckins");
    assert.equal(values.enabled, false);
    assert.equal(values.killSwitch, false);
    assert.equal(values.serverPolicyGeneration, 0);
    assert.ok(
      values.createdAt instanceof Date && values.updatedAt instanceof Date
    );
    assert.equal(values.createdAt.getTime(), values.updatedAt.getTime());
    create = values;
    return [options.instance, 1];
  };
  await flags.getFlag("automaticLeaderboardCheckins");
  assert.ok(create);
  process.stdout.write(
    `FEATURE_CREATE\t${create.name}\t${create.enabled}\t${create.killSwitch}\t${create.serverPolicyGeneration}\tsame-clock\n`
  );
}

// evaluate exact source public decisions and record which flags were admitted
async function observeCase(name, operation, manual, automatic) {
  const trace = [];
  const flags = actualFlags({
    findOrCreate: async (options) => {
      const flag = options.where.name;
      assert.ok(
        flag === "leaderboards" || flag === "automaticLeaderboardCheckins"
      );
      assert.equal(options.transaction, undefined);
      assert.deepEqual(options.defaults, {
        enabled: false,
        killSwitch: false,
        name: flag,
        serverPolicyGeneration: 0,
      });
      trace.push(flag);
      const value = flag === "leaderboards" ? manual : automatic;
      // reject a source read without exposing private feature or allowlist effects
      if (value === "error") throw new Error("fixture source failed");
      return [
        { enabled: value !== "off", killSwitch: value === "kill" },
        false,
      ];
    },
  });
  let outcome;
  try {
    const value = await flags[operation]();
    outcome =
      typeof value === "boolean"
        ? String(value)
        : `${value.leaderboardsEnabled},${value.automaticLeaderboardCheckinsEnabled}`;
  } catch (error) {
    assert.equal(error.message, "fixture source failed");
    outcome = "error";
  }
  process.stdout.write(
    `FEATURE_READ\t${name}\t${trace.join(",")}\t${outcome}\n`
  );
}

// verify the real SSR service binds the public, never subject-specific, function
function assertSsrBinding() {
  const source = parse("server/ssr/composition.ts");
  const matches = [];
  // inspect only the exact typed service object
  function visit(node) {
    if (
      ts.isVariableDeclaration(node) &&
      node.name.getText(source) === "services" &&
      node.type?.getText(source) === "PublicSsrSnapshotServices"
    )
      matches.push(node.initializer);
    ts.forEachChild(node, visit);
  }
  visit(source);
  assert.equal(matches.length, 1);
  assert.ok(ts.isObjectLiteralExpression(matches[0]));
  const properties = matches[0].properties.filter(
    (node) =>
      ts.isPropertyAssignment(node) &&
      node.name.getText(source) === "getPublicLeaderboardsEnabled"
  );
  assert.equal(properties.length, 1);
  assert.equal(
    properties[0].initializer.getText(source),
    "publicLeaderboardsEnabled"
  );
}

// run only deterministic closed source observations
async function main() {
  assertSsrBinding();
  await observeSql();
  for (const args of [
    ["both-on", "getLeaderboardFlags", "on", "on"],
    ["parent-off", "getLeaderboardFlags", "off", "on"],
    ["parent-kill", "getLeaderboardFlags", "kill", "on"],
    ["automatic-kill", "getLeaderboardFlags", "on", "kill"],
    ["parent-error", "getLeaderboardFlags", "error", "on"],
    ["automatic-error", "getLeaderboardFlags", "on", "error"],
    ["ssr-single", "publicLeaderboardsEnabled", "on", "error"],
    [
      "automatic-short-circuit",
      "automaticLeaderboardCheckinsEnabled",
      "off",
      "error",
    ],
    ["automatic-sequential", "automaticLeaderboardCheckinsEnabled", "on", "on"],
  ])
    await observeCase(...args);
}

main().catch((error) => {
  process.stderr.write(`${error.stack ?? error}\n`);
  process.exitCode = 1;
});
