"use strict";

/* global Buffer, __dirname, process */

const assert = require("node:assert/strict");
const fs = require("node:fs");
const path = require("node:path");
const { EventEmitter } = require("node:events");
const { createRequire } = require("node:module");
const { compileFunction } = require("node:vm");
const express = require("express");
const ts = require("typescript");

const root = path.resolve(__dirname, "../../..");
const expressRequire = createRequire(require.resolve("express"));
const finalhandler = expressRequire("finalhandler");

assert.equal(expressRequire("./package.json").version, "5.3.0");
assert.equal(expressRequire("finalhandler/package.json").version, "2.1.1");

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

// compile only selected declarations against inert fixture capabilities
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

// retain the current outer mount order that gives these rows meaning
function verifyInstalledOrder() {
  const server = fs.readFileSync(path.join(root, "server/server.ts"), "utf8");
  const needles = [
    "app.use(createHttpSecurityMiddleware());",
    "app.use(httpCachePolicy);",
    "app.use(createLegacyAdReportRedirectRouter());",
    'app.use("/ad-reports", createAdReportRouter());',
    'app.use("/api/supporter/revenuecat/webhook", revenueCatWebhookRouter);',
  ];
  let cursor = -1;
  // enforce the complete selected middleware sequence
  for (const needle of needles) {
    const next = server.indexOf(needle, cursor + 1);
    assert.notEqual(next, -1, needle);
    assert.ok(next > cursor, needle);
    cursor = next;
  }
}

// fail if automatic OPTIONS enters any registered limiter middleware
function fixtureRateLimit(options) {
  const expected = {
    "ad-report-access": [30, 60_000, false],
    "revenuecat-webhook": [120, 60_000, true],
  };
  assert.deepEqual(
    [options.limit, options.windowMs, typeof options.handler === "function"],
    expected[options.identifier],
    options.identifier
  );
  assert.equal(options.legacyHeaders, false);
  assert.equal(options.standardHeaders, "draft-8");
  // expose any incorrect method dispatch as a hard failure
  return (request) => {
    request.fixtureTrace.push(`rate:${options.identifier}`);
    throw new Error("OPTIONS reached a route limiter");
  };
}

// wrap installed parser factories while rejecting parser execution
function fixtureExpress(parserBuilds) {
  return Object.assign({}, express, {
    Router: express.Router,
    // construct the installed JSON parser with the source options
    json(options) {
      assert.deepEqual(options, { limit: "4kb" });
      parserBuilds.push("json:4kb");
      const parser = express.json(options);
      return (request, response, next) => {
        request.fixtureTrace.push("json");
        parser(request, response, next);
      };
    },
    // construct the installed raw parser with the source options
    raw(options) {
      assert.deepEqual(options, {
        limit: "256kb",
        type: "application/json",
      });
      parserBuilds.push("raw:256kb:application/json");
      const parser = express.raw(options);
      return (request, response, next) => {
        request.fixtureTrace.push("raw");
        parser(request, response, next);
      };
    },
  });
}

// reject any provider or persistence capability selected after routing
function unexpected(name) {
  return () => {
    throw new Error(`OPTIONS reached ${name}`);
  };
}

// pin exact route registrations before mounting the source-built routers
function assertRegistration(legacy, reports, webhook) {
  const routes = (router) =>
    router.stack
      .filter((layer) => layer.route)
      .map((layer) => [layer.route.path, Object.keys(layer.route.methods)]);
  assert.deepEqual(routes(legacy), [
    ["/", ["get"]],
    ["/legacy-ad-report-redirect.js", ["get"]],
  ]);
  assert.deepEqual(routes(reports), [
    ["/", ["get"]],
    ["/report.css", ["get"]],
    ["/report.js", ["get"]],
    ["/report-data", ["post"]],
    ["/report-export", ["post"]],
  ]);
  assert.deepEqual(routes(webhook), [
    ["/production", ["post"]],
    ["/sandbox", ["post"]],
  ]);
}

