"use strict";

const assert = require("node:assert/strict");
const { readFileSync } = require("node:fs");
const path = require("node:path");
const process = require("node:process");
const { compileFunction } = require("node:vm");

const express = require("express");
const request = require("supertest");
const ts = require("typescript");

const HERE = path.dirname(require.resolve("./fare-quote-node-oracle.cjs"));
const REPOSITORY_ROOT = path.resolve(HERE, "../../..");
const NOW = new Date("2026-07-18T12:00:00.000Z");
const NOW_SECONDS = Math.floor(NOW.getTime() / 1000);
const CALCULATOR_URL = "https://wsdot.wa.gov/ferries/fares/";
const WSF_STATUS = { coreReady: true, offline: false, warming: false };

let activeCase;
let observedProviderReads = [];
let observedQuoteReads = [];
let observedSaves = [];
let observedWarmCalls = [];

// clone only the JSON-compatible public fare fixtures used by this oracle
function clone(value) {
  return JSON.parse(JSON.stringify(value));
}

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

const farePolicy = loadTypeScript("shared/lib/fareCollectionPolicy.ts", {});
const fareDefaults = loadTypeScript("shared/lib/fareDefaults.ts", {});
const fareStoreModule = loadTypeScript("server/lib/fares.ts", {
  "~/models/PersistedFareCatalog": {
    PERSISTED_FARE_CATALOG_EXACT_FIELDS: [],
    PersistedFareCatalog: {},
    catalogRequestFromRow() {
      throw new Error("catalog row mapping reached by quote oracle");
    },
  },
  "~/models/PersistedFareQuote": {
    PERSISTED_FARE_QUOTE_EXACT_FIELDS: [],
    PersistedFareQuote: {},
  },
  sequelize: { Op: {} },
});

// construct the canonical freshness retained by one fixture response
function freshness(fetchedAt, policyVersion = "test-v1") {
  return {
    fetchedAt,
    policyVersion,
    sourceCacheFlushDate: "generation-1",
    validFrom: "2026-01-01",
    validThrough: "2026-12-31",
  };
}

// normalize one fixture through the actual canonical store helper
function normalizedSelections(lineItems) {
  const key = fareStoreModule.canonicalFareSelections(lineItems);
  return key ? JSON.parse(key) : lineItems;
}

// construct one policy-normalized official quote result
function quoteFixture(input, fetchedAt, candidateState = "exact") {
  const lineItems =
    candidateState === "mismatch"
      ? [{ fareLineItemId: 101, quantity: 1 }]
      : normalizedSelections(input.lineItems);
  const policyVersion =
    candidateState === "policy-rejected" ? "wrong-v1" : "test-v1";
  return {
    freshness: freshness(fetchedAt, policyVersion),
    kind: "quote",
    request: { ...input, lineItems, roundTrip: true },
    totals: [
      {
        amount: 18.5,
        briefDescription: "Total",
        description: "Official total",
        type: "total",
      },
    ],
  };
}

// construct one policy-declared no-fare result
function noFareFixture(input) {
  const request = {
    arrivingTerminalId: input.arrivingTerminalId,
    departingTerminalId: input.departingTerminalId,
    roundTrip: true,
    tripDate: input.tripDate,
  };
  return {
    freshness: freshness(NOW_SECONDS),
    kind: "no-fare",
    message: "No fare is collected in this direction.",
    request,
    sourceUrl: "https://example.invalid/no-fare",
  };
}

const policy = {
  arrivingTerminalId: "21",
  departingTerminalId: "16",
  fareCollected: true,
  policyVersion: "test-v1",
  reviewedAt: "2026-07-18T00:00:00.000Z",
  reviewedBy: "oracle",
  reviewedForCacheFlushGeneration: "generation-1",
  roundTrip: true,
  sourceUrl: "https://example.invalid/policy",
};

const quoteStore = {
  // expose the exact keyed reads used by current and stale quote selection
  async findExact(input) {
    observedQuoteReads.push(clone(input));
    // preserve database outage behavior in both lookup phases
    if (activeCase.cacheState === "error") {
      throw new Error("private quote cache detail");
    }
    // retain explicit empty cache results
    if (activeCase.cacheState !== "candidates") {
      return [];
    }
    return [
      quoteFixture(
        input,
        NOW_SECONDS - Number(activeCase.cacheAge),
        activeCase.candidateState
      ),
    ];
  },
  // expose best-effort current-quote persistence
  async save(result) {
    observedSaves.push(clone(result));
    // preserve cache-write failure tolerance
    if (activeCase.saveState === "error") {
      throw new Error("private quote cache write detail");
    }
  },
};

