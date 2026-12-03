// replay the real controller, cache policy, wrapper and installed Express sender
const assert = require("node:assert/strict");
const fs = require("node:fs");
const path = require("node:path");
const { compileFunction } = require("node:vm");
const express = require("express");
const ts = require("typescript");

const root = path.resolve(__dirname, "../../..");

// extract original declaration initializers without starting a server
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

// compile the actual extracted TypeScript with closed effect bindings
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
const { wrapApiResponse, apiErrorHandler } = compile(
  declarations("server/lib/httpApiPolicy.ts", [
    "API_CLIENT_ERRORS",
    "normalizeApiPathname",
    "pathnameFor",
    "classifyApiRequest",
    "applyApiErrorHeaders",
    "isWrappedApiBody",
    "wrapApiBody",
    "wrapApiResponse",
    "sendApiError",
    "statusForError",
    "apiErrorHandler",
  ]) + "\nreturn { wrapApiResponse, apiErrorHandler };",
  { getWsfStatus: () => wsfStatus }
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

const router = new Map();
let activeResult;
let cachedResult;
let activeError;
let lastLookup;
let currentDateCalls = 0;
const currentDate = "2026-11-24";
const controllerText = fs.readFileSync(
  path.join(root, "server/controllers/api/schedule.ts"),
  "utf8"
);
const controller = ts.createSourceFile(
  "schedule.ts",
  controllerText,
  ts.ScriptTarget.ES2022,
  true
);
compile(
  controller.statements
    .filter((statement) => !ts.isImportDeclaration(statement))
    .filter((statement) => !ts.isExportDeclaration(statement))
    .map((statement) => statement.getText(controller))
    .join("\n"),
  {
    Router: () => ({
      get: (paths, handler) => router.set("GET", { paths, handler }),
      post: (paths, handler) => router.set("POST", { paths, handler }),
    }),
    toWsfDate: () => {
      currentDateCalls++;
      return currentDate;
    },
    getPublicSchedule: async (input) => {
      lastLookup = ["active", input];
      if (activeError) throw activeError;
      return activeResult;
    },
    getCachedPublicSchedule: (input) => {
      lastLookup = ["cache", input];
      return cachedResult;
    },
  }
);
assert.deepEqual(router.get("GET").paths, [
  "/:departingId/:arrivingId",
  "/:departingId/:arrivingId/:date",
]);
assert.deepEqual(router.get("POST").paths, router.get("GET").paths);

const app = express();
app.set("etag", "strong");

// retain Express methods and freshness without a socket-backed response
function transport(method, date, headers) {
  const request = Object.create(express.request);
  const response = Object.create(express.response);
  const values = new Map();
  const pathname = `/api/schedule/5/14${date ? `/${date}` : ""}`;
  Object.assign(request, {
    method,
    headers,
    res: response,
    url: pathname,
    originalUrl: pathname,
    params: { departingId: "5", arrivingId: "14", date },
  });
  Object.assign(response, {
    app,
    req: request,
    statusCode: 200,
    getHeader: (name) => values.get(name.toLowerCase()),
    setHeader: (name, value) => values.set(name.toLowerCase(), value),
    removeHeader: (name) => values.delete(name.toLowerCase()),
    end: (chunk, encoding) => {
      response.wire = Buffer.from(chunk === undefined ? "" : chunk, encoding);
    },
  });
  return { request, response };
}

const available = {
  status: "available",
  schedule: {
    date: currentDate,
    key: "5-14-2026-11-24",
    mateId: "14",
    slots: [],
    terminalId: "5",
    validRange: null,
  },
  timestamp: 1795521600.25,
};
const headersToProject = [
  "cache-control",
  "cdn-cache-control",
  "surrogate-control",
  "x-robots-tag",
  "content-type",
  "content-length",
  "etag",
  "www-authenticate",
];

// run the actual handler and ordinary middleware with only the service mocked
async function emit(name, method, options = {}) {
  const { date, result = available, exception, headers = {} } = options;
  activeResult = result;
  cachedResult = result;
  activeError = exception;
  lastLookup = undefined;
  const beforeDateCalls = currentDateCalls;
  const { request, response } = transport(method, date, headers);
  httpCachePolicy(request, response, () => {});
  wrapApiResponse(request, response, () => {});
  try {
    await router
      .get(method === "POST" ? "POST" : "GET")
      .handler(request, response);
  } catch (error) {
    assert.equal(error, exception);
    apiErrorHandler(error, request, response, () => {});
  }
  assert.deepEqual(lastLookup, [
    method === "POST" ? "cache" : "active",
    { departingId: "5", arrivingId: "14", date: date || currentDate },
  ]);
  assert.equal(currentDateCalls - beforeDateCalls, date ? 0 : 1);
  assert.ok(Buffer.isBuffer(response.wire));
  console.log(
    [
      "case",
      name,
      response.statusCode,
      ...headersToProject.map((header) => response.getHeader(header) ?? ""),
      response.wire.toString("hex"),
    ].join(";")
  );
  return response.getHeader("etag");
}

(async () => {
  console.log("public schedule route wire oracle begin");
  const tag = await emit("current-get", "GET");
  await emit("dated-head", "HEAD", { date: "2026-328" });
  await emit("fresh-get", "GET", { headers: { "if-none-match": `W/${tag}` } });
  await emit("no-cache-get", "GET", {
    headers: { "if-none-match": tag, "cache-control": "no-cache" },
  });
  await emit("refreshing-get", "GET", { result: { status: "refreshing" } });
  await emit("warming-head", "HEAD", { result: { status: "warming" } });
  await emit("missing-get", "GET", { result: { status: "not-found" } });
  await emit("cached-post", "POST", {
    date: "2026-W48-2",
    headers: { "if-none-match": tag },
  });
  await emit("missing-post", "POST", { result: { status: "not-found" } });
  await emit("exception-internal", "GET", {
    exception: new Error("private service details"),
  });
  await emit("exception-precedence", "GET", {
    exception: { status: 415, statusCode: 400 },
  });
  await emit("exception-challenge", "GET", {
    exception: {
      statusCode: 401,
      headers: { "www-authenticate": "Bearer test" },
    },
  });
  wsfStatus = { offline: true };
  await emit("optional-status", "GET");
  console.log("public schedule route wire oracle end");
})().catch((error) => {
  console.error(error);
  process.exitCode = 1;
});
