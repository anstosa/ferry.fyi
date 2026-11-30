"use strict";

const assert = require("node:assert/strict");
const fs = require("node:fs");
const path = require("node:path");
const process = require("node:process");
const { Buffer } = require("node:buffer");
const { createRequire } = require("node:module");
const { compileFunction } = require("node:vm");
const express = require("express");
const ts = require("typescript");

const root = path.resolve(
  path.dirname(require.resolve("./browser_ssr_response_node_oracle.cjs")),
  "../../.."
);
const inertDist = "/ferry-ssr-response-fixture";
const template = fs.readFileSync(path.join(root, "client/index.html"), "utf8");
const rendered =
  '<!doctype html><main id="fixture">Ferry schedule — sample 😀 \ud900a\udc00</main>';
const missing = "<!doctype html><main>Ferry page not found</main>";
const expressTag = createRequire(require.resolve("express"))("etag");

// evaluate only the necessary source with no unrecognized import available
function loadSource(filename, source, bindings = {}, explicit = {}) {
  const output = ts.transpileModule(source, {
    fileName: filename,
    compilerOptions: {
      module: ts.ModuleKind.CommonJS,
      target: ts.ScriptTarget.ES2022,
    },
  }).outputText;
  const exports = {};
  // a future source dependency fails the fixture instead of loading app services
  function scopedRequire(name) {
    assert.ok(Object.hasOwn(bindings, name), `unexpected require ${name}`);
    return bindings[name];
  }
  compileFunction(output, ["exports", "require", ...Object.keys(explicit)], {
    filename,
  })(exports, scopedRequire, ...Object.values(explicit));
  return exports;
}

// read only the checked-in canonical TS inputs
function getSource(filename) {
  return fs.readFileSync(path.join(root, filename), "utf8");
}

const protocolPath = "shared/contracts/ssrDocument.ts";
const templatePath = "shared/lib/ssrDocumentTemplate.ts";
const protocol = loadSource(protocolPath, getSource(protocolPath));
const rendererProtocolPath = "server/ssr/renderer/protocol.ts";
const { assertSsrRendererResult } = loadSource(
  rendererProtocolPath,
  getSource(rendererProtocolPath)
);

// validate the same exact shape/order the Node worker returns before serializing
function rendererResult(html) {
  return assertSsrRendererResult({ mode: "snapshot", html });
}
const { assemblePublicSsrMarkerDocument: marker } = loadSource(
  templatePath,
  getSource(templatePath),
  { "shared/contracts/ssrDocument": protocol, "./ssrValidation": {} }
);
const markerBytes = Object.fromEntries(
  protocol.PUBLIC_SSR_DOCUMENT_MODES.filter((mode) => mode !== "snapshot").map(
    (mode) => [mode, marker(template, mode)]
  )
);

const runtimePath = "server/ssr/documentRuntime.ts";
const { createSsrDocumentRuntime } = loadSource(
  runtimePath,
  getSource(runtimePath),
  {
    "shared/lib/ssrAdPlacement": {},
    "shared/lib/ssrDocumentTemplate": {
      assemblePublicSsrMarkerDocument: marker,
    },
    "shared/lib/ssrQueryPolicy": {
      publicQueryCacheKey({ values }) {
        assert.deepEqual(values, {});
        return "";
      },
    },
    "shared/lib/ssrRefreshWindow": {},
    "shared/lib/ssrRouteMatch": {
      getPublicSsrHostProfile(host) {
        assert.ok(host === "ferry.fyi" || host === "fixture.invalid");
        return host === "ferry.fyi" ? host : undefined;
      },
    },
    "shared/lib/ssrValidation": {
      assertPublicSsrSnapshot(snapshot) {
        assert.equal(snapshot, notFoundSnapshot);
        return snapshot;
      },
    },
    "./publicSnapshot": { PublicSsrIntegrityFailure: Error },
  }
);
const notFoundSnapshot = {
  canonicalHost: "ferry.fyi",
  hostProfile: "ferry.fyi",
  canonicalPath: "/404",
  routeId: "unknown-public-path",
  normalizedUrl: { query: {} },
  routeParams: {},
};

