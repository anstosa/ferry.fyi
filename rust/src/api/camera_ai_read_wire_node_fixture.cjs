"use strict";

const assert = require("node:assert/strict");
const { readFileSync } = require("node:fs");
const path = require("node:path");
const { compileFunction } = require("node:vm");
const express = require("express");
const ts = require("typescript");

const root = path.resolve(__dirname, "../../..");

// evaluate one exact TypeScript source with explicit inert dependencies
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
  compileFunction(result.outputText, ["exports", "require", "module"], {
    filename,
  })(
    module.exports,
    (name) => {
      assert.ok(Object.hasOwn(dependencies, name), `${relative}: ${name}`);
      return dependencies[name];
    },
    module
  );
  return module.exports;
}

class DiagnosticStoreError extends Error {
  constructor(status, message) {
    super(message);
    this.status = status;
  }
}

class OpenaiCameraPreparationError extends Error {}

// retain every registered middleware and GET handler without a listener
function Router() {
  return {
    gets: new Map(),
    uses: [],
    // retain middleware registration order
    use(handler) {
      this.uses.push(handler);
    },
    // retain one exact GET handler per route template
    get(route, handler) {
      this.gets.set(route, handler);
    },
    // ignore mutation registrations in this read-only fixture
    post() {},
  };
}

const controller = load("server/controllers/api/admin/cameraDetectionAi.ts", {
  express: { Router },
  "shared/lib/objects": {
    isObject: (value) => value !== null && typeof value === "object",
  },
  "~/lib/openaiCameraDiagnostics": {
    createOpenaiCameraCropPreview() {
      throw new Error("mutation route reached");
    },
  },
  "~/lib/openaiCameraDiagnosticStore": { DiagnosticStoreError },
  "~/lib/openaiCameraImages": { OpenaiCameraPreparationError },
  "~/lib/openaiCameraTrialArchive": {
    // ordinary history parity never opens a configured trial archive
    OpenaiCameraTrialArchive() {
      throw new Error("unexpected trial archive");
    },
  },
  "../cameraDetectionDebugger": {
    createCameraDetectionDebuggerRateLimiter() {
      return (_request, _response, next) => next();
    },
    getCameraDetectionDebuggerDetectorUrl() {
      throw new Error("mutation route reached");
    },
  },
  "./confirmation": {
    requireTypedConfirmation() {
      return () => {
        throw new Error("mutation route reached");
      };
    },
  },
});
const { httpCachePolicy } = load("server/lib/httpCachePolicy.ts", {});

const artifact = {
  artifactId: "artifact-source",
  kind: "source",
  contentType: "image/jpeg",
  size: 4,
  sha256: "fixture-digest",
};
const summary = {
  runId: "run-fixture",
  generation: "generation-fixture",
  startedAt: 1_800_000_000_000,
  completedAt: 1_800_000_001_000,
  status: "completed",
  imageCount: 1,
  attemptCount: 1,
  error: null,
};
const status = {
  configured: true,
  automaticEnabled: false,
  model: "fixture-model",
  detail: "manual diagnostics ready",
  missingConfiguration: [],
  storageBytes: 4,
  storageLimitBytes: 4096,
  activeRunId: null,
  generation: "generation-fixture",
  runs: [summary],
  nextCursor: "cursor-fixture",
  storageAvailable: true,
  error: null,
};
const run = {
  ...summary,
  images: [
    {
      cameraId: "9166",
      disposition: "submitted",
      error: null,
      source: artifact,
      prepared: {
        artifactId: "artifact-prepared",
        kind: "prepared",
        contentType: "image/png",
        size: 8,
        sha256: "prepared-digest",
      },
      width: 100,
      height: 50,
      sourceWidth: 200,
      sourceHeight: 100,
      rotationDegrees: 90,
      laneIds: ["lane-a"],
      sections: [
        {
          sourceBounds: [1, 2, 3, 4],
          packedBounds: [5, 6, 7, 8],
          rotationDegrees: 90,
          laneIds: ["lane-a"],
        },
      ],
      sourceLanePolygons: [
        { laneId: "lane-a", points: [[2.5, 4], [20, 10], [3, 50]] },
      ],
      sourceExcludedPolygons: [[[5, 8], [7, 9], [9, 8]]],
      preparedDisplay: {
        sourceSha256: "fixture-digest",
        preparedSha256: "prepared-digest",
        imageBase64: "AA==",
        width: 100,
        height: 50,
        laneContours: [{ laneId: "lane-a", contours: [[[0, 0], [20, 0], [20, 10]]] }],
      },
    },
  ],
  attempts: [
    {
      attemptId: "attempt-fixture",
      kind: "initial",
      cameraIds: ["9166"],
      status: "completed",
      error: null,
      request: {
        artifactId: "artifact-request",
        kind: "request",
        contentType: "application/json; charset=utf-8",
        size: 12,
        sha256: "request-digest",
      },
      response: {
        artifactId: "artifact-response",
        kind: "response",
        contentType: "text/plain; charset=utf-8",
        size: 13,
        sha256: "response-digest",
      },
      httpStatus: 200,
      resultsJson: '{"safe":true}',
    },
  ],
  stateJson: '{"version":1}',
};
let trace = [];
const service = {
  // return one already-ordered service status
  async status(cursor, limit) {
    trace.push(`status:${cursor}:${limit}`);
    return status;
  },
  // return one complete retained run
  async getRun(runId) {
    trace.push(`run:${runId}`);
    return run;
  },
  // return one allowlisted image or inert text artifact
  async readArtifact(runId, artifactId) {
    trace.push(`artifact:${runId}:${artifactId}`);
    // preserve the controller's reviewed browser-image allowlist branch
    if (artifactId === "image") {
      return {
        bytes: Buffer.from([0xff, 0xd8, 0xff, 0xd9]),
        artifact: { contentType: "image/jpeg" },
      };
    }
    return {
      bytes: Buffer.from("<script>inert evidence</script>"),
      artifact: { contentType: "text/html" },
    };
  },
};
const router = controller.createCameraDetectionAiRouter({ service });
const app = express();