const catalogStore = {
  find() {
    throw new Error("catalog cache reached by quote oracle");
  },
  findRefreshCandidates() {
    throw new Error("catalog refresh discovery reached by quote oracle");
  },
  save() {
    throw new Error("catalog persistence reached by quote oracle");
  },
};

const adapter = {
  getCatalog() {
    throw new Error("catalog provider reached by quote oracle");
  },
  // serve one reviewed live quote result after a current-cache miss
  async getQuote(input) {
    observedProviderReads.push(clone(input));
    // reject with private provider detail for the ordinary error boundary
    if (activeCase.providerState === "error") {
      throw new Error("private WSDOT fare detail");
    }
    if (activeCase.providerState === "quote") {
      return quoteFixture(input, NOW_SECONDS);
    }
    if (activeCase.providerState === "no-fare") {
      return noFareFixture(input);
    }
    const reasons = {
      generation: "generation-race",
      invalid: "invalid-request",
      policy: "policy",
      upstream: "upstream-unavailable",
    };
    const reason = reasons[activeCase.providerState];
    assert.ok(reason, `unknown provider fixture ${activeCase.providerState}`);
    return {
      calculatorUrl: CALCULATOR_URL,
      kind: "unavailable",
      reason,
      request: input,
    };
  },
};

const fareService = loadTypeScript("server/services/public/fares.ts", {
  "../../lib/fareCache": {
    warmFareCatalogInBackground() {
      throw new Error("catalog warming reached by quote oracle");
    },
    warmFareQuoteInBackground(adapterArg, storeArg, input) {
      assert.equal(adapterArg, adapter);
      assert.equal(storeArg, quoteStore);
      observedWarmCalls.push(clone(input));
    },
  },
  "../../lib/fares": fareStoreModule,
  "../../lib/logger": { warn() {} },
  "../../lib/wsf/fares": {
    createFareAdapter: () => adapter,
  },
  "shared/lib/fareCollectionPolicy": farePolicy,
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
      throw new Error("recommendation helper called by fare quote oracle");
    },
  },
});
const { httpCachePolicy } = loadTypeScript("server/lib/httpCachePolicy.ts", {});

// mount the actual fare router with inert reviewed dependencies
function createApp() {
  const app = express();
  app.set("etag", "strong");
  app.use(express.json());
  app.use(httpCachePolicy);
  app.use("/api", httpApiPolicy.wrapApiResponse);
  app.use(
    "/api/fares",
    fareController.createFareRouter({
      adapter,
      catalogStore,
      now: () => NOW,
      policyEntries: [policy],
      quoteStore,
      rateLimiter: (_request, _response, next) => next(),
    })
  );
  app.use(httpApiPolicy.apiErrorHandler);
  return app;
}

// map one fixture token to an exact JSON request body
function requestBody(token) {
  const trip = {
    arrivingTerminalId: "21",
    departingTerminalId: "16",
    roundTrip: true,
    tripDate: token === "feb30" ? "2026-02-30" : "2026-07-20",
  };
  switch (token) {
    case "missing":
      return { departingTerminalId: "16" };
    case "invalid-date":
      return { ...trip, lineItems: [], tripDate: "invalid" };
    case "wrong-item":
      return { ...trip, lineItems: [{ fareLineItemId: "101", quantity: 2 }] };
    case "duplicate":
      return {
        ...trip,
        lineItems: [
          { fareLineItemId: 101, quantity: 1 },
          { fareLineItemId: 101, quantity: 1 },
        ],
      };
    case "empty":
      return { ...trip, lineItems: [] };
    case "invalid-id":
      return { ...trip, lineItems: [{ fareLineItemId: -1, quantity: 2 }] };
    case "feb30":
    case "valid":
      return { ...trip, lineItems: [{ fareLineItemId: 101, quantity: 2 }] };
    default:
      throw new Error(`unknown quote body fixture ${token}`);
  }
}

