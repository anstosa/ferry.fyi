"use strict";

const assert = require("node:assert/strict");
const { Buffer } = require("node:buffer");
const fs = require("node:fs");
const path = require("node:path");
const process = require("node:process");
const { createRequire } = require("node:module");
const express = require("express");
const { rateLimit } = require("express-rate-limit");
const ts = require("typescript");
const {
  dispatchInputs,
  runDispatch,
} = require("./static_dispatch_node_fixtures.cjs");
const {
  distribution,
  loadStaticRouterFixture,
} = require("./static_router_source_fixture.cjs");

const expressRequire = createRequire(require.resolve("express"));
const parseUrl = expressRequire("parseurl");
const etag = expressRequire("etag");
const frozen = 1_750_000_000_000;
const overridePath = "/inert-policy-override/llms.txt";

// compile an actual policy helper with no available runtime imports
function loadPureSource(relative, bindings = {}) {
  const source = path.resolve(
    path.dirname(require.resolve("./static_policy_documents_node_oracle.cjs")),
    "../../..",
    relative
  );
  const code = ts.transpileModule(fs.readFileSync(source, "utf8"), {
    compilerOptions: {
      module: ts.ModuleKind.CommonJS,
      target: ts.ScriptTarget.ES2022,
    },
  }).outputText;
  const exports = {};
  Function(
    "exports",
    "require",
    code
  )(exports, (name) => {
    assert.ok(
      Object.hasOwn(bindings, name),
      `unexpected policy helper import ${name}`
    );
    return bindings[name];
  });
  return exports;
}

// cover ordered lookup and the exact byte surface, including malformed UTF-8
function makeFixtures() {
  const primary = Buffer.from('{"info":"fixture"}\n');
  const security = Buffer.from("Contact: mailto:example@example.invalid\n");
  const weakBody = `W/${etag(primary)}`;
  const inputs = [
    ["ordinary", "GET", "/openapi.json?one=1", primary, Buffer.from("ignored")],
    ["openapi-fallback", "GET", "/openapi.json", null, primary],
    ["security-ordinary", "HEAD", "/.well-known/security.txt", security, null],
    ["security-fallback", "GET", "/.well-known/security.txt", null, security],
    ["missing", "GET", "/openapi.json", null, null],
    ["security-missing", "GET", "/.well-known/security.txt", null, null],
    ["primary-error", "GET", "/openapi.json", primary, primary, 1],
    ["fallback-error", "GET", "/.well-known/security.txt", null, security, 1],
    ["alias", "GET", "/OpenApi.JSON/", primary, null],
    ["security-alias", "GET", "/.WELL-KNOWN/SECURITY.TXT/", security, null],
    ["double-slash", "GET", "/openapi.json//", primary, null],
    ["percent-encoded-route", "GET", "/%6fpenapi.json", primary, null],
    ["unrelated", "GET", "/assets/openapi.json", primary, null],
    ["wrong-method", "POST", "/openapi.json", primary, null],
    ["method-case", "get", "/openapi.json", primary, null, 0, 1, weakBody],
    ["head-case", "head", "/.well-known/security.txt", security, null],
    ["empty", "GET", "/openapi.json", Buffer.alloc(0), null],
    [
      "highlight",
      "GET",
      "/openapi.json",
      Buffer.from([0xef, 0xbb, 0xbf, 0x61, 0x00]),
      null,
    ],
    [
      "weak-revalidation",
      "GET",
      "/openapi.json",
      primary,
      null,
      0,
      1,
      weakBody,
    ],
    [
      "head-revalidation",
      "HEAD",
      "/openapi.json",
      primary,
      null,
      0,
      1,
      etag(primary),
    ],
    [
      "force-response",
      "GET",
      "/openapi.json",
      primary,
      null,
      0,
      1,
      weakBody,
      "no-cache",
    ],
    [
      "time-only",
      "GET",
      "/openapi.json",
      primary,
      null,
      0,
      1,
      "-",
      "-",
      frozen,
    ],
    ["quota-last", "GET", "/openapi.json", primary, null, 0, 600],
    ["quota-denied", "GET", "/openapi.json", primary, null, 0, 601],
    [
      "quota-denied-head",
      "HEAD",
      "/.well-known/security.txt",
      security,
      null,
      0,
      601,
      "*",
    ],
  ];
  let state = 0x98aef701;
  // keep valid byte lengths at each SHA-1 padding/block transition
  for (const length of [
    1, 54, 55, 56, 57, 63, 64, 65, 118, 119, 120, 127, 128, 129, 255, 256, 257,
    1024, 4096,
  ]) {
    inputs.push([
      `padding-${length}`,
      "GET",
      "/openapi.json",
      Buffer.alloc(length, 0x61),
      null,
    ]);
  }
  // include every short/padding transition and several multiblock extents
  for (let count = 0; count <= 320; count += 1) {
    const bytes = Buffer.alloc(count);
    for (let index = 0; index < count; index += 1) {
      state = (Math.imul(state, 1664525) + 1013904223) >>> 0;
      bytes[index] = state >>> 24;
    }
    inputs.push([
      `bytes-${count}`,
      count % 3 === 0 ? "HEAD" : "GET",
      count % 2 === 0 ? "/openapi.json" : "/.well-known/security.txt",
      bytes,
      null,
    ]);
  }
  return inputs.map(
    ([
      id,
      method,
      target,
      primaryBytes,
      fallbackBytes,
      fail = 0,
      hits = 1,
      none = "-",
      cache = "-",
      modified = "-",
    ]) => [
      id,
      method,
      target,
      primaryBytes,
      fallbackBytes,
      fail,
      hits,
      none,
      cache,
      modified,
    ]
  );
}

