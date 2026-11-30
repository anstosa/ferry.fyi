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
const { rateLimit: installedRateLimit } = require("express-rate-limit");
const ts = require("typescript");

const root = path.resolve(__dirname, "../../..");
const fixedStatus = Object.freeze({
  coreReady: true,
  offline: false,
  warming: false,
});
const fixtureEnvironment = Object.freeze({
  BASE_URL: "https://trusted.example/frontend",
  TRUSTED_API_ORIGINS:
    " https://partner.example/path , garbage, https://mixed.example:444/app ",
});

// read one current TypeScript unit without importing its runtime graph
function source(relative) {
  const filename = path.join(root, relative);
  return ts.createSourceFile(
    filename,
    fs.readFileSync(filename, "utf8"),
    ts.ScriptTarget.ES2022,
    true
  );
}

// select exactly one top-level variable declaration by source name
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

// compile only selected declarations against inert fixture capabilities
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

// retain the actual parser and ordinary API middleware order
function verifyInstalledOrder() {
  const server = fs.readFileSync(path.join(root, "server/server.ts"), "utf8");
  const api = fs.readFileSync(
    path.join(root, "server/controllers/api/index.ts"),
    "utf8"
  );
  // assert one exact ordered source sequence
  const ordered = (input, needles) => {
    let cursor = -1;
    // reject missing or reordered owner tokens
    for (const needle of needles) {
      const next = input.indexOf(needle, cursor + 1);
      assert.notEqual(next, -1, needle);
      assert.ok(next > cursor, needle);
      cursor = next;
    }
  };
  ordered(server, [
    "app.use(createHttpSecurityMiddleware());",
    "app.use(httpCachePolicy);",
    'app.use("/api/ads", express.json({ limit: "2kb" }));',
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
    'apiRouter.use("/ads", assignOptionalAuthUser, adsRouter);',
    'apiRouter.use("/sailing-recommendations", sailingRecommendationRouter);',
    'apiRouter.use("/admin", preventAdminCaching, requireAuth, adminRouter);',
    'apiRouter.use("/user", requireAuth, userRouter);',
    "apiRouter.use(apiNotFound);",
    "apiRouter.use(apiErrorHandler);",
  ]);
}

// validate one source-created ordinary limiter configuration
function assertRateOptions(options) {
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
  return expected[options.identifier][0];
}

// execute accepted limiter dispatch without a store or clock dependency
function fixtureRateLimit(options) {
  const limit = assertRateOptions(options);
  // model one deterministic admitted hit only
  return (request, response, next) => {
    request.fixtureTrace.push(`rate:${options.identifier}`);
    response.set("RateLimit", `"${options.identifier}"; r=${limit - 1}; t=60`);
    response.set(
      "RateLimit-Policy",
      `"${options.identifier}"; q=${limit}; w=60; pk=:fixture:`
    );
    next();
  };
}

// retain one deterministic local counter without timers or persistence
class FixedQuotaStore {
  constructor(initial, windowMs) {
    this.initial = initial;
    this.windowMs = windowMs;
    this.localKeys = true;
    this.counts = new Map();
  }

  // confirm the installed limiter initialized the source window
  init(options) {
    assert.equal(options.windowMs, this.windowMs);
  }

  // increment one in-memory key against the fixed clock
  async increment(key) {
    assert.equal(key, "192.0.2.117");
    const totalHits = (this.counts.get(key) ?? this.initial) + 1;
    this.counts.set(key, totalHits);
    return {
      resetTime: new Date(1_800_000_060_000),
      totalHits,
    };
  }

  // reject an unused decrement path
  async decrement() {
    assert.fail("preflight quota store unexpectedly decremented");
  }

  // support the installed middleware's public reset binding
  async resetKey(key) {
    this.counts.delete(key);
  }
}

// run the installed limiter with only fixed local store and clock effects
function realFixtureRateLimit(options) {
  assertRateOptions(options);
  const initial = options.identifier === "ad-measurement" ? 239 : 0;
  const middleware = installedRateLimit({
    ...options,
    store: new FixedQuotaStore(initial, options.windowMs),
  });
  // expose the exact shared limiter selected by source dispatch
  return (request, response, next) => {
    request.fixtureTrace.push(`rate-real:${options.identifier}`);
    return middleware(request, response, next);
  };
}

// reject every dependency that is outside preflight policy
function unexpected(name) {
  return () => {
    throw new Error(`preflight oracle reached ${name}`);
  };
}

