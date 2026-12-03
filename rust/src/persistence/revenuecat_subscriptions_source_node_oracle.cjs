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
      "getRequiredEnvironmentValue",
      "REVENUECAT_API_ORIGIN",
      "REVENUECAT_PAGE_LIMIT",
      "REVENUECAT_REQUEST_TIMEOUT_MS",
      "parseUrl",
      "getNextPageCursor",
      "revenueCatRequest",
      "listRevenueCatSubscriptions",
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
  return exports.listRevenueCatSubscriptions;
}

// Exercise the actual list/request source with synthetic configuration and held HTTP responses.
async function observe() {
  const traces = [];
  const urls = [];
  let project = " \uFEFFproject /é! ";
  let secrets = [];
  let responses = [];
  let repeated = false;
  const subscription = (id) => ({
    id,
    product_id: "monthly",
    gives_access: true,
    auto_renewal_status: "will_renew",
  });
  const page = (id, next_page) => ({ items: [subscription(id)], next_page });
  const source = actualSource({
    process: {
      env: new Proxy(
        {},
        {
          get(_, key) {
            if (key === "REVENUECAT_PROJECT_ID") {
              traces.push("project");
              return project;
            }
            assert.equal(key, "REVENUECAT_V2_SECRET_API_KEY");
            traces.push("secret");
            return secrets.length ? secrets.shift() : " synthetic-fixture ";
          },
        }
      ),
    },
    AbortSignal: {
      timeout(value) {
        assert.equal(value, 10000);
        return "held-signal";
      },
    },
    fetch: async (url, options) => {
      assert.ok(url.startsWith("https://api.revenuecat.com/"));
      assert.equal(options.method, undefined);
      assert.equal(options.headers.Accept, "application/json");
      assert.ok(options.headers.Authorization.startsWith("Bearer "));
      assert.equal(options.headers["Content-Type"], undefined);
      assert.equal(options.signal, "held-signal");
      traces.push("fetch");
      urls.push(url);
      const [status, value] = repeated
        ? [200, page("repeat", { starting_after: "same" })]
        : responses.shift();
      return {
        status,
        ok: status >= 200 && status < 300,
        json: async () => {
          traces.push("json");
          if (value instanceof Error) throw value;
          return value;
        },
      };
    },
    SUPPORTER_ENTITLEMENT_IDENTIFIER: "ferry_fyi_supporter",
  });
  responses = [
    [200, page("first", { starting_after: "cursor /é!~" })],
    [
      200,
      page("first", "https://fixture.invalid/path?starting_after=from+url"),
    ],
    [200, page("last", null)],
  ];
  const rows = await source("customer /é!", "sandbox");
  assert.deepEqual(
    rows.map((row) => row.id),
    ["first", "first", "last"]
  );
  assert.deepEqual(traces.splice(0), [
    "project",
    "secret",
    "fetch",
    "json",
    "secret",
    "fetch",
    "json",
    "secret",
    "fetch",
    "json",
  ]);
  for (const url of urls.splice(0)) console.log(`REVENUECAT_LIST_URL\t${url}`);
  // a later 404 or falsy JSON discards all previously accumulated rows
  for (const [status, value, count] of [
    [404, Error("unused"), 1],
    [200, false, 2],
  ]) {
    responses = [
      [200, page("first", { starting_after: "next" })],
      [status, value],
    ];
    assert.deepEqual(await source("customer", "production"), []);
    assert.equal(traces.filter((value) => value === "json").length, count);
    traces.length = 0;
    urls.length = 0;
  }
  // missing project or later secret stops before starting another request
  project = " \uFEFF ";
  await assert.rejects(
    source("customer", "production"),
    /Missing REVENUECAT_PROJECT_ID/
  );
  assert.deepEqual(traces.splice(0), ["project"]);
  project = "project";
  secrets = ["first", undefined];
  responses = [[200, page("first", { starting_after: "next" })]];
  await assert.rejects(
    source("customer", "production"),
    /Missing REVENUECAT_V2_SECRET_API_KEY/
  );
  assert.equal(urls.length, 1);
  urls.length = 0;
  traces.length = 0;
  responses = [[503, Error("unused")]];
  await assert.rejects(
    source("customer", "production"),
    (error) => error.status === 503
  );
  assert.equal(traces.includes("json"), false);
  traces.length = 0;
  urls.length = 0;
  responses = [[200, Error("json")]];
  await assert.rejects(source("customer", "production"), /json/);
  traces.length = 0;
  urls.length = 0;
  // repeated cursor is not a deduplication or early-stop authority
  repeated = true;
  assert.equal((await source("customer", "production")).length, 100);
  assert.equal(urls.length, 100);
  assert.ok(urls.slice(1).every((url) => url.endsWith("&starting_after=same")));
  repeated = false;
  urls.length = 0;
  traces.length = 0;
  // invalid/oversized cursor values terminate the current page without loss
  for (const cursor of [
    { starting_after: "" },
    { starting_after: "😀".repeat(257) },
    [],
  ]) {
    responses = [[200, page("first", cursor)]];
    assert.equal((await source("customer", "production")).length, 1);
    assert.equal(urls.length, 1);
    urls.length = 0;
    traces.length = 0;
  }
  console.log("Actual RevenueCat subscription list: 11 source cases");
}
observe().catch((error) => {
  console.error(error);
  process.exitCode = 1;
});
