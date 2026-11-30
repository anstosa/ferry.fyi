"use strict";

const assert = require("node:assert/strict");
const { readFileSync } = require("node:fs");
const path = require("node:path");
const process = require("node:process");
const { compileFunction } = require("node:vm");

const express = require("express");
const request = require("supertest");
const ts = require("typescript");

const HERE = path.dirname(require.resolve("./ad_mutation_node_oracle.cjs"));
const REPOSITORY_ROOT = path.resolve(HERE, "../../..");
const SUBJECT = "auth0|supporter";
const WSF_STATUS = { coreReady: true, offline: false, warming: false };
const SAFE_TARGET = "https://safe.invalid/destination";

let activeCase;
let forwardedEvent = "-";
let trace = [];

// transpile one current TypeScript module with reviewed inert dependencies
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
  // fail closed on current-source syntax drift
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
    // reject unreviewed runtime imports
    if (!Object.hasOwn(dependencies, specifier)) {
      throw new Error(`unreviewed ad mutation dependency: ${specifier}`);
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

const authController = loadTypeScript("server/controllers/api/auth.ts", {
  "~/lib/admin/sessionRevocation": {
    // preserve the real post-verification watermark decision
    isApplicationTokenRevoked(subject, issuedAt) {
      assert.equal(subject, SUBJECT);
      assert.equal(issuedAt, 1_800_000_000);
      return Promise.resolve(activeCase.auth === "revoked");
    },
  },
  "~/lib/auth0Config": {
    getAuth0IssuerUrls: () => ["https://fixture.invalid/"],
  },
  "express-oauth2-jwt-bearer": {
    auth() {
      // provide inert verifier outcomes while executing the actual wrapper
      return (requestValue, _response, next) => {
        // forward one delivered validation rejection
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
              : { iat: 1_800_000_000, sub: SUBJECT },
        };
        next();
      };
    },
  },
  express: {},
});

const supporter = {
  // project only the two current ad-suppression fields
  async getSupporterSummaryForSubject(subject) {
    assert.equal(subject, SUBJECT);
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
  issueAdExposure() {
    throw new Error("exposure issue reached by ad mutation oracle");
  },
  // observe that validation does not replace the raw event value
  async claimAdExposure(token, event) {
    const rawKind = Array.isArray(event)
      ? "array"
      : typeof event === "string"
        ? "string"
        : "other";
    const coerced = String(event);
    forwardedEvent = `${rawKind}:${coerced}`;
    trace.push(`claim:${token}:${forwardedEvent}`);
    // preserve one private claim failure
    if (activeCase.effect === "error") {
      throw new Error("private claim detail");
    }
  },
  // expose only the trusted resolver's returned destination
  async resolveAdClick({ campaignId, token }) {
    trace.push(`resolve:${campaignId}:${token}`);
    // preserve one private resolver failure
    if (activeCase.effect === "error") {
      throw new Error("private resolver detail");
    }
    // distinguish missing from a sanitized destination
    if (activeCase.effect === "missing") {
      return null;
    }
    if (activeCase.effect === "target") {
      return SAFE_TARGET;
    }
    throw new Error(`unused click resolver state reached: ${activeCase.effect}`);
  },
};

const adOrigin = loadTypeScript("server/lib/adOrigin.ts", {});
const adsController = loadTypeScript("server/controllers/api/ads.ts", {
  "shared/lib/objects": {
    isObject(value) {
      return typeof value === "object" && value !== null;
    },
  },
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
      throw new Error("sailing helper reached by ad mutation oracle");
    },
  },
});

const { httpCachePolicy } = loadTypeScript("server/lib/httpCachePolicy.ts", {});

// inject only synthetic non-JSON String(event) edge fixtures
function injectSyntheticEvent(requestValue, _response, next) {
  // make one admitted object retain its uncoerced identity
  if (activeCase.body === "measure-object-served") {
    requestValue.body.event = {
      toString() {
        return "served";
      },
    };
  }
  // make one String(event) operation fail before supporter effects
  if (activeCase.body === "measure-throws") {
    requestValue.body.event = {
      toString() {
        throw new Error("private event coercion detail");
      },
    };
  }
  next();
}

// mount actual optional auth, origin, ads, and shared error closures
function createApp() {
  const app = express();
  app.set("etag", "strong");
  app.use(httpCachePolicy);
  app.use("/api/ads", express.json({ limit: "2kb" }));
  app.use("/api", httpApiPolicy.wrapApiResponse);
  app.use("/api/ads/measure", injectSyntheticEvent);
  app.use(
    "/api/ads",
    authController.assignOptionalAuthUser,
    adsController.adsRouter
  );
  app.use("/api", httpApiPolicy.apiErrorHandler);
  return app;
}

