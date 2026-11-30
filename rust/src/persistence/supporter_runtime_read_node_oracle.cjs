"use strict";

const assert = require("node:assert/strict");
const fs = require("node:fs");
const path = require("node:path");
const { compileFunction } = require("node:vm");
const { DataTypes, Model, Sequelize, Op } = require("sequelize");
const ts = require("typescript");

const root = path.resolve(__dirname, "../../..");
const fixed = new Date("2026-11-25T12:00:00.000Z");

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

// Run the actual source declarations with real Sequelize query generation and no database.
async function observe() {
  const sequelize = new Sequelize("postgres://fake:fake@127.0.0.1:1/fake", {
    dialect: "postgres",
    logging: false,
  });
  const names = [
    "SupporterCustomer",
    "SupporterAuthorityPolicy",
    "FeatureFlagAllowlist",
    "SupporterEntitlement",
    "SupporterSubscription",
  ];
  const models = Object.fromEntries(
    names.map((name) => [name, actualModel(sequelize, name)])
  );
  const calls = [];
  const statements = new Map();
  const scope = (
    environment,
    providerProjectKey,
    runtimeAuthorized = true
  ) => ({
    environment,
    providerProjectKey,
    runtimeAuthorized,
  });
  const subject = "fixture-subject";
  const id = "00000000-0000-4000-8000-000000000007";
  const customer = {
    id,
    adsEnabled: true,
    runtimeProjectionGeneration: "9007199254740993",
  };
  let mapped = customer;
  let policies = [];
  let allowed = true;
  let enabled = false;
  let entitlements = [];
  let subscriptions = [];
  let failSubscriptions = false;
  // capture source Date sampling before its second policy read
  class SourceDate extends Date {
    constructor(...args) {
      if (!args.length) calls.push("clock");
      super(...(args.length ? args : [fixed.getTime()]));
    }
  }
  // capture installed SELECT text and return only synthetic rows
  sequelize.query = async (sql, options) => {
    assert.equal(options.transaction, undefined);
    const text = typeof sql === "string" ? sql : sql.query;
    assert.ok(text.startsWith("SELECT"));
    const name = names.find((name) => text.includes(`AS "${name}"`));
    assert.ok(name);
    calls.push(name);
    statements.set(name, text);
    if (name === "SupporterCustomer") return mapped;
    if (name === "SupporterAuthorityPolicy") return policies.shift();
    if (name === "FeatureFlagAllowlist") return allowed ? { subject } : null;
    if (name === "SupporterEntitlement") return entitlements;
    if (failSubscriptions) throw Error("subscription");
    return subscriptions;
  };
  const supporter = parse("server/lib/supporter.ts");
  const {
    getSupporterSummaryForSubject,
    loadRuntimeProjection,
    getRuntimeAuthority,
  } = compile(
    [
      "AUTHORITY_POLICY_ID",
      "SANDBOX_ALLOWLIST",
      "isEnabled",
      "parseAuthoritySet",
      "getRuntimeAuthority",
      "loadRuntimeProjection",
      "getSupporterSummaryForSubject",
    ]
      .map((name) => declaration(supporter, name))
      .concat("export { loadRuntimeProjection, getRuntimeAuthority };")
      .join("\n"),
    {
      ...models,
      Op,
      Date: SourceDate,
      SUPPORTER_ENTITLEMENT_IDENTIFIER: "ferry_fyi_supporter",
      process: {
        env: {
          get SUPPORTER_SANDBOX_RUNTIME_ENABLED() {
            calls.push("switch");
            return enabled ? " \uFEFFTrUE " : undefined;
          },
        },
      },
    }
  );
  // record missing policy and unmapped identity behavior
  mapped = null;
  policies = [null];
  assert.deepEqual(await getSupporterSummaryForSubject(subject), {
    active: false,
    activeUntil: null,
    adsEnabled: false,
    lifecycleState: "none",
    resolved: true,
    revision: "v1:0:1",
  });
  assert.deepEqual(calls.splice(0), [
    "SupporterCustomer",
    "SupporterAuthorityPolicy",
  ]);
  // strict serialized authority parsing retains duplicate and ordered production operands
  allowed = false;
  policies = [
    {
      generation: "9007199254740995",
      authoritySet: JSON.stringify([
        scope("sandbox", "sandbox"),
        scope("production", "first"),
        scope("production", "wrong", "true"),
        scope("invalid", "wrong"),
        null,
        scope("production", "first"),
      ]),
    },
  ];
  assert.deepEqual(await getRuntimeAuthority(subject), {
    generation: "9007199254740995",
    scopes: [
      { environment: "production", providerProjectKey: "first" },
      { environment: "production", providerProjectKey: "first" },
    ],
  });
  assert.deepEqual(calls.splice(0), [
    "SupporterAuthorityPolicy",
    "switch",
    "FeatureFlagAllowlist",
  ]);
  // independently sampled authority, first matching row, strict expiry, finite maximum
  mapped = customer;
  allowed = true;
  policies = [
    { generation: "9", authoritySet: [] },
    { generation: "10", authoritySet: [scope("sandbox", "admitted")] },
  ];
  entitlements = [
    { accessState: "active", activeUntil: fixed, lifecycleState: "expired" },
    { accessState: "active", activeUntil: null, lifecycleState: "grace" },
    {
      accessState: "active",
      activeUntil: new Date(fixed.getTime() + 500),
      lifecycleState: "active",
    },
    {
      accessState: "inactive",
      activeUntil: new Date(fixed.getTime() + 900),
      lifecycleState: "active",
    },
  ];
  const subscription = (
    currentPeriodEndsAt,
    lifecycleState,
    productIdentifier
  ) => ({
    currentPeriodEndsAt,
    lifecycleState,
    productIdentifier,
    planInterval: "month",
    store: "unknown",
    willRenew: true,
  });
  subscriptions = [
    subscription(fixed, "active", "expired"),
    subscription(null, "cancelled-active", "retained"),
    subscription(new Date(fixed.getTime() + 100), "billing-issue", "also"),
    subscription(null, "refunded", "inactive"),
  ];
  assert.deepEqual(await getSupporterSummaryForSubject(subject), {
    active: true,
    activeUntil: "2026-11-25T12:00:00.500Z",
    adsEnabled: true,
    lifecycleState: "grace",
    resolved: true,
    revision: "v1:9007199254740993:9",
  });
  assert.deepEqual(calls.splice(0), [
    "SupporterCustomer",
    "SupporterAuthorityPolicy",
    "switch",
    "FeatureFlagAllowlist",
    "clock",
    "SupporterAuthorityPolicy",
    "switch",
    "FeatureFlagAllowlist",
    "SupporterEntitlement",
    "SupporterSubscription",
  ]);
  // malformed legacy policy with switch enabled skips both scoped reads
  enabled = true;
  policies = [{ generation: "2", authoritySet: "invalid" }];
  assert.deepEqual(await loadRuntimeProjection(subject, customer), {
    authorityGeneration: "2",
    projection: {
      active: false,
      activeUntil: null,
      lifecycleState: "none",
      sources: [],
    },
  });
  assert.deepEqual(calls.splice(0), [
    "clock",
    "SupporterAuthorityPolicy",
    "switch",
  ]);
  // sources remain independent of entitlement access and preserve row order
  enabled = false;
  policies = [
    { generation: "3", authoritySet: [scope("production", "scope")] },
  ];
  entitlements = [
    { accessState: "inactive", activeUntil: null, lifecycleState: "refunded" },
    { accessState: "active", activeUntil: fixed, lifecycleState: "expired" },
  ];
  subscriptions = [
    subscription(null, "grace", "one"),
    subscription(new Date(fixed.getTime() + 100), "active", "two"),
    subscription(fixed, "active", "excluded"),
  ];
  const result = await loadRuntimeProjection(subject, customer);
  assert.equal(result.projection.active, false);
  assert.equal(result.projection.lifecycleState, "refunded");
  assert.equal(result.projection.activeUntil, null);
  assert.deepEqual(
    result.projection.sources.map((item) => item.productIdentifier),
    ["one", "two"]
  );
  assert.deepEqual(calls.splice(0), [
    "clock",
    "SupporterAuthorityPolicy",
    "switch",
    "FeatureFlagAllowlist",
    "SupporterEntitlement",
    "SupporterSubscription",
  ]);
  // the compact summary still propagates a subscription query failure
  policies = Array.from({ length: 2 }, () => ({
    generation: "3",
    authoritySet: [scope("production", "scope")],
  }));
  failSubscriptions = true;
  await assert.rejects(getSupporterSummaryForSubject(subject), /subscription/);
  // retain actual installed model statements for the single-scope fixture
  for (const name of names)
    console.log(`SUPPORTER_RUNTIME_SQL\t${name}\t${statements.get(name)}`);
  // observe the source OR group with both authorized environments
  failSubscriptions = false;
  policies = [
    {
      generation: "3",
      authoritySet: [
        scope("production", "scope"),
        scope("sandbox", "project'quoted"),
      ],
    },
  ];
  await loadRuntimeProjection(subject, customer);
  console.log(
    `SUPPORTER_RUNTIME_SQL\tSupporterSubscriptionMulti\t${statements.get("SupporterSubscription")}`
  );
  await sequelize.close();
  console.log("Actual supporter runtime read: 7 source cases");
}

observe().catch((error) => {
  console.error(error);
  process.exitCode = 1;
});
