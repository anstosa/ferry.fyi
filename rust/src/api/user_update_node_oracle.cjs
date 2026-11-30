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

const HERE = path.dirname(require.resolve("./user_update_node_oracle.cjs"));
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
      throw new Error(`unreviewed user update oracle dependency: ${specifier}`);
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

const objects = {
  isObject(value) {
    return typeof value === "object" && value !== null;
  },
};
const userContract = loadTypeScript("shared/contracts/user.ts", {});
const alertSubscriptions = loadTypeScript("shared/lib/alertSubscriptions.ts", {
  luxon: require("luxon"),
});
const alertMetadata = loadTypeScript("server/lib/alertMetadata.ts", {
  "shared/data/wsf-core.json": require(
    path.join(REPOSITORY_ROOT, "shared/data/wsf-core.json")
  ),
  "shared/lib/alertSubscriptions": alertSubscriptions,
  "shared/lib/objects": objects,
});
const tickets = loadTypeScript("shared/lib/tickets.ts", {
  "../data/terminals.json": require(
    path.join(REPOSITORY_ROOT, "shared/data/terminals.json")
  ),
  "../data/wsf-core.json": require(
    path.join(REPOSITORY_ROOT, "shared/data/wsf-core.json")
  ),
});

class ContinuingBillingAcknowledgementRequiredError extends Error {}

// create one mutable inert settings row with actual controller semantics
function makeSettings(mode) {
  const settings = {
    appMetadata:
      mode === "legacy"
        ? { subscribedTerminals: ["14"], tickets: ["old"] }
        : { fcmToken: "old-token", tickets: ["old"] },
    favoriteRouteIds: ["8", "8", "2"],
    subject: SUBJECT,
    // apply the same mutable model projection used by serialization
    async update(data) {
      trace.push("update");
      // expose one private persistence failure
      if (activeCase.failure === "update") {
        throw new Error("private settings update detail");
      }
      settings.appMetadata = data.appMetadata;
      settings.favoriteRouteIds =
        data.favoriteRouteIds ?? settings.favoriteRouteIds;
      return settings;
    },
  };
  return settings;
}

const userController = loadTypeScript("server/controllers/api/user.ts", {
  "shared/contracts/user": userContract,
  "shared/lib/objects": objects,
  "shared/lib/tickets": tickets,
  "~/lib/accountDeletion": {
    ContinuingBillingAcknowledgementRequiredError,
    deleteFerryUserAccount() {
      throw new Error("account deletion called by update oracle");
    },
  },
  "~/lib/alertMetadata": alertMetadata,
  "~/lib/supporter": {
    async getSupporterSummaryForSubject(subject) {
      assert.equal(subject, SUBJECT);
      trace.push("supporter");
      // expose one private supporter failure
      if (activeCase.failure === "supporter") {
        throw new Error("private supporter detail");
      }
      return supporterSummary();
    },
  },
  "~/lib/wsf/userTicketCache": {
    async deleteUnsavedUserTickets(subject, lookupIds) {
      assert.equal(subject, SUBJECT);
      trace.push(`cleanup:${lookupIds.join("|")}`);
      // expose one private cleanup failure
      if (activeCase.failure === "cleanup") {
        throw new Error("private ticket cleanup detail");
      }
    },
  },
  "~/models/UserSettings": {
    UserSettings: {
      async findOrCreate(options) {
        trace.push("find");
        assert.deepEqual(options, {
          defaults: {
            appMetadata: {},
            favoriteRouteIds: [],
            subject: SUBJECT,
          },
          where: { subject: SUBJECT },
        });
        // expose one private settings lookup failure
        if (activeCase.failure === "find") {
          throw new Error("private settings lookup detail");
        }
        return [makeSettings(activeCase.settings), false];
      },
    },
  },
  express,
});

const httpApiPolicy = loadTypeScript("server/lib/httpApiPolicy.ts", {
  "./wsf/api": { getWsfStatus: () => WSF_STATUS },
  cors: require("cors"),
  "express-rate-limit": require("express-rate-limit"),
  "shared/lib/sailingRecommendationResponse": {
    unavailableRecommendation() {
      throw new Error("recommendation helper called by update oracle");
    },
  },
});
const { httpCachePolicy } = loadTypeScript("server/lib/httpCachePolicy.ts", {});

// publish one authenticated subject before the actual user router
function requireFixtureAuth(_request, response, next) {
  response.locals.user = { sub: SUBJECT };
  next();
}

// build only the registered mutation boundaries reached by this route
function createApp() {
  const app = express();
  app.set("etag", "strong");
  app.use(express.json());
  app.use(httpCachePolicy);
  app.use("/api", httpApiPolicy.wrapApiResponse);
  app.use("/api/user", requireFixtureAuth, userController.userRouter);
  app.use(httpApiPolicy.apiErrorHandler);
  return app;
}

