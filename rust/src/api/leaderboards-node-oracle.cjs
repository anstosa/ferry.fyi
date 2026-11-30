"use strict";

const assert = require("node:assert/strict");
const { readFileSync } = require("node:fs");
const path = require("node:path");
const process = require("node:process");
const { URL } = require("node:url");
const { compileFunction } = require("node:vm");

const express = require("express");
const request = require("supertest");
const ts = require("typescript");

const HERE = path.dirname(require.resolve("./leaderboards-node-oracle.cjs"));
const REPOSITORY_ROOT = path.resolve(HERE, "../../..");
const WSF_STATUS = { coreReady: true, offline: false, warming: false };

let activeCase;
let observedFeatureReads = 0;
let observedAuthReads = 0;
let observedPrivateFeatureReads = 0;
let observedProfileReads = 0;
let observedRankingReads = 0;
let observedSupporterReads = 0;
let observedRankingOptions;
let observedSupporterSubjects = [];
let observedTrace = [];

// transpile one exact typescript module with explicit inert dependencies
function loadTypeScript(relativePath, dependencies) {
  const filename = path.join(REPOSITORY_ROOT, relativePath);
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
  // reject syntax errors in the current source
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
  const exports = module.exports;
  // admit only reviewed module dependencies
  function load(specifier) {
    if (!Object.hasOwn(dependencies, specifier)) {
      throw new Error(`unreviewed oracle dependency: ${specifier}`);
    }
    return dependencies[specifier];
  }
  compileFunction(
    result.outputText,
    ["exports", "require", "module", "__filename", "__dirname"],
    { filename }
  )(exports, load, module, filename, path.dirname(filename));
  return module.exports;
}

// return the stable status observed by response middleware
function getWsfStatus() {
  observedTrace.push("status");
  return WSF_STATUS;
}

// create ordered aggregate rows for one service state
function rankingRows(state) {
  switch (state) {
    case "empty":
      return [];
    case "mixed":
      return Array.from({ length: 12 }, (_value, index) => ({
        score: String(20 - index),
        subject: `subject-${index}`,
      }));
    case "simple":
      return [{ score: "3", subject: "subject-vessel" }];
    default:
      throw new Error(`unused leaderboard row state reached: ${state}`);
  }
}

// create privacy projection rows for one service state
function profileRows(state) {
  switch (state) {
    case "mixed":
      return [
        {
          displayName: "Ada Lovelace",
          optedOut: false,
          subject: "subject-0",
          supporterBadgePreferenceSet: false,
          supporterBadgeVisible: false,
        },
        {
          displayName: "Hidden Person",
          optedOut: true,
          subject: "subject-1",
          supporterBadgePreferenceSet: false,
          supporterBadgeVisible: true,
        },
        {
          displayName: "   ",
          optedOut: false,
          subject: "subject-2",
          supporterBadgePreferenceSet: true,
          supporterBadgeVisible: false,
        },
      ];
    case "none":
      return [];
    case "simple":
      return [
        {
          displayName: "  Grace   Hopper ",
          optedOut: false,
          subject: "subject-vessel",
          supporterBadgePreferenceSet: true,
          supporterBadgeVisible: true,
        },
      ];
    default:
      throw new Error(`unused leaderboard profile state reached: ${state}`);
  }
}

const checkinModel = {
  // expose only the grouped read used by the public service
  async findAll(options) {
    observedRankingReads += 1;
    observedRankingOptions = options;
    observedTrace.push("rows");
    // reject with private detail for the ordinary error boundary
    if (activeCase.rows === "error") {
      throw new Error("private leaderboard database detail");
    }
    return rankingRows(activeCase.rows);
  },
};

const profileModel = {
  // expose only the subject projection read used by the public service
  async findAll() {
    observedProfileReads += 1;
    observedTrace.push("profiles");
    // reject with private detail for the ordinary error boundary
    if (activeCase.profiles === "error") {
      throw new Error("private profile database detail");
    }
    return profileRows(activeCase.profiles);
  },
};

