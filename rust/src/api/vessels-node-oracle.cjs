"use strict";

const assert = require("node:assert/strict");
const { readFileSync } = require("node:fs");
const path = require("node:path");
const process = require("node:process");
const { compileFunction } = require("node:vm");

const express = require("express");
const request = require("supertest");
const ts = require("typescript");

const HERE = path.dirname(require.resolve("./vessels-node-oracle.cjs"));
const REPOSITORY_ROOT = path.resolve(HERE, "../../..");
const BASE_VESSEL = {
  abbreviation: "FV",
  beam: "80 ft",
  classId: "fixture",
  hasCarDeckRestroom: false,
  hasElevator: false,
  hasGalley: false,
  hasRestroom: true,
  hasWiFi: false,
  horsepower: 8000,
  id: "8",
  inMaintenance: false,
  info: {},
  inService: true,
  isAdaAccessible: true,
  maxClearance: 12,
  name: "Fixture Vessel 8",
  passengerCapacity: 500,
  speed: 15,
  tallVehicleCapacity: 15,
  vehicleCapacity: 80,
  vesselWatchUrl: "https://example.invalid/vessel/8",
  weight: 500,
  yearBuilt: 2010,
};

let activeCase;
let observedAllReads = 0;
let observedDetailReads = [];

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

// return the status observed by both service and response middleware
function getWsfStatus() {
  return {
    coreReady: activeCase?.coreReady ?? true,
    offline: false,
    warming: false,
  };
}

// parse one synthetic model timestamp without widening accepted values
function statusTime(value) {
  switch (value) {
    case "inf":
      return Number.POSITIVE_INFINITY;
    case "missing":
      return undefined;
    case "nan":
      return Number.NaN;
    default:
      return Number(value);
  }
}

// build one exact public vessel fixture for a keyed model row
function vesselFixture(id) {
  return {
    ...BASE_VESSEL,
    id,
    name: `Fixture Vessel ${id}`,
    vesselWatchUrl: `https://example.invalid/vessel/${id}`,
  };
}

// build the fake model effects read by the actual public service closure
function modelRows() {
  const values = activeCase.statusTimes.split(",");
  return Object.fromEntries(
    values.map((value, index) => {
      const id = String(index + 8);
      const vessel = vesselFixture(id);
      const statusUpdatedAt = statusTime(value);
      return [
        id,
        {
          serialize: () => vessel,
          ...(typeof statusUpdatedAt === "undefined"
            ? {}
            : { statusUpdatedAt }),
        },
      ];
    })
  );
}

const vesselModel = {
  // expose only the complete fleet read used by list and snapshot
  async getAll() {
    observedAllReads += 1;
    // reject with private detail for the ordinary error boundary
    if (activeCase.serviceState === "error") {
      throw new Error("private vessel database detail");
    }
    return modelRows();
  },
  // expose only the keyed lookup used by vessel detail
  async getByIndex(vesselId) {
    observedDetailReads.push(vesselId);
    // reject with private detail for the ordinary error boundary
    if (activeCase.serviceState === "error") {
      throw new Error("private vessel database detail");
    }
    return activeCase.serviceState === "available"
      ? { serialize: () => vesselFixture(vesselId) }
      : null;
  },
};

const vesselService = loadTypeScript("server/services/public/vessels.ts", {
  "shared/lib/objects": { entries: Object.entries },
  "~/lib/wsf/api": { getWsfStatus },
  "~/models/Vessel": { Vessel: vesselModel },
});

const vesselController = loadTypeScript("server/controllers/api/vessels.ts", {
  "~/lib/wsf/updateVessels": {
    updateVesselStatus() {
      throw new Error("refresh effect reached by get vessel oracle");
    },
  },
  "~/services/public/vessels": vesselService,
  express,
});

const httpApiPolicy = loadTypeScript("server/lib/httpApiPolicy.ts", {
  "./wsf/api": { getWsfStatus },
  cors: require("cors"),
  "express-rate-limit": require("express-rate-limit"),
  "shared/lib/sailingRecommendationResponse": {
    unavailableRecommendation() {
      throw new Error("recommendation helper called by vessel oracle");
    },
  },
});

