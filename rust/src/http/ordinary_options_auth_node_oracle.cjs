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
const { auth: installedAuth } = require("express-oauth2-jwt-bearer");
const ts = require("typescript");

const root = path.resolve(__dirname, "../../..");
const fixedNowMs = 1_000;
const fixedStatus = Object.freeze({
  coreReady: true,
  offline: false,
  warming: false,
});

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

// compile only selected declarations against explicit fixture capabilities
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

// retain parser, policy, auth mount and owner-boundary order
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
    'apiRouter.use("/tickets", assignOptionalAuthUser, ticketRouter);',
    'apiRouter.use("/admin", preventAdminCaching, requireAuth, adminRouter);',
    'apiRouter.use("/ios-migration", requireAuth, iosMigrationRouter);',
    'apiRouter.use("/user", requireAuth, userRouter);',
    'apiRouter.use("/supporter", requireAuth, supporterRouter);',
    "apiRouter.use(apiNotFound);",
    "apiRouter.use(apiErrorHandler);",
  ]);
  ordered(admin, [
    "adminRouter.use(preventAdminCaching);",
    "adminRouter.use(requireOwnerAdmin);",
  ]);
}

// model one admitted shared quota without timers or persistence
function fixtureRateLimit(options) {
  const expected = {
    "ad-measurement": 240,
    "anonymous-read": 600,
    "paid-provider": 15,
    "sensitive-lookup": 30,
    "upstream-refresh": 10,
  };
  const limit = expected[options.identifier];
  assert.equal(options.limit, limit, options.identifier);
  assert.equal(options.windowMs, 60_000, options.identifier);
  assert.equal(options.legacyHeaders, false);
  assert.equal(options.standardHeaders, "draft-8");
  // expose the exact shared quota class selected before auth mounts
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

// reject the paid fallback that is unreachable in this fixture
function unexpectedRecommendation() {
  throw new Error("auth OPTIONS oracle reached a paid fallback");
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

// compile current global security and API cache policies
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

// compile the actual auth declarations against one validator/revocation mode
function authSource(authBinding, revocationBinding) {
  const input = source("server/controllers/api/auth.ts");
  const names = [
    "jwtValidationOptions",
    "validateJwt",
    "validateOptionalJwt",
    "applyTokenRevocation",
    "requireAuth",
    "assignOptionalAuthUser",
  ];
  return compile(
    `${names.map((name) => declaration(input, name)).join("\n")}\n` +
      "exports.auth = { requireAuth, assignOptionalAuthUser };",
    {
      auth: authBinding,
      getAuth0IssuerUrls: () => [
        {
          alg: "HS256",
          issuer: "https://issuer.fixture/",
          secret: "fixture-secret-not-a-credential",
        },
      ],
      isApplicationTokenRevoked: revocationBinding,
      process: {
        env: Object.freeze({ AUTH0_CLIENT_AUDIENCE: "fixture-audience" }),
      },
    }
  ).auth;
}

// execute the installed validator only on locally rejectable inputs
function installedAuthSource() {
  return authSource(installedAuth, () => {
    throw new Error("installed invalid token unexpectedly reached revocation");
  });
}

// inject payload shape while explicitly avoiding cryptographic claims
function injectedAuth(options) {
  const optional = options.authRequired === false;
  return (request, _response, next) => {
    request.fixtureTrace.push(
      `validator:${optional ? "optional" : "required"}`
    );
    const outcome = request.get("x-fixture-auth-outcome");
    const payload = {};
    // inject only the bounded payload outcomes under test
    if (outcome !== "subject-missing") {
      payload.sub = outcome;
      payload.iat = 1_799_999_999;
    }
    request.auth = {
      payload,
      token: "inert-injected-token",
    };
    next();
  };
}

// project injected revocation decisions without storage or credentials
function injectedRevocation(subject, issuedAt) {
  assert.equal(issuedAt, 1_799_999_999);
  // deny the injected revoked subject
  if (subject === "revoked") {
    return Promise.resolve(true);
  }
  // surface an injected revocation-store failure
  if (subject === "internal") {
    return Promise.reject(new Error("inert revocation failure"));
  }
  assert.equal(subject, "valid");
  return Promise.resolve(false);
}

// compile the actual admin cache middleware without its router import graph
function adminCacheMiddleware() {
  const input = source("server/controllers/api/admin.ts");
  return compile(
    `${declaration(input, "preventAdminCaching")}\n` +
      "exports.preventAdminCaching = preventAdminCaching;",
    {}
  ).preventAdminCaching;
}

// record entry into one actual middleware without changing its result
function traced(name, middleware) {
  return (request, response, next) => {
    request.fixtureTrace.push(name);
    middleware(request, response, next);
  };
}

// terminate after proving arrival at one non-provider child boundary
function marker(name) {
  return (request, response) => {
    const body = Buffer.from(`marker:${name}`);
    request.fixtureTrace.push(`marker:${name}`);
    response.statusCode = 299;
    response.setHeader("Content-Type", "text/plain; charset=utf-8");
    response.setHeader("Content-Length", String(body.length));
    response.end(body);
  };
}

// compose actual shared policy and auth mounts with marker-only children
function application(authMiddleware) {
  const current = apiPolicy();
  const early = earlyPolicies();
  const preventAdminCaching = adminCacheMiddleware();
  const app = express();
  app.disable("x-powered-by");
  app.set("etag", "strong");
  app.use((request, _response, next) => {
    request.fixtureTrace = [];
    next();
  });
  app.use(early.createHttpSecurityMiddleware({ environment: "production" }));
  app.use(early.httpCachePolicy);
  const adsJson = express.json({ limit: "2kb" });
  app.use("/api/ads", adsJson);
  app.use(express.json());
  const api = express.Router();
  api.use(traced("cors", current.createApiCorsMiddleware()));
  api.use(traced("wrap", current.wrapApiResponse));
  api.use(traced("sensitive", current.denyUntrustedSensitivePreflight));
  api.use(traced("paid-origin", current.denyUntrustedPaidProviderOrigin));
  api.use(current.createApiRateLimitMiddleware());
  const optional = traced(
    "optional-auth",
    authMiddleware.assignOptionalAuthUser
  );
  const required = traced("required-auth", authMiddleware.requireAuth);
  api.use("/ads", optional, marker("ads-child"));
  api.use("/tickets", optional, marker("tickets-child"));
  const admin = express.Router();
  admin.use(traced("admin-inner-cache", preventAdminCaching));
  admin.use(marker("owner-boundary"));
  api.use(
    "/admin",
    traced("admin-outer-cache", preventAdminCaching),
    required,
    admin
  );
  api.use("/ios-migration", required, marker("ios-child"));
  api.use("/user", required, marker("user-child"));
  api.use("/supporter", required, marker("supporter-child"));
  api.use((request, response) => {
    request.fixtureTrace.push("not-found");
    current.apiNotFound(request, response);
  });
  app.use("/api", api);
  // preserve the real four-argument API error terminal
  app.use("/api", (error, request, response, next) => {
    assert.equal(typeof next, "function");
    request.fixtureTrace.push("api-error");
    current.apiErrorHandler(error, request, response, next);
  });
  return app;
}

// execute one virtual OPTIONS request without listener or network access
function observe(app, fixture) {
  return new Promise((resolve, reject) => {
    const request = Readable.from([Buffer.alloc(0)]);
    Object.setPrototypeOf(request, express.request);
    const socket = Object.assign(new EventEmitter(), {
      encrypted: true,
      remoteAddress: "127.0.0.1",
      // reject any attempt to own a real transport
      destroy() {
        reject(new Error("auth fixture destroyed its virtual socket"));
      },
    });
    const headers = {
      host: fixture.host ?? "ferry.fyi",
      ...(fixture.authorization === undefined
        ? {}
        : { authorization: fixture.authorization }),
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
      // expose case-insensitive fields to installed middleware
      getHeader(name) {
        return output.get(name.toLowerCase());
      },
      // expose the complete field set to Express helpers
      getHeaders() {
        return Object.fromEntries(output);
      },
      // allow senders to clear stale representation fields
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
    app.handle(request, response, reject);
  });
}

// emit stable wire, quota, security and authenticated-local fields
function row(observation) {
  // normalize absent fields for stable tab-separated output
  const field = (name) => observation.headers.get(name) ?? "-";
  return [
    observation.id,
    observation.status,
    observation.body.toString("hex") || "-",
    field("cache-control"),
    field("cdn-cache-control"),
    field("surrogate-control"),
    field("x-robots-tag"),
    field("access-control-allow-origin"),
    field("vary"),
    field("access-control-allow-methods"),
    field("access-control-allow-headers"),
    field("content-type"),
    field("content-length"),
    field("etag"),
    field("www-authenticate"),
    field("ratelimit"),
    field("ratelimit-policy"),
    field("retry-after"),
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

// run locally rejected installed validation and injected auth outcomes
async function main() {
  verifyInstalledOrder();
  Date.now = () => fixedNowMs;
  const installed = application(installedAuthSource());
  const installedFixtures = [
    {
      id: "installed-admin-missing-token",
      target: "/api/admin",
    },
    {
      id: "installed-user-missing-token",
      target: "/api/user",
    },
    {
      host: "bad host",
      id: "installed-ios-invalid-host",
      target: "/api/ios-migration",
    },
    {
      authorization: "Bearer not-a-jwt",
      id: "installed-supporter-malformed-token",
      target: "/api/supporter",
    },
    {
      id: "installed-ads-optional-no-authorization",
      target: "/api/ads",
    },
    {
      id: "installed-tickets-optional-no-authorization",
      target: "/api/tickets",
    },
    {
      authorization: "Bearer not-a-jwt",
      id: "installed-ads-optional-malformed-token",
      target: "/api/ads",
    },
    {
      authorization: "Bearer not-a-jwt",
      host: "bad host",
      id: "installed-tickets-optional-invalid-host-token",
      target: "/api/tickets",
    },
    {
      id: "installed-admin-trusted-cors-first",
      origin: "https://ferry.fyi",
      requestMethod: "GET",
      target: "/api/admin",
    },
  ];
  // exercise only locally terminating installed-validator paths
  for (const fixture of installedFixtures) {
    process.stdout.write(`${row(await observe(installed, fixture))}\n`);
  }

  const injected = application(authSource(injectedAuth, injectedRevocation));
  const injectedFixtures = [
    {
      authOutcome: "subject-missing",
      id: "injected-admin-subject-missing",
      target: "/api/admin",
    },
    {
      authOutcome: "revoked",
      id: "injected-user-revoked",
      target: "/api/user",
    },
    {
      authOutcome: "internal",
      id: "injected-supporter-revocation-internal",
      target: "/api/supporter",
    },
    {
      authOutcome: "valid",
      id: "injected-ios-valid-child-marker",
      target: "/api/ios-migration",
    },
    {
      authOutcome: "valid",
      id: "injected-user-valid-child-marker",
      target: "/api/user",
    },
    {
      authOutcome: "valid",
      id: "injected-supporter-valid-child-marker",
      target: "/api/supporter",
    },
    {
      authOutcome: "valid",
      id: "injected-admin-valid-owner-marker",
      target: "/api/admin",
    },
    {
      authOutcome: "valid",
      authorization: "Bearer inert",
      id: "injected-ads-valid-optional-marker",
      target: "/api/ads",
    },
    {
      authOutcome: "subject-missing",
      authorization: "Bearer inert",
      id: "injected-tickets-subject-missing-optional-marker",
      target: "/api/tickets",
    },
    {
      authOutcome: "revoked",
      authorization: "Bearer inert",
      id: "injected-ads-revoked-optional",
      target: "/api/ads",
    },
  ];
  // exercise injected subject and revocation branches without crypto claims
  for (const fixture of injectedFixtures) {
    process.stdout.write(`${row(await observe(injected, fixture))}\n`);
  }
}

// expose one deterministic failure rather than a partial receipt
main().catch((error) => {
  process.stderr.write(`${error.stack ?? error}\n`);
  process.exitCode = 1;
});
