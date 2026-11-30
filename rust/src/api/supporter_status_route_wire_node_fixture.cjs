"use strict";

const assert = require("node:assert/strict");
const { readFileSync } = require("node:fs");
const path = require("node:path");
const { compileFunction } = require("node:vm");

const express = require("express");
const ts = require("typescript");

const HERE = path.dirname(
  require.resolve("./supporter_status_route_wire_node_fixture.cjs")
);
const ROOT = path.resolve(HERE, "../../..");
const SUBJECT = "auth0|supporter";
const ISSUED_AT = 1_777_777_777;
const WSF_STATUS = { coreReady: true, offline: false, warming: false };

let activeCase;
let trace = [];

// Build the status in the actual getSupporterStatus constructor order.
function statusFixture() {
  return {
    active: true,
    activeUntil: "2027-01-02T03:04:05.000Z",
    adsEnabled: false,
    appUserId: 'fixture-"customer"\n',
    checkoutAvailability: { android: true, ios: false, web: true },
    degradedCode: null,
    lastReconciledAt: "2026-11-23T00:00:00.000Z",
    lastVerifiedAt: "2026-11-23T00:00:01.000Z",
    lifecycleState: "active",
    resolved: true,
    revision: "v1:1:2",
    sources: [
      {
        activeUntil: null,
        lifecycleState: "active",
        planInterval: "month",
        productIdentifier: "supporter_monthly",
        store: "rc_billing",
        willRenew: true,
      },
    ],
    supporterBadgeVisible: true,
  };
}

// Capture the actual controller registrations without creating a listener.
function Router() {
  const routes = { middleware: [] };
  return Object.assign(routes, {
    // Retain controller-local middleware order.
    use(handler) {
      routes.middleware.push(handler);
    },
    // Retain the status GET handler used for GET and implicit HEAD.
    get(routePath, handler) {
      assert.equal(routePath, "/");
      routes.get = handler;
    },
    // Retain reconciliation while rejecting accidental management execution.
    post(routePath, handler) {
      // The requested fixture executes only reconciliation.
      if (routePath === "/reconcile") {
        routes.reconcile = handler;
      } else {
        assert.equal(routePath, "/management");
        routes.management = handler;
      }
    },
    // Retain the separate preference route.
    put(routePath, handler) {
      assert.equal(routePath, "/preferences");
      routes.preferences = handler;
    },
  });
}

// Transpile one exact TypeScript source with a closed inert dependency map.
function loadTypeScript(relativePath, dependencies) {
  const filename = path.join(ROOT, relativePath);
  const result = ts.transpileModule(readFileSync(filename, "utf8"), {
    compilerOptions: {
      esModuleInterop: true,
      module: ts.ModuleKind.CommonJS,
      target: ts.ScriptTarget.ES2022,
    },
    fileName: filename,
    reportDiagnostics: true,
  });
  // Syntax drift invalidates the reviewed fixture closure.
  if (result.diagnostics?.length) {
    throw new Error(
      result.diagnostics
        .map((diagnostic) =>
          ts.flattenDiagnosticMessageText(diagnostic.messageText, "\n")
        )
        .join("\n")
    );
  }
  const module = { exports: {} };
  // Admit only dependencies reviewed for these controller effects.
  function load(specifier) {
    // Unexpected imports expand the fixture source closure and fail closed.
    if (!Object.hasOwn(dependencies, specifier)) {
      throw new Error(`unreviewed supporter wire dependency: ${specifier}`);
    }
    return dependencies[specifier];
  }
  compileFunction(
    result.outputText,
    ["exports", "require", "module", "__filename", "__dirname"],
    { filename }
  )(module.exports, load, module, filename, path.dirname(filename));
  return module.exports;
}

class SupporterAuthorizationError extends Error {}
class SupporterRateLimitError extends Error {}

