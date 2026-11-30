"use strict";

const assert = require("node:assert/strict");
const fs = require("node:fs");
const path = require("node:path");
const { compileFunction } = require("node:vm");
const {
  DataTypes,
  Model,
  Sequelize,
  Transaction,
  Op,
  QueryTypes,
} = require("sequelize");
const utils = require("sequelize/lib/utils");
const ts = require("typescript");

const root = path.resolve(__dirname, "../../..");
const fixed = new Date(123);

// read exact current source declarations without application imports
function parse(relative) {
  const filename = path.join(root, relative);
  return ts.createSourceFile(
    filename,
    fs.readFileSync(filename, "utf8"),
    ts.ScriptTarget.ES2022,
    true
  );
}

// extract one actual top-level declaration by exact name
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

// transpile only reviewed actual declarations with closed inert dependencies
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

// Initialize the actual current Sequelize model declarations with an inert instance.
function actualModel(sequelize, name) {
  const model = parse(`server/models/${name}.ts`);
  const init = model.statements.filter(
    (node) =>
      ts.isExpressionStatement(node) &&
      ts.isCallExpression(node.expression) &&
      node.expression.expression.getText(model) === `${name}.init`
  );
  assert.equal(init.length, 1);
  return compile(
    [declaration(model, name), init[0].getText(model)].join("\n"),
    {
      DataTypes,
      Model,
      db: sequelize,
    }
  )[name];
}

