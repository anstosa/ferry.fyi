"use strict";

const assert = require("node:assert/strict");
const { Buffer } = require("node:buffer");
const { createHash } = require("node:crypto");
const { readFileSync } = require("node:fs");
const http = require("node:http");
const net = require("node:net");
const path = require("node:path");
const process = require("node:process");
const { Duplex } = require("node:stream");
const { compileFunction } = require("node:vm");
const express = require("express");
const ts = require("typescript");

const MANIFEST = "tests/fixtures/backend-operations/inventory.json";
const CONTRACT = "shared/contracts/backendOperations.ts";
const SOURCES = {
  app: "server/server.ts",
  probes: "server/lib/serverRuntime.ts",
  security: "server/lib/httpSecurity.ts",
  cache: "server/lib/httpCachePolicy.ts",
  telemetry: "server/lib/httpTelemetry.ts",
  apiPolicy: "server/lib/httpApiPolicy.ts",
};
const PROFILE = [
  ["production", false],
  ["production", true],
  ["development", false],
];

// keep both the fixture and any inadvertently loaded dependency off listeners
function noNetwork() {
  assert.fail("inventory preview only permits the memory HTTP adapter");
}

net.Server.prototype.listen = noNetwork;
net.Socket.prototype.connect = noNetwork;

// bind source bytes to the same hash used by the frozen canonical inventory
function hash(bytes) {
  return createHash("sha256").update(bytes).digest("hex");
}

// verify canonical v5 lineage without widening runtime or storage authority
function sourceInputs() {
  const receiptBytes = readFileSync("/fixture/adoption.json");
  const receipt = JSON.parse(receiptBytes);
  assert.equal(receipt.schema, "ferry-p2-v5-canonical-static-current-v1");
  assert.equal(receipt.p2_complete, false);
  assert.equal(receipt.execution_authorized, false);
  assert.equal(receipt.storage_admitted, false);
  const inventoryBytes = readFileSync("/fixture/inventory.json");
  const contractBytes = readFileSync("/fixture/backendOperations.ts");
  assert.equal(hash(inventoryBytes), receipt.canonical_files[MANIFEST]);
  assert.equal(hash(contractBytes), receipt.canonical_files[CONTRACT]);
  const inventory = JSON.parse(inventoryBytes);
  assert.equal(inventory.formatVersion, "ferry-fyi-backend-operations-v5");
  assert.equal(inventory.manifestVersion, receipt.manifest);
  assert.equal(inventory.manifestVersion, `p2-${inventory.semanticHash}`);
  const canonical = contractBytes.toString("utf8");
  assert.ok(canonical.includes(JSON.stringify(inventory.manifestVersion)));
  const sources = {};
  const sourceHashes = {};
  // the selected inputs must match the current adopted checkout, not an edited copy
  for (const [name, repoPath] of Object.entries(SOURCES)) {
    const bytes = readFileSync(`/fixture/${name}.ts`);
    const expected = inventory.sourceDiscovery.compositionSources.filter(
      (source) => source.path === repoPath
    );
    assert.equal(expected.length, 1, repoPath);
    assert.equal(hash(bytes), expected[0].sha256, repoPath);
    sources[name] = bytes.toString("utf8");
    sourceHashes[repoPath] = expected[0].sha256;
  }
  const rows = inventory.httpOperations.filter(
    (operation) => operation.surface === "health"
  );
  assert.deepEqual(
    rows.map(({ id, path: uri, methods }) => [id, uri, methods]),
    [
      ["http.health.get.healthz", "/healthz", ["GET", "HEAD"]],
      ["http.health.get.readyz", "/readyz", ["GET", "HEAD"]],
    ]
  );
  const coverage = inventory.operationCoverage.operations;
  // prove that coverage has the same gap as the sealed route list
  assert.deepEqual(
    Object.keys(coverage).filter((id) => id.startsWith("http.health.")),
    rows.map((row) => row.id)
  );
  return {
    rows,
    sources,
    sourceHashes,
    binding: {
      manifestVersion: inventory.manifestVersion,
      semanticHash: inventory.semanticHash,
      inventorySha256: hash(inventoryBytes),
      contractSha256: hash(contractBytes),
      adoptionReceiptSha256: hash(receiptBytes),
    },
  };
}

// compile only the selected safe source and explicit injected owners
function load(source, context = {}) {
  const exports = {};
  const { outputText } = ts.transpileModule(source, {
    compilerOptions: {
      module: ts.ModuleKind.CommonJS,
      target: ts.ScriptTarget.ES2022,
    },
  });
  const entries = Object.entries(context);
  return (
    compileFunction(outputText, ["exports", ...entries.map(([name]) => name)])(
      exports,
      ...entries.map(([, value]) => value)
    ) ?? exports
  );
}

