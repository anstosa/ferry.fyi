"use strict";

const assert = require("node:assert/strict");
const { readFileSync } = require("node:fs");
const path = require("node:path");
const process = require("node:process");
const { compileFunction } = require("node:vm");

const express = require("express");
const request = require("supertest");
const ts = require("typescript");

const HERE = path.dirname(require.resolve("./supporter_status_node_oracle.cjs"));
const REPOSITORY_ROOT = path.resolve(HERE, "../../..");
const SUBJECT = "auth0|supporter";
const ISSUED_AT = 1_777_777_777;
const WSF_STATUS = { coreReady: true, offline: false, warming: false };
const STATUS = {
  active: true,
  activeUntil: "2027-01-02T03:04:05.000Z",
  adsEnabled: false,
  lifecycleState: "active",
  resolved: true,
  revision: "v1:1:2",
  appUserId: "fixture-customer",
  checkoutAvailability: { android: true, ios: false, web: true },
  degradedCode: null,
  lastReconciledAt: "2026-11-23T00:00:00.000Z",
  lastVerifiedAt: "2026-11-23T00:00:01.000Z",
  supporterBadgeVisible: true,
  sources: [
    {
      activeUntil: "2027-01-02T03:04:05.000Z",
      lifecycleState: "active",
      planInterval: "month",
      productIdentifier: "supporter_monthly",
      store: "rc_billing",
      willRenew: true,
    },
  ],
};

let activeCase;
let trace = [];

// transpile one exact TypeScript module with reviewed inert dependencies
function loadTypeScript(relativePath, dependencies) {
  const filename = path.join(REPOSITORY_ROOT, relativePath);
  const result = ts.transpileModule(readFileSync(filename, "utf8"), {
    compilerOptions: {
      esModuleInterop: true,
      module: ts.ModuleKind.CommonJS,
      target: ts.ScriptTarget.ES2022,
    },
    fileName: filename,
    reportDiagnostics: true,
  });
  // fail closed on syntax drift in current source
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
  const exports = module.exports;
  // admit only dependencies reviewed for this source closure
  function load(specifier) {
    // reject unreviewed source imports
    if (!Object.hasOwn(dependencies, specifier)) {
      throw new Error(`unreviewed supporter status dependency: ${specifier}`);
    }
    return dependencies[specifier];
  }
  compileFunction(
    result.outputText,
    ["exports", "require", "module", "__filename", "__dirname"],
    { filename }
  )(exports, load, module, filename, path.dirname(filename));
  return module.exports;
}

class SupporterAuthorizationError extends Error {}
class SupporterRateLimitError extends Error {}

// return a fresh full canonical status for each fake effect
function statusFixture() {
  return {
    ...STATUS,
    checkoutAvailability: { ...STATUS.checkoutAvailability },
    sources: STATUS.sources.map((source) => ({ ...source })),
  };
}

const supporter = {
  SupporterAuthorizationError,
  SupporterRateLimitError,
  // preserve the token-bound full status effect
  async getSupporterStatus(subject, issuedAt) {
    assert.equal(subject, SUBJECT);
    assert.equal(issuedAt, ISSUED_AT);
    trace.push(`get:${subject}:${issuedAt}`);
    // retain the controller's stale-auth branch
    if (activeCase.get === "unauthorized") {
      throw new SupporterAuthorizationError();
    }
    // retain private status failures
    if (activeCase.get === "error") {
      throw new Error("private supporter status detail");
    }
    // return the complete checkout and source projection
    if (activeCase.get === "success") {
      return statusFixture();
    }
    throw new Error(`unused supporter status state reached: ${activeCase.get}`);
  },
  // preserve the provider reconciliation effect before fallback status reads
  async reconcileSupporterSubject(subject, issuedAt) {
    assert.equal(subject, SUBJECT);
    assert.equal(issuedAt, ISSUED_AT);
    trace.push(`reconcile:${subject}:${issuedAt}`);
    // retain the initial stale-auth branch without a fallback read
    if (activeCase.reconcile === "unauthorized") {
      throw new SupporterAuthorizationError();
    }
    // retain private provider failures that enter the fallback read
    if (activeCase.reconcile === "error") {
      throw new Error("private reconcile detail");
    }
    // return the complete verified status
    if (activeCase.reconcile === "success") {
      return statusFixture();
    }
    throw new Error(
      `unused supporter reconcile state reached: ${activeCase.reconcile}`
    );
  },
  createSupporterManagementLink() {
    throw new Error("management effect reached by supporter status oracle");
  },
  setSupporterAdsEnabled() {
    throw new Error("preference effect reached by supporter status oracle");
  },
};

