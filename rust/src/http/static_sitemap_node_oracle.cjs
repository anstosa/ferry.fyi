"use strict";

const assert = require("node:assert/strict");
const { Buffer } = require("node:buffer");
const express = require("express");
const fs = require("node:fs");
const path = require("node:path");
const process = require("node:process");
const ts = require("typescript");
const sitemap = require("sitemap");
const {
  distribution,
  loadStaticRouterFixture,
} = require("./static_router_source_fixture.cjs");

const root = path.resolve(
  path.dirname(require.resolve("./static_sitemap_node_oracle.cjs")),
  "../../.."
);

// compile only supplied source, resolving imports from an exact list of inert bindings
function load(relative, bindings = {}) {
  const source = path.join(root, relative);
  const compiled = ts.transpileModule(fs.readFileSync(source, "utf8"), {
    compilerOptions: {
      target: ts.ScriptTarget.ES2022,
      module: ts.ModuleKind.CommonJS,
      esModuleInterop: true,
    },
  }).outputText;
  const exports = {};
  Function(
    "require",
    "exports",
    compiled
  )((module) => {
    assert.ok(
      Object.hasOwn(bindings, module),
      `unexpected sitemap import ${module}`
    );
    return bindings[module];
  }, exports);
  return exports;
}

// prefer the immutable checked-in WSF corpus over an invented production data store
function corpus() {
  const data = (name) =>
    JSON.parse(fs.readFileSync(path.join(root, "shared/data", name), "utf8"));
  const core = data("wsf-core.json");
  const overrides = data("terminals.json");
  const terminals = Object.fromEntries(
    Object.entries(core.terminals).map(([id, terminal]) => [
      id,
      { id, name: terminal.name, slug: overrides[id].slug, mates: [] },
    ])
  );
  for (const { terminalIds } of Object.values(core.routes)) {
    for (const id of terminalIds) {
      terminals[id].mates.push(
        ...terminalIds
          .filter((mate) => mate !== id)
          .map((mate) => terminals[mate])
      );
    }
  }
  const vessels = Object.fromEntries(
    Object.keys(data("vessels.json")).map((id) => [
      id,
      { id, name: `Vessel ${id}` },
    ])
  );
  return { terminals, vessels };
}

// blend current topology with ordering, encoding, audit and effect failure fixtures
function cases() {
  const real = corpus();
  const ferry = (id, name, slug, mates = []) => ({ id, name, slug, mates });
  const single = ferry("2", "Anacortes", "anacortes");
  const mate = ferry("1", "Friday Harbor", "friday");
  single.mates.push(mate);
  const topology = {
    terminals: { 2: single, 1: mate, other: ferry("b/Ω?", "Orcas Island", "") },
    vessels: {
      100: { id: "u/b' é", name: "Wenatchee" },
      3: { id: "..", name: "Spokane" },
    },
  };
  // path fragments come only from canonical fixtures, while board IDs exercise encoding
  const duplicate = {
    terminals: {
      a: ferry("7", "Anacortes", "anacortes", [mate]),
      b: ferry("8", "ANACORTES", "anacortes-two", [mate]),
    },
    vessels: {},
  };
  const unicode = {
    terminals: {
      a: ferry("7", "İstanbul Σ", "istanbul", [mate]),
      b: ferry("8", "i\u0307stanbul ς", "istanbul-two", [mate]),
    },
    vessels: {},
  };
  const long = {
    terminals: {
      a: ferry("7", "Ferry Port ".repeat(14), "ferry-port", [mate]),
    },
    vessels: {},
  };
  const one = (name, model, feature = 1, indexing = 1, fail = "-") => ({
    name,
    ...model,
    feature,
    indexing,
    fail,
  });
  return [
    one("full-enabled", real),
    one("full-feature-off", real, 0, 1),
    one("full-indexing-off", real, 1, 0),
    one("full-both-off", real, 0, 0),
    one("encoded-ids-and-leaf", topology),
    one("with-leaf-hidden", topology, 0, 0),
    one("empty", { terminals: {}, vessels: topology.vessels }),
    one("terminal-failure", topology, 0, 0, "terminal"),
    one("vessel-failure", topology, 0, 0, "vessel"),
    one("feature-failure", topology, 0, 1, "feature"),
    one("content-failure", topology, 0, 0, "content"),
    one("duplicate-descriptions", duplicate),
    one("unicode-duplicates", unicode),
    one("long-unreviewed", long),
    { ...one("wire-get", topology), method: "GET", pathname: "/sitemap.xml" },
    {
      ...one("wire-head-alias", topology),
      method: "HEAD",
      pathname: "/SITEMAP.XML/",
    },
    {
      ...one("wire-304", topology),
      method: "GET",
      pathname: "/sitemap.xml",
      none: "*",
    },
    {
      ...one("wire-fallthrough", topology),
      method: "POST",
      pathname: "/sitemap.xml",
    },
  ];
}

