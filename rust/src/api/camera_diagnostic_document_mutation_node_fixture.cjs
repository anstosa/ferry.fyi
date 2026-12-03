"use strict";

const assert = require("node:assert/strict");
const { readFileSync } = require("node:fs");
const path = require("node:path");
const { compileFunction } = require("node:vm");
const express = require("express");
const ts = require("typescript");

const root = path.resolve(__dirname, "../../..");
const fixedNow = "2026-11-26T04:00:00.000Z";

// evaluate one actual TypeScript source file with explicit inert bindings.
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

const objects = {
  isObject(value) {
    return typeof value === "object" && value !== null;
  },
};
const config = load("shared/lib/cameraDetectionConfig.ts", {
  "shared/lib/objects": objects,
});

// retain actual request property order for exact structuredClone and JSON.stringify evidence.
const annotations = {
  cameraIds: ["camera-one"],
  cameras: {
    "camera-one": {
      allowedAreas: [
        {
          id: "queue-one",
          label: "Queue one",
          polygon: [
            [0, 0],
            [1, 0],
            [1, 1],
          ],
          type: "queue_lane",
        },
      ],
      detectionEnabled: true,
      displayName: "Test camera",
      excludedAreaNotes: [],
      excludedAreas: [],
      frameSize: { height: 100, width: 100 },
      imageUrl: "https://images.wsdot.wa.gov/test.jpg",
      requiresDaylightReview: false,
      reviewed: true,
      terminal: "Test terminal",
      terminalId: "terminal-one",
      title: "Test camera",
    },
  },
  coordinateSpace: "normalized-image",
  origin: "top-left",
  pointFormat: ["x", "y"],
  reviewedCameraIds: ["camera-one"],
  schemaVersion: 2,
  status: "manual-partial-review",
  source: { review: "preserve" },
};
const manifest = {
  frames: [
    {
      cameraId: "camera-one",
      contentType: "image/jpeg",
      file: "control-one.jpg",
      frameId: "control-one",
    },
  ],
};
const paths = {
  annotationFile: "annotations",
  benchmarkLabelsFile: "labels",
  benchmarkManifestFile: "manifest",
  benchmarkRoot: "benchmark-root",
  cameraOverridesFile: "overrides",
  captureRoot: "captures",
  recorderScript: "recorder",
};
let pendingWrite;
let saved;
const fsPromises = {
  // return only reviewed in-memory validation documents.
  async readFile(file) {
    // retain the canonical annotation read
    if (file === paths.annotationFile) return JSON.stringify(annotations);
    // retain the canonical manifest read
    if (file === paths.benchmarkManifestFile) return JSON.stringify(manifest);
    throw new Error(`unexpected fixture read: ${file}`);
  },
  // capture atomic-write bytes without allocating physical storage.
  async writeFile(file, bytes) {
    assert.match(file, /\.tmp$/);
    pendingWrite = { bytes: Buffer.from(bytes), file };
  },
  // commit only the held write to the configured inert target.
  async rename(from, to) {
    assert.equal(from, pendingWrite.file);
    assert.ok([paths.annotationFile, paths.benchmarkLabelsFile].includes(to));
    saved = { bytes: pendingWrite.bytes, target: to };
  },
};

// record only the route handlers used by this parity fixture.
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
  "shared/lib/cameraDetectionConfig": config,
  "shared/lib/objects": objects,
  "~/lib/cameraDetectionCaptureRuns": {
    deleteCameraCaptureRun: async () => assert.fail("delete route reached"),
    importCameraCaptureRun: async () => assert.fail("import route reached"),
    listCameraCaptureRuns: async () => assert.fail("list route reached"),
    startCameraCaptureRun: async () => assert.fail("capture route reached"),
    stopCameraCaptureRun: async () => assert.fail("stop route reached"),
    validateCameraCaptureRunRequest: async () =>
      assert.fail("capture validation reached"),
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
      throw new Error("raw debugger result sampled ferry status");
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

// execute one actual handler through the socketless policy boundary.
async function run(name, route, body) {
  pendingWrite = undefined;
  saved = undefined;
  const request = Object.create(app.request);
  const response = Object.create(app.response);
  const headers = new Map();
  const url = `/api/admin/camera-detection${route}`;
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
      this.wire = Buffer.from(chunk ?? "", encoding);
    },
  });
  httpCachePolicy(request, response, () => undefined);
  policy.wrapApiResponse(request, response, () => undefined);
  await router.posts.get(route)(request, response);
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
      saved?.bytes.toString("hex") ?? "-",
    ].join("\t")
  );
}

// freeze only the source's post-validation timestamp.
const NativeDate = Date;
global.Date = class FixedDate extends NativeDate {
  // preserve explicitly constructed dates while fixing the zero-argument clock.
  constructor(...values) {
    super(...(values.length === 0 ? [fixedNow] : values));
  }
};

// exercise both decorations and both first validation failures.
async function main() {
  await run(
    "annotations-valid",
    "/save-annotations",
    structuredClone(annotations)
  );
  const invalidAnnotations = structuredClone(annotations);
  invalidAnnotations.cameras["camera-one"].allowedAreas[0].polygon[0] = [2, 0];
  await run("annotations-invalid", "/save-annotations", invalidAnnotations);
  const labels = {
    frames: {
      "control-one": {
        areaStates: { "queue-one": "empty" },
        cameraId: "camera-one",
        notes: "negative control",
      },
    },
  };
  await run("labels-valid", "/save-benchmark-labels", labels);
  const invalidLabels = structuredClone(labels);
  invalidLabels.frames["control-one"].areaStates["queue-one"] = "busy";
  await run("labels-invalid", "/save-benchmark-labels", invalidLabels);
}

main().catch((error) => {
  console.error(error);
  process.exitCode = 1;
});