// cover live gate truth-table, call ordering, and malformed/repeated exact markers
function llmsFixtures() {
  const start = "<!-- LEADERBOARDS:START -->";
  const end = "<!-- LEADERBOARDS:END -->";
  const enabledDoc = Buffer.from(`public\n${start}\nindexable café\n${end}\n`);
  const doc = fs.readFileSync(
    path.resolve(
      path.dirname(
        require.resolve("./static_policy_documents_node_oracle.cjs")
      ),
      "../../../client/static/llms.txt"
    )
  );
  const rows = [];
  // use a separate typed mode so negative paths reach the LLMS matcher in Rust
  const add = (
    id,
    bytes,
    {
      indexing = 1,
      feature = 1,
      stage = "-",
      override = 0,
      path: target = "/llms.txt",
      method = "GET",
      hits = 1,
      none = "-",
      cache = "-",
    } = {}
  ) =>
    rows.push([
      `llms-${id}`,
      method,
      target,
      bytes,
      null,
      Number(stage === "read"),
      hits,
      none,
      cache,
      "-",
      "llms",
      indexing,
      feature,
      stage,
      override,
    ]);
  for (const indexing of [0, 1]) {
    for (const feature of [0, 1]) {
      add(`truth-${indexing}-${feature}`, enabledDoc, { indexing, feature });
      add(`actual-file-${indexing}-${feature}`, doc, {
        indexing,
        feature,
        method: "HEAD",
      });
    }
  }
  add("file-error", enabledDoc, { stage: "read", override: 1 });
  add("content-error", enabledDoc, { stage: "content" });
  add("feature-error-indexing-off", enabledDoc, {
    indexing: 0,
    stage: "feature",
  });
  add("feature-error-indexing-on", enabledDoc, {
    indexing: 1,
    stage: "feature",
  });
  add("configured", enabledDoc, { override: 1, path: "/LLMS.TXT/?one=1" });
  add("head-alias", enabledDoc, { method: "head", path: "/llms.txt" });
  add("unknown", enabledDoc, { path: "/llms.txt//" });
  add("method", enabledDoc, { method: "POST" });
  add("blocked", enabledDoc, { hits: 601, stage: "read" });
  add("fresh-filtered", enabledDoc, {
    indexing: 0,
    none: etag(Buffer.from("public\n")),
  });
  add("head-fresh-filtered", enabledDoc, {
    indexing: 0,
    method: "HEAD",
    none: etag(Buffer.from("public\n")),
  });
  add("before-conditional-errors", enabledDoc, { stage: "feature", none: "*" });
  const pieces = [
    Buffer.from(start),
    Buffer.from(end),
    Buffer.from("\n"),
    Buffer.from("\r\n"),
    Buffer.from("afé😀"),
    Buffer.from([0xef, 0xbb, 0xbf, 0xe0, 0x80, 0xfe]),
    Buffer.from("<!-- LEADERBOARDS:BOGUS -->"),
    Buffer.from("<!-- LEADERBOARDS:"),
  ];
  let seed = 0x1aac6799;
  // concatenate chunks that can form nested or unmatched marker runs
  for (let index = 0; index < 256; index += 1) {
    const body = Buffer.concat(
      Array.from({ length: index % 17 }, () => {
        seed = (Math.imul(seed, 1664525) + 1013904223) >>> 0;
        return pieces[seed >>> 29];
      })
    );
    add(`markers-${index}`, body, {
      indexing: index % 2,
      feature: (index >> 1) % 2,
    });
  }
  return rows;
}

