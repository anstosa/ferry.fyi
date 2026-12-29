"use strict";

/* global Buffer, __dirname, process */

const assert = require("node:assert/strict");
const fs = require("node:fs");
const path = require("node:path");
const { EventEmitter } = require("node:events");
const { Readable } = require("node:stream");
const { compileFunction } = require("node:vm");
const cors = require("cors");
const express = require("express");
const ts = require("typescript");
const {
  unavailableRecommendation,
} = require("../../../shared/lib/sailingRecommendationResponse.ts");

const root = path.resolve(__dirname, "../../..");
const fixedNowMs = 1_800_000_000_000;
const minuteAllowed = '"paid-provider"; r=14; t=60';
const minuteBlocked = '"paid-provider"; r=0; t=60';
const minutePolicy = '"paid-provider"; q=15; w=60; pk=:MDAwMDAwMDAwMDAw:';
const wsfStatus = Object.freeze({
  coreReady: true,
  offline: false,
  warming: false,
});

// read current TypeScript without importing the server runtime
function source(relative) {
  const filename = path.join(root, relative);
  return ts.createSourceFile(
    filename,
    fs.readFileSync(filename, "utf8"),
    ts.ScriptTarget.ES2022,
    true
  );
}

// select one exact top-level variable declaration
function declaration(input, name) {
  const matches = input.statements.filter(
    (node) =>
      ts.isVariableStatement(node) &&
      node.declarationList.declarations.some(
        (item) => item.name.getText(input) === name
      )
  );
  assert.equal(matches.length, 1, name);
  return matches[0].getText(input);
}

// compile only selected pure policy declarations against inert capabilities
function compile(text, bindings) {
  const result = ts.transpileModule(text, {
    compilerOptions: {
      module: ts.ModuleKind.CommonJS,
      target: ts.ScriptTarget.ES2022,
    },
    reportDiagnostics: true,
  });
  assert.equal(result.diagnostics?.length ?? 0, 0);
  const exports = {};
  compileFunction(result.outputText, ["exports", ...Object.keys(bindings)])(
    exports,
    ...Object.values(bindings)
  );
  return exports;
}

// require the installed parser, middleware and paid route order to remain unchanged
function verifyInstalledOrder() {
  const server = fs.readFileSync(path.join(root, "server/server.ts"), "utf8");
  const api = fs.readFileSync(
    path.join(root, "server/controllers/api/index.ts"),
    "utf8"
  );
  const recommendations = fs.readFileSync(
    path.join(root, "server/controllers/api/sailingRecommendations.ts"),
    "utf8"
  );
  const suggestions = fs.readFileSync(
    path.join(root, "server/controllers/api/addressSuggestions.ts"),
    "utf8"
  );
  const ordered = (input, needles) => {
    let cursor = -1;
    for (const needle of needles) {
      const next = input.indexOf(needle, cursor + 1);
      assert.notEqual(next, -1, needle);
      assert.ok(next > cursor, needle);
      cursor = next;
    }
  };
  ordered(server, [
    "app.use(express.json());",
    'app.use("/api", apiHandler);',
    'app.use("/api", apiErrorHandler);',
  ]);
  ordered(api, [
    "apiRouter.use(createApiCorsMiddleware());",
    "apiRouter.use(wrapApiResponse);",
    "apiRouter.use(denyUntrustedSensitivePreflight);",
    "apiRouter.use(denyUntrustedPaidProviderOrigin);",
    "apiRouter.use(createApiRateLimitMiddleware());",
    '"/sailing-recommendations/address-suggestions",',
    'apiRouter.use("/sailing-recommendations", sailingRecommendationRouter);',
    "apiRouter.use(apiNotFound);",
  ]);
  ordered(recommendations, [
    "dailyLimiter,",
    "parseSailingRecommendationRequest(request.body)",
    "await recommend(input, version)",
  ]);
  ordered(suggestions, [
    'identifier: "address-suggestions-daily"',
    "parseAddressSuggestionInput(request.body)",
    "await autocomplete(input)",
  ]);
}

