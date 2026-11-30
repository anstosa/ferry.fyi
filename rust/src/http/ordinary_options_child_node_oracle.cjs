"use strict";

/* global Buffer, __dirname, process */

const assert = require("node:assert/strict");
const fs = require("node:fs");
const path = require("node:path");
const { EventEmitter } = require("node:events");
const { Readable } = require("node:stream");
const { createRequire } = require("node:module");
const { compileFunction } = require("node:vm");
const cors = require("cors");
const express = require("express");
const ts = require("typescript");

const root = path.resolve(__dirname, "../../..");
const expressRequire = createRequire(require.resolve("express"));
const finalhandler = expressRequire("finalhandler");
const fixedStatus = Object.freeze({
  coreReady: true,
  offline: false,
  warming: false,
});
const rateLimits = Object.freeze({
  "ad-measurement": 240,
  "anonymous-read": 600,
  "paid-provider": 15,
  "sensitive-lookup": 30,
  "upstream-refresh": 10,
});

assert.equal(expressRequire("./package.json").version, "5.3.0");
assert.equal(expressRequire("finalhandler/package.json").version, "2.1.1");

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

// retain ordered source registrations for one router variable
function registrations(input, name, expected) {
  const matches = input.statements.filter(
    (node) =>
      ts.isExpressionStatement(node) &&
      node.expression.getText(input).startsWith(`${name}.`)
  );
  assert.equal(matches.length, expected, name);
  return matches.map((node) => node.getText(input));
}

// compile only selected declarations against explicit inert capabilities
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

// retain global policy and the five selected API mounts in source order
function verifyInstalledOrder() {
  const server = fs.readFileSync(path.join(root, "server/server.ts"), "utf8");
  const api = fs.readFileSync(
    path.join(root, "server/controllers/api/index.ts"),
    "utf8"
  );
  // assert one complete ordered source sequence
  const ordered = (input, needles) => {
    let cursor = -1;
    // reject missing or reordered source tokens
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
    'apiRouter.use("/tickets", assignOptionalAuthUser, ticketRouter);',
    'apiRouter.use("/ios-migration", requireAuth, iosMigrationRouter);',
    'apiRouter.use("/user", requireAuth, userRouter);',
    'apiRouter.use("/supporter", requireAuth, supporterRouter);',
    "apiRouter.use(apiNotFound);",
    "apiRouter.use(apiErrorHandler);",
  ]);
}

// reject any route-local operation selected by automatic OPTIONS
function unexpectedRouteEffect(name) {
  return (request) => {
    request.fixtureTrace.push(`method-effect:${name}`);
    throw new Error(`OPTIONS reached ${name}`);
  };
}

// construct and validate the two nested iOS limiter declarations
function nestedRateLimit(receipt) {
  return (options) => {
    assert.equal(options.legacyHeaders, false);
    assert.equal(options.standardHeaders, "draft-8");
    receipt.push([options.identifier, options.limit, options.windowMs]);
    return unexpectedRouteEffect(`nested-rate:${options.identifier}`);
  };
}

// compile each actual child router from only its registration statements
function buildRouters() {
  const ads = source("server/controllers/api/ads.ts");
  const supporter = source("server/controllers/api/supporter.ts");
  const user = source("server/controllers/api/user.ts");
  const ios = source("server/controllers/api/iosMigration.ts");
  const tickets = source("server/controllers/api/tickets.ts");
  const nestedRates = [];
  const adsRouter = compile(
    [
      declaration(ads, "adsRouter"),
      declaration(ads, "requireTrustedMutationOrigin"),
      ...registrations(ads, "adsRouter", 4),
      "exports.router = adsRouter;",
    ].join("\n"),
    { Router: express.Router }
  ).router;
  const supporterRouter = compile(
    [
      declaration(supporter, "supporterRouter"),
      ...registrations(supporter, "supporterRouter", 5),
      "exports.router = supporterRouter;",
    ].join("\n"),
    { Router: express.Router }
  ).router;
  const userRouter = compile(
    [
      declaration(user, "userRouter"),
      ...registrations(user, "userRouter", 3),
      "exports.router = userRouter;",
    ].join("\n"),
    { Router: express.Router }
  ).router;
  const iosExports = compile(
    [
      declaration(ios, "preventMigrationCaching"),
      declaration(ios, "createIosMigrationRouter"),
      "exports.create = createIosMigrationRouter;",
    ].join("\n"),
    {
      MINUTE: 60_000,
      Router: express.Router,
      linkSecondaryIdentity: unexpectedRouteEffect("ios-link"),
      rateLimit: nestedRateLimit(nestedRates),
      reportMigrationStatus: unexpectedRouteEffect("ios-status"),
      sendSecondaryVerification: unexpectedRouteEffect("ios-verification"),
    }
  );
  const iosRouter = iosExports.create();
  const ticketRouter = compile(
    [
      declaration(tickets, "ticketRouter"),
      ...registrations(tickets, "ticketRouter", 2),
      "exports.router = ticketRouter;",
    ].join("\n"),
    { Router: express.Router }
  ).router;
  assert.deepEqual(nestedRates, [
    ["ios-migration-verification-email", 5, 900_000],
    ["ios-migration-link", 10, 900_000],
  ]);
  return { adsRouter, iosRouter, supporterRouter, ticketRouter, userRouter };
}