// build the actual source routers with inert downstream capabilities
function application() {
  const reports = source("server/controllers/static/adReports.ts");
  const webhook = source("server/controllers/revenueCatWebhook.ts");
  const security = source("server/lib/httpSecurity.ts");
  const cache = source("server/lib/httpCachePolicy.ts");
  const parserBuilds = [];
  const selectedExpress = fixtureExpress(parserBuilds);
  const reportExports = compile(
    [
      "LEGACY_REPORT_HOST",
      "applyReportHeaders",
      "createLegacyAdReportRedirectRouter",
      "createAdReportRouter",
    ]
      .map((name) => declaration(reports, name))
      .join("\n"),
    {
      campaignReportCsv: unexpected("CSV serialization"),
      express: selectedExpress,
      getSharedAdCampaignReport: unexpected("report lookup"),
      isObject: unexpected("body validation"),
      rateLimit: fixtureRateLimit,
    }
  );
  const webhookExports = compile(
    `${declaration(webhook, "handleWebhook")}\n` +
      `${declaration(webhook, "createRevenueCatWebhookRouter")}`,
    {
      MINUTE: 60_000,
      Router: express.Router,
      express: selectedExpress,
      hashRevenueCatWebhookBody: unexpected("webhook hashing"),
      ingestRevenueCatWebhook: unexpected("webhook storage"),
      logger: { error: unexpected("webhook logging") },
      parseRevenueCatWebhook: unexpected("webhook parsing"),
      processRevenueCatWebhookEvent: unexpected("webhook processing"),
      rateLimit: fixtureRateLimit,
      verifyRevenueCatWebhook: unexpected("webhook authentication"),
    }
  );
  const securityExports = compile(
    ["asReportUri", "buildCspReportOnlyPolicy", "createHttpSecurityMiddleware"]
      .map((name) => declaration(security, name))
      .join("\n"),
    { process: { env: Object.freeze({}) } }
  );
  const cacheExports = compile(
    [
      "DISCOVERY_CACHE_CONTROL",
      "NO_STORE_CACHE_CONTROL",
      "DISCOVERY_PATHS",
      "classifyHttpCache",
      "httpCachePolicy",
    ]
      .map((name) => declaration(cache, name))
      .join("\n"),
    {}
  );
  const legacy = reportExports.createLegacyAdReportRedirectRouter();
  const modern = reportExports.createAdReportRouter();
  const revenueCat = webhookExports.createRevenueCatWebhookRouter();
  assert.deepEqual(parserBuilds, ["json:4kb", "raw:256kb:application/json"]);
  assertRegistration(legacy, modern, revenueCat);
  const app = express();
  app.disable("x-powered-by");
  app.set("etag", "strong");
  app.use(
    securityExports.createHttpSecurityMiddleware({ environment: "production" })
  );
  app.use(cacheExports.httpCachePolicy);
  app.use(legacy);
  app.use("/ad-reports", modern);
  app.use("/api/supporter/revenuecat/webhook", revenueCat);
  return app;
}

// execute one complete virtual OPTIONS request without a listener
function observe(app, fixture) {
  return new Promise((resolve, reject) => {
    const trace = [];
    const socket = Object.assign(new EventEmitter(), {
      encrypted: true,
      remoteAddress: "127.0.0.1",
      // reject any attempted transport teardown
      destroy() {
        reject(new Error("fixture unexpectedly destroyed its virtual socket"));
      },
    });
    const request = Object.assign(Object.create(express.request), {
      app,
      complete: true,
      connection: socket,
      fixtureTrace: trace,
      headers: { host: fixture.host },
      httpVersionMajor: 1,
      method: "OPTIONS",
      originalUrl: fixture.target,
      readable: false,
      socket,
      url: fixture.target,
      // reject unread-body handling because OPTIONS has no body
      resume() {
        reject(new Error("fixture unexpectedly resumed an OPTIONS body"));
      },
      // reject parser-style stream detachment
      unpipe() {
        reject(new Error("fixture unexpectedly unpiped an OPTIONS body"));
      },
    });
    const headers = new Map();
    const response = Object.assign(Object.create(express.response), {
      app,
      req: request,
      statusCode: 200,
      // expose case-insensitive fields to Express and finalhandler
      getHeader(name) {
        return headers.get(name.toLowerCase());
      },
      // expose the complete field set to Express helpers
      getHeaders() {
        return Object.fromEntries(headers);
      },
      // allow finalhandler to clear representation metadata
      removeHeader(name) {
        headers.delete(name.toLowerCase());
      },
      // retain only stable wire values
      setHeader(name, value) {
        headers.set(name.toLowerCase(), String(value));
      },
      // settle the single in-memory response
      end(value, encoding) {
        resolve({
          body:
            value === undefined
              ? Buffer.alloc(0)
              : Buffer.from(value, encoding),
          headers,
          id: fixture.id,
          status: this.statusCode,
          trace,
        });
      },
    });
    request.res = response;
    app.handle(
      request,
      response,
      finalhandler(request, response, {
        env: "production",
        // suppress expected unmatched-route diagnostics
        onerror() {},
      })
    );
  });
}

