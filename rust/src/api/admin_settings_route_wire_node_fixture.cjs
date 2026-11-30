"use strict";

const assert = require("node:assert/strict");
const { readFileSync } = require("node:fs");
const path = require("node:path");
const { compileFunction } = require("node:vm");
const express = require("express");
const ts = require("typescript");

const root = path.resolve(__dirname, "../../..");
const status = { coreReady: true, offline: false, warming: false };
let ticketVariant;
let terminalVariant;

// record route handlers without constructing a listener.
function Router() {
  return {
    gets: new Map(),
    puts: new Map(),
    get(route, ...handlers) {
      this.gets.set(route, handlers.at(-1));
    },
    put(route, ...handlers) {
      this.puts.set(route, handlers.at(-1));
    },
  };
}

// evaluate one exact TypeScript source file with explicit inert bindings.
function load(relative, dependencies) {
  const filename = path.join(root, relative);
  const result = ts.transpileModule(readFileSync(filename, "utf8"), {
    compilerOptions: {
      esModuleInterop: true,
      module: ts.ModuleKind.CommonJS,
      target: ts.ScriptTarget.ES2022,
    },
    fileName: filename,
    reportDiagnostics: true,
  });
  assert.equal(result.diagnostics?.length ?? 0, 0);
  const module = { exports: {} };
  compileFunction(result.outputText, ["exports", "require", "module"], {
    filename,
  })(
    module.exports,
    (name) => {
      assert.ok(Object.hasOwn(dependencies, name), `${relative}: ${name}`);
      return dependencies[name];
    },
    module
  );
  return module.exports;
}

const objects = load("shared/lib/objects.ts", {
  "./arrays": {
    isArray: Array.isArray,
    isEmpty: (value) => value.length === 0,
  },
});
const ticketContracts = load("shared/contracts/tickets.ts", {});

// retain the current selected profile through the actual settings service.
const ticketControl = {
  userAgentProfile: "identified-contact",
  async update({ userAgentProfile }) {
    this.userAgentProfile = userAgentProfile;
  },
};

// model one inert singleton control without any database access.
class TicketLookupControl {
  static async findOrCreate() {
    // surface the ordinary unhandled read failure case.
    if (ticketVariant === "ticket-get-failure") {
      throw new Error("private fixture failure");
    }
    return [ticketControl];
  }
}

const ticketSettings = load("server/lib/wsf/ticketSettings.ts", {
  "shared/contracts/tickets": ticketContracts,
  "shared/lib/objects": objects,
  "~/models/TicketLookupControl": { TicketLookupControl },
});
const { adminTicketsRouter } = load("server/controllers/api/admin/tickets.ts", {
  express: { Router },
  "./confirmation": {
    requireTypedConfirmation() {
      // the final handler receives an already-confirmed safe body.
      return (_request, _response, next) => next();
    },
  },
  "~/lib/wsf/ticketSettings": ticketSettings,
  "~/lib/wsf/ticketLookup": { resetTicketLookupRuntime() {} },
});

const terminalContracts = load("shared/contracts/terminalLocations.ts", {});
const terminalLibrary = load("server/lib/terminalLocations.ts", {
  "shared/contracts/terminalLocations": terminalContracts,
  "shared/data/terminals.json": require(
    path.join(root, "shared/data/terminals.json")
  ),
});
const stored = {
  booth: { latitude: 47.6, longitude: -122.33 },
  dock: null,
  terminalId: "7",
  updatedAt: new Date("2026-11-23T00:00:00.000Z"),
};
const terminalLocationService = terminalLibrary.createTerminalLocationService({
  store: {
    async list() {
      // surface the controller's bounded list failure response.
      if (terminalVariant === "terminal-get-failure") {
        throw new Error("private fixture failure");
      }
      return [stored];
    },
    async read() {
      return stored;
    },
    async save(terminalId, points) {
      return { ...points, terminalId, updatedAt: stored.updatedAt };
    },
  },
  async getTerminals() {
    return [
      {
        abbreviation: "SEA",
        id: "7",
        location: { latitude: 47.601, longitude: -122.331 },
        name: "Seattle",
      },
    ];
  },
});
const { adminTerminalLocationsRouter } = load(
  "server/controllers/api/admin/terminalLocations.ts",
  {
    express: { Router },
    "./confirmation": {
      requireTypedConfirmation() {
        // the final handler receives an already-confirmed safe body.
        return (_request, _response, next) => next();
      },
    },
    "~/lib/terminalLocations": {
      terminalLocationService,
      TerminalLocationValidationError:
        terminalLibrary.TerminalLocationValidationError,
    },
  }
);

