"use strict";

const assert = require("node:assert/strict");
const fs = require("node:fs");
const path = require("node:path");
const { compileFunction } = require("node:vm");

const express = require("express");
const request = require("supertest");
const installedOauth = require("express-oauth2-jwt-bearer");
const ts = require("typescript");

const ROOT = path.resolve(__dirname, "../../..");
const SUBJECT = "auth0|fixture";
const TICKET_ID = "fixture-ticket";
const WSF_STATUS = { coreReady: true, offline: false, warming: false };

let activeCase;
let trace = [];

// Transpile one exact current source module with only reviewed inert dependencies.
function loadTypeScript(relativePath, dependencies) {
  const filename = path.join(ROOT, relativePath);
  const result = ts.transpileModule(fs.readFileSync(filename, "utf8"), {
    compilerOptions: {
      esModuleInterop: true,
      module: ts.ModuleKind.CommonJS,
      target: ts.ScriptTarget.ES2022,
    },
    fileName: filename,
    reportDiagnostics: true,
  });
  // Source syntax drift must fail the oracle rather than skip a declaration.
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
  // Reject every import outside the closed actual-source graph.
  function load(specifier) {
    if (!Object.hasOwn(dependencies, specifier)) {
      throw new Error(`unreviewed ticket delete dependency: ${specifier}`);
    }
    return dependencies[specifier];
  }
  compileFunction(
    result.outputText,
    ["exports", "require", "module", "__filename", "__dirname"],
    { filename }
  )(module.exports, load, module, filename, path.dirname(filename));
  return module.exports;
}

const authController = loadTypeScript("server/controllers/api/auth.ts", {
  "~/lib/admin/sessionRevocation": {
    // Preserve the actual post-verification watermark result and missing-iat default.
    isApplicationTokenRevoked(subject, issuedAt) {
      assert.equal(
        issuedAt,
        activeCase.name === "missing-iat" ? 0 : 1_800_000_000
      );
      assert.equal(subject, activeCase.name === "empty-subject" ? "" : SUBJECT);
      // A watermark read failure reaches the shared terminal handler.
      if (activeCase.name === "revocation-error") {
        return Promise.reject(new Error("private watermark error"));
      }
      return Promise.resolve(activeCase.name === "revoked");
    },
  },
  "~/lib/auth0Config": {
    getAuth0IssuerUrls: () => ["https://fixture.invalid/"],
  },
  "express-oauth2-jwt-bearer": {
    auth(options) {
      const optional = options.authRequired === false;
      const invalidVerifier = optional
        ? installedOauth.auth({
            issuer: "https://fixture.invalid/",
            audience: "fixture-audience",
            tokenSigningAlg: "HS256",
            secret: "local-fixture-key-that-is-not-an-application-credential",
            authRequired: false,
          })
        : undefined;
      // Provide closed successful claim fixtures, but execute installed invalid-bearer verification.
      return (requestValue, response, next) => {
        // The actual installed optional wrapper must suppress this malformed bearer.
        if (activeCase.name === "invalid") {
          assert.equal(typeof invalidVerifier, "function");
          return invalidVerifier(requestValue, response, (error) => {
            assert.equal(error, undefined);
            assert.equal(requestValue.auth, undefined);
            next();
          });
        }
        const subject =
          activeCase.name === "subjectless"
            ? undefined
            : activeCase.name === "empty-subject"
              ? ""
              : SUBJECT;
        requestValue.auth = {
          payload: {
            ...(activeCase.name === "missing-iat"
              ? {}
              : { iat: 1_800_000_000 }),
            ...(subject === undefined ? {} : { sub: subject }),
          },
        };
        next();
      };
    },
  },
  express: {},
});

class TicketLookupUnavailableError extends Error {}

