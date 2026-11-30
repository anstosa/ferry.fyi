"use strict";

const assert = require("node:assert/strict");
const { readFileSync } = require("node:fs");
const path = require("node:path");
const process = require("node:process");
const { compileFunction } = require("node:vm");

const express = require("express");
const request = require("supertest");
const ts = require("typescript");

const HERE = path.dirname(require.resolve("./terminals-node-oracle.cjs"));
const REPOSITORY_ROOT = path.resolve(HERE, "../../..");
const ROOT_DOCK = { latitude: 47.62, longitude: -122.32 };
const MATE_DOCK = { latitude: 47.63, longitude: -122.52 };
const BASE_TERMINAL = {
  abbreviation: "TT",
  bulletins: [],
  cameras: [],
  hasElevator: false,
  hasFood: false,
  hasOverheadLoading: false,
  hasRestroom: true,
  hasWaitingRoom: true,
  id: "7",
  info: {},
  location: {
    address: { city: "Seattle" },
    latitude: 47.6,
    longitude: -122.33,
  },
  mates: [
    {
      abbreviation: "MT",
      bulletins: [],
      cameras: [],
      hasElevator: false,
      hasFood: false,
      hasOverheadLoading: false,
      hasRestroom: true,
      hasWaitingRoom: true,
      id: "3",
      info: {},
      location: {
        address: { city: "Bainbridge Island" },
        latitude: 47.61,
        longitude: -122.5,
      },
      name: "Fixture Mate",
      popularity: 1,
      waitTimes: [],
    },
  ],
  name: "Fixture Terminal",
  popularity: 2,
  routes: {
    1: {
      abbreviation: "TT-MT",
      crossingTime: 35,
      date: "2026-11-23",
      description: "Fixture route",
      id: "1",
      terminalIds: ["7", "3"],
    },
  },
  waitTimes: [],
};

let activeCase;
let observedAllReads = 0;
let observedDetailReads = [];
let observedDockReads = 0;
let observedWarnings = [];