// project route path and method registration without executing handlers
function routeShape(router) {
  return router.stack
    .filter((layer) => layer.route)
    .map((layer) => [layer.route.path, Object.keys(layer.route.methods)]);
}

// assert the compiler-selected routers still match their current sources
function assertRouterShapes(routers) {
  assert.deepEqual(routeShape(routers.adsRouter), [
    ["/exposures", ["post"]],
    ["/measure", ["post"]],
    ["/click", ["post"]],
  ]);
  assert.deepEqual(routeShape(routers.supporterRouter), [
    ["/", ["get"]],
    ["/reconcile", ["post"]],
    ["/preferences", ["put"]],
    ["/management", ["post"]],
  ]);
  assert.deepEqual(routeShape(routers.userRouter), [
    ["/", ["get"]],
    ["/", ["post"]],
    ["/", ["delete"]],
  ]);
  assert.deepEqual(routeShape(routers.iosRouter), [
    ["/status", ["get"]],
    ["/verification-email", ["post"]],
    ["/link", ["post"]],
  ]);
  assert.deepEqual(routeShape(routers.ticketRouter), [
    ["/:ticketId", ["get"]],
    ["/:ticketId", ["delete"]],
  ]);
}

// trace actual router-wide privacy middleware without changing its result
function traceRouterUse(router, name, expected) {
  const layers = router.stack.filter((layer) => !layer.route);
  assert.equal(layers.length, expected, name);
  // wrap each actual USE layer only for receipt evidence
  for (const layer of layers) {
    const actual = layer.handle;
    layer.handle = (request, response, next) => {
      request.fixtureTrace.push(`child-use:${name}`);
      actual(request, response, next);
    };
  }
}

// seal every per-method handler against accidental OPTIONS execution
function sealMethodHandlers(router, name) {
  // retain route metadata while replacing effectful method handlers
  for (const layer of router.stack.filter((candidate) => candidate.route)) {
    // fail closed if Express dispatches any method-specific layer
    for (const methodLayer of layer.route.stack) {
      methodLayer.handle = unexpectedRouteEffect(
        `${name}:${layer.route.path}:${methodLayer.method}`
      );
    }
  }
}

// instrument privacy middleware and close all downstream effect edges
function prepareRouters(routers) {
  traceRouterUse(routers.adsRouter, "ads", 1);
  traceRouterUse(routers.supporterRouter, "supporter", 1);
  traceRouterUse(routers.iosRouter, "ios-migration", 1);
  traceRouterUse(routers.userRouter, "user", 0);
  traceRouterUse(routers.ticketRouter, "tickets", 0);
  // seal all five independent method tables
  for (const [name, router] of Object.entries({
    ads: routers.adsRouter,
    "ios-migration": routers.iosRouter,
    supporter: routers.supporterRouter,
    tickets: routers.ticketRouter,
    user: routers.userRouter,
  })) {
    sealMethodHandlers(router, name);
  }
}

// model one admitted outer shared quota without timers or persistence
function fixtureRateLimit(options) {
  const limit = rateLimits[options.identifier];
  assert.equal(options.limit, limit, options.identifier);
  assert.equal(options.windowMs, 60_000, options.identifier);
  assert.equal(options.legacyHeaders, false);
  assert.equal(options.standardHeaders, "draft-8");
  // expose the exact outer quota class selected before auth continuation
  return (request, response, next) => {
    request.fixtureTrace.push(`rate:${options.identifier}`);
    response.set("RateLimit", `"${options.identifier}"; r=${limit - 1}; t=60`);
    response.set(
      "RateLimit-Policy",
      `"${options.identifier}"; q=${limit}; w=60; pk=:MDAwMDAwMDAwMDAw:`
    );
    next();
  };
}

