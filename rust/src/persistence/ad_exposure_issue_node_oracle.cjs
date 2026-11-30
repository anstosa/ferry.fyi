"use strict";

const assert = require("node:assert/strict");
const { createHash } = require("node:crypto");
const fs = require("node:fs");
const path = require("node:path");
const process = require("node:process");
const { compileFunction } = require("node:vm");
const { DateTime } = require("luxon");
const { DataTypes, Model, Op, Sequelize } = require("sequelize");
const utils = require("sequelize/lib/utils");
const ts = require("typescript");

const root = path.resolve(__dirname, "../../..");
const now = new Date("2026-08-05T06:59:00.000Z");
const placementKey = "schedule--3--7";
const campaignId = "00000000-0000-4000-8000-000000000007";

// parse one exact current TypeScript source file.
function parse(relative) {
  const filename = path.join(root, relative);
  return ts.createSourceFile(
    filename,
    fs.readFileSync(filename, "utf8"),
    ts.ScriptTarget.ES2022,
    true
  );
}

// extract one reviewed top-level declaration by exact name.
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

// transpile only selected declarations with closed inert dependencies.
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

// initialize an actual installed Sequelize model without importing the app DB.
function actualModel(sequelize, name) {
  const source = parse(`server/models/${name}.ts`);
  const selected = source.statements.filter(
    (node) =>
      (ts.isClassDeclaration(node) && node.name?.text === name) ||
      (ts.isExpressionStatement(node) &&
        ts.isCallExpression(node.expression) &&
        node.expression.expression.getText(source) === `${name}.init`)
  );
  assert.equal(selected.length, 2, name);
  return compile(
    `${selected.map((node) => node.getText(source)).join("\n")}\nreturn ${name};`,
    { DataTypes, Model, db: sequelize }
  );
}

// compile the exact service declarations with one explicit dependency closure.
function actualService(bindings, names) {
  const source = parse("server/services/public/adTracking.ts");
  return compile(
    `${names.map((name) => declaration(source, name)).join("\n")}\nreturn {${names.join(",")}};`,
    bindings
  );
}

// create one manually controlled promise for settlement-order observations.
function deferred(label, trace) {
  let resolve;
  let reject;
  const promise = new Promise((resolveValue, rejectValue) => {
    resolve = (value) => {
      trace.push(`settle:${label}:ok`);
      resolveValue(value);
    };
    reject = (error) => {
      trace.push(`settle:${label}:error`);
      rejectValue(error);
    };
  });
  return { promise, reject, resolve };
}

