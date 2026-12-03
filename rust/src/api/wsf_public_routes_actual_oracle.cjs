"use strict";

const assert = require("node:assert/strict");
const { readFileSync } = require("node:fs");
const path = require("node:path");
const { compileFunction } = require("node:vm");

const express = require("express");
const request = require("supertest");
const ts = require("typescript");

const HERE = path.dirname(
  require.resolve("./wsf_public_routes_actual_oracle.cjs")
);
const ROOT = path.resolve(HERE, "../../..");
const WSF_STATUS = { coreReady: true, offline: false, warming: false };
const liveTerminalDirectory = {
  // serialize one pre-storage terminal revision
  7: { serialize: () => ({ id: "7" }) },
};
let releaseDockLookup;
let reportDockLookupStarted;
// expose the point after getAll and before live directory enumeration
const dockLookupStarted = new Promise((resolve) => {
  reportDockLookupStarted = resolve;
});
// suspend optional storage until the live directory changes
const dockLookup = new Promise((resolve) => {
  releaseDockLookup = resolve;
});

// transpile one exact source module with reviewed inert dependencies
function loadTypeScript(relativePath, dependencies) {
  const filename = path.join(ROOT, relativePath);
  const result = ts.transpileModule(readFileSync(filename, "utf8"), {
    compilerOptions: {
      esModuleInterop: true,
      module: ts.ModuleKind.CommonJS,
      target: ts.ScriptTarget.ES2022,
    },
    fileName: filename,
    reportDiagnostics: true,
  });
  // fail on current source syntax drift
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
  // admit only the explicit dependencies below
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
  )(module.exports, load, module, filename, path.dirname(filename));
  return module.exports;
}

const terminalController = loadTypeScript(
  "server/controllers/api/terminals.ts",
  {
    "~/services/public/bulletins": {
      getPublicBulletinFreshness: () => ({ sourceUpdatedAt: 123 }),
      refreshPublicBulletins: async () => undefined,
    },
    "~/services/public/terminals": {
      getPublicTerminal: async () => ({
        status: "available",
        terminal: { id: "7" },
      }),
      getPublicTerminals: async () => ({ 7: { id: "7" } }),
    },
    express,
  }
);
const terminalService = loadTypeScript("server/services/public/terminals.ts", {
  "shared/lib/objects": { entries: Object.entries },
  // suppress the unused fallback logger in the successful fixture
  "~/lib/logger": { warn: () => undefined },
  "~/lib/terminalLocations": {
    // preserve the serialized terminal while docks remain empty
    applyTerminalDocks: (terminal) => terminal,
    terminalLocationService: {
      // report and suspend the actual optional dock read
      getDocks: () => {
        reportDockLookupStarted();
        return dockLookup;
      },
    },
  },
  // retain the unused detail readiness dependency
  "~/lib/wsf/api": { getWsfStatus: () => WSF_STATUS },
  "~/models/Route": { Route: {} },
  "~/models/Terminal": {
    // return one live object matching CacheableModel.getAll
    Terminal: { getAll: async () => liveTerminalDirectory },
  },
});
const vesselController = loadTypeScript("server/controllers/api/vessels.ts", {
  "~/lib/wsf/updateVessels": { updateVesselStatus: async () => undefined },
  "~/services/public/vessels": {
    getPublicVessel: async () => ({ status: "available", vessel: { id: "8" } }),
    getPublicVessels: async () => ({ 8: { id: "8" } }),
    getPublicVesselSnapshot: async () => ({
      sourceUpdatedAt: null,
      vessels: {},
    }),
  },
  express,
});
const cameraService = loadTypeScript("server/services/public/cameras.ts", {
  "~/lib/cameraFrames": {
    getCameraFrameStatuses: async () => ({}),
  },
  "~/lib/cameraLineDetection": {
    // return exact source-shaped cached successes and one getEmptyStatus miss
    getCameraLineDetections: async (cameraIds) =>
      Object.fromEntries(
        cameraIds.map((cameraId) => [
          cameraId,
          cameraId === "1233"
            ? {
                areaStates: [],
                cameraId,
                checkedAt: 120,
                error: "No cached line detection status",
                imageUrl: `https://example.invalid/${cameraId}.jpg`,
                reviewed: true,
              }
            : {
                areaStates: [],
                cameraId,
                imageUrl: `https://example.invalid/${cameraId}.jpg`,
                reviewed: true,
                checkedAt: 120,
                error: null,
              },
        ])
      ),
    getLineDetectionCameraIds: () => ["10266", "1233", "01", "C"],
  },
  "~/models/Camera": {
    Camera: { getByIndex: () => null },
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
      throw new Error("unreachable recommendation helper");
    },
  },
});
const { httpCachePolicy } = loadTypeScript("server/lib/httpCachePolicy.ts", {});