const leaderboardHelpers = loadTypeScript("server/lib/leaderboards.ts", {
  "node:crypto": require("node:crypto"),
  "shared/contracts/leaderboards": {},
  luxon: require("luxon"),
});

const publicLeaderboardService = loadTypeScript(
  "server/services/public/leaderboards.ts",
  {
    "../../lib/leaderboards": leaderboardHelpers,
    "~/lib/db": {
      db: {
        col: (value) => value,
        fn: (name, value) => `${name}(${value})`,
        literal: (value) => value,
      },
    },
    "~/lib/leaderboardFlags": {
      async leaderboardsEnabled() {
        observedFeatureReads += 1;
        observedTrace.push("feature");
        // reject without exposing one private flag failure
        if (activeCase.feature === "error") {
          throw new Error("private feature database detail");
        }
        return activeCase.feature === "enabled";
      },
    },
    "~/lib/supporter": {
      async getActiveSupporterSubjects(subjects) {
        observedSupporterReads += 1;
        observedSupporterSubjects = subjects;
        observedTrace.push("supporters");
        // reject without exposing one private supporter failure
        if (activeCase.supporters === "error") {
          throw new Error("private supporter database detail");
        }
        return activeCase.supporters === "active"
          ? new Set(["subject-0", "subject-vessel"])
          : new Set();
      },
    },
    "~/models/LeaderboardCheckin": { LeaderboardCheckin: checkinModel },
    "~/models/LeaderboardProfile": { LeaderboardProfile: profileModel },
    sequelize: require("sequelize"),
  }
);

class AutomaticEnrollmentError extends Error {}

const inertFunction = () => undefined;
const controllerDependencies = {
  "./auth": {
    // detect any accidental crossing into private route authentication
    requireAuth(_request, _response, next) {
      observedAuthReads += 1;
      next();
    },
  },
  "~/data/noaa-enc-harbour-puget-sound.json": {},
  "~/lib/db": { db: { transaction: inertFunction } },
  "~/lib/leaderboardAutomaticPolicy": {
    advanceServerPolicyGeneration: inertFunction,
    evaluateLeaderboardAutomaticPolicy: inertFunction,
    hasHealthyAutomaticEnrollment: inertFunction,
    lockLeaderboardAutomaticPolicy: inertFunction,
    withLeaderboardAutomaticPolicyTransaction: inertFunction,
  },
  "~/lib/leaderboardFlags": {
    automaticLeaderboardCheckinsEnabledForSubject: inertFunction,
    // detect any accidental use of private subject rollout policy
    leaderboardsEnabledForSubject() {
      observedPrivateFeatureReads += 1;
      return false;
    },
  },
  "~/lib/leaderboardPrivacy": { anonymizeLeaderboardAccount: inertFunction },
  "~/lib/leaderboards": leaderboardHelpers,
  "~/lib/noaaCoastline": { evaluateOffshoreEligibility: inertFunction },
  "~/models/LeaderboardCheckin": { LeaderboardCheckin: checkinModel },
  "~/models/LeaderboardProfile": { LeaderboardProfile: profileModel },
  "~/models/LeaderboardTerminalPresence": {
    LeaderboardTerminalPresence: {},
  },
  "~/models/Route": { Route: {} },
  "~/models/Terminal": { Terminal: {} },
  "~/models/Vessel": { Vessel: {} },
  "~/services/leaderboardAutomaticEnrollment": {
    acknowledgeAutomaticEnrollmentRotation: inertFunction,
    AutomaticEnrollmentError,
    createAutomaticEnrollment: inertFunction,
    disableAutomaticEnrollments: inertFunction,
    listAutomaticEnrollments: inertFunction,
    parseAutomaticEnrollmentBootstrapRequest: inertFunction,
    parseAutomaticEnrollmentHealthUpdate: inertFunction,
    parseAutomaticEnrollmentRotationRequest: inertFunction,
    revokeAutomaticEnrollment: inertFunction,
    rotateAutomaticEnrollmentCredential: inertFunction,
    updateAutomaticEnrollmentHealth: inertFunction,
  },
  "~/services/public/leaderboards": publicLeaderboardService,
  "shared/contracts/leaderboards": {},
  "shared/lib/objects": { isObject: (value) => Boolean(value) },
  express,
  sequelize: require("sequelize"),
};

