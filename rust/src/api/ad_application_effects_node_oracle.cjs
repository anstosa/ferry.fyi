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
const wsfStatus = { coreReady: true, offline: false, warming: false };
const targetUrl = "https://safe.invalid/destination";

let active;
let trace;

// transpile one actual typescript module with a closed dependency set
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
  // reject any dependency outside this reviewed source closure
  function load(specifier) {
    // fail closed when the controller dependency set changes
    if (!Object.hasOwn(dependencies, specifier)) {
      throw new Error(`unreviewed ad application dependency: ${specifier}`);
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

const adOrigin = loadTypeScript("server/lib/adOrigin.ts", {});
const controller = loadTypeScript("server/controllers/api/ads.ts", {
  "shared/lib/objects": {
    isObject(value) {
      return typeof value === "object" && value !== null;
    },
  },
  "~/lib/adOrigin": adOrigin,
  "~/lib/supporter": {
    // project the exact supporter fields consumed by ad suppression
    async getSupporterSummaryForSubject(actualSubject) {
      assert.equal(actualSubject, subject);
      trace.push("supporter");
      // preserve one private compact-source failure
      if (active.supporter === "failed") {
        throw new Error("private supporter source");
      }
      return active.supporter === "suppress"
        ? { active: true, adsEnabled: false }
        : { active: true, adsEnabled: true };
    },
  },
  "~/services/public/adTracking": {
    // model the already-retained exposure terminal
    async issueAdExposure(placementKey) {
      trace.push(`issue:${placementKey}`);
      // preserve one private issue-source failure
      if (active.effect === "failed") {
        throw new Error("private issue source");
      }
      return {
        creative: {
          advertiserName: "Ferry Coffee",
          body: "Sail awake",
          campaignId: "campaign-fixture",
          headline: "Coffee aboard",
          placementKey,
          targetUrl: "https://safe.invalid/coffee",
        },
        expiresAt: "2026-11-25T12:00:00.000Z",
        token: "adx_fixture",
      };
    },
    // observe the actual uncoerced event crossing the controller boundary
    async claimAdExposure(token, event) {
      const kind = Array.isArray(event)
        ? "array"
        : typeof event === "string"
          ? "string"
          : "other";
      trace.push(`claim:${token}:${kind}:${String(event)}`);
      // preserve one private claim-source failure
      if (active.effect === "failed") {
        throw new Error("private claim source");
      }
    },
    // model the already-retained click terminal
    async resolveAdClick({ campaignId, token }) {
      trace.push(`resolve:${campaignId}:${token}`);
      // preserve one private destination-source failure
      if (active.effect === "failed") {
        throw new Error("private click source");
      }
      return active.effect === "missing" ? null : targetUrl;
    },
  },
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

// publish only the scenario's previously verified identity
function optionalIdentity(_request, response, next) {
  // authenticated cases alone receive a verified subject
  if (active.auth === "user") response.locals.user = { sub: subject };
  next();
}

// retain a synthetic object event after json admission
function injectObjectEvent(requestValue, _response, next) {
  // exercise string coercion without changing the raw object identity
  if (active.event === "object") {
    requestValue.body.event = {
      toString() {
        return "served";
      },
    };
  }
  next();
}

// compose the actual ads router and shared response policies
function createApp() {
  const app = express();
  app.set("etag", "strong");
  app.use(httpCachePolicy);
  app.use("/api/ads", express.json({ limit: "2kb" }));
  app.use("/api", policy.wrapApiResponse);
  app.use("/api/ads/measure", injectObjectEvent);
  app.use("/api/ads", optionalIdentity, controller.adsRouter);
  app.use("/api", policy.apiErrorHandler);
  return app;
}

// execute the source branches owned by the held effects composition
async function main() {
  const app = createApp();
  const cases = [
    {
      auth: "user",
      method: "post",
      path: "/api/ads/exposures",
      body: { placementKey: "home" },
      supporter: "suppress",
      effect: "complete",
      status: 200,
      expectedTrace: ["supporter"],
      expectedBody: {
        wsfStatus,
        body: { creative: null, expiresAt: null, token: null },
      },
    },
    {
      auth: "user",
      method: "post",
      path: "/api/ads/exposures",
      body: { placementKey: "home" },
      supporter: "enabled",
      effect: "complete",
      status: 200,
      expectedTrace: ["supporter", "issue:home"],
      expectedBody: {
        wsfStatus,
        body: {
          creative: {
            advertiserName: "Ferry Coffee",
            body: "Sail awake",
            campaignId: "campaign-fixture",
            headline: "Coffee aboard",
            placementKey: "home",
            targetUrl: "https://safe.invalid/coffee",
          },
          expiresAt: "2026-11-25T12:00:00.000Z",
          token: "adx_fixture",
        },
      },
    },
    {
      auth: "anonymous",
      method: "post",
      path: "/api/ads/exposures",
      body: { placementKey: "home" },
      supporter: "unused",
      effect: "failed",
      status: 500,
      expectedTrace: ["issue:home"],
      expectedBody: { body: { error: "internal_error" }, wsfStatus },
    },
    {
      auth: "user",
      method: "post",
      path: "/api/ads/exposures",
      body: { placementKey: "home" },
      supporter: "failed",
      effect: "complete",
      status: 500,
      expectedTrace: ["supporter"],
      expectedBody: { body: { error: "internal_error" }, wsfStatus },
    },
    {
      auth: "anonymous",
      method: "post",
      path: "/api/ads/measure",
      body: { event: ["served"], token: "adx_fixture" },
      supporter: "unused",
      effect: "complete",
      status: 204,
      expectedTrace: ["claim:adx_fixture:array:served"],
      expectedBody: null,
    },
    {
      auth: "anonymous",
      method: "post",
      path: "/api/ads/measure",
      body: { event: {}, token: "adx_fixture" },
      event: "object",
      supporter: "unused",
      effect: "complete",
      status: 204,
      expectedTrace: ["claim:adx_fixture:other:served"],
      expectedBody: null,
    },
    {
      auth: "user",
      method: "post",
      path: "/api/ads/measure",
      body: { event: "viewable", token: "adx_fixture" },
      supporter: "suppress",
      effect: "complete",
      status: 204,
      expectedTrace: ["supporter"],
      expectedBody: null,
    },
    {
      auth: "anonymous",
      method: "post",
      path: "/api/ads/measure",
      body: { event: "opportunity", token: "adx_fixture" },
      supporter: "unused",
      effect: "failed",
      status: 500,
      expectedTrace: ["claim:adx_fixture:string:opportunity"],
      expectedBody: { body: { error: "internal_error" }, wsfStatus },
    },
    {
      auth: "anonymous",
      method: "post",
      path: "/api/ads/click",
      body: { campaignId: "campaign-input", token: "adx_fixture" },
      supporter: "unused",
      effect: "complete",
      status: 200,
      expectedTrace: ["resolve:campaign-input:adx_fixture"],
      expectedBody: { wsfStatus, body: { targetUrl } },
    },
    {
      auth: "user",
      method: "post",
      path: "/api/ads/click",
      body: { campaignId: "campaign-input", token: "adx_fixture" },
      supporter: "suppress",
      effect: "complete",
      status: 404,
      expectedTrace: ["supporter"],
      expectedBody: { wsfStatus, body: { error: "resource_not_found" } },
    },
  ];
  // preserve exact source-case order and response envelopes
  for (const scenario of cases) {
    active = scenario;
    trace = [];
    const response = await request(app)
      [scenario.method](scenario.path)
      .send(scenario.body)
      .expect(scenario.status);
    assert.deepEqual(trace, scenario.expectedTrace);
    assert.deepEqual(
      response.status === 204 ? null : response.body,
      scenario.expectedBody
    );
    assert.equal(response.headers["cache-control"], "no-store");
    assert.equal(response.headers["cdn-cache-control"], "no-store");
    assert.equal(response.headers["surrogate-control"], "no-store");
  }
  console.log("Actual ad application effects: 10 route source cases");
}

main().catch((error) => {
  console.error(error);
  process.exitCode = 1;
});
