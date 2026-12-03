"use strict";

const assert = require("node:assert/strict");
const { readFileSync } = require("node:fs");
const path = require("node:path");
const process = require("node:process");
const { compileFunction } = require("node:vm");

const express = require("express");
const request = require("supertest");
const ts = require("typescript");

const HERE = path.dirname(
  require.resolve("./camera-line-detection-node-oracle.cjs")
);
const REPOSITORY_ROOT = path.resolve(HERE, "../../..");
const WSF_STATUS = { coreReady: true, offline: false, warming: false };
const CONFIGURED_IDS = [
  "9164",
  "9166",
  ...Array.from(
    { length: 30 },
    (_value, index) => `C${String(index + 1).padStart(2, "0")}`
  ),
];

let activeCase;
let observedReads = [];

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

// build one cached-only status without optional detector detail
function detectionStatus(cameraId, state) {
  const noCache = state === "no-cache";
  return {
    areaStates: [
      {
        areaId: `${cameraId}-queue`,
        label: "Holding lane",
        state: noCache ? "empty" : "full",
        type: "queue_lane",
      },
    ],
    cameraId,
    checkedAt: 120,
    error: noCache ? "No cached line detection status" : null,
    imageUrl: `https://example.invalid/${cameraId}.jpg`,
    reviewed: true,
  };
}

// build the exact keyed response from one already-selected camera list
function responseFor(cameraIds, state) {
  return Object.fromEntries(
    cameraIds.map((cameraId) => [cameraId, detectionStatus(cameraId, state)])
  );
}

const lineDetectionEffects = {
  // expose the exact cached-only service read and fixed public options
  async getCameraLineDetections(cameraIds, options) {
    observedReads.push({ cameraIds: [...cameraIds], options: { ...options } });
    // preserve shared error middleware behavior for a rejected cache effect
    if (activeCase.readState === "error") {
      throw new Error("private line detection cache detail");
    }
    return responseFor(cameraIds, activeCase.readState);
  },
  // return the reviewed configured set, excluding disabled 9162
  getLineDetectionCameraIds() {
    return [...CONFIGURED_IDS];
  },
};

const cameraService = loadTypeScript("server/services/public/cameras.ts", {
  "~/lib/cameraFrames": {
    getCameraFrameStatuses() {
      throw new Error("camera frame tracker reached by line detection oracle");
    },
  },
  "~/lib/cameraLineDetection": lineDetectionEffects,
  "~/models/Camera": {
    Camera: {
      getByIndex() {
        throw new Error("camera model reached by line detection oracle");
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
      throw new Error("recommendation helper called by line detection oracle");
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
  const lines = readFileSync(
    path.join(HERE, "camera_line_detection_cases.tsv"),
    "utf8"
  )
    .trimEnd()
    .split("\n");
  const header = lines.shift();
  assert.equal(
    header,
    "case\tmethod\tpath\tread_state\tselected_ids\tread_calls\tstatus\tx_robots_tag\tbody_kind\tenvelope"
  );
  // bind every declared fixture column
  return lines.map((line) => {
    const fields = line.split("\t");
    assert.equal(fields.length, 10);
    const [
      name,
      method,
      requestPath,
      readState,
      selectedIds,
      readCalls,
      status,
      xRobotsTag,
      bodyKind,
      envelope,
    ] = fields;
    return {
      bodyKind,
      envelope,
      method,
      name,
      readCalls: Number(readCalls),
      readState,
      requestPath,
      selectedIds,
      status: Number(status),
      xRobotsTag,
    };
  });
}

// expand one compact selected-id expectation from the fixture
function expectedSelectedIds(token) {
  if (token === "-") return [];
  if (token === "default25") return CONFIGURED_IDS.slice(0, 25);
  if (token === "capped25") {
    return Array.from(
      { length: 25 },
      (_value, index) => `C${String(index + 1).padStart(2, "0")}`
    );
  }
  return token.split(",");
}

// compare actual current controller and service closures with every fixture
async function main() {
  const app = createApp();
  const cases = readCases();
  // execute one isolated synthetic request per fixture row
  for (const scenario of cases) {
    activeCase = scenario;
    observedReads = [];
    const agent = request(app);
    const send =
      scenario.method === "GET"
        ? agent.get.bind(agent)
        : agent.head.bind(agent);
    const response = await send(scenario.requestPath).expect(scenario.status);
    assert.equal(observedReads.length, scenario.readCalls, scenario.name);
    const selectedIds = expectedSelectedIds(scenario.selectedIds);
    // successful selection reaches only the cached-only public service options
    if (scenario.readCalls > 0) {
      assert.deepEqual(observedReads[0], {
        cameraIds: selectedIds,
        options: { includeDetections: false, refresh: false },
      });
    }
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
    // head retains semantic headers but suppresses the serialized body
    if (scenario.method === "HEAD") {
      assert.equal(response.text ?? "", "", scenario.name);
      continue;
    }
    let body;
    // reconstruct only the reviewed public body class for this row
    if (scenario.bodyKind === "invalid-ids") {
      const requestInvalids = scenario.requestPath.includes("9162")
        ? ["9162"]
        : ["bad"];
      body = { error: "Invalid camera ids", invalidCameraIds: requestInvalids };
    } else if (scenario.bodyKind === "internal-error") {
      body = { error: "internal_error" };
    } else {
      body = responseFor(selectedIds, scenario.readState);
    }
    const envelope =
      scenario.envelope === "error-handler"
        ? { body, wsfStatus: WSF_STATUS }
        : { wsfStatus: WSF_STATUS, body };
    assert.deepEqual(response.body, envelope, scenario.name);
    assert.doesNotMatch(JSON.stringify(response.body), /detections/i);
  }
  process.stdout.write(
    `node camera line detection parity: ${cases.length} cases\n`
  );
}

// surface the exact oracle failure
main().catch((error) => {
  process.stderr.write(`${error.stack}\n`);
  process.exitCode = 1;
});