// compile the current ordinary API policy with deterministic pure inputs
function apiPolicy(rateLimitBinding = fixtureRateLimit) {
  const input = source("server/lib/httpApiPolicy.ts");
  const names = [
    "API_RATE_LIMITS",
    "asPositiveInteger",
    "normalizeApiPathname",
    "pathnameFor",
    "classifyApiRequest",
    "trustedOrigins",
    "API_CLIENT_ERRORS",
    "requestOrigin",
    "createApiCorsMiddleware",
    "createLimiter",
    "createApiRateLimitMiddleware",
    "denyUntrustedPaidProviderOrigin",
    "applyApiErrorHeaders",
    "isWrappedApiBody",
    "wrapApiBody",
    "wrapApiResponse",
    "sendApiError",
    "apiNotFound",
    "statusForError",
    "apiErrorHandler",
    "denyUntrustedSensitivePreflight",
  ];
  return compile(
    `${names.map((name) => declaration(input, name)).join("\n")}\n` +
      "exports.policy = { createApiCorsMiddleware, wrapApiResponse, " +
      "denyUntrustedSensitivePreflight, denyUntrustedPaidProviderOrigin, " +
      "createApiRateLimitMiddleware, apiNotFound, apiErrorHandler };",
    {
      cors,
      getWsfStatus: () => fixedStatus,
      process: { env: fixtureEnvironment },
      rateLimit: rateLimitBinding,
      unavailableRecommendation: unexpected("recommendation fallback"),
    }
  ).policy;
}

// compile the actual early security and API cache policies
function earlyPolicies() {
  const security = source("server/lib/httpSecurity.ts");
  const cache = source("server/lib/httpCachePolicy.ts");
  return {
    ...compile(
      [
        "asReportUri",
        "buildCspReportOnlyPolicy",
        "createHttpSecurityMiddleware",
      ]
        .map((name) => declaration(security, name))
        .join("\n"),
      { process: { env: Object.freeze({}) } }
    ),
    ...compile(
      [
        "DISCOVERY_CACHE_CONTROL",
        "NO_STORE_CACHE_CONTROL",
        "DISCOVERY_PATHS",
        "classifyHttpCache",
        "httpCachePolicy",
      ]
        .map((name) => declaration(cache, name))
        .join("\n"),
      {}
    ),
  };
}

// record entry into one actual middleware without changing its result
function traced(name, middleware) {
  return (request, response, next) => {
    request.fixtureTrace.push(name);
    middleware(request, response, next);
  };
}

// compose the production parser and ordinary policy without route providers
function application({ markerRoutes = false, rateLimitBinding } = {}) {
  const policy = apiPolicy(rateLimitBinding);
  const early = earlyPolicies();
  const app = express();
  app.disable("x-powered-by");
  app.set("etag", "strong");
  app.use(
    early.createHttpSecurityMiddleware({
      environment: "production",
    })
  );
  app.use(early.httpCachePolicy);
  const adsJson = express.json({ limit: "2kb" });
  app.use("/api/ads", (request, response, next) => {
    request.fixtureTrace.push("ads-json:start");
    // preserve the ads parser's real success and error continuations
    adsJson(request, response, (error) => {
      if (error) {
        request.fixtureTrace.push(`ads-json:error:${error.status ?? 500}`);
        next(error);
        return;
      }
      request.fixtureTrace.push(
        request.body === undefined ? "ads-json:none" : "ads-json:parsed"
      );
      next();
    });
  });
  const json = express.json();
  app.use((request, response, next) => {
    request.fixtureTrace.push("json:start");
    // preserve the parser's real success and error continuations
    json(request, response, (error) => {
      if (error) {
        request.fixtureTrace.push(`json:error:${error.status ?? 500}`);
        next(error);
        return;
      }
      request.fixtureTrace.push(
        request.body === undefined ? "json:none" : "json:parsed"
      );
      next();
    });
  });
  const api = express.Router();
  api.use(traced("cors", policy.createApiCorsMiddleware()));
  api.use(traced("wrap", policy.wrapApiResponse));
  api.use(traced("sensitive", policy.denyUntrustedSensitivePreflight));
  api.use(traced("paid-origin", policy.denyUntrustedPaidProviderOrigin));
  api.use(policy.createApiRateLimitMiddleware());
  // replace provider-capable children with explicit continuation sentinels
  if (markerRoutes) {
    api.use("/user", continuationMarker("auth-user"));
    api.use("/admin", continuationMarker("owner-admin"));
    api.use("/sailing-recommendations", continuationMarker("paid-router"));
    api.use("/ads/event", continuationMarker("ads-event"));
  }
  api.use((request, response) => {
    request.fixtureTrace.push("not-found");
    policy.apiNotFound(request, response);
  });
  app.use("/api", api);
  // preserve the four-argument API parser error terminal
  app.use("/api", (error, request, response, next) => {
    assert.equal(typeof next, "function");
    request.fixtureTrace.push("api-error");
    policy.apiErrorHandler(error, request, response, next);
  });
  return app;
}

