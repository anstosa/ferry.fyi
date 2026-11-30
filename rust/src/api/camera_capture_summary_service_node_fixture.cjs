"use strict";

const assert = require("node:assert/strict");
const { readFileSync } = require("node:fs");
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

const request = { cameraIds: ["camera-a"], imageLimit: 12, intervalSeconds: 5 };
const entries = [
  ["run-old", true],
  ["run-new", true],
  ["run-empty", true],
  ["notes", false],
];

// Model only the exact source storage observations with no physical operations.
const source = load("server/lib/cameraDetectionCaptureRuns.ts", {
  "node:child_process": {},
  "node:fs": {},
  "node:fs/promises": {
    async mkdir(root, options) {
      assert.equal(root, "fixture-root");
      assert.deepEqual(options, { recursive: true });
    },
    async readdir(directory) {
      if (directory === "fixture-root") {
        return entries.map(([name, isDirectory]) => ({
          name,
          isDirectory: () => isDirectory,
        }));
      }
      assert.equal(path.basename(directory), "frames");
      return path.basename(path.dirname(directory)) === "run-new"
        ? [{ name: "fixture.jpg", isFile: () => true }]
        : [];
    },
    async stat(file) {
      assert.equal(path.basename(file), "fixture.jpg");
      return { size: 512 };
    },
    async readFile(file, encoding) {
      assert.equal(encoding, "utf8");
      const name = path.basename(file);
      const run = path.basename(path.dirname(file));
      if (name === "request.json" && run !== "run-empty")
        return JSON.stringify(request);
      if (name === "session.json" && run === "run-new") {
        return JSON.stringify({
          cameraIds: [],
          startedAt: "2026-11-26T04:00:00.000Z",
          imageLimit: 0,
          storedFrames: 2,
          status: "completed",
          roundsCompleted: 3,
        });
      }
      if (name === "capture.log" && run === "run-old") return "waiting\n";
      if (name === "capture.log" && run === "run-new") return "done\n";
      throw Object.assign(new Error("fixture file absent"), { code: "ENOENT" });
    },
  },
  "node:path": path,
  "shared/lib/objects": {},
});

// Emit exactly the existing service's result through its raw JSON representation.
source
  .listCameraCaptureRuns("fixture-root")
  .then((runs) => {
    console.log(JSON.stringify(runs));
  })
  .catch((error) => {
    console.error(error);
    process.exitCode = 1;
  });
