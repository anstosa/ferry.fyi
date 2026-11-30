"use strict";

const assert = require("node:assert/strict");
const { readFileSync } = require("node:fs");
const path = require("node:path");
const { compileFunction } = require("node:vm");

const express = require("express");
const request = require("supertest");
const ts = require("typescript");

const HERE = path.dirname(
  require.resolve("./authenticated_enrollment_account_route_actual_oracle.cjs")
);
const ROOT = path.resolve(HERE, "../../..");
const ID_A = "123e4567-e89b-12d3-a456-426614174000";
const ID_B = "223e4567-e89b-12d3-a456-426614174000";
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
      throw new Error(`unreviewed enrollment-account dependency: ${specifier}`);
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

const contracts = loadTypeScript("shared/contracts/leaderboards.ts", {});

// construct one mutable privacy-minimal model-compatible row
function enrollment({
  detectorEnabled,
  enrollmentId,
  expiryObservedAt = null,
  health,
  platform,
  revokedAt = null,
  tokenExpiresAt,
}) {
  return {
    detectorEnabled,
    enrollmentId,
    expiryObservedAt,
    health,
    platform,
    revokedAt,
    tokenExpiresAt,
    // apply one inert held-row update
    async update(update) {
      effect(`enrollment-update:${enrollmentId}`);
      Object.assign(this, update);
    },
  };
}

// create one fresh locked policy view for the selected request
function policyFixture() {
  const automaticFlag = { serverPolicyGeneration: 7 };
  // expose the list fixture with one newly expired row
  if (scenario.startsWith("list")) {
    return {
      automaticFlag,
      enrollments: [
        enrollment({
          detectorEnabled: true,
          enrollmentId: ID_A,
          health: "healthy",
          platform: "android",
          tokenExpiresAt: new Date("2099-01-01T00:00:00.000Z"),
        }),
        enrollment({
          detectorEnabled: true,
          enrollmentId: ID_B,
          health: "degraded",
          platform: "ios",
          tokenExpiresAt: new Date("2020-01-01T00:00:00.000Z"),
        }),
      ],
      profile: null,
      transaction: {},
    };
  }
  const profile = {
    automaticCheckinsEnabled: true,
    // apply the inert preference update before enrollment revocation
    async update(update) {
      effect("profile-update");
      Object.assign(this, update);
    },
  };
  return {
    automaticFlag,
    enrollments: [
      enrollment({
        detectorEnabled: true,
        enrollmentId: ID_A,
        health: "healthy",
        platform: "android",
        tokenExpiresAt: new Date("2099-01-01T00:00:00.000Z"),
      }),
      enrollment({
        detectorEnabled: false,
        enrollmentId: ID_B,
        health: "disabled",
        platform: "ios",
        revokedAt: new Date("2020-01-01T00:00:00.000Z"),
        tokenExpiresAt: new Date("2020-01-01T00:00:00.000Z"),
      }),
    ],
    profile,
    transaction: {},
  };
}

const automaticPolicy = {
  // advance the same held automatic flag generation
  async advanceServerPolicyGeneration(policy) {
    effect("generation");
    policy.automaticFlag.serverPolicyGeneration += 1;
    return policy.automaticFlag.serverPolicyGeneration;
  },
  evaluateLeaderboardAutomaticPolicy: () => undefined,
  // expose the same held generation without normalization drift
  getServerPolicyGeneration(policy) {
    return policy.automaticFlag.serverPolicyGeneration;
  },
  hasHealthyAutomaticEnrollment: () => false,
  lockLeaderboardAutomaticPolicy: async () => undefined,
  // execute the actual service callback within one inert locked policy view
  async withLeaderboardAutomaticPolicyTransaction(options, callback) {
    assert.equal(options.subject, SUBJECT);
    effect("policy-transaction");
    return callback(policyFixture());
  },
};

