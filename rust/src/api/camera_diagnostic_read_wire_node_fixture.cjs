"use strict";

const assert = require("node:assert/strict");
const { readFileSync } = require("node:fs");
const path = require("node:path");
const { compileFunction } = require("node:vm");
const express = require("express");
const ts = require("typescript");

const root = path.resolve(__dirname, "../../..");
const files = {
  annotations: Buffer.from('{ "schemaVersion": 2 }\n'),
  benchmark: Buffer.from(
    '{\n  "frames": [{"cameraId":"9166","contentType":"image/jpeg","file":"frames/frame-1.jpg","frameId":"frame-1"}]\n}\n'
  ),
  frame: Buffer.from([0xff, 0xd8, 0xff, 0xd9]),
  labels: Buffer.from('{"frames":{"frame-1":{"notes":"ordinary"}}}\n'),
  overrides: Buffer.from('{\n  "9166": {"orderFromTerminal": 2}\n}\n'),
};
const captureRuns = [
  {
    cameraIds: ["9166"],
    createdAt: "2026-11-25T20:00:00.000Z",
    duplicateFrames: 1,
    failedFrames: 0,
    imageLimit: 10,
    importedFrames: 2,
    intervalSeconds: 30,
    logTail: "complete\n",
    roundsCompleted: 3,
    sessionId: "fixture-run",
    status: "completed",
    storedBytes: 4096,
    storedFrames: 8,
  },
];

// record debugger route handlers without constructing a listener.
function Router() {
  return {
    gets: new Map(),
    get(route, handler) {
      this.gets.set(route, handler);
    },
    use() {},
    post() {},
    delete() {},
  };
}

// evaluate one exact TypeScript source file with explicit inert bindings.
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

const paths = {
  annotationFile: "annotations",
  benchmarkLabelsFile: "labels",
  benchmarkManifestFile: "benchmark",
  benchmarkRoot: "benchmark-root",
  cameraOverridesFile: "overrides",
  captureRoot: "captures",
  recorderScript: "recorder",
};
const fsPromises = {
  // return only reviewed inert fixture bytes.
  async readFile(file) {
    if (file === paths.annotationFile) return files.annotations;
    if (file === paths.cameraOverridesFile) return files.overrides;
    if (file === paths.benchmarkManifestFile) return files.benchmark;
    if (file === paths.benchmarkLabelsFile) return files.labels;
    if (file === path.join(paths.benchmarkRoot, "frames/frame-1.jpg")) {
      return files.frame;
    }
    throw new Error(`unexpected fixture read: ${file}`);
  },
  async rename() {
    throw new Error("write route reached");
  },
  async writeFile() {
    throw new Error("write route reached");
  },
};
const controller = load("server/controllers/api/cameraDetectionDebugger.ts", {
  "express-rate-limit": {
    MINUTE: 60_000,
    rateLimit() {
      return (_request, _response, next) => next();
    },
  },
  "node:crypto": require("node:crypto"),
  "node:fs/promises": fsPromises,
  "node:path": path,
  "shared/lib/cameraDetectionConfig": {
    isCameraDetectionAreasConfig: () => true,
  },
  "shared/lib/objects": {
    isObject: (value) => value !== null && typeof value === "object",
  },
  "~/lib/cameraDetectionCaptureRuns": {
    deleteCameraCaptureRun: async () => {
      throw new Error("delete route reached");
    },
    importCameraCaptureRun: async () => {
      throw new Error("import route reached");
    },
    listCameraCaptureRuns: async () => captureRuns,
    startCameraCaptureRun: async () => {
      throw new Error("start route reached");
    },
    stopCameraCaptureRun: async () => {
      throw new Error("stop route reached");
    },
    validateCameraCaptureRunRequest: async () => {
      throw new Error("validation route reached");
    },
  },
  "~/lib/errors": { getErrorMessage: String },
  "~/lib/logger": { default: { error() {} } },
  express: { Router },
});
const router = controller.createCameraDetectionDebuggerRouter({
  paths,
  rateLimiter: (_request, _response, next) => next(),
});
const policy = load("server/lib/httpApiPolicy.ts", {
  "./wsf/api": {
    getWsfStatus() {
      throw new Error("raw debugger success sampled ferry status");
    },
  },
  cors: require("cors"),
  "express-rate-limit": require("express-rate-limit"),
  "shared/lib/sailingRecommendationResponse": {
    unavailableRecommendation() {
      throw new Error("unrelated sailing helper");
    },
  },
});
const { httpCachePolicy } = load("server/lib/httpCachePolicy.ts", {});
const app = express();
app.set("etag", "strong");

// capture one raw controller response through a socketless transport.
async function run(name, method, route, params = {}) {
  const request = Object.create(app.request);
  const response = Object.create(app.response);
  const headers = new Map();
  const url = `/api/${name.startsWith("admin") ? "admin" : "debug"}/camera-detection${route}`;
  Object.assign(request, {
    app,
    connection: { encrypted: true },
    headers: { host: "ferry.invalid" },
    method,
    originalUrl: url,
    params,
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
      return headers.get(key.toLowerCase());
    },
    setHeader(key, value) {
      headers.set(key.toLowerCase(), value);
    },
    removeHeader(key) {
      headers.delete(key.toLowerCase());
    },
    end(chunk, encoding) {
      assert.equal(this.writableEnded, false);
      this.writableEnded = true;
      // native ServerResponse suppresses representation bytes for HEAD.
      this.wire = Buffer.from(
        method === "HEAD" || chunk === undefined ? "" : chunk,
        encoding
      );
    },
  });
  httpCachePolicy(request, response, () => undefined);
  policy.wrapApiResponse(request, response, () => undefined);
  await router.gets.get(route)(request, response);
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

// exercise every read type plus the owner mount and its implicit HEAD.
async function main() {
  await run("public-annotations", "GET", "/camera-detection-areas.json");
  await run("public-overrides", "GET", "/camera-display-overrides.json");
  await run("public-benchmark", "GET", "/camera-benchmark.json");
  await run("public-labels", "GET", "/camera-benchmark-labels.json");
  await run("public-captures", "GET", "/capture-runs");
  await run("public-frame", "GET", "/camera-benchmark-frame/:filename", {
    filename: "frame-1.jpg",
  });
  await run("admin-benchmark", "GET", "/camera-benchmark.json");
  await run("admin-frame-head", "HEAD", "/camera-benchmark-frame/:filename", {
    filename: "frame-1.jpg",
  });
}

main().catch((error) => {
  console.error(error);
  process.exitCode = 1;
});
