"use strict";

const assert = require("node:assert/strict");
const { Buffer } = require("node:buffer");
const { createHash } = require("node:crypto");
const { readFileSync } = require("node:fs");
const http = require("node:http");
const net = require("node:net");
const path = require("node:path");
const process = require("node:process");
const { Duplex } = require("node:stream");
const { compileFunction } = require("node:vm");
const cors = require("cors");
const express = require("express");
const ts = require("typescript");

const CURRENT_MANIFEST =
  "p2-82b4401fd3f6f950ad74850ed7925a15f5e51d65efe8475b6746d9497f608680";
const SOURCES = {
  apiIndex: "server/controllers/api/index.ts",
  apiPolicy: "server/lib/httpApiPolicy.ts",
  app: "server/server.ts",
  browser: "server/controllers/static/browser.ts",
  cache: "server/lib/httpCachePolicy.ts",
  development: "server/development.ts",
  native: "server/controllers/api/leaderboardAutomaticNative.ts",
  reports: "server/controllers/static/adReports.ts",
  revenueCat: "server/controllers/revenueCatWebhook.ts",
  runtime: "server/lib/serverRuntime.ts",
  security: "server/lib/httpSecurity.ts",
  static: "server/controllers/static/index.ts",
};
const LEGACY_REPORT_HOST = "reports.santosa.family";
const FIXTURE_HOST = "fixture.invalid";
const FIXTURE_ORIGIN = `https://${FIXTURE_HOST}`;

// forbid listener and outbound socket access
function noNetwork() {
  assert.fail("candidate inventory permits only the memory HTTP adapter");
}

net.Server.prototype.listen = noNetwork;
net.Socket.prototype.connect = noNetwork;

// hash one bound input
function hash(bytes) {
  return createHash("sha256").update(bytes).digest("hex");
}

// compile one selected typescript fragment
function load(source, context = {}) {
  const exports = {};
  const { outputText } = ts.transpileModule(source, {
    compilerOptions: {
      module: ts.ModuleKind.CommonJS,
      target: ts.ScriptTarget.ES2022,
    },
  });
  const entries = Object.entries(context);
  return (
    compileFunction(outputText, ["exports", ...entries.map(([name]) => name)])(
      exports,
      ...entries.map(([, value]) => value)
    ) ?? exports
  );
}

// bind the candidate to the current canonical bytes
function sourceInputs() {
  const inventoryBytes = readFileSync("/fixture/inventory.json");
  const contractBytes = readFileSync("/fixture/backendOperations.ts");
  const inventory = JSON.parse(inventoryBytes);
  assert.equal(inventory.formatVersion, "ferry-fyi-backend-operations-v5");
  assert.equal(inventory.manifestVersion, CURRENT_MANIFEST);
  assert.equal(inventory.manifestVersion, `p2-${inventory.semanticHash}`);
  assert.ok(
    contractBytes.toString("utf8").includes(JSON.stringify(CURRENT_MANIFEST))
  );
  const sources = {};
  const sourceHashes = {};
  // reject any selected source drift
  for (const [name, repoPath] of Object.entries(SOURCES)) {
    const bytes = readFileSync(`/fixture/source/${name}.ts`);
    const matches = inventory.sourceDiscovery.compositionSources.filter(
      (source) => source.path === repoPath
    );
    assert.equal(matches.length, 1, repoPath);
    assert.equal(hash(bytes), matches[0].sha256, repoPath);
    sources[name] = bytes.toString("utf8");
    sourceHashes[repoPath] = matches[0].sha256;
  }
  assert.equal(inventory.httpOperations.length, 150);
  return {
    inventory,
    sources,
    sourceHashes,
    binding: {
      contractSha256: hash(contractBytes),
      inventorySha256: hash(inventoryBytes),
      manifestVersion: inventory.manifestVersion,
      semanticHash: inventory.semanticHash,
    },
  };
}