// execute the actual limiter handler with a deterministic minute hit
function fixtureRateLimit(options) {
  const expected = {
    "ad-measurement": [240, 60_000],
    "anonymous-read": [600, 60_000],
    "paid-provider": [15, 60_000],
    "sensitive-lookup": [30, 60_000],
    "upstream-refresh": [10, 60_000],
  };
  assert.deepEqual(
    [options.limit, options.windowMs],
    expected[options.identifier],
    options.identifier
  );
  assert.equal(options.legacyHeaders, false);
  assert.equal(options.standardHeaders, "draft-8");
  return (request, response, next) => {
    request.fixtureTrace.push(`minute:${options.identifier}`);
    const blocked = request.get("x-fixture-minute") === "deny";
    response.set("RateLimit", blocked ? minuteBlocked : minuteAllowed);
    response.set("RateLimit-Policy", minutePolicy);
    if (blocked) {
      response.set("Retry-After", "60");
      options.handler(request, response);
      return;
    }
    next();
  };
}

// build the current API policy with no provider, auth, timer or persistent store
function policy() {
  const input = source("server/lib/httpApiPolicy.ts");
  const names = [
    "API_RATE_LIMITS",
    "asPositiveInteger",
    "normalizeApiPathname",
    "pathnameFor",
    "isNotificationApi",
    "classifyApiRequest",
    "trustedOrigins",
    "API_CLIENT_ERRORS",
    "requestOrigin",
    "createApiCorsMiddleware",
    "createLimiter",
    "createApiRateLimitMiddleware",
    "denyUntrustedSensitivePreflight",
    "denyUntrustedPaidProviderOrigin",
    "applyApiErrorHeaders",
    "isWrappedApiBody",
    "wrapApiBody",
    "wrapApiResponse",
    "sendApiError",
    "apiNotFound",
    "statusForError",
    "apiErrorHandler",
  ];
  return compile(
    `${names.map((name) => declaration(input, name)).join("\n")}\n` +
      "exports.policy = { createApiCorsMiddleware, wrapApiResponse, " +
      "denyUntrustedSensitivePreflight, denyUntrustedPaidProviderOrigin, " +
      "createApiRateLimitMiddleware, apiNotFound, apiErrorHandler };",
    {
      Date: { now: () => fixedNowMs },
      cors,
      getWsfStatus: () => wsfStatus,
      process: { env: Object.create(null) },
      rateLimit: fixtureRateLimit,
      unavailableRecommendation,
    }
  ).policy;
}

// compile the actual API cache policy without importing server runtime edges
function cachePolicy() {
  const input = source("server/lib/httpCachePolicy.ts");
  const names = [
    "DISCOVERY_CACHE_CONTROL",
    "NO_STORE_CACHE_CONTROL",
    "DISCOVERY_PATHS",
    "classifyHttpCache",
    "httpCachePolicy",
  ];
  return compile(
    `${names.map((name) => declaration(input, name)).join("\n")}\n` +
      "exports.httpCachePolicy = httpCachePolicy;",
    {}
  ).httpCachePolicy;
}

// build both current paid router declarations with inert daily/provider edges
function paidRouters() {
  const recommendations = source(
    "server/controllers/api/sailingRecommendations.ts"
  );
  const suggestions = source("server/controllers/api/addressSuggestions.ts");
  const daily = (request) => {
    request.fixtureTrace.push("daily");
    throw new Error("paid OPTIONS oracle reached a daily limiter");
  };
  const provider = (request) => {
    request.fixtureTrace.push("provider");
    throw new Error("paid OPTIONS oracle reached a provider");
  };
  const recommendationExports = compile(
    declaration(recommendations, "createSailingRecommendationRouter"),
    {
      Router: express.Router,
      createSailingRecommendationService: () => provider,
      parseSailingRecommendationRequest: () => {
        throw new Error("paid OPTIONS oracle reached route parsing");
      },
    }
  );
  const suggestionExports = compile(
    declaration(suggestions, "createAddressSuggestionRouter"),
    {
      Router: express.Router,
      createGooglePlacesAutocomplete: () => provider,
      parseAddressSuggestionInput: () => {
        throw new Error("paid OPTIONS oracle reached suggestion parsing");
      },
      rateLimit: () => daily,
    }
  );
  return {
    address: suggestionExports.createAddressSuggestionRouter({
      admitCall: () => {
        throw new Error("paid OPTIONS oracle reached call admission");
      },
      autocomplete: provider,
      rateLimiter: daily,
    }),
    recommendations: recommendationExports.createSailingRecommendationRouter({
      rateLimiter: daily,
    }),
  };
}

