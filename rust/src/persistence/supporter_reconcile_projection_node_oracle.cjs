"use strict";

const assert = require("node:assert/strict");
const fs = require("node:fs");
const path = require("node:path");
const { compileFunction } = require("node:vm");
const ts = require("typescript");

const root = path.resolve(__dirname, "../../..");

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

// Exercise the real provider projection comparison and commit entitlement logic without live effects.
async function observe() {
  const source = parse("server/lib/supporter.ts");
  const key = {
    customerId: "customer",
    environment: "production",
    providerProjectKey: "project",
  };
  const entitlementIdentifier = "ferry_fyi_supporter";
  const transaction = { LOCK: { UPDATE: "UPDATE" } };
  let old = [];
  let next = [];
  let projection;
  let revisionCount = 0;
  let currentNow = 0;
  // retain the independently sampled source Date
  class SourceDate extends Date {
    constructor(...args) {
      super(...(args.length ? args : [currentNow]));
    }
  }
  const {
    getProjectionComparison,
    getSubscriptionValues,
    commitSupporterReconcile,
  } = compile(
    [
      "getProjectionComparison",
      "getSupporterSources",
      "getLifecycleState",
      "getSubscriptionValues",
      "commitSupporterReconcile",
    ]
      .map((name) => declaration(source, name))
      .concat(
        "export {getProjectionComparison,getSubscriptionValues,commitSupporterReconcile};"
      )
      .join("\n"),
    {
      Date: SourceDate,
      SUPPORTER_ENTITLEMENT_IDENTIFIER: entitlementIdentifier,
      db: { transaction: async (callback) => await callback(transaction) },
      SupporterCustomer: {
        findByPk: async () => ({
          runtimeProjectionGeneration: "1",
          update: async () => {
            revisionCount++;
          },
        }),
      },
      SupporterReconcileWork: {
        findOne: async () => ({
          leaseToken: "lease",
          claimedGeneration: "2",
          requestedGeneration: "2",
          update: async () => {},
        }),
      },
      SupporterSubscription: {
        findAll: async () => old,
        destroy: async () => {},
        bulkCreate: async (rows) => {
          next = rows;
        },
      },
      SupporterEntitlement: {
        findOne: async () => null,
        upsert: async (value) => {
          projection = value;
        },
      },
    }
  );
  // fixture data matches parsed source subscription fields and JavaScript Dates
  const row = (id, lifecycleState, store, activeUntil = null) => ({
    id,
    lifecycleState,
    store,
    activeUntil,
    billingIssueAt: null,
    entitlementIdentifiers: [entitlementIdentifier],
    givesAccess: true,
    planInterval: "month",
    productIdentifier: "product",
    providerUpdatedAt: new Date(42),
    refundedAt: null,
    revokedAt: null,
    startsAt: new Date(0),
    willRenew: true,
  });
  // convert through the actual persistence mapping before comparison
  const stored = (entry) =>
    getSubscriptionValues(
      key.customerId,
      key.environment,
      key.providerProjectKey,
      entry
    );
  const first = row("Z", "active", "app_store", new Date(100));
  const second = row("a", "grace", "play_store");
  const changed = {
    ...first,
    providerUpdatedAt: new Date(43),
    givesAccess: false,
    entitlementIdentifiers: [],
  };
  assert.equal(
    getProjectionComparison([stored(first), stored(second)]),
    getProjectionComparison([stored(second), stored(changed)])
  );
  assert.notEqual(
    getProjectionComparison([stored(first), stored(second)]),
    getProjectionComparison([
      stored(second),
      stored({ ...changed, productIdentifier: "another" }),
    ])
  );
  assert.equal("é".localeCompare("e\u0301"), 0);
  const equivalent = [
    stored(row("é", "active", "app_store")),
    stored(row("e\u0301", "active", "app_store")),
  ];
  assert.notEqual(
    getProjectionComparison(equivalent),
    getProjectionComparison(equivalent.slice().reverse())
  );
  assert.throws(
    () =>
      getProjectionComparison([
        stored(row("x", "active", "app_store", new Date(8640000000000001))),
      ]),
    RangeError
  );
  // run the actual commit source with a closed model fixture and preserve source order
  async function project(subscriptions, now) {
    currentNow = now;
    old = [];
    next = [];
    projection = undefined;
    revisionCount = 0;
    assert.equal(
      await commitSupporterReconcile({
        ...key,
        generation: "2",
        leaseToken: "lease",
        subscriptions,
      }),
      true
    );
    assert.equal(revisionCount, 1);
    assert.equal(next.length, subscriptions.length);
    return {
      accessState: projection.accessState,
      activeUntil: projection.activeUntil?.getTime() ?? null,
      lifecycleState: projection.lifecycleState,
      primaryStore: projection.primaryStore,
      sourceCount: projection.sourceCount,
    };
  }
  assert.deepEqual(
    await project(
      [
        {
          ...row("missing", "grace", "app_store", new Date(900)),
          entitlementIdentifiers: [],
        },
        { ...row("denied", "grace", "app_store"), givesAccess: false },
        row("expiry", "grace", "app_store", new Date(100)),
        row("first", "cancelled-active", "play_store"),
        row("second", "billing-issue", "app_store", new Date(300)),
        row("third", "active", "rc_billing", new Date(200)),
      ],
      100
    ),
    {
      accessState: "active",
      activeUntil: 300,
      lifecycleState: "billing-issue",
      primaryStore: "play_store",
      sourceCount: 3,
    }
  );
  assert.deepEqual(
    await project(
      [
        row("x", "expired", "unknown", new Date(0)),
        row("y", "revoked", "play_store", new Date(0)),
      ],
      0
    ),
    {
      accessState: "inactive",
      activeUntil: null,
      lifecycleState: "revoked",
      primaryStore: null,
      sourceCount: 0,
    }
  );
  assert.deepEqual(await project([], 0), {
    accessState: "inactive",
    activeUntil: null,
    lifecycleState: "none",
    primaryStore: null,
    sourceCount: 0,
  });
  assert.deepEqual(await project([row("a", "active", "app_store")], 0), {
    accessState: "active",
    activeUntil: null,
    lifecycleState: "active",
    primaryStore: "app_store",
    sourceCount: 1,
  });
  console.log("Actual supporter reconcile projection: 8 source cases");
}
observe().catch((error) => {
  console.error(error);
  process.exitCode = 1;
});
