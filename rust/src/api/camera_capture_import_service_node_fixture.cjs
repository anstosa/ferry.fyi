"use strict";

const assert = require("node:assert/strict");
const { readFileSync } = require("node:fs");
const path = require("node:path");
const { compileFunction } = require("node:vm");
const ts = require("typescript");

const root = path.resolve(__dirname, "../../..");

// evaluate the actual TypeScript module with explicit inert dependencies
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

const captureRoot = "/fixture/captures";
const runDirectory = `${captureRoot}/capture-run`;
const benchmarkRoot = "/fixture/benchmark";
const benchmarkManifestFile = `${benchmarkRoot}/manifest.json`;
const trace = [];
let pendingManifest;
let manifest = {
  tag: "retained",
  frames: [
    {
      cameraId: "camera-a",
      sha256: "hash-a",
      file: "frames/existing.jpg",
      frameId: "existing",
      retained: true,
    },
  ],
};
let session = {
  status: "completed",
  importedFrames: "0x2",
  retained: "keep",
};
const records = [
  {
    cameraId: "camera-a",
    cameraName: "Camera camera-a",
    capturedAt: "2026-11-25T19:00:00.000Z",
    contentType: "image/jpeg",
    file: "frames/duplicate.jpg",
    frameSize: { height: 100, width: 200 },
    sha256: "hash-a",
    sourceImageUrl: "https://example.test/camera.jpg",
    status: "stored",
  },
  {
    cameraId: "Camera B",
    cameraName: "Camera Camera B",
    capturedAt: "2026-11-25T19:01:00.000Z",
    contentType: "image/jpeg",
    file: "frames/new-frame.JPEG",
    frameSize: { height: 100, width: 200 },
    sha256: "hash-b",
    sourceImageUrl: "https://example.test/camera.jpg",
    status: "stored",
  },
  {
    cameraId: "Camera B",
    cameraName: "Camera Camera B",
    capturedAt: "2026-11-25T19:02:00.000Z",
    contentType: "image/jpeg",
    file: "frames/later.jpg",
    frameSize: { height: 100, width: 200 },
    sha256: "hash-b",
    sourceImageUrl: "https://example.test/camera.jpg",
    status: "stored",
  },
  {
    cameraId: "camera-c",
    cameraName: "Camera camera-c",
    capturedAt: "2026/11/25 19:03:00Z",
    contentType: "image/jpeg",
    file: "FRAMES/recovered.PNG",
    frameSize: { height: 100, width: 200 },
    sha256: "hash-c",
    sourceImageUrl: "https://example.test/camera.jpg",
    status: "stored",
  },
];

const promises = {
  // return one inert handle only for the unique destination that needs copying
  async open(source) {
    assert.equal(source, `${runDirectory}/frames/new-frame.JPEG`);
    return {
      async stat() {
        return { isFile: () => true };
      },
      async readFile() {
        return Buffer.from("inert-frame");
      },
      async close() {},
    };
  },
  // preserve source identity, session, and frame-directory selection
  async realpath(candidate) {
    // initial identity observation
    if (candidate === captureRoot) trace.push("existing");
    assert.ok(
      [captureRoot, runDirectory, `${runDirectory}/frames`].includes(candidate),
      candidate
    );
    return candidate;
  },
  async readdir(directory) {
    assert.equal(directory, captureRoot);
    return [{ name: "capture-run", isDirectory: () => true }];
  },
  // expose only the exact repository documents selected by the import
  async readFile(file, encoding) {
    assert.equal(encoding, "utf8");
    // session selection
    if (file === `${runDirectory}/session.json`) {
      trace.push("session");
      return JSON.stringify(session);
    }
    // record selection
    if (file === `${runDirectory}/manifest.jsonl`) {
      trace.push("records");
      return `${records.map(JSON.stringify).join("\n")}\n`;
    }
    assert.equal(file, benchmarkManifestFile);
    trace.push("manifest");
    return JSON.stringify(manifest);
  },
  async mkdir(directory, options) {
    assert.equal(directory, `${benchmarkRoot}/frames`);
    assert.deepEqual(options, { recursive: true });
    trace.push("ensure");
  },
  // retain only manifest/session writes; destination bytes remain inert
  async writeFile(file, body, options) {
    // temporary manifest write
    if (file.endsWith(".tmp")) {
      assert.equal(options, "utf8");
      pendingManifest = JSON.parse(body);
      return;
    }
    // final session write
    if (file === `${runDirectory}/session.json`) {
      assert.equal(options, "utf8");
      trace.push("session-write");
      session = JSON.parse(body);
      return;
    }
    assert.equal(
      file,
      `${benchmarkRoot}/frames/capture-run-camera-b-2026-11-25t19-01-00-000z.jpeg`
    );
    assert.deepEqual(options, { flag: "wx" });
    assert.deepEqual(body, Buffer.from("inert-frame"));
  },
  async rename(from, to) {
    assert.ok(from.endsWith(".tmp"));
    assert.equal(to, benchmarkManifestFile);
    trace.push("atomic-manifest");
    manifest = pendingManifest;
  },
};

const source = load("server/lib/cameraDetectionCaptureRuns.ts", {
  "node:child_process": {},
  "node:fs": {
    constants: { O_RDONLY: 1, O_NOFOLLOW: 2 },
    existsSync(destination) {
      const basename = path.basename(destination);
      trace.push(`promote:${basename}`);
      return basename.endsWith(".png");
    },
  },
  "node:fs/promises": promises,
  "node:path": path,
  "shared/lib/objects": {},
});

const NativeDate = Date;

// expose one deterministic clock observation at the exact source call site
class FixedDate extends NativeDate {
  constructor(...args) {
    // no-argument source clock
    if (args.length === 0) {
      super("2026-11-25T20:00:00.000Z");
      trace.push("clock");
    } else {
      super(...args);
    }
  }
}

global.Date = FixedDate;
source
  .importCameraCaptureRun(
    {
      annotationFile: "unused",
      benchmarkManifestFile,
      benchmarkRoot,
      captureRoot,
      recorderScript: "unused",
    },
    "capture-run"
  )
  .then((imported) => {
    const observations = manifest.frames
      .map(
        (frame) =>
          `${frame.cameraId}:${frame.sha256}:${frame.file}:${frame.frameId}`
      )
      .join(";");
    const normalizedTrace = trace.map((entry) => {
      // non-promotion passthrough
      if (!entry.startsWith("promote:")) return entry;
      const basename = entry.slice("promote:".length);
      const recordFile = basename.includes("camera-b")
        ? "frames/new-frame.JPEG"
        : "FRAMES/recovered.PNG";
      return `promote:${recordFile}:${basename}`;
    });
    console.log(
      `${imported}|${normalizedTrace.join(",")}|${observations}|${session.status}:${session.importedFrames}:${session.importedAt}:${session.retained}`
    );
  })
  .catch((error) => {
    console.error(error);
    process.exitCode = 1;
  })
  .finally(() => {
    global.Date = NativeDate;
  });