// run the actual document runtime with inert classifications, cache and renderer
function runtimeFor(state, location) {
  const notFound = state === "missing-snapshot";
  const privateRoute = state === "private" || state === "callback";
  const enabled = !notFound && state !== "disabled";
  const match = {
    canonicalPath: notFound ? "/404" : "/fixture",
    routePath: notFound ? "/404" : "/fixture",
    params: {},
    query: { values: {} },
    route: {
      id: state === "callback" ? "callback" : "fixture",
      kind: notFound ? "not-found" : privateRoute ? "private" : "static",
      path: "/fixture",
      requiredSources: [],
    },
  };
  return createSsrDocumentRuntime({
    cache: {
      beginSession() {},
      getOrCreate() {
        if (state === "rejected")
          return Promise.reject(new Error("inert rejection"));
        assert.equal(state, "snapshot");
        return Promise.resolve({
          outcome: "hit",
          document: {
            result: rendererResult(rendered),
            completedAt: 0,
            renderedAt: 0,
          },
        });
      },
    },
    clock: () => new Date(0),
    monotonicClock: () => 0,
    config: { enabled, cacheEnabled: true },
    contentRevision: () => "fixture-only",
    release: () => ({ publishedAt: null, version: "fixture-only" }),
    load(input) {
      assert.equal(state, "missing-snapshot");
      assert.equal(input.absoluteUrl, "https://ferry.fyi/404");
      return Promise.resolve({
        classification: "snapshot",
        match,
        snapshot: notFoundSnapshot,
      });
    },
    renderer: {
      renderPublicSsrDocument(input) {
        assert.equal(input.snapshot, notFoundSnapshot);
        assert.equal(input.seoPathname, "/404");
        return Promise.resolve(rendererResult(missing));
      },
    },
    resolve(_url, options) {
      assert.notEqual(state, "unsupported");
      assert.deepEqual(options, { pureOnly: !enabled });
      if (state === "unavailable")
        return Promise.reject(new Error("inert resolver failure"));
      if (state === "unknown")
        return Promise.resolve({ classification: "unknown" });
      if (state === "redirect")
        return Promise.resolve({
          classification: "redirect",
          match,
          redirectTo: location,
        });
      return Promise.resolve({
        classification: privateRoute ? "private" : "eligible",
        match,
      });
    },
    template,
  });
}

// execute the actual browser route without importing the legacy SPA services
function browserRouterSource() {
  const filename = "server/controllers/static/browser.ts";
  const parsed = ts.createSourceFile(
    filename,
    getSource(filename),
    ts.ScriptTarget.ES2022,
    true
  );
  const names = new Set([
    "SSR_DOCUMENT_RESPONSE_TIMEOUT_MS",
    "createBrowserRouter",
  ]);
  const definitions = [];
  // select exact declarations by compiler identity, not by a source-line offset
  for (const statement of parsed.statements) {
    if (
      ts.isVariableStatement(statement) &&
      statement.declarationList.declarations.some((declaration) => {
        const name = declaration.name.getText(parsed);
        return names.delete(name);
      })
    ) {
      definitions.push(statement.getText(parsed));
    }
  }
  assert.equal(names.size, 0);
  return { filename, source: definitions.join("\n") };
}

// encode bytes independently of whitespace in the fixture grammar
function hex(value) {
  return Buffer.from(value ?? "", "utf8").toString("hex");
}

// exercise exact success, failure, deadline, freshness, and redirect distinctions
function buildCases() {
  const results = [];
  const add = (
    state,
    method,
    accept = "-",
    none = "-",
    cache = "-",
    location = ""
  ) =>
    results.push([
      `browser-${results.length}`,
      method,
      state,
      accept,
      none,
      cache,
      location,
    ]);
  const successTag = expressTag(Buffer.from(rendered));
  const failureTag = expressTag(Buffer.from(markerBytes.failure));
  for (const state of [
    "snapshot",
    "missing-snapshot",
    "private",
    "callback",
    "disabled",
    "unknown",
    "unsupported",
    "timeout",
    "unavailable",
    "rejected",
  ]) {
    for (const method of ["GET", "HEAD", "get", "head"]) {
      for (const [none, cache] of [
        ["-", "-"],
        ["*", "-"],
        ["*", "no-cache"],
        [`W/${successTag}`, "-"],
        [failureTag, "-"],
      ])
        add(state, method, "-", none, cache);
    }
  }
  for (const location of [
    "/forecasting",
    "/route?date=2026-11-23&view='weekday'",
    "/encoded%20path?terminal=%C3%A9",
    "https://ferry.fyi/support?ferry=fixture",
    "https://ferry.fyi/fixture?note=é😀",
  ]) {
    for (const method of ["GET", "HEAD", "head"]) {
      for (const accept of [
        "-",
        "text/plain",
        "text/html",
        "application/json",
        "text/*;q=.75,text/plain;q=0",
        "text/html;q=0,text/plain;q=.78",
        "text/html;q=.4,text/*;q=.9",
      ])
        add("redirect", method, accept, "*", "-", location);
    }
  }
  return results;
}

