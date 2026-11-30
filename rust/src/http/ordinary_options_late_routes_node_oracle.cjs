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
const { auth: installedAuth } = require("express-oauth2-jwt-bearer");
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
assert.equal(
  require("express-oauth2-jwt-bearer/package.json").version,
  "1.11.0"
);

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

// retain current policy and late-router mount order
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
    'apiRouter.use("/features", featureRouter);',
    'apiRouter.use("/leaderboards", leaderboardRouter);',
    "apiRouter.use(apiNotFound);",
    "apiRouter.use(apiErrorHandler);",
  ]);
}

// reject any method-specific operation selected by automatic OPTIONS
function unexpectedMethodEffect(name) {
  return (request) => {
    request.fixtureTrace.push(`method-effect:${name}`);
    throw new Error(`OPTIONS reached ${name}`);
  };
}

// compile actual nested requireAuth with one trusted inert validator
function nestedAuth() {
  const input = source("server/controllers/api/auth.ts");
  const names = [
    "jwtValidationOptions",
    "validateJwt",
    "applyTokenRevocation",
    "requireAuth",
  ];
  const auth = (options) => {
    const installed = installedAuth(options);
    return (request, response, next) => {
      // exercise the installed local missing-token refusal
      if (request.get("x-fixture-auth-outcome") === "missing-jwt") {
        request.fixtureTrace.push("nested-auth:installed-missing-jwt");
        installed(request, response, next);
        return;
      }
      const subject = request.get("x-fixture-subject") ?? "enabled-subject";
      request.fixtureTrace.push("nested-auth:verified-inert");
      traceBySubject.set(subject, request.fixtureTrace);
      request.auth = {
        payload: { iat: 1_000, sub: subject },
        token: `fixture:${subject}`,
      };
      next();
    };
  };
  const isApplicationTokenRevoked = (subject, issuedAt) => {
    assert.equal(issuedAt, 1_000);
    traceBySubject.get(subject).push("nested-auth:revocation-clear");
    return Promise.resolve(false);
  };
  return compile(
    `${names.map((name) => declaration(input, name)).join("\n")}\n` +
      "exports.requireAuth = requireAuth;",
    {
      auth,
      getAuth0IssuerUrls: () => [
        {
          alg: "HS256",
          issuer: "https://issuer.fixture/",
          secret: "fixture-secret-not-a-credential",
        },
      ],
      isApplicationTokenRevoked,
      process: { env: Object.freeze({ AUTH0_CLIENT_AUDIENCE: "fixture" }) },
    }
  ).requireAuth;
}