// encode arbitrary dynamic names and IDs without introducing delimiters into the transport
const hex = (value) => Buffer.from(value).toString("hex");
const place = ({ id, slug, name }) => [id, slug, name].map(hex).join(",");

// prove calls to the actual installed XML composer and current live-input ordering
async function observe(fixture) {
  const trace = [];
  const requireEffect = (name) => {
    trace.push(name);
    if (fixture.fail === name) throw new Error(`effect:${name}`);
  };
  const { getSitemap } = load("server/getSitemap.ts", {
    "shared/lib/arrays": { isEmpty: (array) => array.length === 0 },
    "shared/lib/objects": { entries: Object.entries },
    "shared/lib/seo": load("shared/lib/seo.ts"),
    sitemap,
    "~/lib/logger": {
      info(message) {
        assert.equal(message, "Generating sitemap...");
        trace.push("log");
      },
    },
    "~/models/Terminal": {
      Terminal: {
        async getAll() {
          requireEffect("terminal");
          return fixture.terminals;
        },
      },
    },
    "~/models/Vessel": {
      Vessel: {
        getAll() {
          requireEffect("vessel");
          return fixture.vessels;
        },
      },
    },
    "~/services/public/content": {
      async getPublicContent() {
        requireEffect("content");
        return { leaderboardIndexingEnabled: Boolean(fixture.indexing) };
      },
    },
    "~/lib/leaderboardFlags": {
      async isPublicFeatureEnabled(name) {
        assert.equal(name, "leaderboards");
        requireEffect("feature");
        return Boolean(fixture.feature);
      },
    },
  });
  if (fixture.method !== undefined) {
    return wire(fixture, trace, getSitemap);
  }
  try {
    const document = await getSitemap();
    return [fixture.name, "xml", document.toString("hex"), trace.join(",")];
  } catch (error) {
    return [fixture.name, "error", hex(error.message), trace.join(",")];
  }
}

// run the actual static sitemap handler and HTTP sender with no listener
function wire(fixture, trace, getSitemap) {
  const { httpCachePolicy } = load("server/lib/httpCachePolicy.ts");
  const { createPolicy } = loadStaticRouterFixture({
    sitemapService: { getSitemap },
    limiter: () => (_request, _response, next) => {
      trace.push("quota");
      next();
    },
  });
  const router = createPolicy(distribution);
  const app = express();
  app.set("etag", "strong");
  const request = Object.assign(Object.create(express.request), {
    app,
    url: fixture.pathname,
    method: fixture.method,
    headers:
      fixture.none === undefined ? {} : { "if-none-match": fixture.none },
  });
  const headers = new Map();
  return new Promise((finish, reject) => {
    const response = Object.assign(Object.create(express.response), {
      app,
      req: request,
      statusCode: 200,
      getHeader: (name) => headers.get(name.toLowerCase()),
      setHeader: (name, value) => headers.set(name.toLowerCase(), value),
      removeHeader: (name) => headers.delete(name.toLowerCase()),
      end(bytes) {
        finish([
          fixture.name,
          "wire",
          this.statusCode,
          ...[
            "cache-control",
            "cdn-cache-control",
            "surrogate-control",
            "etag",
            "content-type",
            "content-length",
          ].map((name) => headers.get(name) ?? "-"),
          this.statusCode === 304 || bytes === undefined ? "-" : hex(bytes),
          trace.join(","),
        ]);
      },
    });
    request.res = response;
    httpCachePolicy(request, response, () =>
      router.handle(request, response, (error) => {
        if (error) reject(error);
        else finish([fixture.name, "continue"]);
      })
    );
  });
}

// keep Node and Rust independent: export ordered fixture inputs or original source outputs
async function main() {
  if (process.argv[2] === "--inputs") {
    for (const fixture of cases()) {
      const terminals = Object.values(fixture.terminals)
        .map((terminal) =>
          [place(terminal), ...terminal.mates.map(place)].join("@")
        )
        .join(";");
      const vessels = Object.values(fixture.vessels)
        .map(({ id, name }) => [hex(id), hex(name)].join(","))
        .join(";");
      process.stdout.write(
        [
          fixture.name,
          fixture.feature,
          fixture.indexing,
          fixture.fail,
          terminals,
          vessels,
          fixture.method ?? "-",
          fixture.pathname ?? "-",
          fixture.none ?? "-",
        ].join("\t") + "\n"
      );
    }
  } else {
    assert.equal(process.argv.length, 2);
    for (const fixture of cases()) {
      process.stdout.write((await observe(fixture)).join("\t") + "\n");
    }
  }
}

main().catch((error) => {
  process.stderr.write(`${error.stack}\n`);
  process.exitCode = 1;
});
