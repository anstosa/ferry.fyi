"use strict";

const assert = require("node:assert/strict");
const { readFileSync } = require("node:fs");
const path = require("node:path");
const { compileFunction } = require("node:vm");

const express = require("express");
const request = require("supertest");
const ts = require("typescript");

const HERE = path.dirname(
  require.resolve("./admin_operations_route_wire_actual_oracle.cjs")
);
const ROOT = path.resolve(HERE, "../../..");
const WSF_STATUS = { coreReady: true, offline: false, warming: false };
const STATE = {
  canRun: true,
  description: "fixture description",
  endedAt: "2026-11-25T01:02:03.000Z",
  error: null,
  leaseExpiresAt: "2026-11-25T01:17:03.000Z",
  lastRunAt: "2026-11-25T01:02:03.000Z",
  operation: "wsf-refresh",
  result: "fixture result",
  startedAt: "2026-11-25T01:01:03.000Z",
  status: "succeeded",
  trigger: "fixture trigger",
};

let scenario = "";
let trace = [];

// transpile one actual source module with reviewed inert dependencies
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
  // admit only the dependencies named by this bounded oracle
  function load(specifier) {
    // reject every unreviewed dependency
    if (!Object.hasOwn(dependencies, specifier)) {
      throw new Error(`unreviewed admin operation dependency: ${specifier}`);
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

const operationService = {
  // project one inert registry state or one ordinary storage failure
  async getAdminOperationStates() {
    trace.push("states");
    // select only the explicit failure observation
    if (scenario === "get-failure") {
      throw new Error("private fixture failure");
    }
    return [STATE];
  },
  // preserve the controller's current allowlist decision
  isAdminOperationName(operation) {
    trace.push("name");
    return operation === "wsf-refresh";
  },
  // retain the ordinary non-destructive route action
  isDestructiveAdminOperation(operation) {
    assert.equal(operation, "wsf-refresh");
    trace.push("destructive");
    return false;
  },
  // return one inert run result without invoking any registered operation
  async runAdminOperation(operation) {
    assert.equal(operation, "wsf-refresh");
    trace.push("run");
    return { operation: STATE, started: scenario === "post-started" };
  },
};

const confirmation = {
  // stand in only for the already-covered owner confirmation middleware
  requireTypedConfirmation(options) {
    assert.equal(options.action, "run-operation");
    assert.equal(options.getTarget(), "operation:wsf-refresh");
    return (_request, _response, next) => {
      trace.push("confirm");
      next();
    };
  },
};

const controller = loadTypeScript(
  "server/controllers/api/admin/operations.ts",
  {
    "./confirmation": confirmation,
    "~/lib/admin/operations": operationService,
    express,
  }
);
const httpApiPolicy = loadTypeScript("server/lib/httpApiPolicy.ts", {
  "./wsf/api": {
    // record the exact final wrapper sampling point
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

// mount the actual controller and ordinary API policies offline
function createApp() {
  const app = express();
  app.set("etag", "strong");
  app.use(httpCachePolicy);
  app.use("/api", httpApiPolicy.wrapApiResponse);
  app.use("/api/admin/operations", controller.adminOperationsRouter);
  app.use(httpApiPolicy.apiErrorHandler);
  return app;
}

// emit one stable source observation after exact assertions
function emit(name, response, expected, expectedTrace) {
  assert.equal(response.text ?? "", expected, name);
  assert.equal(response.headers["cache-control"], "no-store", name);
  assert.equal(response.headers["cdn-cache-control"], "no-store", name);
  assert.equal(response.headers["surrogate-control"], "no-store", name);
  assert.deepEqual(trace, expectedTrace, name);
  process.stdout.write(
    `ADMIN_OPERATIONS_ROUTE\t${name}\t${response.status}\t${expected}\t${trace.join(",")}\n`
  );
}

// compare actual GET HEAD POST and shared-error serialization
async function main() {
  const app = createApp();
  const state = JSON.stringify(STATE);
  const list = `{"wsfStatus":{"coreReady":true,"offline":false,"warming":false},"body":{"operations":[${state}]}}`;
  const started = `{"wsfStatus":{"coreReady":true,"offline":false,"warming":false},"body":{"operation":${state},"started":true}}`;
  const conflict = `{"wsfStatus":{"coreReady":true,"offline":false,"warming":false},"body":{"operation":${state},"started":false}}`;
  const unknown =
    '{"wsfStatus":{"coreReady":true,"offline":false,"warming":false},"body":{"error":"Unknown admin operation"}}';
  const failure =
    '{"body":{"error":"internal_error"},"wsfStatus":{"coreReady":true,"offline":false,"warming":false}}';

  scenario = "get";
  trace = [];
  const get = await request(app).get("/api/admin/operations/").expect(200);
  emit("get", get, list, ["states", "status"]);

  scenario = "head";
  trace = [];
  const head = await request(app).head("/api/admin/operations/").expect(200);
  assert.equal(head.text ?? "", "", "head");
  assert.equal(Number(head.headers["content-length"]), Buffer.byteLength(list));
  assert.deepEqual(trace, ["states", "status"], "head");
  process.stdout.write(
    `ADMIN_OPERATIONS_ROUTE\thead\t200\t${Buffer.byteLength(list)}\t${trace.join(",")}\n`
  );

  scenario = "post-started";
  trace = [];
  const postStarted = await request(app)
    .post("/api/admin/operations/wsf-refresh/run")
    .expect(200);
  emit("post-started", postStarted, started, [
    "name",
    "destructive",
    "confirm",
    "name",
    "run",
    "status",
  ]);

  scenario = "post-conflict";
  trace = [];
  const postConflict = await request(app)
    .post("/api/admin/operations/wsf-refresh/run")
    .expect(409);
  assert.equal(
    postConflict.headers["x-robots-tag"],
    "noindex, noarchive",
    "post-conflict"
  );
  emit("post-conflict", postConflict, conflict, [
    "name",
    "destructive",
    "confirm",
    "name",
    "run",
    "status",
  ]);

  scenario = "post-unknown";
  trace = [];
  const postUnknown = await request(app)
    .post("/api/admin/operations/not-a-real-operation/run")
    .expect(404);
  assert.equal(
    postUnknown.headers["x-robots-tag"],
    "noindex, noarchive",
    "post-unknown"
  );
  emit("post-unknown", postUnknown, unknown, ["name", "status"]);

  scenario = "get-failure";
  trace = [];
  const getFailure = await request(app)
    .get("/api/admin/operations/")
    .expect(500);
  assert.equal(
    getFailure.headers["x-robots-tag"],
    "noindex, noarchive",
    "get-failure"
  );
  emit("get-failure", getFailure, failure, ["states", "status"]);
}

main().catch((error) => {
  process.stderr.write(`${error.stack}\n`);
  process.exitCode = 1;
});