// provide deterministic private feature-gate outcomes by trusted subject
function featureGates() {
  return {
    async automaticLeaderboardCheckinsEnabledForSubject(subject) {
      const trace = traceBySubject.get(subject);
      assert.ok(trace, subject);
      // surface the automatic gate failure class
      if (subject === "automatic-throw-subject") {
        trace.push("gate:automatic:throw");
        throw new Error("inert automatic feature failure");
      }
      const enabled = subject !== "automatic-disabled-subject";
      trace.push(`gate:automatic:${enabled ? "enabled" : "disabled"}`);
      return enabled;
    },
    async leaderboardsEnabledForSubject(subject) {
      const trace = traceBySubject.get(subject);
      assert.ok(trace, subject);
      // surface the parent gate failure class
      if (subject === "throw-subject") {
        trace.push("gate:leaderboards:throw");
        throw new Error("inert leaderboard feature failure");
      }
      const enabled = subject !== "disabled-subject";
      trace.push(`gate:leaderboards:${enabled ? "enabled" : "disabled"}`);
      return enabled;
    },
  };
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

// seal every per-method handler against accidental OPTIONS execution
function sealMethodHandlers(router, name) {
  // retain route metadata while replacing effectful method handlers
  for (const layer of router.stack.filter((candidate) => candidate.route)) {
    // fail closed if Express dispatches any method-specific layer
    for (const methodLayer of layer.route.stack) {
      methodLayer.handle = unexpectedMethodEffect(
        `${name}:${layer.route.path}:${methodLayer.method}`
      );
    }
  }
}

// compile the actual feature and leaderboard route registrations
function buildRouters() {
  const requireAuth = nestedAuth();
  const features = source("server/controllers/api/features.ts");
  const leaderboards = source("server/controllers/api/leaderboards.ts");
  const featureRouter = compile(
    [
      declaration(features, "featureRouter"),
      ...registrations(features, "featureRouter", 2),
      "exports.router = featureRouter;",
    ].join("\n"),
    { Router: express.Router, requireAuth }
  ).router;
  const leaderboardRouter = compile(
    [
      declaration(leaderboards, "leaderboardRouter"),
      declaration(leaderboards, "rejectDisabledLeaderboard"),
      declaration(leaderboards, "requirePublicLeaderboards"),
      ...registrations(leaderboards, "leaderboardRouter", 21),
      "exports.router = leaderboardRouter;",
    ].join("\n"),
    { Router: express.Router, requireAuth, ...featureGates() }
  ).router;
  assert.deepEqual(methodsAt(featureRouter, "/me"), ["get"]);
  assert.deepEqual(methodsAt(leaderboardRouter, "/account"), ["delete"]);
  assert.deepEqual(methodsAt(leaderboardRouter, "/preferences"), [
    "get",
    "put",
  ]);
  assert.deepEqual(
    methodsAt(leaderboardRouter, "/checkins/terminals/:terminalId/status"),
    ["get"]
  );
  assert.deepEqual(methodsAt(leaderboardRouter, "/automatic/disable"), [
    "post",
  ]);
  assert.equal(
    leaderboardRouter.stack.filter((layer) => !layer.route).length,
    4
  );
  const useNames = [
    "nested-auth",
    "private-cache",
    "leaderboards-gate",
    "automatic-gate",
  ];
  // trace every actual router-wide middleware boundary
  for (const [index, name] of useNames.entries()) {
    const layer = leaderboardRouter.stack.filter((item) => !item.route)[index];
    const actual = layer.handle;
    layer.handle = (request, response, next) => {
      request.fixtureTrace.push(`leaderboard-use:${name}`);
      return actual(request, response, next);
    };
  }
  sealMethodHandlers(featureRouter, "features");
  sealMethodHandlers(leaderboardRouter, "leaderboards");
  return { featureRouter, leaderboardRouter };
}

// model one admitted outer shared quota without timers or persistence
function fixtureRateLimit(options) {
  const limit = rateLimits[options.identifier];
  assert.equal(options.limit, limit, options.identifier);
  assert.equal(options.windowMs, 60_000, options.identifier);
  assert.equal(options.legacyHeaders, false);
  assert.equal(options.standardHeaders, "draft-8");
  // expose the exact outer quota class selected before late routing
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
  throw new Error("late OPTIONS oracle reached paid recommendation fallback");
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

// compose actual outer policy around source-built late routers
function application() {
  const current = apiPolicy();
  const early = earlyPolicies();
  const routers = buildRouters();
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
  api.use("/features", routers.featureRouter);
  api.use("/leaderboards", routers.leaderboardRouter);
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
    const headers = {
      host: "ferry.fyi",
      "x-fixture-subject": fixture.subject ?? "enabled-subject",
      ...(fixture.origin === undefined ? {} : { origin: fixture.origin }),
      ...(fixture.requestMethod === undefined
        ? {}
        : { "access-control-request-method": fixture.requestMethod }),
      ...(fixture.authOutcome === undefined
        ? {}
        : { "x-fixture-auth-outcome": fixture.authOutcome }),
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

// emit exact routing, gate, CORS, representation and policy fields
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
    field("access-control-allow-methods"),
    field("access-control-allow-headers"),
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

// run CORS precedence, nested gate, malformed path and fallback boundaries
async function main() {
  verifyInstalledOrder();
  const app = application();
  const untrusted = "https://cross-site.invalid";
  const fixtures = [
    { id: "features-me-no-origin", target: "/api/features/me" },
    {
      id: "features-me-slash-post-preflight",
      origin: untrusted,
      requestMethod: "POST",
      target: "/api/features/me/",
    },
    {
      id: "features-me-unknown-delete-preflight",
      origin: untrusted,
      requestMethod: "DELETE",
      target: "/api/features/me/unknown",
    },
    { id: "features-me-unknown-no-origin", target: "/api/features/me/unknown" },
    {
      id: "public-terminal-preflight",
      origin: untrusted,
      requestMethod: "GET",
      target: "/api/leaderboards/terminals/123",
    },
    {
      id: "public-vessel-malformed-preflight",
      origin: untrusted,
      requestMethod: "GET",
      target: "/api/leaderboards/vessels/%ZZ",
    },
    {
      id: "automatic-disable-preflight",
      origin: untrusted,
      requestMethod: "POST",
      target: "/api/leaderboards/automatic/disable",
    },
    {
      id: "automatic-malformed-preflight",
      origin: untrusted,
      requestMethod: "PUT",
      target: "/api/leaderboards/automatic/enrollments/%ZZ/health",
    },
    {
      id: "public-terminal-enabled-no-origin",
      target: "/api/leaderboards/terminals/123",
    },
    {
      id: "public-terminal-disabled-no-origin",
      subject: "disabled-subject",
      target: "/api/leaderboards/terminals/123",
    },
    { id: "account-enabled", target: "/api/leaderboards/account" },
    { id: "preferences-enabled", target: "/api/leaderboards/preferences" },
    {
      id: "preferences-lookalike-enabled",
      target: "/api/leaderboards/preferences-lookalike",
    },
    {
      id: "checkin-status-enabled",
      target: "/api/leaderboards/checkins/terminals/123/status",
    },
    {
      id: "checkin-malformed-after-gate",
      target: "/api/leaderboards/checkins/terminals/%ZZ/status",
    },
    {
      id: "checkin-miss-enabled",
      target: "/api/leaderboards/checkins/unknown",
    },
    {
      id: "account-parent-disabled",
      subject: "disabled-subject",
      target: "/api/leaderboards/account",
    },
    {
      id: "account-parent-gate-throw",
      subject: "throw-subject",
      target: "/api/leaderboards/account",
    },
    {
      id: "automatic-disable-originless-cors",
      subject: "automatic-disabled-subject",
      target: "/api/leaderboards/automatic/disable",
    },
    {
      id: "checkins-terminals-post-enabled",
      target: "/api/leaderboards/checkins/terminals",
    },
    {
      id: "checkins-vessels-post-enabled",
      target: "/api/leaderboards/checkins/vessels",
    },
    {
      id: "checkin-malformed-parent-disabled",
      subject: "disabled-subject",
      target: "/api/leaderboards/checkins/terminals/%ZZ/status",
    },
    {
      authOutcome: "missing-jwt",
      id: "account-missing-jwt",
      target: "/api/leaderboards/account",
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