// record entry into one actual shared middleware without changing its result
function traced(name, middleware) {
  return (request, response, next) => {
    request.fixtureTrace.push(name);
    middleware(request, response, next);
  };
}

// mount the actual paid declarations behind current ordinary API policy
function paidOptionsApplication() {
  const current = policy();
  const paid = paidRouters();
  const app = express();
  app.disable("x-powered-by");
  app.set("etag", "strong");
  app.use((request, _response, next) => {
    request.fixtureTrace = [];
    next();
  });
  app.use(cachePolicy());
  const json = express.json();
  app.use((request, response, next) => {
    request.fixtureTrace.push("json");
    json(request, response, next);
  });
  const api = express.Router();
  api.use(traced("cors", current.createApiCorsMiddleware()));
  api.use(traced("wrap", current.wrapApiResponse));
  api.use(traced("sensitive", current.denyUntrustedSensitivePreflight));
  api.use(traced("paid-origin", current.denyUntrustedPaidProviderOrigin));
  api.use(current.createApiRateLimitMiddleware());
  api.use("/sailing-recommendations/address-suggestions", paid.address);
  api.use("/sailing-recommendations", paid.recommendations);
  api.use((request, response) => {
    request.fixtureTrace.push("not-found");
    current.apiNotFound(request, response);
  });
  app.use("/api", api);
  // preserve the real four-argument parser error boundary
  app.use("/api", (error, request, response, next) => {
    assert.equal(typeof next, "function");
    request.fixtureTrace.push("api-error");
    current.apiErrorHandler(error, request, response, next);
  });
  return app;
}

// mount exact paid-family path shapes but never a provider-capable handler
function application() {
  const current = policy();
  const app = express();
  app.disable("x-powered-by");
  app.set("etag", "strong");
  app.use((request, _response, next) => {
    request.fixtureTrace = [];
    next();
  });
  app.use((request, _response, next) => {
    request.fixtureTrace.push("json");
    next();
  });
  app.use(express.json());
  const api = express.Router();
  api.use(current.createApiCorsMiddleware());
  api.use(current.wrapApiResponse);
  api.use(current.denyUntrustedPaidProviderOrigin);
  api.use(current.createApiRateLimitMiddleware());
  const unexpected = (request) => {
    request.fixtureTrace.push("daily-or-handler");
    throw new Error("unmatched fixture entered a registered paid route");
  };
  const address = express.Router();
  address.post("/", unexpected);
  const recommendations = express.Router();
  recommendations.post(["/", "/v2"], unexpected);
  api.use("/sailing-recommendations/address-suggestions", address);
  api.use("/sailing-recommendations", recommendations);
  api.use((request, response) => {
    request.fixtureTrace.push("not-found");
    current.apiNotFound(request, response);
  });
  app.use("/api", api);
  return app;
}

