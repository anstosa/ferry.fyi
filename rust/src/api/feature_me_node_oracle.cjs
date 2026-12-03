"use strict";

const assert = require("node:assert/strict");
const { readFileSync } = require("node:fs");
const path = require("node:path");
const process = require("node:process");
const { compileFunction } = require("node:vm");

const express = require("express");
const request = require("supertest");
const ts = require("typescript");

const HERE = path.dirname(require.resolve("./feature_me_node_oracle.cjs"));
const REPOSITORY_ROOT = path.resolve(HERE, "../../..");
const SUBJECT = "auth0|tester";
const WSF_STATUS = { coreReady: true, offline: false, warming: false };

let activeCase;
let trace = [];

// transpile one exact TypeScript module with explicit inert dependencies
function loadTypeScript(relativePath, dependencies) {
  const filename = path.join(REPOSITORY_ROOT, relativePath);
  const result = ts.transpileModule(readFileSync(filename, "utf8"), {
    compilerOptions: {
      esModuleInterop: true,
      module: ts.ModuleKind.CommonJS,
      target: ts.ScriptTarget.ES2022,
    },
    fileName: filename,
    reportDiagnostics: true,
  });
  // reject syntax errors in current source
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
    // reject an unreviewed runtime dependency
    if (!Object.hasOwn(dependencies, specifier)) {
      throw new Error(`unreviewed feature oracle dependency: ${specifier}`);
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

// map one fixture state to the current model projection
function featureRow(state, name, defaults) {
  switch (state) {
    case "missing":
      return { ...defaults, name };
    case "on":
      return { enabled: true, killSwitch: false, name };
    case "off":
      return { enabled: false, killSwitch: false, name };
    case "kill":
      return { enabled: true, killSwitch: true, name };
    case "error":
      throw new Error(`private ${name} feature read failed`);
    default:
      throw new Error(`unknown feature fixture state: ${state}`);
  }
}

// select one per-flag fixture column
function stateFor(name, automaticKey, parentKey) {
  return name === "leaderboards"
    ? activeCase[parentKey]
    : activeCase[automaticKey];
}

const FeatureFlag = {
  // emulate only the exact current find-or-create operation
  async findOrCreate({ defaults, where }) {
    trace.push(`flag:${where.name}`);
    const state = stateFor(where.name, "automatic", "parent");
    return [featureRow(state, where.name, defaults), state === "missing"];
  },
};

const FeatureFlagAllowlist = {
  // emulate only the exact current subject membership lookup
  async findOne({ where }) {
    assert.equal(where.subject, SUBJECT);
    trace.push(`allow:${where.name}`);
    const state = stateFor(where.name, "automaticAllow", "parentAllow");
    // preserve a private allowlist failure
    if (state === "error") {
      throw new Error(`private ${where.name} allowlist read failed`);
    }
    // return one opaque row only for explicit membership
    if (state === "yes") return { subject: SUBJECT };
    if (state === "no") return null;
    throw new Error(`unexpected allowlist read for state ${state}`);
  },
};

const leaderboardFlags = loadTypeScript("server/lib/leaderboardFlags.ts", {
  "~/lib/leaderboardAutomaticPolicy": {
    AUTOMATIC_LEADERBOARD_CHECKINS_FLAG: "automaticLeaderboardCheckins",
    LEADERBOARDS_FLAG: "leaderboards",
    advanceServerPolicyGeneration() {
      throw new Error("mutation helper called by feature-me oracle");
    },
    withLeaderboardAutomaticPolicyTransaction() {
      throw new Error("transaction helper called by feature-me oracle");
    },
  },
  "~/models/FeatureFlag": { FeatureFlag },
  "~/models/FeatureFlagAllowlist": { FeatureFlagAllowlist },
});

const featureController = loadTypeScript("server/controllers/api/features.ts", {
  "./auth": {
    // publish only one already authenticated fixture subject
    requireAuth(expressRequest, response, next) {
      // preserve the route's required-auth placement
      if (expressRequest.get("authorization") !== "Bearer tester") {
        response.status(401).send({ error: "Unauthorized" });
        return;
      }
      response.locals.user = { sub: SUBJECT };
      next();
    },
  },
  "~/lib/leaderboardFlags": leaderboardFlags,
  express,
});

const httpApiPolicy = loadTypeScript("server/lib/httpApiPolicy.ts", {
  "./wsf/api": { getWsfStatus: () => WSF_STATUS },
  cors: require("cors"),
  "express-rate-limit": require("express-rate-limit"),
  "shared/lib/sailingRecommendationResponse": {
    unavailableRecommendation() {
      throw new Error("recommendation helper called by feature-me oracle");
    },
  },
});

const { httpCachePolicy } = loadTypeScript("server/lib/httpCachePolicy.ts", {});

// build only the current boundaries reached by this route
function createApp() {
  const app = express();
  app.set("etag", "strong");
  app.use(httpCachePolicy);
  app.use("/api", httpApiPolicy.wrapApiResponse);
  app.use("/api/features", featureController.featureRouter);
  app.use(httpApiPolicy.apiErrorHandler);
  return app;
}

// parse the cross-language fixture without widening its schema
function readCases() {
  const lines = readFileSync(path.join(HERE, "feature_me_cases.tsv"), "utf8")
    .trimEnd()
    .split("\n");
  const header = lines.shift();
  assert.equal(
    header,
    "case\tmethod\tparent\tparent_allow\tautomatic\tautomatic_allow\tstatus\tcontent_length\tx_robots_tag\tbody\ttrace"
  );
  // bind every declared fixture column
  return lines.map((line) => {
    const fields = line.split("\t");
    assert.equal(fields.length, 11);
    const [
      name,
      method,
      parent,
      parentAllow,
      automatic,
      automaticAllow,
      status,
      contentLength,
      xRobotsTag,
      body,
      expectedTrace,
    ] = fields;
    return {
      automatic,
      automaticAllow,
      body,
      contentLength,
      expectedTrace,
      method,
      name,
      parent,
      parentAllow,
      status: Number(status),
      xRobotsTag,
    };
  });
}

// compare current controller and service closures with every fixture row
async function main() {
  const app = createApp();
  const cases = readCases();
  // execute one isolated authenticated request per case
  for (const scenario of cases) {
    activeCase = scenario;
    trace = [];
    const agent = request(app);
    const send =
      scenario.method === "GET"
        ? agent.get.bind(agent)
        : agent.head.bind(agent);
    const response = await send("/api/features/me")
      .set("Authorization", "Bearer tester")
      .expect(scenario.status);
    assert.equal(
      response.headers["content-type"],
      "application/json; charset=utf-8",
      scenario.name
    );
    assert.equal(response.headers["cache-control"], "no-store", scenario.name);
    assert.equal(
      response.headers["cdn-cache-control"],
      "no-store",
      scenario.name
    );
    assert.equal(
      response.headers["surrogate-control"],
      "no-store",
      scenario.name
    );
    assert.equal(
      response.headers["content-length"],
      scenario.contentLength,
      scenario.name
    );
    assert.equal(
      response.headers["x-robots-tag"],
      scenario.xRobotsTag === "-" ? undefined : scenario.xRobotsTag,
      scenario.name
    );
    assert.equal(
      response.text ?? "",
      scenario.body === "@empty" ? "" : scenario.body,
      scenario.name
    );
    assert.equal(trace.join(","), scenario.expectedTrace, scenario.name);
  }
  process.stdout.write(`node feature-me parity: ${cases.length} cases\n`);
}

// surface the exact oracle failure
main().catch((error) => {
  process.stderr.write(`${error.stack}\n`);
  process.exitCode = 1;
});
