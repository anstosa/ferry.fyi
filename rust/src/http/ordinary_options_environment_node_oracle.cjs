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
const { rateLimit } = require("express-rate-limit");
const ts = require("typescript");

const root = path.resolve(__dirname, "../../..");
const expressRequire = createRequire(require.resolve("express"));
const finalhandler = expressRequire("finalhandler");
const fixedStatus = Object.freeze({
  coreReady: true,
  offline: false,
  warming: false,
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

// retain the two environment conditionals in the admin composition root
function environmentStatements(input) {
  const matches = input.statements.filter((node) => ts.isIfStatement(node));
  assert.equal(matches.length, 2);
  return matches.map((node) => node.getText(input));
}

// compile selected declarations against explicit inert capabilities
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

// retain the source environment gates and middleware order
function verifyInstalledOrder() {
  const api = fs.readFileSync(
    path.join(root, "server/controllers/api/index.ts"),
    "utf8"
  );
  const admin = fs.readFileSync(
    path.join(root, "server/controllers/api/admin.ts"),
    "utf8"
  );
  assert.ok(api.includes('if (process.env.NODE_ENV === "development")'));
  assert.ok(api.includes('apiRouter.use("/debug", debugRouter);'));
  assert.ok(admin.includes('if (process.env.NODE_ENV === "development")'));
  assert.ok(
    admin.indexOf("createCameraDetectionAiRouter()") <
      admin.indexOf("createCameraDetectionDebuggerRouter()")
  );
  assert.ok(admin.includes('if (process.env.NODE_ENV === "test")'));
  assert.ok(admin.includes('"/__test/confirmed-safe-action"'));
}

// reject every method-specific route effect
function unexpectedMethod(name) {
  return (request) => {
    request.fixtureTrace.push(`method-effect:${name}`);
    throw new Error(`OPTIONS reached ${name}`);
  };
}

// seal route handlers while preserving Express method metadata
function sealMethods(router, name) {
  // visit only concrete verb routes
  for (const layer of router.stack.filter((candidate) => candidate.route)) {
    // replace every verb stack entry with a fail-closed sentinel
    for (const methodLayer of layer.route.stack) {
      methodLayer.handle = unexpectedMethod(
        `${name}:${layer.route.path}:${methodLayer.method}`
      );
    }
  }
}

// collect all registered methods at one exact path
function methodsAt(router, routePath) {
  return router.stack
    .filter((layer) => layer.route?.path === routePath)
    .flatMap((layer) => Object.keys(layer.route.methods));
}

// wrap a real rate limiter with ordered trace evidence
function tracedRate(name, middleware) {
  return (request, response, next) => {
    request.fixtureTrace.push(`rate:${name}`);
    return middleware(request, response, next);
  };
}

// compile the actual debugger limiter factory and raw JSON sender
function debuggerRateLimiter(limit) {
  const input = source("server/controllers/api/cameraDetectionDebugger.ts");
  const built = compile(
    [
      declaration(input, "sendRawJson"),
      declaration(input, "createCameraDetectionDebuggerRateLimiter"),
      "exports.create = createCameraDetectionDebuggerRateLimiter;",
    ].join("\n"),
    { MINUTE: 60_000, rateLimit }
  ).create({ limit });
  return tracedRate(
    limit === 120 ? "camera-ai-120" : "camera-debugger-60",
    built
  );
}

// compile the source debugger router against inert paths and effects
function cameraDebuggerRouter() {
  const input = source("server/controllers/api/cameraDetectionDebugger.ts");
  const create = compile(
    `${declaration(input, "createCameraDetectionDebuggerRouter")}\nexports.create = createCameraDetectionDebuggerRouter;`,
    { Router: express.Router, defaultPaths: Object.freeze({}) }
  ).create;
  const router = create({
    detectorUrl: "http://127.0.0.1:1/detect",
    fetchImpl: unexpectedMethod("debugger-fetch"),
    paths: {},
    rateLimiter: debuggerRateLimiter(60),
  });
  assert.deepEqual(methodsAt(router, "/camera-detection-areas.json"), ["get"]);
  assert.deepEqual(methodsAt(router, "/capture-runs"), ["get", "post"]);
  sealMethods(router, "camera-debugger");
  return router;
}

// compile the source AI router against inert services and confirmation
function cameraAiRouter() {
  const input = source("server/controllers/api/admin/cameraDetectionAi.ts");
  const create = compile(
    [
      declaration(input, "json"),
      declaration(input, "handled"),
      declaration(input, "createCameraDetectionAiRouter"),
      "exports.create = createCameraDetectionAiRouter;",
    ].join("\n"),
    {
      Router: express.Router,
      requireTypedConfirmation: () =>
        unexpectedMethod("camera-ai-confirmation"),
    }
  ).create;
  const router = create({
    fetchImpl: unexpectedMethod("camera-ai-fetch"),
    rateLimiter: debuggerRateLimiter(120),
    service: Object.freeze({}),
  });
  assert.deepEqual(methodsAt(router, "/ai"), ["get"]);
  assert.deepEqual(methodsAt(router, "/crop-preview"), ["post"]);
  assert.deepEqual(methodsAt(router, "/ai/runs/:runId"), ["get"]);
  sealMethods(router, "camera-ai");
  return router;
}

// compile the development debug router and preserve its GET-only guard
function publicDebugRouter() {
  const input = source("server/controllers/api/debug.ts");
  const router = compile(
    [
      declaration(input, "debugRouter"),
      ...registrations(input, "debugRouter", 2),
      "exports.router = debugRouter;",
    ].join("\n"),
    {
      Router: express.Router,
      createCameraDetectionDebuggerRouter: cameraDebuggerRouter,
    }
  ).router;
  assert.deepEqual(methodsAt(router, "/alert"), ["post"]);
  sealMethods(router, "public-debug");
  return router;
}

// compile actual application authentication with valid and missing-token seams
function applicationAuth() {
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
      // exercise the actual installed local refusal when selected
      if (request.get("x-fixture-auth-outcome") === "missing-jwt") {
        request.fixtureTrace.push("application-auth:installed-missing-jwt");
        installed(request, response, next);
        return;
      }
      const subject = request.get("x-fixture-subject") ?? "owner-subject";
      request.fixtureTrace.push("application-auth:verified-inert");
      traceBySubject.set(subject, request.fixtureTrace);
      request.auth = {
        payload: { iat: 1_000, sub: subject },
        token: `fixture:${subject}`,
      };
      next();
    };
  };
  return compile(
    `${names.map((name) => declaration(input, name)).join("\n")}\nexports.requireAuth = requireAuth;`,
    {
      auth,
      getAuth0IssuerUrls: () => [
        {
          alg: "HS256",
          issuer: "https://issuer.fixture/",
          secret: "fixture-secret-not-a-credential",
        },
      ],
      isApplicationTokenRevoked: (subject) => {
        traceBySubject.get(subject).push("application-auth:revocation-clear");
        return Promise.resolve(false);
      },
      process: { env: Object.freeze({ AUTH0_CLIENT_AUDIENCE: "fixture" }) },
    }
  ).requireAuth;
}

