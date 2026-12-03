"use strict";

const assert = require("node:assert/strict");
const { Buffer } = require("node:buffer");
const { createHash } = require("node:crypto");
const {
  existsSync,
  mkdirSync,
  mkdtempSync,
  readFileSync,
  rmSync,
  writeFileSync,
} = require("node:fs");
const http = require("node:http");
const net = require("node:net");
const path = require("node:path");
const process = require("node:process");
const { Duplex } = require("node:stream");
const { compileFunction } = require("node:vm");
const compression = require("compression");
const express = require("express");
const { MINUTE, rateLimit } = require("express-rate-limit");
const serveStatic = require("serve-static");
const ts = require("typescript");

const REPO = path.resolve(__dirname, "../..");
const INVENTORY = "tests/fixtures/backend-operations/inventory.json";
const STATIC_SOURCE = "server/controllers/static/index.ts";
const BROWSER_SOURCE = "server/controllers/static/browser.ts";
const FIXTURE_HOST = "fixture.invalid";
const FIXED_NOW_MS = 1_795_545_600_000;
const FIXTURE_FILES = {
  ".well-known/security.txt": "Contact: mailto:security@fixture.invalid\n",
  "assets/app.js": "globalThis.__fixtureAsset = true;\n",
  "index.html": "<!doctype html><html><body>fixture</body></html>\n",
  "llms.txt": "# fixture\n",
  "openapi.json": "{}\n",
};
const FIXTURE_INPUTS = {
  [BROWSER_SOURCE]: "/fixture/source/browser.ts",
  [INVENTORY]: "/fixture/inventory.json",
  [STATIC_SOURCE]: "/fixture/source/static.ts",
};
const EXPECTED_ROWS = [
  ["http.static.get.index-html", "static", "/index.html"],
  ["http.static-policy.get.robots-txt", "static-policy", "/robots.txt"],
  ["http.static-policy.get.sitemap-xml", "static-policy", "/sitemap.xml"],
  ["http.static-policy.get.llms-txt", "static-policy", "/llms.txt"],
  ["http.static-policy.get.openapi-json", "static-policy", "/openapi.json"],
  [
    "http.static-policy.get.well-known-security-txt",
    "static-policy",
    "/.well-known/security.txt",
  ],
  [
    "http.static-policy.get.well-known-assetlinks-json",
    "static-policy",
    "/.well-known/assetlinks.json",
  ],
  ["http.static.get.asset-wildcard", "static-assets", "/{*assetPath}"],
  ["http.browser.get.index-html.shadowed", "browser", "/index.html"],
  ["http.browser.get.wildcard", "browser", "/{*path}"],
  [
    "http.browser.get.ssr-logical-routes",
    "browser-ssr-authority",
    "PUBLIC_SSR_ROUTE_MANIFEST",
  ],
];

// forbid every real network path
function noNetwork() {
  assert.fail("static OPTIONS fixture permits only the memory HTTP adapter");
}

net.Server.prototype.listen = noNetwork;
net.Socket.prototype.connect = noNetwork;
net.connect = noNetwork;
net.createConnection = noNetwork;
http.get = noNetwork;
http.request = noNetwork;
globalThis.fetch = noNetwork;

// hash one exact input
function hash(bytes) {
  return createHash("sha256").update(bytes).digest("hex");
}

// read a mounted fixture or direct checkout input
function inputBytes(relativePath) {
  const fixturePath = FIXTURE_INPUTS[relativePath];
  // prefer the checker's read-only fixture layout
  if (fixturePath && existsSync(fixturePath)) {
    return readFileSync(fixturePath);
  }
  return readFileSync(path.join(REPO, relativePath));
}

// parse the bounded command line
function parseArguments(argv) {
  let emitJson = false;
  let dist;
  // consume only the two documented flags
  for (let index = 0; index < argv.length; index += 1) {
    const argument = argv[index];
    // select deterministic output
    if (argument === "--emit-json") {
      assert.equal(emitJson, false, "duplicate --emit-json");
      emitJson = true;
      continue;
    }
    // accept one synthetic distribution
    if (argument === "--dist") {
      assert.equal(dist, undefined, "duplicate --dist");
      index += 1;
      assert.ok(argv[index], "--dist requires a path");
      dist = path.resolve(argv[index]);
      continue;
    }
    assert.fail(`unexpected argument: ${argument}`);
  }
  assert.equal(emitJson, true, "--emit-json is required");
  return { dist };
}

