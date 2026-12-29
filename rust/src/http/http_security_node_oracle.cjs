"use strict";

/* global __dirname, process, URL */

const assert = require("node:assert/strict");
const fs = require("node:fs");
const path = require("node:path");
const { compileFunction } = require("node:vm");
const ts = require("typescript");
const { compileHttpSecurity } = require("./http_security_source_node_oracle.cjs");

const root = path.resolve(__dirname, "../../..");

// read one current TypeScript unit without importing its runtime graph
function source(relative) {
  const filename = path.join(root, relative);
  return ts.createSourceFile(
    filename,
    fs.readFileSync(filename, "utf8"),
    ts.ScriptTarget.ES2022,
    true
  );
}

// select exactly one top-level variable declaration by source name
function declaration(input, name) {
  const matches = input.statements.filter(
    (node) =>
      ts.isVariableStatement(node) &&
      node.declarationList.declarations.some(
        (item) => item.name.getText(input) === name
      )
  );
  assert.equal(matches.length, 1, name);
  return matches[0].getText(input);
}

// compile only selected declarations against fixed global capabilities
function compile(text, bindings) {
  const result = ts.transpileModule(text, {
    compilerOptions: {
      module: ts.ModuleKind.CommonJS,
      target: ts.ScriptTarget.ES2022,
    },
    reportDiagnostics: true,
  });
  assert.equal(result.diagnostics?.length ?? 0, 0);
  const exports = {};
  compileFunction(result.outputText, ["exports", ...Object.keys(bindings)])(
    exports,
    ...Object.values(bindings)
  );
  return exports;
}

// retain the loopback trust boundary before the security middleware
function verifyInstalledOrder() {
  const server = fs.readFileSync(path.join(root, "server/server.ts"), "utf8");
  const needles = [
    'app.set("trust proxy", "loopback");',
    "app.use(createHttpTelemetryMiddleware());",
    "app.use(createHttpSecurityMiddleware());",
    "app.use(httpCachePolicy);",
  ];
  let cursor = -1;
  // reject missing or reordered owner tokens
  for (const needle of needles) {
    const next = server.indexOf(needle, cursor + 1);
    assert.notEqual(next, -1, needle);
    assert.ok(next > cursor, needle);
    cursor = next;
  }
}

// render absent and present-empty inputs without conflating them
function display(value) {
  if (value === undefined) {
    return "-";
  }
  return value === "" ? "<empty>" : value;
}

// execute one source middleware instance against a narrow header sink
function observe(security, fixture) {
  const headers = new Map();
  const request = {
    method: fixture.method ?? "GET",
    path: fixture.path ?? "/fixture",
    protocol: fixture.protocol,
    // expose only the forwarded protocol consumed by the source middleware
    get(name) {
      assert.equal(name, "x-forwarded-proto");
      return fixture.forwarded;
    },
  };
  const response = {
    // mirror the Express string and object setter forms
    set(nameOrValues, value) {
      if (typeof nameOrValues === "string") {
        headers.set(nameOrValues.toLowerCase(), String(value));
        return;
      }
      // retain every policy field without header-name normalization drift
      for (const [name, field] of Object.entries(nameOrValues)) {
        headers.set(name.toLowerCase(), String(field));
      }
    },
  };
  let nextCount = 0;
  security.createHttpSecurityMiddleware({
    environment: fixture.environment,
    reportUri: fixture.reportUri,
  })(request, response, () => {
    nextCount += 1;
  });
  assert.equal(nextCount, 1, fixture.id);
  return {
    environment: fixture.environment,
    forwarded: fixture.forwarded,
    headers,
    id: fixture.id,
    nextCount,
    normalized: security.asReportUri(fixture.reportUri),
    protocol: fixture.protocol,
    reportUri: fixture.reportUri,
  };
}

// emit exact configured inputs, URL projection and middleware fields
function row(observation) {
  // normalize absent headers for stable tab-separated output
  const field = (name) => observation.headers.get(name) ?? "-";
  return [
    observation.id,
    observation.environment,
    display(observation.reportUri),
    display(observation.normalized),
    observation.protocol,
    display(observation.forwarded),
    field("permissions-policy"),
    field("referrer-policy"),
    field("x-content-type-options"),
    field("content-security-policy"),
    field("content-security-policy-report-only"),
    field("x-frame-options"),
    field("strict-transport-security"),
    observation.nextCount,
  ].join("\t");
}