// Execute the actual event and click source against installed SQL construction only.
async function observe() {
  const sequelize = new Sequelize("postgres://fake:fake@127.0.0.1:1/fake", {
    dialect: "postgres",
    logging: false,
  });
  const AdMeasurementExposure = actualModel(sequelize, "AdMeasurementExposure");
  const AdCampaign = actualModel(sequelize, "AdCampaign");
  const transaction = new Transaction(sequelize);
  const campaignId = "00000000-0000-4000-8000-000000000007";
  const tokenHash = "0123456789abcdef".repeat(4);
  const trace = [];
  const statements = [];
  let enabled;
  let row;
  let target = "https://example.invalid";
  let failCampaign = false;
  let failCommit = false;
  // source default Date sampling remains distinct from the model clock
  class SourceDate extends Date {
    constructor(...args) {
      if (!args.length) trace.push("clock");
      super(...(args.length ? args : [0]));
    }
  }
  // construct an inert installed model without persistent storage
  const reset = (servedClaimed = false, servable = true) =>
    AdMeasurementExposure.build(
      {
        businessDate: "2026-11-25",
        businessHour: 4,
        campaignId,
        clickClaimed: false,
        expiresAt: new Date(1000),
        opportunityClaimed: false,
        placementKey: "fixture-slot",
        servable,
        servedClaimed,
        tokenHash,
        viewableClaimed: false,
        createdAt: new Date(0),
        updatedAt: new Date(0),
      },
      { isNewRecord: false, raw: true }
    );
  // observe exact installed SELECT/UPDATE statements and bound fields
  sequelize.query = async (sql, options) => {
    const text = typeof sql === "string" ? sql : sql.query;
    const binds = (typeof sql === "string" ? options.bind : sql.bind) ?? [];
    if (text.includes('FROM "AdCampaigns"')) {
      assert.equal(options.transaction, undefined);
      trace.push("destination");
      statements.push(["destination", text, binds]);
      return target === null ? null : { id: campaignId, targetUrl: target };
    }
    assert.equal(options.transaction, transaction);
    if (text.startsWith("UPDATE")) {
      trace.push("update");
      statements.push(["update", text, binds]);
      return [options.instance, 1];
    }
    assert.ok(text.startsWith("SELECT"));
    trace.push("lock");
    statements.push(["lock", text, binds]);
    return row;
  };
  const source = parse("server/services/public/adTracking.ts");
  const { claimAdExposure, resolveAdClick } = compile(
    [
      "EXPOSURE_PREFIX",
      "UUID_PATTERN",
      "hashSecret",
      "isMeasurementEnabled",
      "incrementPlacementOpportunity",
      "incrementCampaign",
      "claimAdExposure",
      "resolveAdClick",
    ]
      .map((name) => declaration(source, name))
      .join("\n"),
    {
      AdMeasurementExposure,
      AdCampaign,
      Op,
      QueryTypes,
      Date: SourceDate,
      process: {
        env: {
          get AD_MEASUREMENT_ENABLED() {
            trace.push("switch");
            return enabled;
          },
        },
      },
      createHash: (kind) => {
        assert.equal(kind, "sha256");
        return {
          update(token) {
            assert.equal(token, "adx_fixture");
            trace.push("hash");
            return this;
          },
          digest(encoding) {
            assert.equal(encoding, "hex");
            return tokenHash;
          },
        };
      },
      db: {
        transaction: async (callback) => {
          trace.push("begin");
          try {
            await callback(transaction);
          } catch (error) {
            trace.push("rollback");
            throw error;
          }
          trace.push("commit");
          if (failCommit) throw Error("commit");
        },
        query: async (sql, options) => {
          assert.equal(options.transaction, transaction);
          assert.equal(options.type, QueryTypes.INSERT);
          const label = sql.includes('"AdPlacementHourlyMetrics"')
            ? "placement"
            : "campaign";
          trace.push(label);
          statements.push([label, sql, options.replacements]);
          if (label === "campaign" && failCampaign) throw Error("campaign");
        },
      },
      logger: {
        warn(message) {
          assert.equal(
            message,
            "Ad click measurement failed; continuing navigation"
          );
          trace.push("warn");
        },
      },
    }
  );
  const originalNow = utils.now;
  utils.now = () => {
    trace.push("model-time");
    return fixed;
  };
  // emit complete source SQL with newline escaping and logical binds
  const emit = (label) => {
    for (const [name, sql, binds] of statements.splice(0)) {
      console.log(
        `AD_CLAIM_SQL\t${label}:${name}\t${JSON.stringify(sql)}\t${JSON.stringify(binds)}`
      );
    }
  };
  try {
    enabled = "false";
    await claimAdExposure("adx_fixture", "served");
    assert.deepEqual(trace.splice(0), ["clock", "switch"]);
    enabled = undefined;
    await claimAdExposure("other", "served");
    assert.deepEqual(trace.splice(0), ["clock", "switch"]);
    row = reset(false, false);
    await claimAdExposure("adx_fixture", "opportunity");
    assert.equal(row.opportunityClaimed, true);
    assert.deepEqual(trace.splice(0), [
      "clock",
      "switch",
      "begin",
      "hash",
      "lock",
      "placement",
      "campaign",
      "model-time",
      "update",
      "commit",
    ]);
    emit("opportunity");
    await claimAdExposure("adx_fixture", "opportunity");
    assert.deepEqual(trace.splice(0), [
      "clock",
      "switch",
      "begin",
      "hash",
      "lock",
      "commit",
    ]);
    statements.length = 0;
    // strict event type and dirty updates including existing served flag
    for (const [name, event, served, click, viewable, delta] of [
      ["click", "click", false, true, false, [1, 0, 1]],
      ["viewable", "viewable", false, false, true, [1, 1, 0]],
      ["click-existing", "click", true, true, false, [0, 0, 1]],
      ["array", ["served"], false, false, false, [1, 0, 0]],
      ["array-existing", ["served"], true, false, false, [0, 0, 0]],
    ]) {
      row = reset(served, true);
      await claimAdExposure("adx_fixture", event);
      assert.equal(row.servedClaimed, true);
      assert.equal(row.clickClaimed, click);
      assert.equal(row.viewableClaimed, viewable);
      const binds = statements.find(([key]) => key === "campaign")[2];
      assert.deepEqual([binds.served, binds.viewable, binds.click], delta);
      // model update emits no SQL when only unchanged fields were passed
      if (name === "array-existing") {
        assert.ok(trace.includes("model-time"));
        assert.equal(
          statements.some(([key]) => key === "update"),
          false
        );
      }
      emit(name);
      trace.length = 0;
    }
    row = reset();
    await claimAdExposure("adx_fixture", "click", "different");
    assert.deepEqual(trace.splice(0), [
      "clock",
      "switch",
      "begin",
      "hash",
      "lock",
      "commit",
    ]);
    statements.length = 0;
    row = reset(false, false);
    await claimAdExposure("adx_fixture", "viewable");
    assert.deepEqual(trace.splice(0), [
      "clock",
      "switch",
      "begin",
      "hash",
      "lock",
      "commit",
    ]);
    statements.length = 0;
    row = reset();
    failCampaign = true;
    await assert.rejects(claimAdExposure("adx_fixture", "served"), /campaign/);
    assert.deepEqual(trace.splice(0), [
      "clock",
      "switch",
      "begin",
      "hash",
      "lock",
      "campaign",
      "rollback",
    ]);
    failCampaign = false;
    statements.length = 0;
    // exact source URL check and postclaim continuation on failure
    assert.equal(
      await resolveAdClick({ campaignId: "invalid", token: "adx_fixture" }),
      null
    );
    assert.deepEqual(trace.splice(0), []);
    target = "HTTPS://example.invalid";
    assert.equal(
      await resolveAdClick({ campaignId, token: "adx_fixture" }),
      null
    );
    assert.deepEqual(trace.splice(0), ["destination"]);
    statements.length = 0;
    target = "https://example.invalid";
    row = null;
    failCommit = true;
    assert.equal(
      await resolveAdClick({ campaignId, token: "adx_fixture" }),
      target
    );
    assert.deepEqual(trace.splice(0), [
      "destination",
      "clock",
      "switch",
      "begin",
      "hash",
      "lock",
      "commit",
      "warn",
    ]);
    emit("resolve");
  } finally {
    utils.now = originalNow;
    await sequelize.close();
  }
  console.log("Actual ad event accounting: source observations passed");
}
observe().catch((error) => {
  console.error(error);
  process.exitCode = 1;
});