// prepare or validate bounded synthetic browser files
function prepareDist(requestedDist) {
  const ownsDist = requestedDist === undefined;
  const dist = requestedDist ?? mkdtempSync("/dev/shm/ferry-static-options.");
  // restrict the explicit fixture to the checker mount or host tmpfs
  if (!ownsDist) {
    const relative = path.relative("/dev/shm", dist);
    assert.ok(
      dist === "/fixture/dist" ||
        (relative && !relative.startsWith("..") && !path.isAbsolute(relative)),
      "synthetic dist must be /fixture/dist or under /dev/shm"
    );
  }
  mkdirSync(dist, { recursive: true });
  // materialize only an internally owned local fixture
  if (ownsDist) {
    for (const [relativePath, content] of Object.entries(FIXTURE_FILES)) {
      const file = path.join(dist, relativePath);
      mkdirSync(path.dirname(file), { recursive: true });
      writeFileSync(file, content, { flag: "wx" });
    }
  }
  // require exact caller-owned fixture bytes
  for (const [relativePath, content] of Object.entries(FIXTURE_FILES)) {
    assert.equal(
      readFileSync(path.join(dist, relativePath), "utf8"),
      content,
      relativePath
    );
  }
  return { dist, ownsDist };
}

// select one exact top-level variable statement
function variableSource(source, name) {
  const parsed = ts.createSourceFile(
    "selected.ts",
    source,
    ts.ScriptTarget.Latest,
    true
  );
  const matches = parsed.statements.filter(
    (statement) =>
      ts.isVariableStatement(statement) &&
      statement.declarationList.declarations.some(
        (declaration) => declaration.name.getText() === name
      )
  );
  assert.equal(matches.length, 1, name);
  return matches[0].getText();
}

// compile selected actual typescript bodies
function loadSelected(source, names, context) {
  const selected = [
    ...names.map((name) => variableSource(source, name)),
    `return { ${names.join(", ")} };`,
  ].join("\n");
  const { outputText } = ts.transpileModule(selected, {
    compilerOptions: {
      module: ts.ModuleKind.CommonJS,
      target: ts.ScriptTarget.ES2022,
    },
  });
  const entries = [["exports", {}], ...Object.entries(context)];
  const loaded = compileFunction(
    outputText,
    entries.map(([name]) => name)
  )(...entries.map(([, value]) => value));
  assert.ok(loaded && typeof loaded === "object");
  return { loaded, selectedSha256: hash(Buffer.from(selected)) };
}

// find one installed package manifest
function packageMetadata(moduleFile) {
  let directory = path.dirname(moduleFile);
  // walk only toward the filesystem root
  while (directory !== path.dirname(directory)) {
    const packageFile = path.join(directory, "package.json");
    // accept the nearest package owner
    if (existsSync(packageFile)) {
      const metadata = JSON.parse(readFileSync(packageFile, "utf8"));
      return { version: metadata.version };
    }
    directory = path.dirname(directory);
  }
  assert.fail(`package metadata not found for ${moduleFile}`);
}

// bind installed router implementations by stable labels
function dependencyPins() {
  const expressFile = require.resolve("express");
  const routerFile = require.resolve("router", {
    paths: [path.dirname(expressFile)],
  });
  const files = {
    compression: require.resolve("compression"),
    express: expressFile,
    expressApplication: path.join(
      path.dirname(expressFile),
      "lib/application.js"
    ),
    expressFactory: path.join(path.dirname(expressFile), "lib/express.js"),
    expressRequest: path.join(path.dirname(expressFile), "lib/request.js"),
    expressResponse: path.join(path.dirname(expressFile), "lib/response.js"),
    expressRateLimit: require.resolve("express-rate-limit"),
    router: routerFile,
    routerLayer: path.join(path.dirname(routerFile), "lib/layer.js"),
    routerRoute: path.join(path.dirname(routerFile), "lib/route.js"),
    serveStatic: require.resolve("serve-static"),
    typescript: require.resolve("typescript"),
  };
  const pins = {};
  const inspectedFiles = [];
  // retain deterministic labels instead of absolute host paths
  for (const [name, file] of Object.entries(files).sort(([left], [right]) =>
    left.localeCompare(right)
  )) {
    const bytes = readFileSync(file);
    const sha256 = hash(bytes);
    pins[name] = { sha256, version: packageMetadata(file).version };
    inspectedFiles.push({ name, sha256 });
  }
  return { inspectedFiles, pins };
}

// require the exact eleven current canonical metadata rows
function canonicalRows(inventory) {
  const selected = inventory.httpOperations.filter((row) =>
    [
      "static",
      "static-policy",
      "static-assets",
      "browser",
      "browser-ssr-authority",
    ].includes(row.surface)
  );
  assert.deepEqual(
    selected.map(({ id, surface, path: canonicalPath, methods }) => [
      id,
      surface,
      canonicalPath,
      methods,
    ]),
    EXPECTED_ROWS.map(([id, surface, canonicalPath]) => [
      id,
      surface,
      canonicalPath,
      ["GET", "HEAD"],
    ])
  );
  return selected;
}