// emit exact routing fields for the Rust OPTIONS comparison
function row(observation) {
  // normalize absent fields for stable tab-separated output
  const field = (name) => observation.headers.get(name) ?? "-";
  return [
    observation.id,
    observation.status,
    field("allow"),
    observation.body.toString("hex") || "-",
    field("content-type"),
    field("content-length"),
    field("x-content-type-options"),
    field("etag"),
    field("access-control-allow-origin"),
    field("x-robots-tag"),
    field("cache-control"),
    field("cdn-cache-control"),
    field("surrogate-control"),
    field("strict-transport-security"),
  ].join("\t");
}

// run method, path, host and alias boundaries sequentially
async function main() {
  verifyInstalledOrder();
  const app = application();
  const ferry = "ferry.fyi";
  const legacy = "REPORTS.SANTOSA.FAMILY:443";
  const fixtures = [
    { host: legacy, id: "legacy-root", target: "/" },
    {
      host: legacy,
      id: "legacy-script-case-query-slash",
      target: "/LEGACY-AD-REPORT-REDIRECT.JS/?fixture=1",
    },
    { host: legacy, id: "legacy-root-double-slash", target: "//" },
    { host: ferry, id: "legacy-root-wrong-host", target: "/" },
    { host: legacy, id: "legacy-unmatched", target: "/private-missing" },
    { host: ferry, id: "modern-root-single-slash", target: "/ad-reports" },
    {
      host: ferry,
      id: "modern-root-case-query-slash",
      target: "/AD-REPORTS/?fixture=1",
    },
    { host: ferry, id: "modern-css", target: "/ad-reports/report.css" },
    {
      host: ferry,
      id: "modern-script-case-slash",
      target: "/AD-REPORTS/REPORT.JS/",
    },
    {
      host: ferry,
      id: "modern-data-case-query-slash",
      target: "/AD-REPORTS/REPORT-DATA/?fixture=1",
    },
    {
      host: legacy,
      id: "modern-export-legacy-host",
      target: "/ad-reports/report-export",
    },
    { host: ferry, id: "modern-double-slash", target: "/ad-reports//" },
    { host: ferry, id: "modern-triple-slash", target: "/ad-reports///" },
    { host: ferry, id: "modern-unmatched", target: "/ad-reports/missing" },
    {
      host: ferry,
      id: "webhook-production",
      target: "/api/supporter/revenuecat/webhook/production",
    },
    {
      host: ferry,
      id: "webhook-sandbox-case-query-slash",
      target: "/API/SUPPORTER/REVENUECAT/WEBHOOK/SANDBOX/?fixture=1",
    },
    {
      host: ferry,
      id: "webhook-base-single-slash",
      target: "/api/supporter/revenuecat/webhook/",
    },
    {
      host: ferry,
      id: "webhook-production-double-slash",
      target: "/api/supporter/revenuecat/webhook/production//",
    },
    {
      host: ferry,
      id: "webhook-unmatched-environment",
      target: "/api/supporter/revenuecat/webhook/staging",
    },
    { host: ferry, id: "outer-unmatched", target: "/not-registered" },
  ];
  // execute every independent routing fixture
  for (const fixture of fixtures) {
    const observation = await observe(app, fixture);
    assert.deepEqual(observation.trace, [], fixture.id);
    process.stdout.write(`${row(observation)}\n`);
  }
}

// expose one deterministic failure rather than a partial receipt
main().catch((error) => {
  process.stderr.write(`${error.stack ?? error}\n`);
  process.exitCode = 1;
});
