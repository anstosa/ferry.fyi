"use strict";

const assert = require("node:assert/strict");
const fs = require("node:fs");
const path = require("node:path");
const { EventEmitter } = require("node:events");
const { Readable } = require("node:stream");
const { compileFunction } = require("node:vm");
const express = require("express");
const ts = require("typescript");

const root = path.resolve(__dirname, "../../..");
const rateLimitValue = '"revenuecat-webhook"; r=119; t=60';
const blockedRateLimitValue = '"revenuecat-webhook"; r=0; t=60';
const ratePolicyValue = '"revenuecat-webhook"; q=120; w=60; pk=:fixture:';
const wsfStatus = Object.freeze({
  coreReady: true,
  offline: false,
  warming: false,
});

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

// select exactly one top-level variable declaration by its current source name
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

// compile only the selected declarations against inert fixture capabilities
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

// reject source drift in the middleware order that gives these rows meaning
function verifyInstalledOrder() {
  const server = fs.readFileSync(path.join(root, "server/server.ts"), "utf8");
  const needles = [
    "app.use(httpCachePolicy);",
    'app.use("/api/supporter/revenuecat/webhook", revenueCatWebhookRouter);',
    'app.use("/api/leaderboards/native", nativeAutomaticHandler);',
    'app.use("/api/ads", express.json({ limit: "2kb" }));',
    "app.use(express.json());",
    'app.use("/api", apiHandler);',
    'app.use("/api", apiErrorHandler);',
  ];
  let cursor = -1;
  for (const needle of needles) {
    const next = server.indexOf(needle, cursor + 1);
    assert.notEqual(next, -1, needle);
    assert.ok(next > cursor, needle);
    cursor = next;
  }
}

// model one deterministic hit while executing the controller's real handler closure
function fixtureRateLimit(options) {
  assert.equal(options.identifier, "revenuecat-webhook");
  assert.equal(options.legacyHeaders, false);
  assert.equal(options.limit, 120);
  assert.equal(options.standardHeaders, "draft-8");
  assert.equal(options.windowMs, 60_000);
  return (request, response, next) => {
    request.fixtureTrace.push("limiter");
    const blocked = request.get("x-fixture-limit") === "deny";
    response.set("RateLimit", blocked ? blockedRateLimitValue : rateLimitValue);
    response.set("RateLimit-Policy", ratePolicyValue);
    if (blocked) {
      response.set("Retry-After", "60");
      options.handler(request, response);
      return;
    }
    next();
  };
}

// assemble the real raw parser, route handler and ordinary API error terminal
function application(trace) {
  const controller = source("server/controllers/revenueCatWebhook.ts");
  const policy = source("server/lib/httpApiPolicy.ts");
  const cache = source("server/lib/httpCachePolicy.ts");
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
  const controllerExports = compile(
    `${declaration(controller, "handleWebhook")}\n` +
      `${declaration(controller, "createRevenueCatWebhookRouter")}\n` +
      "exports.createRevenueCatWebhookRouter = createRevenueCatWebhookRouter;",
    {
      MINUTE: 60_000,
      Router: express.Router,
      express,
      hashRevenueCatWebhookBody() {
        throw new Error("rejected fixture reached hashing");
      },
      ingestRevenueCatWebhook() {
        throw new Error("rejected fixture reached storage");
      },
      logger: { error() {} },
      parseRevenueCatWebhook() {
        throw new Error("rejected fixture reached parsing");
      },
      processRevenueCatWebhookEvent() {
        throw new Error("rejected fixture reached deferred processing");
      },
      rateLimit: fixtureRateLimit,
      setImmediate() {
        throw new Error("rejected fixture reached deferred scheduling");
      },
      verifyRevenueCatWebhook(input) {
        trace.push("verify");
        assert.ok(Buffer.isBuffer(input.body));
        assert.equal(input.environment, "production");
        return false;
      },
    }
  );
  const policyExports = compile(
    [
      "API_CLIENT_ERRORS",
      "normalizeApiPathname",
      "pathnameFor",
      "isNotificationApi",
      "classifyApiRequest",
      "applyApiErrorHeaders",
      "sendApiError",
      "statusForError",
      "apiErrorHandler",
    ]
      .map((name) => declaration(policy, name))
      .join("\n") + "\nexports.apiErrorHandler = apiErrorHandler;",
    {
      getWsfStatus: () => wsfStatus,
    }
  );
  const app = express();
  app.disable("x-powered-by");
  app.set("etag", "strong");
  app.use(cacheExports.httpCachePolicy);
  app.use((request, _response, next) => {
    request.fixtureTrace = trace;
    next();
  });
  app.use(
    "/api/supporter/revenuecat/webhook",
    controllerExports.createRevenueCatWebhookRouter()
  );
  app.use("/api", policyExports.apiErrorHandler);
  return app;
}