// compile actual owner authorization with inert owner and foreign identities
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
    `${names.map((name) => declaration(input, name)).join("\n")}\nexports.requireOwnerAdmin = requireOwnerAdmin;`,
    {
      Date: Object.freeze({ now: () => 1_000 }),
      getAuth0UserEmail: unexpectedMethod("owner-email"),
      getAuth0UserInfo: async (token) => {
        const subject = token.replace(/^fixture:/, "");
        traceBySubject.get(subject).push("owner:userinfo");
        return {
          email:
            subject === "foreign-subject"
              ? "foreign@example.com"
              : "anstosa@gmail.com",
          subject,
        };
      },
    }
  ).requireOwnerAdmin;
}

// build the source admin router for one exact environment
function adminRouter(environment) {
  const input = source("server/controllers/api/admin.ts");
  const ai = cameraAiRouter();
  const debuggerRouter = cameraDebuggerRouter();
  const empty = () => express.Router();
  const childBindings = {
    adminAdsRouter: empty(),
    adminContentRouter: empty(),
    adminFeaturesRouter: empty(),
    adminLeaderboardsRouter: empty(),
    adminNotificationsRouter: empty(),
    adminOpenaiCamerasRouter: empty(),
    adminOperationsRouter: empty(),
    adminTerminalLocationsRouter: empty(),
    adminTicketsRouter: empty(),
    adminUsersRouter: empty(),
  };
  const compiled = compile(
    [
      declaration(input, "preventAdminCaching"),
      declaration(input, "adminRouter"),
      ...registrations(input, "adminRouter", 14),
      ...environmentStatements(input),
      "exports.built = { adminRouter, preventAdminCaching };",
    ].join("\n"),
    {
      Router: express.Router,
      createCameraDetectionAiRouter: () => ai,
      createCameraDetectionDebuggerRouter: () => debuggerRouter,
      process: { env: Object.freeze({ NODE_ENV: environment }) },
      requireOwnerAdmin: ownerAuthorization(),
      requireTypedConfirmation: () => unexpectedMethod("test-confirmation"),
      ...childBindings,
    }
  ).built;
  assert.equal(
    compiled.adminRouter.stack.filter((layer) => !layer.route).length,
    environment === "development" ? 14 : 12
  );
  assert.deepEqual(
    methodsAt(compiled.adminRouter, "/__test/confirmed-safe-action"),
    environment === "test" ? ["post"] : []
  );
  const cacheLayer = compiled.adminRouter.stack[0];
  const ownerLayer = compiled.adminRouter.stack[1];
  const cache = cacheLayer.handle;
  const owner = ownerLayer.handle;
  cacheLayer.handle = (request, response, next) => {
    request.fixtureTrace.push("admin-inner-cache");
    return cache(request, response, next);
  };
  ownerLayer.handle = (request, response, next) => {
    request.fixtureTrace.push("owner-authorize");
    return owner(request, response, next);
  };
  sealMethods(compiled.adminRouter, "admin-parent");
  return compiled;
}

