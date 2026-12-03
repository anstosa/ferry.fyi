"use strict";

const assert = require("node:assert/strict");
const { Buffer } = require("node:buffer");
const { readFileSync } = require("node:fs");
const http = require("node:http");
const net = require("node:net");
const process = require("node:process");
const { Duplex } = require("node:stream");
const { compileFunction } = require("node:vm");
const installedCors = require("cors");
const express = require("express");
const ts = require("typescript");
const bufferedResponseCases = require("./node-buffered-response-oracle.cjs");
const httpDateCases = require("./node-http-date-oracle.cjs");
const staticRangeCases = require("./node-static-range-oracle.cjs");

// never permit a fixture to create a process-level listener or connection
function rejectNetwork() {
  assert.fail("middleware fixtures only run over memory");
}

net.Server.prototype.listen = rejectNetwork;
net.Socket.prototype.connect = rejectNetwork;

// evaluate only the selected local middleware or the single extracted closure
function load(source, context = {}) {
  const exports = {};
  const { outputText } = ts.transpileModule(source, {
    compilerOptions: {
      module: ts.ModuleKind.CommonJS,
      target: ts.ScriptTarget.ES2022,
    },
  });
  const names = Object.keys(context);
  compileFunction(outputText, ["exports", ...names])(
    exports,
    ...names.map((name) => context[name])
  );
  return exports;
}

// bind the exact current application branch without importing the launcher
function productionMiddleware(forceHttps) {
  const source = ts.createSourceFile(
    "server.ts",
    readFileSync("/fixture/server.ts", "utf8"),
    ts.ScriptTarget.Latest,
    true
  );
  const factories = source.statements.filter(
    (node) => ts.isFunctionDeclaration(node) && node.name?.text === "createApp"
  );
  assert.equal(factories.length, 1);
  const body = factories[0].body;
  assert.ok(body);
  const conditions = body.statements.filter(
    (node) =>
      ts.isIfStatement(node) &&
      node.expression.getText() === 'process.env.NODE_ENV === "production"'
  );
  assert.equal(conditions.length, 1);
  assert.ok(ts.isBlock(conditions[0].thenStatement));
  const [register] = conditions[0].thenStatement.statements;
  assert.equal(conditions[0].thenStatement.statements.length, 1);
  const position = body.statements.indexOf(conditions[0]);
  assert.deepEqual(
    body.statements.slice(position - 3, position).map((node) => node.getText()),
    [
      "app.use(createHttpSecurityMiddleware());",
      "app.use(httpCachePolicy);",
      "app.use(createHealthRouter(readiness));",
    ]
  );
  let installed;
  load(register.getText(), {
    forceHttps,
    app: {
      // capture the closure without starting an http service
      use(middleware) {
        assert.equal(installed, undefined);
        installed = middleware;
      },
    },
  });
  assert.equal(typeof installed, "function");
  return installed;
}

// observe selected probe route registrations without triggering a check
function observeRuntime() {
  const paths = [];
  // allow only the express router constructor import
  function requireRouter(name) {
    assert.equal(name, "express");
    return {
      // record the two named GET registrations from the real factory
      Router: () => ({ get: (path) => paths.push(path) }),
    };
  }
  const runtime = load(readFileSync("/fixture/serverRuntime.ts", "utf8"), {
    require: requireRouter,
  });
  runtime.createHealthRouter({});
  assert.deepEqual([...new Set(paths)], ["/healthz", "/readyz"]);
  return { forceHttps: runtime.forceHttps, paths: [...new Set(paths)] };
}