// execute actual source branches with no model, database, network, or secret owner.
async function observeSource() {
  const trace = [];
  let enabledValue;
  let parseResult = {
    arrivalTerminalId: "7",
    departureTerminalId: "3",
    slot: "schedule",
  };
  let placementResult = [{ enabled: true }];
  let controlResult = [{ adsEnabled: true }];
  let campaignResult = {
    advertiserName: "Island Coffee",
    body: "Coffee near the dock.",
    headline: "Fuel up",
    id: campaignId,
    placementKey,
    targetUrl: "https://example.invalid/menu",
  };
  const inserted = [];
  class SourceDate extends Date {
    // observe default-argument evaluation separately from explicit Date construction.
    constructor(...args) {
      if (args.length === 0) trace.push("clock");
      super(...(args.length === 0 ? [now.getTime()] : args));
    }
  }
  const bindings = {
    AdCampaign: {
      findOne(options) {
        trace.push("start:campaign");
        assert.deepEqual(options.order, [["startsAt", "DESC"]]);
        assert.equal(options.where.endsAt[Op.gt], now);
        assert.equal(options.where.placementKey, placementKey);
        assert.equal(options.where.startsAt[Op.lte], now);
        assert.deepEqual(options.where[Op.or], [
          { endedEarlyAt: null },
          { endedEarlyAt: { [Op.gt]: now } },
        ]);
        return Promise.resolve(campaignResult);
      },
    },
    AdMeasurementExposure: {
      async create(values) {
        trace.push("insert");
        inserted.push(values);
        return {};
      },
    },
    AdPlacement: {
      findOrCreate(options) {
        trace.push("start:placement");
        assert.equal(options.where.key, placementKey);
        assert.deepEqual(options.defaults, {
          advertiserName: "",
          arrivalTerminalId: "7",
          body: "",
          departureTerminalId: "3",
          enabled: false,
          headline: "",
          key: placementKey,
          slot: "schedule",
          targetUrl: "",
        });
        return Promise.resolve(placementResult);
      },
    },
    Date: SourceDate,
    DateTime,
    Op,
    SiteControl: {
      findOrCreate(options) {
        trace.push("start:control");
        assert.equal(options.where.key, "public");
        assert.deepEqual(options.defaults, {
          adsEnabled: false,
          crawlerPolicy: {},
          key: "public",
          leaderboardIndexingEnabled: true,
          leaderboardSharingEnabled: true,
          maintenanceEnabled: false,
          maintenanceMessage: "",
        });
        return Promise.resolve(controlResult);
      },
    },
    createHash,
    parseAdPlacementKey(value) {
      trace.push(`parse:${value}`);
      return parseResult;
    },
    process: {
      env: {
        get AD_MEASUREMENT_ENABLED() {
          trace.push("switch");
          return enabledValue;
        },
      },
    },
    randomBytes(length) {
      trace.push(`random:${length}`);
      assert.equal(length, 32);
      return Buffer.from(Array.from({ length }, (_value, index) => index));
    },
  };
  const names = [
    "EXPOSURE_PREFIX",
    "EXPOSURE_TTL_MS",
    "SITE_CONTROL_KEY",
    "hashSecret",
    "isMeasurementEnabled",
    "asCreative",
    "getSiteControl",
    "getOrCreatePlacement",
    "findScheduledCampaign",
    "getAdServingDecision",
    "issueAdExposure",
  ];
  const service = actualService(bindings, names);
  enabledValue = "false";
  assert.deepEqual(await service.issueAdExposure("invalid"), {
    creative: null,
    expiresAt: null,
    token: null,
  });
  assert.deepEqual(trace.splice(0), ["clock", "switch"]);

  enabledValue = undefined;
  const exposure = await service.issueAdExposure(placementKey, now);
  assert.equal(
    exposure.token,
    "adx_AAECAwQFBgcICQoLDA0ODxAREhMUFRYXGBkaGxwdHh8"
  );
  assert.equal(exposure.expiresAt, "2026-08-05T08:59:00.000Z");
  assert.deepEqual(exposure.creative, {
    advertiserName: "Island Coffee",
    body: "Coffee near the dock.",
    campaignId,
    headline: "Fuel up",
    placementKey,
    targetUrl: "https://example.invalid/menu",
  });
  assert.deepEqual(trace.splice(0), [
    "switch",
    `parse:${placementKey}`,
    "start:placement",
    "start:control",
    "start:campaign",
    "random:32",
    "insert",
  ]);
  assert.deepEqual(inserted.pop(), {
    businessDate: "2026-08-04",
    businessHour: 23,
    campaignId,
    expiresAt: new SourceDate("2026-08-05T08:59:00.000Z"),
    placementKey,
    servable: true,
    tokenHash: createHash("sha256").update(exposure.token).digest("hex"),
  });

  controlResult = [{ adsEnabled: false }];
  const paused = await service.issueAdExposure(placementKey, now);
  assert.equal(paused.creative, null);
  assert.equal(inserted.pop().campaignId, campaignId);
  assert.deepEqual(trace.splice(0), [
    "switch",
    `parse:${placementKey}`,
    "start:placement",
    "start:control",
    "start:campaign",
    "random:32",
    "insert",
  ]);

  campaignResult = null;
  const empty = await service.issueAdExposure(placementKey, now);
  assert.equal(empty.creative, null);
  assert.equal(inserted.at(-1).campaignId, null);
  assert.equal(inserted.pop().servable, false);
  assert.deepEqual(trace.splice(0), [
    "switch",
    `parse:${placementKey}`,
    "start:placement",
    "start:control",
    "start:campaign",
    "random:32",
    "insert",
  ]);

  // invalid placement is an async rejection, so both sibling calls still start.
  parseResult = null;
  await assert.rejects(
    service.issueAdExposure(placementKey, now),
    /Invalid ad placement/
  );
  assert.deepEqual(trace.splice(0), [
    "switch",
    `parse:${placementKey}`,
    "start:control",
    "start:campaign",
  ]);

  // promise.all reports the actually first settled rejection while siblings remain started.
  parseResult = {
    arrivalTerminalId: "7",
    departureTerminalId: "3",
    slot: "schedule",
  };
  campaignResult = {
    advertiserName: "Island Coffee",
    body: "Coffee near the dock.",
    headline: "Fuel up",
    id: campaignId,
    placementKey,
    targetUrl: "https://example.invalid/menu",
  };
  const placement = deferred("placement", trace);
  const control = deferred("control", trace);
  const campaign = deferred("campaign", trace);
  bindings.AdPlacement.findOrCreate = () => {
    trace.push("start:placement");
    return placement.promise;
  };
  bindings.SiteControl.findOrCreate = () => {
    trace.push("start:control");
    return control.promise;
  };
  bindings.AdCampaign.findOne = () => {
    trace.push("start:campaign");
    return campaign.promise;
  };
  const rejected = service.issueAdExposure(placementKey, now);
  control.reject(new Error("control-first"));
  await assert.rejects(rejected, /control-first/);
  assert.deepEqual(trace.splice(0), [
    "switch",
    `parse:${placementKey}`,
    "start:placement",
    "start:control",
    "start:campaign",
    "settle:control:error",
  ]);
  // settle surviving source promises only after the aggregate already rejected
  placement.reject(new Error("placement-second"));
  campaign.resolve(campaignResult);
  await Promise.resolve();
  assert.deepEqual(trace.splice(0), [
    "settle:placement:error",
    "settle:campaign:ok",
  ]);
  console.log("AD_EXPOSURE_SOURCE\t6\tfirst-rejection-and-survivors");
}

