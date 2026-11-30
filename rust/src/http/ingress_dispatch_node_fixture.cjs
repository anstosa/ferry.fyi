"use strict";

const assert = require("node:assert/strict");
const fs = require("node:fs");
const process = require("node:process");
const express = require("express");

const inputs = [
  ["probe-before-https", "prod", "plain", "GET", "/healthz", "ferry.fyi", "ok"],
  ["probe-head-query", "prod", "plain", "HEAD", "/READYZ/?full=1", "ferry.fyi", "ok"],
  ["probe-post-redirects", "prod", "plain", "POST", "/healthz", "ferry.fyi", "ok"],
  ["native-transport", "prod", "plain", "GET", "/api/leaderboards/native/status", "ferry.fyi", "ok"],
  ["native-bypass-case-strict", "prod", "plain", "GET", "/API/leaderboards/native/status", "ferry.fyi", "ok"],
  ["native-secure-case-alias", "prod", "secure", "GET", "/API/LEADERBOARDS/NATIVE/STATUS", "ferry.fyi", "ok"],
  ["native-prefix-boundary", "dev", "plain", "GET", "/api/leaderboards/native-extra", "ferry.fyi", "ok"],
  ["legacy-document", "dev", "plain", "GET", "/", "reports.santosa.family", "ok"],
  ["legacy-script-case", "dev", "plain", "HEAD", "/LEGACY-AD-REPORT-REDIRECT.JS/", "REPORTS.SANTOSA.FAMILY", "ok"],
  ["legacy-options", "dev", "plain", "OPTIONS", "/", "reports.santosa.family", "ok"],
  ["legacy-method-fallthrough", "dev", "plain", "POST", "/", "reports.santosa.family", "ok"],
  ["legacy-host-fallthrough", "dev", "plain", "GET", "/", "ferry.fyi", "ok"],
  ["ad-report-document", "dev", "plain", "GET", "/ad-reports", "ferry.fyi", "ok"],
  ["ad-report-case", "dev", "plain", "HEAD", "/AD-REPORTS/REPORT.CSS/", "ferry.fyi", "ok"],
  ["ad-report-post", "dev", "plain", "POST", "/ad-reports/report-data", "ferry.fyi", "ok"],
  ["ad-report-options", "dev", "plain", "OPTIONS", "/ad-reports/report-export", "ferry.fyi", "ok"],
  ["ad-report-method-fallthrough", "dev", "plain", "PUT", "/ad-reports/report-data", "ferry.fyi", "ok"],
  ["ad-report-prefix-boundary", "dev", "plain", "GET", "/ad-reports-extra", "ferry.fyi", "ok"],
  ["ad-report-route-fallthrough", "dev", "plain", "GET", "/ad-reports/missing", "ferry.fyi", "ok"],
  ["revenuecat-production", "dev", "plain", "POST", "/api/supporter/revenuecat/webhook/production", "ferry.fyi", "ok"],
  ["revenuecat-case", "dev", "plain", "POST", "/API/SUPPORTER/REVENUECAT/WEBHOOK/SANDBOX/", "ferry.fyi", "ok"],
  ["revenuecat-options", "dev", "plain", "OPTIONS", "/api/supporter/revenuecat/webhook/production", "ferry.fyi", "ok"],
  ["revenuecat-method-fallthrough", "dev", "plain", "GET", "/api/supporter/revenuecat/webhook/production", "ferry.fyi", "ok"],
  ["revenuecat-route-boundary", "dev", "plain", "POST", "/api/supporter/revenuecat/webhook/production/child", "ferry.fyi", "ok"],
  ["revenuecat-mount-boundary", "dev", "plain", "POST", "/api/supporter/revenuecat/webhook-extra/production", "ferry.fyi", "ok"],
  ["native-candidate", "dev", "plain", "POST", "/api/leaderboards/native/candidates", "ferry.fyi", "ok"],
  ["native-query-before-body", "dev", "plain", "POST", "/api/leaderboards/native/candidates?candidate=1", "ferry.fyi", "ok"],
  ["native-candidate-trailing-strict", "dev", "plain", "POST", "/api/leaderboards/native/candidates/", "ferry.fyi", "ok"],
  ["native-candidate-case-strict", "dev", "plain", "POST", "/API/LEADERBOARDS/NATIVE/CANDIDATES", "ferry.fyi", "ok"],
  ["native-method", "dev", "plain", "PUT", "/api/leaderboards/native/candidates", "ferry.fyi", "ok"],
  ["native-route-boundary", "dev", "plain", "POST", "/api/leaderboards/native/candidates-extra", "ferry.fyi", "ok"],
  ["ads-json", "dev", "plain", "POST", "/api/ads/exposures", "ferry.fyi", "ok"],
  ["ads-json-case", "dev", "plain", "PUT", "/API/ADS/anything", "ferry.fyi", "ok"],
  ["ads-prefix-boundary", "dev", "plain", "POST", "/api/ads-extra", "ferry.fyi", "ok"],
  ["ordinary-api-error", "dev", "plain", "POST", "/api/widgets", "ferry.fyi", "body-error"],
  ["ordinary-api-root", "dev", "plain", "GET", "/API", "ferry.fyi", "ok"],
  ["api-prefix-boundary", "dev", "plain", "GET", "/apix", "ferry.fyi", "ok"],
  ["web-static", "dev", "plain", "POST", "/static/app.js", "ferry.fyi", "ok"],
];