// load only the actual classifier and response closures, never the API imports
function ordinaryApiPolicy(getWsfStatus, context = {}) {
  const source = ts.createSourceFile(
    "httpApiPolicy.ts",
    readFileSync("/fixture/httpApiPolicy.ts", "utf8"),
    ts.ScriptTarget.Latest,
    true
  );
  const names = [
    "normalizeApiPathname",
    "pathnameFor",
    "classifyApiRequest",
    "trustedOrigins",
    "requestOrigin",
    "createApiCorsMiddleware",
    "denyUntrustedSensitivePreflight",
    "denyUntrustedPaidProviderOrigin",
    "API_CLIENT_ERRORS",
    "applyApiErrorHeaders",
    "isWrappedApiBody",
    "wrapApiBody",
    "wrapApiResponse",
    "sendApiError",
    "apiNotFound",
    "statusForError",
    "apiErrorHandler",
  ];
  const declarations = names.map((name) => {
    const matches = source.statements
      .filter(ts.isVariableStatement)
      .flatMap((statement) => [...statement.declarationList.declarations])
      .filter((declaration) => declaration.name.getText() === name);
    assert.equal(matches.length, 1);
    assert.ok(matches[0].initializer);
    return `const ${name} = ${matches[0].initializer.getText()};`;
  });
  return load(
    [
      ...declarations,
      "export { apiErrorHandler, apiNotFound, classifyApiRequest, createApiCorsMiddleware, denyUntrustedSensitivePreflight, denyUntrustedPaidProviderOrigin, pathnameFor, wrapApiResponse };",
    ].join("\n"),
    { getWsfStatus, ...context }
  );
}

// decode error statuses without coercing deliberately nonnumeric properties
function statusHint(value) {
  // omitted and deliberately nonnumeric values select the original fallback
  if (value === "-") {
    return undefined;
  }
  return value === "STRING" ? "400" : Number(value);
}

// construct only the fixed error-property variants in the matrix
function challengeHint(value) {
  const samples = {
    "-": undefined,
    NULL: null,
    NONSTRING: 1,
    EMPTY: "",
  };
  return Object.hasOwn(samples, value) ? samples[value] : value;
}

// project classname, error response and mock status reads at each middleware stage
function apiPolicyCases() {
  let statusReads = 0;
  const sentinel = { fixtureGeneration: 7 };
  // verify the OTA exception also avoids any WSF status query
  function getWsfStatus() {
    statusReads += 1;
    return sentinel;
  }
  const api = ordinaryApiPolicy(getWsfStatus);
  const lines = readFileSync("/fixture/api_policy_cases.tsv", "utf8")
    .trimEnd()
    .split("\n");
  // check that these stage names reflect real mounting order
  const app = readFileSync("/fixture/server.ts", "utf8");
  const router = readFileSync("/fixture/apiRouter.ts", "utf8");
  assert.match(
    app,
    /app\.use\(express\.json\(\)\);\s*\/\/ mount routes\s*app\.use\("\/api", apiHandler\);/u
  );
  assert.ok(app.includes('app.use("/api", apiErrorHandler);'));
  const wrapAt = router.indexOf("apiRouter.use(wrapApiResponse);");
  assert.ok(wrapAt > router.indexOf('apiRouter.use("/ota", otaRouter);'));
  assert.ok(router.indexOf("apiRouter.use(apiNotFound);") > wrapAt);
  assert.ok(router.indexOf("apiRouter.use(apiErrorHandler);") > wrapAt);
  // invoke the source-projected middleware, never a service or auth provider
  for (const line of lines) {
    const [
      id,
      mode,
      method,
      url,
      path,
      status,
      statusCode,
      upper,
      lower,
      extra,
    ] = line.split("\t");
    assert.equal(extra, undefined);
    const request = { originalUrl: url === "-" ? "" : url, path, method };
    // classifier callers with a direct path do not use the original URL helper
    if (mode === "direct" || mode === "class") {
      const pathname = mode === "direct" ? url : api.pathnameFor(request);
      const route = api.classifyApiRequest({ method, pathname });
      process.stdout.write(`${id}\t${route}\n`);
      continue;
    }
    statusReads = 0;
    const headers = Object.create(null);
    let delivered;
    const response = {
      statusCode: 200,
      // capture the exact response metadata that reaches Express
      set(name, value) {
        // source uses both single and object-shaped header setters
        if (typeof name === "string") {
          headers[name] = value;
        } else {
          Object.assign(headers, name);
        }
      },
      // record the declared media type without starting an HTTP listener
      type(value) {
        headers["Content-Type"] = value;
      },
      // retain the status selected for the actual error
      status(code) {
        this.statusCode = code;
        return this;
      },
      // project a body after the wrapper's optional real JSON serialization
      send(body) {
        assert.equal(delivered, undefined);
        delivered = typeof body === "string" ? JSON.parse(body) : body;
      },
    };
    // replay only the stage represented by the particular fixture
    if (mode.startsWith("late-")) {
      let installed = false;
      api.wrapApiResponse(request, response, () => {
        installed = true;
      });
      assert.ok(installed);
    }
    // route misses and status-bearing errors are separate source decisions
    if (mode.endsWith("-notfound")) {
      api.apiNotFound(request, response);
    } else {
      const error =
        status === "-" && statusCode === "-"
          ? undefined
          : {
              status: statusHint(status),
              statusCode: statusHint(statusCode),
              headers: {
                "WWW-Authenticate": challengeHint(upper),
                "www-authenticate": challengeHint(lower),
              },
            };
      api.apiErrorHandler(error, request, response);
    }
    assert.ok(delivered);
    const wrapped = Object.hasOwn(delivered, "wsfStatus");
    const payload = wrapped ? delivered.body : delivered;
    assert.deepEqual(Object.keys(payload), ["error"]);
    // ensure no error detail leaks at either layer
    if (wrapped) {
      assert.deepEqual(delivered, { body: payload, wsfStatus: sentinel });
    }
    const fields = [
      id,
      response.statusCode,
      payload.error,
      wrapped ? "wrapped" : "bare",
      statusReads,
      headers["Cache-Control"],
      headers["X-Robots-Tag"],
      headers["Content-Type"],
      headers["WWW-Authenticate"] ?? "-",
    ];
    process.stdout.write(`${fields.join("\t")}\n`);
  }
}