const ticketController = loadTypeScript("server/controllers/api/tickets.ts", {
  "~/lib/wsf/ticket": { TicketLookupUnavailableError },
  "~/lib/wsf/ticketLookup": {
    async forgetTicket(ticketId, subject) {
      trace.push(`forget:${subject}:${ticketId}`);
      // Keep one private persistence failure behind the shared error handler.
      if (activeCase.name === "effect-error") {
        throw new Error("private database detail");
      }
    },
    async lookupTicket() {
      throw new Error("GET ticket lookup reached by DELETE oracle");
    },
  },
  express,
});

const httpApiPolicy = loadTypeScript("server/lib/httpApiPolicy.ts", {
  "./wsf/api": { getWsfStatus: () => WSF_STATUS },
  cors: require("cors"),
  "express-rate-limit": require("express-rate-limit"),
  "shared/lib/sailingRecommendationResponse": {
    unavailableRecommendation() {
      throw new Error("sailing helper reached by ticket delete oracle");
    },
  },
});

const { httpCachePolicy } = loadTypeScript("server/lib/httpCachePolicy.ts", {});

// Mount the actual global cache, API wrapper, auth, route, and terminal handler order.
function createApp() {
  const app = express();
  app.set("etag", "strong");
  app.use(httpCachePolicy);
  app.use("/api", httpApiPolicy.wrapApiResponse);
  app.use(
    "/api/tickets",
    authController.assignOptionalAuthUser,
    ticketController.ticketRouter
  );
  app.use("/api", httpApiPolicy.apiErrorHandler);
  return app;
}

// Classify response ownership from exact envelope key order and bodylessness.
function responseProjection(response) {
  // A successful Express 204 has neither JSON body nor content type.
  if (response.status === 204) {
    assert.equal(response.text, "");
    assert.deepEqual(response.body, {});
    return { body: "-", bodyKind: "empty", envelope: "no-body" };
  }
  const keys = Object.keys(response.body);
  const envelope = keys[0] === "wsfStatus" ? "route" : "error-handler";
  assert.deepEqual(
    keys,
    envelope === "route" ? ["wsfStatus", "body"] : ["body", "wsfStatus"]
  );
  assert.deepEqual(response.body.wsfStatus, WSF_STATUS);
  return {
    body: response.body.body.error,
    bodyKind: "json",
    envelope,
  };
}

// Emit one deterministic cross-language row from the actual middleware closure.
function emit(response, scenario) {
  const projection = responseProjection(response);
  const values = [
    "TICKET_DELETE",
    scenario.name,
    String(response.status),
    response.headers["cache-control"] ?? "-",
    response.headers["cdn-cache-control"] ?? "-",
    response.headers["surrogate-control"] ?? "-",
    response.headers["content-type"] ?? "-",
    response.headers["x-robots-tag"] ?? "-",
    response.headers["www-authenticate"] ?? "-",
    projection.envelope,
    projection.body,
    projection.bodyKind,
    trace.length === 0 ? "-" : trace.join(","),
  ];
  process.stdout.write(`${values.join("\t")}\n`);
}

// Execute every actual optional-auth and deletion terminal branch.
async function main() {
  const app = createApp();
  const cases = [
    { name: "anonymous", status: 401 },
    { name: "subjectless", status: 401 },
    { name: "empty-subject", status: 401 },
    { name: "invalid", status: 401 },
    { name: "revoked", status: 401 },
    { name: "revocation-error", status: 500 },
    { name: "authenticated", status: 204 },
    { name: "effect-error", status: 500 },
    { name: "missing-iat", status: 204 },
  ];
  // Keep each request's state and trace independent.
  for (const scenario of cases) {
    activeCase = scenario;
    trace = [];
    let pending = request(app).delete(`/api/tickets/${TICKET_ID}`);
    // Only the anonymous case skips the optional verifier entirely.
    if (scenario.name !== "anonymous") {
      pending = pending.set("Authorization", "Bearer fixture");
    }
    const response = await pending.expect(scenario.status);
    emit(response, scenario);
  }
}

// Surface exact actual-source failures.
main().catch((error) => {
  process.stderr.write(`${error.stack}\n`);
  process.exitCode = 1;
});