// execute one complete in-memory request without a listener or network socket
function observe(fixture) {
  return new Promise((resolve, reject) => {
    const trace = [];
    const app = application(trace);
    const body = fixture.body;
    const request = Readable.from([body]);
    Object.setPrototypeOf(request, express.request);
    const socket = Object.assign(new EventEmitter(), {
      remoteAddress: "127.0.0.1",
      destroy() {},
    });
    Object.assign(request, {
      app,
      connection: socket,
      headers: {
        host: "ferry.fyi",
        "content-type": "application/json",
        "content-length": String(fixture.length ?? body.length),
        ...(fixture.encoding ? { "content-encoding": fixture.encoding } : {}),
        ...(fixture.limit ? { "x-fixture-limit": fixture.limit } : {}),
      },
      method: "POST",
      originalUrl: "/api/supporter/revenuecat/webhook/production",
      socket,
      url: "/api/supporter/revenuecat/webhook/production",
    });
    const headers = new Map();
    const response = Object.assign(Object.create(express.response), {
      app,
      req: request,
      statusCode: 200,
      getHeader(name) {
        return headers.get(name.toLowerCase());
      },
      getHeaders() {
        return Object.fromEntries(headers);
      },
      removeHeader(name) {
        headers.delete(name.toLowerCase());
      },
      setHeader(name, value) {
        headers.set(name.toLowerCase(), String(value));
      },
      end(value, encoding) {
        const bodyText =
          value === undefined ? "-" : Buffer.from(value, encoding).toString();
        resolve({
          body: bodyText,
          headers,
          id: fixture.id,
          status: this.statusCode,
          trace,
        });
      },
    });
    request.res = response;
    app.handle(request, response, reject);
  });
}

// emit stable fields shared by the Rust response regression
function row(observation) {
  const field = (name) => observation.headers.get(name) ?? "-";
  return [
    observation.id,
    observation.status,
    observation.body,
    field("cache-control"),
    field("x-robots-tag"),
    field("ratelimit"),
    field("ratelimit-policy"),
    field("retry-after"),
    field("content-type"),
    field("content-length"),
    field("etag"),
    observation.trace.join(","),
  ].join("\t");
}

async function main() {
  verifyInstalledOrder();
  const fixtures = [
    {
      body: Buffer.from("x"),
      id: "limiter-denied",
      length: 262_145,
      limit: "deny",
    },
    {
      body: Buffer.from("x"),
      id: "declared-over-limit",
      length: 262_145,
    },
    {
      body: Buffer.from("not-gzip"),
      encoding: "gzip",
      id: "corrupt-gzip",
    },
    {
      body: Buffer.from('{"event":{"id":"fixture"}}'),
      id: "invalid-signature",
    },
  ];
  for (const fixture of fixtures) {
    process.stdout.write(`${row(await observe(fixture))}\n`);
  }
}

main().catch((error) => {
  process.stderr.write(`${error.stack ?? error}\n`);
  process.exitCode = 1;
});
