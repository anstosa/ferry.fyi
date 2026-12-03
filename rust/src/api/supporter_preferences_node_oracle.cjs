"use strict";

const assert = require("node:assert/strict");
const { Buffer } = require("node:buffer");
const { readFileSync } = require("node:fs");
const path = require("node:path");
const process = require("node:process");
const { compileFunction } = require("node:vm");

const express = require("express");
const request = require("supertest");
const ts = require("typescript");

const HERE = path.dirname(
  require.resolve("./supporter_preferences_node_oracle.cjs")
);
const REPOSITORY_ROOT = path.resolve(HERE, "../../..");
const SUBJECT = "auth0|123";
const ISSUED_AT_SECONDS = 123;
const WSF_STATUS = { coreReady: true, offline: false, warming: false };

let activeCase;
let trace = [];

// transpile one exact TypeScript module with explicit inert dependencies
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
  // reject syntax errors in current source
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
  // admit only reviewed module dependencies
  function load(specifier) {
    // reject an unreviewed runtime dependency
    if (!Object.hasOwn(dependencies, specifier)) {
      throw new Error(
        `unreviewed supporter preferences oracle dependency: ${specifier}`
      );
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

// build one complete canonical supporter status fixture
function supporterStatus(adsEnabled) {
  return {
    active: true,
    activeUntil: "2027-01-02T03:04:05.000Z",
    adsEnabled,
    lifecycleState: "active",
    resolved: true,
    revision: "v1:1:2",
    appUserId: SUBJECT,
    checkoutAvailability: { android: true, ios: true, web: false },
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
}

class SupporterAuthorizationError extends Error {}
class SupporterRateLimitError extends Error {}

const supporterController = loadTypeScript(
  "server/controllers/api/supporter.ts",
  {
    "shared/lib/objects": {
      isObject(value) {
        return typeof value === "object" && value !== null;
      },
    },
    "~/lib/supporter": {
      SupporterAuthorizationError,
      SupporterRateLimitError,
      // expose only the inert preference service outcome
      async setSupporterAdsEnabled(subject, issuedAtSeconds, adsEnabled) {
        assert.equal(subject, SUBJECT);
        assert.equal(issuedAtSeconds, ISSUED_AT_SECONDS);
        trace.push(`set:${adsEnabled}`);
        // preserve the controller's exact authorization branch
        if (activeCase.effect === "unauthorized") {
          throw new SupporterAuthorizationError();
        }
        // preserve the shared unexpected-error branch
        if (activeCase.effect === "error") {
          throw new Error("private supporter provider detail");
        }
        assert.equal(activeCase.effect, "updated");
        return supporterStatus(adsEnabled);
      },
      createSupporterManagementLink() {
        throw new Error("management effect called by preference oracle");
      },
      getSupporterStatus() {
        throw new Error("status effect called by preference oracle");
      },
      reconcileSupporterSubject() {
        throw new Error("reconcile effect called by preference oracle");
      },
    },
    express,
  }
);

const httpApiPolicy = loadTypeScript("server/lib/httpApiPolicy.ts", {
  "./wsf/api": { getWsfStatus: () => WSF_STATUS },
  cors: require("cors"),
  "express-rate-limit": require("express-rate-limit"),
  "shared/lib/sailingRecommendationResponse": {
    unavailableRecommendation() {
      throw new Error("recommendation helper called by preference oracle");
    },
  },
});

const { httpCachePolicy } = loadTypeScript("server/lib/httpCachePolicy.ts", {});

// publish one authenticated subject before the actual supporter router
function requireFixtureAuth(_request, response, next) {
  response.locals.user = { iat: ISSUED_AT_SECONDS, sub: SUBJECT };
  next();
}

// build only the registered mutation boundaries reached by this route
function createApp() {
  const app = express();
  app.set("etag", "strong");
  app.use(express.json());
  app.use(httpCachePolicy);
  app.use("/api", httpApiPolicy.wrapApiResponse);
  app.use(
    "/api/supporter",
    requireFixtureAuth,
    supporterController.supporterRouter
  );
  app.use(httpApiPolicy.apiErrorHandler);
  return app;
}

// parse the cross-language fixture without widening its schema
function readCases() {
  const lines = readFileSync(
    path.join(HERE, "supporter_preferences_cases.tsv"),
    "utf8"
  )
    .trimEnd()
    .split("\n");
  const header = lines.shift();
  assert.equal(
    header,
    "case\tinput\teffect\tstatus\tx_robots_tag\ttrace\texpected"
  );
  // bind every declared fixture column
  return lines.map((line) => {
    const fields = line.split("\t");
    assert.equal(fields.length, 7);
    const [name, input, effect, status, xRobotsTag, expectedTrace, expected] =
      fields;
    return {
      effect,
      expected,
      expectedTrace,
      input,
      name,
      status: Number(status),
      xRobotsTag,
    };
  });
}

// build only input variants consumed by the current controller
function requestBody(input) {
  // project every raw preference variant
  if (input === "missing") return {};
  // preserve arrays as object-like but field-missing input
  if (input === "array") return [];
  // preserve one non-boolean property value
  if (input === "string") return { adsEnabled: "yes" };
  // preserve the true preference value
  if (input === "true") return { adsEnabled: true };
  // preserve the false preference value
  if (input === "false") return { adsEnabled: false };
  throw new Error(`unknown supporter preference input: ${input}`);
}

// compare the current controller closure with every fixture row
async function main() {
  const app = createApp();
  const cases = readCases();
  // execute one isolated authenticated mutation per case
  for (const scenario of cases) {
    activeCase = scenario;
    trace = [];
    const response = await request(app)
      .put("/api/supporter/preferences")
      .send(requestBody(scenario.input))
      .expect(scenario.status);
    const body = scenario.expected.startsWith("updated:")
      ? supporterStatus(scenario.expected.endsWith("true"))
      : { error: scenario.expected };
    const envelope =
      scenario.expected === "internal_error"
        ? { body, wsfStatus: WSF_STATUS }
        : { wsfStatus: WSF_STATUS, body };
    assert.deepEqual(response.body, envelope, scenario.name);
    assert.equal(
      response.headers["content-type"],
      "application/json; charset=utf-8",
      scenario.name
    );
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
      response.headers["x-robots-tag"],
      scenario.xRobotsTag,
      scenario.name
    );
    assert.equal(
      response.headers["content-length"],
      String(Buffer.byteLength(JSON.stringify(envelope))),
      scenario.name
    );
    assert.equal(trace.join(",") || "-", scenario.expectedTrace, scenario.name);
  }
  process.stdout.write(
    `node supporter-preferences parity: ${cases.length} cases\n`
  );
}

// surface the exact oracle failure
main().catch((error) => {
  process.stderr.write(`${error.stack}\n`);
  process.exitCode = 1;
});
