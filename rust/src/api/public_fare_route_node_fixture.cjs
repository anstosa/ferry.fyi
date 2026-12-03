"use strict";

const assert = require("node:assert/strict");
const { readFileSync } = require("node:fs");
const path = require("node:path");
const { compileFunction } = require("node:vm");

const express = require("express");
const ts = require("typescript");

const HERE = path.dirname(
  require.resolve("./public_fare_route_node_fixture.cjs")
);
const ROOT = path.resolve(HERE, "../../..");
const NOW = new Date("2027-01-15T08:00:00.000Z");
const WSF_STATUS = { coreReady: true, offline: false, warming: false };
const TRIP = {
  arrivingTerminalId: "21",
  departingTerminalId: "16",
  roundTrip: false,
  tripDate: "2027-01-20",
};
const QUOTE_INPUT = {
  ...TRIP,
  lineItems: [{ fareLineItemId: 101, quantity: 1 }],
};

let activeService;

// Capture the controller's exact middleware and handlers without a listener.
function Router() {
  const routes = { middleware: [] };
  return Object.assign(routes, {
    // Retain middleware registration order.
    use(handler) {
      routes.middleware.push(handler);
    },
    // Retain the one catalog GET handler used for GET and implicit HEAD.
    get(routePath, handler) {
      assert.equal(routePath, "/catalog");
      routes.get = handler;
    },
    // Retain the one quote POST handler.
    post(routePath, handler) {
      assert.equal(routePath, "/quote");
      routes.post = handler;
    },
  });
}

