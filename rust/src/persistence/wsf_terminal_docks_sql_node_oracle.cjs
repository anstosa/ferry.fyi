#!/usr/bin/env node
"use strict";

const assert = require("node:assert/strict");
const fs = require("node:fs");
const path = require("node:path");
const vm = require("node:vm");
const ts = require("typescript");
const { DataTypes, Model, Sequelize } = require("sequelize");

const ROOT = path.resolve(__dirname, "../../..");
const MODEL = path.join(ROOT, "server/models/TerminalLocationSetting.ts");
const LOCATIONS = path.join(ROOT, "server/lib/terminalLocations.ts");
const CONTRACT = path.join(ROOT, "shared/contracts/terminalLocations.ts");

// Parse one actual TypeScript owner without importing its live database module.
const source = (filename) =>
  ts.createSourceFile(
    filename,
    fs.readFileSync(filename, "utf8"),
    ts.ScriptTarget.Latest,
    true,
    ts.ScriptKind.TS
  );

// Extract one exact top-level variable initializer by declared name.
const declaration = (filename, name) => {
  const parsed = source(filename);
  const declarations = parsed.statements
    .filter(ts.isVariableStatement)
    .flatMap((statement) => [...statement.declarationList.declarations]);
  const matches = declarations.filter(
    (candidate) => candidate.name.getText(parsed) === name
  );
  assert.equal(matches.length, 1, `${filename}:${name}`);
  return `const ${matches[0].getText(parsed)};`;
};

// Extract and execute the actual model declaration against inert Sequelize.
const loadActualModel = (sequelize) => {
  const parsed = source(MODEL);
  const statements = parsed.statements.filter(
    (statement) =>
      (ts.isClassDeclaration(statement) &&
        statement.name?.text === "TerminalLocationSetting") ||
      (ts.isExpressionStatement(statement) &&
        ts.isCallExpression(statement.expression) &&
        statement.expression.expression.getText(parsed) ===
          "TerminalLocationSetting.init")
  );
  assert.equal(statements.length, 2, "actual model declarations");
  const printer = ts.createPrinter({ newLine: ts.NewLineKind.LineFeed });
  const selected = statements
    .map((statement) =>
      printer.printNode(ts.EmitHint.Unspecified, statement, parsed)
    )
    .join("\n");
  const compiled = ts.transpileModule(
    [
      'const { DataTypes, Model } = require("sequelize");',
      "const db = sequelize;",
      selected,
    ].join("\n"),
    {
      compilerOptions: {
        module: ts.ModuleKind.CommonJS,
        target: ts.ScriptTarget.ES2022,
      },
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
  return module.exports.TerminalLocationSetting;
};

// Compile exact source validation and getDocks composition with inert dependencies.
const loadActualProjection = () => {
  const compiled = ts.transpileModule(
    [
      declaration(CONTRACT, "isTerminalPoint"),
      declaration(LOCATIONS, "toStoredLocations"),
      declaration(LOCATIONS, "createTerminalLocationService"),
      "return { toStoredLocations, createTerminalLocationService };",
    ].join("\n"),
    { compilerOptions: { target: ts.ScriptTarget.ES2022 } }
  );
  assert.deepEqual(compiled.diagnostics ?? [], []);
  return vm.compileFunction(compiled.outputText, [])();
};

const observe = async () => {
  const sequelize = new Sequelize("postgres://fake:fake@127.0.0.1:1/fake", {
    dialect: "postgres",
    logging: false,
  });
  const TerminalLocationSetting = loadActualModel(sequelize);
  const calls = [];
  sequelize.query = async (sql) => {
    calls.push(sql);
    return [];
  };
  await TerminalLocationSetting.findAll();
  assert.equal(calls.length, 1, "one installed model scan");

  const { toStoredLocations, createTerminalLocationService } =
    loadActualProjection();
  const raw = [
    {
      terminalId: "20",
      boothLatitude: null,
      boothLongitude: null,
      dockLatitude: 45,
      dockLongitude: -125,
      updatedAt: new Date(0),
    },
    {
      terminalId: "invalid",
      boothLatitude: null,
      boothLongitude: null,
      dockLatitude: 51,
      dockLongitude: -122,
      updatedAt: new Date(0),
    },
    {
      terminalId: "10",
      boothLatitude: null,
      boothLongitude: null,
      dockLatitude: 50,
      dockLongitude: -119,
      updatedAt: new Date(0),
    },
  ];
  const store = {
    list: async () => raw.map(toStoredLocations),
    read: async () => null,
    save: async () => {
      throw new Error("unused");
    },
  };
  const service = createTerminalLocationService({
    store,
    getTerminals: async () => [],
  });
  const docks = await service.getDocks();
  assert.deepEqual(Object.keys(docks), ["10", "20"]);
  assert.equal(docks.invalid, undefined);
  return [
    "terminal-docks-sql",
    {
      sql: calls[0],
      docks,
    },
  ];
};

observe()
  .then((value) => process.stdout.write(`TRACE ${JSON.stringify(value)}\n`))
  .catch((error) => {
    process.stderr.write(`${error.stack ?? error}\n`);
    process.exitCode = 1;
  });
