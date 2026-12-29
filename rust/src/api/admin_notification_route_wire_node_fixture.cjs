"use strict";

const assert = require("node:assert/strict");
const { readFileSync } = require("node:fs");
const path = require("node:path");
const { compileFunction } = require("node:vm");

const express = require("express");
const ts = require("typescript");

const HERE = path.dirname(
  require.resolve("./admin_notification_route_wire_node_fixture.cjs")
);
const ROOT = path.resolve(HERE, "../../..");
const SUBJECT = "auth0|owner";
const STATUS = { coreReady: true, offline: false, warming: false };
const DASHBOARD = {
  channels: {
    push: {
      inFlight: 2,
      queueState: "active",
      queued: 3,
      requestResult: "accepted",
    },
  },
  inFlight: 2,
  policy: { paused: false },
  queueState: "active",
  queued: 3,
  requestResult: "accepted",
};
const SEND_RESULT = Object.assign(
  {
    acceptedCount: 1,
    delivery: "not-confirmed",
    notSubmittedCount: 1,
    recipientCount: 3,
  },
  { unknownCount: 1 }
);

let activeCase;
let trace = [];

// capture exact notification route registrations without a listener.
function Router() {
  const routes = { posts: new Map() };
  return Object.assign(routes, {
    // retain the dashboard read handler.
    get(routePath, handler) {
      assert.equal(routePath, "/");
      routes.get = { handler, middleware: [] };
    },
    // retain each preview, policy, and send chain by path.
    post(routePath, ...handlers) {
      routes.posts.set(routePath, {
        handler: handlers.at(-1),
        middleware: handlers.slice(0, -1),
      });
    },
  });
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
      throw new Error(`unreviewed admin notification dependency: ${specifier}`);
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
        "pause-notifications",
        "resume-notifications",
        "send-broadcast-notification",
        "send-targeted-notification",
        "send-test-notification",
      ],
    },
    "shared/lib/objects": objects,
  }
);

const notificationStatus = {
  // return the complete inert bounded dashboard.
  async getNotificationDashboard() {
    trace.push("dashboard");
    return DASHBOARD;
  },
};
const notificationPolicy = {
  // return the service-selected global policy.
  async setNotificationsPaused(paused) {
    trace.push("policy");
    return { paused };
  },
};
const notificationSend = {
  // return one inert count-only preview.
  async previewAdminNotification({ mode }) {
    trace.push("preview");
    return { recipientCount: mode === "broadcast" ? 4 : 1 };
  },
  // return one inert aggregate final-service result.
  async sendAdminNotification() {
    trace.push("send");
    // forward one private final-service failure to the shared handler.
    if (activeCase === "failure") {
      throw new Error("private notification service failure");
    }
    return SEND_RESULT;
  },
};

const controller = loadTypeScript(
  "server/controllers/api/admin/notifications.ts",
  {
    "./confirmation": confirmation,
    "~/lib/admin/notificationPolicy": notificationPolicy,
    "~/lib/admin/notificationSend": notificationSend,
    "~/lib/admin/notificationStatus": notificationStatus,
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
      throw new Error("sailing helper reached by notification fixture");
    },
  },
});
const { httpCachePolicy } = loadTypeScript("server/lib/httpCachePolicy.ts", {});

const app = express();
app.set("etag", "strong");

// build one socketless Express request and response capture pair.
function transport(method, body, params = {}) {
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
    originalUrl: "/api/admin/notifications",
    params,
    res: response,
    socket: { encrypted: true, remoteAddress: "203.0.113.17" },
    url: "/api/admin/notifications",
  });
  Object.defineProperty(request, "query", { value: {} });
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
    title: " Notice ",
    body: " Body ",
  };
}

// select one actual registered controller chain and its request inputs.
function selected(name) {
  const previewBody = { title: " Notice ", body: " Body " };
  switch (name) {
    case "dashboard":
    case "head":
      return {
        body: undefined,
        method: name === "head" ? "HEAD" : "GET",
        route: controller.adminNotificationsRouter.get,
      };
    case "pause":
      return {
        body: confirmed("pause-notifications", "notification-policy:global"),
        method: "POST",
        route: controller.adminNotificationsRouter.posts.get("/pause"),
      };
    case "resume":
      return {
        body: confirmed("resume-notifications", "notification-policy:global"),
        method: "POST",
        route: controller.adminNotificationsRouter.posts.get("/resume"),
      };
    case "broadcast-preview":
      return {
        body: previewBody,
        method: "POST",
        route:
          controller.adminNotificationsRouter.posts.get("/broadcast/preview"),
      };
    case "targeted-preview":
      return {
        body: previewBody,
        method: "POST",
        params: { subject: "auth0|target" },
        route: controller.adminNotificationsRouter.posts.get(
          "/targeted/:subject/preview"
        ),
      };
    case "test-preview":
      return {
        body: previewBody,
        method: "POST",
        route: controller.adminNotificationsRouter.posts.get("/test/preview"),
      };
    case "broadcast-send":
    case "failure":
      return {
        body: confirmed(
          "send-broadcast-notification",
          "notification:broadcast"
        ),
        method: "POST",
        route: controller.adminNotificationsRouter.posts.get("/broadcast/send"),
      };
    case "targeted-send":
      return {
        body: confirmed(
          "send-targeted-notification",
          "notification:targeted:auth0|target"
        ),
        method: "POST",
        params: { subject: "auth0|target" },
        route: controller.adminNotificationsRouter.posts.get(
          "/targeted/:subject/send"
        ),
      };
    case "test-send":
      return {
        body: confirmed(
          "send-test-notification",
          `notification:test:${SUBJECT}`
        ),
        method: "POST",
        route: controller.adminNotificationsRouter.posts.get("/test/send"),
      };
    case "invalid":
      return {
        body: { title: "", body: "Body" },
        method: "POST",
        route:
          controller.adminNotificationsRouter.posts.get("/broadcast/preview"),
      };
    default:
      throw new Error(`unknown notification fixture ${name}`);
  }
}

// execute one actual notification controller chain without a listener.
async function execute(name) {
  activeCase = name;
  trace = [];
  const choice = selected(name);
  const pair = transport(choice.method, choice.body, choice.params);
  httpCachePolicy(pair.request, pair.response, () => undefined);
  httpApiPolicy.wrapApiResponse(pair.request, pair.response, () => undefined);
  let continueToHandler = true;
  // apply typed confirmation before each protected policy or send handler.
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
    name === "dashboard" || name === "head"
      ? ["dashboard", "status"]
      : name === "pause" || name === "resume"
        ? ["policy", "status"]
        : name.includes("preview")
          ? ["preview", "status"]
          : name === "invalid"
            ? ["status"]
            : ["send", "status"];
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
  console.log("admin notification route oracle begin");
  // preserve the same case order as the Rust differential fixture.
  for (const name of [
    "dashboard",
    "head",
    "pause",
    "resume",
    "broadcast-preview",
    "targeted-preview",
    "test-preview",
    "broadcast-send",
    "targeted-send",
    "test-send",
    "invalid",
    "failure",
  ]) {
    console.log(row(name, await execute(name)));
  }
  console.log("admin notification route oracle end");
}

main().catch((error) => {
  console.error(error);
  process.exitCode = 1;
});