// execute one complete request using only in-memory streams
function observe(app, fixture) {
  return new Promise((resolve, reject) => {
    const body = Buffer.from(fixture.body ?? "");
    const request = Readable.from([body]);
    Object.setPrototypeOf(request, express.request);
    const socket = Object.assign(new EventEmitter(), {
      encrypted: true,
      remoteAddress: "127.0.0.1",
      destroy() {},
    });
    Object.assign(request, {
      app,
      connection: socket,
      headers: {
        host: "ferry.fyi",
        ...(body.length
          ? {
              "content-length": String(body.length),
              "content-type": "application/json",
            }
          : {}),
        ...(fixture.blocked ? { "x-fixture-minute": "deny" } : {}),
        ...(fixture.origin === undefined ? {} : { origin: fixture.origin }),
        ...(fixture.requestMethod === undefined
          ? {}
          : { "access-control-request-method": fixture.requestMethod }),
        ...(fixture.requestHeaders === undefined
          ? {}
          : { "access-control-request-headers": fixture.requestHeaders }),
      },
      method: fixture.method,
      originalUrl: fixture.url,
      socket,
      url: fixture.url,
    });
    const headers = new Map();
    const response = Object.assign(Object.create(express.response), {
      app,
      req: request,
      statusCode: 200,
      getHeader(name) {
        return headers.get(name.toLowerCase());
      },
      getHeaders() {
        return Object.fromEntries(headers);
      },
      removeHeader(name) {
        headers.delete(name.toLowerCase());
      },
      setHeader(name, value) {
        headers.set(name.toLowerCase(), String(value));
      },
      end(value, encoding) {
        // retain automatic OPTIONS allow metadata inside the existing trace column
        if (fixture.captureAllow) {
          request.fixtureTrace.push(`allow:${headers.get("allow") ?? "-"}`);
        }
        // retain CORS preflight fields inside the existing trace column
        if (fixture.captureCors) {
          request.fixtureTrace.push(
            `cors-methods:${
              headers.get("access-control-allow-methods") ?? "-"
            }`,
            `cors-headers:${
              headers.get("access-control-allow-headers") ?? "-"
            }`,
            `vary:${headers.get("vary") ?? "-"}`
          );
        }
        resolve({
          body:
            value === undefined ? "-" : Buffer.from(value, encoding).toString(),
          headers,
          id: fixture.id,
          status: this.statusCode,
          trace: request.fixtureTrace,
        });
      },
    });
    request.res = response;
    app.handle(request, response, reject);
  });
}

// emit fields consumed by the Rust paid fallback comparison
function row(observation) {
  const field = (name) => observation.headers.get(name) ?? "-";
  return [
    observation.id,
    observation.status,
    observation.body,
    field("cache-control"),
    field("access-control-allow-origin"),
    field("x-robots-tag"),
    field("ratelimit"),
    field("ratelimit-policy"),
    field("retry-after"),
    field("content-type"),
    field("content-length"),
    field("etag"),
    observation.trace.join(","),
  ].join("\t");
}

