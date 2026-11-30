"use strict";

const assert = require("node:assert/strict");
const { readFileSync } = require("node:fs");
const path = require("node:path");
const { compileFunction } = require("node:vm");
const express = require("express");
const ts = require("typescript");

const root = path.resolve(__dirname, "../../..");

// evaluate one actual TypeScript source with explicit inert dependencies.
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
  benchmarkManifestFile: "manifest",
  benchmarkRoot: "benchmark-root",
  cameraOverridesFile: "overrides",
  captureRoot: "captures",
  recorderScript: "recorder",
};
const manifest = {
  frames: [
    {
      cameraId: "camera-fixture",
      contentType: "image/png",
      file: "frames/frame-fixture.png",
      frameId: "frame-fixture",
    },
  ],
};
const fsPromises = {
  // expose only the reviewed manifest and inert frame bytes.
  async readFile(file) {
    // select the inert manifest
    if (file === paths.benchmarkManifestFile) return JSON.stringify(manifest);
    // select its contained frame
    if (file === path.join(paths.benchmarkRoot, manifest.frames[0].file)) {
      return Buffer.from([137, 80, 78, 71]);
    }
    throw new Error(`unexpected fixture read: ${file}`);
  },
  async rename() {
    assert.fail("write route reached");
  },
  async writeFile() {
    assert.fail("write route reached");
  },
};

// retain the one POST handler without creating a listener.
function Router() {
  return {
    posts: new Map(),
    delete() {},
    get() {},
    post(route, handler) {
      this.posts.set(route, handler);
    },
    use() {},
  };
}

// return inert image and detector responses through the actual fetch boundary.
async function fetchImpl(url, init) {
  // return the trusted image
  if (url === "https://images.wsdot.wa.gov/fixture.jpg") {
    assert.equal(init.signal instanceof AbortSignal, true);
    return new Response(Uint8Array.from([1, 2, 3]), {
      status: 200,
      headers: { "Content-Type": "image/jpeg" },
    });
  }
  // return the local detector json
  if (url === "http://detector.invalid/detect") {
    assert.equal(init.method, "POST");
    assert.ok(init.body instanceof ArrayBuffer);
    assert.equal(typeof init.headers["X-Detection-Areas"], "string");
    return new Response(
      JSON.stringify({ detections: [], meta: { source: "fixture" } }),
      { status: 200, headers: { "Content-Type": "application/json" } }
    );
  }
  throw new Error(`unexpected fixture fetch: ${url}`);
}

const objects = {
  isObject(value) {
    return typeof value === "object" && value !== null;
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
    isCameraDetectionAreasConfig() {
      return false;
    },
  },
  "shared/lib/objects": objects,
  "~/lib/cameraDetectionCaptureRuns": {
    deleteCameraCaptureRun: async () => assert.fail("capture route reached"),
    importCameraCaptureRun: async () => assert.fail("capture route reached"),
    listCameraCaptureRuns: async () => assert.fail("capture route reached"),
    startCameraCaptureRun: async () => assert.fail("capture route reached"),
    stopCameraCaptureRun: async () => assert.fail("capture route reached"),
    validateCameraCaptureRunRequest: async () =>
      assert.fail("capture route reached"),
  },
  "~/lib/errors": { getErrorMessage: String },
  "~/lib/logger": { error() {} },
  express: { Router },
});
const router = controller.createCameraDetectionDebuggerRouter({
  detectorUrl: "http://detector.invalid/detect",
  fetchImpl,
  paths,
  rateLimiter: (_request, _response, next) => next(),
});
const policy = load("server/lib/httpApiPolicy.ts", {
  "./wsf/api": {
    getWsfStatus() {
      throw new Error("raw detector result sampled ferry status");
    },
  },
  cors: require("cors"),
  "express-rate-limit": require("express-rate-limit"),
  "shared/lib/sailingRecommendationResponse": {},
});
const { httpCachePolicy } = load("server/lib/httpCachePolicy.ts", {});
const app = express();
app.set("etag", "strong");

// execute the actual handler through the socketless policy boundary.
async function run(name, body) {
  const request = Object.create(app.request);
  const response = Object.create(app.response);
  const headers = new Map();
  const url = "/api/admin/camera-detection/detect-current-image";
  Object.assign(request, {
    app,
    body,
    connection: { encrypted: true },
    headers: { host: "ferry.invalid" },
    method: "POST",
    originalUrl: url,
    params: {},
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
  await router.posts.get("/detect-current-image")(request, response);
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

// exercise both image branches and two route-local failures.
async function main() {
  await run("url", {
    allowedAreas: [],
    excludedAreas: null,
    imageUrl: "https://images.wsdot.wa.gov/fixture.jpg",
  });
  await run("frame", { frameId: "frame-fixture" });
  await run("invalid-url", { imageUrl: "https://example.invalid/image.jpg" });
  await run("unknown-frame", { frameId: "missing" });
}

main().catch((error) => {
  console.error(error);
  process.exitCode = 1;
});
