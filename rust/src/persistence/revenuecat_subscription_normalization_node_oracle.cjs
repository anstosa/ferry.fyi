"use strict";

const assert = require("node:assert/strict");
const fs = require("node:fs");
const path = require("node:path");
const { compileFunction } = require("node:vm");
const ts = require("typescript");
const root = path.resolve(__dirname, "../../..");

// compile exact provider and shared object-guard declarations without imports or network
function actualSource(bindings) {
  const parse = (relative) => {
    const filename = path.join(root, relative);
    return ts.createSourceFile(
      filename,
      fs.readFileSync(filename, "utf8"),
      ts.ScriptTarget.ES2022,
      true
    );
  };
  const decl = (source, name) => {
    const nodes = source.statements.filter(
      (node) =>
        ts.isVariableStatement(node) &&
        node.declarationList.declarations.some(
          (declaration) => declaration.name.getText(source) === name
        )
    );
    assert.equal(nodes.length, 1, name);
    return nodes[0].getText(source);
  };
  const revenue = parse("server/lib/revenueCat.ts");
  const text = [
    decl(parse("shared/lib/objects.ts"), "isObject"),
    ...[
      "parseDate",
      "parseIdentifier",
      "normalizeStore",
      "normalizeInterval",
      "normalizeLifecycle",
      "getEntitlementIdentifiers",
      "getSubscriptionProduct",
      "normalizeSubscription",
    ].map((name) => decl(revenue, name)),
    "export {normalizeSubscription};",
  ].join("\n");
  const compiled = ts.transpileModule(text, {
    compilerOptions: {
      module: ts.ModuleKind.CommonJS,
      target: ts.ScriptTarget.ES2022,
    },
    reportDiagnostics: true,
  });
  assert.equal(compiled.diagnostics.length, 0);
  const exports = {};
  compileFunction(compiled.outputText, ["exports", ...Object.keys(bindings)])(
    exports,
    ...Object.values(bindings)
  );
  return exports.normalizeSubscription;
}

// exercise exact decoded provider normalization using actual JavaScript scalar operations
function observe() {
  const trace = [];
  const supporter = "ferry_fyi_supporter";
  class SourceDate extends Date {
    static parse(value) {
      trace.push(`date:${value}`);
      return Date.parse(value);
    }
  }
  const normalize = actualSource({
    Date: SourceDate,
    String: (value) => {
      const result = String(value);
      trace.push(`string:${result}`);
      return result;
    },
    SUPPORTER_ENTITLEMENT_IDENTIFIER: supporter,
  });
  const row = (extra) => ({
    id: "subscription",
    product_id: "provider-product",
    ...extra,
  });
  assert.equal(normalize([]), null);
  assert.equal(normalize(row({ id: "😀".repeat(257) })), null);
  assert.equal(normalize(row({ id: "" })), null);
  assert.deepEqual(trace, []);
  const product = {
    id: "provider-product",
    store_identifier: "supporter-year-month",
    subscription: { duration: null },
  };
  const result = normalize(
    row({
      entitlements: {
        items: [
          { lookup_key: "😀", products: { items: [product] } },
          { lookup_key: "\uE000" },
          { lookup_key: supporter },
          { lookup_key: supporter },
          { id: "excluded", state: null },
          { lookup_key: "", id: "not-fallback" },
        ],
      },
      gives_access: true,
      auto_renewal_status: "WILL_RENEW",
      status: "grace billing",
      store: "AppStore",
      duration: "p1m",
      ends_at: null,
      current_period_ends_at: "12345",
      updated_at: 12.9,
      starts_at: -12.9,
    })
  );
  assert.equal(result.productIdentifier, "supporter-year-month");
  assert.equal(result.planInterval, "year");
  assert.equal(result.lifecycleState, "grace");
  assert.equal(result.store, "app_store");
  assert.equal(result.givesAccess, true);
  assert.equal(result.willRenew, true);
  assert.deepEqual(result.entitlementIdentifiers, [supporter, "😀", "\uE000"]);
  assert.deepEqual(
    [
      result.activeUntil.getTime(),
      result.providerUpdatedAt.getTime(),
      result.startsAt.getTime(),
    ],
    [12345, 12, -12]
  );
  trace.length = 0;
  const billing = normalize(
    row({
      status: "PAST_DUE",
      updated_at: "2026-01-01T00:00:00.000Z",
      ends_at: false,
      current_period_ends_at: 100,
      starts_at: "invalid",
      auto_renewal_status: ["will_renew"],
      store: ["stripe"],
      duration: ["P1M"],
      gives_access: true,
    })
  );
  assert.equal(billing.lifecycleState, "billing-issue");
  assert.equal(billing.billingIssueAt.getTime(), 1767225600000);
  assert.equal(billing.providerUpdatedAt.getTime(), 1767225600000);
  assert.equal(billing.activeUntil, null);
  assert.equal(billing.startsAt, null);
  assert.equal(billing.planInterval, "month");
  assert.equal(billing.store, "rc_billing");
  assert.deepEqual(trace.splice(0), [
    "string:will_renew",
    "string:PAST_DUE",
    "date:2026-01-01T00:00:00.000Z",
    "string:P1M",
    "date:2026-01-01T00:00:00.000Z",
    "date:invalid",
    "string:stripe",
  ]);
  for (const [status, access, renew, expected] of [
    ["refund revoked", true, true, "revoked"],
    ["refund grace", true, true, "refunded"],
    ["grace billing", false, false, "grace"],
    ["expired", true, true, "active"],
    ["anything", true, false, "cancelled-active"],
    ["cancelled", false, false, "expired"],
    ["other", false, false, "unknown-inactive"],
  ]) {
    const value = normalize(
      row({
        status,
        gives_access: access,
        auto_renewal_status: renew ? "has_already_renewed" : "will_not_renew",
        updated_at: 99,
        ends_at: 8640000000000001,
      })
    );
    assert.equal(value.lifecycleState, expected);
    assert.equal(value.activeUntil, null);
    assert.equal(
      value.refundedAt?.getTime() ?? null,
      expected === "refunded" ? 99 : null
    );
    assert.equal(
      value.revokedAt?.getTime() ?? null,
      expected === "revoked" ? 99 : null
    );
  }
  assert.equal(normalize(row({ gives_access: "true" })).givesAccess, false);
  assert.throws(
    () => normalize(row({ status: { toString: null } })),
    TypeError
  );
  console.log("Actual RevenueCat subscription normalization: 14 source cases");
}
observe();