const leaderboardController = loadTypeScript(
  "server/controllers/api/leaderboards.ts",
  controllerDependencies
);
const httpApiPolicy = loadTypeScript("server/lib/httpApiPolicy.ts", {
  "./wsf/api": { getWsfStatus },
  cors: require("cors"),
  "express-rate-limit": require("express-rate-limit"),
  "shared/lib/sailingRecommendationResponse": {
    unavailableRecommendation() {
      throw new Error("recommendation helper reached by leaderboard oracle");
    },
  },
});
const { httpCachePolicy } = loadTypeScript("server/lib/httpCachePolicy.ts", {});

// mount only actual boundaries reached by public leaderboard routes
function createApp() {
  const app = express();
  app.set("etag", "strong");
  app.use(httpCachePolicy);
  app.use("/api", httpApiPolicy.wrapApiResponse);
  app.use("/api/leaderboards", leaderboardController.leaderboardRouter);
  app.use(httpApiPolicy.apiErrorHandler);
  return app;
}

// parse one cross-language fixture without widening its schema
function readCases() {
  const lines = readFileSync(path.join(HERE, "leaderboards_cases.tsv"), "utf8")
    .trimEnd()
    .split("\n");
  const header = lines.shift();
  assert.equal(
    header,
    "case\tmethod\tpath\tkind\tfeature\trows\tprofiles\tsupporters\tstatus\tx_robots_tag\tbody_kind\tenvelope\tfeature_reads\tranking_reads\tprofile_reads\tsupporter_reads"
  );
  // bind every declared fixture column
  return lines.map((line) => {
    const fields = line.split("\t");
    assert.equal(fields.length, 16);
    const [
      name,
      method,
      requestPath,
      kind,
      feature,
      rows,
      profiles,
      supporters,
      status,
      xRobotsTag,
      bodyKind,
      envelope,
      featureReads,
      rankingReads,
      profileReads,
      supporterReads,
    ] = fields;
    return {
      bodyKind,
      envelope,
      feature,
      featureReads: Number(featureReads),
      kind,
      method,
      name,
      profileReads: Number(profileReads),
      profiles,
      rankingReads: Number(rankingReads),
      requestPath,
      rows,
      status: Number(status),
      supporterReads: Number(supporterReads),
      supporters,
      xRobotsTag,
    };
  });
}

// construct the independently reviewed expected successful board
function expectedLeaderboard(scenario) {
  const entityId = scenario.requestPath.split("?")[0].split("/").at(-1);
  const period = new URL(
    scenario.requestPath,
    "https://ferry.invalid"
  ).searchParams.get("period");
  // retain an empty unknown-entity result without inventing model validation
  if (scenario.rows === "empty") {
    return { entityId, period: period ?? "all", ranks: [] };
  }
  // preserve the vessel label and supporter projection
  if (scenario.rows === "simple") {
    return {
      entityId,
      period: period ?? "all",
      ranks: [
        {
          label: "Grace Hopper",
          rank: 1,
          score: 3,
          supporterBadge: true,
        },
      ],
    };
  }
  return {
    entityId,
    period: "all",
    ranks: [
      { label: "Ada Lovelace", rank: 1, score: 20, supporterBadge: true },
      ...Array.from({ length: 9 }, (_value, index) => ({
        label: "Anonymous",
        rank: index + 2,
        score: 18 - index,
        supporterBadge: false,
      })),
    ],
  };
}

// return one exact public route or error body
function expectedBody(scenario) {
  switch (scenario.bodyKind) {
    case "internal-error":
      return { error: "internal_error" };
    case "invalid-period":
      return { error: "Invalid leaderboard period" };
    case "leaderboard":
      return expectedLeaderboard(scenario);
    case "resource-not-found":
      return { error: "resource_not_found" };
    default:
      throw new Error(`unknown leaderboard body kind: ${scenario.bodyKind}`);
  }
}