// feed one ordinary request to real Express using only a memory duplex
function exchange(app, method, target, body) {
  return new Promise((resolve, reject) => {
    const chunks = [];
    const server = http.createServer(app);
    const socket = new Duplex({
      // all incoming bytes are pushed below
      read() {},
      // retain only the bounded synthetic response
      write(chunk, _encoding, done) {
        chunks.push(Buffer.from(chunk));
        done();
      },
    });
    socket.on("error", reject);
    socket.on("finish", () => socket.destroy());
    socket.on("close", () => {
      const wire = Buffer.concat(chunks).toString("utf8");
      const separator = wire.indexOf("\r\n\r\n");
      // a parser mistake must fail the check instead of projecting a missing response
      if (separator < 0) {
        reject(new Error("missing middleware fixture response"));
      } else {
        const head = wire.slice(0, separator);
        resolve({
          head,
          body: wire.slice(separator + 4),
          status: Number(head.split(" ", 2)[1]),
        });
      }
    });
    server.emit("connection", socket);
    const head = [
      `${method} ${target} HTTP/1.1`,
      "Host: fixture.invalid",
      "Connection: close",
    ];
    // include body framing only for requests that carry a test payload
    if (body !== undefined) {
      head.push("Content-Type: application/json");
      head.push(`Content-Length: ${Buffer.byteLength(body)}`);
    }
    socket.push(Buffer.from(`${head.join("\r\n")}\r\n\r\n${body ?? ""}`));
  });
}

// prove which terminal failures actually traverse the ordinary API wrapper
async function otaTopology() {
  const marker = { fixtureGeneration: 7 };
  const api = ordinaryApiPolicy(() => marker, { cors: installedCors });
  let calls = 0;
  // expose only the real Router constructor and a failing local OTA effect
  function fixtureRequire(name) {
    // the router registers the actual checked-in post handler
    if (name === "express") {
      return express;
    }
    assert.equal(name, "~/lib/ota");
    return {
      // reject with fixed status to exercise Express's async error forwarding
      getOtaUpdateManifest(input) {
        calls += 1;
        assert.deepEqual(input, {});
        const error = Object.assign(new Error("private fixture failure"), {
          status: 415,
        });
        return Promise.reject(error);
      },
    };
  }
  const { otaRouter } = load(readFileSync("/fixture/ota.ts", "utf8"), {
    require: fixtureRequire,
  });
  const router = express.Router();
  router.use(api.createApiCorsMiddleware());
  router.use("/ota", otaRouter);
  router.use(api.wrapApiResponse);
  router.use(api.apiNotFound);
  router.use(api.apiErrorHandler);
  const app = express();
  app.use(express.json());
  app.use("/api", router);
  app.use("/api", api.apiErrorHandler);

  // both forwarded and pre-router parser errors are bare; the miss is wrapped
  for (const [method, target, body, status, expected] of [
    [
      "POST",
      "/API/OTA/manifest?version=test",
      "{}",
      415,
      { error: "unsupported_media_type" },
    ],
    [
      "GET",
      "/api/ota",
      undefined,
      404,
      { body: { error: "api_not_found" }, wsfStatus: marker },
    ],
    [
      "POST",
      "/api/ota/manifest",
      '{"fixture"',
      400,
      { error: "invalid_request" },
    ],
  ]) {
    const response = await exchange(app, method, target, body);
    assert.equal(response.status, status);
    assert.match(response.head, /\r\nCache-Control: no-store\r\n/iu);
    assert.match(response.head, /\r\nX-Robots-Tag: noindex, noarchive\r\n/iu);
    assert.deepEqual(JSON.parse(response.body), expected);
  }
  assert.equal(calls, 1);
  process.stderr.write("Express OTA wrapper topology: 3 cases matched\n");
}