const { httpCachePolicy } = loadTypeScript("server/lib/httpCachePolicy.ts", {});

// mount only the actual boundaries reached by public vessel get routes
function createApp() {
  const app = express();
  app.set("etag", "strong");
  app.use(httpCachePolicy);
  app.use("/api", httpApiPolicy.wrapApiResponse);
  app.use("/api/vessels", vesselController.vesselRouter);
  app.use(httpApiPolicy.apiErrorHandler);
  return app;
}

// parse one cross-language fixture without widening its schema
function readCases() {
  const lines = readFileSync(path.join(HERE, "vessels_cases.tsv"), "utf8")
    .trimEnd()
    .split("\n");
  const header = lines.shift();
  assert.equal(
    header,
    "case\tmethod\tpath\toperation\tcore_ready\tservice_state\tstatus_times\texpected_source\tstatus\tx_robots_tag\tbody_kind\tenvelope"
  );
  // bind every declared fixture column
  return lines.map((line) => {
    const fields = line.split("\t");
    assert.equal(fields.length, 12);
    const [
      name,
      method,
      requestPath,
      operation,
      coreReady,
      serviceState,
      statusTimes,
      expectedSource,
      status,
      xRobotsTag,
      bodyKind,
      envelope,
    ] = fields;
    return {
      bodyKind,
      coreReady: coreReady === "1",
      envelope,
      expectedSource,
      method,
      name,
      operation,
      requestPath,
      serviceState,
      status: Number(status),
      statusTimes,
      xRobotsTag,
    };
  });
}

// derive the exact route body from one reviewed fixture row
function expectedBody(scenario) {
  const vessels =
    scenario.statusTimes === "-"
      ? {}
      : Object.fromEntries(
          scenario.statusTimes.split(",").map((_value, index) => {
            const id = String(index + 8);
            return [id, vesselFixture(id)];
          })
        );
  switch (scenario.bodyKind) {
    case "directory":
      return vessels;
    case "internal-error":
      return { error: "internal_error" };
    case "not-found":
      return { error: "resource_not_found" };
    case "snapshot":
      return {
        sourceUpdatedAt:
          scenario.expectedSource === "null"
            ? null
            : Number(scenario.expectedSource),
        vessels,
      };
    case "vessel":
      return vesselFixture("8");
    case "warming":
      return { status: "warming" };
    default:
      throw new Error(`unknown vessel body kind: ${scenario.bodyKind}`);
  }
}

// compare actual current node modules with every shared fixture row
async function main() {
  const app = createApp();
  const cases = readCases();
  // execute one isolated synthetic request per case
  for (const scenario of cases) {
    activeCase = scenario;
    observedAllReads = 0;
    observedDetailReads = [];
    const agent = request(app);
    const send =
      scenario.method === "GET"
        ? agent.get.bind(agent)
        : agent.head.bind(agent);
    const response = await send(scenario.requestPath).expect(scenario.status);
    assert.equal(
      observedAllReads,
      scenario.operation === "detail" ? 0 : 1,
      scenario.name
    );
    assert.deepEqual(
      observedDetailReads,
      scenario.operation === "detail"
        ? [scenario.requestPath.split("/").at(-1)]
        : [],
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
    // head retains semantic headers but suppresses the serialized body
    if (scenario.method === "HEAD") {
      assert.equal(response.text ?? "", "", scenario.name);
      continue;
    }
    const body = expectedBody(scenario);
    const envelope =
      scenario.envelope === "error-handler"
        ? { body, wsfStatus: getWsfStatus() }
        : { wsfStatus: getWsfStatus(), body };
    assert.deepEqual(response.body, envelope, scenario.name);
  }
  process.stdout.write(`node vessel parity: ${cases.length} cases\n`);
}

// surface the exact oracle failure
main().catch((error) => {
  process.stderr.write(`${error.stack}\n`);
  process.exitCode = 1;
});
