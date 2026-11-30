"use strict";

const assert = require("node:assert/strict");
const { createHash } = require("node:crypto");
const fs = require("node:fs");
const path = require("node:path");
const { compileFunction } = require("node:vm");
const { DataTypes, Model, Sequelize } = require("sequelize");
const utils = require("sequelize/lib/utils");
const ts = require("typescript");

const root = path.resolve(__dirname, "../../..");
const fixed = new Date("2026-11-25T12:34:56.789Z");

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

// initialize the actual installed model against an inert Sequelize connection
function actualModel(sequelize) {
  const source = parse("server/models/TerminalLocationSetting.ts");
  const init = source.statements.filter(
    (node) =>
      ts.isExpressionStatement(node) &&
      ts.isCallExpression(node.expression) &&
      node.expression.expression.getText(source) ===
        "TerminalLocationSetting.init"
  );
  assert.equal(init.length, 1);
  return compile(
    [
      declaration(source, "TerminalLocationSetting"),
      init[0].getText(source),
    ].join("\n"),
    { DataTypes, Model, db: sequelize }
  ).TerminalLocationSetting;
}

// use actual service and lazy default store with only the model import substituted
function actualService(model, getTerminals) {
  const source = parse("server/lib/terminalLocations.ts");
  const contract = parse("shared/contracts/terminalLocations.ts");
  const terminals = JSON.parse(
    fs.readFileSync(path.join(root, "shared/data/terminals.json"), "utf8")
  );
  return compile(
    [
      declaration(contract, "isTerminalPoint"),
      declaration(source, "TerminalLocationValidationError"),
      declaration(source, "parseTerminalLocations"),
      declaration(source, "toStoredLocations"),
      declaration(source, "defaultStore"),
      declaration(source, "createTerminalLocationService"),
      "return createTerminalLocationService({ getTerminals });",
    ].join("\n"),
    {
      TERMINALS: terminals,
      getTerminals,
      require(specifier) {
        assert.equal(specifier, "~/models/TerminalLocationSetting");
        return { TerminalLocationSetting: model };
      },
    }
  );
}

// capture the installed SQL and bind values without opening a connection
async function observe() {
  const sequelize = new Sequelize("postgres://fake:fake@127.0.0.1:1/fake", {
    dialect: "postgres",
    logging: false,
  });
  const TerminalLocationSetting = actualModel(sequelize);
  const row = TerminalLocationSetting.build(
    {
      terminalId: "5",
      boothLatitude: 47.9,
      boothLongitude: -122.3,
      dockLatitude: 50,
      dockLongitude: -119,
      createdAt: fixed,
      updatedAt: fixed,
    },
    { isNewRecord: false, raw: true }
  );
  const calls = [];
  const trace = [];
  const sourceRows = [
    {
      id: "14",
      name: "Mukilteo",
      abbreviation: "MUK",
      location: { latitude: 47.9, longitude: -122.4 },
    },
    {
      id: "5",
      name: "Clinton",
      abbreviation: "CLI",
      location: { latitude: 51, longitude: -122.3 },
    },
    {
      id: "unknown",
      name: "Unknown",
      abbreviation: "UNK",
      location: { latitude: 47.9, longitude: -122.3 },
    },
  ];
  sequelize.query = async (sql, options) => {
    const text = typeof sql === "string" ? sql : sql.query;
    const binds = (typeof sql === "string" ? options.bind : sql.bind) ?? [];
    calls.push({ text, binds });
    trace.push("sql");
    // allow only the exact held model SELECT and UPSERT paths
    if (text.startsWith("INSERT")) {
      return [
        TerminalLocationSetting.build(
          {
            terminalId: "5",
            boothLatitude: null,
            boothLongitude: null,
            dockLatitude: 50,
            dockLongitude: -119,
            createdAt: fixed,
            updatedAt: fixed,
          },
          { isNewRecord: false, raw: true }
        ),
        null,
      ];
    }
    assert.ok(text.startsWith("SELECT"));
    return options.plain ? row : [row];
  };
  const service = actualService(TerminalLocationSetting, async () => {
    trace.push("directory");
    return sourceRows;
  });
  const originalNow = utils.now;
  utils.now = () => fixed;
  try {
    const list = await service.list();
    assert.deepEqual(trace, ["directory", "sql"]);
    assert.deepEqual(
      list.terminals.map(({ terminalId }) => terminalId),
      ["5", "14"]
    );
    assert.equal(list.terminals[0].defaultDock, null);
    assert.equal(list.terminals[0].updatedAt, fixed.toISOString());
    assert.equal(list.terminals[1].updatedAt, null);
    assert.equal(list.terminals[1].booth, null);
    trace.length = 0;
    assert.deepEqual(await service.getBooth("5"), {
      latitude: 47.9,
      longitude: -122.3,
    });
    assert.deepEqual(trace, ["sql"]);
    trace.length = 0;
    const saved = await service.save("5", {
      booth: null,
      dock: { latitude: 50, longitude: -119 },
    });
    assert.deepEqual(trace, ["directory", "sql"]);
    assert.equal(saved.terminalId, "5");
    assert.equal(saved.booth, null);
    assert.equal(saved.updatedAt, fixed.toISOString());
    // unknown or unavailable terminals do not write a setting
    trace.length = 0;
    await assert.rejects(
      service.save("unknown", { booth: null, dock: null }),
      /Invalid terminal locations/
    );
    assert.deepEqual(trace, []);
    await assert.rejects(
      service.save("7", { booth: null, dock: null }),
      /Terminal unavailable/
    );
    assert.deepEqual(trace, ["directory"]);
    assert.equal(calls.length, 3);
    for (const [index, label] of ["list", "booth", "save"].entries()) {
      const q = calls[index];
      const sql = label === "booth" ? q.text.replace("'5'", "$1") : q.text;
      const binds = label === "booth" ? ["5"] : q.binds;
      process.stdout.write(
        `ADMIN_TERMINAL_SQL\t${label}\t${sql}\t${JSON.stringify(binds)}\n`
      );
    }
    process.stdout.write(
      `ADMIN_TERMINAL_SOURCE\tlist\t${JSON.stringify(list)}\n`
    );
  } finally {
    utils.now = originalNow;
  }
}

// retain every loaded installed runtime file in one deterministic authority pin
function runtimeFiles() {
  const files = Object.keys(require.cache)
    .filter((file) => file.startsWith(`${root}/node_modules/`))
    .sort();
  const digest = createHash("sha256");
  // bind both relative name and exact contents of every loaded module
  for (const file of files) {
    digest.update(file.slice(root.length + 1));
    digest.update("\0");
    digest.update(createHash("sha256").update(fs.readFileSync(file)).digest());
  }
  process.stdout.write(
    `ADMIN_TERMINAL_RUNTIME\t${files.length}\t${digest.digest("hex")}\n`
  );
}

observe()
  .then(runtimeFiles)
  .catch((error) => {
    console.error(error);
    process.exitCode = 1;
  });