// reject the paid response helper outside this fixture's route set
function unexpectedRecommendation() {
  throw new Error("child OPTIONS oracle reached paid recommendation fallback");
}

// compile current ordinary API policy around deterministic pure inputs
function apiPolicy() {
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
      process: { env: Object.freeze({}) },
      rateLimit: fixtureRateLimit,
      unavailableRecommendation: unexpectedRecommendation,
    }
  ).policy;
}

// compile current global security and cache policies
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

// record parser execution while preserving the installed no-body decision
function tracedParser(name, parser) {
  return (request, response, next) => {
    request.fixtureTrace.push(`parser:${name}`);
    parser(request, response, (error) => {
      request.fixtureTrace.push(`parser:${name}:${error ? "error" : "next"}`);
      next(error);
    });
  };
}

// provide an explicit non-cryptographic auth continuation for child routing
function authContinuation(kind) {
  return (request, response, next) => {
    const requested = request.get("x-fixture-auth-mode") ?? "anonymous";
    const mode = kind === "required" ? "verified" : requested;
    assert.ok(mode === "anonymous" || mode === "verified");
    request.fixtureTrace.push(`auth:${kind}:${mode}:inert`);
    // project only the verified locals used by downstream route ownership
    if (mode === "verified") {
      response.locals.user = { iat: 1_000, sub: "fixture-subject" };
    }
    next();
  };
}

// compose actual global/API policies around source-built child routers
function application() {
  const routers = buildRouters();
  assertRouterShapes(routers);
  prepareRouters(routers);
  const current = apiPolicy();
  const early = earlyPolicies();
  const app = express();
  app.disable("x-powered-by");
  app.set("etag", "strong");
  app.use((request, _response, next) => {
    request.fixtureTrace = [];
    next();
  });
  app.use(early.createHttpSecurityMiddleware({ environment: "production" }));
  app.use(early.httpCachePolicy);
  app.use("/api/ads", tracedParser("ads-json", express.json({ limit: "2kb" })));
  app.use(tracedParser("json", express.json()));
  const api = express.Router();
  api.use(traced("cors", current.createApiCorsMiddleware()));
  api.use(traced("wrap", current.wrapApiResponse));
  api.use(traced("sensitive", current.denyUntrustedSensitivePreflight));
  api.use(traced("paid-origin", current.denyUntrustedPaidProviderOrigin));
  api.use(current.createApiRateLimitMiddleware());
  const optional = authContinuation("optional");
  const required = authContinuation("required");
  api.use("/ads", optional, routers.adsRouter);
  api.use("/tickets", optional, routers.ticketRouter);
  api.use("/ios-migration", required, routers.iosRouter);
  api.use("/user", required, routers.userRouter);
  api.use("/supporter", required, routers.supporterRouter);
  api.use((request, response) => {
    request.fixtureTrace.push("api-not-found");
    current.apiNotFound(request, response);
  });
  app.use("/api", api);
  // preserve the actual four-argument API error terminal
  app.use("/api", (error, request, response, next) => {
    assert.equal(typeof next, "function");
    request.fixtureTrace.push("api-error");
    current.apiErrorHandler(error, request, response, next);
  });
  return app;
}

// record entry into one actual middleware without changing its result
function traced(name, middleware) {
  return (request, response, next) => {
    request.fixtureTrace.push(name);
    middleware(request, response, next);
  };
}

