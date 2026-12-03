"use strict";

const fs = require("node:fs");
const path = require("node:path");
const vm = require("node:vm");
const ts = require("typescript");
const {
  DataTypes,
  Model,
  Op,
  Sequelize,
  UniqueConstraintError,
} = require("sequelize");

const ROOT = path.resolve(__dirname, "../../..");
const BULLETIN_SOURCE = path.join(ROOT, "server/models/Bulletin.ts");
const PERSISTED_SOURCE = path.join(ROOT, "server/models/PersistedBulletin.ts");

// Extract top-level model declarations without importing the live database owner.
function extractPersistedBulletinModel() {
  const text = fs.readFileSync(PERSISTED_SOURCE, "utf8");
  const source = ts.createSourceFile(
    PERSISTED_SOURCE,
    text,
    ts.ScriptTarget.Latest,
    true,
    ts.ScriptKind.TS
  );
  const modelClass = source.statements.find(
    (statement) =>
      ts.isClassDeclaration(statement) &&
      statement.name?.text === "PersistedBulletin"
  );
  const modelInit = source.statements.find(
    (statement) =>
      ts.isExpressionStatement(statement) &&
      ts.isCallExpression(statement.expression) &&
      statement.expression.expression.getText(source) ===
        "PersistedBulletin.init"
  );
  // Missing source owners invalidate rather than weakening the oracle.
  if (!modelClass || !modelInit) {
    throw new Error("actual PersistedBulletin model declarations not found");
  }
  const printer = ts.createPrinter({ newLine: ts.NewLineKind.LineFeed });
  return [modelClass, modelInit]
    .map((statement) =>
      printer.printNode(ts.EmitHint.Unspecified, statement, source)
    )
    .join("\n");
}

// Extract only the two actual persistence methods from Bulletin.
function extractBulletinPersistenceMethods() {
  const text = fs.readFileSync(BULLETIN_SOURCE, "utf8");
  const source = ts.createSourceFile(
    BULLETIN_SOURCE,
    text,
    ts.ScriptTarget.Latest,
    true,
    ts.ScriptKind.TS
  );
  const bulletin = source.statements.find(
    (statement) =>
      ts.isClassDeclaration(statement) && statement.name?.text === "Bulletin"
  );
  // The source class must remain the sole method owner.
  if (!bulletin || !ts.isClassDeclaration(bulletin)) {
    throw new Error("actual Bulletin class not found");
  }
  const names = new Set(["persistActive", "markInactiveForTerminal"]);
  const methods = bulletin.members.filter(
    (member) =>
      ts.isMethodDeclaration(member) &&
      member.name !== undefined &&
      names.has(member.name.getText(source))
  );
  // Both actual branches are required for complete source evidence.
  if (methods.length !== names.size) {
    throw new Error("actual Bulletin persistence methods not found");
  }
  const printer = ts.createPrinter({ newLine: ts.NewLineKind.LineFeed });
  return methods
    .map((method) => printer.printNode(ts.EmitHint.Unspecified, method, source))
    .join("\n");
}

// Execute extracted source against one inert installed Sequelize instance.
function loadActualOwners(sequelize) {
  const selected = [
    'const { DataTypes, Model, Op, UniqueConstraintError } = require("sequelize");',
    "const db = sequelize;",
    extractPersistedBulletinModel(),
    `class SourceBulletin {${extractBulletinPersistenceMethods()}}`,
    "module.exports.SourceBulletin = SourceBulletin;",
  ].join("\n");
  const compiled = ts.transpileModule(selected, {
    compilerOptions: {
      module: ts.ModuleKind.CommonJS,
      target: ts.ScriptTarget.ES2015,
    },
    fileName: BULLETIN_SOURCE,
  }).outputText;
  const module = { exports: {} };
  vm.runInNewContext(compiled, {
    DataTypes,
    Model,
    Op,
    UniqueConstraintError,
    module,
    exports: module.exports,
    require,
    sequelize,
  });
  return module.exports;
}

// Build source data shared by existing, create, and unique-race observations.
function sourceBulletin(SourceBulletin) {
  return Object.assign(new SourceBulletin(), {
    bodyHTML: "<p>Use alternate route.</p>",
    bodyText: "Use alternate route.",
    date: 100,
    id: "fixture-id",
    ignoreAll: false,
    level: "high",
    rawTitle: "raw title",
    terminalId: "5",
    title: "new title",
    url: null,
  });
}

// Normalize only source-generated literals repaired to safe Rust positional binds.
function normalizeFind(sql) {
  const count = sql.split("'fixture-id'").length - 1;
  // Exactly one primary-key literal proves the bounded safety projection.
  if (count !== 1) {
    throw new Error(`unexpected find literal count: ${count}`);
  }
  return sql.replace("'fixture-id'", "$1");
}

// Convert only the two NOT IN literals to binds and advance the existing terminal bind.
function normalizeInactiveSome(sql) {
  const literal = "('id-a', 'id-b')";
  const count = sql.split(literal).length - 1;
  // The actual query must contain the one reviewed source-order ID list.
  if (count !== 1 || !sql.endsWith('"terminalId" = $3')) {
    throw new Error("unexpected inactive NOT IN query");
  }
  return sql
    .replace('"terminalId" = $3', '"terminalId" = $5')
    .replace(literal, "($3,$4)");
}

