"use strict";

const assert = require("node:assert/strict");
const process = require("node:process");
const express = require("express");
const { rateLimit } = require("express-rate-limit");
const {
  distribution,
  loadStaticRouterFixture,
} = require("./static_router_source_fixture.cjs");

const now = 1_750_000_000_000;
const inputs = [
  ["index", "GET", "/index.html", 1, 601, 301, "text/html"],
  ["index-alias", "HEAD", "/INDEX.HTML/", 1, 601, 301],
  ["index-options", "OPTIONS", "/index.html", 1, 1, 300],
  ["index-options-denied", "OPTIONS", "/index.html", 1, 1, 301],
  ["index-post", "POST", "/index.html", 1, 1, 300],
  ["policy", "GET", "/.well-known/assetlinks.json", 1, 600, 301],
  ["policy-denied", "HEAD", "/robots.txt", 1, 601, 301],
  ["policy-path-options", "OPTIONS", "/robots.txt", 1, 601, 301],
  ["policy-alias-options", "OPTIONS", "/ROBOTS.TXT/", 1, 601, 301],
  ["policy-forward", "GET", "/openapi.json", 1, 600, 301],
  ["asset", "GET", "/asset.txt", 1, 601, 301],
  ["asset-head", "HEAD", "/asset.txt", 1, 601, 301],
  ["asset-error", "GET", "/asset-error", 1, 601, 301],
  ["asset-dev-off", "GET", "/asset.txt", 0, 601, 300],
  ["browser", "GET", "/not-an-asset", 1, 601, 300],
  ["browser-head", "HEAD", "/not-an-asset", 1, 601, 300],
  ["browser-denied", "HEAD", "/not-an-asset", 1, 601, 301],
  ["browser-options", "OPTIONS", "/not-an-asset", 1, 601, 300],
  ["browser-options-denied", "OPTIONS", "/not-an-asset", 1, 601, 301],
  ["post-continues", "POST", "/asset.txt", 1, 601, 300],
  ["post-denied", "POST", "/asset.txt", 1, 601, 301],
].map(([id, method, target, assets, policy, browser, accept = "-"]) => [
  `dispatch-${id}`,
  method,
  target,
  assets,
  policy,
  browser,
  accept,
]);

// execute the current top-level router with an inert asset and renderer boundary
async function runDispatch(cachePolicy) {
  const trace = [];
  let fixture;
  const browserRouter = express.Router();
  browserRouter.get(/.*/, (_request, response) => {
    trace.push("browser");
    response.set({
      "Cache-Control": "no-store",
      "CDN-Cache-Control": "no-store",
      "Surrogate-Control": "no-store",
      Vary: "Host",
    });
    response.end();
  });
  // use the installed middleware for threshold and response header behavior
  function limiter(options) {
    const policy = options.identifier === "static-policy";
    return rateLimit({
      ...options,
      store: {
        localKeys: true,
        increment() {
          trace.push(policy ? "quota" : "browser-quota");
          return {
            totalHits: fixture[policy ? 4 : 5],
            resetTime: new Date(now + 60_000),
          };
        },
        decrement() {},
        resetKey() {},
      },
    });
  }
  const { createRouter } = loadStaticRouterFixture({
    limiter,
    compression: () => (_request, _response, next) => {
      trace.push("compression");
      next();
    },
    files: {
      existsSync(file) {
        trace.push(`exists:${file.slice(distribution.length + 1)}`);
        return false;
      },
    },
    // asset normalization and sender behavior are tested separately against real serve-static
    serveAssets: () => (request, response, next) => {
      if (request.method !== "GET" && request.method !== "HEAD") return next();
      const name = request.path.slice(1);
      trace.push(`asset:${name}`);
      switch (name) {
        case "asset.txt":
          response.set("Cache-Control", "public, max-age=0");
          return response.end();
        case "asset-error":
          return next(new Error("inert stat failure"));
        default:
          return next();
      }
    },
  });
  // the development switch skips only the static-asset middleware
  const routers = [false, true].map((serveStaticAssets) =>
    createRouter(distribution, {
      browserRouter,
      rateLimiter: limiter({
        identifier: "browser-static",
        legacyHeaders: false,
        limit: 300,
        standardHeaders: "draft-8",
        windowMs: 60_000,
      }),
      serveStaticAssets,
    })
  );
  const app = express();
  app.set("etag", "strong");
  for (fixture of inputs) {
    const [id, method, target, assets, , , accept] = fixture;
    trace.length = 0;
    const incoming = accept === "-" ? {} : { accept };
    const headers = new Map();
    const read = (key) => headers.get(key) ?? "-";
    const req = Object.assign(Object.create(express.request), {
      method,
      url: target,
      headers: incoming,
      socket: { remoteAddress: "192.0.2.7" },
      app,
    });
    // record the actual router terminal branch and observed middleware order
    const output = await new Promise((finish) => {
      const record = (stage, status) =>
        finish([
          id,
          stage,
          status,
          read("cache-control"),
          read("vary"),
          read("allow"),
          read("ratelimit-policy"),
          trace.join(","),
        ]);
      const res = Object.assign(Object.create(express.response), {
        req,
        app,
        statusCode: 200,
        getHeader: (key) => headers.get(key.toLowerCase()),
        setHeader: (key, value) => headers.set(key.toLowerCase(), value),
        removeHeader: (key) => headers.delete(key.toLowerCase()),
        end() {
          let stage = "asset";
          if (headers.has("allow")) stage = "options";
          else if (this.statusCode === 301) stage = "index";
          else if (trace.includes("quota")) stage = "policy";
          else if (this.statusCode === 429) stage = "browser-refusal";
          else if (trace.includes("browser")) stage = "browser";
          record(stage, this.statusCode);
        },
      });
      req.res = res;
      cachePolicy(req, res, () =>
        routers[assets].handle(req, res, (error) => {
          if (error) {
            assert.match(
              error.message,
              /^(?:Missing public policy file|inert stat failure)/
            );
            record("forward", 500);
          } else record("continue", 0);
        })
      );
    });
    process.stdout.write(`${output.join("\t")}\n`);
  }
}

module.exports = { dispatchInputs: inputs, runDispatch };
