"use strict";

const assert = require("node:assert/strict");
const { readFileSync } = require("node:fs");
const path = require("node:path");
const { compileFunction } = require("node:vm");
const express = require("express");
const ts = require("typescript");

const root = path.resolve(__dirname, "../../..");
const status = { coreReady: true, offline: false, warming: false };
const campaignId = "00000000-0000-4000-8000-000000000001";
const shareId = "00000000-0000-4000-8000-000000000002";
let variant;
let uuidIndex = 0;

process.env.BASE_URL = "https://ferry.invalid";

// record route handlers without constructing a listener.
function Router() {
  return {
    gets: new Map(),
    posts: new Map(),
    puts: new Map(),
    get(route, ...handlers) {
      this.gets.set(route, handlers.at(-1));
    },
    post(route, ...handlers) {
      this.posts.set(route, handlers.at(-1));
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
const adContracts = {
  // admit only the canonical placement used by this ordinary fixture.
  parseAdPlacementKey(value) {
    return value === "schedule--3--7"
      ? {
          arrivalTerminalId: "7",
          departureTerminalId: "3",
          slot: "schedule",
        }
      : null;
  },
};

// construct one inert model row consumed by the actual projector.
function campaignRow(overrides = {}) {
  return {
    advertiserName: "Island Coffee",
    arrivalTerminalId: "7",
    body: "Open early",
    departureTerminalId: "3",
    endedEarlyAt: null,
    endsAt: new Date("2026-09-01T07:00:00.000Z"),
    headline: "Coffee nearby",
    id: campaignId,
    placementKey: "schedule--3--7",
    reportName: "September sponsor",
    slot: "schedule",
    startsAt: new Date("2026-08-05T07:00:00.000Z"),
    targetUrl: "https://example.invalid/menu",
    ...overrides,
  };
}

// construct one inert share row consumed by the actual projector.
function shareRow(revoked = false) {
  return {
    campaignId,
    createdAt: new Date("2026-08-28T12:00:00.000Z"),
    id: shareId,
    revokedAt: revoked ? new Date("2026-08-29T12:00:00.000Z") : null,
  };
}

const AdCampaign = {
  async findAll() {
    return [campaignRow()];
  },
  async findByPk() {
    // model the ordinary unhandled report lookup failure.
    return variant === "campaign-failure" ? null : campaignRow();
  },
  async create(input) {
    return campaignRow(input);
  },
};
const AdCampaignDailyMetric = {
  async findAll() {
    return [
      {
        businessDate: "2026-08-05",
        clickCount: "7",
        opportunityCount: "123",
        servedCount: "229",
        viewableCount: "183",
      },
    ];
  },
};
const AdPlacement = {
  async findAll() {
    return [{ key: "schedule--3--7" }, { key: "home" }];
  },
  async findByPk() {
    return {
      advertiserName: "Island Coffee",
      arrivalTerminalId: "7",
      body: "Open early",
      ctaLabel: "Visit",
      departureTerminalId: "3",
      headline: "Coffee nearby",
      key: "schedule--3--7",
      slot: "schedule",
      targetUrl: "https://example.invalid/menu",
    };
  },
};
const AdPlacementDailyMetric = {
  async findAll() {
    return [
      {
        businessDate: "2026-08-20",
        opportunityCount: "30",
        placementKey: "schedule--3--7",
      },
      {
        businessDate: "2026-08-20",
        opportunityCount: "20",
        placementKey: "home",
      },
    ];
  },
};
const AdPlacementHourlyMetric = {
  async findAll() {
    return [
      {
        businessDate: "2026-08-20",
        businessHour: 8,
        opportunityCount: "30",
      },
    ];
  },
};
const AdReportShare = {
  async findAll() {
    return [shareRow(false)];
  },
  async create() {
    return shareRow(false);
  },
  async findByPk() {
    return shareRow(true);
  },
};
const db = {
  async query(sql) {
    // preserve schedule overlap reads separately from inert revoke updates.
    return sql.includes('SELECT "id"') ? [] : [0];
  },
  async transaction(callback) {
    return callback({ LOCK: { UPDATE: "UPDATE" } });
  },
};

const campaigns = load("server/lib/admin/adCampaigns.ts", {
  crypto: {
    createHash() {
      return {
        update() {
          return this;
        },
        digest() {
          return "inert-digest";
        },
      };
    },
    randomBytes() {
      return { toString: () => "inert-sentinel" };
    },
    randomUUID() {
      const ids = [campaignId, shareId];
      return ids[uuidIndex++] ?? shareId;
    },
  },
  luxon: require("luxon"),
  sequelize: {
    Op: { between: Symbol("between") },
    QueryTypes: { SELECT: "SELECT", UPDATE: "UPDATE" },
  },
  "shared/contracts/ads": adContracts,
  "shared/lib/objects": objects,
  "~/lib/db": { db },
  "~/models/AdCampaign": { AdCampaign },
  "~/models/AdCampaignDailyMetric": { AdCampaignDailyMetric },
  "~/models/AdPlacement": { AdPlacement },
  "~/models/AdPlacementDailyMetric": { AdPlacementDailyMetric },
  "~/models/AdPlacementHourlyMetric": { AdPlacementHourlyMetric },
  "~/models/AdReportShare": { AdReportShare },
});
const { adminAdsRouter } = load("server/controllers/api/admin/ads.ts", {
  express: { Router },
  "./confirmation": {
    requireTypedConfirmation() {
      // the final handler receives an already-confirmed safe body.
      return (_request, _response, next) => next();
    },
  },
  "shared/contracts/ads": adContracts,
  "~/lib/admin/adCampaigns": campaigns,
});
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
async function run(
  name,
  method,
  url,
  handler,
  { body = undefined, params = {}, query = {} } = {}
) {
  variant = name;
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
  Object.defineProperty(request, "query", { value: query });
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
        "content-disposition",
      ].map((key) => response.getHeader(key) ?? "-"),
      response.wire.toString("hex"),
    ].join("\t")
  );
}

