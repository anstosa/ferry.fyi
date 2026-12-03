"use strict";

const assert = require("node:assert/strict");
const crypto = require("node:crypto");
const { readFileSync } = require("node:fs");
const path = require("node:path");
const { compileFunction } = require("node:vm");
const ts = require("typescript");

const root = path.resolve(__dirname, "../../..");
const raw =
  '{"reviewed":false,"detectionEnabled":false,"allowedAreas":[{"id":"lane-a"}]}';
let events = [];
let mode = "success";
let savedDocument;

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
  compileFunction(
    result.outputText,
    ["exports", "require", "module", "__dirname", "__filename"],
    {
    filename,
    }
  )(
    module.exports,
    (name) => {
      assert.ok(Object.hasOwn(dependencies, name), `${relative}: ${name}`);
      return dependencies[name];
    },
    module,
    path.dirname(filename),
    filename
  );
  return module.exports;
}

// construct the schema-proven fixture document in source property order
function document(cameraIds = ["camera-a"]) {
  return {
    cameraIds,
    cameras: { "camera-a": JSON.parse(raw) },
    coordinateSpace: "normalized-image",
    origin: "top-left",
    pointFormat: ["x", "y"],
    reviewedCameraIds: [],
    schemaVersion: 2,
    status: "draft",
  };
}

class DiagnosticStoreError extends Error {
  // preserve the source controller-visible status
  constructor(status, message) {
    super(message);
    this.status = status;
  }
}

class OpenaiCameraImageClient {
  // accept the source constructor options without physical effects
  constructor(_options) {}

  // return one inert validated frame or the selected injected failure
  async prepare(definition, signal) {
    events.push(
      `PREP ${definition.cameraId} ${definition.config.reviewed} ${
        definition.config.detectionEnabled === true
      } ${signal.fixtureTimeout}`
    );
    // preserve ordinary preprocessor rejection
    if (mode === "prepare") {
      throw new Error("prepare failed");
    }
    return {
      source:
        mode === "source"
          ? undefined
          : {
              bytes: Buffer.from([0, 1, 2, 253, 254, 255]),
              contentType: "image/png",
            },
      image: {
        fingerprint: "fixture-fingerprint",
        imageBase64: "iVBORw0KGgo=",
        width: 10,
        cameraId: definition.cameraId,
      },
    };
  }
}

const planning = load("server/lib/openaiCameraPlanning.ts", {
  "shared/data/camera-detection-areas.json": {},
  "shared/data/cameras.json": {},
  "./openaiCameraSchedule": { OPENAI_CAMERA_SLOT_MS: 300_000 },
  "./openaiCameraTypes": {},
});

const hashing = {
  // retain the actual SHA-256 implementation while recording constructor order
  createHash(algorithm) {
    const hash = crypto.createHash(algorithm);
    return {
      // record the exact UTF-8 input before delegating
      update(value) {
        events.push(`DIGEST ${value}`);
        hash.update(value);
        return this;
      },
      // return the real digest bytes or text
      digest(encoding) {
        return hash.digest(encoding);
      },
    };
  },
};

const diagnostics = load("server/lib/openaiCameraDiagnostics.ts", {
  "node:crypto": hashing,
  "node:fs/promises": {
    // retain one inert current-config read with the source failure behavior
    async readFile() {
      events.push("READ camera-a");
      // exercise the source catch boundary without touching a file
      if (mode === "read") {
        throw new Error("read failed");
      }
      return JSON.stringify(savedDocument);
    },
  },
  "node:path": path,
  "shared/lib/cameraDetectionConfig": {
    isCameraDetectionAreasConfig() {
      return true;
    },
  },
  "./openaiCameraConfiguration": {
    getOpenaiCameraConfiguration() {},
    getOpenaiCameraDepartures() {},
    getOpenaiCameraInferenceKey() {},
  },
  "./openaiCameraDiagnosticStore": {
    DiagnosticStoreError,
    OpenaiCameraDiagnosticStore: class {},
  },
  "./openaiCameraImages": { OpenaiCameraImageClient },
  "./openaiCameraPlanning": planning,
  "./openaiCameraProvider": { OpenaiCameraProvider: class {} },
  "./openaiCameraRoundEngine": { runOpenaiCameraDiagnosticRound() {} },
});

// format one exact success or error observation
async function runCase(name, selectedMode, config) {
  events = [];
  mode = selectedMode;
  savedDocument = config;
  // retain success and error observations without changing the actual function
  try {
    const result = await diagnostics.createOpenaiCameraCropPreview("camera-a", {
      endpoint: "http://fixture.invalid/prepare",
    });
    console.log(
      [
        name,
        "OK",
        result.cameraId,
        result.annotationDigest,
        result.savedConfigJson,
        result.source.imageBase64,
        result.source.contentType,
        events.join("|"),
      ].join("\t")
    );
  } catch (error) {
    const label =
      error instanceof DiagnosticStoreError
        ? `ERR ${error.status} ${error.message}`
        : error.message;
    console.log([name, label, events.join("|")].join("\t"));
  }
}

// exercise source ordering, fixed failures, and duplicate validation
async function main() {
  const originalTimeout = AbortSignal.timeout;
  AbortSignal.timeout = (timeout) => ({ fixtureTimeout: timeout });
  // restore the process-global timeout constructor after the bounded fixture
  try {
    console.log("camera ai crop service begin");
    await runCase("success", "success", document());
    await runCase("read", "read", document());
    await runCase("prepare", "prepare", document());
    await runCase("source", "source", document());
    await runCase("duplicate", "success", document(["camera-a", "camera-a"]));
    await runCase("target", "success", document([]));
    console.log("camera ai crop service end");
  } finally {
    AbortSignal.timeout = originalTimeout;
  }
}

main().catch((error) => {
  console.error(error);
  process.exitCode = 1;
});
