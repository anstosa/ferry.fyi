"use strict";

const assert = require("node:assert/strict");
const fs = require("node:fs");
const path = require("node:path");
const express = require("express");
const ts = require("typescript");

const distribution = "/ferry-static-fixture";
const inertMiddleware = (_request, _response, next) => next();

// execute current router registration with no application, network, or asset-store effects
function loadStaticRouterFixture({
  files = fs,
  limiter = () => () => {},
  publicContent,
  leaderboardFeature,
  leaderboardSeo = {},
  sitemapService,
  compression = () => inertMiddleware,
  serveAssets = () => inertMiddleware,
} = {}) {
  const file = path.resolve(
    path.dirname(require.resolve("./static_router_source_fixture.cjs")),
    "../../../server/controllers/static/index.ts"
  );
  const source = ts.transpileModule(fs.readFileSync(file, "utf8"), {
    compilerOptions: {
      esModuleInterop: true,
      module: ts.ModuleKind.CommonJS,
      target: ts.ScriptTarget.ES2022,
    },
  }).outputText;
  let setHeaders;
  const bindings = {
    compression,
    express: {
      Router: express.Router,
      static(root, options) {
        assert.equal(root, distribution);
        assert.equal(options.index, false);
        setHeaders = options.setHeaders;
        return serveAssets(root, options);
      },
    },
    "express-rate-limit": { MINUTE: 60_000, rateLimit: limiter },
    fs: files,
    path,
    "~/lib/leaderboardSeo": leaderboardSeo,
    ...(publicContent && { "~/services/public/content": publicContent }),
    ...(leaderboardFeature && { "~/lib/leaderboardFlags": leaderboardFeature }),
    ...(sitemapService && { "~/getSitemap": sitemapService }),
    "./browser": {
      browserRouter: express.Router(),
      clientDist: distribution,
      createBrowserRateLimiter: () => () => {},
    },
  };
  // closed import boundary keeps deferred production modules unavailable
  function resolve(module) {
    assert.ok(Object.hasOwn(bindings, module), `unexpected module: ${module}`);
    return bindings[module];
  }
  const exports = {};
  Function("require", "exports", source)(resolve, exports);
  assert.equal(typeof setHeaders, "function");
  return {
    router: exports.staticRouter,
    setHeaders,
    createRouter: exports.createStaticRouter,
    createPolicy: exports.createStaticPolicyRouter,
  };
}

module.exports = { distribution, loadStaticRouterFixture };
