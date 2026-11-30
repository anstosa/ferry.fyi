"use strict";

const assert = require("node:assert/strict");
const fs = require("node:fs");
const path = require("node:path");
const { compileFunction } = require("node:vm");
const express = require("express");
const cors = require("cors");
const { rateLimit } = require("express-rate-limit");
const ts = require("typescript");

const root = path.resolve(__dirname, "../../..");
const now = 1_795_521_600_000;

// extract exact TypeScript declarations without loading application entrypoints
function declarations(relative, names) {
  const text = fs.readFileSync(path.join(root, relative), "utf8");
  const source = ts.createSourceFile(
    relative,
    text,
    ts.ScriptTarget.ES2022,
    true
  );
  const statements = source.statements
    .filter(ts.isVariableStatement)
    .flatMap((statement) => [...statement.declarationList.declarations]);
  return names
    .map((name) => {
      const matches = statements.filter(
        (statement) => statement.name.getText(source) === name
      );
      assert.equal(matches.length, 1, name);
      return `const ${matches[0].getText(source)};`;
    })
    .join("\n");
}

// compile source declarations with explicit closed bindings
function compile(text, inputs) {
  const result = ts.transpileModule(text, {
    compilerOptions: { target: ts.ScriptTarget.ES2022 },
    reportDiagnostics: true,
  });
  assert.deepEqual(result.diagnostics, []);
  return compileFunction(
    result.outputText,
    Object.keys(inputs)
  )(...Object.values(inputs));
}

let wsfStatus = { coreReady: true, offline: false, warming: false };
const policy = compile(
  declarations("server/lib/httpApiPolicy.ts", [
    "API_CLIENT_ERRORS",
    "normalizeApiPathname",
    "pathnameFor",
    "classifyApiRequest",
    "trustedOrigins",
    "requestOrigin",
    "createApiCorsMiddleware",
    "applyApiErrorHeaders",
    "isWrappedApiBody",
    "wrapApiBody",
    "wrapApiResponse",
    "sendApiError",
    "denyUntrustedPaidProviderOrigin",
    "statusForError",
    "apiErrorHandler",
  ]) +
    "\nreturn { createApiCorsMiddleware, applyApiErrorHeaders, wrapApiResponse, denyUntrustedPaidProviderOrigin, apiErrorHandler };",
  { cors, getWsfStatus: () => wsfStatus }
);
const httpCachePolicy = compile(
  declarations("server/lib/httpCachePolicy.ts", [
    "DISCOVERY_CACHE_CONTROL",
    "NO_STORE_CACHE_CONTROL",
    "DISCOVERY_PATHS",
    "classifyHttpCache",
    "httpCachePolicy",
  ]) + "\nreturn httpCachePolicy;",
  {}
);

const app = express();
app.set("etag", "strong");
process.env.BASE_URL = "https://ferry.fyi";

// provide one capture-only Express request and response pair
function transport(origin) {
  const request = Object.create(app.request);
  const response = Object.create(app.response);
  const headers = new Map();
  let ended = false;
  Object.assign(request, {
    app,
    body: undefined,
    connection: { encrypted: true, remoteAddress: "127.0.0.1" },
    headers: origin ? { origin, host: "ferry.fyi" } : { host: "ferry.fyi" },
    method: "POST",
    originalUrl: "/api/sailing-recommendations/address-suggestions",
    res: response,
    url: "/api/sailing-recommendations/address-suggestions",
  });
  Object.assign(response, {
    app,
    req: request,
    statusCode: 200,
    getHeader(name) {
      return headers.get(name.toLowerCase());
    },
    setHeader(name, value) {
      headers.set(name.toLowerCase(), value);
    },
    removeHeader(name) {
      headers.delete(name.toLowerCase());
    },
    end(chunk, encoding) {
      assert.equal(ended, false);
      ended = true;
      this.wire = Buffer.from(chunk === undefined ? "" : chunk, encoding);
    },
  });
  return { request, response };
}

// run one middleware and retain its forwarded error
async function invoke(middleware, request, response) {
  let forwarded;
  await middleware(request, response, (error) => {
    forwarded = error;
  });
  return forwarded;
}

