"use strict";

const assert = require("node:assert/strict");
const { readFileSync } = require("node:fs");
const path = require("node:path");
const process = require("node:process");
const { compileFunction } = require("node:vm");

const express = require("express");
const request = require("supertest");
const ts = require("typescript");

const HERE = path.dirname(require.resolve("./tickets-node-oracle.cjs"));
const REPOSITORY_ROOT = path.resolve(HERE, "../../..");
const TICKET = {
  description: "",
  id: "fixture-ticket",
  name: "Adult ticket",
  plu: "",
  price: "$10.00",
  sourceUpdatedAt: null,
  status: "Valid",
  usesRemaining: 1,
};

let activeCase;
let observedLookups = [];

// transpile one exact typescript module with explicit inert dependencies
function loadTypeScript(relativePath, dependencies) {
  const filename = path.join(REPOSITORY_ROOT, relativePath);
  const result = ts.transpileModule(readFileSync(filename, "utf8"), {
    compilerOptions: {
      esModuleInterop: true,
      module: ts.ModuleKind.CommonJS,
      resolveJsonModule: true,
      target: ts.ScriptTarget.ES2022,
    },
    fileName: filename,
    reportDiagnostics: true,
  });
  // reject syntax errors in the current source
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
    if (!Object.hasOwn(dependencies, specifier)) {
      throw new Error(`unreviewed oracle dependency: ${specifier}`);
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

class TicketLookupUnavailableError extends Error {
  // retain the optional upstream status exposed by the current controller
  constructor(message, status) {
    super(message);
    this.status = status;
  }
}

const authController = loadTypeScript("server/controllers/api/auth.ts", {
  "~/lib/admin/sessionRevocation": {
    isApplicationTokenRevoked() {
      // propagate revocation storage failures through the shared handler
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
      // provide an inert validator while executing the actual optional-auth closure
      return (requestValue, _response, next) => {
        if (activeCase.auth === "invalid") {
          const error = new Error("private jwt detail");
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

const lookup = {
  async lookupTicket(ticketId, subject) {
    observedLookups.push({ subject, ticketId });
    switch (activeCase.lookup) {
      case "error":
        throw new Error("private lookup detail");
      case "found":
        return { sourceUpdatedAt: 1_800_000_000, ticket: { ...TICKET } };
      case "missing":
        return { sourceUpdatedAt: 1_800_000_000, ticket: null };
      case "unavailable":
        throw new TicketLookupUnavailableError("Wave2Go unavailable", 429);
      case "unavailable-no-status":
        throw new TicketLookupUnavailableError("Wave2Go unavailable");
      default:
        throw new Error(
          `unused ticket lookup state reached: ${activeCase.lookup}`
        );
    }
  },
};
const ticketController = loadTypeScript("server/controllers/api/tickets.ts", {
  "~/lib/wsf/ticket": { TicketLookupUnavailableError },
  "~/lib/wsf/ticketLookup": { forgetTicket() {}, ...lookup },
  express,
});
const httpApiPolicy = loadTypeScript("server/lib/httpApiPolicy.ts", {
  "./wsf/api": {
    getWsfStatus() {
      return { coreReady: true, offline: false, warming: false };
    },
  },
  cors: require("cors"),
  "express-rate-limit": require("express-rate-limit"),
  "shared/lib/sailingRecommendationResponse": {
    unavailableRecommendation() {
      throw new Error("recommendation helper reached by ticket oracle");
    },
  },
});
const { httpCachePolicy } = loadTypeScript("server/lib/httpCachePolicy.ts", {});

// mount the actual optional-auth and ticket controller closures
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
  app.use(httpApiPolicy.apiErrorHandler);
  return app;
}

// parse one cross-language fixture without widening its schema
function readCases() {
  const lines = readFileSync(path.join(HERE, "ticket_cases.tsv"), "utf8")
    .trimEnd()
    .split("\n");
  const header = lines.shift();
  assert.equal(
    header,
    "case\tmethod\tpath\tauth\tlookup\tstatus\tx_robots_tag\twww_authenticate\tenvelope\tbody_kind\tlookup_calls\tsubject\tticket_id"
  );
  // bind every declared fixture column
  return lines.map((line) => {
    const fields = line.split("\t");
    assert.equal(fields.length, 13);
    const [
      name,
      method,
      requestPath,
      auth,
      lookupState,
      status,
      xRobotsTag,
      wwwAuthenticate,
      envelope,
      bodyKind,
      lookupCalls,
      subject,
      ticketId,
    ] = fields;
    return {
      auth,
      bodyKind,
      envelope,
      lookup: lookupState,
      lookupCalls: Number(lookupCalls),
      method,
      name,
      requestPath,
      status: Number(status),
      subject,
      ticketId,
      wwwAuthenticate,
      xRobotsTag,
    };
  });
}

// return the stable status observed by the api wrapper
function getWsfStatus() {
  return { coreReady: true, offline: false, warming: false };
}

// compare current optional auth and ticket controller closures with fixtures
async function main() {
  const app = createApp();
  const cases = readCases();
  // execute one isolated synthetic request per case
  for (const scenario of cases) {
    activeCase = scenario;
    observedLookups = [];
    const agent = request(app);
    let pending =
      scenario.method === "HEAD"
        ? agent.head(scenario.requestPath)
        : agent.get(scenario.requestPath);
    // provide a bearer only for optional-auth fixtures
    if (scenario.auth !== "anonymous") {
      pending = pending.set("Authorization", "Bearer fixture");
    }
    const response = await pending.expect(scenario.status);
    assert.equal(observedLookups.length, scenario.lookupCalls, scenario.name);
    // inspect only the exact opaque identifier and validated optional subject
    if (observedLookups.length === 1) {
      assert.deepEqual(
        observedLookups[0],
        {
          subject: scenario.subject === "-" ? undefined : scenario.subject,
          ticketId: scenario.ticketId,
        },
        scenario.name
      );
    }
    assert.equal(response.headers["cache-control"], "no-store");
    assert.equal(response.headers["cdn-cache-control"], "no-store");
    assert.equal(response.headers["surrogate-control"], "no-store");
    assert.equal(
      response.headers["content-type"],
      "application/json; charset=utf-8"
    );
    assert.equal(
      response.headers["x-robots-tag"],
      scenario.xRobotsTag === "-" ? undefined : scenario.xRobotsTag,
      scenario.name
    );
    assert.equal(
      response.headers["www-authenticate"],
      scenario.wwwAuthenticate === "-" ? undefined : scenario.wwwAuthenticate,
      scenario.name
    );
    assert.ok(Number(response.headers["content-length"]) > 0, scenario.name);
    // head retains semantic headers while suppressing identifier-bearing output
    if (scenario.method === "HEAD") {
      assert.equal(response.text ?? "", "", scenario.name);
      continue;
    }
    const body = response.body.body;
    switch (scenario.bodyKind) {
      case "internal-error":
        assert.deepEqual(body, { error: "internal_error" }, scenario.name);
        break;
      case "not-found":
        assert.deepEqual(body, { error: "ticket_not_found" }, scenario.name);
        break;
      case "ticket":
        assert.deepEqual(
          body,
          { ...TICKET, sourceUpdatedAt: 1_800_000_000 },
          scenario.name
        );
        break;
      case "unauthorized":
        assert.deepEqual(body, { error: "unauthorized" }, scenario.name);
        break;
      case "unavailable":
        assert.deepEqual(
          body,
          {
            error: "ticket_lookup_unavailable",
            message: "Wave2Go unavailable",
            status: 429,
          },
          scenario.name
        );
        break;
      case "unavailable-no-status":
        assert.deepEqual(
          body,
          {
            error: "ticket_lookup_unavailable",
            message: "Wave2Go unavailable",
          },
          scenario.name
        );
        break;
      default:
        throw new Error(`unknown ticket response body: ${scenario.bodyKind}`);
    }
    const expectedEnvelope =
      scenario.envelope === "error-handler"
        ? { body, wsfStatus: getWsfStatus() }
        : { wsfStatus: getWsfStatus(), body };
    assert.deepEqual(response.body, expectedEnvelope, scenario.name);
  }
  process.stdout.write(`node ticket parity: ${cases.length} cases\n`);
}

// surface the exact oracle failure
main().catch((error) => {
  process.stderr.write(`${error.stack}\n`);
  process.exitCode = 1;
});
