"use strict";

const assert = require("node:assert/strict");
const { readFileSync } = require("node:fs");
const path = require("node:path");
const { compileFunction } = require("node:vm");

const express = require("express");
const request = require("supertest");
const ts = require("typescript");

const HERE = path.dirname(
  require.resolve("./authenticated_enrollment_revoke_route_actual_oracle.cjs")
);
const ROOT = path.resolve(HERE, "../../..");
const ID = "123e4567-e89b-12d3-a456-426614174000";
const SUBJECT = "auth0|fixture";
const WSF_STATUS = { coreReady: true, offline: false, warming: false };

let scenario = "";
let trace = [];

// transpile one actual source module with explicit inert dependencies
function loadTypeScript(relativePath, dependencies) {
  const filename = path.join(ROOT, relativePath);
  const result = ts.transpileModule(readFileSync(filename, "utf8"), {
    compilerOptions: {
      esModuleInterop: true,
      module: ts.ModuleKind.CommonJS,
      resolveJsonModule: true,
      target: ts.ScriptTarget.ES2022,
    },
    fileName: filename,
    reportDiagnostics: true,
  });
  // reject current source syntax drift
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
  // admit only reviewed dependencies
  function load(specifier) {
    // reject every unexpected source dependency
    if (!Object.hasOwn(dependencies, specifier)) {
      throw new Error(`unreviewed enrollment dependency: ${specifier}`);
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

// record one source effect and return its inert value
function effect(name, value) {
  trace.push(name);
  return value;
}

class AutomaticEnrollmentError extends Error {
  // retain the exact fixed lifecycle code and status fields
  constructor(code, status) {
    super(code);
    this.code = code;
    this.status = status;
  }
}

const automaticEnrollment = {
  AutomaticEnrollmentError,
  acknowledgeAutomaticEnrollmentRotation: async () => undefined,
  createAutomaticEnrollment: async () => undefined,
  disableAutomaticEnrollments: async () => undefined,
  listAutomaticEnrollments: async () => undefined,
  parseAutomaticEnrollmentBootstrapRequest: () => undefined,
  parseAutomaticEnrollmentHealthUpdate: () => undefined,
  parseAutomaticEnrollmentRotationRequest: () => undefined,
  // expose only ordinary success and fixed source failure branches
  async revokeAutomaticEnrollment(subject, enrollmentId) {
    assert.equal(subject, SUBJECT);
    assert.equal(enrollmentId, ID);
    effect("revoke");
    // select the fixed ordinary not-found branch
    if (scenario === "not-found") {
      throw new AutomaticEnrollmentError("enrollment_not_found", 404);
    }
    // select the shared operational failure branch
    if (scenario === "internal") {
      throw new Error("inert database failure");
    }
    return { revoked: true, serverPolicyGeneration: 8 };
  },
  rotateAutomaticEnrollmentCredential: async () => undefined,
  updateAutomaticEnrollmentHealth: async () => undefined,
};

const controller = loadTypeScript("server/controllers/api/leaderboards.ts", {
  "./auth": {
    // install the already-verified application subject
    requireAuth(_request, response, next) {
      response.locals.user = { sub: SUBJECT };
      next();
    },
  },
  "shared/lib/objects": {
    // preserve the controller's ordinary object predicate
    isObject(value) {
      return (
        value !== null && typeof value === "object" && !Array.isArray(value)
      );
    },
  },
  "~/data/noaa-enc-harbour-puget-sound.json": {},
  "~/lib/db": { db: {} },
  "~/lib/leaderboardAutomaticPolicy": {
    advanceServerPolicyGeneration: async () => undefined,
    evaluateLeaderboardAutomaticPolicy: () => undefined,
    hasHealthyAutomaticEnrollment: () => false,
    lockLeaderboardAutomaticPolicy: async () => undefined,
    withLeaderboardAutomaticPolicyTransaction: async () => undefined,
  },
  "~/lib/leaderboardFlags": {
    // model the source parent-gated automatic decision
    async automaticLeaderboardCheckinsEnabledForSubject(subject) {
      assert.equal(subject, SUBJECT);
      effect("automatic-parent");
      return effect("automatic-feature", true);
    },
    // admit or reject through the first subject feature middleware
    async leaderboardsEnabledForSubject(subject) {
      assert.equal(subject, SUBJECT);
      return effect("parent-feature", scenario !== "disabled");
    },
  },
  "~/lib/leaderboardPrivacy": {
    anonymizeLeaderboardAccount: async () => undefined,
  },
  "~/lib/leaderboards": {
    evaluateTerminalEligibility: () => undefined,
    hasActiveTerminalCheckin: () => false,
    isDefinitelyInsideTerminalGeofence: () => false,
    isDefinitelyNearVessel: () => false,
    isDefinitelyOutsideTerminalGeofence: () => false,
    isLocationAccurateEnough: () => false,
    normalizeLeaderboardDisplayName: () => null,
    stableSailingId: () => null,
  },
  "~/lib/noaaCoastline": { evaluateOffshoreEligibility: () => undefined },
  "~/models/LeaderboardCheckin": { LeaderboardCheckin: {} },
  "~/models/LeaderboardProfile": { LeaderboardProfile: {} },
  "~/models/LeaderboardTerminalPresence": {
    LeaderboardTerminalPresence: {},
  },
  "~/models/Route": { Route: {} },
  "~/models/Terminal": { Terminal: {} },
  "~/models/Vessel": { Vessel: {} },
  "~/services/leaderboardAutomaticEnrollment": automaticEnrollment,
  "~/services/public/leaderboards": {
    getPublicLeaderboard: async () => undefined,
    parsePublicLeaderboardPeriod: () => undefined,
    publicLeaderboardsEnabled: async () => false,
  },
  express,
});

const httpApiPolicy = loadTypeScript("server/lib/httpApiPolicy.ts", {
  "./wsf/api": {
    // record the exact final wrapper sampling point
    getWsfStatus() {
      return effect("status", WSF_STATUS);
    },
  },
  cors: require("cors"),
  "express-rate-limit": require("express-rate-limit"),
  "shared/lib/sailingRecommendationResponse": {
    unavailableRecommendation() {
      throw new Error("unreachable recommendation helper");
    },
  },
});
const { httpCachePolicy } = loadTypeScript("server/lib/httpCachePolicy.ts", {});

// mount the actual controller and API policies without a listener
function createApp() {
  const app = express();
  app.set("etag", "strong");
  app.use(express.json());
  app.use(httpCachePolicy);
  app.use("/api", httpApiPolicy.wrapApiResponse);
  app.use("/api/leaderboards", controller.leaderboardRouter);
  app.use(httpApiPolicy.apiErrorHandler);
  return app;
}

// assert and emit one exact source response
function emit(name, response, expectedBody, expectedTrace) {
  assert.equal(response.text ?? "", expectedBody, name);
  assert.equal(response.headers["cache-control"], "no-store", name);
  assert.equal(response.headers["cdn-cache-control"], "no-store", name);
  assert.equal(response.headers["surrogate-control"], "no-store", name);
  assert.deepEqual(trace, expectedTrace, name);
  process.stdout.write(
    `AUTH_ENROLLMENT_REVOKE\t${name}\t${response.status}\t${expectedBody}\t${trace.join(",")}\n`
  );
}

// compare bodyless success and ordinary error bytes from the actual controller
async function main() {
  const app = createApp();
  const statusFirstNotFound =
    '{"wsfStatus":{"coreReady":true,"offline":false,"warming":false},"body":{"error":"enrollment_not_found"}}';
  const statusFirstResource =
    '{"wsfStatus":{"coreReady":true,"offline":false,"warming":false},"body":{"error":"resource_not_found"}}';
  const bodyFirstInternal =
    '{"body":{"error":"internal_error"},"wsfStatus":{"coreReady":true,"offline":false,"warming":false}}';

  scenario = "success";
  trace = [];
  const success = await request(app)
    .delete(`/api/leaderboards/automatic/enrollments/${ID}`)
    .expect(204);
  emit("success", success, "", [
    "parent-feature",
    "automatic-parent",
    "automatic-feature",
    "revoke",
  ]);
  assert.equal(success.headers["content-type"], undefined);
  assert.equal(success.headers["content-length"], undefined);

  scenario = "not-found";
  trace = [];
  const missing = await request(app)
    .delete(`/api/leaderboards/automatic/enrollments/${ID}`)
    .expect(404);
  emit("not-found", missing, statusFirstNotFound, [
    "parent-feature",
    "automatic-parent",
    "automatic-feature",
    "revoke",
    "status",
  ]);

  scenario = "disabled";
  trace = [];
  const disabled = await request(app)
    .delete(`/api/leaderboards/automatic/enrollments/${ID}`)
    .expect(404);
  emit("disabled", disabled, statusFirstResource, ["parent-feature", "status"]);

  scenario = "internal";
  trace = [];
  const failed = await request(app)
    .delete(`/api/leaderboards/automatic/enrollments/${ID}`)
    .expect(500);
  emit("internal", failed, bodyFirstInternal, [
    "parent-feature",
    "automatic-parent",
    "automatic-feature",
    "revoke",
    "status",
  ]);
}

main().catch((error) => {
  process.stderr.write(`${error.stack || error}\n`);
  process.exitCode = 1;
});