const supporterEffects = {
  SupporterAuthorizationError,
  SupporterRateLimitError,
  // Preserve the token-bound full status effect.
  async getSupporterStatus(subject, issuedAt) {
    assert.equal(subject, SUBJECT);
    assert.equal(issuedAt, ISSUED_AT);
    trace.push("get");
    // Retain the controller's direct stale-token branch.
    if (activeCase.get === "unauthorized") {
      throw new SupporterAuthorizationError();
    }
    // Retain private failures forwarded to the common error handler.
    if (activeCase.get === "failed") {
      throw new Error("private supporter status detail");
    }
    // Return a fresh complete source-shaped status.
    if (activeCase.get === "success") {
      return statusFixture();
    }
    throw new Error(`unexpected supporter status fixture: ${activeCase.get}`);
  },
  // Preserve provider reconciliation before any fallback read.
  async reconcileSupporterSubject(subject, issuedAt) {
    assert.equal(subject, SUBJECT);
    assert.equal(issuedAt, ISSUED_AT);
    trace.push("reconcile");
    // A stale token stops before the fallback read.
    if (activeCase.reconcile === "unauthorized") {
      throw new SupporterAuthorizationError();
    }
    // A private provider failure enters the controller fallback.
    if (activeCase.reconcile === "failed") {
      throw new Error("private supporter reconciliation detail");
    }
    // A complete reconciliation returns the current full status.
    if (activeCase.reconcile === "success") {
      return statusFixture();
    }
    throw new Error(
      `unexpected supporter reconcile fixture: ${activeCase.reconcile}`
    );
  },
  createSupporterManagementLink() {
    throw new Error("management effect reached by status wire fixture");
  },
  async setSupporterAdsEnabled(subject, issuedAt, enabled) {
    assert.equal(subject, SUBJECT);
    assert.equal(issuedAt, ISSUED_AT);
    assert.equal(enabled, true);
    trace.push("preferences");
    // preserve the ordinary stale identity and private effect failure branches
    if (activeCase.get === "unauthorized")
      throw new SupporterAuthorizationError();
    if (activeCase.get === "failed")
      throw new Error("private preference failure");
    return { ...statusFixture(), adsEnabled: enabled };
  },
};

const supporterController = loadTypeScript(
  "server/controllers/api/supporter.ts",
  {
    "shared/lib/objects": {
      isObject(value) {
        return typeof value === "object" && value !== null;
      },
    },
    "~/lib/supporter": supporterEffects,
    express: { Router },
  }
);
const httpApiPolicy = loadTypeScript("server/lib/httpApiPolicy.ts", {
  "./wsf/api": {
    // Record the wrapper's final status sample after every awaited effect.
    getWsfStatus() {
      trace.push("status");
      return WSF_STATUS;
    },
  },
  cors: require("cors"),
  "express-rate-limit": require("express-rate-limit"),
  "shared/lib/sailingRecommendationResponse": {
    unavailableRecommendation() {
      throw new Error("sailing helper reached by supporter wire fixture");
    },
  },
});
const { httpCachePolicy } = loadTypeScript("server/lib/httpCachePolicy.ts", {});

const app = express();
app.set("etag", "strong");

// Build one socketless Express request and response capture pair.
function transport(method, requestPath) {
  const request = Object.create(app.request);
  const response = Object.create(app.response);
  const headers = new Map();
  Object.assign(request, {
    app,
    body: undefined,
    connection: { encrypted: true, remoteAddress: "127.0.0.1" },
    headers: { authorization: "Bearer fixture", host: "fixture.invalid" },
    method,
    originalUrl: requestPath,
    res: response,
    socket: { encrypted: true, remoteAddress: "127.0.0.1" },
    url: requestPath,
  });
  Object.defineProperty(request, "query", { value: {} });
  Object.defineProperty(response, "writableEnded", {
    value: false,
    writable: true,
  });
  Object.assign(response, {
    app,
    locals: { user: { iat: ISSUED_AT, sub: SUBJECT } },
    req: request,
    statusCode: 200,
    // Retain case-insensitive outgoing header lookup.
    getHeader(name) {
      return headers.get(name.toLowerCase());
    },
    // Retain exact values selected by Express and middleware.
    setHeader(name, value) {
      headers.set(name.toLowerCase(), value);
    },
    // Support empty-status cleanup in the inherited sender.
    removeHeader(name) {
      headers.delete(name.toLowerCase());
    },
    // Capture final bytes without writing to a socket.
    end(chunk, encoding) {
      assert.equal(this.writableEnded, false);
      this.writableEnded = true;
      this.wire = Buffer.from(chunk === undefined ? "" : chunk, encoding);
    },
  });
  return { request, response };
}