const policy = load("server/lib/httpApiPolicy.ts", {
  "./wsf/api": { getWsfStatus: () => status },
  cors: require("cors"),
  "express-rate-limit": require("express-rate-limit"),
  "shared/lib/sailingRecommendationResponse": {
    unavailableRecommendation() {
      throw new Error("unrelated helper");
    },
  },
});
const { httpCachePolicy } = load("server/lib/httpCachePolicy.ts", {});
const app = express();
app.set("etag", "strong");

// capture one actual controller send through inherited Express response methods.
async function run(name, method, url, handler, body = undefined, params = {}) {
  ticketVariant = name;
  terminalVariant = name;
  const request = Object.create(app.request);
  const response = Object.create(app.response);
  const headers = new Map();
  Object.assign(request, {
    app,
    body,
    connection: { encrypted: true },
    headers: { host: "ferry.invalid" },
    method,
    originalUrl: url,
    params,
    res: response,
    socket: { encrypted: true },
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
  policy.wrapApiResponse(request, response, () => undefined);
  try {
    await handler(request, response);
  } catch (error) {
    policy.apiErrorHandler(error, request, response, () => undefined);
  }
  assert.equal(response.writableEnded, true);
  console.log(
    [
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
    ].join("\t")
  );
}

// exercise only ordinary already-authorized controller outcomes.
async function main() {
  const ticketGet = adminTicketsRouter.gets.get("/");
  const ticketPut = adminTicketsRouter.puts.get("/settings");
  const terminalGet = adminTerminalLocationsRouter.gets.get("/");
  const terminalPut = adminTerminalLocationsRouter.puts.get("/:terminalId");
  await run("ticket-get", "GET", "/api/admin/tickets/", ticketGet);
  await run("ticket-head", "HEAD", "/api/admin/tickets/", ticketGet);
  await run("ticket-put", "PUT", "/api/admin/tickets/settings", ticketPut, {
    action: "save-ticket-lookup-settings",
    selectedUserAgentProfile: "identified-minimal",
    target: "ticket-lookup:settings",
  });
  await run(
    "ticket-put-invalid",
    "PUT",
    "/api/admin/tickets/settings",
    ticketPut,
    {
      action: "save-ticket-lookup-settings",
      selectedUserAgentProfile: "unavailable-profile",
      target: "ticket-lookup:settings",
    }
  );
  await run("ticket-get-failure", "GET", "/api/admin/tickets/", ticketGet);
  await run(
    "terminal-get",
    "GET",
    "/api/admin/terminal-locations/",
    terminalGet
  );
  await run(
    "terminal-head",
    "HEAD",
    "/api/admin/terminal-locations/",
    terminalGet
  );
  await run(
    "terminal-put",
    "PUT",
    "/api/admin/terminal-locations/7",
    terminalPut,
    {
      action: "save-terminal-locations",
      booth: { latitude: 47.6, longitude: -122.33 },
      dock: null,
      target: "terminal:7",
    },
    { terminalId: "7" }
  );
  await run(
    "terminal-get-failure",
    "GET",
    "/api/admin/terminal-locations/",
    terminalGet
  );
  await run(
    "terminal-put-invalid",
    "PUT",
    "/api/admin/terminal-locations/7",
    terminalPut,
    {
      action: "save-terminal-locations",
      booth: { latitude: 47.6, longitude: -122.33 },
      dock: { latitude: 1, longitude: 1 },
      target: "terminal:7",
    },
    { terminalId: "7" }
  );
}

main().catch((error) => {
  console.error(error);
  process.exitCode = 1;
});
