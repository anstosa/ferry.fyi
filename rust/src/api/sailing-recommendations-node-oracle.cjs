"use strict";

const assert = require("node:assert/strict");
const { readFileSync } = require("node:fs");
const path = require("node:path");
const process = require("node:process");
const { compileFunction } = require("node:vm");

const express = require("express");
const request = require("supertest");
const ts = require("typescript");

const HERE = path.dirname(
  require.resolve("./sailing-recommendations-node-oracle.cjs")
);
const REPOSITORY_ROOT = path.resolve(HERE, "../../..");
const NOW = 1_800_000_000;

let activeCase;
let observedComputeCalls = [];
let observedControllerParseCalls = 0;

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

const addressSuggestions = loadTypeScript(
  "shared/contracts/addressSuggestions.ts",
  {}
);
const boardingRules = loadTypeScript("shared/data/boardingRules.ts", {
  "shared/contracts/sailingRecommendations": {},
  "shared/data/route-terminal-ids.json": JSON.parse(
    readFileSync(
      path.join(REPOSITORY_ROOT, "shared/data/route-terminal-ids.json"),
      "utf8"
    )
  ),
});
const recommendationResponse = loadTypeScript(
  "shared/lib/sailingRecommendationResponse.ts",
  { "shared/contracts/sailingRecommendations": {} }
);
const recommendationService = loadTypeScript(
  "server/services/public/sailingRecommendations.ts",
  {
    "../../lib/fillTiming": {},
    "../../lib/googleRoutes": {},
    "../../lib/logger": { default: { info() {}, warn() {} } },
    "../../lib/sailingChance": { createTravelUncertainty() {} },
    "../../lib/sailingRecommendations": {
      buildRecommendationBands() {},
      buildSailingAssessments() {},
    },
    "../../lib/terminalLocations": {
      terminalLocationService: { getBooth() {} },
    },
    "shared/contracts/addressSuggestions": addressSuggestions,
    "shared/contracts/sailingRecommendations": {},
    "shared/contracts/schedules": {},
    "shared/data/boardingRules": boardingRules,
    "shared/lib/sailingRecommendationResponse": recommendationResponse,
    "shared/lib/sailingRecommendationRevision": {
      getCapacityWatermark() {},
      getLegacySailingRecommendationRevision() {},
      getRecommendationServiceDate() {},
      getSailingRecommendationRevision() {},
    },
  }
);

const controllerService = {
  ...recommendationService,
  // retain the actual parser while exposing whether the controller reached it
  parseSailingRecommendationRequest(value) {
    observedControllerParseCalls += 1;
    return recommendationService.parseSailingRecommendationRequest(value);
  },
  // inject one typed compute effect while retaining the actual controller closure
  createSailingRecommendationService() {
    return async (input, version) => {
      observedComputeCalls.push({ input, version });
      // reject with private detail for the shared error boundary
      if (activeCase.bodyKind === "internal-error") {
        throw new Error("private recommendation compute detail");
      }
      return recommendationResponse.unavailableRecommendation(
        input.mode,
        "configuration-unavailable",
        NOW
      );
    };
  },
};

const recommendationController = loadTypeScript(
  "server/controllers/api/sailingRecommendations.ts",
  {
    "../../services/public/sailingRecommendations": controllerService,
    "express-rate-limit": require("express-rate-limit"),
    express,
  }
);
const httpApiPolicy = loadTypeScript("server/lib/httpApiPolicy.ts", {
  "./wsf/api": {
    getWsfStatus() {
      return { coreReady: true, offline: false, warming: false };
    },
  },
  cors: require("cors"),
  "express-rate-limit": require("express-rate-limit"),
  "shared/lib/sailingRecommendationResponse": recommendationResponse,
});
const { httpCachePolicy } = loadTypeScript("server/lib/httpCachePolicy.ts", {});

// construct one exact synthetic body case
function requestBody(kind) {
  const base = {
    arrivingTerminalId: "5",
    bufferMinutes: 5,
    departingTerminalId: "14",
    mode: "drive",
    origin: { address: "  Synthetic origin  ", kind: "address" },
  };
  switch (kind) {
    case "address":
      return base;
    case "address-walk":
      return { ...base, mode: "walk" };
    case "bad-address":
      return { ...base, origin: { address: "bad\ninput", kind: "address" } };
    case "bad-coordinates":
      return {
        ...base,
        origin: { kind: "coordinates", latitude: 0, longitude: 0 },
      };
    case "bad-place":
      return {
        ...base,
        origin: { kind: "place", placeId: "bad\nidentifier" },
      };
    case "coordinates":
      return {
        ...base,
        mode: "walk",
        origin: { kind: "coordinates", latitude: 47.95, longitude: -122.3 },
      };
    case "extra":
      return { ...base, destination: { latitude: 0, longitude: 0 } };
    case "fractional-buffer":
      return { ...base, bufferMinutes: 1.5 };
    case "place":
      return {
        ...base,
        mode: "transit",
        origin: { kind: "place", placeId: "ChIJ_synthetic" },
      };
    case "route":
      return { ...base, departingTerminalId: "999" };
    default:
      throw new Error(`unknown recommendation request body: ${kind}`);
  }
}

