"use strict";

const assert = require("node:assert/strict");
const fs = require("node:fs");
const path = require("node:path");
const { compileFunction } = require("node:vm");
const { DataTypes, Model, Sequelize, Op } = require("sequelize");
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

// Execute the real source status read around the held customer transaction receipt.
async function observe() {
  const sequelize = new Sequelize("postgres://fake:fake@127.0.0.1:1/fake", {
    dialect: "postgres",
    logging: false,
  });
  const names = [
    "SupporterAuthorityPolicy",
    "FeatureFlagAllowlist",
    "SupporterEntitlement",
    "SupporterSubscription",
    "LeaderboardProfile",
  ];
  const models = Object.fromEntries(
    names.map((name) => [name, actualModel(sequelize, name)])
  );
  const calls = [];
  const subject = "fixture-subject";
  const id = "00000000-0000-4000-8000-000000000007";
  const customer = {
    id,
    adsEnabled: true,
    runtimeProjectionGeneration: "9007199254740993",
  };
  let active = false;
  let denied = false;
  let profileFailure = false;
  let last = { lastReconciledAt: new Date(100), lastVerifiedAt: new Date(200) };
  let profile = {
    supporterBadgePreferenceSet: true,
    supporterBadgeVisible: true,
  };
  const statements = new Map();
  class SourceDate extends Date {
    // capture the source projection clock only
    constructor(...args) {
      if (!args.length) calls.push("clock");
      super(...(args.length ? args : [0]));
    }
  }
  // execute only installed query construction; no driver or provider is contacted
  sequelize.query = async (sql, options) => {
    assert.equal(options.transaction, undefined);
    const text = typeof sql === "string" ? sql : sql.query;
    const name = names.find((name) => text.includes(`AS "${name}"`));
    assert.ok(name);
    if (name === "SupporterAuthorityPolicy") {
      calls.push("policy");
      return active
        ? {
            generation: "9007199254740995",
            authoritySet: [
              {
                environment: "production",
                providerProjectKey: "test",
                runtimeAuthorized: true,
              },
            ],
          }
        : null;
    }
    if (name === "SupporterEntitlement") {
      if (text.includes("ORDER BY")) {
        calls.push("last");
        statements.set("last", text);
        return last;
      }
      calls.push("entitlements");
      return [
        {
          accessState: "active",
          activeUntil: new Date(1000),
          lifecycleState: "active",
        },
      ];
    }
    if (name === "SupporterSubscription") {
      calls.push("subscriptions");
      return [];
    }
    if (name === "LeaderboardProfile") {
      calls.push("profile");
      statements.set("profile", text);
      if (profileFailure) throw Error("profile");
      return profile;
    }
    assert.fail("unexpected status query");
  };
  const supporter = parse("server/lib/supporter.ts");
  const { getSupporterStatus } = compile(
    [
      "AUTHORITY_POLICY_ID",
      "SANDBOX_ALLOWLIST",
      "isEnabled",
      "parseAuthoritySet",
      "getRuntimeAuthority",
      "loadRuntimeProjection",
      "getSupporterStatus",
    ]
      .map((name) => declaration(supporter, name))
      .join("\n"),
    {
      ...models,
      Op,
      Date: SourceDate,
      SUPPORTER_ENTITLEMENT_IDENTIFIER: "ferry_fyi_supporter",
      getOrCreateSupporterCustomer: async (observedSubject, issued) => {
        assert.equal(observedSubject, subject);
        assert.equal(issued, 1.5);
        calls.push("admit");
        if (denied) throw Error("unauthorized");
        return customer;
      },
      process: {
        env: new Proxy(
          {},
          {
            get(_, name) {
              calls.push(name);
              if (name === "SUPPORTER_SANDBOX_RUNTIME_ENABLED") return "true";
              if (name === "SUPPORTER_ANDROID_CHECKOUT_ENABLED")
                return " \uFEFFTrUE ";
              if (name === "SUPPORTER_IOS_CHECKOUT_ENABLED") return "false";
              return undefined;
            },
          }
        ),
      },
    }
  );
  // status reads verification independently of an empty authority scope
  const missing = await getSupporterStatus(subject, 1.5);
  assert.deepEqual(missing, {
    active: false,
    activeUntil: null,
    adsEnabled: true,
    appUserId: id,
    checkoutAvailability: { android: true, ios: false, web: false },
    degradedCode: null,
    lastReconciledAt: "1970-01-01T00:00:00.100Z",
    lastVerifiedAt: "1970-01-01T00:00:00.200Z",
    lifecycleState: "none",
    resolved: true,
    revision: "v1:9007199254740993:1",
    sources: [],
    supporterBadgeVisible: true,
  });
  const switches = [
    "SUPPORTER_ANDROID_CHECKOUT_ENABLED",
    "SUPPORTER_IOS_CHECKOUT_ENABLED",
    "SUPPORTER_WEB_CHECKOUT_ENABLED",
  ];
  assert.deepEqual(calls.splice(0), [
    "admit",
    "clock",
    "policy",
    "last",
    "profile",
    ...switches,
  ]);
  // unconfigured badge follows active projection and uses projection authority generation
  active = true;
  profile = {
    supporterBadgePreferenceSet: false,
    supporterBadgeVisible: false,
  };
  last = null;
  const current = await getSupporterStatus(subject, 1.5);
  assert.equal(current.active, true);
  assert.equal(current.supporterBadgeVisible, true);
  assert.equal(current.activeUntil, "1970-01-01T00:00:01.000Z");
  assert.equal(current.revision, "v1:9007199254740993:9007199254740995");
  assert.deepEqual(calls.splice(0), [
    "admit",
    "clock",
    "policy",
    "SUPPORTER_SANDBOX_RUNTIME_ENABLED",
    "entitlements",
    "subscriptions",
    "last",
    "profile",
    ...switches,
  ]);
  // source rejection stops before later reads
  denied = true;
  await assert.rejects(getSupporterStatus(subject, 1.5), /unauthorized/);
  assert.deepEqual(calls.splice(0), ["admit"]);
  denied = false;
  active = false;
  profileFailure = true;
  await assert.rejects(getSupporterStatus(subject, 1.5), /profile/);
  assert.deepEqual(calls.splice(0), [
    "admit",
    "clock",
    "policy",
    "last",
    "profile",
  ]);
  // emit both actual prepared-read source statements
  for (const name of ["last", "profile"]) {
    console.log(`SUPPORTER_STATUS_SQL\t${name}\t${statements.get(name)}`);
  }
  await sequelize.close();
  console.log("Actual supporter status read: 4 source cases");
}

observe().catch((error) => {
  console.error(error);
  process.exitCode = 1;
});
