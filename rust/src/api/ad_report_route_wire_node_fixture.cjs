"use strict";

const assert = require("node:assert/strict");
const { readFileSync } = require("node:fs");
const path = require("node:path");
const { compileFunction } = require("node:vm");

const express = require("express");
const ts = require("typescript");

const HERE = path.dirname(
  require.resolve("./ad_report_route_wire_node_fixture.cjs")
);
const ROOT = path.resolve(HERE, "../../..");
const TOKEN = "adr_fixture-private";

let activeCase;
let trace = [];

// capture exact report route registrations without a listener.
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
    // retain each static GET and implicit HEAD route.
    get(routePath, ...handlers) {
      register("GET", routePath, handlers);
    },
    // retain each parsed and limited report POST route.
    post(routePath, ...handlers) {
      register("POST", routePath, handlers);
    },
    // retain the unused legacy host router middleware registration.
    use(...handlers) {
      register("USE", "*", handlers);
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
      throw new Error(`unreviewed ad report dependency: ${specifier}`);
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
};

const campaign = {
  advertiserName: "Island Coffee",
  arrivalTerminalId: "7",
  body: "Open early",
  departureTerminalId: "3",
  endedEarlyAt: null,
  endsAt: new Date("2026-09-01T07:00:00.000Z"),
  headline: "Coffee near the terminal",
  id: "campaign-fixture",
  placementKey: "schedule--3--7",
  reportName: "September sponsor",
  slot: "schedule",
  startsAt: new Date("2026-08-05T07:00:00.000Z"),
  targetUrl: "https://example.invalid/menu",
};
const daily = [
  {
    businessDate: "2026-08-05",
    clickCount: "7",
    opportunityCount: "123",
    servedCount: "229",
    viewableCount: "183",
  },
];

const AdCampaign = {
  // return one immutable source-shaped campaign row.
  async findByPk(id) {
    assert.equal(id, "campaign-fixture");
    trace.push("campaign");
    return campaign;
  },
};
const AdCampaignDailyMetric = {
  // return one ascending source-shaped aggregate row.
  async findAll(query) {
    assert.deepEqual(query.order, [["businessDate", "ASC"]]);
    assert.equal(query.where.campaignId, "campaign-fixture");
    trace.push("daily");
    return daily;
  },
};
const AdReportShare = {
  // return only campaign identity without retaining the opaque token digest.
  async findOne(query) {
    assert.deepEqual(query.attributes, ["campaignId"]);
    assert.equal(query.where.revokedAt, null);
    assert.equal(typeof query.where.tokenHash, "string");
    trace.push("share");
    return activeCase.includes("missing")
      ? null
      : { campaignId: "campaign-fixture" };
  },
};

const adCampaigns = loadTypeScript("server/lib/admin/adCampaigns.ts", {
  "~/lib/db": { db: {} },
  "~/models/AdCampaign": { AdCampaign },
  "~/models/AdCampaignDailyMetric": { AdCampaignDailyMetric },
  "~/models/AdPlacement": { AdPlacement: {} },
  "~/models/AdPlacementDailyMetric": { AdPlacementDailyMetric: {} },
  "~/models/AdPlacementHourlyMetric": { AdPlacementHourlyMetric: {} },
  "~/models/AdReportShare": { AdReportShare },
  crypto: require("node:crypto"),
  luxon: require("luxon"),
  sequelize: require("sequelize"),
  "shared/contracts/ads": { parseAdPlacementKey: () => null },
  "shared/lib/objects": objects,
});

const expressStub = {
  Router,
  // preserve the parser's position after an already-decoded inert body.
  json(options) {
    assert.deepEqual(options, { limit: "4kb" });
    return (_request, _response, next) => {
      trace.push("json");
      next();
    };
  },
};

// emulate the reviewed draft-8 limiter response fields deterministically.
function rateLimit(options) {
  assert.equal(options.identifier, "ad-report-access");
  assert.equal(options.legacyHeaders, false);
  assert.equal(options.limit, 30);
  assert.equal(options.standardHeaders, "draft-8");
  assert.equal(options.windowMs, 60_000);
  return (_request, response, next) => {
    trace.push("limit");
    const blocked = activeCase === "rate";
    response.setHeader(
      "RateLimit",
      `"ad-report-access"; r=${blocked ? 0 : 29}; t=60`
    );
    response.setHeader(
      "RateLimit-Policy",
      '"ad-report-access"; q=30; w=60; pk=:Zml4dHVyZXBhcnQ=:'
    );
    // the limiter owns the refusal before report headers and lookup.
    if (blocked) {
      response.setHeader("Retry-After", "60");
      response.status(429).send("Too many requests, please try again later.");
      return;
    }
    next();
  };
}

const controller = loadTypeScript("server/controllers/static/adReports.ts", {
  "~/lib/admin/adCampaigns": adCampaigns,
  express: expressStub,
  "express-rate-limit": { rateLimit },
  "shared/lib/objects": objects,
});
const { httpCachePolicy } = loadTypeScript("server/lib/httpCachePolicy.ts", {});

const app = express();
app.set("etag", "strong");

