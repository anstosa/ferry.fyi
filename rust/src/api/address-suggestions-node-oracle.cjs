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
  require.resolve("./address-suggestions-node-oracle.cjs")
);
const REPOSITORY_ROOT = path.resolve(HERE, "../../..");
const AVAILABLE_RESPONSE = {
  available: true,
  suggestions: [
    {
      address: "Synthetic address, Seattle, WA",
      placeId: "ChIJ_synthetic",
      primaryText: "Synthetic address",
      secondaryText: "Seattle, WA",
    },
  ],
};

let activeCase;
let observedProcessChecks = 0;
let observedProviderInputs = [];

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

const addressContract = loadTypeScript(
  "shared/contracts/addressSuggestions.ts",
  {}
);
const googlePlaces = loadTypeScript("server/lib/googlePlaces.ts", {
  "./googleRoutes": {},
  "./googleRoutesUsage": {
    googleRoutesUsageStore: {
      complete() {},
      open() {},
    },
  },
  "./logger": { info() {} },
  "shared/contracts/addressSuggestions": addressContract,
});
const addressController = loadTypeScript(
  "server/controllers/api/addressSuggestions.ts",
  {
    "../../lib/googlePlaces": googlePlaces,
    "../../services/public/sailingRecommendations": {
      createRecommendationCallLimiter() {
        return () => true;
      },
    },
    "express-rate-limit": require("express-rate-limit"),
    "shared/contracts/addressSuggestions": {},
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
  "shared/lib/sailingRecommendationResponse": {
    unavailableRecommendation() {
      throw new Error("recommendation helper reached by address oracle");
    },
  },
});
const { httpCachePolicy } = loadTypeScript("server/lib/httpCachePolicy.ts", {});

// construct one exact synthetic body case
function requestBody(kind) {
  switch (kind) {
    case "control":
      return { input: "abc\n" };
    case "extra":
      return { extra: "private", input: "Seattle" };
    case "null":
      return null;
    case "short":
      return { input: "ab" };
    case "unicode-199":
      return { input: `${"😀".repeat(98)}abc` };
    case "unicode-201":
      return { input: `${"😀".repeat(99)}abc` };
    case "valid":
      return { input: " Seattle " };
    default:
      throw new Error(`unknown address body fixture: ${kind}`);
  }
}

// preserve daily limiter behavior before route validation
function dailyLimiter(_request, response, next) {
  if (activeCase.dailyAdmission === "failed") {
    next(new Error("private daily limiter detail"));
    return;
  }
  if (activeCase.dailyAdmission === "limited") {
    response.status(429).send({ available: false, suggestions: [] });
    return;
  }
  next();
}

// expose only the synchronous process admission effect
function admitCall() {
  observedProcessChecks += 1;
  // reject without exposing private limiter state
  if (activeCase.processAdmission === "failed") {
    throw new Error("private process limiter detail");
  }
  return activeCase.processAdmission === "admitted";
}

// expose only a sanitized provider response effect
async function autocomplete(input) {
  observedProviderInputs.push(input);
  // reject without exposing private provider state
  if (activeCase.provider === "failed") {
    throw new Error("private places provider detail");
  }
  if (activeCase.provider === "available") {
    return AVAILABLE_RESPONSE;
  }
  if (activeCase.provider === "empty") {
    return { available: true, suggestions: [] };
  }
  return { available: false, suggestions: [] };
}

// mount only the actual boundaries reached by address suggestion posts
function createApp() {
  const app = express();
  app.set("etag", "strong");
  app.use(express.json());
  app.use(httpCachePolicy);
  app.use("/api", httpApiPolicy.wrapApiResponse);
  app.use(
    "/api/sailing-recommendations/address-suggestions",
    addressController.createAddressSuggestionRouter({
      admitCall,
      autocomplete,
      rateLimiter: dailyLimiter,
    })
  );
  app.use(httpApiPolicy.apiErrorHandler);
  return app;
}