// transpile one exact typescript module with explicit inert dependencies
function loadTypeScript(relativePath, dependencies) {
  const filename = path.join(REPOSITORY_ROOT, relativePath);
  const result = ts.transpileModule(readFileSync(filename, "utf8"), {
    compilerOptions: {
      esModuleInterop: true,
      module: ts.ModuleKind.CommonJS,
      resolveJsonModule: true,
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

// detach one terminal fixture from prior recursive projection
function terminalFixture() {
  return JSON.parse(JSON.stringify(BASE_TERMINAL));
}

const terminalModel = {
  // expose only the directory read used by the public list service
  async getAll() {
    observedAllReads += 1;
    // reject with private detail for the ordinary error boundary
    if (activeCase.modelState === "error") {
      throw new Error("private terminal database detail");
    }
    return { 7: { serialize: terminalFixture } };
  },
  // expose only the keyed lookup used by terminal detail
  async getByIndex(terminalId) {
    observedDetailReads.push(terminalId);
    // reject with private detail for the ordinary error boundary
    if (activeCase.modelState === "error") {
      throw new Error("private terminal database detail");
    }
    return activeCase.modelState === "available"
      ? { serialize: terminalFixture }
      : null;
  },
};

const terminalLocations = loadTypeScript("server/lib/terminalLocations.ts", {
  "shared/contracts/terminalLocations": {
    isTerminalPoint(value) {
      return Boolean(value);
    },
  },
  "shared/data/terminals.json": {},
});

const terminalLocationService = {
  // expose only the optional dock read used by the public service
  async getDocks() {
    observedDockReads += 1;
    // reject optional storage without exposing its detail
    if (activeCase.dockState === "error") {
      throw new Error("private dock database detail");
    }
    return { 3: MATE_DOCK, 7: ROOT_DOCK };
  },
};

const terminalService = loadTypeScript("server/services/public/terminals.ts", {
  "shared/lib/objects": { entries: Object.entries },
  "~/lib/logger": {
    warn(message) {
      observedWarnings.push(message);
    },
  },
  "~/lib/terminalLocations": {
    applyTerminalDocks: terminalLocations.applyTerminalDocks,
    terminalLocationService,
  },
  "~/lib/wsf/api": { getWsfStatus },
  "~/models/Route": {
    Route: {
      getByIndex() {
        throw new Error("route lookup reached by terminal oracle");
      },
      getByTerminalId() {
        throw new Error("route directory reached by terminal oracle");
      },
    },
  },
  "~/models/Terminal": { Terminal: terminalModel },
});

const terminalController = loadTypeScript(
  "server/controllers/api/terminals.ts",
  {
    "~/services/public/bulletins": {
      getPublicBulletinFreshness() {
        throw new Error("bulletin read reached by terminal oracle");
      },
      refreshPublicBulletins() {
        throw new Error("bulletin refresh reached by terminal oracle");
      },
    },
    "~/services/public/terminals": terminalService,
    express,
  }
);

const httpApiPolicy = loadTypeScript("server/lib/httpApiPolicy.ts", {
  "./wsf/api": { getWsfStatus },
  cors: require("cors"),
  "express-rate-limit": require("express-rate-limit"),
  "shared/lib/sailingRecommendationResponse": {
    unavailableRecommendation() {
      throw new Error("recommendation helper called by terminal oracle");
    },
  },
});

const { httpCachePolicy } = loadTypeScript("server/lib/httpCachePolicy.ts", {});

// mount only the actual boundaries reached by public terminal get routes
function createApp() {
  const app = express();
  app.set("etag", "strong");
  app.use(httpCachePolicy);
  app.use("/api", httpApiPolicy.wrapApiResponse);
  app.use("/api/terminals", terminalController.terminalRouter);
  app.use(httpApiPolicy.apiErrorHandler);
  return app;
}

// parse one cross-language fixture without widening its schema
function readCases() {
  const lines = readFileSync(path.join(HERE, "terminals_cases.tsv"), "utf8")
    .trimEnd()
    .split("\n");
  const header = lines.shift();
  assert.equal(
    header,
    "case\tmethod\tpath\toperation\tcore_ready\tmodel_state\tdock_state\tstatus\tx_robots_tag\tbody_kind\tenvelope"
  );
  // bind every declared fixture column
  return lines.map((line) => {
    const fields = line.split("\t");
    assert.equal(fields.length, 11);
    const [
      name,
      method,
      requestPath,
      operation,
      coreReady,
      modelState,
      dockState,
      status,
      xRobotsTag,
      bodyKind,
      envelope,
    ] = fields;
    return {
      bodyKind,
      coreReady: coreReady === "1",
      dockState,
      envelope,
      method,
      modelState,
      name,
      operation,
      requestPath,
      status: Number(status),
      xRobotsTag,
    };
  });
}

// project the reviewed terminal fixture without reusing the implementation
function expectedTerminal(overlaid) {
  const terminal = terminalFixture();
  // retain original coordinates when optional dock storage failed
  if (!overlaid) {
    return terminal;
  }
  return {
    ...terminal,
    location: { ...terminal.location, ...ROOT_DOCK },
    mates: terminal.mates.map((mate) => ({
      ...mate,
      location: { ...mate.location, ...MATE_DOCK },
    })),
  };
}

// derive the exact route body from one reviewed fixture row
function expectedBody(scenario) {
  switch (scenario.bodyKind) {
    case "directory-original":
      return { 7: expectedTerminal(false) };
    case "directory-overlaid":
      return { 7: expectedTerminal(true) };
    case "internal-error":
      return { error: "internal_error" };
    case "not-found":
      return { error: "resource_not_found" };
    case "terminal-original":
      return expectedTerminal(false);
    case "terminal-overlaid":
      return expectedTerminal(true);
    case "warming":
      return { status: "warming" };
    default:
      throw new Error(`unknown terminal body kind: ${scenario.bodyKind}`);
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
    observedDockReads = 0;
    observedWarnings = [];
    const agent = request(app);
    const send =
      scenario.method === "GET"
        ? agent.get.bind(agent)
        : agent.head.bind(agent);
    const response = await send(scenario.requestPath).expect(scenario.status);
    assert.equal(
      observedAllReads,
      scenario.operation === "list" ? 1 : 0,
      scenario.name
    );
    assert.deepEqual(
      observedDetailReads,
      scenario.operation === "detail"
        ? [scenario.requestPath.split("/").at(-1)]
        : [],
      scenario.name
    );
    const shouldReadDocks = scenario.modelState === "available";
    assert.equal(observedDockReads, shouldReadDocks ? 1 : 0, scenario.name);
    assert.deepEqual(
      observedWarnings,
      scenario.dockState === "error"
        ? ["Terminal dock overrides unavailable; using WSF locations"]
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
  process.stdout.write(`node terminal parity: ${cases.length} cases\n`);
}

// surface the exact oracle failure
main().catch((error) => {
  process.stderr.write(`${error.stack}\n`);
  process.exitCode = 1;
});