// parse one cross-language fixture without widening its schema
function readCases() {
  const lines = readFileSync(path.join(HERE, "fare_quote_cases.tsv"), "utf8")
    .trimEnd()
    .split("\n");
  const header = lines.shift();
  assert.equal(
    header,
    "case\tbody\tcache_state\tcache_age\tcandidate_state\tprovider_state\tsave_state\tstore_find_calls\tprovider_calls\twarm_calls\tsave_calls\tstatus\tx_robots_tag\tbody_kind\tenvelope"
  );
  // bind every declared fixture column
  return lines.map((line) => {
    const fields = line.split("\t");
    assert.equal(fields.length, 15);
    const [
      name,
      body,
      cacheState,
      cacheAge,
      candidateState,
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
      body,
      bodyKind,
      cacheAge,
      cacheState,
      candidateState,
      envelope,
      name,
      providerCalls: Number(providerCalls),
      providerState,
      saveCalls: Number(saveCalls),
      saveState,
      status: Number(status),
      storeFindCalls: Number(storeFindCalls),
      warmCalls: Number(warmCalls),
      xRobotsTag,
    };
  });
}

// derive the controller-normalized input for one valid body fixture
function normalizedRequest(body) {
  return {
    arrivingTerminalId: body.arrivingTerminalId,
    departingTerminalId: body.departingTerminalId,
    lineItems: Array.isArray(body.lineItems)
      ? clone(body.lineItems)
      : undefined,
    roundTrip: false,
    tripDate: body.tripDate,
  };
}

// derive the exact route body from one reviewed fixture row
function expectedBody(scenario, input) {
  switch (scenario.bodyKind) {
    case "current-cache":
      return {
        quote: quoteFixture(
          input,
          NOW_SECONDS - Number(scenario.cacheAge),
          scenario.candidateState
        ),
        state: "current",
      };
    case "current-provider":
      return { quote: quoteFixture(input, NOW_SECONDS), state: "current" };
    case "internal-error":
      return { error: "internal_error" };
    case "invalid-request":
      return {
        calculatorUrl: CALCULATOR_URL,
        reason: "invalid-request",
        state: "unavailable",
      };
    case "no-fare":
      return { noFare: noFareFixture(input), state: "no-fare" };
    case "policy":
      return {
        calculatorUrl: CALCULATOR_URL,
        reason: "policy",
        state: "unavailable",
      };
    case "stale-cache":
    case "stale-fallback": {
      const staleAt = NOW_SECONDS - Number(scenario.cacheAge);
      return {
        calculatorUrl: CALCULATOR_URL,
        quote: quoteFixture(input, staleAt, scenario.candidateState),
        staleAt,
        state: "stale",
      };
    }
    case "unavailable":
      return {
        calculatorUrl: CALCULATOR_URL,
        reason: "unavailable",
        state: "unavailable",
      };
    default:
      throw new Error(`unknown quote response fixture ${scenario.bodyKind}`);
  }
}

// compare actual current node modules with every shared quote fixture row
async function main() {
  const app = createApp();
  const cases = readCases();
  // execute one isolated synthetic request per case
  for (const scenario of cases) {
    activeCase = scenario;
    observedProviderReads = [];
    observedQuoteReads = [];
    observedSaves = [];
    observedWarmCalls = [];
    const body = requestBody(scenario.body);
    const response = await request(app)
      .post("/api/fares/quote")
      .send(body)
      .expect(scenario.status);
    assert.equal(
      observedQuoteReads.length,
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
    const input = normalizedRequest(body);
    // every reached cache and provider effect retains exact input order and forced mode
    for (const observed of [...observedQuoteReads, ...observedProviderReads]) {
      assert.deepEqual(observed, input, scenario.name);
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
    const expected = expectedBody(scenario, input);
    const envelope =
      scenario.envelope === "error-handler"
        ? { body: expected, wsfStatus: WSF_STATUS }
        : { wsfStatus: WSF_STATUS, body: expected };
    assert.deepEqual(response.body, envelope, scenario.name);
    assert.doesNotMatch(
      JSON.stringify(response.body),
      /apiaccesscode|WSDOT_API_KEY/i
    );
  }
  process.stdout.write(`node fare quote parity: ${cases.length} cases\n`);
}

// surface the exact oracle failure
main().catch((error) => {
  process.stderr.write(`${error.stack}\n`);
  process.exitCode = 1;
});
