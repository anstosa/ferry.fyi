"use strict";

const assert = require("node:assert/strict");
const { readFileSync } = require("node:fs");
const path = require("node:path");
const { compileFunction } = require("node:vm");
const express = require("express");
const ts = require("typescript");

const root = path.resolve(__dirname, "../../..");
const status = { coreReady: true, offline: false, warming: false };
let trace;
let outcome;

// Capture registered controller handlers without opening a listener.
function Router() {
  return {
    middleware: [],
    posts: new Map(),
    use(handler) {
      this.middleware.push(handler);
    },
    post(route, ...handlers) {
      this.posts.set(route, handlers);
    },
  };
}

// Execute exact TypeScript source with closed inert dependencies.
function load(relative, dependencies) {
  const filename = path.join(root, relative);
  const compiled = ts.transpileModule(readFileSync(filename, "utf8"), {
    compilerOptions: {
      esModuleInterop: true,
      module: ts.ModuleKind.CommonJS,
      target: ts.ScriptTarget.ES2022,
    },
    fileName: filename,
    reportDiagnostics: true,
  });
  assert.equal(compiled.diagnostics?.length ?? 0, 0);
  const module = { exports: {} };
  compileFunction(compiled.outputText, ["exports", "require", "module"], {
    filename,
  })(
    module.exports,
    (name) => {
      assert.ok(Object.hasOwn(dependencies, name), name);
      return dependencies[name];
    },
    module
  );
  return module.exports;
}

const { adsRouter } = load("server/controllers/api/ads.ts", {
  express: { Router },
  "shared/lib/objects": {
    isObject: (value) => typeof value === "object" && value !== null,
  },
  "~/lib/adOrigin": load("server/lib/adOrigin.ts", {}),
  "~/lib/supporter": {
    async getSupporterSummaryForSubject() {
      throw new Error("anonymous fixture must not read supporter");
    },
  },
  "~/services/public/adTracking": {
    async issueAdExposure(placementKey) {
      trace.push("issue");
      if (outcome === "failure") {
        throw new Error("private fixture failure");
      }
      // measurement disabled returns the canonical empty exposure
      if (outcome === "empty") {
        return { creative: null, expiresAt: null, token: null };
      }
      return {
        creative: {
          advertiserName: "Ferry Coffee",
          body: 'Sail "awake"\n',
          campaignId: "campaign-fixture",
          headline: "Coffee aboard",
          placementKey,
          targetUrl: "https://example.invalid/coffee",
        },
        expiresAt: "2026-11-25T12:00:00.000Z",
        token: "adx_fixture",
      };
    },
    async claimAdExposure() {
      trace.push("claim");
    },
    async resolveAdClick() {
      trace.push("click");
      return outcome === "missing" ? null : "https://example.invalid/coffee";
    },
  },
});
const policy = load("server/lib/httpApiPolicy.ts", {
  "./wsf/api": {
    getWsfStatus() {
      trace.push("status");
      return status;
    },
  },
  cors: require("cors"),
  "express-rate-limit": require("express-rate-limit"),
  "shared/lib/sailingRecommendationResponse": {
    unavailableRecommendation() {
      throw new Error("unrelated helper");
    },
  },
});
const { httpCachePolicy } = load("server/lib/httpCachePolicy.ts", {});
const app = express();
app.set("etag", "strong");

// Retain the real Express sender and capture bytes in memory.
async function run(name, route, body, variant) {
  trace = [];
  outcome = variant;
  const request = Object.create(app.request);
  const response = Object.create(app.response);
  const headers = new Map();
  const url = "/api/ads" + route;
  Object.assign(request, {
    app,
    body,
    connection: { encrypted: true, remoteAddress: "127.0.0.1" },
    headers: { host: "ferry.invalid" },
    method: "POST",
    originalUrl: url,
    res: response,
    socket: { encrypted: true, remoteAddress: "127.0.0.1" },
    url,
  });
  Object.defineProperty(response, "writableEnded", {
    value: false,
    writable: true,
  });
  Object.assign(response, {
    app,
    locals: {},
    req: request,
    statusCode: 200,
    getHeader(key) {
      return headers.get(key.toLowerCase());
    },
    setHeader(key, value) {
      headers.set(key.toLowerCase(), value);
    },
    removeHeader(key) {
      headers.delete(key.toLowerCase());
    },
    end(chunk, encoding) {
      assert.equal(this.writableEnded, false);
      this.writableEnded = true;
      this.wire = Buffer.from(chunk === undefined ? "" : chunk, encoding);
    },
  });
  httpCachePolicy(request, response, () => undefined);
  policy.wrapApiResponse(request, response, () => undefined);
  try {
    for (const handler of [
      ...adsRouter.middleware,
      ...adsRouter.posts.get(route),
    ]) {
      let continued = false;
      await handler(request, response, () => {
        continued = true;
      });
      if (!continued || response.writableEnded) break;
    }
  } catch (error) {
    policy.apiErrorHandler(error, request, response, () => undefined);
  }
  assert.equal(response.writableEnded, true);
  console.log(
    [
      name,
      response.statusCode,
      ...[
        "content-length",
        "etag",
        "cache-control",
        "cdn-cache-control",
        "surrogate-control",
        "content-type",
        "x-robots-tag",
      ].map((key) => response.getHeader(key) ?? "-"),
      response.wire.toString("hex"),
      trace.join(","),
    ].join("\t")
  );
}

// Compare only ordinary application behavior using inert providers.
async function main() {
  for (const [name, route, body, variant] of [
    ["exposure", "/exposures", { placementKey: "home" }, "success"],
    ["empty", "/exposures", { placementKey: "home" }, "empty"],
    ["invalid", "/exposures", {}, "success"],
    ["failure", "/exposures", { placementKey: "home" }, "failure"],
    [
      "measure",
      "/measure",
      { token: "adx_fixture", event: "served" },
      "success",
    ],
    [
      "click",
      "/click",
      { token: "adx_fixture", campaignId: "campaign-fixture" },
      "success",
    ],
    [
      "missing",
      "/click",
      { token: "adx_fixture", campaignId: "campaign-fixture" },
      "missing",
    ],
  ]) {
    await run(name, route, body, variant);
  }
}
main().catch((error) => {
  console.error(error);
  process.exitCode = 1;
});
