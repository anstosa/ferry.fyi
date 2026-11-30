"use strict";

const assert = require("node:assert/strict");
const { readFileSync } = require("node:fs");
const path = require("node:path");
const { compileFunction } = require("node:vm");

const express = require("express");
const request = require("supertest");
const ts = require("typescript");

const HERE = path.dirname(
  require.resolve("./authenticated_leaderboard_route_actual_oracle.cjs")
);
const ROOT = path.resolve(HERE, "../../..");
const WSF_STATUS = { coreReady: true, offline: false, warming: false };
const SUBJECT = "auth0|fixture";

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
      throw new Error(
        `unreviewed authenticated leaderboard dependency: ${specifier}`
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

// record one route effect and return its inert value
function effect(name, value) {
  trace.push(name);
  return value;
}

// construct one mutable profile with the actual source fields
function profile() {
  return {
    automaticCheckinsEnabled: false,
    displayName: "Ada",
    notificationsEnabled: true,
    optedOut: false,
    supporterBadgePreferenceSet: false,
    supporterBadgeVisible: false,
    subject: SUBJECT,
    useFullName: false,
    verboseNotificationsEnabled: false,
    // apply one inert persisted update to the projection
    async update(update) {
      effect("profile-update");
      Object.assign(this, update);
    },
  };
}

// construct one mutable presence without durable state
function presence() {
  return {
    exitedAt: null,
    lastCreditedAt:
      scenario === "terminal-presence"
        ? new Date("2026-11-25T00:00:00Z")
        : null,
    lastObservedAt: null,
    // record the source row lock without storage
    async reload() {
      effect("presence-reload");
    },
    // record the source update without storage
    async update() {
      effect("presence-update");
    },
  };
}

const db = {
  // execute only the supplied inert callback
  async transaction(callback) {
    effect("transaction");
    return callback({ LOCK: { UPDATE: "UPDATE" } });
  },
};

const automaticPolicy = {
  // preserve policy generation ownership outside these ordinary fixtures
  async advanceServerPolicyGeneration() {
    effect("generation");
  },
  // return the enabled manual policy
  evaluateLeaderboardAutomaticPolicy() {
    return effect("policy-evaluate", { manualEnabled: true });
  },
  // keep enrollment health false when generic enablement is not requested
  hasHealthyAutomaticEnrollment() {
    return effect("healthy-enrollment", false);
  },
  // return one locked inert policy view
  async lockLeaderboardAutomaticPolicy(transaction) {
    return effect("policy-lock", {
      enrollments: [],
      profile: profile(),
      transaction,
    });
  },
  // execute one preference callback under an inert locked view
  async withLeaderboardAutomaticPolicyTransaction(_options, callback) {
    effect("policy-transaction");
    return callback({ enrollments: [], profile: profile(), transaction: {} });
  },
};

const leaderboardRules = {
  // mark the terminal status presence active
  hasActiveTerminalCheckin() {
    return effect("presence-active", true);
  },
  // admit the ordinary terminal entry fixture
  isDefinitelyInsideTerminalGeofence() {
    return effect("inside", scenario === "terminal-checkin");
  },
  // admit only the ordinary terminal exit fixture as outside
  isDefinitelyOutsideTerminalGeofence() {
    return effect("outside", scenario === "terminal-presence");
  },
  // admit the ordinary vessel proximity fixture
  isDefinitelyNearVessel() {
    return effect("near-vessel", true);
  },
  // retain sufficient location accuracy
  isLocationAccurateEnough() {
    return effect("accurate", true);
  },
  // normalize the submitted ordinary display label
  normalizeLeaderboardDisplayName(value) {
    return effect("normalize-name", value.trim());
  },
  // return the echoed current sailing identifier
  stableSailingId() {
    return effect("stable-sailing", "sailing-7");
  },
  // credit the ordinary eligible terminal entry
  evaluateTerminalEligibility() {
    return effect("terminal-eligibility", { eligible: true });
  },
};

const models = {
  LeaderboardCheckin: {
    // distinguish status reads from duplicate checks
    async findOne() {
      return effect("checkin-find", scenario === "vessel-status" ? {} : null);
    },
    // record only the inert create request
    async create() {
      return effect("checkin-create", {});
    },
  },
  LeaderboardProfile: {
    // return one source-compatible profile tuple
    async findOrCreate() {
      return effect("profile-find", [profile()]);
    },
  },
  LeaderboardTerminalPresence: {
    // return one active status projection
    async findOne() {
      return effect("presence-find", presence());
    },
    // return one inert locked-presence tuple
    async findOrCreate() {
      return effect("presence-find-or-create", [presence()]);
    },
  },
  Route: {
    // expose one finite crossing time
    getByTerminalId() {
      return effect("routes", { fixture: { crossingTime: 30 } });
    },
  },
  Terminal: {
    // expose one inert terminal location
    getByIndex() {
      return effect("terminal", {
        location: { latitude: 47.1, longitude: -122.1 },
      });
    },
  },
  Vessel: {
    // expose one inert current vessel location
    getByIndex() {
      return effect("vessel", {
        id: "12",
        location: { latitude: 47.2, longitude: -122.2 },
      });
    },
  },
};

class AutomaticEnrollmentError extends Error {}

const controller = loadTypeScript("server/controllers/api/leaderboards.ts", {
  "./auth": {
    // install the already-authenticated ordinary subject
    requireAuth(_request, response, next) {
      response.locals.user = { sub: SUBJECT };
      next();
    },
  },
  "shared/lib/objects": {
    // preserve the controller's ordinary object admission
    isObject(value) {
      return (
        value !== null && typeof value === "object" && !Array.isArray(value)
      );
    },
  },
  "~/data/noaa-enc-harbour-puget-sound.json": {},
  "~/lib/db": { db },
  "~/lib/leaderboardAutomaticPolicy": automaticPolicy,
  "~/lib/leaderboardFlags": {
    // automatic rollout is outside the selected normal routes
    async automaticLeaderboardCheckinsEnabledForSubject() {
      return effect("automatic-feature", false);
    },
    // admit every ordinary authenticated fixture
    async leaderboardsEnabledForSubject(subject) {
      assert.equal(subject, SUBJECT);
      return effect("feature", true);
    },
  },
  "~/lib/leaderboardPrivacy": {
    // record only the inert anonymization request
    async anonymizeLeaderboardAccount(subject) {
      assert.equal(subject, SUBJECT);
      effect("anonymize");
    },
  },
  "~/lib/leaderboards": leaderboardRules,
  "~/lib/noaaCoastline": {
    // admit the ordinary offshore vessel fixture
    evaluateOffshoreEligibility() {
      return effect("offshore", { eligible: true });
    },
  },
  "~/models/LeaderboardCheckin": {
    LeaderboardCheckin: models.LeaderboardCheckin,
  },
  "~/models/LeaderboardProfile": {
    LeaderboardProfile: models.LeaderboardProfile,
  },
  "~/models/LeaderboardTerminalPresence": {
    LeaderboardTerminalPresence: models.LeaderboardTerminalPresence,
  },
  "~/models/Route": { Route: models.Route },
  "~/models/Terminal": { Terminal: models.Terminal },
  "~/models/Vessel": { Vessel: models.Vessel },
  "~/services/leaderboardAutomaticEnrollment": {
    AutomaticEnrollmentError,
    acknowledgeAutomaticEnrollmentRotation: async () => undefined,
    createAutomaticEnrollment: async () => undefined,
    disableAutomaticEnrollments: async () => undefined,
    listAutomaticEnrollments: async () => undefined,
    parseAutomaticEnrollmentBootstrapRequest: () => undefined,
    parseAutomaticEnrollmentHealthUpdate: () => undefined,
    parseAutomaticEnrollmentRotationRequest: () => undefined,
    revokeAutomaticEnrollment: async () => undefined,
    rotateAutomaticEnrollmentCredential: async () => undefined,
    updateAutomaticEnrollmentHealth: async () => undefined,
  },
  "~/services/public/leaderboards": {
    getPublicLeaderboard: async () => undefined,
    parsePublicLeaderboardPeriod: () => undefined,
    publicLeaderboardsEnabled: async () => true,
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
    // paid-provider behavior is outside this route
    unavailableRecommendation() {
      throw new Error("unreachable recommendation helper");
    },
  },
});
const { httpCachePolicy } = loadTypeScript("server/lib/httpCachePolicy.ts", {});

// mount the actual controller and API policies offline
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
function emit(name, response, expected, expectedTrace) {
  assert.equal(response.text ?? "", expected, name);
  assert.equal(response.headers["cache-control"], "no-store", name);
  assert.equal(response.headers["cdn-cache-control"], "no-store", name);
  assert.equal(response.headers["surrogate-control"], "no-store", name);
  assert.deepEqual(trace, expectedTrace, name);
  process.stdout.write(
    `AUTH_LEADERBOARD_ROUTE\t${name}\t${response.status}\t${expected}\t${trace.join(",")}\n`
  );
}

// compare ordinary authenticated read mutation and account bytes
async function main() {
  const app = createApp();
  const statusTrue =
    '{"wsfStatus":{"coreReady":true,"offline":false,"warming":false},"body":{"checkedIn":true}}';
  const preferences =
    '{"wsfStatus":{"coreReady":true,"offline":false,"warming":false},"body":{"automaticCheckinsEnabled":false,"displayName":"Ada","notificationsEnabled":true,"optedOut":false,"supporterBadgeVisible":true,"useFullName":false,"verboseNotificationsEnabled":false}}';

  scenario = "terminal-status";
  trace = [];
  const terminalStatus = await request(app)
    .get("/api/leaderboards/checkins/terminals/7/status")
    .expect(200);
  emit("terminal-status", terminalStatus, statusTrue, [
    "feature",
    "presence-find",
    "presence-active",
    "status",
  ]);

  scenario = "terminal-status-head";
  trace = [];
  const terminalHead = await request(app)
    .head("/api/leaderboards/checkins/terminals/7/status")
    .expect(200);
  assert.equal(terminalHead.text ?? "", "");
  assert.equal(
    Number(terminalHead.headers["content-length"]),
    Buffer.byteLength(statusTrue)
  );
  assert.deepEqual(trace, [
    "feature",
    "presence-find",
    "presence-active",
    "status",
  ]);
  process.stdout.write(
    `AUTH_LEADERBOARD_ROUTE\tterminal-status-head\t200\t${Buffer.byteLength(statusTrue)}\t${trace.join(",")}\n`
  );

  scenario = "vessel-status";
  trace = [];
  const vesselStatus = await request(app)
    .get("/api/leaderboards/checkins/vessels/12/status")
    .expect(200);
  emit("vessel-status", vesselStatus, statusTrue, [
    "feature",
    "vessel",
    "stable-sailing",
    "checkin-find",
    "status",
  ]);

  scenario = "preferences-get";
  trace = [];
  const preferencesGet = await request(app)
    .get("/api/leaderboards/preferences")
    .expect(200);
  emit("preferences-get", preferencesGet, preferences, [
    "feature",
    "profile-find",
    "status",
  ]);

  scenario = "preferences-put";
  trace = [];
  const preferencesPut = await request(app)
    .put("/api/leaderboards/preferences")
    .send({ displayName: " Ada " })
    .expect(200);
  emit("preferences-put", preferencesPut, preferences, [
    "feature",
    "normalize-name",
    "policy-transaction",
    "profile-update",
    "status",
  ]);

  const observedAt = new Date().toISOString();
  scenario = "vessel-checkin";
  trace = [];
  const vesselCheckin = await request(app)
    .post("/api/leaderboards/checkins/vessels")
    .send({
      accuracyMeters: 5,
      latitude: 47.2,
      longitude: -122.2,
      observedAt,
      sailingId: "sailing-7",
      vesselId: "12",
    })
    .expect(201);
  emit(
    "vessel-checkin",
    vesselCheckin,
    '{"wsfStatus":{"coreReady":true,"offline":false,"warming":false},"body":{"credited":true,"sailingId":"sailing-7"}}',
    [
      "feature",
      "accurate",
      "vessel",
      "stable-sailing",
      "near-vessel",
      "offshore",
      "transaction",
      "policy-lock",
      "policy-evaluate",
      "checkin-find",
      "checkin-create",
      "status",
    ]
  );

  scenario = "terminal-checkin";
  trace = [];
  const terminalCheckin = await request(app)
    .post("/api/leaderboards/checkins/terminals")
    .send({
      accuracyMeters: 5,
      latitude: 47.1,
      longitude: -122.1,
      observedAt,
      terminalId: "7",
    })
    .expect(201);
  emit(
    "terminal-checkin",
    terminalCheckin,
    '{"wsfStatus":{"coreReady":true,"offline":false,"warming":false},"body":{"credited":true,"notification":{"action":"replace","kind":"checkin","terminalId":"7"}}}',
    [
      "feature",
      "accurate",
      "terminal",
      "inside",
      "outside",
      "routes",
      "transaction",
      "policy-lock",
      "policy-evaluate",
      "presence-find-or-create",
      "presence-reload",
      "terminal-eligibility",
      "checkin-create",
      "presence-update",
      "status",
    ]
  );

  scenario = "terminal-presence";
  trace = [];
  const terminalPresence = await request(app)
    .post("/api/leaderboards/presence/terminals")
    .send({
      accuracyMeters: 5,
      latitude: 47.1,
      longitude: -122.1,
      observedAt,
      terminalId: "7",
    })
    .expect(200);
  emit(
    "terminal-presence",
    terminalPresence,
    '{"wsfStatus":{"coreReady":true,"offline":false,"warming":false},"body":{"recorded":true}}',
    [
      "feature",
      "accurate",
      "terminal",
      "outside",
      "transaction",
      "policy-lock",
      "policy-evaluate",
      "presence-find-or-create",
      "presence-reload",
      "presence-update",
      "status",
    ]
  );

  scenario = "account-delete";
  trace = [];
  const accountDelete = await request(app)
    .delete("/api/leaderboards/account")
    .expect(204);
  assert.equal(accountDelete.text ?? "", "");
  assert.deepEqual(trace, ["feature", "transaction", "anonymize"]);
  process.stdout.write(
    `AUTH_LEADERBOARD_ROUTE\taccount-delete\t204\t\t${trace.join(",")}\n`
  );
}

main().catch((error) => {
  process.stderr.write(`${error.stack}\n`);
  process.exitCode = 1;
});
