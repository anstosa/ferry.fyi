"use strict";

const assert = require("node:assert/strict");
const { readFileSync } = require("node:fs");
const path = require("node:path");
const { compileFunction } = require("node:vm");
const express = require("express");
const ts = require("typescript");

const root = path.resolve(__dirname, "../../..");

// evaluate one actual TypeScript source with explicit inert dependencies
function load(relative, dependencies) {
  const filename = path.join(root, relative);
  const result = ts.transpileModule(readFileSync(filename, "utf8"), {
    compilerOptions: {
      esModuleInterop: true,
      module: ts.ModuleKind.CommonJS,
      target: ts.ScriptTarget.ES2022,
    },
    fileName: filename,
    reportDiagnostics: true,
  });
  assert.equal(result.diagnostics?.length ?? 0, 0);
  const module = { exports: {} };
  compileFunction(
    result.outputText,
    ["exports", "require", "module", "__filename", "__dirname"],
    { filename }
  )(
    module.exports,
    (name) => {
      assert.ok(Object.hasOwn(dependencies, name), `${relative}: ${name}`);
      return dependencies[name];
    },
    module,
    filename,
    path.dirname(filename)
  );
  return module.exports;
}

const summary = {
  cameraIds: ["9166"],
  createdAt: "2026-11-26T04:00:00.000Z",
  duplicateFrames: 1,
  failedFrames: 0,
  imageLimit: 10,
  importedFrames: 0,
  intervalSeconds: 5,
  logTail: "ready\n",
  roundsCompleted: 1,
  sessionId: "capture-fixture",
  status: "starting",
  storedBytes: 512,
  storedFrames: 2,
};

// record only the capture handlers without opening a listener
function Router() {
  return {
    deletes: new Map(),
    posts: new Map(),
    delete(route, handler) {
      this.deletes.set(route, handler);
    },
    get() {},
    post(route, handler) {
      this.posts.set(route, handler);
    },
    use() {},
  };
}

const savedConfig = load("server/lib/cameraDetectionCaptureRuns.ts", {
  "node:child_process": {},
  "node:fs": {},
  "node:fs/promises": {
    async readFile(file, encoding) {
      assert.equal(file, "annotations");
      assert.equal(encoding, "utf8");
      return JSON.stringify({
        cameras: {
          9166: { reviewed: true, detectionEnabled: true, allowedAreas: [{}] },
        },
      });
    },
  },
  "node:path": path,
  "shared/lib/objects": {
    isObject(value) {
      return typeof value === "object" && value !== null;
    },
  },
});

// Construct the source request that the actual validator normalizes.
function startBody(cameraIds) {
  return {
    sessionId: " CAPTURE-FIXTURE ",
    cameraIds,
    durationSeconds: 60,
    imageLimit: 10,
    intervalSeconds: 5,
  };
}

const capture = {
  async deleteCameraCaptureRun(_root, sessionId) {
    // select the inert captured error
    if (sessionId === "error") {
      throw new Error("Stop the capture run before deleting its files");
    }
  },
  async importCameraCaptureRun(_paths, sessionId) {
    // select the inert captured error
    if (sessionId === "error") {
      throw new Error("Stop the capture run before adding frames to labeling");
    }
    return 3;
  },
  async listCameraCaptureRuns() {
    assert.fail("capture list route reached");
  },
  async startCameraCaptureRun(request, _paths) {
    assert.deepEqual(request, {
      cameraIds: ["9166"],
      durationSeconds: 60,
      imageLimit: 10,
      intervalSeconds: 5,
      sessionId: "capture-fixture",
    });
    return summary;
  },
  async stopCameraCaptureRun(_root, sessionId) {
    // select the inert captured error
    if (sessionId === "error") {
      throw new Error("Capture run does not exist");
    }
  },
  validateCameraCaptureRunRequest: savedConfig.validateCameraCaptureRunRequest,
};

const controller = load("server/controllers/api/cameraDetectionDebugger.ts", {
  "express-rate-limit": {
    MINUTE: 60_000,
    rateLimit() {
      return (_request, _response, next) => next();
    },
  },
  "node:crypto": require("node:crypto"),
  "node:fs/promises": {
    async readFile() {
      assert.fail("repository read reached");
    },
    async rename() {
      assert.fail("repository rename reached");
    },
    async writeFile() {
      assert.fail("repository write reached");
    },
  },
  "node:path": path,
  "shared/lib/cameraDetectionConfig": {
    isCameraDetectionAreasConfig() {
      return false;
    },
  },
  "shared/lib/objects": {
    isObject(value) {
      return typeof value === "object" && value !== null;
    },
  },
  "~/lib/cameraDetectionCaptureRuns": capture,
  "~/lib/errors": { getErrorMessage: String },
  "~/lib/logger": { default: { error() {} } },
  express: { Router },
});