const authController = loadTypeScript("server/controllers/api/auth.ts", {
  "~/lib/admin/sessionRevocation": {
    // preserve the actual post-verification watermark outcome
    isApplicationTokenRevoked(subject, issuedAt) {
      assert.equal(subject, SUBJECT);
      assert.equal(issuedAt, ISSUED_AT);
      // retain one private watermark storage failure
      if (activeCase.auth === "revocation-error") {
        return Promise.reject(new Error("private revocation detail"));
      }
      return Promise.resolve(activeCase.auth === "revoked");
    },
  },
  "~/lib/auth0Config": {
    getAuth0IssuerUrls: () => ["https://fixture.invalid/"],
  },
  "express-oauth2-jwt-bearer": {
    auth() {
      // supply inert verifier outcomes while running the real auth wrapper
      return (requestValue, _response, next) => {
        // forward missing and invalid bearer errors to the common handler
        if (activeCase.auth === "missing" || activeCase.auth === "invalid") {
          const error = new Error("private JWT detail");
          error.status = 401;
          error.headers = { "WWW-Authenticate": 'Bearer realm="fixture"' };
          next(error);
          return;
        }
        requestValue.auth = {
          payload:
            activeCase.auth === "subjectless"
              ? {}
              : { iat: ISSUED_AT, sub: SUBJECT },
        };
        next();
      };
    },
  },
  express: {},
});

const supporterController = loadTypeScript(
  "server/controllers/api/supporter.ts",
  {
    "shared/lib/objects": {
      isObject(value) {
        return typeof value === "object" && value !== null;
      },
    },
    "~/lib/supporter": supporter,
    express,
  }
);

const httpApiPolicy = loadTypeScript("server/lib/httpApiPolicy.ts", {
  "./wsf/api": { getWsfStatus: () => WSF_STATUS },
  cors: require("cors"),
  "express-rate-limit": require("express-rate-limit"),
  "shared/lib/sailingRecommendationResponse": {
    unavailableRecommendation() {
      throw new Error("sailing helper reached by supporter status oracle");
    },
  },
});

const { httpCachePolicy } = loadTypeScript("server/lib/httpCachePolicy.ts", {});

// mount the common auth boundary before the actual supporter router
function createApp() {
  const app = express();
  app.set("etag", "strong");
  app.use(httpCachePolicy);
  app.use(express.json());
  app.use("/api", httpApiPolicy.wrapApiResponse);
  app.use(
    "/api/supporter",
    authController.requireAuth,
    supporterController.supporterRouter
  );
  app.use("/api", httpApiPolicy.apiErrorHandler);
  return app;
}

// parse every fixture column without widening the cross-language format
function readCases() {
  const lines = readFileSync(
    path.join(HERE, "supporter_status_cases.tsv"),
    "utf8"
  )
    .trimEnd()
    .split("\n");
  const header = lines.shift();
  assert.equal(
    header,
    "case\tmethod\tauth\treconcile\tget\tstatus\tx_robots_tag\tenvelope\tbody_kind\ttrace\twww_authenticate\tlayer"
  );
  // bind every declared fixture row
  return lines.map((line) => {
    const fields = line.split("\t");
    assert.equal(fields.length, 12);
    const [
      name,
      method,
      auth,
      reconcile,
      get,
      status,
      xRobotsTag,
      envelope,
      bodyKind,
      expectedTrace,
      wwwAuthenticate,
      layer,
    ] = fields;
    return {
      auth,
      bodyKind,
      envelope,
      expectedTrace,
      get,
      layer,
      method,
      name,
      reconcile,
      status: Number(status),
      wwwAuthenticate,
      xRobotsTag,
    };
  });
}