// construct one inert installed Sequelize model collection.
function modelFixture() {
  const sequelize = new Sequelize(
    "postgres://fixture:fixture@127.0.0.1:1/fixture",
    { dialect: "postgres", logging: false }
  );
  sequelize.connectionManager.getConnection = async () =>
    assert.fail("database connection forbidden");
  return {
    sequelize,
    AdCampaign: actualModel(sequelize, "AdCampaign"),
    AdMeasurementExposure: actualModel(sequelize, "AdMeasurementExposure"),
    AdPlacement: actualModel(sequelize, "AdPlacement"),
    SiteControl: actualModel(sequelize, "SiteControl"),
  };
}

// observe exact installed select statements from actual service options.
async function observeSelects() {
  const f = modelFixture();
  const queries = [];
  const transaction = { commit: async () => {}, id: "fixture" };
  f.sequelize.transaction = async () => transaction;
  f.sequelize.query = async (sql, options) => {
    const text = typeof sql === "string" ? sql : sql.query;
    queries.push(text);
    if (options.model === f.AdPlacement)
      return f.AdPlacement.build({ key: placementKey });
    if (options.model === f.SiteControl)
      return f.SiteControl.build({ key: "public" });
    assert.equal(options.model, f.AdCampaign);
    return null;
  };
  const service = actualService(
    {
      AdCampaign: f.AdCampaign,
      AdPlacement: f.AdPlacement,
      Op,
      SiteControl: f.SiteControl,
      parseAdPlacementKey: () => ({
        arrivalTerminalId: "7",
        departureTerminalId: "3",
        slot: "schedule",
      }),
    },
    [
      "SITE_CONTROL_KEY",
      "getSiteControl",
      "getOrCreatePlacement",
      "findScheduledCampaign",
    ]
  );
  await service.getOrCreatePlacement(placementKey);
  await service.getSiteControl();
  await service.findScheduledCampaign(placementKey, now);
  assert.equal(queries.length, 3);
  for (const [label, table] of [
    ["placement-select", 'FROM "AdPlacements"'],
    ["site-select", 'FROM "SiteControls"'],
    ["campaign", 'FROM "AdCampaigns"'],
  ]) {
    const statement = queries.find((query) => query.includes(table));
    assert.ok(statement, label);
    console.log(`AD_EXPOSURE_SQL\t${label}\t${statement}\t[]`);
  }
  await f.sequelize.close();
}

// observe actual installed create SQL and logical binds for the exposure row.
async function observeInserts() {
  const f = modelFixture();
  const statements = [];
  f.sequelize.query = async (sql, options) => {
    const text = typeof sql === "string" ? sql : sql.query;
    const bind = (typeof sql === "string" ? options.bind : sql.bind) ?? [];
    statements.push([text, bind]);
    return [options.instance, 1];
  };
  const originalNow = utils.now;
  utils.now = () => new Date("2026-08-05T06:59:00.123Z");
  try {
    const exposure = actualService(
      {
        AdMeasurementExposure: f.AdMeasurementExposure,
        DateTime,
        createHash,
        getAdServingDecision: async () => ({
          campaign: {
            advertiserName: "Island Coffee",
            body: "Coffee near the dock.",
            headline: "Fuel up",
            id: campaignId,
            placementKey,
            targetUrl: "https://example.invalid/menu",
          },
          servable: true,
        }),
        process: { env: {} },
        randomBytes: () =>
          Buffer.from(Array.from({ length: 32 }, (_value, index) => index)),
      },
      [
        "EXPOSURE_PREFIX",
        "EXPOSURE_TTL_MS",
        "hashSecret",
        "isMeasurementEnabled",
        "asCreative",
        "issueAdExposure",
      ]
    );
    await exposure.issueAdExposure(placementKey, now);
  } finally {
    utils.now = originalNow;
  }
  assert.equal(statements.length, 1);
  const [statement, bind] = statements[0];
  assert.ok(statement.includes('INSERT INTO "AdMeasurementExposures"'));
  console.log(
    `AD_EXPOSURE_SQL\texposure\t${statement}\t${JSON.stringify(bind)}`
  );
  await f.sequelize.close();
}

async function main() {
  await observeSource();
  await observeSelects();
  await observeInserts();
}

main().catch((error) => {
  console.error(error);
  process.exitCode = 1;
});