// capture the real application prefix and stop before any downstream routes
function appFactory(source) {
  const parsed = ts.createSourceFile(
    "app.ts",
    source,
    ts.ScriptTarget.Latest,
    true
  );
  const declarations = parsed.statements.filter(
    (statement) =>
      ts.isFunctionDeclaration(statement) &&
      statement.name?.text === "createApp"
  );
  assert.equal(declarations.length, 1);
  const { body } = declarations[0];
  assert.ok(body);
  const prefix = [
    "const app = express();",
    'app.disable("x-powered-by");',
    'app.set("etag", "strong");',
    'app.set("trust proxy", "loopback");',
    "app.use(createHttpTelemetryMiddleware());",
    "app.use(createHttpSecurityMiddleware());",
    "app.use(httpCachePolicy);",
    "app.use(createHealthRouter(readiness));",
  ];
  const actual = body.statements
    .slice(0, prefix.length)
    .map((statement) => statement.getText());
  assert.deepEqual(actual, prefix);
  const redirect = body.statements[prefix.length];
  assert.ok(ts.isIfStatement(redirect));
  assert.equal(
    redirect.expression.getText(),
    'process.env.NODE_ENV === "production"'
  );
  assert.ok(ts.isBlock(redirect.thenStatement));
  assert.equal(redirect.thenStatement.statements.length, 1);
  assert.match(redirect.getText(), /forceHttps\(request, response, next\);/u);
  return `${actual.join("\n")}\n${redirect.getText()}\nreturn app;`;
}

// capture exact resolved router implementation identity rather than relying on its name
function routerBinding() {
  const expressFile = require.resolve("express");
  const routerFile = require.resolve("router", {
    paths: [path.dirname(expressFile)],
  });
  const expressPackage = JSON.parse(
    readFileSync(require.resolve("express/package.json"))
  );
  const routerPackage = JSON.parse(
    readFileSync(path.join(path.dirname(routerFile), "package.json"))
  );
  assert.equal(routerPackage.name, "router");
  return {
    expressVersion: expressPackage.version,
    routerVersion: routerPackage.version,
    routerImplementationSha256: hash(readFileSync(routerFile)),
  };
}

// expose only the reviewed router constructor to the real probe owner
function fixtureRequire(name) {
  assert.equal(name, "express");
  return express;
}

// load the real API classification closure without importing middleware factories
function loadApiClassifier(source) {
  const parsed = ts.createSourceFile(
    "apiPolicy.ts",
    source,
    ts.ScriptTarget.Latest,
    true
  );
  const declarations = parsed.statements
    .filter(ts.isVariableStatement)
    .flatMap((statement) => [...statement.declarationList.declarations]);
  const names = ["normalizeApiPathname", "classifyApiRequest"];
  const bindings = names.map((name) => {
    const matches = declarations.filter((decl) => decl.name.getText() === name);
    assert.equal(matches.length, 1);
    assert.ok(matches[0].initializer);
    return `const ${name} = ${matches[0].initializer.getText()};`;
  });
  return load([...bindings, "return { classifyApiRequest };"].join("\n"));
}

// create one actual app prefix with an inert readiness effect and downstream sentinel
function makeApp(sources, factory, environment) {
  const env = { env: { NODE_ENV: environment } };
  const runtime = load(sources.probes, {
    require: fixtureRequire,
    process: env,
  });
  const security = load(sources.security, { process: env });
  const cache = load(sources.cache);
  const classifier = loadApiClassifier(sources.apiPolicy);
  // permit only the verifier interface and the exact classifier used by telemetry
  function requireTelemetryDependency(name) {
    // logger is forbidden because the fixture supplies an inert telemetry sink
    if (name === "~/lib/logger") {
      return {
        // importing telemetry must never emit the default logging side effect
        info() {
          assert.fail("unexpected telemetry logger access");
        },
      };
    }
    assert.equal(name, "./httpApiPolicy");
    return classifier;
  }
  const telemetry = load(sources.telemetry, {
    require: requireTelemetryDependency,
    process: env,
  });
  let readinessChecks = 0;
  let fixtureReady = false;
  let time = 0n;
  const events = [];
  const app = load(factory, {
    express,
    ...security,
    ...cache,
    ...runtime,
    process: env,
    readiness: {
      // count dispatcher admission without starting the readiness provider
      check() {
        readinessChecks += 1;
        return Promise.resolve(fixtureReady);
      },
    },
    // execute the checked-in telemetry middleware with no host clock or logging
    createHttpTelemetryMiddleware() {
      return telemetry.createHttpTelemetryMiddleware({
        // each callback gets a deterministic monotonic millisecond
        now() {
          time += 1_000_000n;
          return time;
        },
        release: "fixture",
        // validate actual middleware output without any logging effect
        sink(event) {
          events.push(telemetry.validateHttpTelemetryEvent(event));
        },
      });
    },
  });
  app.use((_request, response) => response.status(404).end());
  return {
    app,
    counts: () => ({ readinessChecks, telemetryEntries: events.length }),
    events,
    // permit only an in-memory readiness value, not a provider call
    setReady(value) {
      fixtureReady = value;
    },
  };
}