// terminate after proving that shared policy delegated to one child boundary
function continuationMarker(name) {
  return (request, response) => {
    const body = Buffer.from(`marker:${name}`);
    request.fixtureTrace.push(`marker:${name}`);
    response.statusCode = 299;
    response.setHeader("Content-Type", "text/plain; charset=utf-8");
    response.setHeader("Content-Length", String(body.length));
    response.end(body);
  };
}

// execute one complete request using only in-memory streams
function observe(app, fixture) {
  return new Promise((resolve, reject) => {
    const body = fixture.body ?? Buffer.alloc(0);
    const request = Readable.from([body]);
    Object.setPrototypeOf(request, express.request);
    const socket = Object.assign(new EventEmitter(), {
      encrypted: true,
      remoteAddress: fixture.remoteAddress ?? "127.0.0.1",
      // reject every attempt to own a real transport
      destroy() {
        reject(new Error("preflight fixture destroyed its virtual socket"));
      },
    });
    const headers = {
      host: "ferry.fyi",
      ...(fixture.origin === undefined ? {} : { origin: fixture.origin }),
      ...(fixture.requestMethod === undefined
        ? {}
        : { "access-control-request-method": fixture.requestMethod }),
      ...(fixture.requestHeaders === undefined
        ? {}
        : { "access-control-request-headers": fixture.requestHeaders }),
      ...(body.length === 0
        ? {}
        : {
            "content-length": String(body.length),
            "content-type": "application/json",
          }),
    };
    Object.assign(request, {
      app,
      connection: socket,
      fixtureTrace: [],
      headers,
      httpVersionMajor: 1,
      method: "OPTIONS",
      originalUrl: fixture.target,
      socket,
      url: fixture.target,
    });
    const output = new Map();
    const response = Object.assign(Object.create(express.response), {
      app,
      req: request,
      statusCode: 200,
      // expose case-insensitive fields to installed middleware
      getHeader(name) {
        return output.get(name.toLowerCase());
      },
      // expose the complete field set to Express helpers
      getHeaders() {
        return Object.fromEntries(output);
      },
      // allow senders to clear obsolete representation metadata
      removeHeader(name) {
        output.delete(name.toLowerCase());
      },
      // retain stable string wire values
      setHeader(name, value) {
        output.set(name.toLowerCase(), String(value));
      },
      // settle the one virtual response
      end(value, encoding) {
        resolve({
          body:
            value === undefined
              ? Buffer.alloc(0)
              : Buffer.from(value, encoding),
          headers: output,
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

// emit all stable policy fields needed by the Rust comparison
function row(observation) {
  // normalize absent fields for tab-separated output
  const field = (name) => observation.headers.get(name) ?? "-";
  return [
    observation.id,
    observation.status,
    observation.body.toString("hex") || "-",
    field("access-control-allow-origin"),
    field("vary"),
    field("access-control-allow-methods"),
    field("access-control-allow-headers"),
    field("access-control-allow-credentials"),
    field("content-type"),
    field("content-length"),
    field("cache-control"),
    field("cdn-cache-control"),
    field("surrogate-control"),
    field("x-robots-tag"),
    field("permissions-policy"),
    field("referrer-policy"),
    field("content-security-policy"),
    field("x-frame-options"),
    field("strict-transport-security"),
    field("x-content-type-options"),
    field("ratelimit"),
    field("ratelimit-policy"),
    field("retry-after"),
    field("etag"),
    observation.trace.join(","),
  ].join("\t");
}

// run public, trusted, rejected, delegated and parser cases sequentially
async function main() {
  verifyInstalledOrder();
  const app = application();
  const exactHeaders = "X-Ferry-Fixture, content-type";
  const fixtures = [
    {
      id: "wildcard-anonymous-exact-headers",
      origin: "https://untrusted.example",
      requestHeaders: exactHeaders,
      requestMethod: "GET",
      target: "/api/schedule",
    },
    {
      id: "wildcard-absent-method-headers",
      origin: "https://untrusted.example",
      target: "/api/schedule",
    },
    {
      id: "wildcard-empty-method-headers",
      origin: "https://untrusted.example",
      requestHeaders: "",
      requestMethod: "",
      target: "/api/schedule",
    },
    {
      id: "trusted-paid-reflected-exact-headers",
      origin: "https://partner.example",
      requestHeaders: exactHeaders,
      requestMethod: "POST",
      target: "/api/sailing-recommendations",
    },
    {
      id: "same-origin-protected-reflected",
      origin: "https://ferry.fyi",
      requestHeaders: "Authorization",
      requestMethod: "DELETE",
      target: "/api/user",
    },
    {
      id: "refresh-options-before-requested-post",
      origin: "https://untrusted.example",
      requestHeaders: "authorization",
      requestMethod: "POST",
      target: "/api/vessels/refresh",
    },
    {
      id: "denied-protected-ads-post",
      origin: "https://untrusted.example",
      requestHeaders: "content-type",
      requestMethod: "POST",
      target: "/api/ads/event",
    },
    {
      id: "denied-paid-untrusted",
      origin: "https://untrusted.example",
      requestHeaders: "content-type",
      requestMethod: "POST",
      target: "/api/sailing-recommendations",
    },
    {
      id: "continued-requested-anonymous-ads-get",
      origin: "https://untrusted.example",
      requestMethod: "GET",
      target: "/api/ads/event",
    },
    {
      id: "continued-no-origin-protected",
      requestMethod: "DELETE",
      target: "/api/user",
    },
    {
      id: "continued-empty-origin-protected",
      origin: "",
      requestMethod: "DELETE",
      target: "/api/user",
    },
    {
      body: Buffer.from('{"private-parser-canary":'),
      id: "malformed-ads-json-precedes-global-cors",
      origin: "https://untrusted.example",
      requestMethod: "GET",
      target: "/api/ads/event",
    },
    {
      body: Buffer.from('{"private-parser-canary":'),
      id: "malformed-json-precedes-cors",
      origin: "https://untrusted.example",
      requestMethod: "GET",
      target: "/api/schedule",
    },
  ];
  // execute every independent policy fixture
  for (const fixture of fixtures) {
    const observation = await observe(app, fixture);
    assert.ok(!observation.body.includes("private-parser-canary"), fixture.id);
    process.stdout.write(`${row(observation)}\n`);
  }

  const conventional = [
    {
      id: "continued-api-root-no-origin",
      target: "/api",
    },
    {
      id: "continued-no-such-child-no-origin",
      target: "/api/no-such-child",
    },
  ];
  // retain actual apiNotFound outcomes after conventional continuation
  for (const fixture of conventional) {
    process.stdout.write(`${row(await observe(app, fixture))}\n`);
  }

  const markerApp = application({ markerRoutes: true });
  const markers = [
    {
      id: "nested-auth-user-marker",
      requestMethod: "GET",
      target: "/api/user",
    },
    {
      id: "nested-owner-admin-marker",
      requestMethod: "GET",
      target: "/api/admin/fixture",
    },
    {
      id: "continued-paid-no-origin-router-marker",
      requestMethod: "POST",
      target: "/api/sailing-recommendations",
    },
  ];
  // prove only child-boundary arrival with non-production marker statuses
  for (const fixture of markers) {
    process.stdout.write(`${row(await observe(markerApp, fixture))}\n`);
  }

  const savedNow = Date.now;
  Date.now = () => 1_800_000_000_000;
  try {
    const quotaApp = application({
      markerRoutes: true,
      rateLimitBinding: realFixtureRateLimit,
    });
    const quota = {
      origin: "https://untrusted.example",
      remoteAddress: "192.0.2.117",
      requestMethod: "GET",
      target: "/api/ads/event",
    };
    // consume the final source-configured ad-measurement credit
    process.stdout.write(
      `${row(
        await observe(quotaApp, {
          ...quota,
          id: "real-ad-quota-final-credit-marker",
        })
      )}\n`
    );
    // observe the next request through the source non-paid 429 handler
    process.stdout.write(
      `${row(
        await observe(quotaApp, {
          ...quota,
          id: "real-ad-quota-rate-limited",
        })
      )}\n`
    );
    // close real sensitive limiter plus actual fallback composition
    process.stdout.write(
      `${row(
        await observe(quotaApp, {
          id: "continued-sensitive-no-child",
          remoteAddress: "192.0.2.117",
          target: "/api/ad-reports",
        })
      )}\n`
    );
  } finally {
    Date.now = savedNow;
  }
}

// expose one deterministic failure rather than a partial receipt
main().catch((error) => {
  process.stderr.write(`${error.stack ?? error}\n`);
  process.exitCode = 1;
});
