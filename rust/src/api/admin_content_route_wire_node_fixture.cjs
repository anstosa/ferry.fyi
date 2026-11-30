"use strict";

const assert = require("node:assert/strict");
const { readFileSync } = require("node:fs");
const path = require("node:path");
const { compileFunction } = require("node:vm");

const express = require("express");
const ts = require("typescript");

const HERE = path.dirname(
  require.resolve("./admin_content_route_wire_node_fixture.cjs")
);
const ROOT = path.resolve(HERE, "../../..");
const STATUS = { coreReady: true, offline: false, warming: false };
const ANNOUNCEMENT = {
  body: "Body",
  id: "00000000-0000-4000-8000-000000000001",
  published: false,
  title: "Notice",
};
const CRAWLER = {
  aiCrawlers: "disallow",
  disallowPaths: ["/account", "/admin"],
};
const MAINTENANCE = { enabled: true, message: "Brief notice" };
const SETTINGS = {
  crawlerPolicy: CRAWLER,
  leaderboardIndexingEnabled: true,
  leaderboardSharingEnabled: false,
  maintenance: MAINTENANCE,
};
const CONTENT = {
  announcements: [ANNOUNCEMENT],
  crawlerPolicy: CRAWLER,
  leaderboardIndexingEnabled: true,
  leaderboardSharingEnabled: false,
  maintenance: MAINTENANCE,
};

let activeCase;
let trace = [];

// capture exact content route registrations without a listener.
function Router() {
  const routes = { puts: new Map() };
  return Object.assign(routes, {
    // retain the owner content read handler.
    get(routePath, handler) {
      assert.equal(routePath, "/");
      routes.get = { handler, middleware: [] };
    },
    // retain the confirmed create chain.
    post(routePath, middleware, handler) {
      assert.equal(routePath, "/announcements");
      routes.post = { handler, middleware: [middleware] };
    },
    // retain each confirmed update chain by path.
    put(routePath, middleware, handler) {
      routes.puts.set(routePath, { handler, middleware: [middleware] });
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
      throw new Error(`unreviewed admin content dependency: ${specifier}`);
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
        "publish-announcement",
        "set-maintenance-banner",
        "save-site-settings",
        "update-crawler-policy",
      ],
    },
    "shared/lib/objects": objects,
  }
);

const contentService = {
  // return the complete inert content projection or one private failure.
  async getAdminContent() {
    trace.push("read");
    // forward private read failures to the shared API handler.
    if (activeCase === "failure") {
      throw new Error("private content read failure");
    }
    return CONTENT;
  },
  // return one inert server-identified announcement.
  async createAnnouncement() {
    trace.push("mutation");
    return ANNOUNCEMENT;
  },
  // return one inert route-identified announcement.
  async saveAnnouncement(id) {
    assert.equal(id, ANNOUNCEMENT.id);
    trace.push("mutation");
    return ANNOUNCEMENT;
  },
  // return one inert maintenance update.
  async setMaintenance() {
    trace.push("mutation");
    return MAINTENANCE;
  },
  // return one inert combined settings update.
  async saveSiteSettings() {
    trace.push("mutation");
    return SETTINGS;
  },
  // return one inert crawler policy update.
  async setCrawlerPolicy() {
    trace.push("mutation");
    return CRAWLER;
  },
  // return one inert leaderboard discovery update.
  async setLeaderboardDiscovery() {
    trace.push("mutation");
    return { indexingEnabled: false, sharingEnabled: true };
  },
};