// drive Express over an in-memory socket for one ordinary HTTP request
function exchange(
  app,
  { method, target, forwardedHttps, ifNoneMatch, cacheControl }
) {
  return new Promise((resolve, reject) => {
    const chunks = [];
    const server = http.createServer(app);
    const socket = new Duplex({
      // generated request bytes are supplied explicitly
      read() {},
      // save only the fixed probe response for projection
      write(chunk, _encoding, done) {
        chunks.push(Buffer.from(chunk));
        done();
      },
    });
    // the configured HTTPS forwarding profile represents only the loopback ingress
    socket.remoteAddress = "127.0.0.1";
    socket.on("error", reject);
    socket.on("finish", () => socket.destroy());
    socket.on("close", () => {
      const wire = Buffer.concat(chunks).toString("utf8");
      const split = wire.indexOf("\r\n\r\n");
      // absence of a finished response cannot supply inventory evidence
      if (split < 0) {
        reject(new Error("expected complete fixture response"));
        return;
      }
      const [statusLine, ...lines] = wire.slice(0, split).split("\r\n");
      const status = Number(statusLine.split(" ", 2)[1]);
      const headers = new Map(
        lines.map((line) => {
          const index = line.indexOf(": ");
          assert.ok(index > 0);
          return [line.slice(0, index).toLowerCase(), line.slice(index + 2)];
        })
      );
      resolve({
        status,
        body: wire.slice(split + 4),
        allow: headers.get("allow") ?? null,
        contentType: headers.get("content-type") ?? null,
        contentLength: headers.get("content-length") ?? null,
        cacheControl: headers.get("cache-control") ?? null,
        etag: headers.get("etag") ?? null,
        retryAfter: headers.get("retry-after") ?? null,
        hsts: headers.get("strict-transport-security") ?? null,
        nosniff: headers.get("x-content-type-options") ?? null,
        location: headers.get("location") ?? null,
      });
    });
    server.emit("connection", socket);
    const head = [
      `${method} ${target} HTTP/1.1`,
      "Host: fixture.invalid",
      "Connection: close",
    ];
    // this is the single trusted proxy test context, not a public endpoint call
    if (forwardedHttps) {
      head.push("X-Forwarded-Proto: https");
    }
    // both conditional fields come from the bounded synthetic controls
    if (ifNoneMatch !== undefined) {
      head.push(`If-None-Match: ${ifNoneMatch}`);
    }
    if (cacheControl !== undefined) {
      head.push(`Cache-Control: ${cacheControl}`);
    }
    socket.push(Buffer.from(`${head.join("\r\n")}\r\n\r\n`));
  });
}

// compare conditional probe controls and count actual readiness calls
async function conditionalProbes(app, counts, setReady, forwardedHttps) {
  const healthy = '"2-eoX0dku9ba8cNUXvu/DyeabcC+s"';
  const readyTag = '"5-dcBTNzDK8feFYcCIP7h7yNmO8Es"';
  const waitingTag = '"9-lwJY32wfPxstoe0hXIhqNeTxIQE"';
  const result = [];
  // matching validators may bypass body writes, but never skip a readiness check
  for (const [
    id,
    method,
    canonicalPath,
    target,
    ready,
    ifNoneMatch,
    cacheControl,
    status,
  ] of [
    [
      "health-fresh",
      "GET",
      "/healthz",
      "/healthz",
      false,
      healthy,
      undefined,
      304,
    ],
    [
      "health-head-weak",
      "HEAD",
      "/healthz",
      "/HEALTHZ/",
      false,
      `W/${healthy}`,
      undefined,
      304,
    ],
    [
      "health-no-cache",
      "GET",
      "/healthz",
      "/healthz",
      false,
      healthy,
      "no-cache",
      200,
    ],
    [
      "ready-fresh",
      "GET",
      "/readyz",
      "/readyz",
      true,
      readyTag,
      undefined,
      304,
    ],
    [
      "unready-not-cacheable",
      "HEAD",
      "/readyz",
      "/readyz",
      false,
      waitingTag,
      undefined,
      503,
    ],
    [
      "options-is-not-conditional",
      "OPTIONS",
      "/readyz",
      "/readyz",
      true,
      "*",
      undefined,
      200,
    ],
  ]) {
    setReady(ready);
    const before = counts();
    const response = await exchange(app, {
      method,
      target,
      forwardedHttps,
      ifNoneMatch,
      cacheControl,
    });
    const readinessChecks = counts().readinessChecks - before.readinessChecks;
    assert.equal(response.status, status, id);
    assert.equal(
      readinessChecks,
      canonicalPath === "/readyz" && method !== "OPTIONS" ? 1 : 0,
      id
    );
    result.push({
      id,
      method,
      canonicalPath,
      target,
      ready,
      ifNoneMatch,
      cacheControl,
      response,
      readinessChecks,
    });
  }
  return result;
}

