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
  UniqueConstraintError,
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

// Exercise actual ad source findOrCreate using installed model SQL and a closed fake driver.
async function observe() {
  const sequelize = new Sequelize("postgres://fake:fake@127.0.0.1:1/fake", {
    dialect: "postgres",
    logging: false,
  });
  const AdPlacement = actualModel(sequelize, "AdPlacement");
  const SiteControl = actualModel(sequelize, "SiteControl");
  const placement = "schedule--3--7";
  const transaction = new Transaction(sequelize);
  const trace = [];
  const statements = [];
  const selects = new Map();
  let mode = "existing";
  let count = 0;
  // return the actual independently owned ephemeral transaction receipt
  sequelize.transaction = async () => {
    trace.push("begin");
    return transaction;
  };
  transaction.commit = async () => {
    trace.push("commit");
    if (mode === "commit-failure") throw Error("commit");
  };
  const placementRow = () =>
    AdPlacement.build(
      {
        key: placement,
        enabled: true,
        slot: "schedule",
        departureTerminalId: "3",
        arrivalTerminalId: "7",
      },
      { isNewRecord: false, raw: true }
    );
  const siteRow = () =>
    SiteControl.build(
      { key: "public", adsEnabled: true, crawlerPolicy: {} },
      { isNewRecord: false, raw: true }
    );
  // capture primary-key queries and installed exception-wrapper insert bodies without persistence
  sequelize.query = async (sql, options) => {
    const text = typeof sql === "string" ? sql : sql.query;
    const binds = (typeof sql === "string" ? options.bind : sql.bind) ?? [];
    if (text.startsWith("SELECT")) {
      const isPlacement = text.includes('"AdPlacements"');
      selects.set(isPlacement ? "placement-select" : "site-select", text);
      assert.ok(isPlacement || text.includes('"SiteControls"'));
      trace.push(options.transaction === transaction ? "inside" : "outside");
      if (options.transaction !== transaction)
        assert.equal(options.transaction, null);
      const value = isPlacement ? placementRow : siteRow;
      count++;
      if (mode === "existing") return value();
      if (mode === "race" && count > 1) return value();
      if (mode === "commit-failure" && count > 1) return null;
      return null;
    }
    assert.equal(options.transaction, transaction);
    const inner = text.match(
      /BEGIN (INSERT INTO .*?) RETURNING \* INTO response;/s
    );
    assert.ok(inner, "installed findOrCreate insert wrapper");
    trace.push("insert");
    statements.push([
      text.includes('INSERT INTO "AdPlacements"') ? "placement" : "site",
      inner[1],
      binds,
    ]);
    if (mode === "race" || mode === "race-missing")
      throw new UniqueConstraintError({
        fields: {
          key: text.includes('INSERT INTO "AdPlacements"')
            ? placement
            : "public",
        },
      });
    if (mode === "commit-failure") throw Error("insert");
    return [options.instance, 1];
  };
  const source = parse("server/services/public/adTracking.ts");
  const { getOrCreatePlacement, getSiteControl } = compile(
    ["SITE_CONTROL_KEY", "getOrCreatePlacement", "getSiteControl"]
      .map((name) => declaration(source, name))
      .concat("export {getOrCreatePlacement,getSiteControl};")
      .join("\n"),
    {
      AdPlacement,
      SiteControl,
      parseAdPlacementKey: (key) =>
        key === placement
          ? {
              arrivalTerminalId: "7",
              departureTerminalId: "3",
              slot: "schedule",
            }
          : null,
    }
  );
  const originalNow = utils.now;
  utils.now = () => {
    trace.push("clock");
    return fixed;
  };
  try {
    // existing source row remains authoritative without any creation clock
    assert.equal((await getOrCreatePlacement(placement)).enabled, true);
    assert.deepEqual(trace.splice(0), ["begin", "inside", "commit"]);
    mode = "create";
    count = 0;
    const created = await getOrCreatePlacement(placement);
    assert.equal(created.enabled, false);
    assert.equal(created.ctaLabel, "");
    assert.deepEqual(trace.splice(0), [
      "begin",
      "inside",
      "clock",
      "insert",
      "commit",
    ]);
    for (const [label, sql, binds] of statements.splice(0))
      console.log(
        `AD_SERVING_CREATE_SQL\t${label}\t${JSON.stringify(sql)}\t${JSON.stringify(binds)}`
      );
    count = 0;
    const control = await getSiteControl();
    assert.equal(control.adsEnabled, false);
    assert.deepEqual(control.crawlerPolicy, {});
    assert.deepEqual(trace.splice(0), [
      "begin",
      "inside",
      "clock",
      "insert",
      "commit",
    ]);
    for (const [label, sql, binds] of statements.splice(0))
      console.log(
        `AD_SERVING_CREATE_SQL\t${label}\t${JSON.stringify(sql)}\t${JSON.stringify(binds)}`
      );
    mode = "race";
    count = 0;
    assert.equal((await getOrCreatePlacement(placement)).enabled, true);
    assert.deepEqual(trace.splice(0), [
      "begin",
      "inside",
      "clock",
      "insert",
      "outside",
      "commit",
    ]);
    // the independent site singleton uses the same outside recovery rule
    count = 0;
    assert.equal((await getSiteControl()).adsEnabled, true);
    assert.deepEqual(trace.splice(0), [
      "begin",
      "inside",
      "clock",
      "insert",
      "outside",
      "commit",
    ]);
    // a key conflict with no recovery row rejects rather than manufacturing defaults
    mode = "race-missing";
    count = 0;
    await assert.rejects(getSiteControl(), UniqueConstraintError);
    assert.deepEqual(trace.splice(0), [
      "begin",
      "inside",
      "clock",
      "insert",
      "outside",
      "commit",
    ]);
    mode = "commit-failure";
    count = 0;
    await assert.rejects(getOrCreatePlacement(placement), /commit/);
    assert.deepEqual(trace.splice(0), [
      "begin",
      "inside",
      "clock",
      "insert",
      "commit",
    ]);
    await assert.rejects(
      getOrCreatePlacement("invalid"),
      /Invalid ad placement/
    );
    assert.deepEqual(trace, []);
  } finally {
    utils.now = originalNow;
    await sequelize.close();
  }
  for (const [label, sql] of selects) {
    console.log(`AD_SERVING_CREATE_SQL\t${label}\t${JSON.stringify(sql)}\t[]`);
  }
  console.log("Actual ad serving SQL: 8 source cases");
}
observe().catch((error) => {
  console.error(error);
  process.exitCode = 1;
});
