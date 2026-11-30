"use strict";

const assert = require("node:assert/strict");
const { readFileSync } = require("node:fs");
const path = require("node:path");
const { compileFunction } = require("node:vm");
const express = require("express");
const ts = require("typescript");

const root = path.resolve(__dirname, "../../..");
const status = { coreReady: true, offline: false, warming: false };
let variant;

// Record only the registered read routes without constructing a server.
function Router() {
  return {
    reads: new Map(),
    use() {},
    puts: new Map(),
    get(route, handler) {
      this.reads.set(route, handler);
    },
    delete() {},
    post() {},
    put(route, ...handlers) {
      this.puts.set(route, handlers);
    },
  };
}

// Evaluate exact TypeScript controllers and shared sender with explicit inert bindings.
function load(relative, dependencies) {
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
  compileFunction(result.outputText, ["exports", "require", "module"], {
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

// Supply the privacy-minimized shape already exercised by the actual support service oracle.
function support() {
  if (variant === "support-missing") return null;
  if (variant === "support-empty") {
    return {
      leaderboard: {
        checkins: { terminal: 0, total: 0, vessel: 0 },
        optedOut: null,
        profile: null,
        profileExists: false,
        terminalPresenceCount: 0,
      },
      settings: null,
      subject: "auth0|selected",
    };
  }
  return {
    email: "matched@example.invalid",
    leaderboard: {
      checkins: { terminal: 11, total: 20, vessel: 9 },
      optedOut: true,
      profile: {
        automaticCheckinsEnabled: true,
        displayName: "Fixture Rider",
        notificationsEnabled: false,
        optedOut: true,
        useFullName: true,
        verboseNotificationsEnabled: false,
      },
      profileExists: true,
      terminalPresenceCount: 3,
    },
    settings: {
      alertRules: [
        { id: "rule-1", unknown: { z: true, a: 2 }, flags: [false, null] },
      ],
      alertSubscriptions: { "7:3": ["delays"] },
      favoriteRouteIds: ["7-3"],
      hasPushToken: true,
      subscribedTerminalIds: ["7"],
      ticketCount: 2,
    },
    subject: "auth0|selected",
  };
}
const { adminUsersRouter } = load("server/controllers/api/admin/users.ts", {
  express: { Router },
  "./confirmation": {
    requireTypedConfirmation() {
      // the captured adapter exercises read routes only
      return () => {
        throw new Error("unexpected mutation");
      };
    },
  },
  "~/lib/admin/users": {
    async listFerryUsers({ page }) {
      if (variant === "directory-failure")
        throw new Error("private fixture failure");
      return {
        items: [
          { email: "person@example.invalid", subject: "auth0|person" },
          { subject: "auth0|private" },
        ],
        page,
        pageSize: 25,
        total: 2,
      };
    },
    async lookupFerryUserSupportProfile() {
      return support();
    },
  },
});
// Return the actual feature service constructor shape for the existing controller.
function featureState(name) {
  return {
    enabled: true,
    killSwitch: false,
    name,
    subjects: ["auth0|fixture"],
  };
}
const { adminFeaturesRouter } = load(
  "server/controllers/api/admin/features.ts",
  {
    express: { Router },
    "shared/lib/objects": {
      isObject: (value) => value !== null && typeof value === "object",
    },
    "./confirmation": {
      requireTypedConfirmation: () => () => {
        throw new Error("unexpected confirmed route");
      },
    },
    "~/lib/leaderboardFlags": {
      async getFeatureFlagState(name) {
        if (variant === "feature-failure")
          throw new Error("private fixture failure");
        return featureState(name);
      },
      async updateFeatureFlagState(name, body) {
        assert.deepEqual(body, { enabled: true, subjects: ["auth0|fixture"] });
        return featureState(name);
      },
    },
  }
);
// Retain the actual legacy parent-only routes from the admin composition root.
const { adminRouter } = load("server/controllers/api/admin.ts", {
  express: { Router },
  "shared/lib/objects": {
    isObject: (value) => value !== null && typeof value === "object",
  },
  "./admin/ads": { adminAdsRouter: {} },
  "./admin/authorization": { requireOwnerAdmin() {} },
  "./admin/cameraDetectionAi": {
    createCameraDetectionAiRouter() {
      return {};
    },
  },
  "./admin/confirmation": {
    requireTypedConfirmation() {
      return () => undefined;
    },
  },
  "./admin/content": { adminContentRouter: {} },
  "./admin/features": { adminFeaturesRouter },
  "./admin/leaderboards": { adminLeaderboardsRouter: {} },
  "./admin/notifications": { adminNotificationsRouter: {} },
  "./admin/openaiCameras": { adminOpenaiCamerasRouter: {} },
  "./admin/operations": { adminOperationsRouter: {} },
  "./admin/terminalLocations": { adminTerminalLocationsRouter: {} },
  "./admin/tickets": { adminTicketsRouter: {} },
  "./admin/users": { adminUsersRouter },
  "./cameraDetectionDebugger": {
    createCameraDetectionDebuggerRouter() {
      return {};
    },
  },
  "~/lib/leaderboardFlags": {
    async getLeaderboardFlags() {
      return {
        automaticLeaderboardCheckinsEnabled: true,
        leaderboardsEnabled: true,
      };
    },
    async setLeaderboardsEnabled(enabled) {
      assert.equal(enabled, true);
      if (variant === "legacy-failure")
        throw new Error("private fixture failure");
    },
  },
});
const policy = load("server/lib/httpApiPolicy.ts", {
  "./wsf/api": { getWsfStatus: () => status },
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

// Capture the actual controller's send through Express's inherited response methods.
async function run(name, method, route, query, body) {
  variant = name;
  const request = Object.create(app.request);
  const response = Object.create(app.response);
  const headers = new Map();
  const feature = name.startsWith("feature-");
  const legacy = name.startsWith("legacy-");
  const url =
    (legacy
      ? "/api/admin"
      : feature
        ? "/api/admin/features"
        : "/api/admin/users") + route;
  Object.assign(request, {
    app,
    body,
    headers: { host: "ferry.invalid" },
    method,
    originalUrl: url,
    connection: { encrypted: true },
    socket: { encrypted: true },
    res: response,
    url,
  });
  Object.defineProperty(request, "query", { value: query });
  Object.defineProperty(response, "writableEnded", {
    value: false,
    writable: true,
  });
  Object.assign(response, {
    app,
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
    const router = legacy
      ? adminRouter
      : feature
        ? adminFeaturesRouter
        : adminUsersRouter;
    const handler =
      method === "PUT" ? router.puts.get(route)[0] : router.reads.get(route);
    await handler(request, response);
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
    ].join("\t")
  );
}

// Exercise only the normal owner-read controller boundaries and ordinary validation errors.
async function main() {
  for (const [name, method, route, query] of [
    ["directory", "GET", "/", { page: "1" }],
    ["directory-head", "HEAD", "/", { page: "1" }],
    ["directory-invalid", "GET", "/", { page: "-1" }],
    ["directory-failure", "GET", "/", {}],
    ["support", "GET", "/lookup", { email: "matched@example.invalid" }],
    ["support-empty", "GET", "/lookup", { subject: "auth0|selected" }],
    ["support-missing", "GET", "/lookup", { email: "missing@example.invalid" }],
  ]) {
    await run(name, method, route, query);
  }
  await run("feature-read", "GET", "/leaderboards", {});
  await run("feature-head", "HEAD", "/leaderboards", {});
  await run(
    "feature-update",
    "PUT",
    "/leaderboards",
    {},
    { enabled: true, subjects: ["auth0|fixture"] }
  );
  await run("feature-invalid", "PUT", "/leaderboards", {}, {});
  await run("feature-failure", "GET", "/leaderboards", {});
  await run("legacy-read", "GET", "/features", {});
  await run("legacy-head", "HEAD", "/features", {});
  await run(
    "legacy-update",
    "PUT",
    "/features",
    {},
    { leaderboardsEnabled: true, automaticLeaderboardCheckinsEnabled: false }
  );
  await run("legacy-invalid", "PUT", "/features", {}, {});
  await run(
    "legacy-failure",
    "PUT",
    "/features",
    {},
    { leaderboardsEnabled: true, automaticLeaderboardCheckinsEnabled: false }
  );
}
main().catch((error) => {
  console.error(error);
  process.exitCode = 1;
});
