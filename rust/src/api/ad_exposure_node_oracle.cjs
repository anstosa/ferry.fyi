"use strict";

const assert = require("node:assert/strict");
const { readFileSync } = require("node:fs");
const path = require("node:path");
const process = require("node:process");
const { URL } = require("node:url");
const { compileFunction } = require("node:vm");

const express = require("express");
const request = require("supertest");
const ts = require("typescript");

const HERE = path.dirname(require.resolve("./ad_exposure_node_oracle.cjs"));
const REPOSITORY_ROOT = path.resolve(HERE, "../../..");
const WSF_STATUS = { coreReady: true, offline: false, warming: false };
const CREATIVE = {
  advertiserName: "Fixture advertiser",
  body: "Fixture body",
  campaignId: "campaign-fixture",
  headline: "Fixture headline",
  placementKey: "home",
  targetUrl: "https://example.invalid/offer",
};

let activeCase;
let trace = [];

// transpile one exact TypeScript module with only reviewed inert dependencies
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
  // fail closed on current-source syntax errors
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
  // admit only explicitly reviewed dependencies
  function load(specifier) {
    // reject dependency drift in the source closure
    if (!Object.hasOwn(dependencies, specifier)) {
      throw new Error(`unreviewed ad exposure dependency: ${specifier}`);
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

const objectHelpers = loadTypeScript("shared/lib/objects.ts", {
  "./arrays": {
    isArray: Array.isArray,
    isEmpty(value) {
      return value.length === 0;
    },
  },
});

const adOrigin = loadTypeScript("server/lib/adOrigin.ts", {});

const authController = loadTypeScript("server/controllers/api/auth.ts", {
  "~/lib/admin/sessionRevocation": {
    // emulate only the current revocation result for the validated subject
    isApplicationTokenRevoked(subject, issuedAt) {
      assert.equal(subject, "auth0|fixture");
      assert.equal(issuedAt, 1_800_000_000);
      // preserve one private storage failure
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
      // provide inert cryptographic outcomes while running the actual wrapper
      return (requestValue, _response, next) => {
        // preserve the verifier's delivered unauthorized error
        if (activeCase.auth === "invalid") {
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
              : { iat: 1_800_000_000, sub: "auth0|fixture" },
        };
        next();
      };
    },
  },
  express: {},
});

const supporter = {
  // project only the current controller's two supporter fields
  async getSupporterSummaryForSubject(subject) {
    assert.equal(subject, "auth0|fixture");
    trace.push(`supporter:${subject}`);
    // retain one private supporter failure
    if (activeCase.supporter === "error") {
      throw new Error("private supporter detail");
    }
    switch (activeCase.supporter) {
      case "enabled":
        return { active: true, adsEnabled: true };
      case "inactive":
        return { active: false, adsEnabled: false };
      case "suppress":
        return { active: true, adsEnabled: false };
      default:
        throw new Error(`unused supporter state reached: ${activeCase.supporter}`);
    }
  },
};

const tracking = {
  // issue only the synthetic wire result selected by this fixture
  async issueAdExposure(placementKey) {
    trace.push(`issue:${placementKey}`);
    // retain one private exposure failure
    if (activeCase.issue === "error") {
      throw new Error("private exposure detail");
    }
    // return one complete compiler-owned creative shape
    if (activeCase.issue === "creative") {
      return {
        creative: { ...CREATIVE, placementKey },
        expiresAt: "2026-11-24T00:01:00.000Z",
        token: "adx_fixture",
      };
    }
    // return the service's disabled/unservable shape
    if (activeCase.issue === "empty") {
      return { creative: null, expiresAt: null, token: null };
    }
    throw new Error(`unused exposure state reached: ${activeCase.issue}`);
  },
  claimAdExposure() {
    throw new Error("measurement claim reached by exposure oracle");
  },
  resolveAdClick() {
    throw new Error("click resolution reached by exposure oracle");
  },
};

const adsController = loadTypeScript("server/controllers/api/ads.ts", {
  "shared/lib/objects": objectHelpers,
  "~/lib/adOrigin": adOrigin,
  "~/lib/supporter": supporter,
  "~/services/public/adTracking": tracking,
  express,
});

const httpApiPolicy = loadTypeScript("server/lib/httpApiPolicy.ts", {
  "./wsf/api": { getWsfStatus: () => WSF_STATUS },
  cors: require("cors"),
  "express-rate-limit": require("express-rate-limit"),
  "shared/lib/sailingRecommendationResponse": {
    unavailableRecommendation() {
      throw new Error("sailing helper reached by ad exposure oracle");
    },
  },
});

const { httpCachePolicy } = loadTypeScript("server/lib/httpCachePolicy.ts", {});

// build only the current middleware and controller boundaries reached here
function createApp() {
  const app = express();
  app.set("etag", "strong");
  app.use(httpCachePolicy);
  app.use("/api/ads", express.json({ limit: "2kb" }));
  app.use("/api", httpApiPolicy.wrapApiResponse);
  app.use(
    "/api/ads",
    authController.assignOptionalAuthUser,
    adsController.adsRouter
  );
  app.use("/api", httpApiPolicy.apiErrorHandler);
  return app;
}

// parse every cross-language fixture column without widening the format
function readCases() {
  const lines = readFileSync(path.join(HERE, "ad_exposure_cases.tsv"), "utf8")
    .trimEnd()
    .split("\n");
  const header = lines.shift();
  assert.equal(
    header,
    "case\tauth\tbody\torigin\trequest_origin\tconfigured\tproduction\tsupporter\tissue\tstatus\tx_robots_tag\tenvelope\tbody_kind\ttrace\twww_authenticate"
  );
  // bind every declared fixture row
  return lines.map((line) => {
    const fields = line.split("\t");
    assert.equal(fields.length, 15);
    const [
      name,
      auth,
      body,
      origin,
      requestOrigin,
      configured,
      production,
      supporterState,
      issue,
      status,
      xRobotsTag,
      envelope,
      bodyKind,
      expectedTrace,
      wwwAuthenticate,
    ] = fields;
    return {
      auth,
      body,
      bodyKind,
      configured,
      envelope,
      expectedTrace,
      issue,
      name,
      origin,
      production: production === "true",
      requestOrigin,
      status: Number(status),
      supporter: supporterState,
      wwwAuthenticate,
      xRobotsTag,
    };
  });
}

// construct the exact JSON value sent to the current parser
function requestBody(kind) {
  switch (kind) {
    case "null":
      return null;
    case "object-empty":
      return { placementKey: "" };
    case "object-home":
      return { placementKey: "home" };
    case "object-missing":
      return {};
    case "object-number":
      return { placementKey: 7 };
    case "object-schedule":
      return { placementKey: "schedule--3--7" };
    default:
      throw new Error(`unknown ad exposure body fixture: ${kind}`);
  }
}

// assert one exact response body and envelope order
function assertBody(response, scenario) {
  const topLevelKeys = Object.keys(response.body);
  assert.deepEqual(
    topLevelKeys,
    scenario.envelope === "route"
      ? ["wsfStatus", "body"]
      : ["body", "wsfStatus"],
    scenario.name
  );
  assert.deepEqual(response.body.wsfStatus, WSF_STATUS, scenario.name);
  const body = response.body.body;
  switch (scenario.bodyKind) {
    case "creative":
      assert.deepEqual(
        body,
        {
          creative: {
            ...CREATIVE,
            placementKey:
              scenario.body === "object-schedule" ? "schedule--3--7" : "home",
          },
          expiresAt: "2026-11-24T00:01:00.000Z",
          token: "adx_fixture",
        },
        scenario.name
      );
      return;
    case "empty":
      assert.deepEqual(
        body,
        { creative: null, expiresAt: null, token: null },
        scenario.name
      );
      return;
    case "internal-error":
      assert.deepEqual(body, { error: "internal_error" }, scenario.name);
      return;
    case "invalid-request":
      assert.deepEqual(body, { error: "invalid_request" }, scenario.name);
      return;
    case "origin-not-allowed":
      assert.deepEqual(body, { error: "origin_not_allowed" }, scenario.name);
      return;
    case "unauthorized":
      assert.deepEqual(body, { error: "unauthorized" }, scenario.name);
      return;
    default:
      throw new Error(`unknown ad exposure response fixture: ${scenario.bodyKind}`);
  }
}

// compare current auth, origin, controller, and error closures with fixtures
async function main() {
  const app = createApp();
  const cases = readCases();
  // execute one isolated synthetic request per case
  for (const scenario of cases) {
    activeCase = scenario;
    trace = [];
    process.env.NODE_ENV = scenario.production ? "production" : "test";
    delete process.env.BASE_URL;
    delete process.env.TRUSTED_API_ORIGINS;
    // exercise current URL normalization for one configured origin
    if (scenario.configured !== "-") {
      process.env.BASE_URL = scenario.configured;
    }
    let pending = request(app)
      .post("/api/ads/exposures")
      .set("Host", new URL(scenario.requestOrigin).host);
    // supply only declared browser origins
    if (scenario.origin !== "-") {
      pending = pending.set("Origin", scenario.origin);
    }
    // reach the actual optional verifier only for bearer fixtures
    if (scenario.auth !== "anonymous") {
      pending = pending.set("Authorization", "Bearer fixture");
    }
    const response = await pending
      .send(requestBody(scenario.body))
      .expect(scenario.status);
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
    assertBody(response, scenario);
  }
  process.stdout.write(`node ad-exposure parity: ${cases.length} cases\n`);
}

// surface the exact oracle failure
main().catch((error) => {
  process.stderr.write(`${error.stack}\n`);
  process.exitCode = 1;
});
