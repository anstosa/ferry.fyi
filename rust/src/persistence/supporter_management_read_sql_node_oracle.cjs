"use strict";

const assert = require("node:assert/strict");
const fs = require("node:fs");
const path = require("node:path");
const { compileFunction } = require("node:vm");
const { DataTypes, Model, Op, Sequelize } = require("sequelize");
const ts = require("typescript");

const root = path.resolve(__dirname, "../../..");
const fixed = new Date("2026-11-25T12:00:00.000Z");
const subject = "fixture-subject";
const customerId = "00000000-0000-4000-8000-000000000007";

// Read one current TypeScript source without executing application imports.
function parse(relative) {
  const filename = path.join(root, relative);
  return ts.createSourceFile(
    filename,
    fs.readFileSync(filename, "utf8"),
    ts.ScriptTarget.ES2022,
    true
  );
}

// Extract one exact top-level declaration from the reviewed source owner.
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

// Transpile only selected declarations against closed inert bindings.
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

// Initialize the actual installed Sequelize model declaration on an inert instance.
function actualModel(sequelize, name) {
  const source = parse(`server/models/${name}.ts`);
  const initializers = source.statements.filter(
    (node) =>
      ts.isExpressionStatement(node) &&
      ts.isCallExpression(node.expression) &&
      node.expression.expression.getText(source) === `${name}.init`
  );
  assert.equal(initializers.length, 1, name);
  return compile(
    [declaration(source, name), initializers[0].getText(source)].join("\n"),
    { DataTypes, Model, db: sequelize }
  )[name];
}

