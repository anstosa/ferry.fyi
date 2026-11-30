"use strict";

const assert = require("node:assert/strict");
const { readFileSync } = require("node:fs");
const path = require("node:path");
const { compileFunction } = require("node:vm");

const express = require("express");
const ts = require("typescript");

const HERE = path.dirname(
  require.resolve("./admin_leaderboard_moderation_route_wire_node_fixture.cjs")
);
const ROOT = path.resolve(HERE, "../../..");
const SUBJECT = "auth0|owner";
const STATUS = { coreReady: true, offline: false, warming: false };
const METRICS = {
  optedOutProfiles: 1,
  participants: 4,
  terminalCheckins: 7,
  vesselCheckins: 2,
};
const SUBJECT_STATE = {
  checkins: [
    {
      entityId: "124",
      id: "9",
      kind: "vessel",
      occurredAt: "2026-11-25T18:00:00.000Z",
      sailingId: null,
    },
  ],
  checkinsTotal: 1,
  profile: {
    displayName: "Ferry Rider",
    notificationsEnabled: true,
    optedOut: false,
    useFullName: false,
    verboseNotificationsEnabled: true,
  },
  terminalPresence: [
    {
      exitedAt: null,
      lastCreditedAt: "2026-11-25T17:30:00.000Z",
      terminalId: "7",
    },
  ],
};

let activeCase;
let trace = [];

// capture exact moderation route registrations without a listener.
function Router() {
  const routes = new Map();
  const register = (method, routePath, handlers) => {
    routes.set(`${method} ${routePath}`, {
      handler: handlers.at(-1),
      middleware: handlers.slice(0, -1),
    });
  };
  return {
    routes,
    // retain each owner read by path.
    get(routePath, ...handlers) {
      register("GET", routePath, handlers);
    },
    // retain the check-in deletion chain.
    delete(routePath, ...handlers) {
      register("DELETE", routePath, handlers);
    },
    // retain each subject and rebuild mutation chain.
    post(routePath, ...handlers) {
      register("POST", routePath, handlers);
    },
  };
}