// preserve the distinction between missing and empty fixture headers
function headerValue(value) {
  // empty headers are present even when their values are falsey
  if (value === "EMPTY") {
    return "";
  }
  return value === "-" ? undefined : value;
}

// project one real source guard with a capture-only API response
function originGuard(guard, request) {
  const headers = {};
  let status;
  let body;
  let delegated = false;
  guard(
    request,
    {
      // record only the fixed 403 error metadata
      set(values) {
        Object.assign(headers, values);
      },
      // record the fixed json response type
      type(value) {
        headers["Content-Type"] = value;
      },
      // capture one terminal denial response
      status(value) {
        status = value;
        return this;
      },
      // accept only the emitted API envelope
      send(value) {
        body = value;
      },
    },
    () => {
      delegated = true;
    }
  );
  // the positive path delegates without setting error headers or body
  if (delegated) {
    assert.equal(status, undefined);
    assert.deepEqual(headers, {});
    assert.equal(body, undefined);
    return "continue";
  }
  assert.ok(body);
  assert.deepEqual(Object.keys(body).sort(), ["body", "wsfStatus"]);
  assert.deepEqual(Object.keys(body.body), ["error"]);
  assert.deepEqual(body.wsfStatus, {});
  return [
    status,
    body.body.error,
    "wrapped",
    headers["Cache-Control"],
    headers["X-Robots-Tag"],
    headers["Content-Type"],
  ].join(":");
}

// run the source CORS callback and later origin guards independently
function originCases() {
  let selected;
  // capture the source options and then actually run the installed adapter
  function cors(callback) {
    return installedCors((request, done) =>
      callback(request, (error, options) => {
        assert.equal(error, null);
        selected = options;
        done(error, options);
      })
    );
  }
  const api = ordinaryApiPolicy(() => ({}), {
    cors,
    process: {
      env: {
        BASE_URL: "https://trusted.test/frontend",
        TRUSTED_API_ORIGINS:
          " https://other.test:443/app , garbage, https://ports.test:4430/app, https://MiXeD.test ",
      },
    },
  });
  const middleware = api.createApiCorsMiddleware();
  const lines = readFileSync("/fixture/origin_policy_cases.tsv", "utf8")
    .trimEnd()
    .split("\n");
  // fixtures contain only test origins and never acquire host information
  for (const line of lines) {
    const [
      id,
      method,
      url,
      path,
      protocol,
      host,
      origin,
      preflight,
      allowed,
      extra,
    ] = line.split("\t");
    assert.equal(extra, undefined);
    const fields = {
      host: headerValue(host),
      origin: headerValue(origin),
      "access-control-request-method": headerValue(preflight),
      "access-control-request-headers": headerValue(allowed),
    };
    const request = {
      method,
      originalUrl: headerValue(url) ?? "",
      path,
      protocol,
      headers: fields,
      // permit only the input headers under test
      get(name) {
        assert.ok(Object.hasOwn(fields, name));
        return fields[name];
      },
    };
    const headers = new Map();
    let ended = false;
    let delegated = false;
    selected = undefined;
    const response = {
      statusCode: 200,
      // support real vary's case-insensitive read/modify/write calls
      getHeader(name) {
        return headers.get(name.toLowerCase());
      },
      // capture only header metadata, no actual response writes
      setHeader(name, value) {
        headers.set(name.toLowerCase(), value);
      },
      // the CORS adapter ends accepted preflight before any later guard
      end() {
        ended = true;
      },
    };
    middleware(request, response, (error) => {
      assert.equal(error, undefined);
      delegated = true;
    });
    assert.notEqual(ended, delegated);
    assert.ok(selected);
    assert.equal(
      response.getHeader("access-control-allow-credentials"),
      undefined
    );
    assert.equal(selected.credentials, false);
    const wireHeaders = [
      "access-control-allow-origin",
      "vary",
      "access-control-allow-methods",
      "access-control-allow-headers",
      "content-length",
    ].map((header) => response.getHeader(header) ?? "-");
    let outcome = "cors-ended";
    // an accepted preflight never reaches either origin guard
    if (delegated) {
      const sensitive = originGuard(
        api.denyUntrustedSensitivePreflight,
        request
      );
      // the first rejecting guard prevents all later processing
      if (sensitive !== "continue") {
        outcome = `sensitive:${sensitive}`;
      } else {
        const paid = originGuard(api.denyUntrustedPaidProviderOrigin, request);
        outcome = paid === "continue" ? paid : `paid:${paid}`;
      }
    }
    const projection = [
      id,
      ended ? response.statusCode : "-",
      ...wireHeaders,
      outcome,
    ];
    process.stdout.write(`${projection.join("\t")}\n`);
  }
}

