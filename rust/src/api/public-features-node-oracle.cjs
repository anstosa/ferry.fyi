"use strict";

const assert = require("node:assert/strict");
const { readFileSync } = require("node:fs");
const path = require("node:path");
const process = require("node:process");
const { compileFunction } = require("node:vm");

const express = require("express");
const request = require("supertest");
const ts = require("typescript");

const HERE = path.dirname(require.resolve("./public-features-node-oracle.cjs"));
const REPOSITORY_ROOT = path.resolve(HERE, "../../..");
const WSF_STATUS = { coreReady: true, offline: false, warming: false };

let activeCase;
let observedReads = [];

// transpile one exact typescript module with explicit inert dependencies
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

// map one fixture state to a synthetic current model row
function featureRow(state, name, defaults) {
  // preserve current find-or-create defaults
  if (state === "missing") {
    return { ...defaults, name };
  }
  // inject one private database failure
  if (state === "error") {
    throw new Error(`private ${name} database detail`);
  }
  // retain enabled and kill precedence inputs
  if (state === "on") return { enabled: true, killSwitch: false, name };
  if (state === "off") return { enabled: false, killSwitch: false, name };
  if (state === "kill") return { enabled: true, killSwitch: true, name };
  throw new Error(`unknown fixture state: ${state}`);
}

const FeatureFlag = {
  // emulate only the exact current model operation
  async findOrCreate({ defaults, where }) {
    observedReads.push(where.name);
    const state =
      where.name === "leaderboards"
        ? activeCase.leaderboards
        : activeCase.automatic;
    return [featureRow(state, where.name, defaults), state === "missing"];
  },
};

const leaderboardFlags = loadTypeScript("server/lib/leaderboardFlags.ts", {
  "~/lib/leaderboardAutomaticPolicy": {
    AUTOMATIC_LEADERBOARD_CHECKINS_FLAG: "automaticLeaderboardCheckins",
    LEADERBOARDS_FLAG: "leaderboards",
    advanceServerPolicyGeneration() {
      throw new Error("mutation helper called by public read oracle");
    },
    withLeaderboardAutomaticPolicyTransaction() {
      throw new Error("policy transaction called by public read oracle");
    },
  },
  "~/models/FeatureFlag": { FeatureFlag },
  "~/models/FeatureFlagAllowlist": {
    FeatureFlagAllowlist: {
      findAll() {
        throw new Error("allowlist read called by anonymous public oracle");
      },
      findOne() {
        throw new Error("allowlist read called by anonymous public oracle");
      },
    },
  },
});

const featureController = loadTypeScript("server/controllers/api/features.ts", {
  "./auth": {
    requireAuth(_request, _response, next) {
      next();
    },
  },
  "~/lib/leaderboardFlags": leaderboardFlags,
  express,
});

// observe the final ordinary API wrapper read after both feature operations
function getWsfStatus() {
  observedReads.push("status");
  return WSF_STATUS;
}

const httpApiPolicy = loadTypeScript("server/lib/httpApiPolicy.ts", {
  "./wsf/api": { getWsfStatus },
  cors: require("cors"),
  "express-rate-limit": require("express-rate-limit"),
  "shared/lib/sailingRecommendationResponse": {
    unavailableRecommendation() {
      throw new Error("recommendation helper called by feature oracle");
    },
  },
});

const { httpCachePolicy } = loadTypeScript("server/lib/httpCachePolicy.ts", {});

// build only the actual boundaries reached by this public route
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
  const lines = readFileSync(
    path.join(HERE, "public_features_cases.tsv"),
    "utf8"
  )
    .trimEnd()
    .split("\n");
  const header = lines.shift();
  assert.equal(
    header,
    "case\tmethod\tleaderboards\tautomatic\tstatus\tcontent_length\tx_robots_tag\tbody"
  );
  // bind every declared fixture column
  return lines.map((line) => {
    const fields = line.split("\t");
    assert.equal(fields.length, 8);
    const [
      name,
      method,
      leaderboards,
      automatic,
      status,
      contentLength,
      xRobotsTag,
      body,
    ] = fields;
    return {
      automatic,
      body,
      contentLength,
      leaderboards,
      method,
      name,
      status: Number(status),
      xRobotsTag,
    };
  });
}

// compare actual current node modules with every shared fixture row
async function main() {
  const app = createApp();
  const cases = readCases();
  const routeLines = [];
  // execute one isolated synthetic request per case
  for (const scenario of cases) {
    activeCase = scenario;
    observedReads = [];
    const agent = request(app);
    const send =
      scenario.method === "GET"
        ? agent.get.bind(agent)
        : agent.head.bind(agent);
    const response = await send("/api/features").expect(scenario.status);
    assert.deepEqual([...observedReads].slice(0, 2).sort(), [
      "automaticLeaderboardCheckins",
      "leaderboards",
    ]);
    assert.equal(observedReads.at(-1), "status");
    assert.equal(
      response.headers["content-type"],
      "application/json; charset=utf-8"
    );
    assert.equal(response.headers["cache-control"], "no-store");
    assert.equal(response.headers["cdn-cache-control"], "no-store");
    assert.equal(response.headers["surrogate-control"], "no-store");
    assert.equal(response.headers["content-length"], scenario.contentLength);
    assert.equal(
      response.headers["x-robots-tag"],
      scenario.xRobotsTag === "-" ? undefined : scenario.xRobotsTag
    );
    assert.equal(
      response.text ?? "",
      scenario.body === "@empty" ? "" : scenario.body,
      scenario.name
    );
    routeLines.push(
      [
        "case",
        scenario.name,
        observedReads.join(","),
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
  }
  process.stdout.write(
    `public feature route oracle begin\n${routeLines.join("\n")}\npublic feature route oracle end\n`
  );
  process.stdout.write(`node public features parity: ${cases.length} cases\n`);
}

// surface the exact oracle failure
main().catch((error) => {
  process.stderr.write(`${error.stack}\n`);
  process.exitCode = 1;
});
