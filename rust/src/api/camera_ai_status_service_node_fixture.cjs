"use strict";

const assert = require("node:assert/strict");
const { readFileSync } = require("node:fs");
const path = require("node:path");
const { compileFunction } = require("node:vm");
const ts = require("typescript");

const root = path.resolve(__dirname, "../../..");

// evaluate the actual typescript source with explicit inert bindings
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

class DiagnosticStoreError extends Error {
  // preserve the actual class identity used by the source catch branch
  constructor(status, message) {
    super(message);
    this.status = status;
  }
}

const diagnostics = load("server/lib/openaiCameraDiagnostics.ts", {
  "node:crypto": require("node:crypto"),
  "node:fs/promises": require("node:fs/promises"),
  "node:path": path,
  "shared/lib/cameraDetectionConfig": {
    isCameraDetectionAreasConfig() {
      throw new Error("unused camera config validator");
    },
  },
  "./openaiCameraConfiguration": {
    getOpenaiCameraConfiguration() {
      throw new Error("injected configuration required");
    },
    getOpenaiCameraDepartures() {
      throw new Error("unused departures");
    },
    getOpenaiCameraInferenceKey() {
      throw new Error("unused inference key");
    },
  },
  "./openaiCameraDiagnosticStore": {
    DiagnosticStoreError,
    OpenaiCameraDiagnosticStore: class {},
  },
  "./openaiCameraImages": {
    OpenaiCameraImageClient: class {
      constructor() {
        throw new Error("unused image client");
      }
    },
  },
  "./openaiCameraPlanning": {
    buildOpenaiCameraDefinitions() {
      throw new Error("unused planning");
    },
  },
  "./openaiCameraProvider": {
    OpenaiCameraProvider: class {
      constructor() {
        throw new Error("unused provider");
      }
    },
  },
  "./openaiCameraRoundEngine": {
    runOpenaiCameraDiagnosticRound() {
      throw new Error("unused diagnostic round");
    },
  },
});

// build one observable source configuration
function configuration(model = "model-a", configured = true) {
  return {
    configured,
    enabled: false,
    active: false,
    model,
    detail: "high",
    missingConfiguration: configured ? [] : ["OPENAI_CAMERA_API_KEY"],
  };
}

// build one atomic active-run snapshot with deliberate newest-first order
function snapshot() {
  return {
    storageBytes: 321,
    storageLimitBytes: 654,
    activeRunId: "run-new",
    generation: "generation-a",
    runs: [
      {
        runId: "run-new",
        generation: "generation-a",
        startedAt: 20,
        completedAt: null,
        status: "running",
        imageCount: 2,
        attemptCount: 1,
        error: null,
      },
      {
        runId: "run-old",
        generation: "generation-a",
        startedAt: 10,
        completedAt: null,
        status: "completed",
        imageCount: 2,
        attemptCount: 1,
        error: null,
      },
    ],
    nextCursor: "cursor-next",
  };
}

// construct one inert service and retain all actual boundary calls
function fixture({ configurations, initialization, snapshots }) {
  const trace = [];
  const queuedConfigurations = [...configurations];
  const queuedSnapshots = [...snapshots];
  const service = new diagnostics.OpenaiCameraDiagnosticsService({
    background: {},
    getConfiguration() {
      trace.push("configuration");
      // repeat the last configuration when a case has more status calls
      if (queuedConfigurations.length === 1) {
        return queuedConfigurations[0];
      }
      return queuedConfigurations.shift();
    },
    store: {
      initialize() {
        trace.push("initialize");
        return initialization;
      },
      async snapshot(cursor, limit) {
        trace.push(`snapshot:${cursor ?? "-"}:${limit ?? "-"}`);
        const result = queuedSnapshots.shift();
        // throw injected failures from the exact snapshot boundary
        if (result instanceof Error) {
          throw result;
        }
        return result;
      },
    },
  });
  return { service, trace };
}

// render stable public and effect evidence matching the rust protocol
function outcome(result, trace) {
  // retain the complete public dto when the source catches storage failures
  if (result.ok) {
    const status = result.value;
    return [
      "OK",
      status.configured,
      status.automaticEnabled,
      status.model ?? "null",
      status.detail,
      status.missingConfiguration.join(","),
      status.storageAvailable,
      status.storageBytes,
      status.storageLimitBytes,
      status.activeRunId ?? "null",
      status.generation ?? "null",
      status.runs.map((run) => `${run.runId}:${run.status}`).join(","),
      status.nextCursor ?? "null",
      status.error ?? "null",
      trace.join(","),
    ].join("\t");
  }
  return [
    "ERR",
    result.error instanceof DiagnosticStoreError
      ? result.error.status
      : "none",
    result.error.message,
    trace.join(","),
  ].join("\t");
}

// invoke the actual status method while retaining thrown pagination errors
async function status(service, cursor, limit) {
  try {
    return { ok: true, value: await service.status(cursor, limit) };
  } catch (error) {
    return { ok: false, error };
  }
}

// exercise success, storage failure classes, pagination, and promise reuse
async function main() {
  console.log("camera ai status service begin");

  let current = fixture({
    configurations: [configuration()],
    initialization: Promise.resolve(),
    snapshots: [snapshot()],
  });
  console.log(
    `available\t${outcome(
      await status(current.service, "cursor-in", 7),
      current.trace
    )}`
  );

  current = fixture({
    configurations: [configuration()],
    initialization: Promise.reject(new Error("initialization failed")),
    snapshots: [],
  });
  console.log(
    `initialize-failure\t${outcome(
      await status(current.service, undefined, undefined),
      current.trace
    )}`
  );

  current = fixture({
    configurations: [configuration()],
    initialization: Promise.resolve(),
    snapshots: [new Error("snapshot failed")],
  });
  console.log(
    `snapshot-failure\t${outcome(
      await status(current.service, undefined, 3),
      current.trace
    )}`
  );

  current = fixture({
    configurations: [configuration()],
    initialization: Promise.resolve(),
    snapshots: [new DiagnosticStoreError(503, "private root")],
  });
  console.log(
    `store-503\t${outcome(
      await status(current.service, "cursor-x", 9),
      current.trace
    )}`
  );

  current = fixture({
    configurations: [configuration()],
    initialization: Promise.resolve(),
    snapshots: [new DiagnosticStoreError(400, "bad cursor")],
  });
  console.log(
    `store-400\t${outcome(
      await status(current.service, "bad", 1),
      current.trace
    )}`
  );

  current = fixture({
    configurations: [configuration(), configuration("model-b", false)],
    initialization: Promise.resolve(),
    snapshots: [snapshot(), snapshot()],
  });
  const first = await status(current.service, undefined, undefined);
  const second = await status(current.service, undefined, 20);
  console.log(`repeat-success-1\t${outcome(first, current.trace)}`);
  console.log(`repeat-success-2\t${outcome(second, current.trace)}`);

  current = fixture({
    configurations: [configuration()],
    initialization: Promise.reject(new Error("initialization failed")),
    snapshots: [],
  });
  const failedFirst = await status(current.service, undefined, undefined);
  const failedSecond = await status(current.service, undefined, 4);
  console.log(
    `repeat-initialize-failure-1\t${outcome(failedFirst, current.trace)}`
  );
  console.log(
    `repeat-initialize-failure-2\t${outcome(failedSecond, current.trace)}`
  );

  console.log("camera ai status service end");
}

main().catch((error) => {
  console.error(error);
  process.exitCode = 1;
});