// assert one exact response body and top-level envelope order
function assertBody(response, scenario) {
  const keys = Object.keys(response.body);
  assert.deepEqual(
    keys,
    scenario.envelope === "route"
      ? ["wsfStatus", "body"]
      : ["body", "wsfStatus"],
    scenario.name
  );
  assert.deepEqual(response.body.wsfStatus, WSF_STATUS, scenario.name);
  const body = response.body.body;
  switch (scenario.bodyKind) {
    case "status":
      assert.deepEqual(body, STATUS, scenario.name);
      return;
    case "complete":
      assert.deepEqual(
        body,
        { status: STATUS, verification: "complete" },
        scenario.name
      );
      return;
    case "pending":
      assert.deepEqual(
        body,
        { status: STATUS, verification: "pending" },
        scenario.name
      );
      return;
    case "internal-error":
      assert.deepEqual(body, { error: "internal_error" }, scenario.name);
      return;
    case "unauthorized":
      assert.deepEqual(body, { error: "unauthorized" }, scenario.name);
      return;
    case "verification-unavailable":
      assert.deepEqual(
        body,
        { error: "verification_unavailable" },
        scenario.name
      );
      return;
    default:
      throw new Error(`unknown supporter status body fixture: ${scenario.bodyKind}`);
  }
}

// compare current common auth and supporter controller closures with fixtures
async function main() {
  const app = createApp();
  const cases = readCases();
  let getContentLength;
  // execute one private-loopback request per fixture
  for (const scenario of cases) {
    activeCase = scenario;
    trace = [];
    const agent = request(app);
    let pending;
    // select only the two registered status operations and implicit HEAD
    if (scenario.method === "POST") {
      pending = agent.post("/api/supporter/reconcile");
    } else if (scenario.method === "HEAD") {
      pending = agent.head("/api/supporter");
    } else {
      pending = agent.get("/api/supporter");
    }
    // omit credentials only for the required-auth rejection fixture
    if (scenario.auth !== "missing") {
      pending = pending.set("Authorization", "Bearer fixture");
    }
    const response = await pending.expect(scenario.status);
    assert.equal(response.headers["cache-control"], "no-store", scenario.name);
    assert.equal(
      response.headers["cdn-cache-control"],
      "no-store",
      scenario.name
    );
    assert.equal(
      response.headers["surrogate-control"],
      "no-store",
      scenario.name
    );
    assert.equal(
      response.headers["content-type"],
      "application/json; charset=utf-8",
      scenario.name
    );
    assert.equal(
      response.headers["x-robots-tag"],
      scenario.xRobotsTag,
      scenario.name
    );
    assert.equal(
      response.headers["www-authenticate"],
      scenario.wwwAuthenticate === "-" ? undefined : scenario.wwwAuthenticate,
      scenario.name
    );
    assert.equal(
      trace.join(","),
      scenario.expectedTrace === "-" ? "" : scenario.expectedTrace,
      scenario.name
    );
    // HEAD retains GET's semantic length while suppressing bytes
    if (scenario.method === "HEAD") {
      assert.equal(response.text ?? "", "", scenario.name);
      assert.equal(response.headers["content-length"], getContentLength);
    } else {
      assertBody(response, scenario);
      // remember the first canonical GET length for the following HEAD row
      if (scenario.name === "get-status") {
        getContentLength = response.headers["content-length"];
      }
    }
  }
  assert.ok(getContentLength);
  process.stdout.write(`node supporter-status parity: ${cases.length} cases\n`);
}

// surface the exact oracle failure
main().catch((error) => {
  process.stderr.write(`${error.stack}\n`);
  process.exitCode = 1;
});
