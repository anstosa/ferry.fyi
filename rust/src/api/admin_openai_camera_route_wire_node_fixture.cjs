"use strict";

const assert = require("node:assert/strict");
const { readFileSync } = require("node:fs");
const path = require("node:path");
const { compileFunction } = require("node:vm");
const express = require("express");
const ts = require("typescript");

const root = path.resolve(__dirname, "../../..");
const status = { coreReady: true, offline: false, warming: false };
const prompt = "private reviewed classification prompt";
const promptVersion = "2026-10-23.4";
let trace = [];

// record the one controller route without constructing a listener.
function Router() {
  return {
    gets: new Map(),
    get(route, handler) {
      this.gets.set(route, handler);
    },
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

const promptModule = {
  OPENAI_CAMERA_PROMPT: prompt,
  OPENAI_CAMERA_PROMPT_VERSION: promptVersion,
};
const actualConfiguration = load("server/lib/openaiCameraConfiguration.ts", {
  "./openaiCameraPipeline": {},
  "./openaiCameraPrompt": promptModule,
  "node:crypto": require("node:crypto"),
  "shared/lib/projectedTiming": {
    getProjectedTiming() {
      throw new Error("unrelated schedule projection");
    },
  },
  "~/models/Schedule": { Schedule: { getAll: () => ({}) } },
});
const configuration = {
  ...actualConfiguration,
  // observe the actual configuration constructor without replacing it.
  getOpenaiCameraConfiguration() {
    trace.push("configuration");
    return actualConfiguration.getOpenaiCameraConfiguration();
  },
};

// construct a normal state with numeric property ordering unlike lexical maps.
function cachedState() {
  const terminals = {};
  terminals["14"] = {
    lastCheckedAt: 1_800_000_003_000,
    lastFullScanAt: null,
    nextCheckAt: 1_800_000_303_000,
    tailCameraId: "9166",
    stableRounds: 2,
    uncertain: false,
    coverage: "full",
    coveredCameraIds: ["9166"],
    errors: [],
  };
  terminals["7"] = {
    lastCheckedAt: 1_800_000_002_000,
    lastFullScanAt: null,
    nextCheckAt: 1_800_000_302_000,
    tailCameraId: null,
    stableRounds: 2,
    uncertain: false,
    coverage: "full",
    coveredCameraIds: ["4581"],
    errors: [],
  };
  return {
    version: 1,
    lastStartedSlot: 1_800_000_000_000,
    lastCompletedAt: 1_800_000_001_000,
    cameras: {},
    terminals,
  };
}

const runtime = load("server/lib/openaiCameraRuntime.ts", {
  "./openaiCameraConfiguration": configuration,
  "./openaiCameraImages": { OpenaiCameraImageClient: class {} },
  "./openaiCameraPipeline": { OpenaiCameraPipeline: class {} },
  "./openaiCameraPlanning": {
    getOpenaiCameraDefinitions() {
      trace.push("definitions");
      return [
        {
          cameraId: "9166",
          terminalId: "14",
          order: 2,
          markerId: "9166",
          config: { privateGeometry: "not returned" },
          physicalLanes: [
            { laneId: "lane-1", sectionIds: ["section-b", "section-a"] },
          ],
        },
      ];
    },
  },
  "./openaiCameraPrompt": promptModule,
  "./openaiCameraProvider": { OpenaiCameraProvider: class {} },
  "./openaiCameraStore": {
    databaseOpenaiCameraStore: {
      async read() {
        trace.push("cache");
        return cachedState();
      },
    },
  },
});
const { adminOpenaiCamerasRouter } = load(
  "server/controllers/api/admin/openaiCameras.ts",
  {
    express: { Router },
    "~/lib/openaiCameraRuntime": runtime,
  }
);
const policy = load("server/lib/httpApiPolicy.ts", {
  "./wsf/api": {
    getWsfStatus() {
      trace.push("status");
      return status;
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

// capture one actual controller send through inherited Express response methods.
async function run(name, method) {
  trace = [];
  const request = Object.create(app.request);
  const response = Object.create(app.response);
  const headers = new Map();
  Object.assign(request, {
    app,
    connection: { encrypted: true },
    headers: { host: "ferry.invalid" },
    method,
    originalUrl: "/api/admin/openai-cameras/",
    params: {},
    res: response,
    socket: { encrypted: true },
    url: "/api/admin/openai-cameras/",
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
      this.wire = Buffer.from(chunk === undefined ? "" : chunk, encoding);
    },
  });
  httpCachePolicy(request, response, () => undefined);
  policy.wrapApiResponse(request, response, () => undefined);
  await adminOpenaiCamerasRouter.gets.get("/")(request, response);
  assert.equal(response.writableEnded, true);
  assert.deepEqual(trace, ["cache", "configuration", "definitions", "status"]);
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

// exercise the exact cached representation through GET and implicit HEAD.
async function main() {
  process.env.OPENAI_CAMERA_ENABLED = "true";
  process.env.OPENAI_CAMERA_API_KEY = "inert-fixture-secret";
  process.env.OPENAI_CAMERA_MODEL = " fixture-model ";
  process.env.OPENAI_CAMERA_PREPROCESSOR_ENDPOINT =
    "http://processor.invalid/prepare";
  process.env.OPENAI_CAMERA_IMAGE_DETAIL = "auto";
  await run("camera-get", "GET");
  await run("camera-head", "HEAD");
}

main().catch((error) => {
  console.error(error);
  process.exitCode = 1;
});
