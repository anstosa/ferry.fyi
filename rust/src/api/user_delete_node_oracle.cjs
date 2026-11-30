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

const HERE = path.dirname(require.resolve("./user_delete_node_oracle.cjs"));
const REPOSITORY_ROOT = path.resolve(HERE, "../../..");
const SUBJECT = "auth0|123";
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
      throw new Error(`unreviewed deletion oracle dependency: ${specifier}`);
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

class ContinuingBillingAcknowledgementRequiredError extends Error {}

const userContract = loadTypeScript("shared/contracts/user.ts", {});
const userController = loadTypeScript("server/controllers/api/user.ts", {
  "shared/contracts/user": userContract,
  "shared/lib/objects": {
    isObject(value) {
      return typeof value === "object" && value !== null;
    },
  },
  "shared/lib/tickets": {
    getSavedTicketLookupId() {
      throw new Error("ticket parser called by deletion oracle");
    },
  },
  "~/lib/accountDeletion": {
    ContinuingBillingAcknowledgementRequiredError,
    // expose only the inert destructive service outcome
    async deleteFerryUserAccount(subject, acknowledged) {
      assert.equal(subject, SUBJECT);
      trace.push(`delete:${acknowledged}`);
      if (activeCase.effect === "billing") {
        throw new ContinuingBillingAcknowledgementRequiredError();
      }
      if (activeCase.effect === "error") {
        throw new Error("private account deletion detail");
      }
      assert.equal(activeCase.effect, "complete");
      return { status: "complete" };
    },
  },
  "~/lib/alertMetadata": {
    getAlertRules() {
      throw new Error("alert rules called by deletion oracle");
    },
    getAlertSubscriptions() {
      throw new Error("alert subscriptions called by deletion oracle");
    },
    getStringList() {
      throw new Error("string list called by deletion oracle");
    },
    hasAppMetadataChanged() {
      throw new Error("metadata comparison called by deletion oracle");
    },
    normalizeAppMetadata() {
      throw new Error("metadata normalization called by deletion oracle");
    },
  },
  "~/lib/supporter": {
    getSupporterSummaryForSubject() {
      throw new Error("supporter lookup called by deletion oracle");
    },
  },
  "~/lib/wsf/userTicketCache": {
    deleteUnsavedUserTickets() {
      throw new Error("ticket mutation called by deletion oracle");
    },
  },
  "~/models/UserSettings": {
    UserSettings: {
      findOrCreate() {
        throw new Error("settings read called by deletion oracle");
      },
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
      throw new Error("recommendation helper called by deletion oracle");
    },
  },
});

const { httpCachePolicy } = loadTypeScript("server/lib/httpCachePolicy.ts", {});

// publish one authenticated subject before the actual user router
function requireFixtureAuth(_request, response, next) {
  response.locals.user = { sub: SUBJECT };
  next();
}

// build only the registered mutation boundaries reached by this route
function createApp() {
  const app = express();
  app.set("etag", "strong");
  app.use(express.json());
  app.use(httpCachePolicy);
  app.use("/api", httpApiPolicy.wrapApiResponse);
  app.use("/api/user", requireFixtureAuth, userController.userRouter);
  app.use(httpApiPolicy.apiErrorHandler);
  return app;
}

// parse the cross-language fixture without widening its schema
function readCases() {
  const lines = readFileSync(path.join(HERE, "user_delete_cases.tsv"), "utf8")
    .trimEnd()
    .split("\n");
  const header = lines.shift();
  assert.equal(
    header,
    "case\tconfirmation\tacknowledgement\teffect\tstatus\tx_robots_tag\ttrace\texpected"
  );
  // bind every declared fixture column
  return lines.map((line) => {
    const fields = line.split("\t");
    assert.equal(fields.length, 8);
    const [
      name,
      confirmation,
      acknowledgement,
      effect,
      status,
      xRobotsTag,
      expectedTrace,
      expected,
    ] = fields;
    return {
      acknowledgement,
      confirmation,
      effect,
      expected,
      expectedTrace,
      name,
      status: Number(status),
      xRobotsTag,
    };
  });
}

// build only fields consumed by the current controller
function requestBody(scenario) {
  const body = {};
  // project the raw confirmation variant
  if (scenario.confirmation === "valid") body.confirmation = "DELETE";
  else if (scenario.confirmation === "wrong") body.confirmation = "NO";
  else if (scenario.confirmation === "other") body.confirmation = true;
  else assert.equal(scenario.confirmation, "missing");
  // project the permissive acknowledgement variant
  if (scenario.acknowledgement === "true") {
    body.continuingBillingAcknowledged = true;
  } else if (scenario.acknowledgement === "false") {
    body.continuingBillingAcknowledged = false;
  } else if (scenario.acknowledgement === "other") {
    body.continuingBillingAcknowledged = "yes";
  } else {
    assert.equal(scenario.acknowledgement, "missing");
  }
  return body;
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
      .delete("/api/user")
      .send(requestBody(scenario))
      .expect(scenario.status);
    const body =
      scenario.expected === "complete"
        ? { status: "complete" }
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
      scenario.xRobotsTag === "-" ? undefined : scenario.xRobotsTag,
      scenario.name
    );
    assert.equal(
      response.headers["content-length"],
      String(Buffer.byteLength(JSON.stringify(envelope))),
      scenario.name
    );
    assert.equal(trace.join(",") || "-", scenario.expectedTrace, scenario.name);
  }
  process.stdout.write(`node user-delete parity: ${cases.length} cases\n`);
}

// surface the exact oracle failure
main().catch((error) => {
  process.stderr.write(`${error.stack}\n`);
  process.exitCode = 1;
});