// compare current controller and service closures with every shared fixture row
async function main() {
  const app = createApp();
  const cases = readCases();
  const routeLines = [];
  // execute one isolated synthetic request per case
  for (const scenario of cases) {
    activeCase = scenario;
    observedAuthReads = 0;
    observedFeatureReads = 0;
    observedPrivateFeatureReads = 0;
    observedProfileReads = 0;
    observedRankingReads = 0;
    observedSupporterReads = 0;
    observedRankingOptions = undefined;
    observedSupporterSubjects = [];
    observedTrace = [];
    const agent = request(app);
    const send =
      scenario.method === "GET"
        ? agent.get.bind(agent)
        : agent.head.bind(agent);
    const response = await send(scenario.requestPath).expect(scenario.status);
    assert.equal(observedFeatureReads, scenario.featureReads, scenario.name);
    assert.equal(observedAuthReads, 0, scenario.name);
    assert.equal(observedPrivateFeatureReads, 0, scenario.name);
    assert.equal(observedRankingReads, scenario.rankingReads, scenario.name);
    assert.equal(observedProfileReads, scenario.profileReads, scenario.name);
    assert.equal(
      observedSupporterReads,
      scenario.supporterReads,
      scenario.name
    );
    // inspect only the aggregate query when the effect was reached
    if (observedRankingOptions) {
      assert.equal(
        observedRankingOptions.where.entityId,
        scenario.requestPath.split("?")[0].split("/").at(-1)
      );
      assert.equal(observedRankingOptions.where.kind, scenario.kind);
      assert.equal(
        "occurredAt" in observedRankingOptions.where,
        scenario.requestPath.includes("period=month") ||
          scenario.requestPath.includes("period=week")
      );
    }
    // verify supporter filtering without consulting response projection
    if (scenario.profiles === "mixed" && scenario.supporters !== "error") {
      assert.deepEqual(observedSupporterSubjects, ["subject-0"]);
    }
    assert.equal(response.headers["cache-control"], "no-store");
    assert.equal(response.headers["cdn-cache-control"], "no-store");
    assert.equal(response.headers["surrogate-control"], "no-store");
    assert.equal(
      response.headers["content-type"],
      "application/json; charset=utf-8"
    );
    assert.equal(
      response.headers["x-robots-tag"],
      scenario.xRobotsTag === "-" ? undefined : scenario.xRobotsTag,
      scenario.name
    );
    assert.ok(Number(response.headers["content-length"]) > 0, scenario.name);
    routeLines.push(
      [
        "case",
        scenario.name,
        observedTrace.join(","),
        response.status,
        response.headers["cache-control"],
        response.headers["cdn-cache-control"],
        response.headers["surrogate-control"],
        response.headers["x-robots-tag"] ?? "",
        response.headers["content-type"],
        response.headers["content-length"],
        response.headers.etag,
        Buffer.from(response.text ?? "", "utf8").toString("hex"),
      ].join(";")
    );
    // head retains semantic headers but suppresses its serialized body
    if (scenario.method === "HEAD") {
      assert.equal(response.text ?? "", "", scenario.name);
      continue;
    }
    const body = expectedBody(scenario);
    const envelope =
      scenario.envelope === "error-handler"
        ? { body, wsfStatus: WSF_STATUS }
        : { wsfStatus: WSF_STATUS, body };
    assert.deepEqual(response.body, envelope, scenario.name);
  }
  process.stdout.write(
    `public leaderboard route oracle begin\n${routeLines.join("\n")}\npublic leaderboard route oracle end\n`
  );
  process.stdout.write(`node leaderboard parity: ${cases.length} cases\n`);
}

// surface the exact oracle failure
main().catch((error) => {
  process.stderr.write(`${error.stack}\n`);
  process.exitCode = 1;
});
