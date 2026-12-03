"use strict";

const assert = require("node:assert/strict");
const { readFileSync } = require("node:fs");
const path = require("node:path");
const { compileFunction } = require("node:vm");
const express = require("express");
const ts = require("typescript");

const root = path.resolve(__dirname, "../../..");
const status = { coreReady: true, offline: false, warming: false };
let variant;

// record route handlers without constructing a listener.
function Router() {
  return {
    gets: new Map(),
    puts: new Map(),
    get(route, ...handlers) {
      this.gets.set(route, handlers.at(-1));
    },
    post() {},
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
  AD_SLOT_IDS: [
    "home",
    "schedule",
    "navigation",
    "cameras",
    "terminal",
    "fare",
  ],
  // derive the exact fixture key from its canonical direction.
  getAdPlacementKey({ arrivalTerminalId, departureTerminalId, slot }) {
    return `${slot}--${departureTerminalId}--${arrivalTerminalId}`;
  },
  // admit only the ordinary canonical placement used by this fixture.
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

const control = {
  adsEnabled: false,
  async update({ adsEnabled }) {
    this.adsEnabled = adsEnabled;
  },
};
const placement = {
  advertiserName: "Island Coffee",
  arrivalTerminalId: "7",
  body: "Open early",
  departureTerminalId: "3",
  enabled: false,
  headline: "Coffee nearby",
  key: "schedule--3--7",
  slot: "schedule",
  targetUrl: "https://example.invalid/menu",
  async update(value) {
    Object.assign(this, value);
  },
};
const SiteControl = {
  async findOrCreate() {
    // surface one ordinary unhandled read failure.
    if (variant === "config-read-failure") {
      throw new Error("private fixture failure");
    }
    return [control];
  },
};
const AdPlacement = {
  async findAll() {
    return [placement];
  },
  async findOrCreate() {
    return [placement];
  },
};
const ads = load("server/lib/admin/ads.ts", {
  "shared/contracts/ads": adContracts,
  "shared/lib/objects": objects,
  "~/models/AdPlacement": { AdPlacement },
  "~/models/SiteControl": { SiteControl },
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
  "~/lib/admin/ads": ads,
  "~/lib/admin/adCampaigns": {},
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
async function run(name, method, url, handler, body = undefined, params = {}) {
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
  Object.defineProperty(request, "query", { value: {} });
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

// exercise ordinary already-authorized configuration outcomes.
async function main() {
  const get = adminAdsRouter.gets.get("/");
  const global = adminAdsRouter.puts.get("/global");
  const savePlacement = adminAdsRouter.puts.get("/placements/:key");
  await run("config-get", "GET", "/api/admin/ads/", get);
  await run("config-head", "HEAD", "/api/admin/ads/", get);
  await run("config-global-put", "PUT", "/api/admin/ads/global", global, {
    action: "save-ad-settings",
    adsEnabled: true,
    target: "ads:global",
  });
  await run(
    "config-placement-put",
    "PUT",
    "/api/admin/ads/placements/schedule--3--7",
    savePlacement,
    {
      action: "save-ad-settings",
      advertiserName: " Island Coffee ",
      arrivalTerminalId: "7",
      body: " Open all day ",
      departureTerminalId: "3",
      enabled: true,
      headline: " Coffee and pastries ",
      slot: "schedule",
      target: "ad:schedule--3--7",
      targetUrl: "https://example.invalid/menu",
    },
    { key: "schedule--3--7" }
  );
  await run("config-global-error", "PUT", "/api/admin/ads/global", global, {
    action: "save-ad-settings",
    adsEnabled: "yes",
    target: "ads:global",
  });
  await run("config-read-failure", "GET", "/api/admin/ads/", get);
}

main().catch((error) => {
  console.error(error);
  process.exitCode = 1;
});
