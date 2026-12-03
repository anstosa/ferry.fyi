"use strict";

const assert = require("node:assert/strict");
const { Buffer } = require("node:buffer");
const { readFileSync } = require("node:fs");
const path = require("node:path");
const process = require("node:process");
const { compileFunction } = require("node:vm");

const express = require("express");
const { DateTime } = require("luxon");
const request = require("supertest");
const ts = require("typescript");

const HERE = path.dirname(require.resolve("./user_read_node_oracle.cjs"));
const REPOSITORY_ROOT = path.resolve(HERE, "../../..");
const SUBJECT = "auth0|123";
const WSF_STATUS = { coreReady: true, offline: false, warming: false };

let activeCase;
let trace = [];

// transpile one exact TypeScript module with explicit inert dependencies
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
  // reject syntax errors in current source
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
    // reject an unreviewed runtime dependency
    if (!Object.hasOwn(dependencies, specifier)) {
      throw new Error(`unreviewed user oracle dependency: ${specifier}`);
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

const alertSubscriptions = loadTypeScript("shared/lib/alertSubscriptions.ts", {
  luxon: { DateTime },
});

const alertMetadata = loadTypeScript("server/lib/alertMetadata.ts", {
  "shared/data/wsf-core.json": require("../../../shared/data/wsf-core.json"),
  "shared/lib/alertSubscriptions": alertSubscriptions,
  "shared/lib/objects": {
    isObject(value) {
      return typeof value === "object" && value !== null;
    },
  },
});

// build one fake settings row for the active case
function settingsRow() {
  let appMetadata;
  let favoriteRouteIds;
  switch (activeCase.settings) {
    case "existing":
      appMetadata = { tickets: ["abc"] };
      favoriteRouteIds = ["9", "3", "9"];
      break;
    case "empty":
      appMetadata = {};
      favoriteRouteIds = [];
      break;
    case "legacy":
      appMetadata = {
        alertSubscriptions: { "5:14": ["delays"] },
        tickets: ["abc"],
      };
      favoriteRouteIds = [];
      break;
    default:
      throw new Error(`unexpected settings row ${activeCase.settings}`);
  }
  const settings = {
    appMetadata,
    favoriteRouteIds,
    subject: SUBJECT,
    // persist only the normalized metadata migration
    async update(update) {
      trace.push("update");
      if (activeCase.update === "error") {
        throw new Error("private settings update failed");
      }
      assert.deepEqual(Object.keys(update), ["appMetadata"]);
      settings.appMetadata = update.appMetadata;
      return settings;
    },
  };
  return settings;
}

const UserSettings = {
  // emulate only the current subject-scoped find-or-create
  async findOrCreate({ defaults, where }) {
    trace.push("settings");
    assert.equal(where.subject, SUBJECT);
    assert.deepEqual(defaults, {
      appMetadata: {},
      favoriteRouteIds: [],
      subject: SUBJECT,
    });
    if (activeCase.settings === "error") {
      throw new Error("private settings read failed");
    }
    return [settingsRow(), activeCase.settings === "empty"];
  },
};

// build one canonical compact supporter summary
function supporterSummary(mode) {
  switch (mode) {
    case "inactive":
      return {
        active: false,
        activeUntil: null,
        adsEnabled: false,
        lifecycleState: "none",
        resolved: true,
        revision: "v1:0:1",
      };
    case "active":
      return {
        active: true,
        activeUntil: "2026-12-31T00:00:00.000Z",
        adsEnabled: true,
        lifecycleState: "active",
        resolved: true,
        revision: "v1:2:1",
      };
    default:
      throw new Error(`unexpected supporter fixture ${mode}`);
  }
}

class ContinuingBillingAcknowledgementRequiredError extends Error {}

const userContract = loadTypeScript("shared/contracts/user.ts", {});

const userController = loadTypeScript("server/controllers/api/user.ts", {
  "shared/contracts/user": userContract,
  "shared/lib/objects": {
    isObject(value) {
      return typeof value === "object" && value !== null;
    },
  },
  "shared/lib/tickets": {
    getSavedTicketLookupId() {
      throw new Error("ticket parser called by user read oracle");
    },
  },
  "~/lib/accountDeletion": {
    ContinuingBillingAcknowledgementRequiredError,
    deleteFerryUserAccount() {
      throw new Error("account deletion called by user read oracle");
    },
  },
  "~/lib/alertMetadata": alertMetadata,
  "~/lib/supporter": {
    // return one subject-scoped inert provider projection
    async getSupporterSummaryForSubject(subject) {
      trace.push("supporter");
      assert.equal(subject, SUBJECT);
      if (activeCase.supporter === "error") {
        throw new Error("private supporter read failed");
      }
      return supporterSummary(activeCase.supporter);
    },
  },
  "~/lib/wsf/userTicketCache": {
    deleteUnsavedUserTickets() {
      throw new Error("ticket mutation called by user read oracle");
    },
  },
  "~/models/UserSettings": { UserSettings },
  express,
});

const httpApiPolicy = loadTypeScript("server/lib/httpApiPolicy.ts", {
  "./wsf/api": { getWsfStatus: () => WSF_STATUS },
  cors: require("cors"),
  "express-rate-limit": require("express-rate-limit"),
  "shared/lib/sailingRecommendationResponse": {
    unavailableRecommendation() {
      throw new Error("recommendation helper called by user read oracle");
    },
  },
});

const { httpCachePolicy } = loadTypeScript("server/lib/httpCachePolicy.ts", {});

// publish one authenticated subject before the actual user router
function requireFixtureAuth(_request, response, next) {
  response.locals.user = { sub: SUBJECT };
  next();
}

// build only the registered read boundaries reached by this route
function createApp() {
  const app = express();
  app.set("etag", "strong");
  app.use(httpCachePolicy);
  app.use("/api", httpApiPolicy.wrapApiResponse);
  app.use("/api/user", requireFixtureAuth, userController.userRouter);
  app.use(httpApiPolicy.apiErrorHandler);
  return app;
}

// parse the cross-language fixture without widening its schema
function readCases() {
  const lines = readFileSync(path.join(HERE, "user_read_cases.tsv"), "utf8")
    .trimEnd()
    .split("\n");
  const header = lines.shift();
  assert.equal(
    header,
    "case\tmethod\tsettings\tmetadata_changed\tupdate\tsupporter\tstatus\tx_robots_tag\ttrace\texpected"
  );
  // bind every declared fixture column
  return lines.map((line) => {
    const fields = line.split("\t");
    assert.equal(fields.length, 10);
    const [
      name,
      method,
      settings,
      metadataChanged,
      update,
      supporter,
      status,
      xRobotsTag,
      expectedTrace,
      expected,
    ] = fields;
    return {
      expected,
      expectedTrace,
      metadataChanged,
      method,
      name,
      settings,
      status: Number(status),
      supporter,
      update,
      xRobotsTag,
    };
  });
}

// return one exact successful route body
function expectedUser(mode) {
  const base = {
    favoriteRouteIds: [],
    user_id: SUBJECT,
  };
  switch (mode) {
    case "existing":
      return {
        app_metadata: { tickets: ["abc"] },
        favoriteRouteIds: ["3", "9"],
        supporter: supporterSummary("inactive"),
        user_id: SUBJECT,
      };
    case "empty":
      return {
        ...base,
        app_metadata: {},
        supporter: supporterSummary("active"),
      };
    case "legacy":
      return {
        ...base,
        app_metadata: {
          alertRules: [
            {
              channels: ["delays"],
              daysOfWeek: [1, 2, 3, 4, 5, 6, 7],
              endTime: "24:00",
              id: "route-alert:14:5",
              routeKey: "14:5",
              startTime: "00:00",
              terminalIds: ["5", "14"],
            },
          ],
          tickets: ["abc"],
        },
        supporter: supporterSummary("inactive"),
      };
    default:
      throw new Error(`unexpected successful response ${mode}`);
  }
}

// compare current controller and normalization closures with every case
async function main() {
  const app = createApp();
  const cases = readCases();
  // execute one isolated authenticated request per case
  for (const scenario of cases) {
    activeCase = scenario;
    trace = [];
    const agent = request(app);
    const send =
      scenario.method === "GET"
        ? agent.get.bind(agent)
        : agent.head.bind(agent);
    const response = await send("/api/user").expect(scenario.status);
    const expectedBody =
      scenario.expected === "error"
        ? { error: "internal_error" }
        : expectedUser(scenario.expected);
    const expectedEnvelope =
      scenario.expected === "error"
        ? { body: expectedBody, wsfStatus: WSF_STATUS }
        : { wsfStatus: WSF_STATUS, body: expectedBody };
    assert.equal(
      response.headers["content-type"],
      "application/json; charset=utf-8",
      scenario.name
    );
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
      response.headers["x-robots-tag"],
      scenario.xRobotsTag === "-" ? undefined : scenario.xRobotsTag,
      scenario.name
    );
    assert.equal(
      response.headers["content-length"],
      String(Buffer.byteLength(JSON.stringify(expectedEnvelope))),
      scenario.name
    );
    // express suppresses only head bytes, not semantic content length
    if (scenario.method === "HEAD") {
      assert.equal(response.text ?? "", "", scenario.name);
    } else {
      assert.deepEqual(response.body, expectedEnvelope, scenario.name);
    }
    assert.equal(trace.join(","), scenario.expectedTrace, scenario.name);
    assert.equal(
      trace.includes("update"),
      scenario.metadataChanged === "yes",
      scenario.name
    );
  }
  process.stdout.write(`node user-read parity: ${cases.length} cases\n`);
}

// surface the exact oracle failure
main().catch((error) => {
  process.stderr.write(`${error.stack}\n`);
  process.exitCode = 1;
});
