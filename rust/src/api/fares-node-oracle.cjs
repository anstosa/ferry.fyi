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

const HERE = path.dirname(require.resolve("./fares-node-oracle.cjs"));
const REPOSITORY_ROOT = path.resolve(HERE, "../../..");
const NOW = new Date("2026-07-18T12:00:00.000Z");
const NOW_SECONDS = Math.floor(NOW.getTime() / 1000);
const CALCULATOR_URL = "https://wsdot.wa.gov/ferries/fares/";
const WSF_STATUS = { coreReady: true, offline: false, warming: false };

let activeCase;
let observedCatalogReads = [];
let observedProviderReads = [];
let observedSaves = [];
let observedWarmCalls = [];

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

const fareDefaults = loadTypeScript("shared/lib/fareDefaults.ts", {});

// construct the canonical freshness retained by one fixture response
function freshness(fetchedAt) {
  return {
    fetchedAt,
    policyVersion: "test-v1",
    sourceCacheFlushDate: "generation-1",
    validFrom: "2026-01-01",
    validThrough: "2026-12-31",
  };
}

// construct one empty but complete current catalog
function catalogFixture(input, fetchedAt = NOW_SECONDS) {
  return {
    collectionDescription: null,
    fares: [],
    freshness: freshness(fetchedAt),
    kind: "catalog",
    request: { ...input },
  };
}

// construct one policy-declared no-fare result
function noFareFixture(input) {
  return {
    freshness: freshness(NOW_SECONDS),
    kind: "no-fare",
    message: "No fare is collected in this direction.",
    request: { ...input },
    sourceUrl: "https://example.invalid/no-fare",
  };
}

const catalogStore = {
  // expose only the exact keyed read used by the catalog query service
  async find(input) {
    observedCatalogReads.push({ ...input });
    // preserve database outage fallback to a live lookup
    if (activeCase.cacheState === "error") {
      throw new Error("private fare cache detail");
    }
    // retain explicit cache misses
    if (activeCase.cacheState !== "hit") {
      return undefined;
    }
    return catalogFixture(input, NOW_SECONDS - Number(activeCase.cacheAge));
  },
  // fail if the request route reaches scheduled refresh discovery
  findRefreshCandidates() {
    throw new Error("scheduled fare discovery reached by request oracle");
  },
  // expose best-effort persistence without changing live responses
  async save(result) {
    observedSaves.push(result);
    // preserve cache-write failure tolerance
    if (activeCase.saveState === "error") {
      throw new Error("private fare cache write detail");
    }
  },
};

const quoteStore = {
  // empty catalogs and no-fare defaults never read quote cache in these fixtures
  findExact() {
    throw new Error("quote cache reached by catalog oracle");
  },
  save() {
    throw new Error("quote persistence reached by catalog oracle");
  },
};

const adapter = {
  // serve one reviewed live result after a cache miss
  async getCatalog(input) {
    observedProviderReads.push({ ...input });
    // reject with private provider detail for the ordinary error boundary
    if (activeCase.providerState === "error") {
      throw new Error("private WSDOT fare detail");
    }
    // the no-fare reverse lookup remains unavailable
    if (
      activeCase.providerState === "no-fare" &&
      observedProviderReads.length === 1
    ) {
      return noFareFixture(input);
    }
    if (activeCase.providerState === "catalog") {
      return catalogFixture(input);
    }
    const reason =
      activeCase.providerState === "policy" ? "policy" : "upstream-unavailable";
    return {
      calculatorUrl: CALCULATOR_URL,
      kind: "unavailable",
      reason,
      request: input,
    };
  },
  getQuote() {
    throw new Error("quote provider reached by catalog oracle");
  },
};