// check exact precedence, alias handling, and no readiness effect on OPTIONS
async function probeProfiles(rows, sources) {
  const factory = appFactory(sources.app);
  const result = [];
  // cover plain and forwarded HTTPS in production and the development bypass
  for (const [environment, forwardedHttps] of PROFILE) {
    const { app, counts, events, setReady } = makeApp(
      sources,
      factory,
      environment
    );
    const observed = [];
    // inventory spellings include current Express case and trailing-slash equivalence
    for (const row of rows) {
      // check canonical names separately from aliases because telemetry uses exact paths
      for (const target of [
        row.path,
        `${row.path.toUpperCase()}/?fixture=not-retained`,
      ]) {
        const before = counts();
        const response = await exchange(app, {
          method: "OPTIONS",
          target,
          forwardedHttps,
        });
        const after = counts();
        assert.equal(after.readinessChecks, before.readinessChecks);
        assert.equal(after.telemetryEntries, before.telemetryEntries + 1);
        assert.deepEqual(response, {
          status: 200,
          body: "GET, HEAD",
          allow: "GET, HEAD",
          contentType: "text/plain",
          contentLength: "9",
          cacheControl: null,
          etag: null,
          retryAfter: null,
          hsts:
            environment === "production" && forwardedHttps
              ? "max-age=15552000"
              : null,
          nosniff: "nosniff",
          location: null,
        });
        const event = events.at(-1);
        assert.deepEqual(event, {
          completionOutcome: "completed",
          durationMs: 1,
          event: "public_http_request",
          methodClass: "preflight",
          release: "fixture",
          routeClass:
            target !== row.path
              ? "other"
              : row.path === "/healthz"
                ? "health"
                : "readiness",
          schemaVersion: 1,
          statusClass: "2xx",
        });
        observed.push({
          canonicalPath: row.path,
          target,
          response,
          telemetry: event,
        });
      }
    }
    const before = counts();
    // a normal readiness GET is the independent positive effect control
    const readyGet = await exchange(app, {
      method: "GET",
      target: "/readyz",
      forwardedHttps,
    });
    assert.equal(readyGet.status, 503);
    assert.equal(readyGet.cacheControl, "no-store");
    assert.equal(readyGet.retryAfter, "5");
    assert.equal(counts().readinessChecks, before.readinessChecks + 1);
    const controls = [];
    const fallback =
      environment === "production" && !forwardedHttps ? 301 : 404;
    // neither nonmatching paths nor the wrong method produce synthetic allow metadata
    for (const [method, target] of [
      ["OPTIONS", "/healthz-other"],
      ["OPTIONS", "/readyz//"],
      ["POST", "/healthz"],
    ]) {
      const response = await exchange(app, { method, target, forwardedHttps });
      assert.equal(response.status, fallback, target);
      assert.equal(response.allow, null);
      controls.push({ method, target, status: response.status });
    }
    assert.equal(counts().readinessChecks, before.readinessChecks + 1);
    const conditional = await conditionalProbes(
      app,
      counts,
      setReady,
      forwardedHttps
    );
    result.push({
      environment,
      forwardedHttps,
      observed,
      controls,
      conditional,
    });
  }
  return result;
}

// emit only a candidate delta for the known mount, never rewrite the accepted manifest
async function main() {
  const { rows, sources, sourceHashes, binding } = sourceInputs();
  const transport = routerBinding();
  const observations = await probeProfiles(rows, sources);
  const candidateOperations = rows.map((row) => ({
    id: row.id.replace(".get.", ".options."),
    originalRegistrationId: row.id,
    surface: row.surface,
    path: row.path,
    methods: ["OPTIONS"],
    implicitHead: false,
    environment: row.environment,
    policy: row.policy,
    dispatch: "express-router-automatic-options",
    effectIds: [],
    measuredBeforeProductionHttpsRedirect: true,
    domainReadinessEffect: false,
    status: "candidate-delta-not-adopted",
  }));
  process.stdout.write(
    `${JSON.stringify(
      {
        schema: "ferry-p2-candidate-implicit-probe-options-v1",
        canonicalMutation: false,
        runtimeAuthority: false,
        p2Complete: false,
        scope:
          "health router only; other effective OPTIONS responses unclassified",
        binding,
        sourceHashes,
        transport,
        candidateOperations,
        observations,
      },
      null,
      2
    )}\n`
  );
}

// fail closed without emitting partial candidate data
main().catch((error) => {
  process.stderr.write(`${error.stack}\n`);
  process.exitCode = 1;
});
