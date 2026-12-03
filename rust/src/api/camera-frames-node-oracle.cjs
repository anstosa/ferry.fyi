"use strict";

const assert = require("node:assert/strict");
const { readFileSync } = require("node:fs");
const path = require("node:path");
const process = require("node:process");
const { compileFunction } = require("node:vm");

const express = require("express");
const request = require("supertest");
const ts = require("typescript");

const HERE = path.dirname(require.resolve("./camera-frames-node-oracle.cjs"));
const REPOSITORY_ROOT = path.resolve(HERE, "../../..");
const WSF_STATUS = { coreReady: true, offline: false, warming: false };

let activeCase;
let observedTrackerReads = [];

// transpile one exact typescript module with explicit inert dependencies
function loadTypeScript(relativePath, dependencies) {
  const filename = path.join(REPOSITORY_ROOT, relativePath);
  const result = ts.transpileModule(readFileSync(filename, "utf8"), {
    compilerOptions: {
      esModuleInterop: true,
      module: ts.ModuleKind.CommonJS,
      target: ts.ScriptTarget.ES2022,
    },
    fileName: filename,
    reportDiagnostics: true,
  });
  // reject syntax errors in the current source
  if (result.diagnostics?.length) {
    throw new Error(
      result.diagnostics
        .map((diagnostic) =>
          ts.flattenDiagnosticMessageText(diagnostic.messageText, "\n")
        )
        .join("\n")
    );
  }
  const module = { exports: {} };
  const exports = module.exports;
  // admit only reviewed module dependencies
  function load(specifier) {
    if (!Object.hasOwn(dependencies, specifier)) {
      throw new Error(`unreviewed oracle dependency: ${specifier}`);
    }
    return dependencies[specifier];
  }
  compileFunction(
    result.outputText,
    ["exports", "require", "module", "__filename", "__dirname"],
    { filename }
  )(exports, load, module, filename, path.dirname(filename));
  return module.exports;
}

const cameras = new Map([
  ["9172", { id: "9172", image: { url: "https://example.invalid/9172.jpg" } }],
  ["9173", { id: "9173", image: { url: "https://example.invalid/9173.jpg" } }],
]);

// construct one canonical frame status for a selected camera
function frameStatus(camera, frameUpdatedAt) {
  return {
    cameraId: camera.id,
    checkedAt: 110,
    error: null,
    frameToken: `token-${camera.id}`,
    frameUpdatedAt,
    imageUrl: camera.image.url,
    isStale: false,
  };
}

// build the tracker's keyed response without widening camera selection
function framesForSelected(selected) {
  const frames = {};
  // retain the tracker's record overwrite behavior for duplicate camera ids
  for (const camera of selected) {
    const frameUpdatedAt =
      activeCase.frameState === "null" ? null : camera.id === "9173" ? 80 : 100;
    frames[camera.id] = frameStatus(camera, frameUpdatedAt);
  }
  return frames;
}

const cameraFrameEffects = {
  // expose only the already-resolved cameras supplied to the frame tracker
  async getCameraFrameStatuses(selected) {
    observedTrackerReads.push(selected.map(({ id }) => id));
    // preserve shared error middleware behavior for a rejected tracker effect
    if (activeCase.trackerState === "error") {
      throw new Error("private camera frame detail");
    }
    return framesForSelected(selected);
  },
};

const cameraService = loadTypeScript("server/services/public/cameras.ts", {
  "~/lib/cameraFrames": cameraFrameEffects,
  "~/lib/cameraLineDetection": {
    getCameraLineDetections() {
      throw new Error("line detection reached by frame oracle");
    },
    getLineDetectionCameraIds() {
      throw new Error("line detection selection reached by frame oracle");
    },
  },
  "~/models/Camera": {
    Camera: {
      getByIndex(cameraId) {
        return cameras.get(cameraId);
      },
    },
  },
});

const cameraController = loadTypeScript("server/controllers/api/cameras.ts", {
  "~/services/public/cameras": cameraService,
  express,
});