const paths = {
  annotationFile: "annotations",
  benchmarkLabelsFile: "labels",
  benchmarkManifestFile: "manifest",
  benchmarkRoot: "benchmark-root",
  cameraOverridesFile: "overrides",
  captureRoot: "captures",
  recorderScript: "recorder",
};
const router = controller.createCameraDetectionDebuggerRouter({
  paths,
  rateLimiter: (_request, _response, next) => next(),
});
const policy = load("server/lib/httpApiPolicy.ts", {
  "./wsf/api": {
    getWsfStatus() {
      assert.fail("raw capture response sampled ferry status");
    },
  },
  cors: require("cors"),
  "express-rate-limit": require("express-rate-limit"),
  "shared/lib/sailingRecommendationResponse": {
    unavailableRecommendation() {
      assert.fail("unrelated sailing helper reached");
    },
  },
});
const { httpCachePolicy } = load("server/lib/httpCachePolicy.ts", {});
const app = express();
app.set("etag", "strong");

// execute one actual capture handler through the socketless policy boundary
async function run(name, method, route, sessionId, body) {
  const request = Object.create(app.request);
  const response = Object.create(app.response);
  const headers = new Map();
  const url = `/api/admin/camera-detection${route}`;
  Object.assign(request, {
    app,
    body,
    connection: { encrypted: true },
    headers: { host: "ferry.invalid" },
    method,
    originalUrl: url,
    params: { sessionId },
    res: response,
    socket: { encrypted: true },
    url,
  });
  Object.defineProperty(request, "query", { value: {} });
  Object.defineProperty(response, "writableEnded", {
    value: false,
    writable: true,
  });
  Object.assign(response, {
    app,
    req: request,
    statusCode: 200,
    getHeader(key) {
      return headers.get(String(key).toLowerCase());
    },
    setHeader(key, value) {
      headers.set(String(key).toLowerCase(), value);
    },
    removeHeader(key) {
      headers.delete(String(key).toLowerCase());
    },
    end(chunk, encoding) {
      assert.equal(this.writableEnded, false);
      this.writableEnded = true;
      this.wire = Buffer.from(chunk ?? "", encoding);
    },
  });
  httpCachePolicy(request, response, () => undefined);
  policy.wrapApiResponse(request, response, () => undefined);
  const handler =
    method === "DELETE" ? router.deletes.get(route) : router.posts.get(route);
  await handler(request, response);
  assert.equal(response.writableEnded, true);
  console.log(
    [
      name,
      response.statusCode,
      ...[
        "content-length",
        "etag",
        "cache-control",
        "cdn-cache-control",
        "surrogate-control",
        "content-type",
        "x-robots-tag",
      ].map((key) => response.getHeader(key) ?? "-"),
      response.wire.toString("hex"),
    ].join("\t")
  );
}

// exercise every lifecycle route's normal and caught-error response
async function main() {
  await run(
    "start-success",
    "POST",
    "/capture-runs",
    undefined,
    startBody(["9166", "9166"])
  );
  await run("start-error", "POST", "/capture-runs", undefined, startBody([]));
  await run(
    "start-ineligible",
    "POST",
    "/capture-runs",
    undefined,
    startBody(["camera-fixture"])
  );
  await run(
    "stop-success",
    "POST",
    "/capture-runs/:sessionId/stop",
    "capture-fixture",
    null
  );
  await run(
    "stop-error",
    "POST",
    "/capture-runs/:sessionId/stop",
    "error",
    null
  );
  await run(
    "import-success",
    "POST",
    "/capture-runs/:sessionId/import",
    "capture-fixture",
    null
  );
  await run(
    "import-error",
    "POST",
    "/capture-runs/:sessionId/import",
    "error",
    null
  );
  await run(
    "delete-success",
    "DELETE",
    "/capture-runs/:sessionId",
    "capture-fixture",
    null
  );
  await run(
    "delete-error",
    "DELETE",
    "/capture-runs/:sessionId",
    "error",
    null
  );
}

main().catch((error) => {
  console.error(error);
  process.exitCode = 1;
});