// compile current ordinary API policy without admitting any outer limiter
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
    `${names.map((name) => declaration(input, name)).join("\n")}\nexports.policy = { createApiCorsMiddleware, wrapApiResponse, denyUntrustedSensitivePreflight, denyUntrustedPaidProviderOrigin, createApiRateLimitMiddleware, apiNotFound, apiErrorHandler };`,
    {
      cors,
      getWsfStatus: () => fixedStatus,
      process: { env: Object.freeze({}) },
      rateLimit: (options) => (request, _response, next) => {
        request.fixtureTrace.push(
          `unexpected-outer-rate:${options.identifier}`
        );
        next();
      },
      unavailableRecommendation: unexpectedMethod("paid-fallback"),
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

// record entry into one actual middleware
function traced(name, middleware) {
  return (request, response, next) => {
    request.fixtureTrace.push(name);
    return middleware(request, response, next);
  };
}

// compose one exact environment application
function application(environment) {
  const current = apiPolicy();
  const early = earlyPolicies();
  const admin = adminRouter(environment);
  const requireAuth = applicationAuth();
  const app = express();
  app.disable("x-powered-by");
  app.set("etag", "strong");
  app.use((request, _response, next) => {
    request.fixtureTrace = [];
    next();
  });
  app.use(early.createHttpSecurityMiddleware({ environment }));
  app.use(early.httpCachePolicy);
  app.use(express.json());
  const api = express.Router();
  api.use(traced("cors", current.createApiCorsMiddleware()));
  api.use(traced("wrap", current.wrapApiResponse));
  api.use(traced("sensitive", current.denyUntrustedSensitivePreflight));
  api.use(traced("paid-origin", current.denyUntrustedPaidProviderOrigin));
  api.use(current.createApiRateLimitMiddleware());
  // mount the public debug router only in development
  if (environment === "development") {
    api.use("/debug", publicDebugRouter());
  }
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
  app.use("/api", (error, request, response, next) => {
    assert.equal(typeof next, "function");
    request.fixtureTrace.push("api-error");
    current.apiErrorHandler(error, request, response, next);
  });
  return app;
}

// execute one virtual OPTIONS request without a listener
function observe(app, fixture) {
  return new Promise((resolve, reject) => {
    const request = Readable.from([Buffer.alloc(0)]);
    Object.setPrototypeOf(request, express.request);
    const socket = Object.assign(new EventEmitter(), {
      encrypted: true,
      remoteAddress: "192.0.2.117",
      destroy() {
        reject(new Error("fixture unexpectedly destroyed its virtual socket"));
      },
    });
    const headers = {
      host: "ferry.fyi",
      "x-fixture-subject": fixture.subject ?? "owner-subject",
      ...(fixture.authOutcome
        ? { "x-fixture-auth-outcome": fixture.authOutcome }
        : {}),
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
        const body =
          value === undefined ? Buffer.alloc(0) : Buffer.from(value, encoding);
        // mirror Node's single-end implicit length for raw responses
        if (body.length > 0 && !output.has("content-length")) {
          output.set("content-length", String(body.length));
        }
        resolve({
          body,
          environment: fixture.environment,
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

// emit exact environment, routing, quota and owner fields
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
    field("www-authenticate"),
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
    observation.environment,
    observation.trace.join(","),
    field("content-security-policy-report-only"),
  ].join("\t");
}

// emit one fixture after asserting no method-specific effect ran
async function emit(app, fixture) {
  const observation = await observe(app, fixture);
  assert.ok(
    !observation.trace.some((entry) => entry.startsWith("method-effect:")),
    fixture.id
  );
  process.stdout.write(`${row(observation)}\n`);
  return observation;
}

// run environment gates, source order, raw limits and denial precedence
async function main() {
  verifyInstalledOrder();
  Date.now = () => 1_000;
  const development = application("development");
  const production = application("production");
  const test = application("test");
  const fixtures = [
    {
      environment: "development",
      id: "dev-debug-camera-guard",
      target: "/api/debug/camera-detection/camera-detection-areas.json",
    },
    {
      environment: "development",
      id: "dev-debug-camera-malformed",
      target: "/api/debug/camera-detection/%ZZ",
    },
    {
      environment: "development",
      id: "dev-debug-alert",
      target: "/api/debug/alert",
    },
    {
      environment: "development",
      id: "dev-debug-alert-slash",
      target: "/api/debug/alert/",
    },
    {
      environment: "development",
      id: "dev-debug-alert-lookalike",
      target: "/api/debug/alerting",
    },
    {
      environment: "production",
      id: "prod-debug-inactive",
      target: "/api/debug/camera-detection/camera-detection-areas.json",
    },
    {
      environment: "test",
      id: "test-debug-inactive",
      target: "/api/debug/alert",
    },
    {
      environment: "development",
      id: "dev-camera-ai",
      target: "/api/admin/camera-detection/ai",
    },
    {
      environment: "development",
      id: "dev-camera-debugger",
      target: "/api/admin/camera-detection/camera-detection-areas.json",
    },
    {
      environment: "development",
      id: "dev-camera-capture-runs",
      target: "/api/admin/camera-detection/capture-runs",
    },
    {
      environment: "development",
      id: "dev-camera-ai-malformed",
      target: "/api/admin/camera-detection/ai/runs/%ZZ",
    },
    {
      environment: "development",
      id: "dev-camera-lookalike",
      target: "/api/admin/camera-detection/unknown",
    },
    {
      authOutcome: "missing-jwt",
      environment: "development",
      id: "dev-camera-auth-denied",
      target: "/api/admin/camera-detection/ai",
    },
    {
      environment: "development",
      id: "dev-camera-owner-denied",
      subject: "foreign-subject",
      target: "/api/admin/camera-detection/ai",
    },
    {
      environment: "test",
      id: "test-confirmed-action",
      target: "/api/admin/__test/confirmed-safe-action",
    },
    {
      environment: "test",
      id: "test-confirmed-action-slash",
      target: "/api/admin/__test/confirmed-safe-action/",
    },
    {
      environment: "test",
      id: "test-confirmed-action-lookalike",
      target: "/api/admin/__test/confirmed-safe-action/extra",
    },
    {
      environment: "production",
      id: "prod-confirmed-action-inactive",
      target: "/api/admin/__test/confirmed-safe-action",
    },
    {
      environment: "development",
      id: "dev-confirmed-action-inactive",
      target: "/api/admin/__test/confirmed-safe-action",
    },
    {
      environment: "production",
      id: "prod-camera-inactive",
      target: "/api/admin/camera-detection/ai",
    },
    {
      environment: "test",
      id: "test-camera-inactive",
      target: "/api/admin/camera-detection/ai",
    },
  ];
  const apps = { development, production, test };
  // execute the fixed environment matrix in declared order
  for (const fixture of fixtures) {
    await emit(apps[fixture.environment], fixture);
  }

  const pair = application("development");
  await emit(pair, {
    environment: "development",
    id: "dev-ai-rate-pair-first",
    target: "/api/admin/camera-detection/ai",
  });
  await emit(pair, {
    environment: "development",
    id: "dev-ai-rate-pair-second",
    target: "/api/admin/camera-detection/ai",
  });

  const aiExhausted = application("development");
  // admit exactly the full AI minute budget
  for (let index = 0; index < 120; index += 1) {
    const observed = await observe(aiExhausted, {
      environment: "development",
      id: `warm-ai-${index}`,
      target: "/api/admin/camera-detection/ai",
    });
    assert.equal(observed.status, 200);
  }
  await emit(aiExhausted, {
    environment: "development",
    id: "dev-ai-rate-exhausted",
    target: "/api/admin/camera-detection/ai",
  });

  const debuggerExhausted = application("development");
  // admit exactly the full debugger minute budget through the AI limiter first
  for (let index = 0; index < 60; index += 1) {
    const observed = await observe(debuggerExhausted, {
      environment: "development",
      id: `warm-debugger-${index}`,
      target: "/api/admin/camera-detection/camera-detection-areas.json",
    });
    assert.equal(observed.status, 200);
  }
  await emit(debuggerExhausted, {
    environment: "development",
    id: "dev-debugger-rate-exhausted",
    target: "/api/admin/camera-detection/camera-detection-areas.json",
  });
}

// expose one deterministic failure rather than a partial receipt
main().catch((error) => {
  process.stderr.write(`${error.stack ?? error}\n`);
  process.exitCode = 1;
});
