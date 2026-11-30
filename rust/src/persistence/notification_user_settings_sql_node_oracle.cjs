"use strict";

const fs = require("node:fs");
const path = require("node:path");
const vm = require("node:vm");
const ts = require("typescript");
const { DataTypes, Model, Sequelize } = require("sequelize");

const ROOT = path.resolve(__dirname, "../../..");
const MODEL = path.join(ROOT, "server/models/UserSettings.ts");

// Extract the actual model declaration and initialization without importing the live DB owner.
function extractUserSettingsModel() {
  const text = fs.readFileSync(MODEL, "utf8");
  const source = ts.createSourceFile(
    MODEL,
    text,
    ts.ScriptTarget.Latest,
    true,
    ts.ScriptKind.TS
  );
  const modelClass = source.statements.find(
    (statement) =>
      ts.isClassDeclaration(statement) &&
      statement.name?.text === "UserSettings"
  );
  const modelInit = source.statements.find(
    (statement) =>
      ts.isExpressionStatement(statement) &&
      ts.isCallExpression(statement.expression) &&
      statement.expression.expression.getText(source) === "UserSettings.init"
  );
  // Missing source owners invalidate rather than weakening the oracle.
  if (!modelClass || !modelInit) {
    throw new Error("actual UserSettings model declarations not found");
  }
  const printer = ts.createPrinter({ newLine: ts.NewLineKind.LineFeed });
  return [modelClass, modelInit]
    .map((statement) =>
      printer.printNode(ts.EmitHint.Unspecified, statement, source)
    )
    .join("\n");
}

// Execute the extracted model against an inert Sequelize instance.
function loadActualModel(sequelize) {
  const selected = extractUserSettingsModel();
  const compiled = ts.transpileModule(
    [
      'const { DataTypes, Model } = require("sequelize");',
      "const db = sequelize;",
      selected,
    ].join("\n"),
    {
      compilerOptions: {
        module: ts.ModuleKind.CommonJS,
        target: ts.ScriptTarget.ES2015,
      },
      fileName: MODEL,
    }
  ).outputText;
  const module = { exports: {} };
  vm.runInNewContext(compiled, {
    DataTypes,
    Model,
    module,
    exports: module.exports,
    require,
    sequelize,
  });
  return module.exports.UserSettings;
}

// Capture actual query generation without opening a socket or executing SQL.
async function observeQueries() {
  const sequelize = new Sequelize("postgres://fake:fake@127.0.0.1:1/fake", {
    dialect: "postgres",
    logging: false,
  });
  const UserSettings = loadActualModel(sequelize);
  const calls = [];
  sequelize.query = async (sql, options) => {
    calls.push({ sql, options });
    // Instance updates expect the updated instance and affected-row count pair.
    if (options.instance) {
      return [options.instance, 1];
    }
    return [];
  };

  await UserSettings.findAll();
  await UserSettings.findByPk("synthetic-subject");
  const row = UserSettings.build(
    {
      appMetadata: { old: true },
      createdAt: new Date(0),
      favoriteRouteIds: [],
      subject: "synthetic-subject",
      updatedAt: new Date(0),
    },
    { isNewRecord: false, raw: true }
  );
  row._previousDataValues = { ...row.dataValues };
  row._changed = new Set();
  await row.update({ appMetadata: {} });

  // Extra query activity would invalidate the claimed three-operation source mapping.
  if (calls.length !== 3) {
    throw new Error(`unexpected UserSettings query count: ${calls.length}`);
  }
  const scan = calls.find(
    ({ sql }) => typeof sql === "string" && !sql.includes(" WHERE ")
  )?.sql;
  const find = calls.find(
    ({ sql }) => typeof sql === "string" && sql.includes(" WHERE ")
  )?.sql;
  const updateCall = calls.find(({ sql }) => typeof sql === "object");
  // Every actual operation must have reached the inert query boundary.
  if (!scan || !find || !updateCall) {
    throw new Error("incomplete UserSettings query observation");
  }
  const update = updateCall.sql;
  const binds = update.bind;
  // Verify actual wire values before reporting only non-sensitive bind kinds.
  if (
    !Array.isArray(binds) ||
    binds.length !== 3 ||
    JSON.stringify(JSON.parse(binds[0])) !== "{}" ||
    typeof binds[1] !== "string" ||
    binds[2] !== "synthetic-subject"
  ) {
    throw new Error("unexpected UserSettings update binds");
  }
  const subjectLiteralCount = find.split("'synthetic-subject'").length - 1;
  // The safety projection may replace only the one source-generated predicate literal.
  if (subjectLiteralCount !== 1) {
    throw new Error(`unexpected subject literal count: ${subjectLiteralCount}`);
  }
  // Preserve Sequelize's statement byte-for-byte except for the reviewed bound-value repair.
  const boundFind = find.replace("'synthetic-subject'", "$1");
  return {
    scan,
    find: boundFind,
    update: update.query,
    updateBinds: ["jsonb", "timestamp", "subject"],
  };
}

observeQueries()
  .then((observation) => {
    process.stdout.write(
      `TRACE ${JSON.stringify(["notification-user-settings-sql", observation])}\n`
    );
  })
  .catch((error) => {
    process.stderr.write(`${error.stack || error}\n`);
    process.exitCode = 1;
  });