// project actual middleware effects for each synthetic request
function main() {
  const { httpCachePolicy } = load(
    readFileSync("/fixture/httpCachePolicy.ts", "utf8")
  );
  const { createHttpSecurityMiddleware } = load(
    readFileSync("/fixture/httpSecurity.ts", "utf8")
  );
  const { forceHttps, paths } = observeRuntime();
  let didCheckProtocol;
  const https = productionMiddleware((...args) => {
    didCheckProtocol = true;
    return forceHttps(...args);
  });
  const lines = readFileSync("/fixture/policy_cases.tsv", "utf8")
    .trimEnd()
    .split("\n");
  // provide only the request data that the reference middleware consumes
  for (const line of lines) {
    const [id, mode, peer, proto, method, target, host, extra] =
      line.split("\t");
    assert.equal(extra, undefined);
    const path = target.split("?")[0];
    const request = {
      originalUrl: target,
      path,
      protocol: ["tls", "proxy_tls"].includes(peer) ? "https" : "http",
      // model the forwarded header only for the trusted test transport
      get(name) {
        return name === "host"
          ? host
          : ["proxy", "proxy_tls"].includes(peer) && proto !== "-"
            ? proto
            : undefined;
      },
    };
    let detail = "-";
    let next = "continue";
    const headers = {};
    const response = {
      // observe headers as set before the route, not final response headers
      set(name, value) {
        // record the two express header-call shapes
        if (typeof name === "string") {
          headers[name] = value;
        } else {
          Object.assign(headers, name);
        }
      },
      // record the actual redirect arguments for an encoded target
      redirect(status, location) {
        next = "redirect";
        detail = `${status} ${location}`;
      },
    };
    let stageCount = 0;
    // prove both early header stages delegated
    const count = () => {
      stageCount += 1;
    };
    createHttpSecurityMiddleware({
      environment: mode === "prod" ? "production" : "test",
    })(request, response, count);
    httpCachePolicy(request, response, count);
    assert.equal(stageCount, 2);
    const probe = ["GET", "HEAD", "OPTIONS"].includes(method)
      ? paths.indexOf(path.toLowerCase().replace(/\/$/, ""))
      : -1;
    // the real express probe checker separately verifies the implicit method responses
    if (probe >= 0) {
      [next, detail] =
        method === "OPTIONS"
          ? ["probe-options", "200"]
          : probe === 0
            ? ["health", "200"]
            : ["ready", "503"];
    } else if (mode === "prod") {
      didCheckProtocol = false;
      https(request, response, () => {
        next = didCheckProtocol ? "continue" : "native";
      });
    }
    const fields = [
      "Cache-Control",
      "CDN-Cache-Control",
      "Surrogate-Control",
      "Strict-Transport-Security",
    ].map((header) => headers[header] ?? "-");
    process.stdout.write(`${[id, ...fields, next, detail].join("\t")}\n`);
  }
}

main();
apiPolicyCases();
originCases();
staticRangeCases();
bufferedResponseCases();
httpDateCases();
otaTopology().catch((error) => {
  process.stderr.write(`${error.stack}\n`);
  process.exitCode = 1;
});
