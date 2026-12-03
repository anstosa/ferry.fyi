"use strict";

const assert = require("node:assert/strict");
const { readFileSync } = require("node:fs");
const path = require("node:path");
const { compileFunction } = require("node:vm");

const express = require("express");
const ts = require("typescript");

const HERE = path.dirname(
  require.resolve("./supporter_management_route_wire_node_fixture.cjs")
);
const ROOT = path.resolve(HERE, "../../..");
const SUBJECT = "auth0|supporter";
const CALLER_IP = "203.0.113.17";
const WSF_STATUS = { coreReady: true, offline: false, warming: false };
const MANAGEMENT_URL = 'https://billing.example.invalid/one-"time"\n';

let activeCase;
let trace = [];

// capture the actual controller registrations without a listener.
function Router() {
  const routes = { middleware: [] };
  return Object.assign(routes, {
    // retain controller-local middleware order.
    use(handler) {
      routes.middleware.push(handler);
    },
    // retain but never execute the separate status route.
    get(routePath, handler) {
      assert.equal(routePath, "/");
      routes.get = handler;
    },
    // retain management separately from reconciliation.
    post(routePath, handler) {
      // select only the requested management handler.
      if (routePath === "/management") {
        routes.management = handler;
      } else {
        assert.equal(routePath, "/reconcile");
        routes.reconcile = handler;
      }
    },
    // retain but never execute the preference route.
    put(routePath, handler) {
      assert.equal(routePath, "/preferences");
      routes.preferences = handler;
    },
  });
}

// transpile exact typescript source with a closed dependency map.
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
      throw new Error(`unreviewed management wire dependency: ${specifier}`);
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

class SupporterAuthorizationError extends Error {}
class SupporterRateLimitError extends Error {
  // retain the exact controller-visible retry value.
  constructor(retryAfterSeconds) {
    super("Supporter provider action rate limited");
    this.retryAfterSeconds = retryAfterSeconds;
  }
}

const supporterEffects = {
  SupporterAuthorizationError,
  SupporterRateLimitError,
  // preserve the authenticated subject and decoded caller IP.
  async createSupporterManagementLink(subject, callerIp) {
    assert.equal(subject, SUBJECT);
    assert.equal(callerIp, CALLER_IP);
    trace.push("management");
    // retain the controller-owned durable rate response.
    if (activeCase === "rate") {
      throw new SupporterRateLimitError(45);
    }
    // retain private failures forwarded to the shared error handler.
    if (activeCase === "error") {
      throw new Error("private management provider detail");
    }
    assert.equal(activeCase, "success");
    return MANAGEMENT_URL;
  },
  getSupporterStatus() {
    throw new Error("status effect reached by management fixture");
  },
  reconcileSupporterSubject() {
    throw new Error("reconcile effect reached by management fixture");
  },
  setSupporterAdsEnabled() {
    throw new Error("preference effect reached by management fixture");
  },
};

const supporterController = loadTypeScript(
  "server/controllers/api/supporter.ts",
  {
    "shared/lib/objects": {
      isObject(value) {
        return typeof value === "object" && value !== null;
      },
    },
    "~/lib/supporter": supporterEffects,
    express: { Router },
  }
);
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
      throw new Error("sailing helper reached by management fixture");
    },
  },
});
const { httpCachePolicy } = loadTypeScript("server/lib/httpCachePolicy.ts", {});

const app = express();
app.set("etag", "strong");

// build one socketless express request and response capture pair.
function transport() {
  const request = Object.create(app.request);
  const response = Object.create(app.response);
  const headers = new Map();
  Object.assign(request, {
    app,
    body: { ignored: true },
    connection: { encrypted: true, remoteAddress: CALLER_IP },
    headers: { authorization: "Bearer fixture", host: "fixture.invalid" },
    method: "POST",
    originalUrl: "/api/supporter/management",
    res: response,
    socket: { encrypted: true, remoteAddress: CALLER_IP },
    url: "/api/supporter/management",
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
    // retain exact values selected by express and middleware.
    setHeader(name, value) {
      headers.set(name.toLowerCase(), value);
    },
    // support empty-status cleanup in the inherited sender.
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

// invoke one middleware or handler and retain its forwarded error.
async function invoke(handler, request, response) {
  let continued = false;
  let forwarded;
  await handler(request, response, (error) => {
    continued = error === undefined;
    forwarded = error;
  });
  return { continued, forwarded };
}

// execute actual management middleware and handler without a listener.
async function execute() {
  const pair = transport();
  httpCachePolicy(pair.request, pair.response, () => undefined);
  httpApiPolicy.wrapApiResponse(pair.request, pair.response, () => undefined);
  // apply controller-local private metadata before the handler.
  for (const middleware of supporterController.supporterRouter.middleware) {
    const result = await invoke(middleware, pair.request, pair.response);
    assert.equal(result.forwarded, undefined);
    assert.equal(result.continued, true);
  }
  const result = await invoke(
    supporterController.supporterRouter.management,
    pair.request,
    pair.response
  );
  // private failures use the shared API error boundary.
  if (result.forwarded !== undefined) {
    httpApiPolicy.apiErrorHandler(
      result.forwarded,
      pair.request,
      pair.response,
      () => undefined
    );
  }
  assert.ok(Buffer.isBuffer(pair.response.wire));
  assert.deepEqual(trace, ["management", "status"]);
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
    response.getHeader("x-robots-tag"),
    response.getHeader("retry-after") ?? "-",
    response.getHeader("www-authenticate") ?? "-",
    response.getHeader("content-length"),
    response.getHeader("etag"),
    response.wire.toString("hex"),
  ].join("\t");
}

// execute all controller-owned management outcomes in source order.
async function main() {
  const rows = [];
  // run each route state with fresh trace state.
  for (const scenario of ["success", "rate", "error"]) {
    activeCase = scenario;
    trace = [];
    rows.push(row(scenario, await execute()));
  }
  process.stdout.write(
    `supporter management route oracle begin\n${rows.join("\n")}\nsupporter management route oracle end\n`
  );
}

// surface one exact-source fixture failure.
main().catch((error) => {
  process.stderr.write(`${error.stack}\n`);
  process.exitCode = 1;
});