// decode one in-memory chunked body
function decodeChunkedBody(bytes) {
  const chunks = [];
  let offset = 0;
  // consume chunks through the terminal zero
  while (offset < bytes.length) {
    const lineEnd = bytes.indexOf("\r\n", offset, "utf8");
    assert.ok(lineEnd >= 0, "chunk size line");
    const size = Number.parseInt(
      bytes.subarray(offset, lineEnd).toString("ascii"),
      16
    );
    assert.ok(Number.isSafeInteger(size) && size >= 0, "chunk size");
    offset = lineEnd + 2;
    // finish only on the explicit terminal chunk
    if (size === 0) {
      return Buffer.concat(chunks);
    }
    const end = offset + size;
    assert.ok(end + 2 <= bytes.length, "complete chunk");
    chunks.push(bytes.subarray(offset, end));
    assert.equal(bytes.subarray(end, end + 2).toString("ascii"), "\r\n");
    offset = end + 2;
  }
  assert.fail("missing terminal chunk");
}

// decode fixed response framing
function responseBody(headers, wireBody) {
  // handle the only streaming framing Express may select
  if (headers["transfer-encoding"] === "chunked") {
    return decodeChunkedBody(wireBody);
  }
  const declared = headers["content-length"];
  // reject ambiguous close-delimited evidence
  if (declared === undefined) {
    assert.equal(wireBody.length, 0, "body framing");
    return wireBody;
  }
  const length = Number(declared);
  assert.ok(Number.isSafeInteger(length) && length >= 0, "content length");
  assert.equal(wireBody.length, length, "complete response body");
  return wireBody;
}

// exchange one ordinary options request without a listener
function exchange(app, target, passed) {
  return new Promise((resolve, reject) => {
    const chunks = [];
    const server = http.createServer(app);
    const socket = new Duplex({
      // receive explicit request bytes
      read() {},
      // retain the response in memory
      write(chunk, _encoding, done) {
        chunks.push(Buffer.from(chunk));
        done();
      },
    });
    socket.remoteAddress = "127.0.0.1";
    socket.on("error", reject);
    socket.on("finish", () => socket.destroy());
    socket.on("close", () => {
      try {
        const wire = Buffer.concat(chunks);
        const split = wire.indexOf("\r\n\r\n");
        assert.ok(split >= 0, "complete response headers");
        const [statusLine, ...lines] = wire
          .subarray(0, split)
          .toString("latin1")
          .split("\r\n");
        const headers = {};
        // preserve final ordinary singleton header values
        for (const line of lines) {
          const separator = line.indexOf(": ");
          assert.ok(separator > 0, "response header");
          headers[line.slice(0, separator).toLowerCase()] = line.slice(
            separator + 2
          );
        }
        const body = responseBody(headers, wire.subarray(split + 4));
        resolve({
          allow: headers.allow ?? null,
          bodyBytes: body.length,
          contentType: headers["content-type"] ?? null,
          ended: true,
          passedToNext: passed.value,
          status: Number(statusLine.split(" ", 2)[1]),
        });
      } catch (error) {
        reject(error);
      }
    });
    server.emit("connection", socket);
    socket.push(
      Buffer.from(
        [
          `OPTIONS ${target} HTTP/1.1`,
          `Host: ${FIXTURE_HOST}`,
          "Connection: close",
          "",
          "",
        ].join("\r\n")
      )
    );
  });
}

