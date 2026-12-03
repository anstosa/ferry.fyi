"use strict";

const assert = require("node:assert/strict");
const fs = require("node:fs");
const path = require("node:path");
const { compileFunction } = require("node:vm");
const { createHmac } = require("node:crypto");
const { DataTypes, Model, Sequelize } = require("sequelize");
const { injectReplacements } = require("sequelize/lib/utils/sql");
const utils = require("sequelize/lib/utils");
const ts = require("typescript");

const root = path.resolve(__dirname, "../../..");
const subject = "fixture-subject";
const existingId = "00000000-0000-4000-8000-000000000007";
const newId = "00000000-0000-4000-8000-000000000009";
const firstDate = new Date("2026-11-25T12:00:00.000Z");
const secondDate = new Date(firstDate.getTime() + 1);
const modelDate = new Date("2026-11-25T12:34:56.789Z");

// read one exact current TypeScript source file
function parse(relative) {
  const filename = path.join(root, relative);
  return ts.createSourceFile(
    filename,
    fs.readFileSync(filename, "utf8"),
    ts.ScriptTarget.ES2022,
    true
  );
}

// extract one exact top-level source declaration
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

// transpile reviewed source declarations with only explicit inert bindings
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

// initialize one actual installed Sequelize model without a connection
function actualModel(sequelize, name) {
  const source = parse(`server/models/${name}.ts`);
  const init = source.statements.filter(
    (node) =>
      ts.isExpressionStatement(node) &&
      ts.isCallExpression(node.expression) &&
      node.expression.expression.getText(source) === `${name}.init`
  );
  assert.equal(init.length, 1, name);
  return compile(
    [declaration(source, name), init[0].getText(source)].join("\n"),
    { DataTypes, Model, db: sequelize }
  )[name];
}

// replace only the two dynamic imports with their inert reviewed model bindings
function actualRevocationFunctions(db, AdminSessionRevocation, environment) {
  const source = parse("server/lib/admin/sessionRevocation.ts");
  const names = [
    "getHashSecret",
    "hashRevocationSubject",
    "lockSubjectAuthorization",
    "cleanupExpiredApplicationTokenRevocations",
    "isApplicationTokenRevoked",
  ];
  let text = names.map((name) => declaration(source, name)).join("\n");
  assert.equal((text.match(/await import\("~\/lib\/db"\)/g) ?? []).length, 1);
  assert.equal(
    (text.match(/await import\("~\/models\/AdminSessionRevocation"\)/g) ?? [])
      .length,
    1
  );
  text = text
    .replace(
      'const { db } = await import("~/lib/db");',
      "const db = runtimeDb;"
    )
    .replace(
      'const { AdminSessionRevocation } =\n    await import("~/models/AdminSessionRevocation");',
      "const AdminSessionRevocation = runtimeAdminSessionRevocation;"
    );
  return compile(`${text}\nexport { ${names.join(", ")} };`, {
    createHmac,
    runtimeAdminSessionRevocation: AdminSessionRevocation,
    runtimeDb: db,
    Op: require("sequelize").Op,
    process: { env: environment },
  });
}

// compile only the source customer transaction and its direct helper
function actualAdmissionFunctions(bindings) {
  const source = parse("server/lib/supporter.ts");
  const names = [
    "SupporterAuthorizationError",
    "findLockedCustomer",
    "getOrCreateSupporterCustomer",
  ];
  return compile(
    `${names.map((name) => declaration(source, name)).join("\n")}\nexport { ${names.join(", ")} };`,
    bindings
  );
}

