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
const traceBySubject = new Map();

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

// select one top-level for-of registration pass
function forOfRegistration(input) {
  const matches = input.statements.filter((node) => ts.isForOfStatement(node));
  assert.equal(matches.length, 1);
  return matches[0].getText(input);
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

// retain application-auth, owner and admin mount order
function verifyInstalledOrder() {
  const server = fs.readFileSync(path.join(root, "server/server.ts"), "utf8");
  const api = fs.readFileSync(
    path.join(root, "server/controllers/api/index.ts"),
    "utf8"
  );
  const admin = fs.readFileSync(
    path.join(root, "server/controllers/api/admin.ts"),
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
    'apiRouter.use("/admin", preventAdminCaching, requireAuth, adminRouter);',
    "apiRouter.use(apiNotFound);",
    "apiRouter.use(apiErrorHandler);",
  ]);
  ordered(admin, [
    "adminRouter.use(preventAdminCaching);",
    "adminRouter.use(requireOwnerAdmin);",
    'adminRouter.use("/users", adminUsersRouter);',
    'adminRouter.use("/ads", adminAdsRouter);',
    'adminRouter.use("/leaderboards", adminLeaderboardsRouter);',
    'adminRouter.use("/operations", adminOperationsRouter);',
    'adminRouter.use("/openai-cameras", adminOpenaiCamerasRouter);',
    'adminRouter.use("/notifications", adminNotificationsRouter);',
    'adminRouter.use("/content", adminContentRouter);',
    'adminRouter.use("/tickets", adminTicketsRouter);',
    'adminRouter.use("/terminal-locations", adminTerminalLocationsRouter);',
    'adminRouter.use("/features", adminFeaturesRouter);',
    'adminRouter.get("/features"',
    'adminRouter.put("/features"',
  ]);
}

// reject any route-local operation selected by automatic OPTIONS
function unexpectedRouteEffect(name) {
  return (request) => {
    request.fixtureTrace.push(`method-effect:${name}`);
    throw new Error(`OPTIONS reached ${name}`);
  };
}

// construct inert confirmation middleware while retaining source registration
function inertConfirmation(receipt) {
  return (options) => {
    assert.equal(typeof options.action, "string");
    assert.equal(typeof options.getTarget, "function");
    receipt.push(options.action);
    return unexpectedRouteEffect(`confirmation:${options.action}`);
  };
}

// compile one simple exported admin router from current registrations
function simpleRouter(relative, variable, count, confirmation) {
  const input = source(relative);
  return compile(
    [
      declaration(input, variable),
      ...registrations(input, variable, count),
      `exports.router = ${variable};`,
    ].join("\n"),
    { Router: express.Router, requireTypedConfirmation: confirmation }
  ).router;
}

// compile all ten production child routers without effect-capable imports
function buildChildRouters() {
  const confirmations = [];
  const confirmation = inertConfirmation(confirmations);
  const features = source("server/controllers/api/admin/features.ts");
  const notifications = source("server/controllers/api/admin/notifications.ts");
  const adminFeaturesRouter = compile(
    [
      declaration(features, "adminFeaturesRouter"),
      declaration(features, "featureFlags"),
      declaration(features, "registerFeatureFlagRoutes"),
      forOfRegistration(features),
      "exports.router = adminFeaturesRouter;",
    ].join("\n"),
    { Router: express.Router, requireTypedConfirmation: confirmation }
  ).router;
  const adminNotificationsRouter = compile(
    [
      declaration(notifications, "adminNotificationsRouter"),
      declaration(notifications, "notificationTarget"),
      ...registrations(notifications, "adminNotificationsRouter", 9),
      "exports.router = adminNotificationsRouter;",
    ].join("\n"),
    { Router: express.Router, requireTypedConfirmation: confirmation }
  ).router;
  const routers = {
    adminAdsRouter: simpleRouter(
      "server/controllers/api/admin/ads.ts",
      "adminAdsRouter",
      12,
      confirmation
    ),
    adminContentRouter: simpleRouter(
      "server/controllers/api/admin/content.ts",
      "adminContentRouter",
      7,
      confirmation
    ),
    adminFeaturesRouter,
    adminLeaderboardsRouter: simpleRouter(
      "server/controllers/api/admin/leaderboards.ts",
      "adminLeaderboardsRouter",
      7,
      confirmation
    ),
    adminNotificationsRouter,
    adminOpenaiCamerasRouter: simpleRouter(
      "server/controllers/api/admin/openaiCameras.ts",
      "adminOpenaiCamerasRouter",
      1,
      confirmation
    ),
    adminOperationsRouter: simpleRouter(
      "server/controllers/api/admin/operations.ts",
      "adminOperationsRouter",
      2,
      confirmation
    ),
    adminTerminalLocationsRouter: simpleRouter(
      "server/controllers/api/admin/terminalLocations.ts",
      "adminTerminalLocationsRouter",
      2,
      confirmation
    ),
    adminTicketsRouter: simpleRouter(
      "server/controllers/api/admin/tickets.ts",
      "adminTicketsRouter",
      2,
      confirmation
    ),
    adminUsersRouter: simpleRouter(
      "server/controllers/api/admin/users.ts",
      "adminUsersRouter",
      4,
      confirmation
    ),
  };
  assert.ok(confirmations.length > 0);
  return routers;
}

