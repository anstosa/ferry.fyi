"use strict";

const assert = require("node:assert/strict");
const { readFileSync } = require("node:fs");
const path = require("node:path");
const { compileFunction } = require("node:vm");
const ts = require("typescript");

const root = path.resolve(__dirname, "../../..");

// evaluate the actual service with explicit inert physical bindings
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

const trace = [];
let operation = "start";
let requestDocument = "";
let status = "completed";

const request = {
  cameraIds: ["camera-a", "camera-b"],
  durationSeconds: 12,
  imageLimit: 3,
  intervalSeconds: 5,
  sessionId: "run-new",
};
const paths = {
  annotationFile: "/config/annotations.json",
  benchmarkManifestFile: "/benchmark/manifest.json",
  benchmarkRoot: "/benchmark",
  captureRoot: "/capture-root",
  recorderScript: "/recorder/capture.py",
};

// append only source-level held-port observations
function record(event) {
  trace.push(event);
}

// return and clear the current observation sequence
function takeTrace() {
  return trace.splice(0).join("|");
}

const service = load("server/lib/cameraDetectionCaptureRuns.ts", {
  "node:child_process": {
    spawn(command, args, options) {
      assert.equal(command, "python3");
      assert.deepEqual(args, [
        "/recorder/capture.py",
        "--camera-config",
        "/config/annotations.json",
        "--image-limit",
        "3",
        "--interval-seconds",
        "5",
        "--output-dir",
        "/capture-root/run-new",
        "--session-id",
        "run-new",
        "--stop-at",
        new Date(1_790_000_012_000).toISOString(),
        "--camera-id",
        "camera-a",
        "--camera-id",
        "camera-b",
      ]);
      assert.deepEqual(options, {
        cwd: "/recorder",
        detached: true,
        stdio: ["ignore", 17, 17],
      });
      record(
        `launch:run-new:camera-a,camera-b:3:5:stop:${Date.parse(args[12])}`
      );
      return {
        unref() {
          record("detach:recorder");
        },
      };
    },
  },
  "node:fs": {
    closeSync(descriptor) {
      assert.equal(descriptor, 17);
      record("close:log");
    },
    constants: {},
    existsSync() {
      assert.fail("unrelated import existence check reached");
    },
    openSync(file, flags) {
      assert.equal(file, "/capture-root/run-new/capture.log");
      assert.equal(flags, "a");
      record("open:run-new");
      return 17;
    },
  },
  "node:fs/promises": {
    async mkdir(directory, options) {
      // the source admits the root before exclusively creating the run
      if (directory === "/capture-root") {
        assert.deepEqual(options, { recursive: true });
        record("root");
        return;
      }
      assert.equal(directory, "/capture-root/run-new");
      assert.equal(options, undefined);
      record("create:run-new");
    },
    async readFile(file, encoding) {
      assert.equal(encoding, "utf8");
      const name = path.basename(file);
      // start summary reads the exact document written before launch
      if (operation === "start" && name === "request.json") {
        record("facts:run-new");
        return requestDocument;
      }
      // delete reads only the selected session status
      if (operation.startsWith("delete") && name === "session.json") {
        record(`status:${path.basename(path.dirname(file))}`);
        return JSON.stringify({ status });
      }
      throw Object.assign(new Error("fixture file absent"), { code: "ENOENT" });
    },
    async readdir(directory) {
      // start summary observes an absent frames directory
      if (operation === "start") {
        assert.equal(directory, "/capture-root/run-new/frames");
        throw Object.assign(new Error("fixture directory absent"), {
          code: "ENOENT",
        });
      }
      assert.equal(directory, "/capture-root");
      const sessionId = operation === "stop" ? "run-stop" : operation;
      return [
        { name: sessionId.replace("delete-", "run-"), isDirectory: () => true },
      ];
    },
    async realpath(candidate) {
      // collapse the physical selection into one typed held-port observation
      if (candidate === "/capture-root") {
        const sessionId = operation === "stop" ? "run-stop" : operation;
        record(`select:${sessionId.replace("delete-", "run-")}`);
      }
      return candidate;
    },
    async rm(directory, options) {
      assert.deepEqual(options, { recursive: true });
      record(`remove:${path.basename(directory)}`);
    },
    async stat() {
      assert.fail("absent frame directory cannot yield a stat");
    },
    async writeFile(file, contents, encoding) {
      assert.equal(encoding, "utf8");
      // start persists the exact pretty request before time sampling
      if (path.basename(file) === "request.json") {
        assert.equal(contents, `${JSON.stringify(request, null, 2)}\n`);
        requestDocument = contents;
        record("request:run-new:camera-a,camera-b:12:3:5");
        return;
      }
      assert.equal(path.basename(file), ".stop-requested");
      assert.equal(contents, "stop\n");
      record(`stop:${path.basename(path.dirname(file))}`);
    },
    async open() {
      assert.fail("unrelated import destination open reached");
    },
    async rename() {
      assert.fail("unrelated import rename reached");
    },
  },
  "node:path": path,
  "shared/lib/objects": {},
});

const originalNow = Date.now;
Date.now = () => {
  record("now");
  return 1_790_000_000_000;
};

// execute only ordinary lifecycle cases with no physical side effects
async function main() {
  const summary = await service.startCameraCaptureRun(request, paths);
  console.log("camera capture lifecycle begin");
  console.log(
    [
      "start",
      summary.sessionId,
      summary.status,
      summary.cameraIds.join(","),
      summary.imageLimit,
      summary.intervalSeconds,
      summary.storedBytes,
      summary.storedFrames,
    ].join("\t")
  );
  console.log(`trace\t${takeTrace()}`);

  operation = "stop";
  await service.stopCameraCaptureRun(paths.captureRoot, "run-stop");
  console.log(`stop\t${takeTrace()}`);

  operation = "delete-done";
  status = "completed";
  await service.deleteCameraCaptureRun(paths.captureRoot, "run-done");
  console.log(`delete\t${takeTrace()}`);

  operation = "delete-active";
  status = "running";
  await assert.rejects(
    service.deleteCameraCaptureRun(paths.captureRoot, "run-active"),
    /Stop the capture run before deleting its files/
  );
  console.log(
    `active\tStop the capture run before deleting its files\t${takeTrace()}`
  );
  console.log("camera capture lifecycle end");
}

main()
  .catch((error) => {
    console.error(error);
    process.exitCode = 1;
  })
  .finally(() => {
    Date.now = originalNow;
  });