// Capture all actual query shapes without opening a socket or executing SQL.
async function observeQueries() {
  const sequelize = new Sequelize("postgres://fake:fake@127.0.0.1:1/fake", {
    dialect: "postgres",
    logging: false,
  });
  const { PersistedBulletin, SourceBulletin } = loadActualOwners(sequelize);
  const calls = [];
  sequelize.query = async (sql, options) => {
    calls.push({ sql, options });
    // Model instance writes expect their instance and affected-row count pair.
    if (options.instance) {
      return [options.instance, 1];
    }
    return [];
  };

  await PersistedBulletin.findByPk("fixture-id");
  const bulletin = sourceBulletin(SourceBulletin);
  const base = {
    bodyHTML: bulletin.bodyHTML,
    bodyText: bulletin.bodyText,
    createdAt: new Date(0),
    date: bulletin.date,
    firstSeenAt: 150,
    id: bulletin.id,
    ignoreAll: bulletin.ignoreAll,
    inactiveAt: null,
    lastSeenAt: 199,
    level: bulletin.level,
    rawTitle: bulletin.rawTitle,
    terminalId: bulletin.terminalId,
    title: "old title",
    updatedAt: new Date(0),
    url: bulletin.url,
  };
  const existing = PersistedBulletin.build(base, {
    isNewRecord: false,
    raw: true,
  });
  existing._previousDataValues = { ...existing.dataValues };
  existing._changed = new Set();
  PersistedBulletin.findByPk = async () => existing;
  await bulletin.persistActive(200);

  PersistedBulletin.findByPk = async () => null;
  const actualCreate = PersistedBulletin.create.bind(PersistedBulletin);
  await bulletin.persistActive(200);
  PersistedBulletin.create = async () => {
    throw new UniqueConstraintError({ message: "synthetic unique race" });
  };
  await bulletin.persistActive(200);
  PersistedBulletin.create = actualCreate;
  await SourceBulletin.markInactiveForTerminal("5", ["id-a", "id-b"], 300);
  await SourceBulletin.markInactiveForTerminal("5", [], 300);

  // The source mapping is exactly one find and five writes.
  if (calls.length !== 6) {
    throw new Error(`unexpected Bulletin query count: ${calls.length}`);
  }
  const query = (index) =>
    typeof calls[index].sql === "string"
      ? calls[index].sql
      : calls[index].sql.query;
  const binds = (index) => calls[index].sql.bind;
  const existingBinds = binds(1);
  const createBinds = binds(2);
  const raceBinds = binds(3);
  const inactiveSomeBinds = binds(4);
  const inactiveEmptyBinds = binds(5);
  const isTimestamp = (value) =>
    typeof value === "string" && /^\d{4}-\d\d-\d\d /.test(value);
  // Existing instance update must retain changed-field, timestamp, and PK order.
  if (
    existingBinds.length !== 4 ||
    existingBinds[0] !== 200 ||
    existingBinds[1] !== "new title" ||
    !isTimestamp(existingBinds[2]) ||
    existingBinds[3] !== "fixture-id"
  ) {
    throw new Error("unexpected existing Bulletin update binds");
  }
  // Create must preserve firstSeenAt, nullable URL, ID, and one shared managed timestamp.
  if (
    createBinds.length !== 15 ||
    createBinds[2] !== 100 ||
    createBinds[3] !== 200 ||
    createBinds[4] !== "fixture-id" ||
    createBinds[6] !== null ||
    createBinds[7] !== 200 ||
    createBinds[12] !== null ||
    !isTimestamp(createBinds[13]) ||
    createBinds[13] !== createBinds[14]
  ) {
    throw new Error("unexpected Bulletin create binds");
  }
  // Unique-race bulk update must bind the full active data set and ID once.
  if (
    raceBinds.length !== 13 ||
    raceBinds[2] !== 100 ||
    raceBinds[4] !== null ||
    raceBinds[5] !== 200 ||
    raceBinds[10] !== null ||
    !isTimestamp(raceBinds[11]) ||
    raceBinds[12] !== "fixture-id"
  ) {
    throw new Error("unexpected Bulletin race update binds");
  }
  // Static inactive updates bind value, timestamp, and terminal after literal predicates.
  if (
    inactiveSomeBinds.length !== 3 ||
    inactiveSomeBinds[0] !== 300 ||
    !isTimestamp(inactiveSomeBinds[1]) ||
    inactiveSomeBinds[2] !== "5" ||
    inactiveEmptyBinds.length !== 3 ||
    inactiveEmptyBinds[0] !== 300 ||
    !isTimestamp(inactiveEmptyBinds[1]) ||
    inactiveEmptyBinds[2] !== "5"
  ) {
    throw new Error("unexpected Bulletin inactive update binds");
  }
  return {
    find: normalizeFind(query(0)),
    existing: query(1),
    create: query(2),
    race: query(3),
    inactiveSome: normalizeInactiveSome(query(4)),
    inactiveEmpty: query(5),
    bindCounts: [
      1,
      existingBinds.length,
      createBinds.length,
      raceBinds.length,
      inactiveSomeBinds.length + 2,
      inactiveEmptyBinds.length,
    ],
  };
}

observeQueries()
  .then((observation) => {
    process.stdout.write(
      `TRACE ${JSON.stringify(["wsf-bulletin-sql", observation])}\n`
    );
  })
  .catch((error) => {
    process.stderr.write(`${error.stack || error}\n`);
    process.exitCode = 1;
  });
