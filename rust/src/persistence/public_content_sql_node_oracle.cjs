"use strict";

const assert = require("node:assert/strict");
const fs = require("node:fs");
const process = require("node:process");
const { compileFunction } = require("node:vm");
const ts = require("typescript");
const {
  DataTypes,
  Model,
  Sequelize,
  UniqueConstraintError,
} = require("sequelize");

const root = process.env.REPO_ROOT;
assert.ok(root, "explicit source root required");

// read only exact model and service source files
function parse(file) {
  return ts.createSourceFile(
    file,
    fs.readFileSync(`${root}/${file}`, "utf8"),
    ts.ScriptTarget.ES2022,
    true
  );
}

// select one top-level declaration without executing imports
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

// compile only the reviewed declarations with injected inert dependencies
function compile(text, bindings) {
  const result = ts.transpileModule(text, {
    compilerOptions: {
      module: ts.ModuleKind.CommonJS,
      target: ts.ScriptTarget.ES2022,
      // preserve the server register-esbuild class-field behavior
      useDefineForClassFields: false,
    },
    reportDiagnostics: true,
  });
  assert.equal(result.diagnostics?.length ?? 0, 0);
  const exports = {};
  const run = compileFunction(result.outputText, [
    "exports",
    ...Object.keys(bindings),
  ]);
  return run(exports, ...Object.values(bindings)) ?? exports;
}

// initialize the actual Sequelize model without importing the database owner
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

// construct only an inert installed query generator and model pair
function fixture() {
  const sequelize = new Sequelize(
    "postgres://fixture:fixture@127.0.0.1:1/fixture",
    { dialect: "postgres", logging: false }
  );
  // a missing interception fails before any driver connection is attempted
  sequelize.connectionManager.getConnection = async () =>
    assert.fail("database connection forbidden");
  const SiteControl = actualModel(sequelize, "SiteControl");
  const Announcement = actualModel(sequelize, "Announcement");
  const service = parse("server/services/public/content.ts");
  const getSiteControl = compile(
    [
      declaration(service, "SITE_CONTROL_KEY"),
      declaration(service, "defaultCrawlerPolicy"),
      declaration(service, "getSiteControl"),
      "return getSiteControl;",
    ].join("\n"),
    { SiteControl }
  );
  const getPublicContent = compile(
    [declaration(service, "getPublicContent"), "return getPublicContent;"].join(
      "\n"
    ),
    { Announcement, getSiteControl, asCrawlerPolicy: (value) => value }
  );
  return {
    sequelize,
    SiteControl,
    Announcement,
    getSiteControl,
    getPublicContent,
  };
}

// observe exact current installed SELECT statements from actual service options
async function observeQueries() {
  const f = fixture();
  const queries = [];
  const row = f.SiteControl.build({ key: "public" });
  const transaction = { commit: async () => {}, id: "fixture" };
  f.sequelize.transaction = async () => transaction;
  f.sequelize.query = async (sql, options) => {
    queries.push(sql);
    // only the two known read models are allowed across this inert boundary
    if (options.model === f.SiteControl) return row;
    assert.equal(options.model, f.Announcement);
    return [];
  };
  await f.getPublicContent();
  assert.equal(queries.length, 2);
  const singleton = queries.find((sql) => sql.includes('FROM "SiteControls"'));
  const announcements = queries.find((sql) =>
    sql.includes('FROM "Announcements"')
  );
  assert.ok(singleton && announcements);
  process.stdout.write(`CONTENT_SQL\tsite\t${singleton}\n`);
  process.stdout.write(`CONTENT_SQL\tannouncements\t${announcements}\n`);
}