const httpApiPolicy = loadTypeScript("server/lib/httpApiPolicy.ts", {
  "./wsf/api": { getWsfStatus: () => WSF_STATUS },
  cors: require("cors"),
  "express-rate-limit": require("express-rate-limit"),
  "shared/lib/sailingRecommendationResponse": {
    unavailableRecommendation() {
      throw new Error("recommendation helper called by camera frame oracle");
    },
  },
});
const { httpCachePolicy } = loadTypeScript("server/lib/httpCachePolicy.ts", {});

// mount the actual public camera router behind current API middleware
function createApp() {
  const app = express();
  app.set("etag", "strong");
  app.use(httpCachePolicy);
  app.use("/api", httpApiPolicy.wrapApiResponse);
  app.use("/api/cameras", cameraController.cameraRouter);
  app.use(httpApiPolicy.apiErrorHandler);
  return app;
}

// parse one cross-language fixture without widening its schema
function readCases() {
  const lines = readFileSync(path.join(HERE, "camera_frame_cases.tsv"), "utf8")
    .trimEnd()
    .split("\n");
  const header = lines.shift();
  assert.equal(
    header,
    "case\tmethod\tpath\ttracker_state\tframe_state\tselected_ids\tstatus\tx_robots_tag\tbody_kind\tenvelope\tsource_updated_at"
  );
  // bind every declared fixture column
  return lines.map((line) => {
    const fields = line.split("\t");
    assert.equal(fields.length, 11);
    const [
      name,
      method,
      requestPath,
      trackerState,
      frameState,
      selectedIds,
      status,
      xRobotsTag,
      bodyKind,
      envelope,
      sourceUpdatedAt,
    ] = fields;
    return {
      bodyKind,
      envelope,
      frameState,
      method,
      name,
      requestPath,
      selectedIds,
      sourceUpdatedAt,
      status: Number(status),
      trackerState,
      xRobotsTag,
    };
  });
}

// compare actual current controller and service closures with every frame fixture
async function main() {
  const app = createApp();
  const cases = readCases();
  // execute one isolated synthetic request per fixture row
  for (const scenario of cases) {
    activeCase = scenario;
    observedTrackerReads = [];
    const agent = request(app);
    const send =
      scenario.method === "GET"
        ? agent.get.bind(agent)
        : agent.head.bind(agent);
    const response = await send(scenario.requestPath).expect(scenario.status);
    assert.equal(observedTrackerReads.length, 1, scenario.name);
    assert.deepEqual(
      observedTrackerReads[0],
      scenario.selectedIds === "-" ? [] : scenario.selectedIds.split(","),
      scenario.name
    );
    assert.equal(
      response.headers["content-type"],
      "application/json; charset=utf-8"
    );
    assert.equal(response.headers["cache-control"], "no-store");
    assert.equal(response.headers["cdn-cache-control"], "no-store");
    assert.equal(response.headers["surrogate-control"], "no-store");
    assert.equal(
      response.headers["x-robots-tag"],
      scenario.xRobotsTag === "-" ? undefined : scenario.xRobotsTag
    );
    assert.ok(Number(response.headers["content-length"]) > 0, scenario.name);
    // head preserves the serialized response length while suppressing its body
    if (scenario.method === "HEAD") {
      assert.equal(response.text ?? "", "", scenario.name);
      continue;
    }
    const body =
      scenario.bodyKind === "internal-error"
        ? { error: "internal_error" }
        : {
            frames: framesForSelected(
              observedTrackerReads[0].map((cameraId) => cameras.get(cameraId))
            ),
            sourceUpdatedAt:
              scenario.sourceUpdatedAt === "null"
                ? null
                : Number(scenario.sourceUpdatedAt),
          };
    const envelope =
      scenario.envelope === "error-handler"
        ? { body, wsfStatus: WSF_STATUS }
        : { wsfStatus: WSF_STATUS, body };
    assert.deepEqual(response.body, envelope, scenario.name);
  }
  process.stdout.write(`node camera frame parity: ${cases.length} cases\n`);
}

// surface the exact oracle failure
main().catch((error) => {
  process.stderr.write(`${error.stack}\n`);
  process.exitCode = 1;
});
