"use strict";

const assert = require("node:assert/strict");
const fs = require("node:fs");
const path = require("node:path");
const { compileFunction } = require("node:vm");

const express = require("express");
const request = require("supertest");
const ts = require("typescript");

const ROOT = path.resolve(__dirname, "../../..");
const OWNER_SUBJECT = "auth0|owner";
const ROUTE_SUBJECT = "auth0|target";
const WSF_STATUS = { coreReady: true, offline: false, warming: false };

let activeCase;
let trace = [];

// Transpile one exact current source module with a closed dependency graph.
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
  // Fail on source syntax drift rather than weakening the graph.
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
  // Reject every import outside the reviewed source closure.
  function load(specifier) {
    if (!Object.hasOwn(dependencies, specifier)) {
      throw new Error(
        `unreviewed admin user-data delete dependency: ${specifier}`
      );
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

const adminContract = loadTypeScript("shared/contracts/admin.ts", {});
const objectHelpers = {
  // Match the source object guard for JSON request bodies.
  isObject(input) {
    return typeof input === "object" && input !== null;
  },
  // Remove only the verified phrase without mutating the parsed body.
  omit(input, key) {
    const { [key]: _removed, ...result } = input;
    return result;
  },
};
const confirmation = loadTypeScript(
  "server/controllers/api/admin/confirmation.ts",
  {
    crypto: require("node:crypto"),
    express,
    "shared/contracts/admin": adminContract,
    "shared/lib/objects": objectHelpers,
  }
);

const authorization = loadTypeScript(
  "server/controllers/api/admin/authorization.ts",
  {
    "~/lib/auth0Admin": {
      // Return the exact selected owner identity or source failure.
      async getAuth0UserInfo(accessToken) {
        assert.equal(accessToken, "owner-token");
        if (activeCase.identity === "identity-unavailable") {
          throw new Error("private user-info failure");
        }
        return {
          email:
            activeCase.identity === "non-owner"
              ? "not-owner@example.com"
              : "anstosa@gmail.com",
          subject: OWNER_SUBJECT,
        };
      },
      // Preserve only the unavailable compatibility lookup.
      async getAuth0UserEmail(subject) {
        assert.equal(subject, OWNER_SUBJECT);
        if (activeCase.identity === "identity-unavailable") {
          throw new Error("private management failure");
        }
        return "anstosa@gmail.com";
      },
    },
    express,
  }
);

const users = loadTypeScript("server/controllers/api/admin/users.ts", {
  "./confirmation": confirmation,
  "~/lib/admin/users": {
    // Record only the route parameter delivered by the actual handler.
    async deleteFerryUserData(subject) {
      trace.push(`delete:${subject}`);
      if (activeCase.name === "sql-error") {
        throw new Error("private database detail");
      }
      return { auth0Identity: "retained", status: "complete" };
    },
    async forceSignOutFerryUser() {
      throw new Error("force sign-out reached by DELETE oracle");
    },
    async listFerryUsers() {
      throw new Error("list reached by DELETE oracle");
    },
    async lookupFerryUserSupportProfile() {
      throw new Error("lookup reached by DELETE oracle");
    },
  },
  express,
});

const httpApiPolicy = loadTypeScript("server/lib/httpApiPolicy.ts", {
  "./wsf/api": { getWsfStatus: () => WSF_STATUS },
  cors: require("cors"),
  "express-rate-limit": require("express-rate-limit"),
  "shared/lib/sailingRecommendationResponse": {
    // Reject any unrelated helper branch.
    unavailableRecommendation() {
      throw new Error("sailing helper reached by admin delete oracle");
    },
  },
});

const { httpCachePolicy } = loadTypeScript("server/lib/httpCachePolicy.ts", {});

// Mount the actual cache, wrapper, owner, confirmation, route, and error order.
function createApp() {
  authorization.clearOwnerAdminVerificationCache();
  const app = express();
  app.set("etag", "strong");
  app.use(express.json());
  app.use(httpCachePolicy);
  app.use("/api", httpApiPolicy.wrapApiResponse);
  app.use((requestValue, _response, next) => {
    requestValue.auth = {
      payload: { sub: OWNER_SUBJECT },
      token: "owner-token",
    };
    next();
  });
  app.use(
    "/api/admin/users",
    authorization.requireOwnerAdmin,
    users.adminUsersRouter
  );
  app.use("/api", httpApiPolicy.apiErrorHandler);
  return app;
}

// Classify response ownership from exact API-envelope key order.
function responseProjection(response) {
  const keys = Object.keys(response.body);
  const envelope = keys[0] === "wsfStatus" ? "route" : "error-handler";
  assert.deepEqual(
    keys,
    envelope === "route" ? ["wsfStatus", "body"] : ["body", "wsfStatus"]
  );
  assert.deepEqual(response.body.wsfStatus, WSF_STATUS);
  const body = response.body.body;
  return {
    body:
      typeof body.error === "string"
        ? body.error
        : `${body.auth0Identity}:${body.status}`,
    envelope,
  };
}

// Emit one deterministic row from the installed Express response.
function emit(response, scenario) {
  const projection = responseProjection(response);
  const values = [
    "ADMIN_USER_DATA_DELETE",
    scenario.name,
    String(response.status),
    response.headers["cache-control"] ?? "-",
    response.headers["cdn-cache-control"] ?? "-",
    response.headers["surrogate-control"] ?? "-",
    response.headers["content-type"] ?? "-",
    response.headers["x-robots-tag"] ?? "-",
    projection.envelope,
    projection.body,
    trace.length === 0 ? "-" : trace.join(","),
  ];
  // capture the actual sender bytes only for normal success and storage failure
  if (scenario.name === "success" || scenario.name === "sql-error") {
    values.push(
      response.headers["content-length"],
      response.headers["etag"],
      Buffer.from(response.text).toString("hex")
    );
  }
  process.stdout.write(`${values.join("\t")}\n`);
}

// Construct the exact route-owned confirmation payload.
function confirmedBody(extra = {}) {
  const target = `user:${ROUTE_SUBJECT}`;
  return {
    action: "delete-user-data",
    target,
    confirmation: `CONFIRM delete-user-data ${target}`,
    ...extra,
  };
}

// Execute every owner, confirmation, service, and shared-handler branch.
async function main() {
  const cases = [
    {
      body: confirmedBody(),
      identity: "non-owner",
      name: "non-owner",
      status: 403,
    },
    {
      body: confirmedBody(),
      identity: "identity-unavailable",
      name: "identity-unavailable",
      status: 503,
    },
    {
      body: (() => {
        const value = confirmedBody();
        delete value.confirmation;
        return value;
      })(),
      identity: "owner",
      name: "missing-confirmation",
      status: 400,
    },
    {
      body: confirmedBody({ action: "force-sign-out" }),
      identity: "owner",
      name: "wrong-action",
      status: 400,
    },
    {
      body: confirmedBody({
        confirmation: "CONFIRM delete-user-data user:auth0|attacker",
        target: "user:auth0|attacker",
      }),
      identity: "owner",
      name: "wrong-target",
      status: 400,
    },
    {
      body: confirmedBody({
        confirmation: "CONFIRM delete-user-data user:auth0|attacker",
      }),
      identity: "owner",
      name: "wrong-phrase",
      status: 400,
    },
    {
      body: confirmedBody(),
      identity: "owner",
      name: "success",
      status: 200,
    },
    {
      body: confirmedBody({ subject: "auth0|attacker" }),
      identity: "owner",
      name: "malicious-body-subject",
      status: 200,
    },
    {
      body: confirmedBody(),
      identity: "owner",
      name: "sql-error",
      status: 500,
    },
  ];
  // Keep owner cache, request body, and effect trace isolated per case.
  for (const scenario of cases) {
    activeCase = scenario;
    trace = [];
    const response = await request(createApp())
      .delete(`/api/admin/users/${encodeURIComponent(ROUTE_SUBJECT)}`)
      .send(scenario.body)
      .expect(scenario.status);
    emit(response, scenario);
  }
}

// Surface exact actual-source failures.
main().catch((error) => {
  process.stderr.write(`${error.stack}\n`);
  process.exitCode = 1;
});
