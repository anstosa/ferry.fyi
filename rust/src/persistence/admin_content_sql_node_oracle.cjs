"use strict";

const assert = require("node:assert/strict");
const fs = require("node:fs");
const path = require("node:path");
const process = require("node:process");
const { compileFunction } = require("node:vm");
const ts = require("typescript");
const { DataTypes, Model, Sequelize } = require("sequelize");

const HERE = path.dirname(
  require.resolve("./admin_content_sql_node_oracle.cjs")
);
const REPOSITORY_ROOT = process.env.REPO_ROOT ?? path.resolve(HERE, "../../..");

// read one exact TypeScript source file into a syntax tree
function parse(relativePath) {
  const filename = path.join(REPOSITORY_ROOT, relativePath);
  return ts.createSourceFile(
    filename,
    fs.readFileSync(filename, "utf8"),
    ts.ScriptTarget.ES2022,
    true
  );
}

// transpile one exact source module against an explicit closed dependency set
function loadTypeScript(relativePath, dependencies) {
  const filename = path.join(REPOSITORY_ROOT, relativePath);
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
  // reject syntax failures in the exact current source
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
  const exports = module.exports;
  // admit only the reviewed source closure
  function load(specifier) {
    // reject every undeclared runtime dependency
    if (!Object.hasOwn(dependencies, specifier)) {
      throw new Error(`unreviewed admin-content SQL dependency: ${specifier}`);
    }
    return dependencies[specifier];
  }
  compileFunction(
    result.outputText,
    ["exports", "require", "module", "__filename", "__dirname"],
    { filename }
  )(exports, load, module, filename, path.dirname(filename));
  return module.exports;
}

// compile only the actual model class and init call with an inert Sequelize owner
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
        target: ts.ScriptTarget.ES2022,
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

// return SQL text from either installed Sequelize query representation
function queryText(sql) {
  return typeof sql === "string" ? sql : sql.query;
}

// return binds from either installed Sequelize query representation
function queryBinds(sql, options) {
  return typeof sql === "string" ? options.bind : sql.bind;
}

// build exact models and exact source services without opening a connection
function fixture() {
  const sequelize = new Sequelize(
    "postgres://fixture:fixture@127.0.0.1:1/fixture",
    { dialect: "postgres", logging: false }
  );
  // fail before any unmocked driver boundary could open a socket
  sequelize.connectionManager.getConnection = async () =>
    assert.fail("database connection forbidden");
  const Announcement = actualModel(sequelize, "Announcement");
  const SiteControl = actualModel(sequelize, "SiteControl");
  const objects = loadTypeScript("shared/lib/objects.ts", {
    "./arrays": {
      isArray: Array.isArray,
      // retain only the inert definition needed while loading objects.ts
      isEmpty(value) {
        return value.length === 0;
      },
    },
  });
  const publicContent = loadTypeScript("server/services/public/content.ts", {
    "shared/lib/objects": objects,
    "~/models/Announcement": { Announcement },
    "~/models/SiteControl": { SiteControl },
  });
  const adminPublicContent = {
    ...publicContent,
    // isolate the owner announcement query while retaining exact public fields
    async getPublicContent() {
      return {
        announcements: [],
        crawlerPolicy: { aiCrawlers: "allow", disallowPaths: [] },
        leaderboardIndexingEnabled: true,
        leaderboardSharingEnabled: true,
        maintenance: { enabled: false, message: "" },
      };
    },
  };
  const adminContent = loadTypeScript("server/lib/admin/content.ts", {
    crypto: { randomUUID: () => "123e4567-e89b-42d3-a456-426614174000" },
    "shared/lib/objects": objects,
    "~/models/Announcement": { Announcement },
    "~/models/SiteControl": { SiteControl },
    "~/services/public/content": adminPublicContent,
  });
  return { sequelize, Announcement, SiteControl, adminContent };
}

// build one existing announcement instance with clean previous values
function announcementRow(Announcement) {
  return Announcement.build(
    {
      body: "Old body",
      createdAt: new Date(0),
      id: "123e4567-e89b-42d3-a456-426614174000",
      published: false,
      title: "Same title",
      updatedAt: new Date(0),
    },
    { isNewRecord: false, raw: true }
  );
}

