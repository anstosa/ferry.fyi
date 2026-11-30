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

class DiagnosticStoreError extends Error {}
class OpenaiCameraPreparationError extends Error {}

// Record the real registered POST chains without opening a listener.
function Router() {
  return {
    posts: new Map(),
    uses: [],
    use(handler) {
      this.uses.push(handler);
    },
    get() {},
    post(route, ...handlers) {
      this.posts.set(route, handlers);
    },
  };
}

const objects = load("shared/lib/objects.ts", {
  "./arrays": {},
});
const admin = load("shared/contracts/admin.ts", {});
const confirmation = load("server/controllers/api/admin/confirmation.ts", {
  crypto: require("node:crypto"),
  "shared/contracts/admin": admin,
  "shared/lib/objects": objects,
});
const controller = load("server/controllers/api/admin/cameraDetectionAi.ts", {
  express: { Router },
  "shared/lib/objects": objects,
  "~/lib/openaiCameraDiagnostics": {
    async createOpenaiCameraCropPreview(cameraId) {
      return {
        cameraId,
        annotationDigest: "fixture-digest",
        savedConfigJson: '{"reviewed":true}',
        source: { imageBase64: "AA==", contentType: "image/png" },
        prepared: {
          imageBase64: "AQ==",
          width: 10,
          fingerprint: "fixture-fingerprint",
          cameraId,
        },
      };
    },
  },
  "~/lib/openaiCameraDiagnosticStore": { DiagnosticStoreError },
  "~/lib/openaiCameraImages": { OpenaiCameraPreparationError },
  "../cameraDetectionDebugger": {
    createCameraDetectionDebuggerRateLimiter() {
      return (_request, _response, next) => next();
    },
    getCameraDetectionDebuggerDetectorUrl() {
      return "https://fixture.invalid/detect";
    },
  },
  "./confirmation": confirmation,
});
const { httpCachePolicy } = load("server/lib/httpCachePolicy.ts", {});
const { wrapApiResponse } = load("server/lib/httpApiPolicy.ts", {
  "./wsf/api": {
    getWsfStatus() {
      return { coreReady: true, offline: false, warming: false };
    },
  },
  cors: require("cors"),
  "express-rate-limit": require("express-rate-limit"),
  "shared/lib/sailingRecommendationResponse": {},
});
const router = controller.createCameraDetectionAiRouter({
  service: {
    async start() {
      return { runId: "run-fixture" };
    },
    async reset() {
      return { generation: "generation-fixture" };
    },
  },
});
const app = express();
app.set("etag", "strong");

// Exercise exact controller and confirmation handlers with inert in-memory transport.
async function runCase(name, route, body) {
  const request = Object.create(app.request);
  const response = Object.create(app.response);
  const headers = new Map();
  Object.assign(request, {
    app,
    body,
    connection: { encrypted: true },
    headers: { host: "fixture.invalid" },
    method: "POST",
    originalUrl: `/api/admin/camera-detection${route}`,
    res: response,
    socket: { encrypted: true },
    url: `/api/admin/camera-detection${route}`,
  });
  Object.assign(response, {
    app,
    req: request,
    locals: {},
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
      this.writableEnded = true;
    },
  });
  Object.defineProperty(response, "writableEnded", {
    value: false,
    writable: true,
  });
  httpCachePolicy(request, response, () => undefined);
  wrapApiResponse(request, response, () => undefined);
  for (const middleware of router.uses) {
    middleware(request, response, () => undefined);
  }
  for (const handler of router.posts.get(route)) {
    if (response.writableEnded) break;
    await handler(request, response, () => undefined);
  }
  assert.equal(response.writableEnded, true);
  console.log(
    [
      name,
      response.statusCode,
      ...[
        "content-type",
        "cache-control",
        "x-robots-tag",
        "content-length",
        "etag",
      ].map((key) => response.getHeader(key) ?? "-"),
      response.representation.toString("hex"),
    ].join("\t")
  );
}

// Compare all three normal mutation replies and ordinary missing-input responses.
async function main() {
  await runCase("crop", "/crop-preview", { cameraId: "camera-fixture" });
  await runCase("invalid-crop", "/crop-preview", null);
  await runCase("start", "/ai/runs", {});
  await runCase("reset", "/ai/reset", {
    action: "reset-camera-ai-history",
    target: "camera-ai-history:local",
    confirmation: "CONFIRM reset-camera-ai-history camera-ai-history:local",
  });
  await runCase("invalid-reset", "/ai/reset", null);
}
main().catch((error) => {
  console.error(error);
  process.exitCode = 1;
});