const cases = buildCases();

// allocate no sockets or timers, but enforce the real route's Promise lifecycle
async function observe(route, row) {
  const [id, method, state, accept, none, cache, location] = row;
  const events = [];
  const headers = new Map();
  const header = (key) => headers.get(key) ?? "-";
  const cacheHeaders = () =>
    [
      "cache-control",
      "cdn-cache-control",
      "surrogate-control",
      "vary",
      "x-robots-tag",
    ].map(header);
  const app = express();
  app.set("trust proxy", "loopback");
  app.set("etag", "strong");
  const originalUrl = "/fixture?canary=synthetic";
  const host = state === "unsupported" ? "fixture.invalid" : "ferry.fyi";
  const request = Object.assign(Object.create(express.request), {
    method,
    url: originalUrl,
    originalUrl,
    app,
    socket: { remoteAddress: "127.0.0.1" },
    headers: {
      host,
      "x-forwarded-proto": "https",
      ...(accept !== "-" && { accept }),
      ...(none !== "-" && { "if-none-match": none }),
      ...(cache !== "-" && { "cache-control": cache }),
    },
  });
  const timer = { unref: () => events.push("unref") };
  // let a single injected deadline settle before the unused render promise
  const { createBrowserRouter } = loadSource(
    route.filename,
    route.source,
    {},
    {
      Router: express.Router,
      path,
      readFileSync(filename, encoding) {
        assert.equal(filename, `${inertDist}/index.html`);
        assert.equal(encoding, "utf-8");
        return template;
      },
      assemblePublicSsrMarkerDocument: marker,
      setTimeout(callback, duration) {
        events.push(`timer:${duration}`);
        if (state === "timeout") void Promise.resolve().then(callback);
        return timer;
      },
      clearTimeout(handle) {
        assert.equal(handle, timer);
        events.push("clear");
      },
    }
  );
  const response = await new Promise((finish) => {
    const reply = Object.assign(Object.create(express.response), {
      req: request,
      app,
      statusCode: 200,
      getHeader: (key) => headers.get(key.toLowerCase()),
      setHeader: (key, value) => headers.set(key.toLowerCase(), value),
      removeHeader: (key) => headers.delete(key.toLowerCase()),
      end(body) {
        finish([
          id,
          "send",
          this.statusCode,
          ...cacheHeaders(),
          header("retry-after"),
          header("content-type"),
          header("content-length"),
          header("etag"),
          headers.has("location") ? hex(header("location")) : "-",
          body === undefined || this.statusCode === 304 ? "-" : hex(body),
        ]);
      },
    });
    request.res = reply;
    const routeInstance = createBrowserRouter(inertDist, {
      documentRuntime(absoluteUrl) {
        events.push("render");
        assert.equal(absoluteUrl, `https://${host}${originalUrl}`);
        if (state === "timeout") return new Promise(() => {});
        return runtimeFor(state, location)(absoluteUrl);
      },
    });
    routeInstance.handle(request, reply, (error) => {
      assert.equal(error?.message, "inert rejection");
      finish([id, "forward", "runtime", ...cacheHeaders()]);
    });
  });
  assert.deepEqual(events, ["render", "timer:15000", "unref", "clear"]);
  return response.join("\t");
}

// let both implementations compile marker bodies independently from the same template
async function main() {
  if (process.argv[2] === "--inputs") {
    process.stdout.write(
      [
        template,
        JSON.stringify(rendererResult(rendered)),
        JSON.stringify(rendererResult(missing)),
      ]
        .map(hex)
        .join("\t") + "\n"
    );
    for (const row of cases) {
      const values = [...row.slice(0, -1), hex(row.at(-1))];
      process.stdout.write(`${values.join("\t")}\n`);
    }
    return;
  }
  assert.equal(process.argv.length, 2);
  const route = browserRouterSource();
  for (const row of cases) {
    process.stdout.write(`${await observe(route, row)}\n`);
  }
}

void main();
