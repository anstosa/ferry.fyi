"use strict";

const assert = require("node:assert/strict");
const { Buffer } = require("node:buffer");
const { readFileSync } = require("node:fs");
const path = require("node:path");
const process = require("node:process");
const { compileFunction } = require("node:vm");

const express = require("express");
const request = require("supertest");
const ts = require("typescript");

const HERE = path.dirname(
  require.resolve("./admin_ad_inventory_node_oracle.cjs")
);
const REPOSITORY_ROOT = path.resolve(HERE, "../../..");
const WSF_STATUS = { coreReady: true, offline: false, warming: false };

let activeCase;
let trace = [];

// transpile one current TypeScript module with reviewed inert dependencies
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
  // fail closed on syntax drift in current source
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
  // admit only dependencies reviewed for this source closure
  function load(specifier) {
    // reject unreviewed imports, including new dynamic service dependencies
    if (!Object.hasOwn(dependencies, specifier)) {
      throw new Error(`unreviewed admin ad inventory dependency: ${specifier}`);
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

// construct one full nested inventory result from the generated wire shape
function inventoryReport() {
  return {
    daily: [
      {
        businessDate: "2026-08-20",
        opportunityCount: "30",
        placementKey: "schedule--3--7",
      },
      {
        businessDate: "2026-08-20",
        opportunityCount: "20",
        placementKey: "home",
      },
    ],
    endDate: "2026-08-20",
    placements: [
      { opportunityCount: "30", placementKey: "schedule--3--7" },
      { opportunityCount: "20", placementKey: "home" },
    ],
    selectedPlacement: {
      hourOfDay: Array.from({ length: 24 }, (_value, hour) => ({
        hour,
        opportunityCount: hour === 8 ? "30" : "0",
      })),
      hourlyDataStartDate: "2026-08-20",
      opportunityCount: "30",
      placementKey: "schedule--3--7",
      weekday: Array.from({ length: 7 }, (_value, index) => ({
        opportunityCount: index === 3 ? "30" : "0",
        weekday: index + 1,
      })),
    },
    startDate: "2026-08-01",
    totalOpportunityCount: "50",
  };
}

// label one exact Express query shape for effect-order assertions
function queryLabel(value) {
  // retain absence separately from every present query value
  if (value === undefined) return "missing";
  // retain repeated query keys as arrays rather than joining them
  if (Array.isArray(value)) return `strings:${value.join(",")}`;
  // retain a single query string without normalization
  if (typeof value === "string") return `string:${value}`;
  return "other";
}

const campaigns = {
  // observe only the controller's exact raw inventory effect request
  async getAdInventoryReport({ endDate, placementKey, startDate }) {
    trace.push(
      `inventory:${queryLabel(startDate)}|${queryLabel(endDate)}|${queryLabel(placementKey)}`
    );
    switch (activeCase.provider) {
      case "report":
        return inventoryReport();
      case "invalid-range":
        throw new Error("Invalid report range");
      case "private":
        throw new Error("private database detail");
      case "nonerror":
        throw "private non-error detail";
      default:
        throw new Error(`unused inventory provider reached: ${activeCase.provider}`);
    }
  },
};

const adminAuthorization = loadTypeScript(
  "server/controllers/api/admin/authorization.ts",
  {
    "~/lib/auth0Admin": {
      // return an owner, mismatch, or retryable user-info failure
      async getAuth0UserInfo(token) {
        assert.equal(token, "validated-token");
        trace.push("owner");
        // preserve both transient attempts before compatibility fallback
        if (activeCase.owner === "unavailable") {
          throw new Error("private user-info detail");
        }
        return {
          email:
            activeCase.owner === "owner"
              ? "ANSTOSA@GMAIL.COM"
              : "other@example.com",
          subject: `auth0|${activeCase.name}`,
        };
      },
      // preserve the no-token compatibility path and unavailable final failure
      async getAuth0UserEmail(subject) {
        assert.equal(subject, `auth0|${activeCase.name}`);
        trace.push("email");
        // fail closed after unavailable user-info attempts
        if (activeCase.owner === "unavailable") {
          throw new Error("private management detail");
        }
        assert.equal(activeCase.owner, "compat");
        return "ANSTOSA@GMAIL.COM";
      },
    },
  }
);

const adsController = loadTypeScript(
  "server/controllers/api/admin/ads.ts",
  {
    "./confirmation": {
      requireTypedConfirmation() {
        return (_request, _response, next) => next();
      },
    },
    "shared/contracts/ads": {
      parseAdPlacementKey() {
        throw new Error("placement parser reached by inventory oracle");
      },
    },
    "~/lib/admin/adCampaigns": campaigns,
    express,
  }
);

const httpApiPolicy = loadTypeScript("server/lib/httpApiPolicy.ts", {
  "./wsf/api": { getWsfStatus: () => WSF_STATUS },
  cors: require("cors"),
  "express-rate-limit": require("express-rate-limit"),
  "shared/lib/sailingRecommendationResponse": {
    unavailableRecommendation() {
      throw new Error("sailing helper reached by inventory oracle");
    },
  },
});

const { httpCachePolicy } = loadTypeScript("server/lib/httpCachePolicy.ts", {});

// publish one already JWT-validated identity for the actual owner gate
function requireFixtureAuth(requestValue, _response, next) {
  requestValue.auth = {
    payload: { sub: `auth0|${activeCase.name}` },
    ...(activeCase.owner === "compat" ? {} : { token: "validated-token" }),
  };
  next();
}

// preserve the parent admin router's explicit no-store middleware
function preventAdminCaching(_request, response, next) {
  response.set("Cache-Control", "no-store");
  next();
}

// mount the actual owner gate and inventory controller under WSF wrapping
function createApp() {
  const app = express();
  app.set("etag", "strong");
  app.use(httpCachePolicy);
  app.use("/api", httpApiPolicy.wrapApiResponse);
  app.use(
    "/api/admin/ads",
    requireFixtureAuth,
    preventAdminCaching,
    adminAuthorization.requireOwnerAdmin,
    adsController.adminAdsRouter
  );
  app.use(httpApiPolicy.apiErrorHandler);
  return app;
}

// parse every fixture column without widening the shared format
function readCases() {
  const lines = readFileSync(
    path.join(HERE, "admin_ad_inventory_cases.tsv"),
    "utf8"
  )
    .trimEnd()
    .split("\n");
  const header = lines.shift();
  assert.equal(
    header,
    "case\tmethod\towner\tstart\tend\tplacement\tprovider\tstatus\tx_robots_tag\ttrace\texpected"
  );
  // bind every declared fixture row
  return lines.map((line) => {
    const fields = line.split("\t");
    assert.equal(fields.length, 11);
    const [
      name,
      method,
      owner,
      start,
      end,
      placement,
      provider,
      status,
      xRobotsTag,
      expectedTrace,
      expected,
    ] = fields;
    return {
      end,
      expected,
      expectedTrace,
      method,
      name,
      owner,
      placement,
      provider,
      start,
      status: Number(status),
      xRobotsTag,
    };
  });
}

// encode only the Express query shapes consumed by the controller
function requestPath(scenario) {
  const parameters = [];
  // preserve one single start date
  if (scenario.start === "start") parameters.push("startDate=2026-08-01");
  // preserve one repeated start-date array
  if (scenario.start === "array") {
    parameters.push("startDate=2026-08-01&startDate=2026-08-02");
  }
  // preserve the single end date used by current fixtures
  if (scenario.end === "end") parameters.push("endDate=2026-08-20");
  // preserve an explicitly empty placement key
  if (scenario.placement === "empty") parameters.push("placementKey=");
  // preserve one selected placement key
  if (scenario.placement === "selected") {
    parameters.push("placementKey=schedule--3--7");
  }
  // preserve one repeated placement-key array
  if (scenario.placement === "array") {
    parameters.push("placementKey=schedule--3--7&placementKey=home");
  }
  return `/api/admin/ads/reports/inventory${
    parameters.length ? `?${parameters.join("&")}` : ""
  }`;
}

// compare actual owner and inventory controller closures with every fixture
async function main() {
  const app = createApp();
  const cases = readCases();
  let reportContentLength;
  // execute one owner-private inventory request per fixture
  for (const scenario of cases) {
    activeCase = scenario;
    trace = [];
    adminAuthorization.clearOwnerAdminVerificationCache();
    const agent = request(app);
    const send = scenario.method === "HEAD" ? agent.head.bind(agent) : agent.get.bind(agent);
    const response = await send(requestPath(scenario)).expect(scenario.status);
    const body =
      scenario.expected === "report"
        ? inventoryReport()
        : { error: scenario.expected };
    const envelope = { wsfStatus: WSF_STATUS, body };
    assert.equal(response.headers["cache-control"], "no-store", scenario.name);
    assert.equal(
      response.headers["cdn-cache-control"],
      "no-store",
      scenario.name
    );
    assert.equal(
      response.headers["surrogate-control"],
      "no-store",
      scenario.name
    );
    assert.equal(
      response.headers["content-type"],
      "application/json; charset=utf-8",
      scenario.name
    );
    assert.equal(
      response.headers["x-robots-tag"],
      scenario.xRobotsTag === "-" ? undefined : scenario.xRobotsTag,
      scenario.name
    );
    assert.equal(trace.join(","), scenario.expectedTrace, scenario.name);
    // HEAD suppresses bytes while preserving the GET representation length
    if (scenario.method === "HEAD") {
      assert.equal(response.text ?? "", "", scenario.name);
      assert.equal(response.headers["content-length"], reportContentLength);
    } else {
      assert.deepEqual(response.body, envelope, scenario.name);
      assert.equal(
        response.headers["content-length"],
        String(Buffer.byteLength(JSON.stringify(envelope))),
        scenario.name
      );
      // retain the first full report length for the adjacent HEAD fixture
      if (scenario.name === "selected-report") {
        reportContentLength = response.headers["content-length"];
      }
    }
  }
  assert.ok(reportContentLength);
  process.stdout.write(`node admin-ad-inventory parity: ${cases.length} cases\n`);
}

// surface the exact oracle failure
main().catch((error) => {
  process.stderr.write(`${error.stack}\n`);
  process.exitCode = 1;
});
