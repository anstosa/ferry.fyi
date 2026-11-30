"use strict";

const assert = require("node:assert/strict");
const { createHash } = require("node:crypto");
const fs = require("node:fs");
const path = require("node:path");
const { compileFunction } = require("node:vm");
const { DataTypes, Model, Op, Sequelize } = require("sequelize");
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

// initialize the actual account cache model and exact service declarations
function actualOwners(sequelize) {
  const model = parse("server/models/UserTicket.ts");
  const init = model.statements.filter(
    (node) =>
      ts.isExpressionStatement(node) &&
      ts.isCallExpression(node.expression) &&
      node.expression.expression.getText(model) === "UserTicket.init"
  );
  assert.equal(init.length, 1);
  const { UserTicket } = compile(
    [declaration(model, "UserTicket"), init[0].getText(model)].join("\n"),
    { DataTypes, Model, db: sequelize }
  );
  const source = parse("server/lib/wsf/userTicketCache.ts");
  const names = [
    "readUserTicket",
    "writeUserTicket",
    "deleteUserTicket",
    "deleteUnsavedUserTickets",
  ];
  return {
    UserTicket,
    ...compile(names.map((name) => declaration(source, name)).join("\n"), {
      UserTicket,
      Op,
    }),
  };
}

// capture the actual account cache operations without connecting to a database
async function observe() {
  const sequelize = new Sequelize("postgres://fake:fake@127.0.0.1:1/fake", {
    dialect: "postgres",
    logging: false,
  });
  const {
    UserTicket,
    readUserTicket,
    writeUserTicket,
    deleteUserTicket,
    deleteUnsavedUserTickets,
  } = actualOwners(sequelize);
  const ticket = {
    description: "fixture",
    expirationDate: null,
    id: "synthetic-ticket",
    name: "test",
    plu: "sample",
    price: "0",
    status: "fixture",
    usesRemaining: 1,
  };
  const subject = "fixture-subject";
  const id = "fixture-ticket";
  const sourceUpdatedAt = new Date("2026-11-25T12:00:00.456Z");
  const row = UserTicket.build(
    {
      subject,
      ticketId: id,
      ticketData: ticket,
      sourceUpdatedAt,
      createdAt: fixed,
      updatedAt: fixed,
    },
    { isNewRecord: false, raw: true }
  );
  const calls = [];
  let selected = row;
  sequelize.query = async (sql, options) => {
    const text = typeof sql === "string" ? sql : sql.query;
    const binds = (typeof sql === "string" ? options.bind : sql.bind) ?? [];
    calls.push({ text, binds });
    // use only the expected current model read, upsert, and delete paths
    if (text.startsWith("SELECT")) {
      return selected;
    }
    if (text.startsWith("INSERT")) {
      return [row, null];
    }
    assert.ok(text.startsWith("DELETE"));
    return 1;
  };
  const originalNow = utils.now;
  utils.now = () => fixed;
  try {
    const now = sourceUpdatedAt.getTime() + 1_800_000;
    const stale = await readUserTicket(subject, id, 1800, now);
    assert.deepEqual(stale, {
      fresh: false,
      sourceUpdatedAt: sourceUpdatedAt.getTime() / 1000,
      ticket,
    });
    const fresh = await readUserTicket(subject, id, 1800, now - 1);
    assert.equal(fresh.fresh, true);
    selected = null;
    assert.equal(await readUserTicket(subject, id, 1800, now), undefined);
    await writeUserTicket(subject, id, {
      sourceUpdatedAt: sourceUpdatedAt.getTime() / 1000,
      ticket,
    });
    await deleteUserTicket(subject, id);
    await deleteUnsavedUserTickets(subject, []);
    await deleteUnsavedUserTickets(subject, [
      "fixture-ticket",
      "fixture-other",
    ]);
    assert.equal(calls.length, 7);
    assert.deepEqual(calls[0], calls[1]);
    assert.deepEqual(calls[0], calls[2]);
    for (const [i, name] of [
      "read",
      "write",
      "delete",
      "prune-empty",
      "prune-nonempty",
    ].entries()) {
      const call = calls[i === 0 ? 0 : i + 2];
      process.stdout
        .write(`USER_TICKET_SQL	${name}	${call.text}	${JSON.stringify(call.binds)}
`);
    }
    process.stdout.write(`USER_TICKET_SOURCE	${JSON.stringify(stale)}
`);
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
    `USER_TICKET_RUNTIME\t${files.length}\t${digest.digest("hex")}\n`
  );
}

observe()
  .then(runtimeFiles)
  .catch((error) => {
    console.error(error);
    process.exitCode = 1;
  });