async function main() {
  verifyInstalledOrder();
  const app = application();
  const fixtures = [
    {
      body: '{"mode":"bicycle"}',
      id: "unknown-post-allowed",
      method: "POST",
      url: "/api/sailing-recommendations/unknown",
    },
    {
      id: "address-head-allowed",
      method: "HEAD",
      url: "/api/sailing-recommendations/address-suggestions",
    },
    {
      blocked: true,
      id: "address-head-blocked",
      method: "HEAD",
      url: "/api/sailing-recommendations/address-suggestions",
    },
    {
      blocked: true,
      body: '{"mode":"walk"}',
      id: "unknown-post-blocked",
      method: "POST",
      url: "/api/sailing-recommendations/unknown",
    },
  ];
  for (const fixture of fixtures) {
    process.stdout.write(`${row(await observe(app, fixture))}\n`);
  }

  const optionsApp = paidOptionsApplication();
  const optionFixtures = [
    {
      captureAllow: true,
      id: "options-root-no-origin",
      method: "OPTIONS",
      url: "/api/sailing-recommendations",
    },
    {
      captureAllow: true,
      id: "options-root-slash-no-origin",
      method: "OPTIONS",
      url: "/api/sailing-recommendations/",
    },
    {
      captureAllow: true,
      id: "options-v2-no-origin",
      method: "OPTIONS",
      url: "/api/sailing-recommendations/v2",
    },
    {
      captureAllow: true,
      id: "options-v2-case-query-slash-no-origin",
      method: "OPTIONS",
      url: "/API/SAILING-RECOMMENDATIONS/V2/?fixture=1",
    },
    {
      captureAllow: true,
      id: "options-root-double-slash-no-origin",
      method: "OPTIONS",
      url: "/api/sailing-recommendations//",
    },
    {
      captureAllow: true,
      id: "options-v2-descendant-no-origin",
      method: "OPTIONS",
      url: "/api/sailing-recommendations/v2/descendant",
    },
    {
      captureAllow: true,
      id: "options-address-no-origin",
      method: "OPTIONS",
      url: "/api/sailing-recommendations/address-suggestions",
    },
    {
      captureAllow: true,
      id: "options-address-case-query-slash-no-origin",
      method: "OPTIONS",
      url: "/API/SAILING-RECOMMENDATIONS/ADDRESS-SUGGESTIONS/?fixture=1",
    },
    {
      captureAllow: true,
      id: "options-address-double-slash-no-origin",
      method: "OPTIONS",
      url: "/api/sailing-recommendations/address-suggestions//",
    },
    {
      captureAllow: true,
      id: "options-address-descendant-no-origin",
      method: "OPTIONS",
      url: "/api/sailing-recommendations/address-suggestions/descendant",
    },
    {
      captureCors: true,
      id: "options-root-trusted-origin",
      method: "OPTIONS",
      origin: "https://ferry.fyi",
      requestHeaders: "content-type",
      requestMethod: "POST",
      url: "/api/sailing-recommendations",
    },
    {
      captureCors: true,
      id: "options-root-untrusted-origin",
      method: "OPTIONS",
      origin: "https://untrusted.example",
      requestMethod: "POST",
      url: "/api/sailing-recommendations",
    },
    {
      captureCors: true,
      id: "options-address-trusted-origin",
      method: "OPTIONS",
      origin: "https://ferry.fyi",
      requestHeaders: "authorization",
      requestMethod: "POST",
      url: "/api/sailing-recommendations/address-suggestions",
    },
    {
      captureCors: true,
      id: "options-address-untrusted-origin",
      method: "OPTIONS",
      origin: "https://untrusted.example",
      requestMethod: "POST",
      url: "/api/sailing-recommendations/address-suggestions",
    },
    {
      body: '{"private-parser-canary":',
      id: "options-root-malformed-json",
      method: "OPTIONS",
      url: "/api/sailing-recommendations",
    },
    {
      blocked: true,
      body: '{"mode":"transit"}',
      id: "options-root-minute-blocked-parsed-mode",
      method: "OPTIONS",
      url: "/api/sailing-recommendations",
    },
    {
      blocked: true,
      body: '{"input":"ferry"}',
      id: "options-address-minute-blocked",
      method: "OPTIONS",
      url: "/api/sailing-recommendations/address-suggestions",
    },
    {
      blocked: true,
      id: "options-address-double-slash-minute-blocked",
      method: "OPTIONS",
      url: "/api/sailing-recommendations/address-suggestions//",
    },
    {
      blocked: true,
      body: '{"mode":"bicycle"}',
      id: "post-root-minute-blocked-before-daily-provider",
      method: "POST",
      url: "/api/sailing-recommendations",
    },
    {
      blocked: true,
      body: '{"input":"ferry"}',
      id: "post-address-minute-blocked-before-daily-provider",
      method: "POST",
      url: "/api/sailing-recommendations/address-suggestions",
    },
  ];
  // execute actual nested route, origin and parser boundaries
  for (const fixture of optionFixtures) {
    const observation = await observe(optionsApp, fixture);
    assert.ok(!observation.trace.includes("daily"), fixture.id);
    assert.ok(!observation.trace.includes("provider"), fixture.id);
    assert.ok(!observation.body.includes("private-parser-canary"), fixture.id);
    process.stdout.write(`${row(observation)}\n`);
  }
}

main().catch((error) => {
  process.stderr.write(`${error.stack ?? error}\n`);
  process.exitCode = 1;
});