// select one exact named declaration
function declarationSource(source, name, kind) {
  const parsed = ts.createSourceFile(
    "selected.ts",
    source,
    ts.ScriptTarget.Latest,
    true
  );
  const matches = parsed.statements.filter(
    (statement) => kind(statement) && statement.name?.text === name
  );
  assert.equal(matches.length, 1, name);
  return matches[0].getText();
}

// select one exact variable statement
function variableSource(source, name) {
  const parsed = ts.createSourceFile(
    "selected.ts",
    source,
    ts.ScriptTarget.Latest,
    true
  );
  const matches = parsed.statements.filter(
    (statement) =>
      ts.isVariableStatement(statement) &&
      statement.declarationList.declarations.some(
        (declaration) => declaration.name.getText() === name
      )
  );
  assert.equal(matches.length, 1, name);
  return matches[0].getText();
}

// load the real api policy with inert dependencies
function apiPolicy(source, environment) {
  const fixtureProcess = {
    env: { BASE_URL: FIXTURE_ORIGIN, NODE_ENV: environment },
  };
  // allow only reviewed policy imports
  function fixtureRequire(name) {
    // use the installed cors implementation
    if (name === "cors") {
      return cors;
    }
    // rate limiting is downstream of terminating cors in observed cases
    if (name === "express-rate-limit") {
      return {
        rateLimit() {
          return (_request, _response, next) => next();
        },
      };
    }
    // paid quota formatting is never reached by options cases
    if (name === "shared/lib/sailingRecommendationResponse") {
      return {
        unavailableRecommendation() {
          assert.fail("unexpected paid quota formatting");
        },
      };
    }
    // keep the terminal envelope deterministic and side-effect free
    if (name === "./wsf/api") {
      return {
        getWsfStatus() {
          return { coreReady: false, offline: false, warming: true };
        },
      };
    }
    assert.fail(`unexpected api policy import: ${name}`);
  }
  return load(source, { process: fixtureProcess, require: fixtureRequire });
}

