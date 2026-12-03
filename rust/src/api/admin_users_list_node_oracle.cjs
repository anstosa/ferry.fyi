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
  require.resolve("./admin_users_list_node_oracle.cjs")
);
const REPOSITORY_ROOT = path.resolve(HERE, "../../..");
const WSF_STATUS = { coreReady: true, offline: false, warming: false };
const HUGE_RADIX_PAGE = `0x1${"0".repeat(40)}`;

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
      throw new Error(`unreviewed admin users oracle dependency: ${specifier}`);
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

const adminAuthorization = loadTypeScript(
  "server/controllers/api/admin/authorization.ts",
  {
    "~/lib/auth0Admin": {
      async getAuth0UserInfo(token) {
        assert.equal(token, "validated-token");
        trace.push("owner");
        // preserve unavailable user-info retries
        if (activeCase.owner === "unavailable") {
          throw new Error("private user-info detail");
        }
        return {
          email:
            activeCase.owner === "owner"
              ? "ANSTOSA@GMAIL.COM"
              : "other@example.com",
          subject: `auth0|${activeCase.name}`,
        };
      },
      async getAuth0UserEmail(subject) {
        assert.equal(subject, `auth0|${activeCase.name}`);
        trace.push("email");
        throw new Error("private management detail");
      },
    },
  }
);

const users = {
  async listFerryUsers({ page, query }) {
    const pageLabel = activeCase.page === "huge" ? "huge" : String(page);
    // prove exact rounding above the u128 range
    if (activeCase.page === "huge") {
      assert.equal(page, Number(HUGE_RADIX_PAGE));
    }
    trace.push(`list:${pageLabel}:${query === undefined ? "-" : query}`);
    // expose one private directory provider failure
    if (activeCase.provider === "error") {
      throw new Error("private Auth0 directory detail");
    }
    assert.equal(activeCase.provider, "ok");
    return {
      items: [
        { email: "person@example.com", subject: "auth0|person" },
        { subject: "auth0|private" },
      ],
      page,
      pageSize: 25,
      total: 2,
    };
  },
  lookupFerryUserSupportProfile() {
    throw new Error("support lookup called by directory oracle");
  },
  deleteFerryUserData() {
    throw new Error("delete called by directory oracle");
  },
  forceSignOutFerryUser() {
    throw new Error("sign-out called by directory oracle");
  },
};

const usersController = loadTypeScript(
  "server/controllers/api/admin/users.ts",
  {
    "./confirmation": {
      requireTypedConfirmation() {
        return (_request, _response, next) => next();
      },
    },
    "~/lib/admin/users": users,
    express,
  }
);
const httpApiPolicy = loadTypeScript("server/lib/httpApiPolicy.ts", {
  "./wsf/api": { getWsfStatus: () => WSF_STATUS },
  cors: require("cors"),
  "express-rate-limit": require("express-rate-limit"),
  "shared/lib/sailingRecommendationResponse": {
    unavailableRecommendation() {
      throw new Error("recommendation helper called by directory oracle");
    },
  },
});
const { httpCachePolicy } = loadTypeScript("server/lib/httpCachePolicy.ts", {});

// publish one already JWT-validated synthetic identity
function requireFixtureAuth(request, _response, next) {
  request.auth = {
    payload: { sub: `auth0|${activeCase.name}` },
    token: "validated-token",
  };
  next();
}

// preserve the parent admin router's no-store middleware
function preventAdminCaching(_request, response, next) {
  response.set("Cache-Control", "no-store");
  next();
}

// build the actual owner gate and user directory route below WSF wrapping
function createApp() {
  const app = express();
  app.set("etag", "strong");
  app.use(express.json());
  app.use(httpCachePolicy);
  app.use("/api", httpApiPolicy.wrapApiResponse);
  app.use(
    "/api/admin/users",
    requireFixtureAuth,
    preventAdminCaching,
    adminAuthorization.requireOwnerAdmin,
    usersController.adminUsersRouter
  );
  app.use(httpApiPolicy.apiErrorHandler);
  return app;
}

