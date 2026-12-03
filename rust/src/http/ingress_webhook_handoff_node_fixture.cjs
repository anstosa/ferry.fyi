"use strict";

const assert = require("node:assert/strict");
const fs = require("node:fs");
const process = require("node:process");
const express = require("express");

const cases = [
  ["production-ready", "POST", "/api/supporter/revenuecat/webhook/production", "allow", "valid"],
  ["sandbox-alias", "POST", "/API/SUPPORTER/REVENUECAT/WEBHOOK/SANDBOX/?fixture=1", "allow", "valid"],
  ["limiter-first", "POST", "/api/supporter/revenuecat/webhook/sandbox", "deny", "oversized"],
  ["parser-error", "POST", "/api/supporter/revenuecat/webhook/production", "allow", "parser-error"],
  ["unselected-media", "POST", "/api/supporter/revenuecat/webhook/production", "allow", "unselected"],
  ["automatic-options", "OPTIONS", "/api/supporter/revenuecat/webhook/sandbox?fixture=1", "deny", "oversized"],
  ["method-fallthrough", "GET", "/api/supporter/revenuecat/webhook/production", "deny", "oversized"],
  ["route-boundary", "POST", "/api/supporter/revenuecat/webhook/production/child", "deny", "oversized"],
  ["mount-boundary", "POST", "/api/supporter/revenuecat/webhook-extra/sandbox", "deny", "oversized"],
  ["double-slash", "POST", "/api/supporter/revenuecat/webhook//sandbox", "deny", "oversized"],
];

const serverSource = fs.readFileSync("/fixture/server.ts", "utf8");
const webhookSource = fs.readFileSync("/fixture/revenueCatWebhook.ts", "utf8");

// prove every selected middleware token remains in current source order
function assertOrdered(source, needles) {
  let cursor = -1;
  // compare exact installation tokens without importing application modules
  for (const needle of needles) {
    const next = source.indexOf(needle, cursor + 1);
    assert.notEqual(next, -1, `missing source token: ${needle}`);
    assert.ok(next > cursor, `out-of-order source token: ${needle}`);
    cursor = next;
  }
}

assertOrdered(serverSource, [
  'app.use("/api/supporter/revenuecat/webhook", revenueCatWebhookRouter);',
  'app.use("/api/leaderboards/native", nativeAutomaticHandler);',
  'app.use("/api/ads", express.json({ limit: "2kb" }));',
  "app.use(express.json());",
  'app.use("/api", apiHandler);',
  'app.use("/api", apiErrorHandler);',
]);
assertOrdered(webhookSource, [
  'const limiter = rateLimit({',
  'const rawBody = express.raw({ limit: "256kb", type: "application/json" });',
  'router.post("/production", limiter, rawBody, handleWebhook("production"));',
  'router.post("/sandbox", limiter, rawBody, handleWebhook("sandbox"));',
]);

// store one terminal handoff projection without application effects
function terminal(outcome, environment = "-", boundary = "-") {
  return (request, response) => {
    response.fixtureResult = {
      boundary,
      environment,
      outcome,
      trace: request.fixtureTrace,
    };
    response.end();
  };
}

// keep automatic options attributable only while the provider router is active
function scoped(router) {
  return (request, response, next) => {
    response.fixtureScope = {
      boundary: "-",
      environment: "-",
      outcome: "body-free",
      trace: request.fixtureTrace,
    };
    // clear the scope only when the provider router falls through
    router.handle(request, response, (error) => {
      response.fixtureScope = undefined;
      next(error);
    });
  };
}

// compose only the selected provider and ordinary error boundaries
function buildApp() {
  const app = express();
  app.use((request, response, next) => {
    request.fixtureTrace = [];
    response.fixtureScope = undefined;
    next();
  });
  const webhook = express.Router();
  // retain the provider environment in each exact registered route
  for (const [path, environment] of [
    ["/production", "production"],
    ["/sandbox", "sandbox"],
  ]) {
    webhook.post(
      path,
      (request, response, next) => {
        request.fixtureTrace.push("limiter");
        // limiter rejection terminates before the raw middleware
        if (request.fixtureLimiter === "deny") {
          terminal("route:rate-limited", environment, "route")(request, response);
          return;
        }
        next();
      },
      (request, response, next) => {
        request.fixtureTrace.push("raw");
        // parser failures leave the provider router in Express error mode
        if (request.fixtureBody === "parser-error") {
          next(new Error("payload too large"));
          return;
        }
        // unselected media reaches the route handler without a raw buffer
        if (request.fixtureBody === "unselected") {
          terminal("route:invalid-body", environment, "route")(request, response);
          return;
        }
        terminal("ready", environment)(request, response);
      }
    );
  }
  app.use("/api/supporter/revenuecat/webhook", scoped(webhook));
  app.use("/api", (request, response) => {
    terminal("not-selected")(request, response);
  });
  app.use("/api", (error, request, response, next) => {
    assert.equal(error.message, "payload too large");
    assert.equal(typeof next, "function");
    terminal("ordinary-api:payload-too-large", request.path.toLowerCase().includes("sandbox") ? "sandbox" : "production", "ordinary-api")(request, response);
  });
  app.use((request, response) => {
    terminal("not-selected")(request, response);
  });
  return app;
}

// run one request through Express without a listener or network socket
function observe(app, fixture) {
  const [id, method, target, limiter, bodyMode] = fixture;
  return new Promise((resolve, reject) => {
    const socket = { remoteAddress: "127.0.0.1" };
    const request = Object.assign(Object.create(express.request), {
      app,
      connection: socket,
      fixtureBody: bodyMode,
      fixtureLimiter: limiter,
      headers: { host: "ferry.fyi" },
      method,
      socket,
      url: target,
    });
    const headers = new Map();
    const response = Object.assign(Object.create(express.response), {
      app,
      req: request,
      statusCode: 200,
      // read one inert response header
      getHeader(name) {
        return headers.get(name.toLowerCase());
      },
      // store one inert response header
      setHeader(name, value) {
        headers.set(name.toLowerCase(), value);
      },
      // remove one inert response header
      removeHeader(name) {
        headers.delete(name.toLowerCase());
      },
      // capture an explicit route result or automatic options response
      end() {
        const result = this.fixtureResult ?? this.fixtureScope;
        // every case must terminate inside the bounded fixture
        if (!result) {
          reject(new Error(`missing fixture result: ${id}`));
          return;
        }
        resolve([
          id,
          result.outcome,
          result.environment,
          result.boundary,
          result.trace.length === 0 ? "-" : result.trace.join(","),
        ].join("\t"));
      },
    });
    request.res = response;
    // surface unexpected final fallthrough as fixture failure
    app.handle(request, response, reject);
  });
}

// emit shared inputs or current Express observations
async function main() {
  // keep one input matrix for both implementations
  if (process.argv[2] === "--inputs") {
    process.stdout.write(`${cases.map((fixture) => fixture.join("\t")).join("\n")}\n`);
    return;
  }
  assert.equal(process.argv[2], "--observe");
  const app = buildApp();
  // preserve the declared case order in output
  for (const fixture of cases) {
    process.stdout.write(`${await observe(app, fixture)}\n`);
  }
}

// report one complete fixture failure without partial success
main().catch((error) => {
  process.stderr.write(`${error.stack ?? error}\n`);
  process.exitCode = 1;
});