// parse one cross-language fixture without widening its schema
function readCases() {
  const lines = readFileSync(
    path.join(HERE, "address_suggestion_cases.tsv"),
    "utf8"
  )
    .trimEnd()
    .split("\n");
  const header = lines.shift();
  assert.equal(
    header,
    "case\tdaily_admission\tprocess_admission\tbody\tprovider\tstatus\tbody_kind\tenvelope\tprocess_checks\tprovider_calls\tnormalized"
  );
  // bind every declared fixture column
  return lines.map((line) => {
    const fields = line.split("\t");
    assert.equal(fields.length, 11);
    const [
      name,
      dailyAdmission,
      processAdmission,
      body,
      provider,
      status,
      bodyKind,
      envelope,
      processChecks,
      providerCalls,
      normalized,
    ] = fields;
    return {
      body,
      bodyKind,
      dailyAdmission,
      envelope,
      name,
      normalized,
      processAdmission,
      processChecks: Number(processChecks),
      provider,
      providerCalls: Number(providerCalls),
      status: Number(status),
    };
  });
}

// return the stable status observed by the api wrapper
function getWsfStatus() {
  return { coreReady: true, offline: false, warming: false };
}

// compare actual controller and parser closures with every shared fixture row
async function main() {
  const configOrder = [];
  const closedAutocomplete = googlePlaces.createGooglePlacesAutocomplete({
    apiKey() {
      configOrder.push("api-key");
      return "fixture-key";
    },
    enabled() {
      configOrder.push("enabled");
      return false;
    },
    fetchImpl() {
      throw new Error("closed autocomplete must not fetch");
    },
  });
  assert.deepEqual(await closedAutocomplete("Seattle"), {
    available: false,
    suggestions: [],
  });
  assert.deepEqual(configOrder, ["api-key", "enabled"]);
  const app = createApp();
  const cases = readCases();
  // execute one isolated synthetic request per case
  for (const scenario of cases) {
    activeCase = scenario;
    observedProcessChecks = 0;
    observedProviderInputs = [];
    const response = await request(app)
      .post("/api/sailing-recommendations/address-suggestions")
      .send(requestBody(scenario.body))
      .expect(scenario.status);
    assert.equal(observedProcessChecks, scenario.processChecks, scenario.name);
    assert.equal(
      observedProviderInputs.length,
      scenario.providerCalls,
      scenario.name
    );
    // inspect only the normalized ephemeral input passed to the provider
    if (observedProviderInputs.length === 1) {
      const expected =
        scenario.normalized === "unicode-199"
          ? `${"😀".repeat(98)}abc`
          : scenario.normalized;
      assert.equal(observedProviderInputs[0], expected, scenario.name);
    }
    assert.equal(response.headers["cache-control"], "no-store");
    assert.equal(response.headers["cdn-cache-control"], "no-store");
    assert.equal(response.headers["surrogate-control"], "no-store");
    assert.equal(
      response.headers["content-type"],
      "application/json; charset=utf-8"
    );
    assert.equal(response.headers["x-robots-tag"], "noindex, noarchive");
    const body = response.body.body;
    switch (scenario.bodyKind) {
      case "available":
        assert.deepEqual(body, AVAILABLE_RESPONSE, scenario.name);
        break;
      case "empty":
        assert.deepEqual(
          body,
          { available: true, suggestions: [] },
          scenario.name
        );
        break;
      case "internal-error":
        assert.deepEqual(body, { error: "internal_error" }, scenario.name);
        break;
      case "invalid-request":
        assert.deepEqual(body, { error: "invalid_request" }, scenario.name);
        break;
      case "unavailable":
        assert.deepEqual(
          body,
          { available: false, suggestions: [] },
          scenario.name
        );
        break;
      default:
        throw new Error(`unknown address response body: ${scenario.bodyKind}`);
    }
    const expectedEnvelope =
      scenario.envelope === "error-handler"
        ? { body, wsfStatus: getWsfStatus() }
        : { wsfStatus: getWsfStatus(), body };
    assert.deepEqual(response.body, expectedEnvelope, scenario.name);
    assert.equal(response.text, JSON.stringify(expectedEnvelope), scenario.name);
  }
  process.stdout.write(
    `node address suggestion parity: ${cases.length} cases\n`
  );
}

// surface the exact oracle failure
main().catch((error) => {
  process.stderr.write(`${error.stack}\n`);
  process.exitCode = 1;
});