// build one existing singleton instance with exact raw crawler JSON
function siteRow(SiteControl, crawlerPolicy) {
  return SiteControl.build(
    {
      adsEnabled: false,
      crawlerPolicy,
      createdAt: new Date(0),
      key: "public",
      leaderboardIndexingEnabled: true,
      leaderboardSharingEnabled: true,
      maintenanceEnabled: false,
      maintenanceMessage: "",
      updatedAt: new Date(0),
    },
    { isNewRecord: false, raw: true }
  );
}

// observe the exact owner announcement query generated by current source options
async function observeAdminRead() {
  const f = fixture();
  const queries = [];
  f.sequelize.query = async (sql, options) => {
    queries.push(queryText(sql));
    assert.equal(options.model, f.Announcement);
    return [];
  };
  await f.adminContent.getAdminContent();
  assert.deepEqual(queries, [
    'SELECT "body", "id", "published", "title", "createdAt", "updatedAt" FROM "Announcements" AS "Announcement" ORDER BY "Announcement"."updatedAt" DESC, "Announcement"."id" ASC;',
  ]);
  process.stdout.write(`ADMIN_CONTENT_SQL\tadmin-read\t${queries[0]}\n`);
}

// observe the exact primary-key lookup used by installed announcement findOrCreate
async function observeAnnouncementLookup() {
  const f = fixture();
  const queries = [];
  const transaction = { commit: async () => {}, id: "fixture" };
  f.sequelize.transaction = async () => transaction;
  f.sequelize.query = async (sql, options) => {
    queries.push(queryText(sql));
    assert.equal(options.model, f.Announcement);
    return announcementRow(f.Announcement);
  };
  const row = announcementRow(f.Announcement);
  const result = await f.Announcement.findOrCreate({
    defaults: {
      body: row.body,
      id: row.id,
      published: row.published,
      title: row.title,
    },
    where: { id: row.id },
  });
  assert.equal(result[1], false);
  assert.deepEqual(queries, [
    'SELECT "body", "id", "published", "title", "createdAt", "updatedAt" FROM "Announcements" AS "Announcement" WHERE "Announcement"."id" = \'123e4567-e89b-42d3-a456-426614174000\';',
  ]);
  process.stdout.write(`ADMIN_CONTENT_SQL\tannouncement-find\t${queries[0]}\n`);
}

// inspect actual announcement creation defaults and managed timestamp identity
async function observeAnnouncementInsert() {
  const f = fixture();
  const transaction = { commit: async () => {}, id: "fixture" };
  f.sequelize.transaction = async () => transaction;
  let inserted = false;
  f.sequelize.query = async (sql, options) => {
    // the first installed query is the missing primary-key read
    if (options.type === "SELECT") {
      return null;
    }
    assert.equal(options.type, "INSERT");
    assert.equal(options.instance.constructor, f.Announcement);
    const values = options.instance.get({ plain: true });
    assert.equal(values.body, "Created body");
    assert.equal(values.id, "123e4567-e89b-42d3-a456-426614174000");
    assert.equal(values.published, true);
    assert.equal(values.title, "Created title");
    assert.ok(
      values.createdAt instanceof Date && values.updatedAt instanceof Date
    );
    assert.equal(values.createdAt.getTime(), values.updatedAt.getTime());
    assert.ok(queryText(sql).includes('INSERT INTO "Announcements"'));
    inserted = true;
    return [options.instance, 1];
  };
  const [row, created] = await f.Announcement.findOrCreate({
    defaults: {
      body: "Created body",
      id: "123e4567-e89b-42d3-a456-426614174000",
      published: true,
      title: "Created title",
    },
    where: { id: "123e4567-e89b-42d3-a456-426614174000" },
  });
  assert.equal(row.body, "Created body");
  assert.equal(created, true);
  assert.equal(inserted, true);
  process.stdout.write(
    "ADMIN_CONTENT_SQL\tannouncement-create\tbody,id,published,title,createdAt,updatedAt\tsame-clock\n"
  );
}