// Invoke one middleware or handler and retain its forwarded error.
async function invoke(handler, request, response) {
  let continued = false;
  let forwarded;
  await handler(request, response, (error) => {
    continued = error === undefined;
    forwarded = error;
  });
  return { continued, forwarded };
}

// Execute the actual middleware and selected controller handler without a listener.
async function execute(method, body) {
  const requestPath =
    method === "POST"
      ? "/api/supporter/reconcile"
      : method === "PUT"
        ? "/api/supporter/preferences"
        : "/api/supporter";
  const pair = transport(method, requestPath);
  pair.request.body = body;
  httpCachePolicy(pair.request, pair.response, () => undefined);
  httpApiPolicy.wrapApiResponse(pair.request, pair.response, () => undefined);
  // Controller-local no-store and indexing metadata precedes its handler.
  for (const middleware of supporterController.supporterRouter.middleware) {
    const result = await invoke(middleware, pair.request, pair.response);
    // A forwarded middleware error uses the common API error boundary.
    if (result.forwarded !== undefined) {
      throw result.forwarded;
    }
    assert.equal(result.continued, true);
  }
  const handler =
    method === "POST"
      ? supporterController.supporterRouter.reconcile
      : method === "PUT"
        ? supporterController.supporterRouter.preferences
        : supporterController.supporterRouter.get;
  const result = await invoke(handler, pair.request, pair.response);
  // GET failures are forwarded while reconciliation owns all of its failures.
  if (result.forwarded !== undefined) {
    httpApiPolicy.apiErrorHandler(
      result.forwarded,
      pair.request,
      pair.response,
      () => undefined
    );
  }
  assert.ok(Buffer.isBuffer(pair.response.wire));
  return pair.response;
}

// Convert one actual response into the byte-level differential protocol.
function row(name, response) {
  return [
    name,
    response.statusCode,
    response.getHeader("cache-control"),
    response.getHeader("cdn-cache-control"),
    response.getHeader("surrogate-control"),
    response.getHeader("content-type"),
    response.getHeader("x-robots-tag"),
    response.getHeader("www-authenticate") ?? "-",
    response.getHeader("content-length"),
    response.getHeader("etag"),
    response.wire.toString("hex"),
    trace.join(","),
  ].join("\t");
}

// Execute representative complete controller states in deterministic order.
async function main() {
  const scenarios = [
    ["get-status", "GET", "failed", "success"],
    ["head-status", "HEAD", "failed", "success"],
    ["get-stale", "GET", "failed", "unauthorized"],
    ["get-failure", "GET", "failed", "failed"],
    ["reconcile-complete", "POST", "success", "failed"],
    ["reconcile-stale", "POST", "unauthorized", "failed"],
    ["reconcile-pending", "POST", "failed", "success"],
    ["reconcile-unavailable", "POST", "failed", "failed"],
  ];
  const rows = [];
  // Run every status branch with fresh trace state.
  for (const [name, method, reconcile, get] of scenarios) {
    activeCase = { get, reconcile };
    trace = [];
    rows.push(row(name, await execute(method)));
  }
  // exercise the preference route with ordinary valid and invalid decoded fields
  for (const [name, get, body] of [
    ["preferences-success", "success", { adsEnabled: true }],
    ["preferences-invalid", "success", {}],
    ["preferences-stale", "unauthorized", { adsEnabled: true }],
    ["preferences-failure", "failed", { adsEnabled: true }],
  ]) {
    activeCase = { get };
    trace = [];
    rows.push(row(name, await execute("PUT", body)));
  }
  process.stdout.write(
    `supporter status route oracle begin\n${rows.join("\n")}\nsupporter status route oracle end\n`
  );
}

// Surface one exact-source fixture failure.
main().catch((error) => {
  process.stderr.write(`${error.stack}\n`);
  process.exitCode = 1;
});