const controller = loadTypeScript("server/controllers/api/admin/content.ts", {
  "./confirmation": confirmation,
  "~/lib/admin/content": contentService,
  express: { Router },
});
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
      throw new Error("sailing helper reached by content fixture");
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
    body,
    connection: { encrypted: true, remoteAddress: "203.0.113.17" },
    headers: { authorization: "Bearer fixture", host: "fixture.invalid" },
    method,
    originalUrl: "/api/admin/content",
    params,
    res: response,
    socket: { encrypted: true, remoteAddress: "203.0.113.17" },
    url: "/api/admin/content",
  });
  Object.defineProperty(request, "query", { value: {} });
  Object.defineProperty(response, "writableEnded", {
    value: false,
    writable: true,
  });
  Object.assign(response, {
    app,
    locals: { user: { sub: "auth0|owner" } },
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
function confirmed(action, target, fields) {
  return {
    action,
    confirmation: `CONFIRM ${action} ${target}`,
    target,
    ...fields,
  };
}

// select the actual registered controller chain and its request inputs.
function selected(name) {
  switch (name) {
    case "get":
    case "head":
    case "failure":
      return {
        body: undefined,
        method: name === "head" ? "HEAD" : "GET",
        route: controller.adminContentRouter.get,
      };
    case "announcement-create":
      return {
        body: confirmed("publish-announcement", "announcement:new", {
          title: "Notice",
          body: "Body",
          published: false,
        }),
        method: "POST",
        route: controller.adminContentRouter.post,
      };
    case "announcement-update":
      return {
        body: confirmed(
          "publish-announcement",
          `announcement:${ANNOUNCEMENT.id}`,
          { title: "Notice", body: "Body", published: false }
        ),
        method: "PUT",
        params: { id: ANNOUNCEMENT.id },
        route: controller.adminContentRouter.puts.get("/announcements/:id"),
      };
    case "maintenance":
      return {
        body: confirmed(
          "set-maintenance-banner",
          "site:maintenance",
          MAINTENANCE
        ),
        method: "PUT",
        route: controller.adminContentRouter.puts.get("/maintenance"),
      };
    case "settings":
      return {
        body: confirmed("save-site-settings", "site:settings", SETTINGS),
        method: "PUT",
        route: controller.adminContentRouter.puts.get("/settings"),
      };
    case "crawler":
      return {
        body: confirmed(
          "update-crawler-policy",
          "site:crawler-policy",
          CRAWLER
        ),
        method: "PUT",
        route: controller.adminContentRouter.puts.get("/crawler-policy"),
      };
    case "leaderboard":
      return {
        body: confirmed("update-crawler-policy", "site:leaderboard-discovery", {
          indexingEnabled: false,
          sharingEnabled: true,
        }),
        method: "PUT",
        route: controller.adminContentRouter.puts.get("/leaderboard-discovery"),
      };
    case "invalid":
      return {
        body: { action: "save-site-settings" },
        method: "PUT",
        route: controller.adminContentRouter.puts.get("/settings"),
      };
    default:
      throw new Error(`unknown content fixture ${name}`);
  }
}

// execute one actual content controller chain without a listener.
async function execute(name) {
  activeCase = name;
  trace = [];
  const choice = selected(name);
  const pair = transport(choice.method, choice.body, choice.params);
  httpCachePolicy(pair.request, pair.response, () => undefined);
  httpApiPolicy.wrapApiResponse(pair.request, pair.response, () => undefined);
  let continueToHandler = true;
  // apply the actual typed confirmation middleware before mutation handlers.
  for (const middleware of choice.route.middleware) {
    const result = await invoke(middleware, pair.request, pair.response);
    assert.equal(result.forwarded, undefined);
    continueToHandler = result.continued;
  }
  // stop after a typed confirmation response exactly as Express does.
  if (continueToHandler) {
    const result = await invoke(
      choice.route.handler,
      pair.request,
      pair.response
    );
    // private read failures use the actual shared error boundary.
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
    name === "invalid"
      ? ["status"]
      : name === "get" || name === "head" || name === "failure"
        ? ["read", "status"]
        : ["mutation", "status"];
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
  console.log("admin content route oracle begin");
  // preserve the same source case order as the Rust fixture.
  for (const name of [
    "get",
    "head",
    "announcement-create",
    "announcement-update",
    "maintenance",
    "settings",
    "crawler",
    "leaderboard",
    "invalid",
    "failure",
  ]) {
    console.log(row(name, await execute(name)));
  }
  console.log("admin content route oracle end");
}

main().catch((error) => {
  console.error(error);
  process.exitCode = 1;
});