// execute one complete virtual OPTIONS request without a listener
function observe(app, fixture) {
  return new Promise((resolve, reject) => {
    const request = Readable.from([Buffer.alloc(0)]);
    Object.setPrototypeOf(request, express.request);
    const socket = Object.assign(new EventEmitter(), {
      encrypted: true,
      remoteAddress: "192.0.2.117",
      // reject any attempted transport teardown
      destroy() {
        reject(new Error("fixture unexpectedly destroyed its virtual socket"));
      },
    });
    const headers = {
      host: "ferry.fyi",
      "x-fixture-auth-mode": fixture.authMode ?? "anonymous",
    };
    Object.assign(request, {
      app,
      connection: socket,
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
      locals: Object.create(null),
      req: request,
      statusCode: 200,
      // expose case-insensitive fields to Express and finalhandler
      getHeader(name) {
        return output.get(name.toLowerCase());
      },
      // expose the complete field set to Express helpers
      getHeaders() {
        return Object.fromEntries(output);
      },
      // allow senders to clear stale representation metadata
      removeHeader(name) {
        output.delete(name.toLowerCase());
      },
      // retain only stable string wire values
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
          locals: this.locals,
          status: this.statusCode,
          trace: request.fixtureTrace,
        });
      },
    });
    request.res = response;
    app.handle(
      request,
      response,
      finalhandler(request, response, {
        env: "production",
        // suppress expected unmatched-route diagnostics
        onerror() {},
      })
    );
  });
}

// emit exact routing, representation, privacy and auth-continuation fields
function row(observation) {
  // normalize absent fields for stable tab-separated output
  const field = (name) => observation.headers.get(name) ?? "-";
  return [
    observation.id,
    observation.status,
    field("allow"),
    observation.body.toString("hex") || "-",
    field("content-type"),
    field("content-length"),
    field("etag"),
    field("cache-control"),
    field("cdn-cache-control"),
    field("surrogate-control"),
    field("x-robots-tag"),
    field("ratelimit"),
    field("ratelimit-policy"),
    field("retry-after"),
    field("access-control-allow-origin"),
    field("vary"),
    field("permissions-policy"),
    field("referrer-policy"),
    field("content-security-policy"),
    field("x-frame-options"),
    field("strict-transport-security"),
    field("x-content-type-options"),
    observation.locals.user?.sub ?? "-",
    observation.locals.user?.iat ?? "-",
    observation.trace.join(","),
  ].join("\t");
}

// run source route, alias, malformed path and fallback boundaries
async function main() {
  verifyInstalledOrder();
  const app = application();
  const fixtures = [
    {
      id: "ads-exposures-anonymous",
      target: "/api/ads/exposures",
    },
    {
      id: "ads-measure-anonymous",
      target: "/api/ads/measure",
    },
    {
      authMode: "verified",
      id: "ads-click-verified",
      target: "/api/ads/click",
    },
    {
      id: "ads-unknown",
      target: "/api/ads/unknown",
    },
    {
      id: "supporter-root",
      target: "/api/supporter",
    },
    {
      id: "supporter-reconcile",
      target: "/api/supporter/reconcile",
    },
    {
      id: "supporter-preferences",
      target: "/api/supporter/preferences",
    },
    {
      id: "supporter-management",
      target: "/api/supporter/management",
    },
    {
      id: "supporter-mismatch",
      target: "/api/supporter/management/extra",
    },
    {
      id: "user-root",
      target: "/api/user",
    },
    {
      id: "user-root-trailing-slash",
      target: "/api/user/",
    },
    {
      id: "user-root-double-slash",
      target: "/api/user//",
    },
    {
      id: "user-absent-descendant",
      target: "/api/user/missing",
    },
    {
      id: "ios-status-lowercase",
      target: "/api/ios-migration/status",
    },
    {
      id: "ios-verification-email",
      target: "/api/ios-migration/verification-email",
    },
    {
      id: "ios-link",
      target: "/api/ios-migration/link",
    },
    {
      id: "ios-status-uppercase-early-cache",
      target: "/API/IOS-MIGRATION/STATUS",
    },
    {
      id: "tickets-single-param-anonymous",
      target: "/api/tickets/fixture-ticket",
    },
    {
      authMode: "verified",
      id: "tickets-encoded-slash-verified",
      target: "/api/tickets/%2F",
    },
    {
      id: "tickets-malformed-percent",
      target: "/api/tickets/%ZZ",
    },
    {
      id: "tickets-malformed-utf8",
      target: "/api/tickets/%FF",
    },
    {
      id: "tickets-descendant",
      target: "/api/tickets/fixture/extra",
    },
  ];
  // execute every independent installed Express routing fixture
  for (const fixture of fixtures) {
    const observation = await observe(app, fixture);
    assert.ok(
      !observation.trace.some((entry) => entry.startsWith("method-effect:")),
      fixture.id
    );
    process.stdout.write(`${row(observation)}\n`);
  }
}

// expose one deterministic failure rather than a partial receipt
main().catch((error) => {
  process.stderr.write(`${error.stack ?? error}\n`);
  process.exitCode = 1;
});