const serverSource = fs.readFileSync("/fixture/server.ts", "utf8");
const serverRuntimeSource = fs.readFileSync("/fixture/serverRuntime.ts", "utf8");
const adReportSource = fs.readFileSync("/fixture/adReports.ts", "utf8");
const revenueCatSource = fs.readFileSync("/fixture/revenueCatWebhook.ts", "utf8");
const nativeSource = fs.readFileSync("/fixture/leaderboardAutomaticNative.ts", "utf8");
const leaderboardContractSource = fs.readFileSync("/fixture/leaderboards.ts", "utf8");

// prove the fixture follows the current top-level installation order
function assertOrdered(source, needles) {
  let cursor = -1;
  // compare every exact installation token in sequence
  for (const needle of needles) {
    const next = source.indexOf(needle, cursor + 1);
    assert.notEqual(next, -1, `missing source token: ${needle}`);
    assert.ok(next > cursor, `out-of-order source token: ${needle}`);
    cursor = next;
  }
}

assertOrdered(serverSource, [
  "app.use(createHealthRouter(readiness));",
  "if (process.env.NODE_ENV === \"production\")",
  "app.use(createLegacyAdReportRedirectRouter());",
  "app.use(\"/ad-reports\", createAdReportRouter());",
  "app.use(\"/api/supporter/revenuecat/webhook\", revenueCatWebhookRouter);",
  "app.use(\"/api/leaderboards/native\", nativeAutomaticHandler);",
  "app.use(\"/api/ads\", express.json({ limit: \"2kb\" }));",
  "app.use(express.json());",
  "app.use(\"/api\", apiHandler);",
  "app.use(\"/api\", apiErrorHandler);",
  "app.use(\"/\", staticHandler);",
]);
assert.match(serverSource, /request\.path === "\/api\/leaderboards\/native"/u);
assert.match(serverSource, /request\.path\.startsWith\("\/api\/leaderboards\/native\/"\)/u);
assert.match(serverRuntimeSource, /router\.get\("\/healthz",/u);
assert.match(serverRuntimeSource, /router\.get\("\/readyz",/u);
assert.match(adReportSource, /const json = express\.json\(\{ limit: "4kb" \}\)/u);
assert.match(adReportSource, /router\.post\("\/report-data", json,/u);
assert.match(adReportSource, /router\.post\("\/report-export", json,/u);
assert.match(revenueCatSource, /express\.raw\(\{ limit: "256kb", type: "application\/json" \}\)/u);
assert.match(revenueCatSource, /router\.post\("\/production", limiter, rawBody,/u);
assert.match(revenueCatSource, /router\.post\("\/sandbox", limiter, rawBody,/u);
assert.match(nativeSource, /limit: AUTOMATIC_CHECKIN_MAX_BODY_BYTES,/u);
assert.match(nativeSource, /Router\(\{ caseSensitive: true, strict: true \}\)/u);
assert.match(nativeSource, /router\.post\(\s*"\/candidates",/u);
assert.match(nativeSource, /request\.originalUrl\.includes\("\?"\)/u);
assert.match(leaderboardContractSource, /AUTOMATIC_CHECKIN_MAX_BODY_BYTES = 4096/u);

// store one terminal result without invoking application effects
function terminal(mount, body = "-", boundary = "-", transport) {
  return (request, response) => {
    response.fixtureResult = {
      body,
      boundary,
      mount,
      transport: transport ?? request.fixtureTransport,
    };
    response.end();
  };
}

// keep automatic options attributable only while its router remains active
function scoped(router, mount) {
  return (request, response, next) => {
    const prior = response.fixtureScope;
    response.fixtureScope = { body: "-", boundary: "-", mount };
    // restore scope only when the mounted router explicitly falls through
    router.handle(request, response, (error) => {
      response.fixtureScope = prior;
      next(error);
    });
  };
}

// compose inert handlers in the asserted current installation order
function buildFixtureApp() {
  const app = express();
  const probes = express.Router();
  probes.get("/healthz", terminal("probe-health", "-", "-", "probe-first"));
  probes.get("/readyz", terminal("probe-ready", "-", "-", "probe-first"));
  // initialize fixture-only state before any terminal selection
  app.use((request, response, next) => {
    request.fixtureTransport = request.fixtureMode === "prod"
      ? "global-https"
      : "not-applied";
    response.fixtureScope = undefined;
    next();
  });
  app.use(scoped(probes, "probe-options"));
  app.use((request, response, next) => {
    // development has no global redirect middleware
    if (request.fixtureMode !== "prod") {
      next();
      return;
    }
    // preserve the source's case-sensitive native redirect bypass
    if (
      request.path === "/api/leaderboards/native" ||
      request.path.startsWith("/api/leaderboards/native/")
    ) {
      request.fixtureTransport = "native-specific";
      next();
      return;
    }
    // terminate insecure non-native production traffic
    if (!request.fixtureSecure) {
      terminal("https-redirect")(request, response);
      return;
    }
    next();
  });

  const legacy = express.Router();
  legacy.use((request, _response, next) => {
    // leave every non-legacy host for the later mounts
    if (request.hostname.toLowerCase() !== "reports.santosa.family") {
      next("router");
      return;
    }
    next();
  });
  legacy.get("/", terminal("legacy-ad-report"));
  legacy.get("/legacy-ad-report-redirect.js", terminal("legacy-ad-report"));
  app.use(scoped(legacy, "legacy-ad-report"));

  const adReports = express.Router();
  adReports.get("/", terminal("ad-report"));
  adReports.get("/report.css", terminal("ad-report"));
  adReports.get("/report.js", terminal("ad-report"));
  adReports.post("/report-data", terminal("ad-report", "ad-report-json:4096"));
  adReports.post("/report-export", terminal("ad-report", "ad-report-json:4096"));
  app.use("/ad-reports", scoped(adReports, "ad-report"));

  const revenueCat = express.Router();
  revenueCat.post("/production", terminal("revenuecat-webhook", "revenuecat-raw:262144"));
  revenueCat.post("/sandbox", terminal("revenuecat-webhook", "revenuecat-raw:262144"));
  app.use("/api/supporter/revenuecat/webhook", scoped(revenueCat, "revenuecat-webhook"));

  const native = express.Router({ caseSensitive: true, strict: true });
  native.use((request, response, next) => {
    // query-bearing native requests terminate before candidate parsing
    if (request.originalUrl.includes("?")) {
      terminal("native-automatic")(request, response);
      return;
    }
    next();
  });
  native.post("/candidates", terminal("native-automatic", "native-json:4096"));
  native.use(terminal("native-automatic"));
  app.use("/api/leaderboards/native", native);

  app.use("/api/ads", (request, _response, next) => {
    request.fixtureBody = "ads-json:2048";
    next();
  });
  app.use((request, _response, next) => {
    request.fixtureBody ??= "common-json:102400";
    // inject one inert body-parser failure before the api handler
    if (request.fixtureFailure === "body-error") {
      next(new Error("inert body failure"));
      return;
    }
    next();
  });
  app.use("/api", (request, response) => {
    terminal("ordinary-api", request.fixtureBody, "ordinary-api")(request, response);
  });
  app.use("/api", (error, request, response, next) => {
    assert.equal(error.message, "inert body failure");
    // retain the four-argument Express error-middleware signature
    assert.equal(typeof next, "function");
    terminal("ordinary-api", request.fixtureBody, "ordinary-api")(request, response);
  });
  app.use("/", (request, response) => {
    terminal("web-static-fallback", request.fixtureBody)(request, response);
  });
  return app;
}

// run one fake request through Express without a listener or socket I/O
function observe(app, fixture) {
  const [id, mode, secure, method, target, hostname, failure] = fixture;
  return new Promise((resolve, reject) => {
    const socket = {
      encrypted: secure === "secure",
      remoteAddress: "127.0.0.1",
    };
    const request = Object.assign(Object.create(express.request), {
      app,
      connection: socket,
      fixtureFailure: failure,
      fixtureMode: mode,
      fixtureSecure: secure === "secure",
      headers: { host: hostname },
      method,
      socket,
      url: target,
    });
    const headers = new Map();
    const response = Object.assign(Object.create(express.response), {
      app,
      req: request,
      statusCode: 200,
      // read one case-insensitive response header
      getHeader(name) {
        return headers.get(name.toLowerCase());
      },
      // store one case-insensitive response header
      setHeader(name, value) {
        headers.set(name.toLowerCase(), value);
      },
      // remove one case-insensitive response header
      removeHeader(name) {
        headers.delete(name.toLowerCase());
      },
      // capture either an explicit handler or Express automatic options
      end() {
        // automatic options terminates inside the still-active scoped router
        const result = this.fixtureResult ?? this.fixtureScope;
        // automatic options must remain inside a known active router
        if (!result) {
          reject(new Error(`missing terminal selection for ${id}`));
          return;
        }
        resolve([
          id,
          result.transport ?? request.fixtureTransport,
          result.mount,
          result.body,
          result.boundary,
        ].join("\t"));
      },
    });
    request.res = response;
    // execute only in memory and surface any unexpected fallthrough
    app.handle(request, response, reject);
  });
}

// emit either shared inputs or observed current-Node projections
async function main() {
  // keep one source of fixture inputs for both implementations
  if (process.argv[2] === "--inputs") {
    process.stdout.write(`${inputs.map((fixture) => fixture.join("\t")).join("\n")}\n`);
    return;
  }
  assert.equal(process.argv[2], "--observe");
  const app = buildFixtureApp();
  // preserve declared ordering in the parity output
  for (const fixture of inputs) {
    process.stdout.write(`${await observe(app, fixture)}\n`);
  }
}

// report one bounded fixture failure without masking its stack
main().catch((error) => {
  process.stderr.write(`${error.stack ?? error}\n`);
  process.exitCode = 1;
});