const fareService = loadTypeScript("server/services/public/fares.ts", {
  "../../lib/fareCache": {
    warmFareCatalogInBackground(adapterArg, storeArg, input) {
      assert.equal(adapterArg, adapter);
      assert.equal(storeArg, catalogStore);
      observedWarmCalls.push({ ...input });
    },
    warmFareQuoteInBackground() {
      throw new Error("quote warming reached by catalog oracle");
    },
  },
  "../../lib/fares": {
    FARE_CACHE_FRESH_SECONDS: 6 * 60 * 60,
    FARE_CACHE_STALE_SECONDS: 7 * 24 * 60 * 60,
    canonicalFareSelections() {
      throw new Error("fare selections reached by empty catalog oracle");
    },
    sequelizeFareCatalogStore: catalogStore,
    sequelizeFareQuoteStore: quoteStore,
  },
  "../../lib/logger": { warn() {} },
  "../../lib/wsf/fares": {
    createFareAdapter: () => adapter,
  },
  "shared/lib/fareCollectionPolicy": {
    FARE_COLLECTION_POLICY: [],
    validateFareCollectionPolicy() {
      throw new Error("fare policy reached by catalog oracle");
    },
  },
  "shared/lib/fareDefaults": fareDefaults,
});

const fareController = loadTypeScript("server/controllers/api/fares.ts", {
  "~/lib/wsf/fares": {
    WSDOT_FARE_CALCULATOR_URL: CALCULATOR_URL,
    createFareAdapter: () => adapter,
  },
  "~/services/public/fares": fareService,
  express,
  "express-rate-limit": require("express-rate-limit"),
});

const httpApiPolicy = loadTypeScript("server/lib/httpApiPolicy.ts", {
  "./wsf/api": { getWsfStatus: () => WSF_STATUS },
  cors: require("cors"),
  "express-rate-limit": require("express-rate-limit"),
  "shared/lib/sailingRecommendationResponse": {
    unavailableRecommendation() {
      throw new Error("recommendation helper called by fare oracle");
    },
  },
});

const { httpCachePolicy } = loadTypeScript("server/lib/httpCachePolicy.ts", {});

// mount the actual fare router with inert reviewed dependencies
function createApp() {
  const app = express();
  app.set("etag", "strong");
  app.use(httpCachePolicy);
  app.use("/api", httpApiPolicy.wrapApiResponse);
  app.use(
    "/api/fares",
    fareController.createFareRouter({
      adapter,
      catalogStore,
      now: () => NOW,
      policyEntries: [],
      quoteStore,
      rateLimiter: (_request, _response, next) => next(),
    })
  );
  app.use(httpApiPolicy.apiErrorHandler);
  return app;
}

// parse one cross-language fixture without widening its schema
function readCases() {
  const lines = readFileSync(path.join(HERE, "fares_cases.tsv"), "utf8")
    .trimEnd()
    .split("\n");
  const header = lines.shift();
  assert.equal(
    header,
    "case\tmethod\tpath\tcache_state\tcache_age\tprovider_state\tsave_state\tstore_find_calls\tprovider_calls\twarm_calls\tsave_calls\tstatus\tx_robots_tag\tbody_kind\tenvelope"
  );
  // bind every declared fixture column
  return lines.map((line) => {
    const fields = line.split("\t");
    assert.equal(fields.length, 15);
    const [
      name,
      method,
      requestPath,
      cacheState,
      cacheAge,
      providerState,
      saveState,
      storeFindCalls,
      providerCalls,
      warmCalls,
      saveCalls,
      status,
      xRobotsTag,
      bodyKind,
      envelope,
    ] = fields;
    return {
      bodyKind,
      cacheAge,
      cacheState,
      envelope,
      method,
      name,
      providerCalls: Number(providerCalls),
      providerState,
      requestPath,
      saveCalls: Number(saveCalls),
      saveState,
      status: Number(status),
      storeFindCalls: Number(storeFindCalls),
      warmCalls: Number(warmCalls),
      xRobotsTag,
    };
  });
}

// derive the canonical primary request from the exact query string
function primaryRequest(requestPath) {
  const query = new URL(requestPath, "https://ferry.invalid").searchParams;
  return {
    arrivingTerminalId: query.get("arrivingTerminalId"),
    departingTerminalId: query.get("departingTerminalId"),
    roundTrip: false,
    tripDate: query.get("tripDate"),
  };
}

