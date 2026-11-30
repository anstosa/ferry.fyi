"use strict";

const assert = require("node:assert/strict");
const { readFileSync } = require("node:fs");
const fsPromises = require("node:fs/promises");
const path = require("node:path");
const { compileFunction } = require("node:vm");
const ts = require("typescript");

const root = path.resolve(__dirname, "../../..");

// Evaluate the actual TypeScript source with explicit inert bindings.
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

let mode = "eligible";
let reads = 0;

// Return one inert current annotation document without touching the filesystem.
async function readFile(file, encoding) {
  assert.equal(file, "fixture-annotations.json");
  assert.equal(encoding, "utf8");
  reads += 1;
  if (mode === "failed") {
    throw new Error("config read failed");
  }
  const camera = {
    reviewed: mode !== "unreviewed",
    detectionEnabled: mode === "disabled" ? false : true,
    allowedAreas: mode === "empty-areas" ? [] : [{}],
  };
  const cameras = {
    "camera-b": {
      reviewed: true,
      detectionEnabled: true,
      allowedAreas: [{}],
    },
  };
  if (mode !== "missing") {
    cameras["camera-a"] = camera;
  }
  return JSON.stringify({ cameras });
}

const service = load("server/lib/cameraDetectionCaptureRuns.ts", {
  "node:child_process": require("node:child_process"),
  "node:fs": require("node:fs"),
  "node:fs/promises": { ...fsPromises, readFile },
  "node:path": path,
  "shared/lib/objects": {
    isObject(value) {
      return typeof value === "object" && value !== null;
    },
  },
});

// Construct one normal decoded request object.
function body(
  sessionId,
  cameraIds,
  imageLimit,
  durationSeconds,
  intervalSeconds
) {
  return {
    sessionId,
    cameraIds,
    imageLimit,
    durationSeconds,
    intervalSeconds,
  };
}

// Run one source validator case and print only stable public evidence.
async function runCase(name, payload, configMode = "eligible") {
  mode = configMode;
  reads = 0;
  let outcome;
  try {
    const request = await service.validateCameraCaptureRunRequest(
      payload,
      "fixture-annotations.json"
    );
    outcome = [
      "OK",
      request.cameraIds.join(","),
      request.durationSeconds,
      request.imageLimit,
      request.intervalSeconds,
      request.sessionId,
    ].join("\t");
  } catch (error) {
    outcome = `${configMode === "failed" ? "EFFECT" : "ERR"}\t${error.message}`;
  }
  console.log(`${name}\t${outcome}\t${reads}`);
}

// Exercise request-only ordering, source coercion, typed eligibility, and read failures.
async function main() {
  const normal = body(
    "  RUN-ONE  ",
    ["camera-a", "camera-a", "camera-b"],
    10,
    30,
    5
  );
  const boolean = body(true, ["camera-a"], 1, 0, 1);
  const arraySession = body(["RUN-ONE"], ["camera-a"], 1, 0, 1);
  const ceiling = body(
    "run-one",
    Array.from({ length: 11 }, (_value, index) => `camera-${index}`),
    10_000,
    1,
    1
  );
  console.log("camera capture validation begin");
  await runCase("normal", normal);
  await runCase("boolean-session", boolean);
  await runCase("array-session", arraySession);
  await runCase("null-payload", null);
  await runCase("array-payload", []);
  await runCase("bad-session", body("--", ["camera-a"], 1, 0, 1));
  await runCase("bad-cameras", body("run-one", [], 1, 0, 1));
  await runCase("bad-limit", body("run-one", ["camera-a"], 0, 0, 1));
  await runCase("bad-time", body("run-one", ["camera-a"], 2, 0, 1));
  await runCase("ceiling", ceiling);
  await runCase("missing", boolean, "missing");
  await runCase("unreviewed", boolean, "unreviewed");
  await runCase("disabled", boolean, "disabled");
  await runCase("empty-areas", boolean, "empty-areas");
  await runCase("read-error", boolean, "failed");
  console.log("camera capture validation end");
}

main().catch((error) => {
  console.error(error);
  process.exitCode = 1;
});