const automaticEnrollment = loadTypeScript(
  "server/services/leaderboardAutomaticEnrollment.ts",
  {
    "node:crypto": require("node:crypto"),
    sequelize: require("sequelize"),
    "shared/contracts/leaderboards": contracts,
    "shared/lib/objects": {
      isObject(value) {
        return (
          value !== null && typeof value === "object" && !Array.isArray(value)
        );
      },
    },
    "~/lib/db": { db: {} },
    "~/lib/leaderboardAutomaticPolicy": automaticPolicy,
    "~/models/LeaderboardAutomaticEnrollment": {
      LeaderboardAutomaticEnrollment: {},
    },
    "~/services/leaderboardAutomaticNativeConfig": {
      loadCurrentAutomaticTerminalConfig: async () => undefined,
    },
  }
);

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
  "~/lib/leaderboardAutomaticPolicy": automaticPolicy,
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
      return effect("parent-feature", scenario !== "list-disabled");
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
    `AUTH_ENROLLMENT_ACCOUNT\t${name}\t${response.status}\t${expectedBody}\t${trace.join(",")}\n`
  );
}

// compare actual service effects and controller bytes for list and disable
async function main() {
  const app = createApp();
  const listBody =
    '{"wsfStatus":{"coreReady":true,"offline":false,"warming":false},"body":{"enrollments":[{"active":true,"capabilityVersion":1,"detectorEnabled":true,"enrollmentId":"123e4567-e89b-12d3-a456-426614174000","expiresAtMs":4070908800000,"health":"healthy","platform":"android","revokedAtMs":null},{"active":false,"capabilityVersion":1,"detectorEnabled":false,"enrollmentId":"223e4567-e89b-12d3-a456-426614174000","expiresAtMs":1577836800000,"health":"disabled","platform":"ios","revokedAtMs":null}],"schemaVersion":1,"serverPolicyGeneration":8}}';
  const listTrace = [
    "parent-feature",
    "automatic-parent",
    "automatic-feature",
    "policy-transaction",
    `enrollment-update:${ID_B}`,
    "generation",
    "status",
  ];

  scenario = "list";
  trace = [];
  const listed = await request(app)
    .get("/api/leaderboards/automatic/enrollments")
    .expect(200);
  emit("list", listed, listBody, listTrace);

  scenario = "list-head";
  trace = [];
  const head = await request(app)
    .head("/api/leaderboards/automatic/enrollments")
    .expect(200);
  assert.equal(head.text ?? "", "");
  assert.equal(
    Number(head.headers["content-length"]),
    Buffer.byteLength(listBody)
  );
  assert.deepEqual(trace, listTrace);
  process.stdout.write(
    `AUTH_ENROLLMENT_ACCOUNT\tlist-head\t200\t${Buffer.byteLength(listBody)}\t${trace.join(",")}\n`
  );

  scenario = "disable";
  trace = [];
  const disabled = await request(app)
    .post("/api/leaderboards/automatic/disable")
    .send({ expectedSubject: SUBJECT })
    .expect(200);
  emit(
    "disable",
    disabled,
    '{"wsfStatus":{"coreReady":true,"offline":false,"warming":false},"body":{"disabled":true,"schemaVersion":1,"serverPolicyGeneration":8}}',
    [
      "policy-transaction",
      "profile-update",
      `enrollment-update:${ID_A}`,
      "generation",
      "status",
    ]
  );

  scenario = "disable-mismatch";
  trace = [];
  const mismatch = await request(app)
    .post("/api/leaderboards/automatic/disable")
    .send({ expectedSubject: "auth0|replacement" })
    .expect(409);
  emit(
    "disable-mismatch",
    mismatch,
    '{"wsfStatus":{"coreReady":true,"offline":false,"warming":false},"body":{"error":"automatic_cleanup_subject_changed"}}',
    ["status"]
  );

  scenario = "list-disabled";
  trace = [];
  const denied = await request(app)
    .get("/api/leaderboards/automatic/enrollments")
    .expect(404);
  emit(
    "list-disabled",
    denied,
    '{"wsfStatus":{"coreReady":true,"offline":false,"warming":false},"body":{"error":"resource_not_found"}}',
    ["parent-feature", "status"]
  );
}

main().catch((error) => {
  process.stderr.write(`${error.stack || error}\n`);
  process.exitCode = 1;
});
