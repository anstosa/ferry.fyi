"use strict";

/* global Buffer, __dirname, process */

const assert = require("node:assert/strict");
const fs = require("node:fs");
const path = require("node:path");
const { EventEmitter } = require("node:events");
const { createRequire } = require("node:module");
const { Readable } = require("node:stream");
const { compileFunction } = require("node:vm");
const express = require("express");
const ts = require("typescript");

const root = path.resolve(__dirname, "../../..");
const expressRequire = createRequire(require.resolve("express"));
const finalhandler = expressRequire("finalhandler");
const rateLimitValue = '"ad-report-access"; r=29; t=60';
const ratePolicyValue = '"ad-report-access"; q=30; w=60; pk=:fixture:';
const rawCanaries = [
  "private-parser-canary",
  "private-report-canary",
  "Ad campaign not found",
];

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

// require the current private mount and its fixed campaign error source
function verifyInstalledOrder() {
  const server = fs.readFileSync(path.join(root, "server/server.ts"), "utf8");
  const reports = fs.readFileSync(
    path.join(root, "server/controllers/static/adReports.ts"),
    "utf8"
  );
  const campaigns = fs.readFileSync(
    path.join(root, "server/lib/admin/adCampaigns.ts"),
    "utf8"
  );
  // assert one ordered source sequence
  const ordered = (input, needles) => {
    let cursor = -1;
    // retain the production middleware and route order
    for (const needle of needles) {
      const next = input.indexOf(needle, cursor + 1);
      assert.notEqual(next, -1, needle);
      assert.ok(next > cursor, needle);
      cursor = next;
    }
  };
  ordered(server, [
    "app.use(createHttpSecurityMiddleware());",
    "app.use(httpCachePolicy);",
    'app.use("/ad-reports", createAdReportRouter());',
  ]);
  ordered(reports, [
    'identifier: "ad-report-access"',
    'const json = express.json({ limit: "4kb" });',
    'router.post("/report-data", json, limiter',
    "applyReportHeaders(response);",
    "await getSharedAdCampaignReport(request.body.token)",
  ]);
  const fixedError =
    'throw Object.assign(new Error("Ad campaign not found"), { status: 404 });';
  const errorOffset = campaigns.indexOf(fixedError);
  assert.notEqual(errorOffset, -1, fixedError);
  assert.equal(campaigns.slice(0, errorOffset).split("\n").length, 202);
}

// execute the route's exact limiter options with a deterministic admitted hit
function fixtureRateLimit(options) {
  assert.equal(options.identifier, "ad-report-access");
  assert.equal(options.legacyHeaders, false);
  assert.equal(options.limit, 30);
  assert.equal(options.standardHeaders, "draft-8");
  assert.equal(options.windowMs, 60_000);
  // admit one deterministic fixture
  return (request, response, next) => {
    request.fixtureTrace.push("limiter");
    response.set("RateLimit", rateLimitValue);
    response.set("RateLimit-Policy", ratePolicyValue);
    next();
  };
}