// inspect the actual installed create bind and managed model timestamps
async function observeInsert() {
  const f = fixture();
  const tx = { commit: async () => {}, id: "fixture" };
  f.sequelize.transaction = async () => tx;
  f.SiteControl.findOne = async () => null;
  let inserted = false;
  f.sequelize.query = async (sql, options) => {
    assert.equal(options.type, "INSERT");
    // installed query-interface clones the inert plain transaction fixture
    assert.equal(options.transaction.id, tx.id);
    assert.equal(options.instance.constructor, f.SiteControl);
    assert.ok(
      (typeof sql === "string" ? sql : sql.query).includes('"SiteControls"')
    );
    const values = options.instance.get({ plain: true });
    assert.equal(values.key, "public");
    assert.deepEqual(values.crawlerPolicy, {
      aiCrawlers: "allow",
      disallowPaths: [],
    });
    assert.equal(values.leaderboardIndexingEnabled, true);
    assert.equal(values.leaderboardSharingEnabled, true);
    assert.equal(values.maintenanceEnabled, false);
    assert.equal(values.maintenanceMessage, "");
    assert.equal(values.adsEnabled, false);
    assert.ok(
      values.createdAt instanceof Date && values.updatedAt instanceof Date
    );
    assert.equal(values.createdAt.getTime(), values.updatedAt.getTime());
    inserted = true;
    return [options.instance, 1];
  };
  await f.getSiteControl();
  assert.equal(inserted, true);
  process.stdout.write(
    "CONTENT_CREATE\tpublic\tallow\t[]\ttrue\ttrue\tfalse\t\tfalse\tsame-clock\n"
  );
}

// execute the actual installed findOrCreate transaction orchestration with inert methods
async function observeCase(name) {
  const f = fixture();
  const trace = [];
  const row = f.SiteControl.build({ key: "public" });
  const failure = new Error("fixture-failure");
  const tx = {
    id: "fixture",
    // preserve the installed finally commit even after an earlier error
    commit: async () => {
      trace.push("commit");
      if (name === "commit-fail") throw failure;
    },
  };
  f.sequelize.transaction = async () => {
    trace.push("begin");
    if (name === "begin-fail") throw failure;
    return tx;
  };
  f.SiteControl.findOne = async (options) => {
    assert.deepEqual(options.where, { key: "public" });
    // distinguish the conflict reread outside the internal transaction
    if (options.transaction === null) {
      trace.push("outside-read");
      return name === "race-missing" ? null : row;
    }
    assert.equal(options.transaction, tx);
    trace.push("inside-read");
    if (name === "read-fail") throw failure;
    return name === "existing" || name === "commit-fail" ? row : null;
  };
  f.SiteControl.create = async (values, options) => {
    trace.push("create");
    assert.deepEqual(values, {
      crawlerPolicy: { aiCrawlers: "allow", disallowPaths: [] },
      key: "public",
      leaderboardIndexingEnabled: true,
      leaderboardSharingEnabled: true,
      maintenanceEnabled: false,
      maintenanceMessage: "",
    });
    assert.equal(options.transaction, tx);
    assert.equal(options.exception, true);
    assert.equal(options.returning, true);
    // only the real public singleton unique-key conflict admits the outside read
    if (name === "race" || name === "race-missing") {
      throw new UniqueConstraintError({
        fields: { key: "public" },
        errors: [],
      });
    }
    if (name === "create-fail") throw failure;
    return row;
  };
  let outcome;
  try {
    assert.equal(await f.getSiteControl(), row);
    outcome = "ok";
  } catch (error) {
    outcome =
      error instanceof UniqueConstraintError ? "conflict-missing" : "error";
  }
  process.stdout.write(`CONTENT_TX\t${name}\t${trace.join(",")}\t${outcome}\n`);
}

// retain deterministic query and transaction observations
async function main() {
  await observeQueries();
  await observeInsert();
  // execute every explicit singleton branch with no real database
  for (const name of [
    "existing",
    "created",
    "race",
    "race-missing",
    "begin-fail",
    "read-fail",
    "create-fail",
    "commit-fail",
  ])
    await observeCase(name);
}

main().catch((error) => {
  process.stderr.write(`${error.stack ?? error}\n`);
  process.exitCode = 1;
});