// preserve limiter ordering and its exact mode fallback
function syntheticDailyLimiter(requestValue, response, next) {
  if (activeCase.admission === "limiter-error") {
    next(new Error("private limiter detail"));
    return;
  }
  if (activeCase.admission === "limited") {
    const mode =
      recommendationService.parseSailingRecommendationRequest(requestValue.body)
        ?.mode ?? "drive";
    response.set({
      "Cache-Control": "no-store",
      "X-Robots-Tag": "noindex, noarchive",
    });
    response
      .status(429)
      .send(
        recommendationResponse.unavailableRecommendation(
          mode,
          "provider-quota-unavailable",
          NOW
        )
      );
    return;
  }
  next();
}

// mount only the actual boundaries reached by recommendation posts
function createApp() {
  const app = express();
  app.set("etag", "strong");
  app.use(express.json());
  app.use(httpCachePolicy);
  app.use("/api", httpApiPolicy.wrapApiResponse);
  app.use(
    "/api/sailing-recommendations",
    recommendationController.createSailingRecommendationRouter({
      rateLimiter: syntheticDailyLimiter,
    })
  );
  app.use(httpApiPolicy.apiErrorHandler);
  return app;
}

// parse one cross-language fixture without widening its schema
function readCases() {
  const lines = readFileSync(
    path.join(HERE, "sailing_recommendation_cases.tsv"),
    "utf8"
  )
    .trimEnd()
    .split("\n");
  const header = lines.shift();
  assert.equal(
    header,
    "case\tpath\tadmission\tbody\tstatus\tx_robots_tag\tbody_kind\tenvelope\tcompute_calls\tmode\tversion\torigin_value"
  );
  // bind every declared fixture column
  return lines.map((line) => {
    const fields = line.split("\t");
    assert.equal(fields.length, 12);
    const [
      name,
      requestPath,
      admission,
      body,
      status,
      xRobotsTag,
      bodyKind,
      envelope,
      computeCalls,
      mode,
      version,
      originValue,
    ] = fields;
    return {
      admission,
      body,
      bodyKind,
      computeCalls: Number(computeCalls),
      envelope,
      mode,
      name,
      originValue,
      requestPath,
      status: Number(status),
      version,
      xRobotsTag,
    };
  });
}

// return the stable status observed by the api wrapper
function getWsfStatus() {
  return { coreReady: true, offline: false, warming: false };
}

// compare actual controller and parser closures with every shared fixture row
async function main() {
  const app = createApp();
  const cases = readCases();
  // execute one isolated synthetic request per case
  for (const scenario of cases) {
    activeCase = scenario;
    observedComputeCalls = [];
    observedControllerParseCalls = 0;
    const response = await request(app)
      .post(scenario.requestPath)
      .send(requestBody(scenario.body))
      .expect(scenario.status);
    assert.equal(
      observedComputeCalls.length,
      scenario.computeCalls,
      scenario.name
    );
    assert.equal(
      observedControllerParseCalls,
      scenario.admission === "admitted" ? 1 : 0,
      scenario.name
    );
    // inspect normalized compute inputs only when the effect was reached
    if (observedComputeCalls.length === 1) {
      const call = observedComputeCalls[0];
      assert.equal(call.input.mode, scenario.mode, scenario.name);
      assert.equal(call.version, scenario.version, scenario.name);
      if (call.input.origin.kind === "address") {
        assert.equal(call.input.origin.address, scenario.originValue);
      } else if (call.input.origin.kind === "coordinates") {
        assert.equal(
          `${call.input.origin.latitude},${call.input.origin.longitude}`,
          scenario.originValue
        );
      } else {
        assert.equal(call.input.origin.placeId, scenario.originValue);
      }
    }
    assert.equal(response.headers["cache-control"], "no-store");
    assert.equal(response.headers["cdn-cache-control"], "no-store");
    assert.equal(response.headers["surrogate-control"], "no-store");
    assert.equal(
      response.headers["content-type"],
      "application/json; charset=utf-8"
    );
    assert.equal(response.headers["x-robots-tag"], scenario.xRobotsTag);
    const body = response.body.body;
    switch (scenario.bodyKind) {
      case "internal-error":
        assert.deepEqual(body, { error: "internal_error" }, scenario.name);
        break;
      case "invalid-request":
        assert.deepEqual(body, { error: "invalid_request" }, scenario.name);
        break;
      case "quota":
        assert.equal(body.mode, scenario.mode, scenario.name);
        assert.equal(
          body.outcome.reason,
          "provider-quota-unavailable",
          scenario.name
        );
        break;
      case "recommendation":
        assert.equal(body.mode, scenario.mode, scenario.name);
        assert.equal(
          body.outcome.reason,
          "configuration-unavailable",
          scenario.name
        );
        break;
      default:
        throw new Error(
          `unknown recommendation body kind: ${scenario.bodyKind}`
        );
    }
    const expectedEnvelope =
      scenario.envelope === "error-handler"
        ? { body, wsfStatus: getWsfStatus() }
        : { wsfStatus: getWsfStatus(), body };
    assert.deepEqual(response.body, expectedEnvelope, scenario.name);
    assert.equal(response.text, JSON.stringify(expectedEnvelope), scenario.name);
  }
  process.stdout.write(
    `node sailing recommendation parity: ${cases.length} cases\n`
  );
}

// surface the exact oracle failure
main().catch((error) => {
  process.stderr.write(`${error.stack}\n`);
  process.exitCode = 1;
});