// execute actual source branches and installed SQL without a real database
async function observe() {
  const sequelize = new Sequelize("postgres://x:x@127.0.0.1:1/x", {
    dialect: "postgres",
    logging: false,
  });
  sequelize.connectionManager.getConnection = async () =>
    assert.fail("database connection forbidden");
  const SupporterCustomer = actualModel(sequelize, "SupporterCustomer");
  const AdminSessionRevocation = actualModel(
    sequelize,
    "AdminSessionRevocation"
  );
  const transaction = { LOCK: { UPDATE: "UPDATE" }, id: "fixture" };
  const trace = [];
  const statements = new Map();
  const environment = { AUTH0_SERVER_SECRET: "synthetic-secret" };
  let existing = true;
  let firstRevoked = false;
  let secondRevoked = false;
  let revocationReads = 0;
  let dateCalls = 0;
  let insertFailure = false;

  // return a complete actual model instance for an existing customer
  const customerRow = (id, generation, adsEnabled) =>
    SupporterCustomer.build(
      {
        adsEnabled,
        createdAt: modelDate,
        detachedAt: null,
        id,
        runtimeProjectionGeneration: generation,
        subject,
        updatedAt: modelDate,
      },
      { isNewRecord: false, raw: true }
    );

  // sample exactly the source's two explicit Date constructor calls
  class SourceDate extends Date {
    constructor(...args) {
      // preserve explicit Date arguments used by fixture rows
      if (args.length) {
        super(...args);
        return;
      }
      const value = dateCalls++ === 0 ? firstDate : secondDate;
      trace.push("clock");
      super(value.getTime());
    }
  }

  const revocation = (revoked, now) =>
    revoked
      ? AdminSessionRevocation.build(
          {
            expiresAt: new Date(now.getTime() + 10_000),
            revokedAfter: now,
            subjectHash: "fixture",
          },
          { isNewRecord: false, raw: true }
        )
      : null;

  // preserve real managed-transaction commit and rollback source behavior
  sequelize.transaction = async (callback) => {
    trace.push("begin");
    try {
      const result = await callback(transaction);
      trace.push("commit");
      return result;
    } catch (error) {
      trace.push("rollback");
      throw error;
    }
  };

  const originalNow = utils.now;
  utils.now = () => modelDate;
  sequelize.query = async (sql, options = {}) => {
    const text = typeof sql === "string" ? sql : sql.query;
    const binds = (typeof sql === "string" ? options.bind : sql.bind) ?? [];
    assert.equal(options.transaction?.id, transaction.id);
    assert.equal(options.transaction?.LOCK.UPDATE, transaction.LOCK.UPDATE);
    // direct subject-lock query uses replacements before reaching a driver
    if (text.startsWith("SELECT pg_advisory_xact_lock")) {
      trace.push("lock");
      const rendered = injectReplacements(
        text,
        sequelize.dialect,
        options.replacements
      );
      statements.set("lock", { binds: [], text: rendered });
      return [];
    }
    // return each locked source revocation projection
    if (text.includes('FROM "AdminSessionRevocations"')) {
      trace.push("revocation");
      statements.set("revocation", { binds, text });
      const revoked = revocationReads++ === 0 ? firstRevoked : secondRevoked;
      return revocation(
        revoked,
        revocationReads === 1 ? firstDate : secondDate
      );
    }
    // return the unique current customer when configured by the case
    if (text.includes('FROM "SupporterCustomers"')) {
      trace.push("customer");
      statements.set("customer", { binds, text });
      return existing
        ? customerRow(existingId, "9007199254740993", true)
        : null;
    }
    // return the inserted Sequelize instance without contacting a driver
    if (text.startsWith('INSERT INTO "SupporterCustomers"')) {
      trace.push("insert");
      statements.set("insert", { binds, text });
      // isolate the source create rejection branch
      if (insertFailure) throw new Error("insert");
      return [options.instance, 1];
    }
    assert.fail(`unexpected admission SQL: ${text}`);
  };

  const revocationFunctions = actualRevocationFunctions(
    sequelize,
    AdminSessionRevocation,
    environment
  );
  const admission = actualAdmissionFunctions({
    Date: SourceDate,
    SupporterCustomer,
    db: sequelize,
    isApplicationTokenRevoked: revocationFunctions.isApplicationTokenRevoked,
    lockSubjectAuthorization: revocationFunctions.lockSubjectAuthorization,
    randomUUID: () => {
      trace.push("uuid");
      return newId;
    },
  });

  // existing customer keeps bigint text and skips allocation
  let result = await admission.getOrCreateSupporterCustomer(subject, 1.5);
  assert.equal(result.id, existingId);
  assert.equal(result.runtimeProjectionGeneration, "9007199254740993");
  assert.equal(result.adsEnabled, true);
  assert.deepEqual(trace.splice(0), [
    "begin",
    "lock",
    "clock",
    "revocation",
    "customer",
    "clock",
    "revocation",
    "commit",
  ]);

  // missing customer allocates one UUID and uses exact model defaults
  existing = false;
  dateCalls = 0;
  revocationReads = 0;
  result = await admission.getOrCreateSupporterCustomer(subject, 1.5);
  assert.equal(result.id, newId);
  assert.equal(result.runtimeProjectionGeneration, "0");
  assert.equal(result.adsEnabled, false);
  assert.deepEqual(trace.splice(0), [
    "begin",
    "lock",
    "clock",
    "revocation",
    "customer",
    "uuid",
    "insert",
    "clock",
    "revocation",
    "commit",
  ]);

  // each stale-token guard rejects in its exact source position
  existing = true;
  firstRevoked = true;
  dateCalls = 0;
  revocationReads = 0;
  await assert.rejects(admission.getOrCreateSupporterCustomer(subject, 1.5), {
    name: "SupporterAuthorizationError",
  });
  assert.deepEqual(trace.splice(0), [
    "begin",
    "lock",
    "clock",
    "revocation",
    "rollback",
  ]);
  firstRevoked = false;
  secondRevoked = true;
  dateCalls = 0;
  revocationReads = 0;
  await assert.rejects(admission.getOrCreateSupporterCustomer(subject, 1.5), {
    name: "SupporterAuthorizationError",
  });
  assert.deepEqual(trace.splice(0), [
    "begin",
    "lock",
    "clock",
    "revocation",
    "customer",
    "clock",
    "revocation",
    "rollback",
  ]);

  // an insert failure rolls back and is never replayed
  existing = false;
  secondRevoked = false;
  insertFailure = true;
  dateCalls = 0;
  revocationReads = 0;
  await assert.rejects(
    admission.getOrCreateSupporterCustomer(subject, 1.5),
    /insert/
  );
  assert.deepEqual(trace.splice(0), [
    "begin",
    "lock",
    "clock",
    "revocation",
    "customer",
    "uuid",
    "insert",
    "rollback",
  ]);

  // the configured authorization lock rejects before storage when secret is absent
  environment.AUTH0_SERVER_SECRET = undefined;
  insertFailure = false;
  dateCalls = 0;
  revocationReads = 0;
  await assert.rejects(
    admission.getOrCreateSupporterCustomer(subject, 1.5),
    /not configured/
  );
  assert.deepEqual(trace.splice(0), ["begin", "rollback"]);

  // emit every installed statement and raw logical bind in deterministic order
  for (const name of ["lock", "revocation", "customer", "insert"]) {
    const statement = statements.get(name);
    assert.ok(statement, name);
    console.log(
      `SUPPORTER_ADMISSION_SQL\t${name}\t${statement.text}\t${JSON.stringify(statement.binds)}`
    );
  }
  utils.now = originalNow;
  await sequelize.close();
  console.log("Actual supporter customer admission: 6 source cases");
}

observe().catch((error) => {
  console.error(error);
  process.exitCode = 1;
});
