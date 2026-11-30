"use strict";

const assert = require("node:assert/strict");
const { createHash } = require("node:crypto");
const fs = require("node:fs");
const path = require("node:path");
const process = require("node:process");
const { compileFunction } = require("node:vm");
const {
  DataTypes,
  Model,
  QueryTypes,
  Sequelize,
  Transaction,
} = require("sequelize");
const { injectReplacements } = require("sequelize/lib/utils/sql");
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

// compile reviewed declarations with a closed inert binding set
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

// compile the exact current campaign mutation service without application imports
function actualService(bindings) {
  const source = parse("server/lib/admin/adCampaigns.ts");
  const names = [
    "iso",
    "asCampaign",
    "normalizedDate",
    "normalizedReportName",
    "scheduleAdCampaign",
    "endAdCampaign",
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

// observe one complete installed Sequelize statement without a connection
async function captureQuery(queries, run, response) {
  const previous = run.sequelize.query;
  run.sequelize.query = async (sql, options) => {
    queries.push({ binds: queryBinds(sql, options), sql: queryText(sql) });
    return response(options);
  };
  // restore query ownership after observation
  try {
    await run.operation();
  } finally {
    run.sequelize.query = previous;
  }
}

// print one complete statement and its source-semantic logical bind list
function printSql(label, sql, binds) {
  process.stdout.write(
    `ADMIN_AD_CAMPAIGN_SOURCE_SQL\t${label}\t${JSON.stringify(sql)}\t${JSON.stringify(binds)}\n`
  );
}

// build one source-equivalent placement row
function placementRow() {
  return {
    advertiserName: "Advertiser",
    arrivalTerminalId: null,
    body: "Body",
    ctaLabel: "Learn",
    departureTerminalId: "7",
    enabled: true,
    headline: "Headline",
    key: "homepage",
    slot: "home",
    targetUrl: "https://example.test",
  };
}

// build one source-equivalent mutable campaign instance
function campaignRow(trace, captured, endedEarlyAt = null) {
  return {
    advertiserName: "Advertiser",
    arrivalTerminalId: null,
    body: "Body",
    ctaLabel: "Learn",
    departureTerminalId: "7",
    endedEarlyAt,
    endsAt: new Date("2026-12-02T00:00:00.000Z"),
    headline: "Headline",
    id: "11111111-1111-4111-8111-111111111111",
    placementKey: "homepage",
    reportName: "Report",
    slot: "home",
    startsAt: new Date("2026-12-01T00:00:00.000Z"),
    targetUrl: "https://example.test",
    // preserve the source reload call and lock options
    async reload(options) {
      trace.push("campaign-reload");
      captured.reload = options;
      return this;
    },
    // preserve the source instance update and exact mutable field mask
    async update(values, options) {
      trace.push("campaign-update");
      captured.update = { options, values };
      this.endedEarlyAt = values.endedEarlyAt;
      return this;
    },
  };
}

// execute both successful source mutations and retain their exact model options
async function observeSource() {
  const trace = [];
  const captured = {};
  const transaction = { LOCK: { UPDATE: "UPDATE" }, id: "source-transaction" };
  const placement = placementRow();
  const campaign = campaignRow(trace, captured);
  let campaignLookup = campaign;
  let overlapRows = [];
  let databaseNowRows = [{ now: new Date("2026-12-01T12:00:00.000Z") }];
  const db = {
    // preserve callback transaction commit and rollback behavior
    async transaction(callback) {
      trace.push("begin");
      // commit only successful callbacks
      try {
        const result = await callback(transaction);
        trace.push("commit");
        return result;
      } catch (error) {
        // expose rollback before rethrowing
        trace.push("rollback");
        throw error;
      }
    },
    // capture the two exact raw query invocations
    async query(sql, options) {
      // distinguish the database clock query
      if (sql.includes("NOW")) {
        trace.push("database-now");
        captured.databaseNow = { options, sql };
        return databaseNowRows;
      }
      trace.push("overlap");
      captured.overlap = { options, sql };
      return overlapRows;
    },
  };
  const AdPlacement = {
    // capture schedule and end placement locks independently
    async findByPk(key, options) {
      const label = captured.schedulePlacement ? "end" : "schedule";
      trace.push(`${label}-placement`);
      captured[`${label}Placement`] = { key, options };
      return placement;
    },
  };
  const AdCampaign = {
    // capture the initial unlocked end lookup
    async findByPk(id, options) {
      trace.push("campaign-find");
      captured.campaignFind = { id, options };
      return campaignLookup;
    },
    // capture the immutable snapshot object supplied to model creation
    async create(values, options) {
      trace.push("campaign-create");
      captured.create = { options, values };
      return { ...values, endedEarlyAt: null };
    },
  };
  const service = actualService({
    AdCampaign,
    AdPlacement,
    QueryTypes,
    db,
    isObject: (value) => value !== null && typeof value === "object",
    randomUUID: () => "22222222-2222-4222-8222-222222222222",
  });

  const scheduled = await service.scheduleAdCampaign({
    endsAt: "2026-12-04T00:00:00.000Z",
    placementKey: "homepage",
    reportName: " Report ",
    startsAt: "2026-12-03T00:00:00.000Z",
  });
  assert.equal(scheduled.reportName, "Report");
  assert.deepEqual(trace.splice(0), [
    "begin",
    "schedule-placement",
    "overlap",
    "campaign-create",
    "commit",
  ]);
  const ended = await service.endAdCampaign(campaign.id);
  assert.equal(ended.endedEarlyAt, "2026-12-01T12:00:00.000Z");
  assert.deepEqual(trace.splice(0), [
    "begin",
    "campaign-find",
    "end-placement",
    "campaign-reload",
    "database-now",
    "campaign-update",
    "commit",
  ]);
  assert.equal(captured.schedulePlacement.options.lock, "UPDATE");
  assert.equal(captured.endPlacement.options.lock, "UPDATE");
  assert.equal(captured.reload.lock, "UPDATE");
  assert.deepEqual(Object.keys(captured.update.values), ["endedEarlyAt"]);

  overlapRows = [{ id: "overlap" }];
  await assert.rejects(
    service.scheduleAdCampaign({
      endsAt: "2026-12-04T00:00:00.000Z",
      placementKey: "homepage",
      reportName: "Report",
      startsAt: "2026-12-03T00:00:00.000Z",
    }),
    { message: "Campaign schedule overlaps an existing campaign" }
  );
  assert.deepEqual(trace.splice(0), [
    "begin",
    "end-placement",
    "overlap",
    "rollback",
  ]);
  overlapRows = [];

  campaignLookup = null;
  await assert.rejects(service.endAdCampaign(campaign.id), {
    message: "Ad campaign not found",
  });
  assert.deepEqual(trace.splice(0), ["begin", "campaign-find", "rollback"]);
  campaignLookup = campaignRow(
    trace,
    captured,
    new Date("2026-12-01T11:00:00.000Z")
  );
  await service.endAdCampaign(campaign.id);
  assert.deepEqual(trace.splice(0), [
    "begin",
    "campaign-find",
    "end-placement",
    "campaign-reload",
    "commit",
  ]);
  campaignLookup = campaign;
  databaseNowRows = [];
  campaign.endedEarlyAt = null;
  await assert.rejects(service.endAdCampaign(campaign.id), {
    message: "Could not end ad campaign",
  });
  assert.deepEqual(trace.splice(0), [
    "begin",
    "campaign-find",
    "end-placement",
    "campaign-reload",
    "database-now",
    "rollback",
  ]);
  process.stdout.write(
    "ADMIN_AD_CAMPAIGN_SOURCE\tplacement-lock-before-overlap\t" +
      "campaign-read-before-placement-lock-before-reload\trollback-on-errors\n"
  );
  return captured;
}

// project source options through installed Sequelize query generation
async function observeSql(captured) {
  const sequelize = new Sequelize(
    "postgres://fixture:fixture@127.0.0.1:1/fixture",
    { dialect: "postgres", logging: false }
  );
  sequelize.connectionManager.getConnection = async () =>
    assert.fail("database connection forbidden");
  const AdPlacement = actualModel(sequelize, "AdPlacement");
  const AdCampaign = actualModel(sequelize, "AdCampaign");
  const transaction = new Transaction(sequelize);
  const placement = AdPlacement.build(
    {
      ...placementRow(),
      createdAt: new Date("2026-11-01T00:00:00.000Z"),
      updatedAt: new Date("2026-11-01T00:00:00.000Z"),
    },
    { isNewRecord: false, raw: true }
  );
  const campaign = AdCampaign.build(
    {
      ...campaignRow([], {}),
      createdAt: new Date("2026-11-01T00:00:00.000Z"),
      updatedAt: new Date("2026-11-01T00:00:00.000Z"),
    },
    { isNewRecord: false, raw: true }
  );
  const queries = [];

  await captureQuery(
    queries,
    {
      operation: () =>
        AdPlacement.findByPk(captured.schedulePlacement.key, {
          ...captured.schedulePlacement.options,
          transaction,
        }),
      sequelize,
    },
    () => placement
  );
  printSql("placement_schedule", queries.at(-1).sql, ["TEXT:homepage"]);

  const overlapSql = injectReplacements(
    captured.overlap.sql,
    sequelize.dialect,
    captured.overlap.options.replacements
  );
  printSql("overlap", overlapSql, [
    "TEXT:homepage",
    "DATE:2026-12-04T00:00:00.000Z",
    "DATE:2026-12-03T00:00:00.000Z",
  ]);

  await captureQuery(
    queries,
    {
      operation: () =>
        AdCampaign.create(captured.create.values, { transaction }),
      sequelize,
    },
    (options) => [options.instance, 1]
  );
  const insert = queries.at(-1);
  assert.equal(insert.binds.length, 15);
  assert.equal(insert.binds[13], insert.binds[14]);
  printSql("insert", insert.sql, [
    "TEXT:Advertiser",
    null,
    "TEXT:Body",
    "TEXT:Learn",
    "TEXT:7",
    "DATE:2026-12-04T00:00:00.000Z",
    "TEXT:Headline",
    "UUID:22222222-2222-4222-8222-222222222222",
    "TEXT:homepage",
    "TEXT:Report",
    "TEXT:home",
    "DATE:2026-12-03T00:00:00.000Z",
    "TEXT:https://example.test",
    "MODEL_NOW",
    "MODEL_NOW",
  ]);

  await captureQuery(
    queries,
    {
      operation: () =>
        AdCampaign.findByPk(captured.campaignFind.id, { transaction }),
      sequelize,
    },
    () => campaign
  );
  printSql("campaign_find", queries.at(-1).sql, [
    "UUID:11111111-1111-4111-8111-111111111111",
  ]);

  await captureQuery(
    queries,
    {
      operation: () =>
        AdPlacement.findByPk(captured.endPlacement.key, {
          ...captured.endPlacement.options,
          transaction,
        }),
      sequelize,
    },
    () => placement
  );
  printSql("placement_end", queries.at(-1).sql, ["TEXT:homepage"]);

  await captureQuery(
    queries,
    {
      operation: () => campaign.reload({ ...captured.reload, transaction }),
      sequelize,
    },
    () => campaign
  );
  printSql("campaign_reload", queries.at(-1).sql, [
    "UUID:11111111-1111-4111-8111-111111111111",
  ]);

  assert.equal(captured.databaseNow.options.type, QueryTypes.SELECT);
  printSql("database_now", captured.databaseNow.sql, []);

  campaign.set("endedEarlyAt", new Date("2026-12-01T12:00:00.000Z"));
  await captureQuery(
    queries,
    {
      operation: () => campaign.save({ transaction }),
      sequelize,
    },
    (options) => [options.instance, 1]
  );
  const update = queries.at(-1);
  assert.equal(update.binds.length, 3);
  printSql("campaign_update", update.sql, [
    "DATE:2026-12-01T12:00:00.000Z",
    "MODEL_NOW",
    "UUID:11111111-1111-4111-8111-111111111111",
  ]);
  await sequelize.close();
}

// validate campaign columns, constraints, and CTA immutability without applying migrations
async function observeMigrations() {
  const tracking = require(
    path.join(root, "server/migrations/20260804000200-create-ad-tracking.js")
  );
  const calls = [];
  const transaction = {
    // capture successful migration completion without a database
    async commit() {
      calls.push(["commit"]);
    },
    // reject any unexpected migration failure branch
    async rollback() {
      calls.push(["rollback"]);
    },
  };
  const queryInterface = {
    sequelize: {
      // return the one explicit migration transaction
      async transaction() {
        return transaction;
      },
      // retain the trigger body for ownership checks
      async query(sql) {
        calls.push(["query", sql]);
      },
    },
    // retain each table's exact column names
    async createTable(name, columns) {
      calls.push(["table", name, Object.keys(columns)]);
    },
    // retain each check constraint's field list and name
    async addConstraint(table, options) {
      calls.push(["constraint", table, options.name, options.fields]);
    },
    // retain indexes only to satisfy the complete migration execution
    async addIndex(table, columns) {
      calls.push(["index", table, columns]);
    },
  };
  await tracking.up(queryInterface, Sequelize);
  const campaignTable = calls.find(
    (call) => call[0] === "table" && call[1] === "AdCampaigns"
  );
  assert.deepEqual(campaignTable[2], [
    "id",
    "placementKey",
    "slot",
    "departureTerminalId",
    "arrivalTerminalId",
    "reportName",
    "advertiserName",
    "headline",
    "body",
    "targetUrl",
    "startsAt",
    "endsAt",
    "endedEarlyAt",
    "createdAt",
    "updatedAt",
  ]);
  assert.ok(calls.some((call) => call[2] === "ad_campaign_valid_schedule"));
  assert.ok(calls.some((call) => call[2] === "ad_campaign_valid_early_end"));

  const cta = require(
    path.join(
      root,
      "server/migrations/20260821000100-preserve-ad-cta-labels.js"
    )
  );
  const ctaCalls = [];
  const ctaTransaction = {
    // capture successful CTA convergence completion
    async commit() {
      ctaCalls.push(["commit"]);
    },
    // reject any unexpected CTA migration failure branch
    async rollback() {
      ctaCalls.push(["rollback"]);
    },
  };
  const ctaInterface = {
    sequelize: {
      // return the one explicit CTA migration transaction
      async transaction() {
        return ctaTransaction;
      },
      // retain the exact immutable trigger replacement
      async query(sql) {
        ctaCalls.push(["query", sql]);
      },
    },
    // force the migration's reviewed absent-column branch
    async describeTable() {
      return {};
    },
    // retain both newly converged CTA columns
    async addColumn(table, column) {
      ctaCalls.push(["add", table, column]);
    },
    // retain both backward-compatible default updates
    async changeColumn(table, column) {
      ctaCalls.push(["change", table, column]);
    },
  };
  await cta.up(ctaInterface, Sequelize);
  assert.deepEqual(
    ctaCalls.filter((call) => call[0] === "add"),
    [
      ["add", "AdPlacements", "ctaLabel"],
      ["add", "AdCampaigns", "ctaLabel"],
    ]
  );
  assert.match(
    ctaCalls.find((call) => call[0] === "query")[1],
    /NEW\."ctaLabel" IS DISTINCT FROM OLD\."ctaLabel"/
  );
  process.stdout.write(
    "ADMIN_AD_CAMPAIGN_MIGRATION\timmutable-snapshot-fields\t" +
      "strict-schedule-and-early-end-checks\tcta-label-immutable\n"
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
    `ADMIN_AD_CAMPAIGN_RUNTIME\t${files.length}\t${aggregate.digest("hex")}\n`
  );
}

// execute the complete closed source and installed SQL observation
async function main() {
  const captured = await observeSource();
  await observeSql(captured);
  await observeMigrations();
  observeRuntimeFiles();
}

// surface closed oracle failures
main().catch((error) => {
  process.stderr.write(`${error.stack ?? error}\n`);
  process.exitCode = 1;
});