// exercise both discovery envelopes, including malformed policy and live read failures
function discoveryFixtures() {
  const rows = [];
  const add = (
    id,
    {
      mode = "robots",
      method = "GET",
      target = "/robots.txt",
      ai = "allow",
      paths = "~",
      fail = "-",
      hits = 1,
      none = "-",
      cache = "-",
    } = {}
  ) =>
    rows.push([
      `discovery-${id}`,
      method,
      target,
      null,
      null,
      0,
      hits,
      none,
      cache,
      "-",
      mode,
      ai,
      paths,
      fail,
      0,
    ]);
  add("default");
  add("sorted-deduped", {
    paths: "/logout|/account|/admin|/account|/leaderboards/settings",
  });
  add("disallow-ai", { ai: "disallow", paths: "/admin|/ios" });
  add("invalid-ai", { ai: "unexpected", paths: "/admin" });
  add("invalid-private-path", {
    ai: "disallow",
    paths: "/admin|/private-fixture",
  });
  add("invalid-array-entry", { ai: "disallow", paths: "/admin|!" });
  add("missing-array", { paths: "-" });
  add("head", { method: "HEAD", paths: "/account" });
  add("head-lower", { method: "head", paths: "/account" });
  add("alias", { target: "/ROBOTS.TXT/?inert=1", paths: "/admin" });
  add("304", { none: "*" });
  add("304-head", { method: "HEAD", none: "*" });
  add("freshness-rejected", { none: "*", cache: "no-cache" });
  add("content-before-fresh", { none: "*", fail: "announcements" });
  add("control-first-error", { fail: "policy" });
  add("quota-blocked", { fail: "policy", hits: 601 });
  add("wrong-method", { method: "POST" });
  add("wrong-path", { target: "/robots.txt//" });
  const assetlinks = (id, options = {}) =>
    add(id, {
      mode: "assetlinks",
      target: "/.well-known/assetlinks.json",
      ...options,
    });
  assetlinks("asset-get", { fail: "policy" });
  assetlinks("asset-head", { method: "HEAD" });
  assetlinks("asset-head-lower", { method: "head" });
  assetlinks("asset-alias", {
    target: "/.WELL-KNOWN/ASSETLINKS.JSON/?sample=1",
  });
  assetlinks("asset-tag", { none: 'W/"15e-UucE+olURYreVQTyuT+ipZ9lCTo"' });
  assetlinks("asset-fresh-head", { method: "HEAD", none: "*" });
  assetlinks("asset-denied", { hits: 601 });
  // every registered policy GET has an implicit OPTIONS response without a hit
  for (const target of [
    "/robots.txt",
    "/SITEMAP.XML/",
    "/llms.txt",
    "/OPENAPI.JSON",
    "/.well-known/security.txt",
    "/.well-known/assetlinks.json",
    "/robots.txt//",
    "/not-public",
  ]) {
    add(`options-${target}`, { method: "OPTIONS", target, hits: 601 });
  }
  add("lower-options", { method: "options", hits: 601 });
  // the last rows share one store counter across routes and method fallthrough
  assetlinks("mixed-head", { method: "HEAD", hits: 599 });
  add("mixed-robots", { hits: 600 });
  add("mixed-post-sitemap", { method: "POST", target: "/sitemap.xml" });
  add("mixed-double-slash", { target: "/robots.txt//" });
  add("mixed-denied-sitemap", { target: "/SiTeMaP.XmL/?fixture=1", hits: 601 });
  assetlinks("mixed-denied-asset", { hits: 602 });
  return rows;
}