// run the exact service update against a clean actual model instance
async function observeAnnouncementUpdate() {
  const f = fixture();
  const row = announcementRow(f.Announcement);
  f.Announcement.findOrCreate = async (options) => {
    assert.deepEqual(options.where, { id: row.id });
    return [row, false];
  };
  const queries = [];
  f.sequelize.query = async (sql, options) => {
    queries.push({
      binds: queryBinds(sql, options),
      sql: queryText(sql),
      values: options.instance.get({ plain: true }),
    });
    return [options.instance, 1];
  };
  const output = await f.adminContent.saveAnnouncement(row.id, {
    body: "New body",
    published: false,
    title: "Same title",
  });
  assert.equal(output.body, "New body");
  assert.equal(queries.length, 1);
  assert.equal(
    queries[0].sql,
    'UPDATE "Announcements" SET "body"=$1,"updatedAt"=$2 WHERE "id" = $3'
  );
  assert.equal(queries[0].binds[0], "New body");
  assert.equal(queries[0].binds[2], row.id);

  const noop = announcementRow(f.Announcement);
  f.Announcement.findOrCreate = async () => [noop, false];
  queries.length = 0;
  await f.adminContent.saveAnnouncement(noop.id, {
    body: "Old body",
    published: false,
    title: "Same title",
  });
  assert.deepEqual(queries, []);
  process.stdout.write(
    'ADMIN_CONTENT_SQL\tannouncement-update\tUPDATE "Announcements" SET "body"=$1,"updatedAt"=$2 WHERE "id" = $3\n'
  );
  process.stdout.write("ADMIN_CONTENT_SQL\tannouncement-noop\tno-query\n");
}

// observe focused singleton dirty fields and true no-op JSON comparison
async function observeSiteUpdates() {
  const f = fixture();
  const queries = [];
  f.sequelize.query = async (sql, options) => {
    queries.push({ binds: queryBinds(sql, options), sql: queryText(sql) });
    return [options.instance, 1];
  };
  const maintenance = siteRow(f.SiteControl, {
    aiCrawlers: "allow",
    disallowPaths: [],
  });
  f.SiteControl.findOrCreate = async () => [maintenance, false];
  await f.adminContent.setMaintenance({ enabled: false, message: "Changed" });
  assert.equal(
    queries[0].sql,
    'UPDATE "SiteControls" SET "maintenanceMessage"=$1,"updatedAt"=$2 WHERE "key" = $3'
  );
  assert.deepEqual(
    [queries[0].binds[0], queries[0].binds[2]],
    ["Changed", "public"]
  );

  queries.length = 0;
  const settings = siteRow(f.SiteControl, {
    aiCrawlers: "allow",
    disallowPaths: [],
    extra: true,
  });
  f.SiteControl.findOrCreate = async () => [settings, false];
  await f.adminContent.saveSiteSettings({
    crawlerPolicy: { aiCrawlers: "allow", disallowPaths: [] },
    leaderboardIndexingEnabled: true,
    leaderboardSharingEnabled: true,
    maintenance: { enabled: false, message: "Changed" },
  });
  assert.equal(
    queries[0].sql,
    'UPDATE "SiteControls" SET "crawlerPolicy"=$1,"maintenanceMessage"=$2,"updatedAt"=$3 WHERE "key" = $4'
  );
  assert.deepEqual(JSON.parse(queries[0].binds[0]), {
    aiCrawlers: "allow",
    disallowPaths: [],
  });

  queries.length = 0;
  const reordered = siteRow(f.SiteControl, {
    disallowPaths: [],
    aiCrawlers: "allow",
  });
  f.SiteControl.findOrCreate = async () => [reordered, false];
  await f.adminContent.setCrawlerPolicy({
    aiCrawlers: "allow",
    disallowPaths: [],
  });
  assert.deepEqual(queries, []);
  process.stdout.write(
    'ADMIN_CONTENT_SQL\tmaintenance-update\tUPDATE "SiteControls" SET "maintenanceMessage"=$1,"updatedAt"=$2 WHERE "key" = $3\n'
  );
  process.stdout.write(
    'ADMIN_CONTENT_SQL\tsettings-update\tUPDATE "SiteControls" SET "crawlerPolicy"=$1,"maintenanceMessage"=$2,"updatedAt"=$3 WHERE "key" = $4\n'
  );
  process.stdout.write("ADMIN_CONTENT_SQL\tcrawler-key-order-noop\tno-query\n");
}

// execute only inert exact-source observations
async function main() {
  await observeAdminRead();
  await observeAnnouncementLookup();
  await observeAnnouncementInsert();
  await observeAnnouncementUpdate();
  await observeSiteUpdates();
  process.stderr.write("admin content SQL actual source oracle passed\n");
}

// preserve the original oracle failure stack
main().catch((error) => {
  process.stderr.write(`${error.stack ?? error}\n`);
  process.exitCode = 1;
});
