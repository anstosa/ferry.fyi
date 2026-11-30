"use strict";

const assert = require("node:assert/strict");
const { readFileSync } = require("node:fs");
const path = require("node:path");
const { compileFunction } = require("node:vm");

const express = require("express");
const request = require("supertest");
const ts = require("typescript");

const HERE = path.dirname(
  require.resolve("./admin_force_sign_out_route_actual_oracle.cjs")
);
const ROOT = path.resolve(HERE, "../../..");
const SUBJECT = "auth0|target";
const WSF_STATUS = { coreReady: true, offline: false, warming: false };

let scenario = "";
let trace = [];

// transpile one actual source module with explicit inert dependencies
function loadTypeScript(relativePath, dependencies) {
  const filename = path.join(ROOT, relativePath);
  const result = ts.transpileModule(readFileSync(filename, "utf8"), {
    compilerOptions: {
      esModuleInterop: true,
      module: ts.ModuleKind.CommonJS,
      target: ts.ScriptTarget.ES2022,
    },
    fileName: filename,
    reportDiagnostics: true,
  });
  // reject current source syntax drift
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
  // admit only reviewed dependencies
  function load(specifier) {
    // reject every unexpected source dependency
    if (!Object.hasOwn(dependencies, specifier)) {
      throw new Error(`unreviewed force-sign-out dependency: ${specifier}`);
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

const db = {
  // hold the inert callback in one explicit transaction terminal
  async transaction(callback) {
    trace.push("transaction-begin");
    try {
      const result = await callback({});
      trace.push("transaction-commit");
      return result;
    } catch (error) {
      trace.push("transaction-rollback");
      throw error;
    }
  },
};

const sessionRevocation = {
  // record the subject authorization lock before the watermark
  async lockSubjectAuthorization(subject) {
    assert.equal(subject, SUBJECT);
    trace.push("application-lock");
  },
  // return one inert committed application result or ordinary failure
  async revokeApplicationTokens(subject, now) {
    assert.equal(subject, SUBJECT);
    assert.ok(now instanceof Date);
    trace.push("application-revoke");
    // select only the explicit application failure observation
    if (scenario === "application-failure") {
      throw new Error("private application revocation failure");
    }
    return { expiresAt: "2026-11-26T12:00:00.000Z", status: "complete" };
  },
};

const auth0Admin = {
  // return only typed best-effort provider capabilities after commit
  async revokeAuth0UserCredentials(subject) {
    assert.equal(subject, SUBJECT);
    assert.equal(trace.at(-1), "transaction-commit");
    trace.push("auth0");
    return scenario === "partial"
      ? {
          deviceCredentials: "complete",
          sessions: "unavailable",
          status: "partial",
        }
      : {
          deviceCredentials: "complete",
          sessions: "complete",
          status: "complete",
        };
  },
  findAuth0UserByExactEmail: async () => undefined,
  getAuth0UserEmail: async () => undefined,
  listAuth0Users: async () => undefined,
};

const users = loadTypeScript("server/lib/admin/users.ts", {
  "~/lib/accountDeletion": { deleteFerryUserData: async () => undefined },
  "~/lib/admin/sessionRevocation": sessionRevocation,
  "~/lib/auth0Admin": auth0Admin,
  "~/lib/db": { db },
  "~/models/UserSettings": { UserSettings: {} },
});

const controller = loadTypeScript("server/controllers/api/admin/users.ts", {
  "./confirmation": {
    // stand in only for the separately covered owner confirmation boundary
    requireTypedConfirmation(options) {
      return (request, _response, next) => {
        assert.equal(options.action, "force-sign-out");
        assert.equal(options.getTarget(request), `user:${SUBJECT}`);
        trace.push("confirmation");
        next();
      };
    },
  },
  "~/lib/admin/users": users,
  express,
});

const httpApiPolicy = loadTypeScript("server/lib/httpApiPolicy.ts", {
  "./wsf/api": {
    // record the final response wrapping point
    getWsfStatus() {
      trace.push("status");
      return WSF_STATUS;
    },
  },
  cors: require("cors"),
  "express-rate-limit": require("express-rate-limit"),
  "shared/lib/sailingRecommendationResponse": {
    // paid-provider behavior is outside this route
    unavailableRecommendation() {
      throw new Error("unreachable recommendation helper");
    },
  },
});
const { httpCachePolicy } = loadTypeScript("server/lib/httpCachePolicy.ts", {});

// mount the actual controller service and ordinary API policies offline
function createApp() {
  const app = express();
  app.set("etag", "strong");
  app.use(express.json());
  app.use(httpCachePolicy);
  app.use("/api", httpApiPolicy.wrapApiResponse);
  app.use("/api/admin/users", controller.adminUsersRouter);
  app.use(httpApiPolicy.apiErrorHandler);
  return app;
}

// assert and emit one exact source response
function emit(name, response, expected, expectedTrace) {
  assert.equal(response.text, expected, name);
  assert.equal(response.headers["cache-control"], "no-store", name);
  assert.equal(response.headers["cdn-cache-control"], "no-store", name);
  assert.equal(response.headers["surrogate-control"], "no-store", name);
  assert.deepEqual(trace, expectedTrace, name);
  process.stdout.write(
    `ADMIN_FORCE_SIGN_OUT\t${name}\t${response.status}\t${expected}\t${trace.join(",")}\n`
  );
}

// compare complete partial and pre-provider failure results
async function main() {
  const app = createApp();
  const url = "/api/admin/users/auth0%7Ctarget/force-sign-out";
  const complete =
    '{"wsfStatus":{"coreReady":true,"offline":false,"warming":false},"body":{"applicationTokens":{"expiresAt":"2026-11-26T12:00:00.000Z","status":"complete"},"auth0":{"deviceCredentials":"complete","sessions":"complete","status":"complete"},"status":"complete"}}';
  const partial =
    '{"wsfStatus":{"coreReady":true,"offline":false,"warming":false},"body":{"applicationTokens":{"expiresAt":"2026-11-26T12:00:00.000Z","status":"complete"},"auth0":{"deviceCredentials":"complete","sessions":"unavailable","status":"partial"},"status":"partial"}}';
  const failure =
    '{"body":{"error":"internal_error"},"wsfStatus":{"coreReady":true,"offline":false,"warming":false}}';

  scenario = "complete";
  trace = [];
  const completed = await request(app).post(url).send({}).expect(200);
  emit("complete", completed, complete, [
    "confirmation",
    "transaction-begin",
    "application-lock",
    "application-revoke",
    "transaction-commit",
    "auth0",
    "status",
  ]);

  scenario = "partial";
  trace = [];
  const partiallyCompleted = await request(app).post(url).send({}).expect(200);
  emit("partial", partiallyCompleted, partial, [
    "confirmation",
    "transaction-begin",
    "application-lock",
    "application-revoke",
    "transaction-commit",
    "auth0",
    "status",
  ]);

  scenario = "application-failure";
  trace = [];
  const failed = await request(app).post(url).send({}).expect(500);
  assert.equal(failed.headers["x-robots-tag"], "noindex, noarchive");
  emit("application-failure", failed, failure, [
    "confirmation",
    "transaction-begin",
    "application-lock",
    "application-revoke",
    "transaction-rollback",
    "status",
  ]);
}

main().catch((error) => {
  process.stderr.write(`${error.stack}\n`);
  process.exitCode = 1;
});