// project route path and method registration without executing handlers
function routeShape(router) {
  return router.stack
    .filter((layer) => layer.route)
    .map((layer) => [layer.route.path, Object.keys(layer.route.methods)]);
}

// select all method registrations at one exact route path
function methodsAt(router, routePath) {
  return routeShape(router)
    .filter(([candidate]) => candidate === routePath)
    .flatMap(([, methods]) => methods);
}

// assert one canonical exact route from every production child router
function assertChildShapes(routers) {
  assert.deepEqual(methodsAt(routers.adminUsersRouter, "/:subject"), [
    "delete",
  ]);
  assert.deepEqual(methodsAt(routers.adminAdsRouter, "/campaigns"), [
    "get",
    "post",
  ]);
  assert.deepEqual(
    methodsAt(routers.adminLeaderboardsRouter, "/checkins/:id"),
    ["delete"]
  );
  assert.deepEqual(methodsAt(routers.adminOperationsRouter, "/"), ["get"]);
  assert.deepEqual(methodsAt(routers.adminOpenaiCamerasRouter, "/"), ["get"]);
  assert.deepEqual(methodsAt(routers.adminNotificationsRouter, "/pause"), [
    "post",
  ]);
  assert.deepEqual(methodsAt(routers.adminContentRouter, "/maintenance"), [
    "put",
  ]);
  assert.deepEqual(methodsAt(routers.adminTicketsRouter, "/settings"), ["put"]);
  assert.deepEqual(
    methodsAt(routers.adminTerminalLocationsRouter, "/:terminalId"),
    ["put"]
  );
  assert.deepEqual(methodsAt(routers.adminFeaturesRouter, "/leaderboards"), [
    "get",
    "put",
  ]);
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

// create deterministic userinfo and email outcomes with request traces
function ownerDependencies() {
  return {
    // emulate only the documented userinfo outcome classes
    async getAuth0UserInfo(token) {
      const subject = token.replace(/^fixture:/, "");
      const trace = traceBySubject.get(subject);
      assert.ok(trace, subject);
      const attempt =
        trace.filter((entry) => entry.startsWith("owner:userinfo:")).length + 1;
      trace.push(`owner:userinfo:${attempt}`);
      // force the bounded retry path for unavailable and fallback subjects
      if (subject === "unavailable-subject" || subject === "fallback-subject") {
        throw new Error("inert userinfo failure");
      }
      return {
        email:
          subject === "foreign-subject"
            ? "foreign@example.com"
            : "anstosa@gmail.com",
        subject,
      };
    },
    // emulate only the post-retry email fallback
    async getAuth0UserEmail(subject) {
      const trace = traceBySubject.get(subject);
      assert.ok(trace, subject);
      // preserve the exact unavailable terminal branch
      if (subject === "unavailable-subject") {
        trace.push("owner:email:failed");
        throw new Error("inert email failure");
      }
      assert.equal(subject, "fallback-subject");
      trace.push("owner:email:owner");
      return "ANSTOSA@GMAIL.COM";
    },
  };
}

// compile the actual owner cache, retry and authorization declarations
function ownerAuthorization() {
  const input = source("server/controllers/api/admin/authorization.ts");
  const names = [
    "OWNER_EMAIL",
    "accessDenied",
    "identityUnavailable",
    "OWNER_VERIFICATION_TTL_MS",
    "OWNER_VERIFICATION_ATTEMPTS",
    "verifiedOwnerSubjects",
    "pendingOwnerVerifications",
    "isOwnerEmail",
    "isCachedOwnerSubject",
    "cacheOwnerSubject",
    "verifyOwnerUserInfo",
    "verifyOwnerIdentity",
    "getOwnerVerification",
    "requireOwnerAdmin",
  ];
  return compile(
    `${names.map((name) => declaration(input, name)).join("\n")}\n` +
      "exports.requireOwnerAdmin = requireOwnerAdmin;",
    {
      Date: Object.freeze({ now: () => 1_000 }),
      ...ownerDependencies(),
    }
  ).requireOwnerAdmin;
}

// compile actual application auth around an inert verified JWT handoff
function applicationAuth() {
  const input = source("server/controllers/api/auth.ts");
  const names = [
    "jwtValidationOptions",
    "validateJwt",
    "applyTokenRevocation",
    "requireAuth",
  ];
  const auth = () => (request, _response, next) => {
    const subject = request.get("x-fixture-subject");
    assert.equal(typeof subject, "string");
    request.fixtureTrace.push("application-auth:verified-inert");
    traceBySubject.set(subject, request.fixtureTrace);
    request.auth = {
      payload: { iat: 1_000, sub: subject },
      token: `fixture:${subject}`,
    };
    next();
  };
  const isApplicationTokenRevoked = (subject, issuedAt) => {
    assert.equal(issuedAt, 1_000);
    traceBySubject.get(subject).push("application-auth:revocation-clear");
    return Promise.resolve(false);
  };
  return compile(
    `${names.map((name) => declaration(input, name)).join("\n")}\n` +
      "exports.requireAuth = requireAuth;",
    {
      auth,
      getAuth0IssuerUrls: () => ["https://issuer.fixture/"],
      isApplicationTokenRevoked,
      process: { env: Object.freeze({ AUTH0_CLIENT_AUDIENCE: "fixture" }) },
    }
  ).requireAuth;
}

// build the source parent router in production mode
function buildAdminRouter() {
  const children = buildChildRouters();
  assertChildShapes(children);
  const owner = ownerAuthorization();
  const input = source("server/controllers/api/admin.ts");
  const compiled = compile(
    [
      declaration(input, "preventAdminCaching"),
      declaration(input, "adminRouter"),
      ...registrations(input, "adminRouter", 14),
      "exports.built = { adminRouter, preventAdminCaching };",
    ].join("\n"),
    { Router: express.Router, requireOwnerAdmin: owner, ...children }
  ).built;
  assert.deepEqual(methodsAt(compiled.adminRouter, "/features"), [
    "get",
    "put",
  ]);
  assert.equal(
    compiled.adminRouter.stack.filter((layer) => !layer.route).length,
    12
  );
  const cacheLayer = compiled.adminRouter.stack[0];
  const ownerLayer = compiled.adminRouter.stack[1];
  const actualCache = cacheLayer.handle;
  const actualOwner = ownerLayer.handle;
  cacheLayer.handle = (request, response, next) => {
    request.fixtureTrace.push("admin-inner-cache");
    actualCache(request, response, next);
  };
  ownerLayer.handle = (request, response, next) => {
    request.fixtureTrace.push("owner-authorize");
    actualOwner(request, response, next);
  };
  // seal every child and legacy parent method handler
  for (const [name, router] of Object.entries(children)) {
    sealMethodHandlers(router, name);
  }
  sealMethodHandlers(compiled.adminRouter, "admin-parent");
  return compiled;
}

// model one admitted outer shared quota without timers or persistence
function fixtureRateLimit(options) {
  const limit = rateLimits[options.identifier];
  assert.equal(options.limit, limit, options.identifier);
  assert.equal(options.windowMs, 60_000, options.identifier);
  assert.equal(options.legacyHeaders, false);
  assert.equal(options.standardHeaders, "draft-8");
  // expose any incorrect authenticated-route limiter selection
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
  throw new Error("admin OPTIONS oracle reached paid recommendation fallback");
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

// record entry into one actual middleware without changing its result
function traced(name, middleware) {
  return (request, response, next) => {
    request.fixtureTrace.push(name);
    middleware(request, response, next);
  };
}

// compose actual global/API policy, source auth and source admin router
function application() {
  const current = apiPolicy();
  const early = earlyPolicies();
  const admin = buildAdminRouter();
  const requireAuth = applicationAuth();
  const app = express();
  app.disable("x-powered-by");
  app.set("etag", "strong");
  app.use((request, _response, next) => {
    request.fixtureTrace = [];
    next();
  });
  app.use(early.createHttpSecurityMiddleware({ environment: "production" }));
  app.use(early.httpCachePolicy);
  app.use(express.json());
  const api = express.Router();
  api.use(traced("cors", current.createApiCorsMiddleware()));
  api.use(traced("wrap", current.wrapApiResponse));
  api.use(traced("sensitive", current.denyUntrustedSensitivePreflight));
  api.use(traced("paid-origin", current.denyUntrustedPaidProviderOrigin));
  api.use(current.createApiRateLimitMiddleware());
  api.use(
    "/admin",
    traced("admin-outer-cache", admin.preventAdminCaching),
    traced("application-auth", requireAuth),
    admin.adminRouter
  );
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
    const subject = fixture.subject ?? "owner-subject";
    Object.assign(request, {
      app,
      connection: socket,
      headers: { host: "ferry.fyi", "x-fixture-subject": subject },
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
      getHeader(name) {
        return output.get(name.toLowerCase());
      },
      getHeaders() {
        return Object.fromEntries(output);
      },
      removeHeader(name) {
        output.delete(name.toLowerCase());
      },
      setHeader(name, value) {
        output.set(name.toLowerCase(), String(value));
      },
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
      finalhandler(request, response, { env: "production", onerror() {} })
    );
  });
}

// emit exact owner, routing, representation and policy fields
function row(observation) {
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

// run owner outcomes, ten child routers, aliases and negative paths
async function main() {
  verifyInstalledOrder();
  const app = application();
  const fixtures = [
    {
      id: "owner-foreign-mismatch",
      subject: "foreign-subject",
      target: "/api/admin/features",
    },
    {
      id: "owner-unavailable",
      subject: "unavailable-subject",
      target: "/api/admin/features",
    },
    { id: "owner-success-features-exact", target: "/api/admin/features" },
    { id: "owner-cache-features-one-slash", target: "/api/admin/features/" },
    {
      id: "owner-cache-features-double-slash",
      target: "/api/admin/features//",
    },
    {
      id: "owner-fallback-features-leaderboards",
      subject: "fallback-subject",
      target: "/api/admin/features/leaderboards",
    },
    { id: "users-dynamic-delete", target: "/api/admin/users/fixture-subject" },
    { id: "users-malformed-param", target: "/api/admin/users/%ZZ" },
    { id: "ads-campaigns-get-post", target: "/api/admin/ads/campaigns" },
    { id: "ads-global-put", target: "/api/admin/ads/global" },
    {
      id: "leaderboards-checkin-delete",
      target: "/api/admin/leaderboards/checkins/fixture",
    },
    { id: "operations-root", target: "/api/admin/operations" },
    { id: "openai-cameras-root", target: "/api/admin/openai-cameras" },
    { id: "notifications-pause", target: "/api/admin/notifications/pause" },
    { id: "content-maintenance", target: "/api/admin/content/maintenance" },
    { id: "tickets-settings", target: "/api/admin/tickets/settings" },
    {
      id: "terminal-locations-put",
      target: "/api/admin/terminal-locations/123",
    },
    { id: "admin-unknown", target: "/api/admin/not-a-router" },
  ];
  // execute every independent installed Express routing fixture
  for (const fixture of fixtures) {
    const observation = await observe(app, fixture);
    assert.notEqual(observation.status, 401, fixture.id);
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