// derive the exact route body from one reviewed fixture row
function expectedBody(scenario, requestInput) {
  switch (scenario.bodyKind) {
    case "current-cache":
      return {
        catalog: catalogFixture(
          requestInput,
          NOW_SECONDS - Number(scenario.cacheAge)
        ),
        state: "current",
      };
    case "current-provider":
      return { catalog: catalogFixture(requestInput), state: "current" };
    case "internal-error":
      return { error: "internal_error" };
    case "invalid-request":
      return {
        calculatorUrl: CALCULATOR_URL,
        reason: "invalid-request",
        state: "unavailable",
      };
    case "no-fare": {
      const noFare = noFareFixture(requestInput);
      const rate = { amount: 0, freshness: noFare.freshness, state: "no-fare" };
      return {
        defaultRates: {
          passenger: { oneWay: rate, roundTrip: null },
          standardVehicle: { oneWay: rate, roundTrip: null },
        },
        noFare,
        state: "no-fare",
      };
    }
    case "policy":
      return {
        calculatorUrl: CALCULATOR_URL,
        reason: "policy",
        state: "unavailable",
      };
    case "unavailable":
      return {
        calculatorUrl: CALCULATOR_URL,
        reason: "unavailable",
        state: "unavailable",
      };
    default:
      throw new Error(`unknown fare body kind: ${scenario.bodyKind}`);
  }
}

// compare actual current node modules with every shared fixture row
async function main() {
  const app = createApp();
  const cases = readCases();
  // execute one isolated synthetic request per case
  for (const scenario of cases) {
    activeCase = scenario;
    observedCatalogReads = [];
    observedProviderReads = [];
    observedSaves = [];
    observedWarmCalls = [];
    const agent = request(app);
    const send =
      scenario.method === "GET"
        ? agent.get.bind(agent)
        : agent.head.bind(agent);
    const response = await send(scenario.requestPath).expect(scenario.status);
    assert.equal(
      observedCatalogReads.length,
      scenario.storeFindCalls,
      scenario.name
    );
    assert.equal(
      observedProviderReads.length,
      scenario.providerCalls,
      scenario.name
    );
    assert.equal(observedWarmCalls.length, scenario.warmCalls, scenario.name);
    assert.equal(observedSaves.length, scenario.saveCalls, scenario.name);
    const input = primaryRequest(scenario.requestPath);
    // valid requests retain exact keys and force roundTrip false
    if (scenario.storeFindCalls > 0) {
      assert.deepEqual(observedCatalogReads[0], input, scenario.name);
    }
    // live primary requests retain the same normalized key
    if (scenario.providerCalls > 0) {
      assert.deepEqual(observedProviderReads[0], input, scenario.name);
    }
    // no-fare enrichment reverses only terminal direction on the same date
    if (scenario.providerState === "no-fare") {
      assert.deepEqual(observedProviderReads[1], {
        arrivingTerminalId: input.departingTerminalId,
        departingTerminalId: input.arrivingTerminalId,
        roundTrip: false,
        tripDate: input.tripDate,
      });
    }
    assert.equal(
      response.headers["content-type"],
      "application/json; charset=utf-8"
    );
    assert.equal(response.headers["cache-control"], "no-store");
    assert.equal(response.headers["cdn-cache-control"], "no-store");
    assert.equal(response.headers["surrogate-control"], "no-store");
    assert.equal(
      response.headers["x-robots-tag"],
      scenario.xRobotsTag === "-" ? undefined : scenario.xRobotsTag
    );
    assert.ok(Number(response.headers["content-length"]) > 0, scenario.name);
    // head retains semantic headers but suppresses the serialized body
    if (scenario.method === "HEAD") {
      assert.equal(response.text ?? "", "", scenario.name);
      continue;
    }
    const body = expectedBody(scenario, input);
    const envelope =
      scenario.envelope === "error-handler"
        ? { body, wsfStatus: WSF_STATUS }
        : { wsfStatus: WSF_STATUS, body };
    assert.deepEqual(response.body, envelope, scenario.name);
    assert.doesNotMatch(
      JSON.stringify(response.body),
      /apiaccesscode|WSDOT_API_KEY/i
    );
  }
  process.stdout.write(`node fare catalog parity: ${cases.length} cases\n`);
}

// surface the exact oracle failure
main().catch((error) => {
  process.stderr.write(`${error.stack}\n`);
  process.exitCode = 1;
});