// build one production HTTP URI-projection fixture
function uriFixture(id, reportUri) {
  return {
    environment: "production",
    id,
    protocol: "http",
    reportUri,
  };
}

// verify the real document policy without altering the historical wire rows
function verifyPrivateDocuments(security) {
  const development = { environment: "development", protocol: "http" };
  const erase = observe(security, { ...development, path: "/ticket-email-erase" });
  assert.equal(erase.headers.get("x-frame-options"), "DENY");
  assert.equal(erase.headers.get("x-robots-tag"), "noindex, nofollow");
  const tickets = observe(security, { ...development, method: "HEAD", path: "/tickets" });
  assert.equal(tickets.headers.get("x-frame-options"), "DENY");
  assert.equal(tickets.headers.has("x-robots-tag"), false);
  const api = observe(security, { ...development, path: "/api/tickets" });
  assert.equal(api.headers.has("x-frame-options"), false);
  assert.equal(api.headers.has("x-robots-tag"), false);
}

// run transport, environment and WHATWG URL cases sequentially
function main() {
  verifyInstalledOrder();
  const security = compileHttpSecurity(source, declaration, compile);
  verifyPrivateDocuments(security);
  const fixtures = [
    {
      environment: "production",
      id: "production-http-base",
      protocol: "http",
    },
    {
      environment: "production",
      id: "production-effective-https",
      protocol: "https",
    },
    {
      environment: "production",
      forwarded: "https",
      id: "production-forwarded-https",
      protocol: "http",
    },
    {
      environment: "production",
      forwarded: "http",
      id: "production-forwarded-http-over-effective-https",
      protocol: "https",
    },
    {
      environment: "production",
      forwarded: "",
      id: "production-empty-forwarded-effective-https",
      protocol: "https",
    },
    {
      environment: "production",
      forwarded: "HTTPS",
      id: "production-forwarded-uppercase-not-https",
      protocol: "http",
    },
    {
      environment: "production",
      forwarded: "https, http",
      id: "production-forwarded-list-not-https",
      protocol: "http",
    },
    {
      environment: "development",
      id: "development-http-base",
      protocol: "http",
    },
    {
      environment: "test",
      id: "test-effective-https-no-hsts",
      protocol: "https",
    },
    uriFixture("production-valid-report-uri", "https://report.example/csp"),
    {
      environment: "development",
      id: "development-valid-report-uri",
      protocol: "http",
      reportUri: "https://report.example/csp",
    },
    {
      environment: "development",
      id: "development-invalid-report-uri",
      protocol: "http",
      reportUri: "http://report.example/csp",
    },
    uriFixture("production-invalid-relative", "/report"),
    uriFixture("production-invalid-http", "http://report.example/csp"),
    uriFixture(
      "production-invalid-credentials",
      "https://user:pass@report.example/csp"
    ),
    uriFixture(
      "production-invalid-query",
      "https://report.example/csp?key=value"
    ),
    uriFixture("production-invalid-hash", "https://report.example/csp#section"),
    uriFixture("production-empty-report-uri", ""),
    uriFixture("production-invalid-port", "https://report.example:bad/csp"),
    uriFixture(
      "normalize-authority-default-port-dot",
      "https://EXAMPLE.com:443/a/../b"
    ),
    uriFixture(
      "normalize-idn-and-path-escape",
      "https://BÜCHER.example/%7euser/space here"
    ),
    uriFixture(
      "normalize-percent-dot-segment",
      "https://report.example/%2e%2e/target"
    ),
    uriFixture("preserve-escaped-slash", "https://report.example/a%2Fb"),
    uriFixture("normalize-special-no-slashes", "https:report.example/path"),
    uriFixture("normalize-empty-userinfo", "https://@report.example/csp"),
    uriFixture("accept-bare-query-delimiter", "https://report.example/csp?"),
    uriFixture("accept-bare-hash-delimiter", "https://report.example/csp#"),
    uriFixture(
      "accept-bare-query-hash-delimiters",
      "https://report.example/csp?#"
    ),
  ];
  // execute every independent security fixture
  for (const fixture of fixtures) {
    process.stdout.write(`${row(observe(security, fixture))}\n`);
  }
}

main();
