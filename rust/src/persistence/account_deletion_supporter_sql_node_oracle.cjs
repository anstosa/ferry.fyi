"use strict";

const assert = require("node:assert/strict");
const { createHash } = require("node:crypto");
const fs = require("node:fs");
const path = require("node:path");
const { compileFunction } = require("node:vm");
const { DataTypes, Model, Sequelize, Transaction } = require("sequelize");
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

// Observe the source billing acknowledgement and identity detach branches without a database.
async function observe() {
  const sequelize = new Sequelize("postgres://fake:fake@127.0.0.1:1/fake", {
    dialect: "postgres",
    logging: false,
  });
  const SupporterCustomer = actualModel(sequelize, "SupporterCustomer");
  const SupporterReconcileWork = actualModel(
    sequelize,
    "SupporterReconcileWork"
  );
  const SupporterSubscription = actualModel(sequelize, "SupporterSubscription");
  const SUBJECT = "fixture-subject";
  const ID = "00000000-0000-4000-8000-000000000007";
  const makeCustomer = () =>
    SupporterCustomer.build(
      {
        id: ID,
        subject: SUBJECT,
        detachedAt: null,
        adsEnabled: false,
        runtimeProjectionGeneration: "9007199254740993",
        createdAt: fixed,
        updatedAt: fixed,
      },
      { isNewRecord: false, raw: true }
    );
  const work = (state) =>
    SupporterReconcileWork.build(
      {
        customerId: ID,
        providerProjectKey: "fixture-project",
        environment: "production",
        state,
      },
      { isNewRecord: false, raw: true }
    );
  const subscription = (lifecycleState, currentPeriodEndsAt) =>
    SupporterSubscription.build(
      {
        customerId: ID,
        providerProjectKey: "fixture-project",
        providerSubscriptionId: "fixture-row",
        environment: "production",
        lifecycleState,
        currentPeriodEndsAt,
      },
      { isNewRecord: false, raw: true }
    );
  const fixtureDate = new Date("2026-11-25T12:00:00.000Z");
  let dateCalls = 0;
  class SourceDate extends Date {
    constructor() {
      dateCalls++;
      super(fixtureDate.getTime());
    }
  }
  const transaction = new Transaction(sequelize);
  const calls = [];
  let customer = makeCustomer();
  let works = [work("idle")];
  let subscriptions = [
    subscription("expired", null),
    subscription("active", fixtureDate),
    subscription("grace", new Date(fixtureDate.getTime() + 1)),
  ];
  sequelize.query = async (sql, options) => {
    const text = typeof sql === "string" ? sql : sql.query;
    const binds = (typeof sql === "string" ? options.bind : sql.bind) ?? [];
    assert.equal(options.transaction, transaction);
    calls.push({ text, binds });
    if (text.startsWith("UPDATE")) {
      return [options.instance, 1];
    }
    assert.ok(text.startsWith("SELECT"));
    if (text.includes('FROM "SupporterCustomers"')) return customer;
    if (text.includes('FROM "SupporterReconcileWorks"')) return works;
    if (text.includes('FROM "SupporterSubscriptions"')) return subscriptions;
    assert.fail("unexpected source query");
  };
  const billing = parse("server/lib/accountDeletion.ts");
  const supporter = parse("server/lib/supporter.ts");
  const { requiresContinuingBillingAcknowledgement, detachSupporterCustomer } =
    compile(
      [
        declaration(billing, "requiresContinuingBillingAcknowledgement"),
        "export { requiresContinuingBillingAcknowledgement };",
        declaration(supporter, "findLockedCustomer"),
        declaration(supporter, "detachSupporterCustomer"),
      ].join("\n"),
      {
        SupporterCustomer,
        SupporterReconcileWork,
        SupporterSubscription,
        Date: SourceDate,
      }
    );
  const originalNow = utils.now;
  utils.now = () => fixed;
  try {
    assert.equal(
      await requiresContinuingBillingAcknowledgement(SUBJECT, transaction),
      true
    );
    assert.equal(dateCalls, 2);
    await detachSupporterCustomer(SUBJECT, transaction);
    assert.equal(customer.subject, null);
    assert.equal(customer.runtimeProjectionGeneration, "9007199254740994");
    assert.equal(customer.detachedAt.getTime(), fixtureDate.getTime());
    const names = [
      "customer",
      "works",
      "subscriptions",
      "detach-read",
      "detach-update",
    ];
    assert.equal(calls.length, names.length);
    for (const [i, name] of names.entries()) {
      process.stdout.write(
        `ACCOUNT_BILLING_SQL\t${name}\t${calls[i].text}\t${JSON.stringify(calls[i].binds)}\n`
      );
    }
    // Verify the guard's short-circuit order only after both ordered reads have started.
    calls.length = 0;
    dateCalls = 0;
    customer = makeCustomer();
    works = [work("failed")];
    subscriptions = [subscription("active", fixtureDate)];
    assert.equal(
      await requiresContinuingBillingAcknowledgement(SUBJECT, transaction),
      true
    );
    assert.equal(dateCalls, 0);
    assert.equal(calls.length, 3);
    calls.length = 0;
    works = [work("idle")];
    subscriptions = [
      subscription("cancelled-active", fixtureDate),
      subscription("expired", null),
    ];
    assert.equal(
      await requiresContinuingBillingAcknowledgement(SUBJECT, transaction),
      false
    );
    assert.equal(dateCalls, 1);
    assert.equal(calls.length, 3);
    calls.length = 0;
    subscriptions = [subscription("billing-issue", null)];
    assert.equal(
      await requiresContinuingBillingAcknowledgement(SUBJECT, transaction),
      true
    );
    assert.equal(dateCalls, 1);
    assert.equal(calls.length, 3);
    calls.length = 0;
    customer = null;
    assert.equal(
      await requiresContinuingBillingAcknowledgement(SUBJECT, transaction),
      false
    );
    await detachSupporterCustomer(SUBJECT, transaction);
    assert.equal(calls.length, 2);
    process.stdout.write(
      "ACCOUNT_BILLING_SOURCE\tactive-by-work,strict-expiry,active-null,missing,detach-bigint\n"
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
    `ACCOUNT_BILLING_RUNTIME\t${files.length}\t${digest.digest("hex")}\n`
  );
}

observe()
  .then(runtimeFiles)
  .catch((error) => {
    console.error(error);
    process.exitCode = 1;
  });
