"use strict";

const assert = require("node:assert/strict");
const { readFileSync } = require("node:fs");
const path = require("node:path");
const { compileFunction } = require("node:vm");

const express = require("express");
const ts = require("typescript");

const HERE = path.dirname(
  require.resolve("./ticket_read_route_actual_oracle.cjs")
);
const ROOT = path.resolve(HERE, "../../..");
const WSF_STATUS = { coreReady: true, offline: false, warming: false };
let statusCalls = 0;
let deleteCalls = 0;

// capture exact registered handlers without a listener
function Router() {
  return {
    reads: new Map(),
    deletes: new Map(),
    get(route, handler) {
      this.reads.set(route, handler);
    },
    delete(route, handler) {
      this.deletes.set(route, handler);
    },
  };
}

// transpile one exact source module with reviewed inert dependencies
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
  // fail on current source syntax drift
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
  // admit only explicit dependencies
  function load(specifier) {
    if (!Object.hasOwn(dependencies, specifier)) {
      throw new Error(`unreviewed ticket oracle dependency: ${specifier}`);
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

// preserve the controller's exact instanceof branch
class TicketLookupUnavailableError extends Error {
  // retain optional safe upstream status
  constructor(message, status) {
    super(message);
    this.name = "TicketLookupUnavailableError";
    this.status = status;
  }
}

// return only inert representative lookup outcomes
async function lookupTicket(ticketId) {
  switch (ticketId) {
    case "found":
      return {
        sourceUpdatedAt: 123.5,
        ticket: {
          description: "fixture",
          id: "found",
          name: "Fixture ticket",
          plu: "",
          price: "$0.00",
          status: "Valid",
          usesRemaining: 2,
        },
      };
    case "missing":
      return { sourceUpdatedAt: 123.5, ticket: null };
    case "unavailable":
      throw new TicketLookupUnavailableError("fixture unavailable", 429);
    case "unavailable-no-status":
      throw new TicketLookupUnavailableError("fixture unavailable");
    case "failed":
      throw new Error("private fixture failure");
    default:
      throw new Error("unexpected ticket fixture");
  }
}

const ticketController = loadTypeScript("server/controllers/api/tickets.ts", {
  "~/lib/wsf/ticket": { TicketLookupUnavailableError },
  "~/lib/wsf/ticketLookup": {
    // execute only an inert ordinary scoped deletion outcome
    async forgetTicket(ticketId, subject) {
      assert.equal(subject, "auth0|fixture");
      deleteCalls += 1;
      if (ticketId === "failed") throw new Error("private fixture failure");
    },
    lookupTicket,
  },
  express: { Router },
});
const httpApiPolicy = loadTypeScript("server/lib/httpApiPolicy.ts", {
  "./wsf/api": {
    getWsfStatus() {
      statusCalls += 1;
      return WSF_STATUS;
    },
  },
  cors: require("cors"),
  "express-rate-limit": require("express-rate-limit"),
  "shared/lib/sailingRecommendationResponse": {
    // paid-provider fallback is outside this route
    unavailableRecommendation() {
      throw new Error("unreachable recommendation helper");
    },
  },
});
const { httpCachePolicy } = loadTypeScript("server/lib/httpCachePolicy.ts", {});

// retain the installed Express sender with capture-only request and response objects
const app = express();
app.set("etag", "strong");

async function capture(method, id, subject = undefined) {
  statusCalls = 0;
  deleteCalls = 0;
  const request = Object.create(app.request);
  const response = Object.create(app.response);
  const headers = new Map();
  const url = "/api/tickets/" + id;
  Object.assign(request, {
    app,
    connection: { encrypted: true },
    socket: { encrypted: true },
    headers: { host: "ferry.invalid" },
    method,
    originalUrl: url,
    params: { ticketId: id },
    res: response,
    url,
  });
  Object.defineProperty(response, "writableEnded", {
    value: false,
    writable: true,
  });
  Object.assign(response, {
    app,
    req: request,
    statusCode: 200,
    locals: subject ? { user: { sub: subject } } : {},
    getHeader(key) {
      return headers.get(key.toLowerCase());
    },
    setHeader(key, value) {
      headers.set(key.toLowerCase(), value);
    },
    removeHeader(key) {
      headers.delete(key.toLowerCase());
    },
    end(chunk, encoding) {
      assert.equal(this.writableEnded, false);
      this.writableEnded = true;
      this.wire = Buffer.from(chunk === undefined ? "" : chunk, encoding);
    },
  });
  httpCachePolicy(request, response, () => undefined);
  httpApiPolicy.wrapApiResponse(request, response, () => undefined);
  try {
    const handlers =
      method === "DELETE"
        ? ticketController.ticketRouter.deletes
        : ticketController.ticketRouter.reads;
    await handlers.get("/:ticketId")(request, response);
  } catch (error) {
    httpApiPolicy.apiErrorHandler(error, request, response, () => undefined);
  }
  assert.equal(response.writableEnded, true);
  return response;
}

// compare exact current controller bytes and implicit HEAD metadata
async function main() {
  const cases = [
    [
      "success",
      "/api/tickets/found",
      200,
      '{"wsfStatus":{"coreReady":true,"offline":false,"warming":false},"body":{"description":"fixture","id":"found","name":"Fixture ticket","plu":"","price":"$0.00","status":"Valid","usesRemaining":2,"sourceUpdatedAt":123.5}}',
    ],
    [
      "missing",
      "/api/tickets/missing",
      404,
      '{"wsfStatus":{"coreReady":true,"offline":false,"warming":false},"body":{"error":"ticket_not_found"}}',
    ],
    [
      "unavailable",
      "/api/tickets/unavailable",
      503,
      '{"wsfStatus":{"coreReady":true,"offline":false,"warming":false},"body":{"error":"ticket_lookup_unavailable","message":"fixture unavailable","status":429}}',
    ],
    [
      "unavailable-no-status",
      "/api/tickets/unavailable-no-status",
      503,
      '{"wsfStatus":{"coreReady":true,"offline":false,"warming":false},"body":{"error":"ticket_lookup_unavailable","message":"fixture unavailable"}}',
    ],
    [
      "failed",
      "/api/tickets/failed",
      500,
      '{"body":{"error":"internal_error"},"wsfStatus":{"coreReady":true,"offline":false,"warming":false}}',
    ],
  ];
  // verify every current controller branch through actual serialization
  for (const [name, url, status, expected] of cases) {
    const response = await capture("GET", url.split("/").at(-1));
    assert.equal(response.statusCode, status, name);
    assert.equal(response.wire.toString("utf8"), expected, name);
    assert.equal(response.getHeader("cache-control"), "no-store", name);
    assert.equal(response.getHeader("cdn-cache-control"), "no-store", name);
    assert.equal(response.getHeader("surrogate-control"), "no-store", name);
    // all controller and shared-error failures are nonindexable
    if (status >= 400) {
      assert.equal(response.getHeader("x-robots-tag"), "noindex, noarchive");
    }
    process.stdout.write(`TICKET_READ_ROUTE\t${name}\t${expected}\n`);
  }

  const success = cases[0][3];
  const head = await capture("HEAD", cases[0][1].split("/").at(-1));
  assert.equal(head.statusCode, 200);
  assert.equal(head.wire.length, 0);
  assert.equal(
    Number(head.getHeader("content-length")),
    Buffer.byteLength(success)
  );
  // compare ordinary deletion success, absence of identity, and private effect failure
  for (const [name, id, subject] of [
    ["delete", "fixture-ticket", "auth0|fixture"],
    ["delete-anonymous", "fixture-ticket", undefined],
    ["delete-failure", "failed", "auth0|fixture"],
  ]) {
    const response = await capture("DELETE", id, subject);
    console.log(
      [
        "TICKET_DELETE_ROUTE",
        name,
        response.statusCode,
        ...[
          "content-length",
          "etag",
          "cache-control",
          "cdn-cache-control",
          "surrogate-control",
          "content-type",
          "x-robots-tag",
        ].map((key) => response.getHeader(key) ?? "-"),
        response.wire.toString("hex"),
        deleteCalls,
        statusCalls,
      ].join("\t")
    );
  }
}

main().catch((error) => {
  process.stderr.write(`${error.stack}\n`);
  process.exitCode = 1;
});