// assemble actual production static and browser factories
function productionApp(sources, dist, forbiddenEffects) {
  assert.equal(express.static, serveStatic);
  let phase = "composition";
  const trace = [];
  // permit only browser template construction
  function fixtureReadFile(file, encoding) {
    // reject options-time GET file effects
    if (phase !== "composition") {
      forbiddenEffects.push(`read:${path.basename(file)}`);
      assert.fail("OPTIONS invoked a GET file effect");
    }
    assert.equal(path.resolve(file), path.join(dist, "index.html"));
    return readFileSync(file, encoding);
  }
  // reject dynamic service and model imports
  function fixtureRequire(name) {
    forbiddenEffects.push(`require:${name}`);
    assert.fail(`OPTIONS invoked a GET dependency: ${name}`);
  }
  const browser = loadSelected(
    sources.browser,
    [
      "SSR_DOCUMENT_RESPONSE_TIMEOUT_MS",
      "createBrowserRateLimiter",
      "createBrowserRouter",
    ],
    {
      MINUTE,
      Router: express.Router,
      path,
      rateLimit,
      readFileSync: fixtureReadFile,
      require: fixtureRequire,
    }
  );
  const staticModule = loadSelected(
    sources.static,
    [
      "ANDROID_APP_LINK_CERT_FINGERPRINTS",
      "IMMUTABLE_ASSET_CACHE_CONTROL",
      "readPolicyFile",
      "createStaticPolicyRateLimiter",
      "createStaticPolicyRouter",
      "createStaticRouter",
    ],
    {
      MINUTE,
      Router: express.Router,
      browserRouter() {
        forbiddenEffects.push("browserRouter-singleton");
        assert.fail("unexpected prebuilt browser router");
      },
      clientDist: dist,
      compression,
      createBrowserRateLimiter: browser.loaded.createBrowserRateLimiter,
      // append a pass-only child traversal marker
      createBrowserRouter(...arguments_) {
        const router = browser.loaded.createBrowserRouter(...arguments_);
        // record child completion without adding methods
        router.use((_request, _response, next) => {
          trace.push("browser-tail");
          next();
        });
        return router;
      },
      existsSync,
      express,
      filterLeaderboardLlms() {
        forbiddenEffects.push("filterLeaderboardLlms");
        assert.fail("OPTIONS invoked a GET policy effect");
      },
      path,
      rateLimit,
      readFileSync: fixtureReadFile,
      require: fixtureRequire,
    }
  );
  const app = express();
  app.disable("x-powered-by");
  app.set("etag", "strong");
  app.set("trust proxy", "loopback");
  const staticRouter = staticModule.loaded.createStaticRouter(dist, {
    browserDependencies: {
      documentRuntime() {
        forbiddenEffects.push("documentRuntime");
        assert.fail("OPTIONS invoked SSR");
      },
    },
  });
  phase = "request";
  const passed = { value: false };
  app.use("/", staticRouter);
  app.use((_request, response) => {
    passed.value = true;
    response.status(599).end();
  });
  return {
    app,
    astSelections: {
      browser: browser.selectedSha256,
      static: staticModule.selectedSha256,
    },
    passed,
    trace,
  };
}

// name the physical request used for one canonical row
function probePath(row) {
  // use canonical paths already representing physical requests
  if (!row.path.startsWith("/{*")) {
    return row.path;
  }
  // distinguish an actual asset from browser fallback
  if (row.surface === "static-assets") {
    return "/assets/app.js";
  }
  return "/not-a-canonical-page";
}

// classify one observed canonical row without adoption
function observedRow(row, response) {
  let outcomeCategory = "automatic-options";
  let owner = "createStaticRouter/createBrowserRouter";
  // policy routers terminate before browser quota
  if (row.surface === "static-policy") {
    outcomeCategory = "static-policy-automatic-options";
    owner = "createStaticPolicyRouter";
    // preserve the earlier outer index registration
  } else if (row.id === "http.static.get.index-html") {
    outcomeCategory = "shared-index-options-after-browser-traversal";
    owner = "createStaticRouter/createBrowserRouter automatic OPTIONS";
    // retain the shadowed browser GET registration
  } else if (row.id === "http.browser.get.index-html.shadowed") {
    outcomeCategory = "shadowed-browser-index-same-physical-options";
    // identify asset OPTIONS fallthrough
  } else if (row.surface === "static-assets") {
    outcomeCategory = "static-asset-options-falls-through-to-browser";
    owner = "express.static/createBrowserRouter";
  } else if (row.surface === "browser") {
    outcomeCategory = "browser-fallback-automatic-options";
    owner = "createBrowserRouter";
  }
  return {
    allow: response.allow,
    bodyBytes: response.bodyBytes,
    canonicalId: row.id,
    canonicalPath: row.path,
    candidateOnly: true,
    contentType: response.contentType,
    ended: response.ended,
    method: "OPTIONS",
    outcomeCategory,
    owner,
    ownerEvidence:
      response.trace.length === 0
        ? "browser child not reached"
        : "browser child tail reached before response",
    passedToNext: response.passedToNext,
    path: probePath(row),
    status: response.status,
    surface: row.surface,
  };
}