// assert the source precedence used by the model
function assertSourceShape(sources) {
  const appOrder = [
    "app.use(createHealthRouter(readiness));",
    "app.use(createLegacyAdReportRedirectRouter());",
    'app.use("/ad-reports", createAdReportRouter());',
    'app.use("/api/supporter/revenuecat/webhook", revenueCatWebhookRouter);',
    'app.use("/api/leaderboards/native", nativeAutomaticHandler);',
    'app.use("/api/ads", express.json({ limit: "2kb" }));',
    "app.use(express.json());",
    'app.use("/api", apiHandler);',
    'app.use("/api", apiErrorHandler);',
    'app.use("/", staticHandler);',
  ];
  let offset = -1;
  // preserve exact createApp ordering
  for (const statement of appOrder) {
    const next = sources.app.indexOf(statement);
    assert.ok(next > offset, statement);
    offset = next;
  }
  assert.match(
    sources.apiIndex,
    /apiRouter\.use\(createApiCorsMiddleware\(\)\);[\s\S]*apiRouter\.use\(apiNotFound\);[\s\S]*apiRouter\.use\(apiErrorHandler\);/u
  );
  assert.match(
    sources.native,
    /\/\/ close the isolated namespace\s+router\.use\(\(request, response\) => \{\s+sendNativeFailure\(request, response, 404, "not_found", null\);/u
  );
  assert.match(
    sources.static,
    /staticRouter\.get\("\/index\.html"[\s\S]*staticRouter\.use\([\s\S]*createStaticPolicyRouter[\s\S]*staticRouter\.use\([\s\S]*createBrowserRateLimiter/u
  );
  assert.match(sources.browser, /browserRouter\.get\(\/\.\*\//u);
  assert.match(
    sources.development,
    /publicRouter\.use\([\s\S]*createStaticPolicyRouter[\s\S]*publicRouter\.use\([\s\S]*createCameraDetectionDebuggerPageRouter[\s\S]*webMiddleware: vite\.middlewares/u
  );
  assert.match(
    sources.reports,
    /router\.use\(\(request, _response, next\)[\s\S]*next\("router"\)[\s\S]*router\.get\("\/legacy-ad-report-redirect\.js"/u
  );
  assert.match(
    sources.revenueCat,
    /router\.post\("\/production"[\s\S]*router\.post\("\/sandbox"/u
  );
}

// group exact canonical route rows
function rowsFor(inventory, surface) {
  return inventory.httpOperations.filter((row) => row.surface === surface);
}

// record fixture traversal without changing response bytes
function traced(trace, name) {
  return (_request, _response, next) => {
    trace.push(name);
    next();
  };
}

// load the two actual report router factories
function reportRouters(source, trace) {
  const selected = [
    variableSource(source, "LEGACY_REPORT_HOST"),
    variableSource(source, "createLegacyAdReportRedirectRouter"),
    variableSource(source, "createAdReportRouter"),
    "return { createAdReportRouter, createLegacyAdReportRedirectRouter };",
  ].join("\n");
  const factories = load(selected, {
    express,
    rateLimit() {
      return (_request, _response, next) => next();
    },
  });
  return {
    createAdReportRouter() {
      const router = factories.createAdReportRouter();
      router.use(traced(trace, "ad-reports"));
      return router;
    },
    createLegacyAdReportRedirectRouter() {
      const router = factories.createLegacyAdReportRedirectRouter();
      router.use(traced(trace, "legacy-report-host"));
      return router;
    },
  };
}

// load the actual webhook route factory
function revenueCatRouter(source, trace) {
  const selected = [
    variableSource(source, "handleWebhook"),
    variableSource(source, "createRevenueCatWebhookRouter"),
    "return { createRevenueCatWebhookRouter };",
  ].join("\n");
  const factory = load(selected, {
    Buffer,
    MINUTE: 60_000,
    Router: express.Router,
    express,
    rateLimit() {
      return (_request, _response, next) => next();
    },
  });
  const router = factory.createRevenueCatWebhookRouter();
  router.use(traced(trace, "revenuecat-webhook"));
  return router;
}

// build the api cors and terminal boundary
function apiRouter(trace, policy) {
  const router = express.Router();
  router.use(traced(trace, "api-boundary"));
  router.use(policy.createApiCorsMiddleware());
  router.use(policy.wrapApiResponse);
  router.use(policy.denyUntrustedSensitivePreflight);
  router.use(policy.denyUntrustedPaidProviderOrigin);
  router.use(unresolvedBoundary(trace, "api-route-runtime-gated", 595));
  return router;
}

// stop where an actual runtime factory is not safely assembled
function unresolvedBoundary(trace, name, status) {
  return (request, response) => {
    trace.push(name);
    response
      .status(status)
      .json({ target: request.originalUrl, unresolvedClass: name });
  };
}

// build one side-effect-free application profile
function makeApp(sources, environment) {
  const trace = [];
  const fixtureProcess = {
    env: { BASE_URL: FIXTURE_ORIGIN, NODE_ENV: environment },
  };
  const runtime = load(sources.runtime, {
    require: (name) => {
      assert.equal(name, "express");
      return express;
    },
    process: fixtureProcess,
  });
  const security = load(sources.security, { process: fixtureProcess });
  const cache = load(sources.cache);
  const policy = apiPolicy(sources.apiPolicy, environment);
  const reports = reportRouters(sources.reports, trace);
  return {
    app: null,
    resetTrace() {
      trace.length = 0;
    },
    trace,
    context: {
      apiErrorHandler: policy.apiErrorHandler,
      createAdReportRouter: reports.createAdReportRouter,
      createHealthRouter: runtime.createHealthRouter,
      createHttpSecurityMiddleware: security.createHttpSecurityMiddleware,
      createHttpTelemetryMiddleware: () => traced(trace, "telemetry"),
      createLegacyAdReportRedirectRouter:
        reports.createLegacyAdReportRedirectRouter,
      express,
      forceHttps: runtime.forceHttps,
      httpCachePolicy: cache.httpCachePolicy,
      process: fixtureProcess,
      revenueCatWebhookRouter: revenueCatRouter(sources.revenueCat, trace),
    },
  };
}

// rebuild createApp with the selected injected owners
function composeApp(sources, environment) {
  const fixture = makeApp(sources, environment);
  const { createApp } = load(
    `${declarationSource(sources.app, "createApp", ts.isFunctionDeclaration)}\nreturn { createApp };`,
    fixture.context
  );
  const policy = apiPolicy(sources.apiPolicy, environment);
  fixture.app = createApp({
    apiHandler: apiRouter(fixture.trace, policy),
    nativeAutomaticHandler: unresolvedBoundary(
      fixture.trace,
      "native-runtime-gated",
      596
    ),
    readiness: {
      check() {
        assert.fail("candidate inventory must not evaluate readiness");
      },
    },
    staticHandler: unresolvedBoundary(
      fixture.trace,
      "static-runtime-gated",
      597
    ),
    webMiddleware:
      environment === "development"
        ? unresolvedBoundary(
            fixture.trace,
            "development-vite-runtime-gated",
            598
          )
        : undefined,
  });
  return fixture;
}

// exchange one request over memory only
function exchange(app, input) {
  return new Promise((resolve, reject) => {
    const chunks = [];
    const server = http.createServer(app);
    const socket = new Duplex({
      read() {},
      write(chunk, _encoding, done) {
        chunks.push(Buffer.from(chunk));
        done();
      },
    });
    socket.remoteAddress = "127.0.0.1";
    socket.on("error", reject);
    socket.on("finish", () => socket.destroy());
    socket.on("close", () => {
      const wire = Buffer.concat(chunks).toString("utf8");
      const split = wire.indexOf("\r\n\r\n");
      // require one complete response
      if (split < 0) {
        reject(new Error("expected complete fixture response"));
        return;
      }
      const [statusLine, ...headerLines] = wire.slice(0, split).split("\r\n");
      const headers = Object.fromEntries(
        headerLines.map((line) => {
          const index = line.indexOf(": ");
          assert.ok(index > 0);
          return [line.slice(0, index).toLowerCase(), line.slice(index + 2)];
        })
      );
      resolve({
        body: wire.slice(split + 4),
        headers,
        status: Number(statusLine.split(" ", 2)[1]),
      });
    });
    server.emit("connection", socket);
    const headers = {
      Connection: "close",
      Host: input.host ?? FIXTURE_HOST,
      ...(input.headers ?? {}),
    };
    // model only the trusted loopback proxy
    if (input.forwardedHttps) {
      headers["X-Forwarded-Proto"] = "https";
    }
    const lines = [
      `OPTIONS ${input.target} HTTP/1.1`,
      ...Object.entries(headers).map(([name, value]) => `${name}: ${value}`),
      "",
      "",
    ];
    socket.push(Buffer.from(lines.join("\r\n")));
  });
}

// retain only headers relevant to options classification
function projectResponse(response) {
  const names = [
    "access-control-allow-methods",
    "access-control-allow-origin",
    "allow",
    "cache-control",
    "content-length",
    "content-type",
    "location",
    "strict-transport-security",
    "x-content-type-options",
  ];
  return {
    body: response.body,
    headers: Object.fromEntries(
      names
        .filter((name) => response.headers[name] !== undefined)
        .map((name) => [name, response.headers[name]])
    ),
    status: response.status,
  };
}

// run one named deterministic class case
async function observe(fixture, input) {
  fixture.resetTrace();
  const response = await exchange(fixture.app, input);
  let evidenceKind = "actual-source-app-prefix";
  // keep unassembled runtime owners explicit
  if (fixture.trace.some((name) => name.endsWith("runtime-gated"))) {
    evidenceKind = "explicit-unresolved-runtime-sentinel";
  } else if (
    input.id.startsWith("legacy-") ||
    input.id.startsWith("ad-report-") ||
    input.id.startsWith("revenuecat-")
  ) {
    evidenceKind = "actual-source-router-factory";
  } else if (input.id === "http-redirect-before-non-health") {
    evidenceKind = "actual-source-app-prefix";
  } else if (input.id.includes("api-")) {
    evidenceKind = "actual-api-policy-boundary";
  }
  return {
    ...input,
    evidenceKind,
    response: projectResponse(response),
    trace: [...fixture.trace],
  };
}

// prove every production options class in route order
async function productionObservations(sources) {
  const fixture = composeApp(sources, "production");
  const cases = [
    {
      id: "http-redirect-before-non-health",
      target: "/ad-reports/report-data",
      forwardedHttps: false,
    },
    {
      id: "native-bypasses-http-redirect",
      target: "/api/leaderboards/native/config",
      forwardedHttps: false,
    },
    {
      id: "legacy-host-auto-get-head",
      target: "/legacy-ad-report-redirect.js",
      host: LEGACY_REPORT_HOST,
      forwardedHttps: true,
    },
    {
      id: "current-host-legacy-path-static-runtime-gated",
      target: "/legacy-ad-report-redirect.js",
      forwardedHttps: true,
    },
    {
      id: "ad-report-auto-post",
      target: "/ad-reports/report-data",
      forwardedHttps: true,
    },
    {
      id: "ad-report-auto-get-head",
      target: "/ad-reports/report.css",
      forwardedHttps: true,
    },
    {
      id: "revenuecat-auto-post",
      target: "/api/supporter/revenuecat/webhook/production",
      forwardedHttps: true,
    },
    {
      id: "native-terminal-runtime-gated",
      target: "/api/leaderboards/native/config",
      forwardedHttps: true,
    },
    {
      id: "anonymous-api-explicit-cors",
      target: "/api/schedule/7/3",
      forwardedHttps: true,
    },
    {
      id: "sensitive-api-originless-runtime-gated",
      target: "/api/user",
      forwardedHttps: true,
    },
    {
      id: "sensitive-api-same-origin-cors",
      target: "/api/user",
      forwardedHttps: true,
      headers: { Origin: FIXTURE_ORIGIN },
    },
    {
      id: "sensitive-api-untrusted-origin-denied",
      target: "/api/user",
      forwardedHttps: true,
      headers: { Origin: "https://untrusted.invalid" },
    },
    {
      id: "static-policy-runtime-gated",
      target: "/robots.txt",
      forwardedHttps: true,
    },
    {
      id: "static-index-runtime-gated",
      target: "/index.html",
      forwardedHttps: true,
    },
    {
      id: "browser-catch-all-runtime-gated",
      target: "/not-a-canonical-page",
      forwardedHttps: true,
    },
  ];
  const observations = [];
  // keep the shared traversal trace request-local
  for (const input of cases) {
    observations.push(await observe(fixture, input));
  }
  return observations;
}

// prove safe development classes before the vite boundary
async function developmentObservations(sources) {
  const fixture = composeApp(sources, "development");
  const cases = [
    {
      id: "development-static-policy-runtime-gated",
      target: "/robots.txt",
      forwardedHttps: false,
    },
    {
      id: "development-camera-page-runtime-gated",
      target: "/dev/camera-detection/editor",
      forwardedHttps: false,
    },
    {
      id: "development-api-explicit-cors-before-vite",
      target: "/api/schedule/7/3",
      forwardedHttps: false,
    },
    {
      id: "development-vite-runtime-gated",
      target: "/not-a-public-prefix",
      forwardedHttps: false,
    },
  ];
  const observations = [];
  // keep the shared traversal trace request-local
  for (const input of cases) {
    observations.push(await observe(fixture, input));
  }
  return observations;
}

// validate exact route owners and responses
function assertObservations(production, development) {
  const byId = new Map(
    [...production, ...development].map((row) => [row.id, row])
  );
  // require one unique case id
  assert.equal(byId.size, production.length + development.length);
  const automatic = [
    ["legacy-host-auto-get-head", "legacy-report-host", "GET, HEAD"],
    ["ad-report-auto-post", "ad-reports", "POST"],
    ["ad-report-auto-get-head", "ad-reports", "GET, HEAD"],
    ["revenuecat-auto-post", "revenuecat-webhook", "POST"],
  ];
  // prove every automatic responder is the expected nested router
  for (const [id, owner, allow] of automatic) {
    const row = byId.get(id);
    assert.equal(row.response.status, 200, id);
    assert.equal(row.response.body, allow, id);
    assert.equal(row.response.headers.allow, allow, id);
    assert.equal(row.response.headers["content-type"], "text/plain", id);
    assert.ok(row.trace.includes(owner), id);
  }
  assert.equal(
    byId.get("http-redirect-before-non-health").response.status,
    301
  );
  assert.match(
    byId.get("http-redirect-before-non-health").response.headers.location,
    /^https:\/\/fixture\.invalid\/ad-reports\/report-data$/u
  );
  assert.equal(byId.get("native-bypasses-http-redirect").response.status, 596);
  assert.equal(byId.get("native-terminal-runtime-gated").response.status, 596);
  assert.equal(byId.get("anonymous-api-explicit-cors").response.status, 204);
  assert.equal(
    byId.get("anonymous-api-explicit-cors").response.headers[
      "access-control-allow-origin"
    ],
    "*"
  );
  assert.equal(
    byId.get("sensitive-api-originless-runtime-gated").response.status,
    595
  );
  assert.equal(byId.get("sensitive-api-same-origin-cors").response.status, 204);
  assert.equal(
    byId.get("sensitive-api-untrusted-origin-denied").response.status,
    403
  );
  assert.equal(
    byId.get("development-api-explicit-cors-before-vite").response.status,
    204
  );
  for (const id of [
    "current-host-legacy-path-static-runtime-gated",
    "static-policy-runtime-gated",
    "static-index-runtime-gated",
    "browser-catch-all-runtime-gated",
  ]) {
    assert.equal(byId.get(id).response.status, 597, id);
  }
  for (const id of [
    "development-static-policy-runtime-gated",
    "development-camera-page-runtime-gated",
    "development-vite-runtime-gated",
  ]) {
    assert.equal(byId.get(id).response.status, 598, id);
  }
}

// classify all canonical rows without treating candidates as adopted
function classifyCanonicalRows(inventory) {
  const classified = inventory.httpOperations.map((row) => {
    let optionsClass;
    // preserve the separately reviewed health candidate
    if (row.surface === "health") {
      optionsClass = "existing-health-candidate";
    } else if (row.surface === "legacy-ad-report-host") {
      optionsClass =
        "actual-automatic-on-legacy-host-otherwise-static-runtime-gated";
    } else if (
      row.surface === "ad-reports" ||
      row.surface === "revenuecat-webhook"
    ) {
      optionsClass = "actual-source-factory-automatic";
    } else if (
      row.surface === "native-automatic-leaderboard" ||
      row.surface === "native-boundary"
    ) {
      optionsClass = "source-asserted-native-terminal-runtime-gated";
    } else if (row.path.startsWith("/api/")) {
      optionsClass = "explicit-cors-or-api-route-runtime-gated";
    } else if (row.surface === "development-camera-pages") {
      optionsClass = "development-public-runtime-gated";
    } else if (row.surface === "development-boundary") {
      optionsClass = "development-vite-runtime-gated";
    } else if (row.surface === "browser-ssr-authority") {
      optionsClass = "metadata-only-no-independent-route";
    } else if (
      row.surface === "static" ||
      row.surface === "static-policy" ||
      row.surface === "static-assets" ||
      row.surface === "browser"
    ) {
      optionsClass = "static-and-browser-runtime-gated";
    }
    assert.ok(optionsClass, `${row.id}: unclassified OPTIONS ownership`);
    return { id: row.id, optionsClass };
  });
  assert.equal(classified.length, inventory.httpOperations.length);
  return classified;
}

// emit one candidate inventory without canonical mutation
async function main() {
  const { binding, inventory, sourceHashes, sources } = sourceInputs();
  assertSourceShape(sources);
  const production = await productionObservations(sources);
  const development = await developmentObservations(sources);
  assertObservations(production, development);
  const canonicalRows = classifyCanonicalRows(inventory);
  const routerFile = require.resolve("router", {
    paths: [path.dirname(require.resolve("express"))],
  });
  const expressFile = require.resolve("express");
  const implementationFiles = {
    cors: require.resolve("cors"),
    express: expressFile,
    expressApplication: path.join(
      path.dirname(expressFile),
      "lib/application.js"
    ),
    expressFactory: path.join(path.dirname(expressFile), "lib/express.js"),
    expressRequest: path.join(path.dirname(expressFile), "lib/request.js"),
    expressResponse: path.join(path.dirname(expressFile), "lib/response.js"),
    router: routerFile,
    routerLayer: path.join(path.dirname(routerFile), "lib/layer.js"),
    routerRoute: path.join(path.dirname(routerFile), "lib/route.js"),
    typescript: require.resolve("typescript"),
  };
  const implementationHashes = Object.fromEntries(
    Object.entries(implementationFiles).map(([name, file]) => [
      name,
      hash(readFileSync(file)),
    ])
  );
  const candidateOperations = [
    ...rowsFor(inventory, "legacy-ad-report-host"),
    ...rowsFor(inventory, "ad-reports"),
    ...rowsFor(inventory, "revenuecat-webhook"),
  ].map((row) => ({
    dispatch: "express-router-automatic-options",
    id: `${row.id}.candidate-options`,
    methods: ["OPTIONS"],
    originalRegistrationId: row.id,
    path: row.path,
    status: "candidate-not-adopted",
    surface: row.surface,
  }));
  process.stdout.write(
    `${JSON.stringify(
      {
        binding,
        candidateOperations,
        canonicalMutation: false,
        canonicalRows,
        observations: { development, production },
        p2Complete: false,
        projectionLimit: {
          actualSourceFactories: [
            "createApp",
            "createAdReportRouter",
            "createLegacyAdReportRedirectRouter",
            "createApiCorsMiddleware",
            "createRevenueCatWebhookRouter",
            "forceHttps",
          ],
          statement:
            "candidate operations are emitted only for safely extracted actual source factories; no manifest-fabricated route layer is treated as observed Allow evidence",
          unassembledRuntimeClasses: [
            "originless nonanonymous API route stacks",
            "native terminal boundary",
            "static policy and browser fallback",
            "development policy and camera pages",
          ],
        },
        remainingRuntimeGates: [
          {
            classification: "api-route-runtime-gated",
            reason:
              "originless nonanonymous OPTIONS passes actual CORS and origin policy into unassembled nested API route, auth, and rate-limit stacks",
            resolvedByInference: false,
          },
          {
            classification: "source-asserted-native-terminal-runtime-gated",
            reason:
              "the native factory imports database and service owners; its terminal source order is pinned but not executed here",
            resolvedByInference: false,
          },
          {
            classification: "static-and-browser-runtime-gated",
            reason:
              "the production static factory reads built assets and constructs SSR/browser dependencies",
            resolvedByInference: false,
          },
          {
            classification: "development-vite-runtime-gated",
            reason:
              "development public and unmatched OPTIONS precede static routing through the live Vite composition",
            resolvedByInference: false,
          },
        ],
        runtimeAuthority: false,
        schema: "ferry-p2-candidate-all-effective-options-v1",
        scope:
          "all canonical HTTP rows classified; only actual safe factories emit candidates and other classes remain explicit runtime gates",
        sourceHashes,
        transport: {
          expressVersion: require("express/package.json").version,
          implementationHashes,
          routerVersion: require("router/package.json").version,
        },
      },
      null,
      2
    )}\n`
  );
}

// fail closed without partial evidence
main().catch((error) => {
  process.stderr.write(`${error.stack}\n`);
  process.exitCode = 1;
});