// apply one actual draft-8 limiter with fixed state and no timer
async function applyLimit(
  request,
  response,
  { identifier, limit, totalHits, windowMs, fail = false }
) {
  const resetTime = new Date(now + windowMs);
  const store = {
    decrement: async () => undefined,
    increment: async () => {
      // inject only the explicit store-error case
      if (fail) throw new Error("fixture store failure");
      return { totalHits, resetTime };
    },
    resetKey: async () => undefined,
  };
  return invoke(
    rateLimit({
      handler: () => undefined,
      identifier,
      keyGenerator: () => "fixture",
      legacyHeaders: false,
      limit,
      standardHeaders: "draft-8",
      store,
      validate: false,
      windowMs,
    }),
    request,
    response
  );
}

// project repeated header values without collapsing append order
function header(response, name) {
  const value = response.getHeader(name);
  return Array.isArray(value) ? value.join("|") : (value ?? "").toString();
}

const projectedHeaders = [
  "cache-control",
  "cdn-cache-control",
  "surrogate-control",
  "x-robots-tag",
  "content-type",
  "content-length",
  "etag",
  "www-authenticate",
  "access-control-allow-origin",
  "vary",
  "ratelimit",
  "ratelimit-policy",
  "retry-after",
];

// emit one stable response record after the actual Express sender finishes
function project(name, response) {
  assert.ok(Buffer.isBuffer(response.wire));
  console.log(
    [
      name,
      response.statusCode,
      ...projectedHeaders.map((name) => header(response, name)),
      response.wire.toString("hex"),
    ].join("\t")
  );
}

// apply middleware that precedes every decoded paid route
async function beginDecoded(origin) {
  const pair = transport(origin);
  httpCachePolicy(pair.request, pair.response, () => undefined);
  policy.wrapApiResponse(pair.request, pair.response, () => undefined);
  await invoke(policy.createApiCorsMiddleware(), pair.request, pair.response);
  return pair;
}

// retain exact actual policy and sender results for the Rust finalizer
async function run() {
  const originalNow = Date.now;
  Date.now = () => now;
  try {
    {
      const { request, response } = transport(undefined);
      httpCachePolicy(request, response, () => undefined);
      policy.apiErrorHandler({ status: 400 }, request, response, () => undefined);
      project("parser-error", response);
    }
    {
      const { request, response } = await beginDecoded(
        "https://untrusted.invalid"
      );
      await invoke(
        policy.denyUntrustedPaidProviderOrigin,
        request,
        response
      );
      project("origin-denied", response);
    }
    {
      const { request, response } = await beginDecoded("https://ferry.fyi");
      await applyLimit(request, response, {
        identifier: "paid-provider",
        limit: 15,
        totalHits: 1,
        windowMs: 60_000,
      });
      await applyLimit(request, response, {
        identifier: "address-suggestions-daily",
        limit: 200,
        totalHits: 1,
        windowMs: 86_400_000,
      });
      response.set({
        "Cache-Control": "no-store",
        "X-Robots-Tag": "noindex, noarchive",
      });
      response.send({ available: true, suggestions: [] });
      project("route-success", response);
    }
    {
      const { request, response } = await beginDecoded("https://ferry.fyi");
      await applyLimit(request, response, {
        identifier: "paid-provider",
        limit: 15,
        totalHits: 1,
        windowMs: 60_000,
      });
      await applyLimit(request, response, {
        identifier: "address-suggestions-daily",
        limit: 200,
        totalHits: 201,
        windowMs: 86_400_000,
      });
      response.set({
        "Cache-Control": "no-store",
        "X-Robots-Tag": "noindex, noarchive",
      });
      response.status(429).send({ available: false, suggestions: [] });
      project("nested-limited", response);
    }
    {
      const { request, response } = await beginDecoded(undefined);
      await applyLimit(request, response, {
        identifier: "paid-provider",
        limit: 15,
        totalHits: 16,
        windowMs: 60_000,
      });
      policy.applyApiErrorHeaders(response);
      response.status(429).send({ available: false, suggestions: [] });
      project("outer-limited", response);
    }
    {
      const { request, response } = await beginDecoded(undefined);
      await applyLimit(request, response, {
        identifier: "paid-provider",
        limit: 15,
        totalHits: 1,
        windowMs: 60_000,
      });
      const error = await applyLimit(request, response, {
        fail: true,
        identifier: "address-suggestions-daily",
        limit: 200,
        totalHits: 1,
        windowMs: 86_400_000,
      });
      assert.match(error.message, /fixture store failure/);
      policy.apiErrorHandler(error, request, response, () => undefined);
      project("nested-store-error", response);
    }
  } finally {
    Date.now = originalNow;
  }
}

run().catch((error) => {
  console.error(error);
  process.exitCode = 1;
});
