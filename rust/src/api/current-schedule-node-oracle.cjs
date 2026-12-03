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
  require.resolve("./current-schedule-node-oracle.cjs")
);
const REPOSITORY_ROOT = path.resolve(HERE, "../../..");
const WSF_STATUS = { coreReady: true, offline: false, warming: false };
const SCHEDULE = {
  date: "2026-07-15",
  key: "7-8-2026-07-15",
  mateId: "8",
  slots: [],
  terminalId: "7",
  validRange: null,
};

let activeCase;
let observedDateCalls = 0;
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

const scheduleService = {
  // expose only the current asynchronous read used by get and head
  async getPublicSchedule(input) {
    observedReads.push(input);
    // reject with private detail for the ordinary error boundary
    if (activeCase.result === "error") {
      throw new Error("private schedule database detail");
    }
    // return one projected schedule fixture
    if (activeCase.result === "available") {
      return { schedule: SCHEDULE, status: "available", timestamp: 42 };
    }
    return { status: activeCase.result };
  },
  // fail if the current get path reaches the cache-only post service
  getCachedPublicSchedule() {
    throw new Error("cache-only post service called by current get oracle");
  },
};

const scheduleController = loadTypeScript(
  "server/controllers/api/schedule.ts",
  {
    "~/lib/wsf/date": {
      toWsfDate() {
        observedDateCalls += 1;
        return "2026-07-15";
      },
    },
    "~/services/public/schedules": scheduleService,
    express,
  }
);

const httpApiPolicy = loadTypeScript("server/lib/httpApiPolicy.ts", {
  "./wsf/api": { getWsfStatus: () => WSF_STATUS },
  cors: require("cors"),
  "express-rate-limit": require("express-rate-limit"),
  "shared/lib/sailingRecommendationResponse": {
    unavailableRecommendation() {
      throw new Error("recommendation helper called by schedule oracle");
    },
  },
});

const { httpCachePolicy } = loadTypeScript("server/lib/httpCachePolicy.ts", {});

// build only the actual boundaries reached by this public route
function createApp() {
  const app = express();
  app.set("etag", "strong");
  app.use(httpCachePolicy);
  app.use("/api", httpApiPolicy.wrapApiResponse);
  app.use("/api/schedule", scheduleController.scheduleRouter);
  app.use(httpApiPolicy.apiErrorHandler);
  return app;
}

// parse one cross-language fixture without widening its schema
function readCases(filename) {
  const lines = readFileSync(path.join(HERE, filename), "utf8")
    .trimEnd()
    .split("\n");
  const header = lines.shift();
  assert.equal(
    header,
    "case\tmethod\tpath\tservice_date\tdefault_date_calls\tresult\tstatus\tcontent_length\tx_robots_tag\tbody"
  );
  // bind every declared fixture column
  return lines.map((line) => {
    const fields = line.split("\t");
    assert.equal(fields.length, 10);
    const [
      name,
      method,
      requestPath,
      serviceDate,
      defaultDateCalls,
      result,
      status,
      contentLength,
      xRobotsTag,
      body,
    ] = fields;
    return {
      body,
      contentLength,
      defaultDateCalls: Number(defaultDateCalls),
      method,
      name,
      requestPath,
      result,
      serviceDate,
      status: Number(status),
      xRobotsTag,
    };
  });
}

// compare actual current node modules with every shared fixture row
async function main() {
  const app = createApp();
  const currentCases = readCases("current_schedule_cases.tsv");
  const datedCases = readCases("dated_schedule_cases.tsv");
  const cases = [...currentCases, ...datedCases];
  // execute one isolated synthetic request per case
  for (const scenario of cases) {
    activeCase = scenario;
    observedDateCalls = 0;
    observedReads = [];
    const agent = request(app);
    const send =
      scenario.method === "GET"
        ? agent.get.bind(agent)
        : agent.head.bind(agent);
    const response = await send(scenario.requestPath).expect(scenario.status);
    assert.equal(observedDateCalls, scenario.defaultDateCalls, scenario.name);
    assert.deepEqual(
      observedReads,
      [{ arrivingId: "8", date: scenario.serviceDate, departingId: "7" }],
      scenario.name
    );
    assert.equal(
      response.headers["content-type"],
      "application/json; charset=utf-8"
    );
    assert.equal(response.headers["cache-control"], "no-store");
    assert.equal(response.headers["cdn-cache-control"], "no-store");
    assert.equal(response.headers["surrogate-control"], "no-store");
    assert.equal(response.headers["content-length"], scenario.contentLength);
    assert.equal(
      response.headers["x-robots-tag"],
      scenario.xRobotsTag === "-" ? undefined : scenario.xRobotsTag
    );
    assert.equal(
      response.text ?? "",
      scenario.body === "@empty" ? "" : scenario.body,
      scenario.name
    );
  }
  process.stdout.write(
    `node schedule parity: ${currentCases.length} current + ${datedCases.length} dated cases\n`
  );
}

// surface the exact oracle failure
main().catch((error) => {
  process.stderr.write(`${error.stack}\n`);
  process.exitCode = 1;
});