// Transpile one exact TypeScript source with an explicitly closed dependency map.
function loadTypeScript(relativePath, dependencies) {
  const filename = path.join(ROOT, relativePath);
  const result = ts.transpileModule(readFileSync(filename, "utf8"), {
    compilerOptions: {
      esModuleInterop: true,
      module: ts.ModuleKind.CommonJS,
      target: ts.ScriptTarget.ES2022,
    },
    fileName: filename,
    reportDiagnostics: true,
  });
  // Syntax diagnostics invalidate the source authority before execution.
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
  // Reject every runtime edge not reviewed by this fixture.
  function load(specifier) {
    // A missing dependency indicates unexpected source graph expansion.
    if (!Object.hasOwn(dependencies, specifier)) {
      throw new Error(`unreviewed fare fixture dependency: ${specifier}`);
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

const fareValidation = loadTypeScript("shared/lib/fares.ts", {});
const fareDefaults = loadTypeScript("shared/lib/fareDefaults.ts", {});
const fareAdapterSource = loadTypeScript("server/lib/wsf/fares.ts", {
  "./api": { wsfRequest() {} },
  "shared/lib/fareCollectionPolicy": {
    FARE_COLLECTION_POLICY: [],
    validateFareCollectionPolicy() {
      throw new Error("default policy validator reached by fare wire fixture");
    },
  },
  "shared/lib/fares": fareValidation,
});

const fareController = loadTypeScript("server/controllers/api/fares.ts", {
  "~/lib/wsf/fares": fareAdapterSource,
  "~/services/public/fares": {
    // Return the controlled service selected immediately before each request.
    createPublicFareQueryService() {
      return {
        getCatalog: (...arguments_) => activeService.getCatalog(...arguments_),
        getDefaultRates: (...arguments_) =>
          activeService.getDefaultRates(...arguments_),
        getQuote: (...arguments_) => activeService.getQuote(...arguments_),
      };
    },
  },
  express: { Router },
  "express-rate-limit": require("express-rate-limit"),
});

const httpApiPolicy = loadTypeScript("server/lib/httpApiPolicy.ts", {
  "./wsf/api": { getWsfStatus: () => WSF_STATUS },
  cors: require("cors"),
  "express-rate-limit": require("express-rate-limit"),
  "shared/lib/sailingRecommendationResponse": {
    unavailableRecommendation() {
      throw new Error(
        "unrelated recommendation helper reached by fare fixture"
      );
    },
  },
});
const { httpCachePolicy } = loadTypeScript("server/lib/httpCachePolicy.ts", {});

// Supply deterministic official source rows without network or credentials.
function sourceRequest(pathname) {
  // The adapter observes one stable tariff generation around every source read.
  if (pathname.endsWith("/cacheflushdate")) {
    return Promise.resolve("generation-wire-1");
  }
  // The fixture trip is inside this exact official date range.
  if (pathname.endsWith("/validdaterange")) {
    return Promise.resolve({ EndDate: "2027-12-31", StartDate: "2027-01-01" });
  }
  // Both terminal ids must exist in the date-scoped source list.
  if (pathname.includes("/terminals/")) {
    return Promise.resolve([{ TerminalID: 16 }, { TerminalID: 21 }]);
  }
  // The destination must be an exact mate of the departure terminal.
  if (pathname.includes("/terminalmates/")) {
    return Promise.resolve([{ TerminalID: 21 }]);
  }
  // Verbose combinations retain the exact directed pair.
  if (pathname.includes("/terminalcomboverbose/")) {
    return Promise.resolve([
      { ArrivingTerminalID: 21, DepartingTerminalID: 16 },
    ]);
  }
  // Actual adapter mapping owns nested line-item insertion order and escaping.
  if (pathname.includes("/farelineitems/")) {
    return Promise.resolve([
      {
        Amount: 10.25,
        Category: 'Passenger\n"adult"',
        DirectionIndependent: false,
        FareLineItem: "Adult (age 19 - 64)",
        FareLineItemID: 101,
      },
      {
        Amount: 20.5,
        Category: "Vehicle",
        DirectionIndependent: true,
        FareLineItem: "Vehicle Under 22' (standard veh) & Driver",
        FareLineItemID: 202,
      },
    ]);
  }
  // Actual adapter mapping owns nested total insertion order.
  if (pathname.includes("/faretotals/")) {
    return Promise.resolve([
      {
        Amount: 6.25,
        BriefDescription: "Depart",
        Description: "Departure fare",
        TotalType: "Depart",
      },
      {
        Amount: 16.5,
        BriefDescription: "Total",
        Description: "Official total",
        TotalType: "Total",
      },
    ]);
  }
  throw new Error(`unexpected official fare fixture path: ${pathname}`);
}

// Build one actual adapter whose policy is the only collection-mode authority.
function adapterFor(fareCollected) {
  return fareAdapterSource.createFareAdapter({
    now: () => NOW,
    policyValidator(departingTerminalId, arrivingTerminalId, generation) {
      assert.equal(departingTerminalId, "16");
      assert.equal(arrivingTerminalId, "21");
      assert.equal(generation, "generation-wire-1");
      return {
        ok: true,
        value: {
          arrivingTerminalId,
          departingTerminalId,
          fareCollected,
          noFareMessage: fareCollected ? undefined : 'No fare\n"west"',
          noFareSourceUrl: fareCollected
            ? undefined
            : "https://example.invalid/no-fare",
          policyVersion: "wire-v1",
          reviewedAt: "2027-01-15T00:00:00.000Z",
          reviewedBy: "wire-fixture",
          reviewedForCacheFlushGeneration: generation,
          roundTrip: fareCollected,
          sourceUrl: "https://example.invalid/policy",
        },
      };
    },
    request: sourceRequest,
  });
}

const app = express();
app.set("etag", "strong");

// Build one capture-only Express request and response pair.
function transport(method, requestPath, body) {
  const requested = new URL(requestPath, "https://ferry.invalid");
  const request = Object.create(app.request);
  const response = Object.create(app.response);
  const headers = new Map();
  const query = Object.fromEntries(requested.searchParams);
  Object.assign(request, {
    app,
    body,
    connection: { encrypted: true, remoteAddress: "127.0.0.1" },
    headers: { host: "ferry.invalid" },
    method,
    originalUrl: requestPath,
    res: response,
    socket: { encrypted: true, remoteAddress: "127.0.0.1" },
    url: requestPath,
  });
  Object.defineProperty(request, "query", { value: query });
  Object.defineProperty(response, "writableEnded", {
    value: false,
    writable: true,
  });
  Object.assign(response, {
    app,
    req: request,
    statusCode: 200,
    // Retain case-insensitive outgoing header lookup.
    getHeader(name) {
      return headers.get(name.toLowerCase());
    },
    // Retain exact values selected by Express and middleware.
    setHeader(name, value) {
      headers.set(name.toLowerCase(), value);
    },
    // Support empty-status cleanup in the inherited sender.
    removeHeader(name) {
      headers.delete(name.toLowerCase());
    },
    // Capture final bytes without writing to a socket.
    end(chunk, encoding) {
      assert.equal(this.writableEnded, false);
      this.writableEnded = true;
      this.wire = Buffer.from(chunk === undefined ? "" : chunk, encoding);
    },
  });
  return { request, response };
}

// Invoke one middleware and retain continuation or a forwarded error.
async function invoke(middleware, request, response) {
  let continued = false;
  let forwarded;
  await middleware(request, response, (error) => {
    continued = error === undefined;
    forwarded = error;
  });
  return { continued, forwarded };
}

// Run actual middleware and a controller handler without a bound server.
async function execute(router, method, requestPath, body) {
  const pair = transport(method, requestPath, body);
  httpCachePolicy(pair.request, pair.response, () => undefined);
  httpApiPolicy.wrapApiResponse(pair.request, pair.response, () => undefined);
  try {
    // Controller-local middleware runs before parsing and service work.
    for (const middleware of router.middleware) {
      const result = await invoke(middleware, pair.request, pair.response);
      // Forwarded middleware errors use the shared API error handler.
      if (result.forwarded !== undefined) {
        throw result.forwarded;
      }
      // A completed limiter response prevents handler execution.
      if (!result.continued || pair.response.writableEnded) {
        return pair.response;
      }
    }
    const handler = method === "POST" ? router.post : router.get;
    await handler(pair.request, pair.response);
  } catch (error) {
    httpApiPolicy.apiErrorHandler(
      error,
      pair.request,
      pair.response,
      () => undefined
    );
  }
  assert.ok(Buffer.isBuffer(pair.response.wire));
  return pair.response;
}

// Convert one actual response into a stable byte-level comparison row.
function row(name, response) {
  return [
    name,
    response.statusCode,
    response.getHeader("content-length"),
    response.getHeader("etag"),
    response.getHeader("x-robots-tag") ?? "-",
    response.wire.toString("hex"),
  ].join("\t");
}

// Execute representative complete controller variants in deterministic order.
async function main() {
  const collected = adapterFor(true);
  const notCollected = adapterFor(false);
  const catalog = await collected.getCatalog(TRIP);
  const quote = await collected.getQuote(QUOTE_INPUT);
  const noFare = await notCollected.getCatalog(TRIP);
  assert.equal(catalog.kind, "catalog");
  assert.equal(quote.kind, "quote");
  assert.equal(noFare.kind, "no-fare");
  const comparison = fareDefaults.getQuotedFareRates(quote, "current");
  const defaultRates = {
    passenger: comparison,
    standardVehicle: comparison,
  };
  const noFareRate = {
    amount: 0,
    freshness: noFare.freshness,
    state: "no-fare",
  };
  const noFareRates = {
    passenger: { oneWay: noFareRate, roundTrip: null },
    standardVehicle: { oneWay: noFareRate, roundTrip: null },
  };
  const router = fareController.createFareRouter({
    rateLimiter: (_request, _response, next) => next(),
  });
  const rows = [];
  const catalogPath =
    "/api/fares/catalog?departingTerminalId=16&arrivingTerminalId=21&tripDate=2027-01-20";

  activeService = {
    getCatalog: async () => ({ catalog, kind: "catalog" }),
    getDefaultRates: async () => defaultRates,
    getQuote: async () => ({ kind: "quote", quote }),
  };
  rows.push(row("catalog-current", await execute(router, "GET", catalogPath)));
  rows.push(row("catalog-head", await execute(router, "HEAD", catalogPath)));

  activeService = {
    getCatalog: async () => ({ kind: "no-fare", noFare }),
    getDefaultRates: async () => noFareRates,
    getQuote: async () => ({ kind: "no-fare", noFare }),
  };
  rows.push(row("catalog-no-fare", await execute(router, "GET", catalogPath)));

  activeService = {
    getCatalog() {
      throw new Error("invalid request reached service");
    },
    getDefaultRates() {
      throw new Error("invalid request reached enrichment");
    },
    getQuote() {
      throw new Error("invalid request reached quote service");
    },
  };
  rows.push(
    row("catalog-invalid", await execute(router, "GET", "/api/fares/catalog"))
  );

  activeService = {
    getCatalog: async () => ({ catalog, kind: "catalog" }),
    getDefaultRates: async () => defaultRates,
    getQuote: async () => ({ kind: "quote", quote }),
  };
  rows.push(
    row(
      "quote-current",
      await execute(router, "POST", "/api/fares/quote", QUOTE_INPUT)
    )
  );

  activeService = {
    getCatalog: async () => ({ kind: "no-fare", noFare }),
    getDefaultRates: async () => noFareRates,
    getQuote: async () => ({ kind: "no-fare", noFare }),
  };
  rows.push(
    row(
      "quote-no-fare",
      await execute(router, "POST", "/api/fares/quote", QUOTE_INPUT)
    )
  );

  activeService = {
    getCatalog: async () => ({ catalog, kind: "catalog" }),
    getDefaultRates: async () => defaultRates,
    getQuote: async () => ({
      kind: "stale",
      quote,
      staleAt: quote.freshness.fetchedAt,
    }),
  };
  rows.push(
    row(
      "quote-stale",
      await execute(router, "POST", "/api/fares/quote", QUOTE_INPUT)
    )
  );

  activeService = {
    getCatalog: async () => ({ kind: "unavailable", reason: "policy" }),
    getDefaultRates: async () => undefined,
    getQuote: async () => ({ kind: "unavailable", reason: "policy" }),
  };
  rows.push(
    row(
      "quote-unavailable",
      await execute(router, "POST", "/api/fares/quote", QUOTE_INPUT)
    )
  );

  activeService = {
    getCatalog: async () => {
      throw new Error("private provider detail");
    },
    getDefaultRates: async () => undefined,
    getQuote: async () => {
      throw new Error("private provider detail");
    },
  };
  rows.push(
    row(
      "quote-internal",
      await execute(router, "POST", "/api/fares/quote", QUOTE_INPUT)
    )
  );

  const limitedRouter = fareController.createFareRouter({
    rateLimiter: fareController.createFareRateLimiter({ limit: 1 }),
  });
  activeService = {
    getCatalog() {
      throw new Error("limited invalid request reached service");
    },
    getDefaultRates() {
      throw new Error("limited invalid request reached enrichment");
    },
    getQuote() {
      throw new Error("limited invalid request reached quote service");
    },
  };
  const admitted = await execute(limitedRouter, "GET", "/api/fares/catalog");
  assert.equal(admitted.statusCode, 200);
  rows.push(
    row(
      "fare-limited",
      await execute(limitedRouter, "GET", "/api/fares/catalog")
    )
  );

  process.stdout.write(
    `public fare route oracle begin\n${rows.join("\n")}\npublic fare route oracle end\n`
  );
}

// Surface any exact-source failure to the checker.
main().catch((error) => {
  process.stderr.write(`${error.stack}\n`);
  process.exitCode = 1;
});
