"use strict";

const assert = require("node:assert/strict");
const fs = require("node:fs");
const path = require("node:path");
const { compileFunction } = require("node:vm");
const { DataTypes, Model, Sequelize, Transaction } = require("sequelize");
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

// initialize the actual current Sequelize model declarations with an inert instance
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

// observe the real fenced projection transaction with installed Sequelize model SQL
async function observe() {
  const sequelize = new Sequelize("postgres://fake:fake@127.0.0.1:1/fake", {
    dialect: "postgres",
    logging: false,
  });
  const models = Object.fromEntries(
    [
      "SupporterCustomer",
      "SupporterReconcileWork",
      "SupporterSubscription",
      "SupporterEntitlement",
    ].map((name) => [name, actualModel(sequelize, name)])
  );
  const transaction = new Transaction(sequelize);
  const customerId = "00000000-0000-4000-8000-000000000007";
  const leaseToken = "00000000-0000-4000-8000-000000000009";
  const generation = "9007199254740993";
  const key = {
    customerId,
    environment: "production",
    providerProjectKey: "project",
  };
  const entitlementIdentifier = "ferry_fyi_supporter";
  const trace = [];
  const statements = [];
  let customer, work, existing, entitlement;
  // restore one coherent transaction fixture
  const reset = (requestedGeneration = "9007199254740994") => {
    customer = models.SupporterCustomer.build(
      {
        id: customerId,
        subject: "fixture",
        runtimeProjectionGeneration: "9007199254740995",
        adsEnabled: true,
        createdAt: new Date(0),
        updatedAt: new Date(0),
      },
      { isNewRecord: false, raw: true }
    );
    work = models.SupporterReconcileWork.build(
      {
        ...key,
        attemptCount: 1,
        claimedGeneration: generation,
        completedGeneration: "9007199254740992",
        completedAt: null,
        errorCode: "old-error",
        leaseExpiresAt: new Date(70000),
        leaseToken,
        nextAttemptAt: new Date(0),
        requestedAt: new Date(0),
        requestedGeneration,
        startedAt: new Date(0),
        state: "running",
        createdAt: new Date(0),
        updatedAt: new Date(0),
      },
      { isNewRecord: false, raw: true }
    );
    existing = [];
    entitlement = null;
  };
  // capture the actual source clock for the entitlement after replacing sources
  class SourceDate extends Date {
    // preserve explicit arguments while fixing the source clock
    constructor(...args) {
      // record only zero-argument construction
      if (!args.length) trace.push("clock");
      super(...(args.length ? args : [100]));
    }
  }
  // record installed SQL text and bind values, returning only inert model fixtures
  sequelize.query = async (sql, options) => {
    const text = typeof sql === "string" ? sql : sql.query;
    const binds = (typeof sql === "string" ? options.bind : sql.bind) ?? [];
    assert.equal(options.transaction, transaction);
    let label;
    // route installed reads to inert fixtures
    if (text.startsWith("SELECT")) {
      // return the locked customer
      if (text.includes('FROM "SupporterCustomers"')) {
        label = "customer";
        trace.push(label);
        statements.push([label, text, binds]);
        return customer;
      }
      // return the locked work fence
      if (text.includes('FROM "SupporterReconcileWorks"')) {
        label = "work";
        trace.push(label);
        statements.push([label, text, binds]);
        return work;
      }
      // return the locked source rows
      if (text.includes('FROM "SupporterSubscriptions"')) {
        label = "sources";
        trace.push(label);
        statements.push([label, text, binds]);
        return existing;
      }
      label = "entitlement";
      trace.push(label);
      statements.push([label, text, binds]);
      return entitlement;
    }
    // record scoped source deletion
    if (text.startsWith("DELETE")) {
      label = "delete";
      trace.push(label);
      statements.push([label, text, binds]);
      return 0;
    }
    // record installed bulk insertion
    if (text.startsWith('INSERT INTO "SupporterSubscriptions"')) {
      label = "bulk";
      trace.push(label);
      statements.push([label, text, binds]);
      return [];
    }
    // record the installed entitlement upsert
    if (text.startsWith('INSERT INTO "SupporterEntitlements"')) {
      label = "upsert";
      trace.push(label);
      statements.push([label, text, binds]);
      return [options.instance, true];
    }
    assert.ok(text.startsWith("UPDATE"));
    label = text.includes('"SupporterCustomers"') ? "revision" : "complete";
    trace.push(label);
    statements.push([label, text, binds]);
    return [options.instance, 1];
  };
  const source = parse("server/lib/supporter.ts");
  const { commitSupporterReconcile, getSubscriptionValues } = compile(
    [
      "getProjectionComparison",
      "getSupporterSources",
      "getLifecycleState",
      "getSubscriptionValues",
      "commitSupporterReconcile",
    ]
      .map((name) => declaration(source, name))
      .concat("export {commitSupporterReconcile,getSubscriptionValues};")
      .join("\n"),
    {
      ...models,
      Date: SourceDate,
      SUPPORTER_ENTITLEMENT_IDENTIFIER: entitlementIdentifier,
      db: {
        // emulate one managed transaction terminal
        transaction: async (callback) => {
          trace.push("begin");
          try {
            const result = await callback(transaction);
            trace.push("commit");
            return result;
          } catch (error) {
            // preserve callback rollback evidence
            trace.push("rollback");
            throw error;
          }
        },
      },
    }
  );
  const originalNow = utils.now;
  // observe each model-managed timestamp sample
  utils.now = () => {
    trace.push("model");
    return fixed;
  };
  const subscription = {
    id: "subscription",
    activeUntil: new Date(300),
    billingIssueAt: null,
    entitlementIdentifiers: [entitlementIdentifier],
    givesAccess: true,
    lifecycleState: "billing-issue",
    planInterval: "month",
    productIdentifier: "product",
    providerUpdatedAt: new Date(42),
    refundedAt: null,
    revokedAt: null,
    startsAt: new Date(0),
    store: "play_store",
    willRenew: true,
  };
  // emit installed statements without normalization
  const emit = (label) => {
    // preserve actual execution order
    for (const [kind, sql, binds] of statements.splice(0))
      console.log(
        `SUPPORTER_COMMIT_SQL\t${label}:${kind}\t${JSON.stringify(sql)}\t${JSON.stringify(binds)}`
      );
  };
  try {
    reset();
    assert.equal(
      await commitSupporterReconcile({
        ...key,
        generation,
        leaseToken,
        subscriptions: [subscription],
      }),
      true
    );
    assert.equal(customer.runtimeProjectionGeneration, "9007199254740996");
    assert.equal(work.state, "pending");
    console.log(
      "SUPPORTER_COMMIT_TRACE\tchanged\t" + JSON.stringify(trace.splice(0))
    );
    emit("changed");
    // stale token still performs both locks but never reads or replaces sources
    reset();
    work.leaseToken = "00000000-0000-4000-8000-000000000010";
    assert.equal(
      await commitSupporterReconcile({
        ...key,
        generation,
        leaseToken,
        subscriptions: [subscription],
      }),
      false
    );
    assert.deepEqual(trace.splice(0), ["begin", "customer", "work", "commit"]);
    statements.length = 0;
    // unchanged entitlement and source comparison exclude providerUpdatedAt but still replace
    reset(generation);
    existing = [
      models.SupporterSubscription.build(
        getSubscriptionValues(customerId, "production", "project", {
          ...subscription,
          providerUpdatedAt: new Date(1),
        }),
        { isNewRecord: false, raw: true }
      ),
    ];
    entitlement = models.SupporterEntitlement.build(
      {
        ...key,
        entitlementIdentifier,
        accessState: "active",
        activeUntil: new Date(300),
        lifecycleState: "billing-issue",
        primaryStore: "play_store",
        sourceCount: 1,
        lastReconciledAt: new Date(1),
        lastVerifiedAt: new Date(1),
        reconcileGeneration: generation,
      },
      { isNewRecord: false, raw: true }
    );
    assert.equal(
      await commitSupporterReconcile({
        ...key,
        generation,
        leaseToken,
        subscriptions: [subscription],
      }),
      true
    );
    assert.equal(customer.runtimeProjectionGeneration, "9007199254740995");
    assert.equal(work.state, "idle");
    console.log(
      "SUPPORTER_COMMIT_TRACE\tunchanged\t" + JSON.stringify(trace.splice(0))
    );
    emit("unchanged");
    // empty subscription replacement skips bulkCreate but still upserts entitlement
    reset(generation);
    assert.equal(
      await commitSupporterReconcile({
        ...key,
        generation,
        leaseToken,
        subscriptions: [],
      }),
      true
    );
    console.log(
      "SUPPORTER_COMMIT_TRACE\tempty\t" + JSON.stringify(trace.splice(0))
    );
    emit("empty");
  } finally {
    utils.now = originalNow;
    await sequelize.close();
  }
  console.log("Actual supporter reconcile commit: 4 source cases");
}
// surface oracle failures to the checker
observe().catch((error) => {
  console.error(error);
  process.exitCode = 1;
});