// exercise only ordinary already-authorized controller outcomes.
async function main() {
  const get = adminAdsRouter.gets;
  const post = adminAdsRouter.posts;
  await run(
    "campaign-list",
    "GET",
    "/api/admin/ads/campaigns",
    get.get("/campaigns")
  );
  await run(
    "campaign-head",
    "HEAD",
    "/api/admin/ads/campaigns",
    get.get("/campaigns")
  );
  await run(
    "campaign-post",
    "POST",
    "/api/admin/ads/campaigns",
    post.get("/campaigns"),
    {
      body: {
        action: "schedule-ad-campaign",
        endsAt: "2026-09-01T07:00:00.000Z",
        placementKey: "schedule--3--7",
        reportName: "September sponsor",
        startsAt: "2026-08-05T07:00:00.000Z",
        target: "ad-campaign:schedule--3--7",
      },
    }
  );
  await run(
    "campaign-report",
    "GET",
    `/api/admin/ads/reports/campaigns/${campaignId}`,
    get.get("/reports/campaigns/:id"),
    { params: { id: campaignId } }
  );
  await run(
    "campaign-csv",
    "GET",
    `/api/admin/ads/reports/campaigns/${campaignId}.csv`,
    get.get("/reports/campaigns/:id.csv"),
    { params: { id: campaignId } }
  );
  await run(
    "campaign-csv-head",
    "HEAD",
    `/api/admin/ads/reports/campaigns/${campaignId}.csv`,
    get.get("/reports/campaigns/:id.csv"),
    { params: { id: campaignId } }
  );
  await run(
    "campaign-shares",
    "GET",
    `/api/admin/ads/campaigns/${campaignId}/shares`,
    get.get("/campaigns/:id/shares"),
    { params: { id: campaignId } }
  );
  await run(
    "campaign-share-post",
    "POST",
    `/api/admin/ads/campaigns/${campaignId}/shares`,
    post.get("/campaigns/:id/shares"),
    {
      body: {
        action: "create-ad-report-share",
        target: `ad-campaign:${campaignId}:share`,
      },
      params: { id: campaignId },
    }
  );
  await run(
    "campaign-share-revoke",
    "POST",
    `/api/admin/ads/shares/${shareId}/revoke`,
    post.get("/shares/:id/revoke"),
    {
      body: {
        action: "revoke-ad-report-share",
        target: `ad-report-share:${shareId}`,
      },
      params: { id: shareId },
    }
  );
  await run(
    "campaign-failure",
    "GET",
    `/api/admin/ads/reports/campaigns/${campaignId}`,
    get.get("/reports/campaigns/:id"),
    { params: { id: campaignId } }
  );
  const inventory = get.get("/reports/inventory");
  await run(
    "inventory-get",
    "GET",
    "/api/admin/ads/reports/inventory",
    inventory,
    {
      query: {
        endDate: "2026-08-20",
        placementKey: "schedule--3--7",
        startDate: "2026-08-01",
      },
    }
  );
  await run(
    "inventory-head",
    "HEAD",
    "/api/admin/ads/reports/inventory",
    inventory,
    {
      query: {
        endDate: "2026-08-20",
        placementKey: "schedule--3--7",
        startDate: "2026-08-01",
      },
    }
  );
  await run(
    "inventory-error",
    "GET",
    "/api/admin/ads/reports/inventory",
    inventory,
    { query: { endDate: "bad", startDate: "bad" } }
  );
}

main().catch((error) => {
  console.error(error);
  process.exitCode = 1;
});