// pin the exact admission list and leaf order from the compiled Express route
function assertPolicyRegistration(router) {
  const [limited, ...served] = router.stack.map(({ route }) => {
    assert.deepEqual(Object.keys(route.methods), ["get"]);
    return route.path;
  });
  assert.deepEqual(served, [
    "/robots.txt",
    "/sitemap.xml",
    "/llms.txt",
    "/openapi.json",
    "/.well-known/security.txt",
    "/.well-known/assetlinks.json",
  ]);
  assert.deepEqual(limited, served);
}

// compare real Express string sending and the real limiter with only fixed in-memory effects
async function run(fixtures) {
  const { httpCachePolicy: cachePolicy } = loadPureSource(
    "server/lib/httpCachePolicy.ts"
  );
  let fixture;
  let mixedHits = 598;
  const trace = [];
  const normalize = (filename) => path.relative(distribution, filename);
  const isPrimary = (relative) => !relative.startsWith("static/");
  const objects = loadPureSource("shared/lib/objects.ts", { "./arrays": {} });
  const robots = loadPureSource("server/services/public/content.ts", {
    "shared/lib/objects": objects,
    "~/models/SiteControl": {
      SiteControl: {
        // pin the full singleton read and missing-row defaults
        async findOrCreate(options) {
          trace.push("policy");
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
          if (fixture[13] === "policy") throw new Error("inert-policy-error");
          const paths =
            fixture[12] === "-"
              ? null
              : fixture[12] === "~"
                ? []
                : fixture[12]
                    .split("|")
                    .map((part) => (part === "!" ? false : part));
          return [
            {
              crawlerPolicy: { aiCrawlers: fixture[11], disallowPaths: paths },
            },
          ];
        },
      },
    },
    "~/models/Announcement": {
      Announcement: {
        // pin the original row selection even though robots uses only its success
        async findAll(options) {
          trace.push("announcements");
          assert.deepEqual(options, {
            attributes: ["id", "title", "body"],
            order: [
              ["updatedAt", "DESC"],
              ["id", "ASC"],
            ],
            where: { published: true },
          });
          if (fixture[13] === "announcements")
            throw new Error("inert-announcements-error");
          return [{ id: "fixture", title: "Fixture", body: "Fixture" }];
        },
      },
    },
  });
  const { createPolicy } = loadStaticRouterFixture({
    leaderboardSeo: loadPureSource("server/lib/leaderboardSeo.ts"),
    publicContent: {
      async getPublicContent() {
        if (fixture[10] === "robots") return robots.getPublicContent();
        trace.push("content");
        if (fixture[13] === "content") throw new Error("inert-content-error");
        return { leaderboardIndexingEnabled: Boolean(fixture[11]) };
      },
      getRobotsTxt: robots.getRobotsTxt,
    },
    leaderboardFeature: {
      async isPublicFeatureEnabled(feature) {
        assert.equal(feature, "leaderboards");
        trace.push("feature");
        if (fixture[13] === "feature") throw new Error("inert-feature-error");
        return Boolean(fixture[12]);
      },
    },
    files: {
      existsSync(filename) {
        const relative = normalize(filename);
        trace.push(`exists:${relative}`);
        return (isPrimary(relative) ? fixture[3] : fixture[4]) !== null;
      },
      readFileSync(filename, encoding) {
        if (fixture[10] === "llms") {
          assert.equal(encoding, "utf-8");
          const configured = Boolean(fixture[14]);
          assert.equal(
            filename,
            configured ? overridePath : path.join(distribution, "llms.txt")
          );
          trace.push(configured ? "read:configured" : "read:llms.txt");
          if (fixture[5]) throw new Error("inert-read-error");
          return fixture[3].toString(encoding);
        }
        assert.equal(encoding, "utf8");
        const relative = normalize(filename);
        trace.push(`read:${relative}`);
        if (fixture[5]) throw new Error("inert-read-error");
        return (isPrimary(relative) ? fixture[3] : fixture[4]).toString(
          encoding
        );
      },
    },
    limiter(options) {
      assert.deepEqual(options, {
        identifier: "static-policy",
        legacyHeaders: false,
        limit: 600,
        standardHeaders: "draft-8",
        windowMs: 60_000,
      });
      return rateLimit({
        ...options,
        store: {
          localKeys: true,
          increment() {
            trace.push("quota");
            const fixtureHits = fixture[6];
            // exercise one continuous counter for the final mixed document sequence
            const totalHits = fixture[0].startsWith("discovery-mixed-")
              ? ++mixedHits
              : fixtureHits;
            assert.equal(totalHits, fixtureHits);
            return {
              totalHits,
              resetTime: new Date(frozen + 60_000),
            };
          },
          decrement() {},
          resetKey() {},
        },
      });
    },
  });
  const router = createPolicy(distribution);
  assertPolicyRegistration(router);
  const overrideRouter = createPolicy(distribution, { llmsPath: overridePath });
  const app = express();
  app.set("etag", "strong");
  Date.now = () => frozen;

  // use current routing, cache and response prototypes with an inert response sink
  for (fixture of fixtures) {
    trace.length = 0;
    const [id, method, url, , , , , none, cache, modified] = fixture;
    const incoming = {};
    if (none !== "-") incoming["if-none-match"] = none;
    if (cache !== "-") incoming["cache-control"] = cache;
    if (modified !== "-")
      incoming["if-modified-since"] = new Date(modified).toUTCString();
    const request = Object.assign(Object.create(express.request), {
      method,
      url,
      headers: incoming,
      socket: { remoteAddress: "192.0.2.7" },
      app,
    });
    const headers = new Map();
    const header = (key) => headers.get(key) ?? "-";
    const selectedHeaders = () =>
      [
        "cache-control",
        "cdn-cache-control",
        "surrogate-control",
        "ratelimit",
        "ratelimit-policy",
        "retry-after",
      ].map(header);
    // keep the middleware decision asynchronous without a network listener
    const result = await new Promise((finish) => {
      const response = Object.assign(Object.create(express.response), {
        req: request,
        app,
        statusCode: 200,
        getHeader: (key) => headers.get(key.toLowerCase()),
        setHeader: (key, value) => headers.set(key.toLowerCase(), value),
        removeHeader: (key) => headers.delete(key.toLowerCase()),
        end(chunk) {
          // capture the installed router's raw Allow response, not an Express body send
          if (headers.has("allow")) {
            finish([
              id,
              "options",
              this.statusCode,
              ...selectedHeaders(),
              header("allow"),
              header("content-type"),
              header("content-length"),
              header("x-content-type-options"),
              Buffer.from(chunk).toString("hex"),
              trace.join(","),
            ]);
            return;
          }
          finish([
            id,
            "send",
            this.statusCode,
            ...selectedHeaders(),
            header("content-type"),
            header("etag"),
            header("content-length"),
            this.statusCode === 304 || chunk === undefined
              ? "-"
              : Buffer.from(chunk).toString("hex"),
            trace.join(",") || "-",
          ]);
        },
      });
      request.res = response;
      cachePolicy(request, response, () =>
        (fixture[14] ? overrideRouter : router).handle(
          request,
          response,
          (error) => {
            // classify the controller's forwarded errors without rendering internal details
            const prefix = "Missing public policy file: ";
            if (error) {
              const message = error.message;
              const failure = message.startsWith(prefix)
                ? `missing:${message.slice(prefix.length)}`
                : {
                    "inert-read-error": "read",
                    "inert-content-error": "content",
                    "inert-feature-error": "feature",
                    "inert-policy-error": "policy",
                    "inert-announcements-error": "announcements",
                  }[message];
              assert.ok(failure, error.stack);
              finish([
                id,
                "forward",
                failure,
                ...selectedHeaders(),
                trace.join(","),
              ]);
            } else {
              finish([id, "continue"]);
            }
          }
        )
      );
    });
    process.stdout.write(`${result.join("\t")}\n`);
  }
  await runDispatch(cachePolicy);
}

const fixtures = [
  ...makeFixtures().map((row) => [...row, "file", 0, 0, "-", 0]),
  ...llmsFixtures(),
  ...discoveryFixtures(),
];
if (process.argv[2] === "--inputs") {
  for (const [id, method, target, primary, fallback, ...rest] of fixtures) {
    process.stdout.write(
      [
        id,
        method,
        parseUrl({ url: target }).pathname,
        primary?.toString("hex") ?? "-",
        fallback?.toString("hex") ?? "-",
        ...rest,
      ].join("\t") + "\n"
    );
  }
  for (const row of dispatchInputs) {
    process.stdout.write(`${row.join("\t")}\n`);
  }
} else {
  assert.equal(process.argv.length, 2);
  run(fixtures).catch((error) => {
    process.stderr.write(`${error.stack}\n`);
    process.exitCode = 1;
  });
}