// observe physical rows and retain logical SSR uncertainty
async function observeRows(rows, fixture, forbiddenEffects) {
  const responses = new Map();
  const physicalPaths = [
    ...new Set(
      rows
        .filter((row) => row.surface !== "browser-ssr-authority")
        .map(probePath)
    ),
  ].sort();
  // run ordinary options sequentially against one production router
  for (const target of physicalPaths) {
    fixture.passed.value = false;
    fixture.trace.length = 0;
    const response = await exchange(fixture.app, target, fixture.passed);
    responses.set(target, { ...response, trace: [...fixture.trace] });
    assert.deepEqual(forbiddenEffects, [], target);
  }
  return rows
    .map((row) => {
      // never invent paths from logical SSR metadata
      if (row.surface === "browser-ssr-authority") {
        return {
          allow: null,
          bodyBytes: null,
          canonicalId: row.id,
          canonicalPath: row.path,
          candidateOnly: true,
          contentType: null,
          ended: null,
          method: "OPTIONS",
          outcomeCategory: "logical-metadata-no-independent-route",
          owner: "browser SSR authority metadata",
          ownerEvidence:
            "canonical metadata row has no physical request target",
          passedToNext: null,
          path: row.path,
          status: null,
          surface: row.surface,
          unresolvedGate:
            "no physical request path exists for the logical manifest row",
        };
      }
      return observedRow(row, responses.get(probePath(row)));
    })
    .sort((left, right) => left.canonicalId.localeCompare(right.canonicalId));
}

// emit one candidate-only source-bound inventory
async function main() {
  const { dist: requestedDist } = parseArguments(process.argv.slice(2));
  const { dist, ownsDist } = prepareDist(requestedDist);
  try {
    const originalNow = Date.now;
    Date.now = () => FIXED_NOW_MS;
    const inventoryBytes = inputBytes(INVENTORY);
    const inventory = JSON.parse(inventoryBytes);
    assert.equal(inventory.formatVersion, "ferry-fyi-backend-operations-v5");
    const rows = canonicalRows(inventory);
    const sources = {
      browser: inputBytes(BROWSER_SOURCE).toString("utf8"),
      static: inputBytes(STATIC_SOURCE).toString("utf8"),
    };
    const forbiddenEffects = [];
    const fixture = productionApp(sources, dist, forbiddenEffects);
    const observed = await observeRows(rows, fixture, forbiddenEffects);
    Date.now = originalNow;
    assert.equal(observed.length, 11);
    assert.equal(observed.filter((row) => row.status === 200).length, 10);
    assert.equal(observed.filter((row) => row.status === null).length, 1);
    // require exact automatic options bytes for physical rows
    for (const row of observed.filter(
      (candidate) => candidate.status !== null
    )) {
      assert.equal(row.allow, "GET, HEAD", row.canonicalId);
      assert.equal(row.contentType, "text/plain", row.canonicalId);
      assert.equal(row.bodyBytes, 9, row.canonicalId);
      assert.equal(row.ended, true, row.canonicalId);
      assert.equal(row.passedToNext, false, row.canonicalId);
    }
    const dependencies = dependencyPins();
    const sourcePins = Object.fromEntries(
      [
        [BROWSER_SOURCE, hash(Buffer.from(sources.browser))],
        [INVENTORY, hash(inventoryBytes)],
        [STATIC_SOURCE, hash(Buffer.from(sources.static))],
      ].sort(([left], [right]) => left.localeCompare(right))
    );
    const fixtureFiles = Object.fromEntries(
      Object.entries(FIXTURE_FILES)
        .map(([name, content]) => [name, hash(Buffer.from(content))])
        .sort(([left], [right]) => left.localeCompare(right))
    );
    const output = {
      astSelections: fixture.astSelections,
      candidateKind: "production-static-browser-options",
      candidateOnly: true,
      canonicalMutation: false,
      dependencyPins: dependencies.pins,
      fixtureFiles,
      inspectedFiles: dependencies.inspectedFiles,
      nondeterministicHeadersOmitted: ["date", "ratelimit", "ratelimit-policy"],
      observations: observed,
      p2Complete: false,
      rows: observed,
      runtimeAuthority: false,
      schema: "ferry-p2-candidate-static-browser-options-v1",
      scope:
        "actual extracted createStaticRouter/createStaticPolicyRouter/createBrowserRouter production composition",
      sourcePins,
      unresolvedGates: [
        {
          canonicalId: "http.browser.get.ssr-logical-routes",
          reason:
            "logical SSR authority metadata has no independent physical route",
          resolvedByInference: false,
        },
      ],
    };
    assert.deepEqual(forbiddenEffects, []);
    process.stdout.write(`${JSON.stringify(output, null, 2)}\n`);
  } finally {
    // retire only the internally allocated tmpfs fixture
    if (ownsDist) {
      rmSync(dist, { force: true, recursive: true });
    }
  }
}

// fail closed without partial stdout
main().catch((error) => {
  process.stderr.write(`${error.stack}\n`);
  process.exitCode = 1;
});