// mount the exact current controllers and ordinary API wrapper offline
function createApp() {
  const app = express();
  app.set("etag", "strong");
  app.use(httpCachePolicy);
  app.use("/api", httpApiPolicy.wrapApiResponse);
  app.use("/api/terminals", terminalController.terminalRouter);
  app.use("/api/vessels", vesselController.vesselRouter);
  app.use("/api/cameras", cameraController.cameraRouter);
  app.use(httpApiPolicy.apiErrorHandler);
  return app;
}

// capture representative source bytes and implicit-head behavior
async function main() {
  const terminalDirectory = terminalService.getPublicTerminals();
  await dockLookupStarted;
  // the source enumerates the live Terminal object only after dock storage settles
  delete liveTerminalDirectory[7];
  // serialize one post-storage terminal revision
  liveTerminalDirectory[5] = { serialize: () => ({ id: "5" }) };
  releaseDockLookup({});
  assert.deepEqual(await terminalDirectory, { 5: { id: "5" } });

  const app = createApp();
  const cases = [
    {
      expected: JSON.stringify({ wsfStatus: WSF_STATUS, body: { id: "7" } }),
      name: "terminal",
      url: "/api/terminals/7",
    },
    {
      expected: JSON.stringify({
        wsfStatus: WSF_STATUS,
        body: { sourceUpdatedAt: null, vessels: {} },
      }),
      name: "vessel-snapshot",
      url: "/api/vessels/snapshot",
    },
    {
      expected: JSON.stringify({
        wsfStatus: WSF_STATUS,
        body: { frames: {}, sourceUpdatedAt: null },
      }),
      name: "camera-frames",
      url: "/api/cameras/frames",
    },
    {
      expected:
        '{"wsfStatus":{"coreReady":true,"offline":false,"warming":false},"body":{"1233":{"areaStates":[],"cameraId":"1233","checkedAt":120,"error":"No cached line detection status","imageUrl":"https://example.invalid/1233.jpg","reviewed":true},"10266":{"areaStates":[],"cameraId":"10266","imageUrl":"https://example.invalid/10266.jpg","reviewed":true,"checkedAt":120,"error":null},"01":{"areaStates":[],"cameraId":"01","imageUrl":"https://example.invalid/01.jpg","reviewed":true,"checkedAt":120,"error":null},"C":{"areaStates":[],"cameraId":"C","imageUrl":"https://example.invalid/C.jpg","reviewed":true,"checkedAt":120,"error":null}}}',
      name: "camera-line-mixed-width-and-miss",
      url: "/api/cameras/line-detection?ids=10266,1233,01,C",
    },
    {
      expected: JSON.stringify({
        wsfStatus: WSF_STATUS,
        body: { sourceUpdatedAt: 123 },
      }),
      name: "bulletin-freshness",
      url: "/api/terminals/bulletins/freshness",
    },
  ];
  // use actual response serialization for every reviewed route
  for (const { expected, name, url } of cases) {
    const response = await request(app).get(url).expect(200);
    assert.equal(response.text, expected, name);
    const head = await request(app).head(url).expect(200);
    assert.equal(head.text ?? "", "", name);
    assert.equal(
      Number(head.headers["content-length"]),
      Buffer.byteLength(expected),
      name
    );
    process.stdout.write(`WSF_PUBLIC_ROUTE\t${name}\t${expected}\n`);
  }
}

main().catch((error) => {
  process.stderr.write(`${error.stack}\n`);
  process.exitCode = 1;
});
