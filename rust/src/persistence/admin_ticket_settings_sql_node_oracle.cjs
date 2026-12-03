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
const profiles = [
  {
    id: "identified-contact",
    label: "Ferry FYI with contact",
    userAgent: "FerryFYI/1.0 (+https://ferry.fyi; dev@ferry.fyi)",
  },
  {
    id: "identified-product",
    label: "Ferry FYI with product URL",
    userAgent: "FerryFYI/1.0 (+https://ferry.fyi)",
  },
  {
    id: "identified-minimal",
    label: "Ferry FYI minimal",
    userAgent: "FerryFYI/1.0",
  },
];

// parse one exact current source file
function parse(relative) {
  const filename = path.join(root, relative);
  return ts.createSourceFile(
    filename,
    fs.readFileSync(filename, "utf8"),
    ts.ScriptTarget.ES2022,
    true
  );
}

// select one reviewed declaration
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

// execute reviewed TypeScript declarations with closed inert bindings
function compile(text, bindings) {
  const output = ts.transpileModule(text, {
    compilerOptions: {
      module: ts.ModuleKind.CommonJS,
      target: ts.ScriptTarget.ES2022,
      useDefineForClassFields: false,
    },
    reportDiagnostics: true,
  });
  assert.equal(output.diagnostics?.length ?? 0, 0);
  const exports = {};
  return (
    compileFunction(output.outputText, ["exports", ...Object.keys(bindings)])(
      exports,
      ...Object.values(bindings)
    ) ?? exports
  );
}

// initialize the actual installed model without an application connection
function actualModel(sequelize) {
  const source = parse("server/models/TicketLookupControl.ts");
  const init = source.statements.filter(
    (node) =>
      ts.isExpressionStatement(node) &&
      node.expression.expression?.getText(source) === "TicketLookupControl.init"
  );
  assert.equal(init.length, 1);
  return compile(
    [declaration(source, "TicketLookupControl"), init[0].getText(source)].join(
      "\n"
    ),
    { DataTypes, Model, db: sequelize }
  ).TicketLookupControl;
}

// execute the actual settings service against only the substituted model
function actualService(TicketLookupControl) {
  const source = parse("server/lib/wsf/ticketSettings.ts");
  return compile(
    [
      ...[
        "TICKET_LOOKUP_CACHE_TTL_SECONDS",
        "CONTROL_KEY",
        "DEFAULT_PROFILE_ID",
        "isProfileId",
        "getControl",
        "projectSettings",
        "getTicketLookupSettings",
        "getTicketLookupUserAgent",
        "saveTicketLookupSettings",
      ].map((name) => declaration(source, name)),
      "return { getTicketLookupSettings, getTicketLookupUserAgent, saveTicketLookupSettings };",
    ].join("\n"),
    {
      TICKET_LOOKUP_USER_AGENT_PROFILES: profiles,
      TicketLookupControl,
      isObject: (value) =>
        typeof value === "object" && value !== null && !Array.isArray(value),
    }
  );
}

// capture complete installed statements and actual source projections without I/O
async function observe() {
  const sequelize = new Sequelize("postgres://x:x@127.0.0.1:1/x", {
    dialect: "postgres",
    logging: false,
  });
  sequelize.connectionManager.getConnection = async () =>
    assert.fail("database connection forbidden");
  const TicketLookupControl = actualModel(sequelize);
  const service = actualService(TicketLookupControl);
  const statements = [];
  const originalNow = utils.now;
  utils.now = () => fixed;
  try {
    const transaction = { commit: async () => {}, id: "fixture" };
    sequelize.transaction = async () => transaction;
    let stored = "broken-profile";
    sequelize.query = async (sql, options) => {
      const text = typeof sql === "string" ? sql : sql.query;
      const bind = (typeof sql === "string" ? options.bind : sql.bind) ?? [];
      statements.push(text);
      // return the current singleton
      if (text.startsWith("SELECT")) {
        return TicketLookupControl.build(
          {
            key: "wave2go",
            userAgentProfile: stored,
            createdAt: fixed,
            updatedAt: fixed,
          },
          { isNewRecord: false, raw: true }
        );
      }
      assert.ok(text.startsWith("UPDATE"));
      stored = bind[0];
      return [options.instance, 1];
    };
    const invalid = await service.getTicketLookupSettings();
    assert.equal(invalid.selectedUserAgentProfile, "identified-contact");
    assert.equal(
      await service.getTicketLookupUserAgent(),
      profiles[0].userAgent
    );
    const saved = await service.saveTicketLookupSettings({
      selectedUserAgentProfile: "identified-product",
    });
    assert.equal(saved.selectedUserAgentProfile, "identified-product");
    await assert.rejects(
      service.saveTicketLookupSettings({ selectedUserAgentProfile: "bad" }),
      /Invalid ticket lookup settings/
    );
    const select = statements.find((sql) => sql.startsWith("SELECT"));
    const update = statements.find((sql) => sql.startsWith("UPDATE"));
    assert.ok(select && update);
    process.stdout.write(`ADMIN_TICKET_SQL\tselect\t${select}\n`);
    process.stdout.write(`ADMIN_TICKET_SQL\tupdate\t${update}\n`);
    process.stdout.write(
      `ADMIN_TICKET_SOURCE\t${JSON.stringify({ invalid, saved, userAgent: profiles[0].userAgent })}\n`
    );

    // force the actual absent model path to capture its generated insert
    TicketLookupControl.findOne = async () => null;
    let insert;
    sequelize.query = async (sql, options) => {
      const text = typeof sql === "string" ? sql : sql.query;
      assert.ok(text.includes('INSERT INTO "TicketLookupControls"'));
      insert = text;
      return [options.instance, 1];
    };
    await service.getTicketLookupSettings();
    assert.ok(insert);
    process.stdout.write(`ADMIN_TICKET_SQL\tinsert\t${insert}\n`);
  } finally {
    utils.now = originalNow;
  }
}

// pin all installed runtime bytes used by the actual oracle
function runtimeFiles() {
  const files = Object.keys(require.cache)
    .filter((file) => file.startsWith(`${root}/node_modules/`))
    .sort();
  const digest = createHash("sha256");
  // bind each installed relative filename and exact file contents
  for (const file of files) {
    digest.update(file.slice(root.length + 1));
    digest.update("\0");
    digest.update(createHash("sha256").update(fs.readFileSync(file)).digest());
  }
  process.stdout.write(
    `ADMIN_TICKET_RUNTIME\t${files.length}\t${digest.digest("hex")}\n`
  );
}

observe()
  .then(runtimeFiles)
  .catch((error) => {
    console.error(error);
    process.exitCode = 1;
  });