// Observe the actual management source branches and complete installed SELECT statements.
async function observe() {
  const sequelize = new Sequelize("postgres://fake:fake@127.0.0.1:1/fake", {
    dialect: "postgres",
    logging: false,
  });
  const names = [
    "SupporterCustomer",
    "SupporterAuthorityPolicy",
    "FeatureFlagAllowlist",
    "SupporterSubscription",
  ];
  const models = Object.fromEntries(
    names.map((name) => [name, actualModel(sequelize, name)])
  );
  const statements = new Map();
  const trace = [];
  let customer = { id: customerId };
  let policy = null;
  let allowlisted = true;
  let subscriptions = [];
  let sandboxEnabled = false;

  // Replace only source-created Date values with one deterministic wall clock.
  class SourceDate extends Date {
    constructor(...args) {
      // Record only zero-argument source clock samples.
      if (args.length === 0) {
        trace.push("clock");
      }
      super(...(args.length === 0 ? [fixed.getTime()] : args));
    }
  }

  // Capture installed query generation while returning only inert synthetic rows.
  sequelize.query = async (sql) => {
    const text = typeof sql === "string" ? sql : sql.query;
    const name = names.find((candidate) => text.includes(`AS "${candidate}"`));
    assert.ok(name, text);
    trace.push(name);
    // Retain the first complete main-path statement for each actual model.
    if (!statements.has(name)) {
      statements.set(name, text);
    }
    // Return the currently scripted source row collection.
    if (name === "SupporterCustomer") {
      return customer;
    }
    // Return the singleton policy row or its missing result.
    if (name === "SupporterAuthorityPolicy") {
      return policy;
    }
    // Return the exact Boolean existence result for the allowlist lookup.
    if (name === "FeatureFlagAllowlist") {
      return allowlisted
        ? { name: "supporter-sandbox-authority", subject }
        : null;
    }
    return subscriptions;
  };

  const supporter = parse("server/lib/supporter.ts");
  const { createSupporterManagementLink } = compile(
    [
      "AUTHORITY_POLICY_ID",
      "SANDBOX_ALLOWLIST",
      "isEnabled",
      "parseAuthoritySet",
      "getRuntimeAuthority",
      "createSupporterManagementLink",
    ]
      .map((name) => declaration(supporter, name))
      .join("\n"),
    {
      ...models,
      Date: SourceDate,
      Op,
      admitManagementAction: async (id, ip) => {
        trace.push(`admit:${id}:${ip}`);
      },
      createRevenueCatManagementUrl: async (id) => {
        trace.push(`provider:${id}`);
        return `https://billing.example.invalid/${id}`;
      },
      process: {
        env: {
          get SUPPORTER_SANDBOX_RUNTIME_ENABLED() {
            trace.push("switch");
            return sandboxEnabled ? " \uFEFFTrUE " : undefined;
          },
        },
      },
    }
  );
  const scope = (
    environment,
    providerProjectKey,
    runtimeAuthorized = true
  ) => ({
    environment,
    providerProjectKey,
    runtimeAuthorized,
  });

  policy = {
    authoritySet: [
      scope("production", "scope-alpha"),
      scope("production", "excluded", false),
      scope("sandbox", "scope'quoted"),
    ],
    generation: "3",
  };
  subscriptions = [
    { currentPeriodEndsAt: fixed, providerSubscriptionId: "expired" },
    {
      currentPeriodEndsAt: new Date(fixed.getTime() + 1),
      providerSubscriptionId: "future",
    },
  ];
  assert.equal(
    await createSupporterManagementLink(subject, "127.0.0.1"),
    "https://billing.example.invalid/future"
  );
  process.stdout.write(
    `SUPPORTER_MANAGEMENT_READ_SOURCE\tmain\t${trace.join(",")}\n`
  );

  trace.length = 0;
  subscriptions = [
    { currentPeriodEndsAt: null, providerSubscriptionId: "null-period" },
  ];
  assert.equal(
    await createSupporterManagementLink(subject, "127.0.0.2"),
    "https://billing.example.invalid/null-period"
  );
  assert.ok(!trace.includes("clock"));
  process.stdout.write(
    `SUPPORTER_MANAGEMENT_READ_SOURCE\tnull-period\t${trace.join(",")}\n`
  );

  trace.length = 0;
  customer = null;
  await assert.rejects(
    createSupporterManagementLink(subject, "127.0.0.3"),
    /No Supporter billing customer exists/
  );
  assert.deepEqual(trace, ["SupporterCustomer"]);
  process.stdout.write(
    `SUPPORTER_MANAGEMENT_READ_SOURCE\tmissing-customer\t${trace.join(",")}\n`
  );

  trace.length = 0;
  customer = { id: customerId };
  policy = null;
  await assert.rejects(
    createSupporterManagementLink(subject, "127.0.0.4"),
    /Supporter runtime authority is unavailable/
  );
  assert.deepEqual(trace, ["SupporterCustomer", "SupporterAuthorityPolicy"]);
  process.stdout.write(
    `SUPPORTER_MANAGEMENT_READ_SOURCE\tmissing-policy\t${trace.join(",")}\n`
  );

  trace.length = 0;
  policy = { authoritySet: "{", generation: "4" };
  await assert.rejects(
    createSupporterManagementLink(subject, "127.0.0.5"),
    /Supporter runtime authority is unavailable/
  );
  assert.deepEqual(trace, [
    "SupporterCustomer",
    "SupporterAuthorityPolicy",
    "switch",
    "FeatureFlagAllowlist",
  ]);
  process.stdout.write(
    `SUPPORTER_MANAGEMENT_READ_SOURCE\tmalformed-policy\t${trace.join(",")}\n`
  );

  trace.length = 0;
  sandboxEnabled = true;
  policy = {
    authoritySet: [scope("sandbox", "scope'quoted")],
    generation: "5",
  };
  subscriptions = [
    { currentPeriodEndsAt: null, providerSubscriptionId: "sandbox-null" },
  ];
  assert.equal(
    await createSupporterManagementLink(subject, "127.0.0.6"),
    "https://billing.example.invalid/sandbox-null"
  );
  assert.ok(!trace.includes("FeatureFlagAllowlist"));
  process.stdout.write(
    `SUPPORTER_MANAGEMENT_READ_SOURCE\tswitch-short-circuit\t${trace.join(",")}\n`
  );

  const labels = [
    ["customer", "SupporterCustomer"],
    ["policy", "SupporterAuthorityPolicy"],
    ["allowlist", "FeatureFlagAllowlist"],
    ["subscriptions", "SupporterSubscription"],
  ];
  // Emit all installed statements after every source branch has been checked.
  for (const [label, name] of labels) {
    process.stdout.write(
      `SUPPORTER_MANAGEMENT_READ_SQL\t${label}\t${statements.get(name)}\n`
    );
  }
  await sequelize.close();
}

observe().catch((error) => {
  console.error(error);
  process.exitCode = 1;
});
