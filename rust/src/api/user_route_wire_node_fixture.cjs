"use strict";

const assert = require("node:assert/strict");
const { readFileSync } = require("node:fs");
const path = require("node:path");
const { compileFunction } = require("node:vm");

const express = require("express");
const ts = require("typescript");

const HERE = path.dirname(
  require.resolve("./user_route_wire_node_fixture.cjs")
);
const ROOT = path.resolve(HERE, "../../..");
const SUBJECT = "auth0|user";
const WSF_STATUS = { coreReady: true, offline: false, warming: false };
const SUPPORTER = {
  active: true,
  activeUntil: null,
  adsEnabled: false,
  lifecycleState: "grace",
  resolved: true,
  revision: "v1:2:3",
};

let activeCase;
let trace = [];

// capture the actual controller registrations without a listener.
function Router() {
  const routes = {};
  return Object.assign(routes, {
    // retain the ordinary read handler.
    get(routePath, handler) {
      assert.equal(routePath, "/");
      routes.get = handler;
    },
    // retain the settings mutation handler.
    post(routePath, handler) {
      assert.equal(routePath, "/");
      routes.post = handler;
    },
    // retain the destructive account handler.
    delete(routePath, handler) {
      assert.equal(routePath, "/");
      routes.delete = handler;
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
      throw new Error(`unreviewed user wire dependency: ${specifier}`);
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

class ContinuingBillingAcknowledgementRequiredError extends Error {}

// build fresh settings because the POST handler mutates this model projection.
function settings() {
  return {
    appMetadata: {
      alertRules: [],
      tickets: ["qr:abc"],
      fcmToken: null,
    },
    favoriteRouteIds: ["sea-bi", "ana-sj", "sea-bi"],
    subject: SUBJECT,
    // preserve the model update effect and in-memory mutation.
    async update(update) {
      trace.push("update");
      Object.assign(this, update);
      return this;
    },
  };
}

let activeSettings;

const UserSettings = {
  // preserve find-or-create subject scoping.
  async findOrCreate({ defaults, where }) {
    assert.equal(defaults.subject, SUBJECT);
    assert.equal(where.subject, SUBJECT);
    trace.push("read");
    // private lookup failures are forwarded to the shared error handler.
    if (activeCase === "get-error") {
      throw new Error("private settings failure");
    }
    return [activeSettings];
  },
};

const userController = loadTypeScript("server/controllers/api/user.ts", {
  "shared/contracts/user": {
    ACCOUNT_DELETION_CONFIRMATION: "DELETE",
  },
  "shared/lib/objects": {
    // preserve the controller's object admission rule.
    isObject(value) {
      return typeof value === "object" && value !== null;
    },
  },
  "shared/lib/tickets": {
    getSavedTicketLookupId() {
      throw new Error("ticket lookup reached by null update fixture");
    },
  },
  "~/lib/accountDeletion": {
    ContinuingBillingAcknowledgementRequiredError,
    // preserve the existing account-service effect boundary without real deletion.
    async deleteFerryUserAccount(subject, acknowledged) {
      assert.equal(subject, SUBJECT);
      assert.equal(acknowledged, false);
      trace.push("delete");
      // retain the controller-owned acknowledgement response.
      if (activeCase === "delete-ack") {
        throw new ContinuingBillingAcknowledgementRequiredError();
      }
      // retain unexpected private failure forwarding.
      if (activeCase === "delete-error") {
        throw new Error("private deletion failure");
      }
      assert.equal(activeCase, "delete-complete");
      return { status: "complete" };
    },
  },
  "~/lib/alertMetadata": {
    getAlertRules() {
      return undefined;
    },
    getAlertSubscriptions() {
      return undefined;
    },
    getStringList(value) {
      return Array.isArray(value) &&
        value.every((item) => typeof item === "string")
        ? value
        : undefined;
    },
    hasAppMetadataChanged() {
      return false;
    },
    normalizeAppMetadata(value) {
      return value;
    },
  },
  "~/lib/supporter": {
    // resolve the same compact projection after every settings effect.
    async getSupporterSummaryForSubject(subject) {
      assert.equal(subject, SUBJECT);
      trace.push("supporter");
      return SUPPORTER;
    },
  },
  "~/lib/wsf/userTicketCache": {
    async deleteUnsavedUserTickets() {
      throw new Error("ticket cleanup reached by null update fixture");
    },
  },
  "~/models/UserSettings": { UserSettings },
  express: { Router },
});
const httpApiPolicy = loadTypeScript("server/lib/httpApiPolicy.ts", {
  "./wsf/api": {
    // record the ordinary wrapper's post-effect status sample.
    getWsfStatus() {
      trace.push("status");
      return WSF_STATUS;
    },
  },
  cors: require("cors"),
  "express-rate-limit": require("express-rate-limit"),
  "shared/lib/sailingRecommendationResponse": {
    unavailableRecommendation() {
      throw new Error("sailing helper reached by user fixture");
    },
  },
});
const { httpCachePolicy } = loadTypeScript("server/lib/httpCachePolicy.ts", {});

const app = express();
app.set("etag", "strong");

// build one socketless Express request and response capture pair.
function transport(method, body) {
  const request = Object.create(app.request);
  const response = Object.create(app.response);
  const headers = new Map();
  Object.assign(request, {
    app,
    body,
    connection: { encrypted: true, remoteAddress: "203.0.113.17" },
    headers: { authorization: "Bearer fixture", host: "fixture.invalid" },
    method,
    originalUrl: "/api/user",
    res: response,
    socket: { encrypted: true, remoteAddress: "203.0.113.17" },
    url: "/api/user",
  });
  Object.defineProperty(request, "query", { value: {} });
  Object.defineProperty(response, "writableEnded", {
    value: false,
    writable: true,
  });
  Object.assign(response, {
    app,
    locals: { user: { iat: 1_777_777_777, sub: SUBJECT } },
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

// execute one actual user controller path without a listener.
async function execute(name, method, body) {
  activeCase = name;
  activeSettings = settings();
  trace = [];
  const pair = transport(method, body);
  httpCachePolicy(pair.request, pair.response, () => undefined);
  httpApiPolicy.wrapApiResponse(pair.request, pair.response, () => undefined);
  const handler =
    method === "GET" || method === "HEAD"
      ? userController.userRouter.get
      : method === "POST"
        ? userController.userRouter.post
        : userController.userRouter.delete;
  const result = await invoke(handler, pair.request, pair.response);
  // private failures use the actual shared API error boundary.
  if (result.forwarded !== undefined) {
    httpApiPolicy.apiErrorHandler(
      result.forwarded,
      pair.request,
      pair.response,
      () => undefined
    );
  }
  assert.ok(Buffer.isBuffer(pair.response.wire));
  const expectedTrace = {
    get: ["read", "supporter", "status"],
    head: ["read", "supporter", "status"],
    post: ["read", "update", "supporter", "status"],
    "delete-confirmation": ["status"],
    "delete-ack": ["delete", "status"],
    "delete-complete": ["delete", "status"],
    "delete-error": ["delete", "status"],
    "get-error": ["read", "status"],
  }[name];
  assert.deepEqual(trace, expectedTrace);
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
  const cases = [
    ["get", "GET", undefined],
    ["head", "HEAD", undefined],
    ["get-error", "GET", undefined],
    ["post", "POST", null],
    ["delete-confirmation", "DELETE", {}],
    ["delete-ack", "DELETE", { confirmation: "DELETE" }],
    ["delete-complete", "DELETE", { confirmation: "DELETE" }],
    ["delete-error", "DELETE", { confirmation: "DELETE" }],
  ];
  console.log("user route oracle begin");
  // preserve the same case order as the Rust differential fixture.
  for (const [name, method, body] of cases) {
    console.log(row(name, await execute(name, method, body)));
  }
  console.log("user route oracle end");
}

main().catch((error) => {
  console.error(error);
  process.exitCode = 1;
});