// parse the cross-language fixture without widening its schema
function readCases() {
  const lines = readFileSync(path.join(HERE, "user_update_cases.tsv"), "utf8")
    .trimEnd()
    .split("\n");
  const header = lines.shift();
  assert.equal(
    header,
    "case\tinput\tsettings\tfailure\tstatus\tx_robots_tag\ttrace\texpected"
  );
  // bind every declared fixture column
  return lines.map((line) => {
    const fields = line.split("\t");
    assert.equal(fields.length, 8);
    const [
      name,
      input,
      settings,
      failure,
      status,
      xRobotsTag,
      expectedTrace,
      expected,
    ] = fields;
    return {
      expected,
      expectedTrace,
      failure,
      input,
      name,
      settings,
      status: Number(status),
      xRobotsTag,
    };
  });
}

// build one request body that reaches the selected source branch
function requestBody(mode) {
  // preserve a non-object body as an empty sanitized update
  if (mode === "array") return [];
  // preserve an ordinary empty object update
  if (mode === "empty") return {};
  // preserve explicit empty ticket replacement and cleanup
  if (mode === "empty-tickets") return { app_metadata: { tickets: [] } };
  // preserve explicit empty DB-backed favorites replacement
  if (mode === "empty-favorites") return { favoriteRouteIds: [] };
  // exercise every current allow-list and legacy conversion path
  if (mode === "complex") {
    return {
      app_metadata: {
        alertRules: [
          {
            channels: ["delays", "bad-channel"],
            date: "2026-07-06",
            daysOfWeek: [5, 1],
            endTime: "07:30",
            id: "morning",
            routeKey: "14:5",
            startTime: "06:00",
            terminalIds: ["14", "bad"],
          },
          { bad: true },
        ],
        alertSubscriptions: {
          "5:14": ["delays", "cancellations", "bad-channel"],
          bad: "not-array",
        },
        blocked: true,
        favoriteRouteIds: ["ignored"],
        fcmToken: "token",
        tickets: ["abc"],
      },
      blocked: true,
      email: "attacker@example.com",
      favoriteRouteIds: ["9", "3", "9"],
      user_metadata: { isAuthenticated: false },
    };
  }
  throw new Error(`unknown user update input: ${mode}`);
}

// return the exact compact supporter fixture
function supporterSummary() {
  return {
    active: false,
    activeUntil: null,
    adsEnabled: false,
    lifecycleState: "none",
    resolved: true,
    revision: "v1:0:1",
  };
}

// return the exact success body for one fixture classification
function expectedUser(mode) {
  const base = {
    app_metadata: { fcmToken: "old-token", tickets: ["old"] },
    favoriteRouteIds: ["2", "8"],
    supporter: supporterSummary(),
    user_id: SUBJECT,
  };
  // preserve the complete allow-listed and migrated result
  if (mode === "complex") {
    return {
      app_metadata: {
        alertRules: [
          {
            channels: ["delays"],
            date: "2026-07-06",
            daysOfWeek: [1, 5],
            endTime: "07:30",
            id: "morning",
            routeKey: "14:5",
            startTime: "06:00",
            terminalIds: ["14"],
          },
          {
            channels: ["delays", "cancellations"],
            daysOfWeek: [1, 2, 3, 4, 5, 6, 7],
            endTime: "24:00",
            id: "route-alert:14:5",
            routeKey: "14:5",
            startTime: "00:00",
            terminalIds: ["5", "14"],
          },
        ],
        fcmToken: "token",
        tickets: ["abc"],
      },
      favoriteRouteIds: ["3", "9"],
      supporter: supporterSummary(),
      user_id: SUBJECT,
    };
  }
  // preserve explicit ticket clearing without erasing the token
  if (mode === "empty-tickets") {
    return { ...base, app_metadata: { fcmToken: "old-token", tickets: [] } };
  }
  // preserve explicit favorite clearing
  if (mode === "empty-favorites") {
    return { ...base, favoriteRouteIds: [] };
  }
  assert.equal(mode, "base");
  return base;
}

// compare the actual controller closure with every fixture row
async function main() {
  const app = createApp();
  const cases = readCases();
  // execute one isolated authenticated mutation per case
  for (const scenario of cases) {
    activeCase = scenario;
    trace = [];
    const response = await request(app)
      .post("/api/user")
      .send(requestBody(scenario.input))
      .expect(scenario.status);
    const body =
      scenario.expected === "internal_error"
        ? { error: "internal_error" }
        : expectedUser(scenario.expected);
    const envelope =
      scenario.expected === "internal_error"
        ? { body, wsfStatus: WSF_STATUS }
        : { wsfStatus: WSF_STATUS, body };
    assert.deepEqual(response.body, envelope, scenario.name);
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
      String(Buffer.byteLength(JSON.stringify(envelope))),
      scenario.name
    );
    assert.equal(trace.join(","), scenario.expectedTrace, scenario.name);
  }
  process.stdout.write(`node user-update parity: ${cases.length} cases\n`);
}

// surface the exact oracle failure
main().catch((error) => {
  process.stderr.write(`${error.stack}\n`);
  process.exitCode = 1;
});