// run one actual handler through source cache and router middleware
async function runCase(name, method, route, query, params) {
  trace = [];
  const request = Object.create(app.request);
  const response = Object.create(app.response);
  const headers = new Map();
  Object.assign(request, {
    app,
    connection: { encrypted: true },
    headers: { host: "ferry.invalid" },
    method,
    originalUrl: `/api/admin/camera-detection${route}`,
    params,
    res: response,
    socket: { encrypted: true },
    url: `/api/admin/camera-detection${route}`,
  });
  Object.defineProperty(request, "query", { value: query });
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
      this.representation = Buffer.from(
        chunk === undefined ? "" : chunk,
        encoding
      );
      this.wire = method === "HEAD" ? Buffer.alloc(0) : this.representation;
      this.writableEnded = true;
    },
  });
  Object.defineProperty(response, "writableEnded", {
    value: false,
    writable: true,
  });
  httpCachePolicy(request, response, () => undefined);
  // apply the controller's no-store and injected inert limiter middleware
  for (const middleware of router.uses) {
    middleware(request, response, () => undefined);
  }
  await router.gets.get(route)(request, response);
  assert.equal(response.writableEnded, true);
  console.log(
    [
      name,
      response.statusCode,
      ...[
        "content-length",
        "cache-control",
        "cdn-cache-control",
        "surrogate-control",
        "content-type",
        "content-disposition",
        "x-content-type-options",
        "x-robots-tag",
      ].map((key) => response.getHeader(key) ?? "-"),
      response.representation.toString("hex"),
      response.wire.toString("hex"),
      trace.join(","),
    ].join("\t")
  );
}

// exercise every read representation plus both artifact disposition branches
async function main() {
  // observe both normal GET and implicit HEAD dispatch
  for (const method of ["GET", "HEAD"]) {
    await runCase(
      `status-${method.toLowerCase()}`,
      method,
      "/ai",
      { cursor: "cursor-input", limit: "5" },
      {}
    );
    await runCase(
      `run-${method.toLowerCase()}`,
      method,
      "/ai/runs/:runId",
      {},
      { runId: "run-fixture" }
    );
    await runCase(
      `image-${method.toLowerCase()}`,
      method,
      "/ai/runs/:runId/artifacts/:artifactId",
      {},
      { runId: "run-fixture", artifactId: "image" }
    );
    await runCase(
      `text-${method.toLowerCase()}`,
      method,
      "/ai/runs/:runId/artifacts/:artifactId",
      {},
      { runId: "run-fixture", artifactId: "text" }
    );
  }
}

main().catch((error) => {
  console.error(error);
  process.exitCode = 1;
});