// parse every cross-language fixture column without widening it
function readCases() {
  const lines = readFileSync(path.join(HERE, "ad_mutation_cases.tsv"), "utf8")
    .trimEnd()
    .split("\n");
  const header = lines.shift();
  assert.equal(
    header,
    "case\troute\tauth\tbody\torigin\tsupporter\teffect\tstatus\tcontent_type\tx_robots_tag\tenvelope\tbody_kind\ttrace\twww_authenticate\traw_event"
  );
  // bind every fixture row
  return lines.map((line) => {
    const fields = line.split("\t");
    assert.equal(fields.length, 15);
    const [
      name,
      route,
      auth,
      body,
      origin,
      supporterState,
      effect,
      status,
      contentType,
      xRobotsTag,
      envelope,
      bodyKind,
      expectedTrace,
      wwwAuthenticate,
      rawEvent,
    ] = fields;
    return {
      auth,
      body,
      bodyKind,
      contentType,
      effect,
      envelope,
      expectedTrace,
      name,
      origin,
      rawEvent,
      route,
      status: Number(status),
      supporter: supporterState,
      wwwAuthenticate,
      xRobotsTag,
    };
  });
}

// construct the ordinary JSON body before any synthetic coercion fixture
function requestBody(kind) {
  switch (kind) {
    case "null":
      return null;
    case "measure-opportunity":
      return { event: "opportunity", token: "adx_fixture" };
    case "measure-served":
      return { event: "served", token: "adx_fixture" };
    case "measure-viewable":
      return { event: "viewable", token: "adx_fixture" };
    case "measure-array-served":
      return { event: ["served"], token: "adx_fixture" };
    case "measure-array-opportunity":
      return { event: ["opportunity"], token: "adx_fixture" };
    case "measure-array-viewable":
      return { event: ["viewable"], token: "adx_fixture" };
    case "measure-array-invalid":
      return { event: ["served", "viewable"], token: "adx_fixture" };
    case "measure-object-served":
    case "measure-throws":
      return { event: {}, token: "adx_fixture" };
    case "measure-invalid-event":
      return { event: "click", token: "adx_fixture" };
    case "measure-number-event":
      return { event: 7, token: "adx_fixture" };
    case "measure-missing-token":
      return { event: "served" };
    case "measure-number-token":
      return { event: "served", token: 7 };
    case "click-valid":
      return { campaignId: "campaign-input", token: "adx_fixture" };
    case "click-missing-campaign":
      return { token: "adx_fixture" };
    case "click-number-token":
      return { campaignId: "campaign-input", token: 7 };
    case "click-empty":
      return { campaignId: "", token: "" };
    default:
      throw new Error(`unknown ad mutation body fixture: ${kind}`);
  }
}

// assert one exact response body and envelope ordering
function assertBody(response, scenario) {
  // 204 responses bypass the JSON envelope entirely
  if (scenario.envelope === "no-body") {
    assert.equal(response.text ?? "", "", scenario.name);
    assert.deepEqual(response.body, {}, scenario.name);
    return;
  }
  assert.deepEqual(
    Object.keys(response.body),
    scenario.envelope === "route"
      ? ["wsfStatus", "body"]
      : ["body", "wsfStatus"],
    scenario.name
  );
  assert.deepEqual(response.body.wsfStatus, WSF_STATUS, scenario.name);
  const body = response.body.body;
  switch (scenario.bodyKind) {
    case "target":
      assert.deepEqual(body, { targetUrl: SAFE_TARGET }, scenario.name);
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
    case "resource-not-found":
      assert.deepEqual(body, { error: "resource_not_found" }, scenario.name);
      return;
    case "unauthorized":
      assert.deepEqual(body, { error: "unauthorized" }, scenario.name);
      return;
    default:
      throw new Error(`unknown ad mutation response fixture: ${scenario.bodyKind}`);
  }
}

// compare the actual controller and shared middleware closures with fixtures
async function main() {
  process.env.NODE_ENV = "production";
  delete process.env.BASE_URL;
  delete process.env.TRUSTED_API_ORIGINS;
  const app = createApp();
  const cases = readCases();
  // execute one isolated private-loopback request per fixture
  for (const scenario of cases) {
    activeCase = scenario;
    forwardedEvent = "-";
    trace = [];
    let pending = request(app).post(`/api/ads/${scenario.route}`);
    // supply only declared browser origins
    if (scenario.origin !== "-") {
      pending = pending.set("Origin", scenario.origin);
    }
    // reach the optional verifier only for bearer fixtures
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
      scenario.contentType === "-" ? undefined : scenario.contentType,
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
    assert.equal(forwardedEvent, scenario.rawEvent, scenario.name);
    assertBody(response, scenario);
  }
  process.stdout.write(`node ad-mutation parity: ${cases.length} cases\n`);
}

// surface the exact oracle failure
main().catch((error) => {
  process.stderr.write(`${error.stack}\n`);
  process.exitCode = 1;
});