// parse the cross-language fixture without widening its schema
function readCases() {
  const lines = readFileSync(
    path.join(HERE, "admin_users_list_cases.tsv"),
    "utf8"
  )
    .trimEnd()
    .split("\n");
  const header = lines.shift();
  assert.equal(
    header,
    "case\towner\tpage\tquery\tprovider\tstatus\tx_robots_tag\ttrace\texpected"
  );
  // bind every declared fixture column
  return lines.map((line) => {
    const fields = line.split("\t");
    assert.equal(fields.length, 9);
    const [
      name,
      owner,
      page,
      query,
      provider,
      status,
      xRobotsTag,
      expectedTrace,
      expected,
    ] = fields;
    return {
      expected,
      expectedTrace,
      name,
      owner,
      page,
      provider,
      query,
      status: Number(status),
      xRobotsTag,
    };
  });
}

// encode one exact Express query shape
function requestPath(scenario) {
  const parameters = [];
  // preserve an empty page string
  if (scenario.page === "empty") parameters.push("page=");
  // preserve one decimal page string
  if (scenario.page === "2") parameters.push("page=2");
  // preserve one hexadecimal page string
  if (scenario.page === "hex") parameters.push("page=0x10");
  // preserve one exponent page string
  if (scenario.page === "exponent") parameters.push("page=1e2");
  // preserve one radix integer far above u128
  if (scenario.page === "huge") parameters.push(`page=${HUGE_RADIX_PAGE}`);
  // preserve one non-ecmascript whitespace prefix
  if (scenario.page === "excluded") {
    parameters.push(`page=${encodeURIComponent("\u0085" + "1")}`);
  }
  // preserve one repeated page array
  if (scenario.page === "array") parameters.push("page=1&page=2");
  // preserve one negative page
  if (scenario.page === "negative") parameters.push("page=-1");
  // preserve one fractional page
  if (scenario.page === "fraction") parameters.push("page=1.5");
  // preserve one infinite page
  if (scenario.page === "infinity") parameters.push("page=Infinity");
  // preserve an empty search string
  if (scenario.query === "empty") parameters.push("query=");
  // preserve one ordinary search string
  if (scenario.query === "person") parameters.push("query=person");
  // preserve one overlong ascii search string
  if (scenario.query === "long") parameters.push(`query=${"a".repeat(101)}`);
  // preserve one overlong utf16 search string
  if (scenario.query === "emoji") {
    parameters.push(`query=${encodeURIComponent("😀".repeat(51))}`);
  }
  // preserve one nonstring parsed query
  if (scenario.query === "object") parameters.push("query[nested]=value");
  return `/api/admin/users${parameters.length ? `?${parameters.join("&")}` : ""}`;
}

// return one privacy-minimized directory fixture
function directory(page) {
  return {
    items: [
      { email: "person@example.com", subject: "auth0|person" },
      { subject: "auth0|private" },
    ],
    page,
    pageSize: 25,
    total: 2,
  };
}

// project a fixture page through the actual JavaScript Number result
function expectedPage(value) {
  return value === "huge" ? Number(HUGE_RADIX_PAGE) : Number(value);
}

// compare the actual owner/controller closure with every fixture row
async function main() {
  const app = createApp();
  const cases = readCases();
  // execute one isolated owner directory request per case
  for (const scenario of cases) {
    activeCase = scenario;
    trace = [];
    adminAuthorization.clearOwnerAdminVerificationCache();
    const response = await request(app)
      .get(requestPath(scenario))
      .expect(scenario.status);
    const body = scenario.expected.startsWith("directory:")
      ? directory(expectedPage(scenario.expected.slice("directory:".length)))
      : { error: scenario.expected };
    const envelope =
      scenario.expected === "internal_error"
        ? { body, wsfStatus: WSF_STATUS }
        : { wsfStatus: WSF_STATUS, body };
    assert.deepEqual(response.body, envelope, scenario.name);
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
    assert.equal(trace.join(","), scenario.expectedTrace, scenario.name);
  }
  process.stdout.write(`node admin-users-list parity: ${cases.length} cases\n`);
}

// surface the exact oracle failure
main().catch((error) => {
  process.stderr.write(`${error.stack}\n`);
  process.exitCode = 1;
});
