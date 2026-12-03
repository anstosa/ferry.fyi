"use strict";

const assert = require("node:assert/strict");
const { readFileSync } = require("node:fs");
const path = require("node:path");
const { compileFunction } = require("node:vm");

const express = require("express");
const request = require("supertest");
const ts = require("typescript");

const root = path.resolve(__dirname, "../../..");
const subject = "auth0|supporter";
const issuedAt = 123;
const wsfStatus = { coreReady: true, offline: false, warming: false };
const status = {
  active: true,
  activeUntil: "2027-01-02T03:04:05.000Z",
  adsEnabled: true,
  lifecycleState: "grace",
  resolved: true,
  revision: "v1:9007199254740993:9007199254740995",
  appUserId: "customer",
  checkoutAvailability: { android: true, ios: false, web: true },
  degradedCode: null,
  lastReconciledAt: "2026-11-25T00:00:00.000Z",
  lastVerifiedAt: "2026-11-25T00:00:01.000Z",
  supporterBadgeVisible: true,
  sources: [],
};

let active;
let trace;

// transpile one actual TypeScript module with a closed dependency set.
function loadTypeScript(relative, dependencies) {
  const filename = path.join(root, relative);
  const result = ts.transpileModule(readFileSync(filename, "utf8"), {
    compilerOptions: {
      esModuleInterop: true,
      module: ts.ModuleKind.CommonJS,
      target: ts.ScriptTarget.ES2022,
    },
    fileName: filename,
    reportDiagnostics: true,
  });
  assert.equal(result.diagnostics?.length ?? 0, 0);
  const module = { exports: {} };
  // reject any dependency not named by this closed source fixture.
  function load(specifier) {
    // reject an unlisted source dependency
    if (!Object.hasOwn(dependencies, specifier)) {
      throw new Error(
        `unreviewed supporter application dependency: ${specifier}`
      );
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

// return a fresh source-shaped status for each request.
function statusFixture() {
  return {
    ...status,
    checkoutAvailability: { ...status.checkoutAvailability },
    sources: [],
  };
}

const supporter = {
  SupporterAuthorizationError,
  SupporterRateLimitError,
  // model the already-owned status source terminal.
  async getSupporterStatus(actualSubject, actualIssuedAt) {
    assert.equal(actualSubject, subject);
    assert.equal(actualIssuedAt, issuedAt);
    trace.push("status");
    // preserve the source authorization class
    if (active.status === "unauthorized") {
      throw new SupporterAuthorizationError();
    }
    // preserve an unexpected source failure
    if (active.status === "failed") throw new Error("private status");
    return statusFixture();
  },
  // model the separately held reconciliation source terminal.
  async reconcileSupporterSubject(actualSubject, actualIssuedAt) {
    assert.equal(actualSubject, subject);
    assert.equal(actualIssuedAt, issuedAt);
    trace.push("reconcile");
    // preserve the source authorization class
    if (active.reconcile === "unauthorized") {
      throw new SupporterAuthorizationError();
    }
    // preserve a provider-source failure before fallback
    if (active.reconcile === "failed") throw new Error("private reconcile");
    return statusFixture();
  },
  // model the already-owned preference source terminal.
  async setSupporterAdsEnabled(actualSubject, actualIssuedAt, adsEnabled) {
    assert.equal(actualSubject, subject);
    assert.equal(actualIssuedAt, issuedAt);
    trace.push(`preference:${adsEnabled}`);
    // preserve the source authorization class
    if (active.preference === "unauthorized") {
      throw new SupporterAuthorizationError();
    }
    // preserve an unexpected preference failure
    if (active.preference === "failed") throw new Error("private preference");
    return { ...statusFixture(), adsEnabled };
  },
  // keep unrelated provider management outside the tested closure.
  createSupporterManagementLink() {
    throw new Error("management source reached by application-effects oracle");
  },
};

const controller = loadTypeScript("server/controllers/api/supporter.ts", {
  "shared/lib/objects": {
    isObject(value) {
      return typeof value === "object" && value !== null;
    },
  },
  "~/lib/supporter": supporter,
  express,
});
const policy = loadTypeScript("server/lib/httpApiPolicy.ts", {
  "./wsf/api": { getWsfStatus: () => wsfStatus },
  cors: require("cors"),
  "express-rate-limit": require("express-rate-limit"),
  "shared/lib/sailingRecommendationResponse": {
    unavailableRecommendation() {
      throw new Error("unrelated recommendation source reached");
    },
  },
});
const { httpCachePolicy } = loadTypeScript("server/lib/httpCachePolicy.ts", {});

// publish one previously verified identity before the actual supporter router.
function verifiedIdentity(_request, response, next) {
  response.locals.user = { iat: issuedAt, sub: subject };
  next();
}

// compose the actual route, common response wrapper, and shared error handler.
function createApp() {
  const app = express();
  app.set("etag", "strong");
  app.use(express.json());
  app.use(httpCachePolicy);
  app.use("/api", policy.wrapApiResponse);
  app.use("/api/supporter", verifiedIdentity, controller.supporterRouter);
  app.use("/api", policy.apiErrorHandler);
  return app;
}

// execute only the representative branches owned by the new effects adapter.
async function main() {
  const app = createApp();
  const cases = [
    {
      method: "get",
      path: "/api/supporter",
      state: { status: "complete" },
      expectedStatus: 200,
      expectedTrace: ["status"],
      body: { wsfStatus, body: status },
    },
    {
      method: "get",
      path: "/api/supporter",
      state: { status: "unauthorized" },
      expectedStatus: 401,
      expectedTrace: ["status"],
      body: { wsfStatus, body: { error: "unauthorized" } },
    },
    {
      method: "post",
      path: "/api/supporter/reconcile",
      state: { reconcile: "complete" },
      expectedStatus: 200,
      expectedTrace: ["reconcile"],
      body: { wsfStatus, body: { status, verification: "complete" } },
    },
    {
      method: "post",
      path: "/api/supporter/reconcile",
      state: { reconcile: "failed", status: "complete" },
      expectedStatus: 202,
      expectedTrace: ["reconcile", "status"],
      body: { wsfStatus, body: { status, verification: "pending" } },
    },
    {
      method: "post",
      path: "/api/supporter/reconcile",
      state: { reconcile: "failed", status: "failed" },
      expectedStatus: 503,
      expectedTrace: ["reconcile", "status"],
      body: { wsfStatus, body: { error: "verification_unavailable" } },
    },
    {
      method: "put",
      path: "/api/supporter/preferences",
      send: { adsEnabled: false },
      state: { preference: "updated" },
      expectedStatus: 200,
      expectedTrace: ["preference:false"],
      body: { wsfStatus, body: { ...status, adsEnabled: false } },
    },
    {
      method: "put",
      path: "/api/supporter/preferences",
      send: { adsEnabled: true },
      state: { preference: "unauthorized" },
      expectedStatus: 401,
      expectedTrace: ["preference:true"],
      body: { wsfStatus, body: { error: "unauthorized" } },
    },
    {
      method: "put",
      path: "/api/supporter/preferences",
      send: { adsEnabled: true },
      state: { preference: "failed" },
      expectedStatus: 500,
      expectedTrace: ["preference:true"],
      body: { body: { error: "internal_error" }, wsfStatus },
    },
  ];
  // preserve exact request order and response envelopes for every source class.
  for (const scenario of cases) {
    active = scenario.state;
    trace = [];
    let operation = request(app)[scenario.method](scenario.path);
    // send only the preference payloads declared by their source cases.
    if (scenario.send) operation = operation.send(scenario.send);
    const response = await operation.expect(scenario.expectedStatus);
    assert.deepEqual(response.body, scenario.body);
    assert.deepEqual(trace, scenario.expectedTrace);
    assert.equal(response.headers["cache-control"], "no-store");
    assert.equal(response.headers["cdn-cache-control"], "no-store");
    assert.equal(response.headers["surrogate-control"], "no-store");
    assert.equal(
      response.headers["content-type"],
      "application/json; charset=utf-8"
    );
  }
  console.log("Actual supporter application effects: 8 route source cases");
}

main().catch((error) => {
  console.error(error);
  process.exitCode = 1;
});