// build actual source policies with only inert campaign persistence adapters
function application(trace) {
  const reports = source("server/controllers/static/adReports.ts");
  const campaigns = source("server/lib/admin/adCampaigns.ts");
  const security = source("server/lib/httpSecurity.ts");
  const cache = source("server/lib/httpCachePolicy.ts");
  const objects = source("shared/lib/objects.ts");
  const objectExports = compile(
    `${declaration(objects, "isObject")}\nexports.isObject = isObject;`,
    {}
  );
  const campaignExports = compile(
    ["REPORT_PREFIX", "getAdCampaignReport", "getSharedAdCampaignReport"]
      .map((name) => declaration(campaigns, name))
      .join("\n"),
    {
      AdCampaign: {
        // force the actual source's fixed status-bearing not-found error
        async findByPk(campaignId) {
          trace.push("campaign");
          assert.equal(campaignId, "private-report-canary");
          return null;
        },
      },
      AdReportShare: {
        // admit one inert share without touching storage
        async findOne(query) {
          trace.push("share");
          assert.deepEqual(query, {
            attributes: ["campaignId"],
            where: { revokedAt: null, tokenHash: "fixture-token-hash" },
          });
          return { campaignId: "private-report-canary" };
        },
      },
      // replace secret hashing with a fixed comparison
      hashSecret(token) {
        trace.push("hash");
        assert.equal(token, "adr_private-report-canary");
        return "fixture-token-hash";
      },
    }
  );
  const reportExports = compile(
    `${declaration(reports, "applyReportHeaders")}\n` +
      `${declaration(reports, "createAdReportRouter")}`,
    {
      express,
      getSharedAdCampaignReport: campaignExports.getSharedAdCampaignReport,
      isObject: objectExports.isObject,
      rateLimit: fixtureRateLimit,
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
  const app = express();
  app.disable("x-powered-by");
  app.set("etag", "strong");
  app.use(
    securityExports.createHttpSecurityMiddleware({
      environment: "production",
    })
  );
  app.use(cacheExports.httpCachePolicy);
  app.use("/ad-reports", reportExports.createAdReportRouter());
  return app;
}

// execute one complete request without a listener or network socket
function observe(fixture) {
  // settle from the installed asynchronous middleware chain
  return new Promise((resolve, reject) => {
    const trace = [];
    const app = application(trace);
    const request = Readable.from([fixture.body]);
    Object.setPrototypeOf(request, express.request);
    const socket = Object.assign(new EventEmitter(), {
      encrypted: true,
      remoteAddress: "127.0.0.1",
      // reject any attempted real transport teardown
      destroy() {
        reject(new Error("fixture unexpectedly destroyed its virtual socket"));
      },
    });
    const headers = {
      host: "ferry.fyi",
      "content-type": fixture.media,
      ...(fixture.length === undefined
        ? {}
        : { "content-length": String(fixture.length) }),
      ...(fixture.chunked ? { "transfer-encoding": "chunked" } : {}),
    };
    Object.assign(request, {
      app,
      connection: socket,
      fixtureTrace: trace,
      headers,
      httpVersionMajor: 1,
      method: "POST",
      originalUrl: "/ad-reports/report-data",
      socket,
      url: "/ad-reports/report-data",
    });
    const output = new Map();
    const response = Object.assign(Object.create(express.response), {
      app,
      req: request,
      statusCode: 200,
      // expose case-insensitive fields to Express and finalhandler
      getHeader(name) {
        return output.get(name.toLowerCase());
      },
      // expose the complete field set to Express helpers
      getHeaders() {
        return Object.fromEntries(output);
      },
      // allow finalhandler to clear stale representation fields
      removeHeader(name) {
        output.delete(name.toLowerCase());
      },
      // retain only string wire values
      setHeader(name, value) {
        output.set(name.toLowerCase(), String(value));
      },
      // settle the one in-memory response
      end(value, encoding) {
        const body =
          value === undefined ? Buffer.alloc(0) : Buffer.from(value, encoding);
        resolve({
          body,
          headers: output,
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
        // suppress expected production diagnostics
        onerror() {},
      })
    );
  });
}

// emit exact private error fields for the Rust response regression
function row(observation) {
  // normalize absent fields for stable tab-separated output
  const field = (name) => observation.headers.get(name) ?? "-";
  return [
    observation.id,
    observation.status,
    observation.body.toString("hex"),
    field("cache-control"),
    field("cdn-cache-control"),
    field("surrogate-control"),
    field("x-robots-tag"),
    field("referrer-policy"),
    field("content-security-policy"),
    field("x-content-type-options"),
    field("ratelimit"),
    field("ratelimit-policy"),
    field("retry-after"),
    field("content-type"),
    field("content-length"),
  ].join("\t");
}

// run the fixed parser and post-limiter source errors sequentially
async function main() {
  verifyInstalledOrder();
  const fixtures = [
    {
      body: Buffer.from('{"private-parser-canary":'),
      id: "malformed-syntax",
      length: 25,
      media: "application/json",
      trace: [],
    },
    {
      body: Buffer.from("{}"),
      id: "declared-over-limit",
      length: 4_097,
      media: "application/json",
      trace: [],
    },
    {
      body: Buffer.from("{}"),
      id: "unsupported-charset",
      length: 2,
      media: "application/json; charset=us-ascii",
      trace: [],
    },
    {
      body: Buffer.from("{}".padEnd(4_097, " ")),
      chunked: true,
      id: "chunked-over-limit",
      media: "application/json",
      trace: [],
    },
    {
      body: Buffer.from('{"token":"adr_private-report-canary"}'),
      id: "campaign-not-found",
      length: 37,
      media: "application/json",
      trace: ["limiter", "hash", "share", "campaign"],
    },
  ];
  // execute each independent source-backed fixture
  for (const fixture of fixtures) {
    const observation = await observe(fixture);
    assert.deepEqual(observation.trace, fixture.trace, fixture.id);
    const body = observation.body.toString();
    // prevent raw parser, token and campaign details from escaping
    for (const canary of rawCanaries) {
      assert.ok(!body.includes(canary), `${fixture.id}:${canary}`);
    }
    process.stdout.write(`${row(observation)}\n`);
  }
}

// expose one deterministic failure rather than a partial receipt
main().catch((error) => {
  process.stderr.write(`${error.stack ?? error}\n`);
  process.exitCode = 1;
});
