"use strict";

const assert = require("node:assert/strict");
const { Buffer } = require("node:buffer");
const { readFileSync } = require("node:fs");
const process = require("node:process");
const { compileFunction } = require("node:vm");
const etag = require("etag");
const ts = require("typescript");

// load only one supplied module and its exact in-memory imports
function load(file, modules = {}) {
  const source = readFileSync(`/fixture/${file}.ts`, "utf8");
  const { outputText } = ts.transpileModule(source, {
    compilerOptions: {
      module: ts.ModuleKind.CommonJS,
      target: ts.ScriptTarget.ES2022,
    },
  });
  const exports = {};
  // refuse loads outside the source or fixture dependencies
  function scopedRequire(name) {
    assert.ok(Object.hasOwn(modules, name), `unexpected import ${name}`);
    return modules[name];
  }
  compileFunction(outputText, ["exports", "require"])(exports, scopedRequire);
  return exports;
}

// run the real Node content projection with both persistent reads stubbed
async function main() {
  const calls = [];
  let crawlerPolicy;
  let rejectedRead;
  // the selected isObject function does not call the array helpers
  const objects = load("objects", { "./arrays": Object.freeze({}) });
  const content = load("content", {
    "shared/lib/objects": objects,
    "~/models/SiteControl": {
      SiteControl: {
        // preserve the lazy public policy row selection without a database
        async findOrCreate(options) {
          calls.push("policy");
          assert.deepEqual(options, {
            defaults: {
              crawlerPolicy: { aiCrawlers: "allow", disallowPaths: [] },
              key: "public",
              leaderboardIndexingEnabled: true,
              leaderboardSharingEnabled: true,
              maintenanceEnabled: false,
              maintenanceMessage: "",
            },
            where: { key: "public" },
          });
          // verify the original persistence failure is not swallowed
          if (rejectedRead === "policy") {
            throw new Error("policy fixture refusal");
          }
          return [{ crawlerPolicy }];
        },
      },
    },
    "~/models/Announcement": {
      Announcement: {
        // preserve the independent published announcement read
        async findAll(options) {
          calls.push("announcements");
          assert.deepEqual(options, {
            attributes: ["id", "title", "body"],
            order: [
              ["updatedAt", "DESC"],
              ["id", "ASC"],
            ],
            where: { published: true },
          });
          // verify an unused announcement projection still changes the outcome
          if (rejectedRead === "announcements") {
            throw new Error("announcements fixture refusal");
          }
          return [{ id: "fixture", title: "Fixture", body: "Fixture" }];
        },
      },
    },
  });
  const cache = load("httpCachePolicy");
  const cases = readFileSync("/fixture/robots_cases.tsv", "utf8")
    .trimEnd()
    .split("\n");
  // expose only the response projection under the common fixture grammar
  for (const line of cases) {
    const [name, method, target, ai, entries, extra] = line.split("\t");
    assert.equal(extra, undefined);
    crawlerPolicy = {
      aiCrawlers: ai === "-" ? null : ai,
      disallowPaths:
        entries === "-"
          ? null
          : entries
              .split("|")
              .filter((entry) => entry !== "~")
              .map((entry) => (entry === "!" ? false : entry)),
    };
    calls.length = 0;
    const state = await content.getPublicContent();
    assert.deepEqual(calls, ["policy", "announcements"]);
    const document = content.getRobotsTxt(state.crawlerPolicy);
    const hasCache =
      cache.classifyHttpCache(target.split("?")[0]) === "discovery";
    const cacheHeader = hasCache ? cache.DISCOVERY_CACHE_CONTROL : "-";
    process.stdout.write(
      `${name}\ttext/plain; charset=utf-8\t${cacheHeader}\t${Buffer.byteLength(document)}\n${method === "HEAD" ? "" : document}\n`
    );
  }
  // prove both read failures stop the current document path
  for (const name of ["policy", "announcements"]) {
    rejectedRead = name;
    calls.length = 0;
    await assert.rejects(content.getPublicContent(), {
      message: `${name} fixture refusal`,
    });
    assert.deepEqual(calls, ["policy", "announcements"]);
  }
  emitAssetLinks(cache);
}

// replay only the registered assetlinks handler without its app bootstrap
function emitAssetLinks(cache) {
  const endpoint = "/.well-known/assetlinks.json";
  let handler;
  // observe just the fixed route registration and leave other handlers inert
  function Router() {
    return {
      // retain the exact route continuation
      get(path, impl) {
        // ignore all registrations unrelated to this component fixture
        if (path === endpoint) {
          handler = impl;
        }
      },
      // the rest of the static stack is dormant
      use() {},
    };
  }
  // construct only the static router's registration graph
  function inert() {}
  const router = load("static", {
    compression: () => inert,
    express: { Router, static: () => inert },
    "express-rate-limit": { MINUTE: 60000, rateLimit: () => inert },
    fs: {},
    path: {},
    "~/lib/leaderboardSeo": {},
    "./browser": {
      browserRouter: inert,
      clientDist: "/unused",
      createBrowserRateLimiter: () => inert,
    },
  });
  handler = undefined;
  router.createStaticPolicyRouter("/unused", { policyRateLimiter: inert });
  assert.equal(typeof handler, "function");
  let json;
  handler(
    {},
    {
      // observe the declared content type and returned object
      type(contentType) {
        assert.equal(contentType, "application/json");
        return {
          // serialize the complete returned literal under express defaults
          send(value) {
            json = JSON.stringify(value);
          },
        };
      },
    }
  );
  const cases = readFileSync("/fixture/assetlinks_cases.tsv", "utf8")
    .trimEnd()
    .split("\n");
  // compare response projection and exact static representation for each request
  for (const line of cases) {
    const [name, method, target] = line.split("\t");
    const hasCache =
      cache.classifyHttpCache(target.split("?")[0]) === "discovery";
    const configured = hasCache ? cache.DISCOVERY_CACHE_CONTROL : "-";
    process.stdout.write(
      `${name}\tapplication/json; charset=utf-8\t${configured}\t${Buffer.byteLength(json)}\t${etag(json, { weak: false })}\n${method === "HEAD" ? "" : json}\n`
    );
  }
}

// fail the comparison without a partial success claim
function fail(error) {
  process.stderr.write(`${error.stack}\n`);
  process.exitCode = 1;
}

main().catch(fail);