// build one socketless Express request and response capture pair.
function transport(method, body, routePath, hostname) {
  const request = Object.create(app.request);
  const response = Object.create(app.response);
  const headers = new Map();
  Object.assign(request, {
    app,
    body,
    connection: { encrypted: true, remoteAddress: "203.0.113.17" },
    headers: { host: hostname },
    method,
    originalUrl: `/ad-reports${routePath}`,
    params: {},
    res: response,
    socket: { encrypted: true, remoteAddress: "203.0.113.17" },
    url: routePath,
  });
  Object.defineProperty(request, "query", { value: {} });
  Object.defineProperty(response, "writableEnded", {
    value: false,
    writable: true,
  });
  Object.assign(response, {
    app,
    locals: {},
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

// select one actual registered report chain and its inert inputs.
function selected(name) {
  switch (name) {
    case "legacy-html":
    case "legacy-head":
    case "legacy-script":
    case "legacy-script-head": {
      const router = controller.createLegacyAdReportRedirectRouter();
      const script = name.startsWith("legacy-script");
      return {
        body: undefined,
        host: "reports.santosa.family",
        method: name.endsWith("head") ? "HEAD" : "GET",
        path: script ? "/legacy-ad-report-redirect.js" : "/",
        prelude: router.routes.get("USE *").handler,
        route: router.routes.get(
          script ? "GET /legacy-ad-report-redirect.js" : "GET /"
        ),
      };
    }
    case "html":
    case "head":
      return {
        body: undefined,
        host: "ferry.fyi",
        method: name === "head" ? "HEAD" : "GET",
        path: "/",
        route: controller.createAdReportRouter().routes.get("GET /"),
      };
    case "css":
      return {
        method: "GET",
        host: "ferry.fyi",
        path: "/report.css",
        route: controller.createAdReportRouter().routes.get("GET /report.css"),
      };
    case "script":
      return {
        method: "GET",
        host: "ferry.fyi",
        path: "/report.js",
        route: controller.createAdReportRouter().routes.get("GET /report.js"),
      };
    case "data":
    case "data-missing":
    case "rate":
      return {
        body: { token: TOKEN },
        host: "ferry.fyi",
        method: "POST",
        path: "/report-data",
        route: controller
          .createAdReportRouter()
          .routes.get("POST /report-data"),
      };
    case "export":
    case "export-missing":
      return {
        body: { token: TOKEN },
        host: "ferry.fyi",
        method: "POST",
        path: "/report-export",
        route: controller
          .createAdReportRouter()
          .routes.get("POST /report-export"),
      };
    default:
      throw new Error(`unknown ad report fixture ${name}`);
  }
}

// execute one actual report controller chain without a listener.
async function execute(name) {
  activeCase = name;
  trace = [];
  const choice = selected(name);
  const pair = transport(choice.method, choice.body, choice.path, choice.host);
  httpCachePolicy(pair.request, pair.response, () => undefined);
  let continueToHandler = true;
  // admit the legacy router only through its actual hostname middleware.
  if (choice.prelude) {
    const result = await invoke(choice.prelude, pair.request, pair.response);
    assert.equal(result.forwarded, undefined);
    continueToHandler = result.continued;
  }
  // apply parser and limiter middleware in registered order.
  for (const middleware of choice.route.middleware) {
    const result = await invoke(middleware, pair.request, pair.response);
    assert.equal(result.forwarded, undefined);
    continueToHandler = result.continued;
    // a completed limiter response terminates the chain.
    if (pair.response.writableEnded) {
      break;
    }
  }
  // invoke only a chain that retained response ownership.
  if (continueToHandler && !pair.response.writableEnded) {
    const result = await invoke(
      choice.route.handler,
      pair.request,
      pair.response
    );
    assert.equal(result.forwarded, undefined);
  }
  assert.ok(Buffer.isBuffer(pair.response.wire));
  const expected = name.startsWith("legacy")
    ? []
    : name === "rate"
      ? ["json", "limit"]
      : name === "data-missing" || name === "export-missing"
        ? ["json", "limit", "share"]
        : name === "data" || name === "export"
          ? ["json", "limit", "share", "campaign", "daily"]
          : [];
  assert.deepEqual(trace, expected);
  return pair.response;
}

// convert one actual response into the byte-level differential protocol.
function row(name, response) {
  return [
    name,
    response.statusCode,
    response.getHeader("cache-control") ?? "-",
    response.getHeader("cdn-cache-control") ?? "-",
    response.getHeader("surrogate-control") ?? "-",
    response.getHeader("content-security-policy") ?? "-",
    response.getHeader("referrer-policy") ?? "-",
    response.getHeader("x-robots-tag") ?? "-",
    response.getHeader("ratelimit") ?? "-",
    response.getHeader("ratelimit-policy") ?? "-",
    response.getHeader("retry-after") ?? "-",
    response.getHeader("content-disposition") ?? "-",
    response.getHeader("content-type") ?? "-",
    response.getHeader("content-length") ?? "-",
    response.getHeader("etag") ?? "-",
    response.wire.toString("hex"),
  ].join("\t");
}

// emit the actual source controller's representative ordered response bytes.
async function main() {
  console.log("ad report route oracle begin");
  // preserve the same case order as the Rust differential fixture.
  for (const name of [
    "legacy-html",
    "legacy-head",
    "legacy-script",
    "legacy-script-head",
    "html",
    "head",
    "css",
    "script",
    "data",
    "data-missing",
    "export",
    "export-missing",
    "rate",
  ]) {
    console.log(row(name, await execute(name)));
  }
  console.log("ad report route oracle end");
}

main().catch((error) => {
  console.error(error);
  process.exitCode = 1;
});