// transpile exact TypeScript source with a closed dependency map.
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
  // syntax drift invalidates the reviewed fixture closure.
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
  // admit only reviewed runtime edges.
  function load(specifier) {
    // unexpected imports expand the source closure and fail closed.
    if (!Object.hasOwn(dependencies, specifier)) {
      throw new Error(`unreviewed leaderboard dependency: ${specifier}`);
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

const objects = {
  // preserve the shared object admission rule.
  isObject(value) {
    return typeof value === "object" && value !== null;
  },
  // remove selected own keys without moving retained properties.
  omit(value, ...keys) {
    const omitted = new Set(keys);
    return Object.fromEntries(
      Object.entries(value).filter(([key]) => !omitted.has(key))
    );
  },
};

const confirmation = loadTypeScript(
  "server/controllers/api/admin/confirmation.ts",
  {
    crypto: require("node:crypto"),
    "shared/contracts/admin": {
      adminConfirmationActions: [
        "delete-checkin",
        "hide-leaderboard-profile",
        "opt-out-user",
        "reset-leaderboard-profile",
        "run-operation",
      ],
    },
    "shared/lib/objects": objects,
  }
);

const moderation = {
  // return the complete inert aggregate metrics.
  async getLeaderboardMetrics() {
    trace.push("metrics");
    // forward one private read failure to the shared handler.
    if (activeCase === "failure") {
      throw new Error("private leaderboard metrics failure");
    }
    return METRICS;
  },
  // return one inert exact-subject state.
  async getLeaderboardSubjectState() {
    trace.push("subject");
    return SUBJECT_STATE;
  },
  // return one inert repeat-safe deletion result.
  async deleteLeaderboardCheckin(id) {
    trace.push("delete");
    return { deleted: true, id };
  },
  // return one inert profile exclusion result.
  async setLeaderboardProfileHidden(subject, hidden) {
    trace.push("hidden");
    return { hidden, subject };
  },
  // return one inert derived-input deletion result.
  async resetLeaderboardProfile(subject) {
    trace.push("reset");
    return { deletedCheckins: 3, subject };
  },
};

// build one source-shaped operation state in exact insertion order.
function operationState(started) {
  return {
    canRun: true,
    description: "Rebuilds leaderboard aggregates.",
    endedAt: started ? "2026-11-25T18:01:00.000Z" : null,
    error: null,
    leaseExpiresAt: started ? null : "2026-11-25T18:15:00.000Z",
    lastRunAt: "2026-11-25T18:00:00.000Z",
    operation: "leaderboard-rebuild",
    result: started ? "completed" : null,
    startedAt: "2026-11-25T18:00:00.000Z",
    status: started ? "succeeded" : "running",
    trigger: "Owner administration only.",
  };
}

const operations = {
  // preserve the fixed source registry membership check.
  isAdminOperationName(value) {
    return value === "leaderboard-rebuild";
  },
  // return one inert started or active-lease result.
  async runAdminOperation() {
    trace.push("rebuild");
    const started = activeCase !== "rebuild-active";
    return { operation: operationState(started), started };
  },
};

const controller = loadTypeScript(
  "server/controllers/api/admin/leaderboards.ts",
  {
    "./confirmation": confirmation,
    "~/lib/admin/leaderboardModeration": moderation,
    "~/lib/admin/operations": operations,
    express: { Router },
  }
);
const httpApiPolicy = loadTypeScript("server/lib/httpApiPolicy.ts", {
  "./wsf/api": {
    // record the final ordinary response status sample.
    getWsfStatus() {
      trace.push("status");
      return STATUS;
    },
  },
  cors: require("cors"),
  "express-rate-limit": require("express-rate-limit"),
  "shared/lib/sailingRecommendationResponse": {
    unavailableRecommendation() {
      throw new Error("sailing helper reached by leaderboard fixture");
    },
  },
});
const { httpCachePolicy } = loadTypeScript("server/lib/httpCachePolicy.ts", {});

const app = express();
app.set("etag", "strong");

// build one socketless Express request and response capture pair.
function transport(method, body, params = {}, query = {}) {
  const request = Object.create(app.request);
  const response = Object.create(app.response);
  const headers = new Map();
  Object.assign(request, {
    app,
    auth: { payload: { sub: SUBJECT } },
    body,
    connection: { encrypted: true, remoteAddress: "203.0.113.17" },
    headers: { authorization: "Bearer fixture", host: "fixture.invalid" },
    method,
    originalUrl: "/api/admin/leaderboards",
    params,
    res: response,
    socket: { encrypted: true, remoteAddress: "203.0.113.17" },
    url: "/api/admin/leaderboards",
  });
  Object.defineProperty(request, "query", { value: query });
  Object.defineProperty(response, "writableEnded", {
    value: false,
    writable: true,
  });
  Object.assign(response, {
    app,
    locals: { user: { sub: SUBJECT } },
    req: request,
    statusCode: 200,
    // retain case-insensitive outgoing header lookup.
    getHeader(name) {
      return headers.get(name.toLowerCase());
    },
    // retain exact values selected by Express and middleware.
    setHeader(name, value) {
      headers.set(name.toLowerCase(), value);
    },
    // support inherited sender cleanup.
    removeHeader(name) {
      headers.delete(name.toLowerCase());
    },
    // capture final bytes without writing to a socket.
    end(chunk, encoding) {
      assert.equal(this.writableEnded, false);
      this.writableEnded = true;
      this.wire = Buffer.from(chunk === undefined ? "" : chunk, encoding);
    },
  });
  return { request, response };
}

// invoke one middleware or handler and retain synchronous or async forwarding.
async function invoke(handler, request, response) {
  let continued = false;
  let forwarded;
  try {
    await handler(request, response, (error) => {
      continued = error === undefined;
      forwarded = error;
    });
  } catch (error) {
    forwarded = error;
  }
  return { continued, forwarded };
}

// build one exact typed confirmation request body.
function confirmed(action, target) {
  return {
    action,
    confirmation: `CONFIRM ${action} ${target}`,
    target,
  };
}

// look up one actual registered controller chain.
function route(method, routePath) {
  return controller.adminLeaderboardsRouter.routes.get(
    `${method} ${routePath}`
  );
}

// select one actual controller chain and its request inputs.
function selected(name) {
  switch (name) {
    case "metrics":
    case "head":
    case "failure":
      return {
        body: undefined,
        method: name === "head" ? "HEAD" : "GET",
        route: route("GET", "/metrics"),
      };
    case "subject":
      return {
        method: "GET",
        params: { subject: "auth0|target" },
        query: { limit: "10", offset: "0" },
        route: route("GET", "/subjects/:subject"),
      };
    case "invalid-subject":
      return {
        method: "GET",
        params: { subject: "" },
        route: route("GET", "/subjects/:subject"),
      };
    case "invalid-pagination":
      return {
        method: "GET",
        params: { subject: "auth0|target" },
        query: { offset: ["0"] },
        route: route("GET", "/subjects/:subject"),
      };
    case "delete":
      return {
        body: confirmed("delete-checkin", "checkin:9"),
        method: "DELETE",
        params: { id: "9" },
        route: route("DELETE", "/checkins/:id"),
      };
    case "hide":
      return {
        body: confirmed("hide-leaderboard-profile", "user:auth0|target"),
        method: "POST",
        params: { subject: "auth0|target" },
        route: route("POST", "/subjects/:subject/hide"),
      };
    case "opt-out":
      return {
        body: confirmed("opt-out-user", "user:auth0|target"),
        method: "POST",
        params: { subject: "auth0|target" },
        route: route("POST", "/subjects/:subject/opt-out"),
      };
    case "reset":
      return {
        body: confirmed("reset-leaderboard-profile", "user:auth0|target"),
        method: "POST",
        params: { subject: "auth0|target" },
        route: route("POST", "/subjects/:subject/reset"),
      };
    case "rebuild-started":
    case "rebuild-active":
      return {
        body: confirmed("run-operation", "operation:leaderboard-rebuild"),
        method: "POST",
        route: route("POST", "/rebuild"),
      };
    default:
      throw new Error(`unknown leaderboard fixture ${name}`);
  }
}

// execute one actual moderation controller chain without a listener.
async function execute(name) {
  activeCase = name;
  trace = [];
  const choice = selected(name);
  const pair = transport(
    choice.method,
    choice.body,
    choice.params,
    choice.query
  );
  httpCachePolicy(pair.request, pair.response, () => undefined);
  httpApiPolicy.wrapApiResponse(pair.request, pair.response, () => undefined);
  let continueToHandler = true;
  // apply typed confirmation before each protected mutation handler.
  for (const middleware of choice.route.middleware) {
    const result = await invoke(middleware, pair.request, pair.response);
    assert.equal(result.forwarded, undefined);
    continueToHandler = result.continued;
  }
  // stop after a middleware response exactly as Express does.
  if (continueToHandler) {
    const result = await invoke(
      choice.route.handler,
      pair.request,
      pair.response
    );
    // private service failures use the actual shared error boundary.
    if (result.forwarded !== undefined) {
      httpApiPolicy.apiErrorHandler(
        result.forwarded,
        pair.request,
        pair.response,
        () => undefined
      );
    }
  }
  assert.ok(Buffer.isBuffer(pair.response.wire));
  const expected =
    name === "metrics" || name === "head" || name === "failure"
      ? ["metrics", "status"]
      : name === "subject"
        ? ["subject", "status"]
        : name === "invalid-subject" || name === "invalid-pagination"
          ? ["status"]
          : name === "delete"
            ? ["delete", "status"]
            : name === "hide" || name === "opt-out"
              ? ["hidden", "status"]
              : name === "reset"
                ? ["reset", "status"]
                : ["rebuild", "status"];
  assert.deepEqual(trace, expected);
  return pair.response;
}

// convert one actual response into the byte-level differential protocol.
function row(name, response) {
  return [
    name,
    response.statusCode,
    response.getHeader("cache-control"),
    response.getHeader("cdn-cache-control"),
    response.getHeader("surrogate-control"),
    response.getHeader("content-type"),
    response.getHeader("x-robots-tag") ?? "-",
    response.getHeader("content-length") ?? "-",
    response.getHeader("etag") ?? "-",
    response.wire.toString("hex"),
  ].join("\t");
}

// emit the actual source controller's representative ordered response bytes.
async function main() {
  console.log("admin leaderboard moderation route oracle begin");
  // preserve the same case order as the Rust differential fixture.
  for (const name of [
    "metrics",
    "head",
    "subject",
    "invalid-subject",
    "invalid-pagination",
    "delete",
    "hide",
    "opt-out",
    "reset",
    "rebuild-started",
    "rebuild-active",
    "failure",
  ]) {
    console.log(row(name, await execute(name)));
  }
  console.log("admin leaderboard moderation route oracle end");
}

main().catch((error) => {
  console.error(error);
  process.exitCode = 1;
});
