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

const REPO_SOURCES = {
  camera: "server/controllers/api/cameraDetectionDebugger.ts",
  development: "server/development.ts",
  server: "server/server.ts",
  static: "server/controllers/static/index.ts",
};
const INVENTORY = "tests/fixtures/backend-operations/inventory.json";
const CONTRACT = "shared/contracts/backendOperations.ts";
const MANIFEST =
  "p2-82b4401fd3f6f950ad74850ed7925a15f5e51d65efe8475b6746d9497f608680";
const VITE_CANONICAL_ID = "http.development-boundary.all.vite";
const EXPECTED_ROWS = [
  ["http.static-policy.get.robots-txt", "/robots.txt", "static-policy"],
  ["http.static-policy.get.sitemap-xml", "/sitemap.xml", "static-policy"],
  ["http.static-policy.get.llms-txt", "/llms.txt", "static-policy"],
  ["http.static-policy.get.openapi-json", "/openapi.json", "static-policy"],
  [
    "http.static-policy.get.well-known-security-txt",
    "/.well-known/security.txt",
    "static-policy",
  ],
  [
    "http.static-policy.get.well-known-assetlinks-json",
    "/.well-known/assetlinks.json",
    "static-policy",
  ],
  [
    "http.development-camera-pages.get.dev-camera-detection",
    "/dev/camera-detection",
    "camera-debugger-page",
  ],
  [
    "http.development-camera-pages.get.dev-camera-detection-editor",
    "/dev/camera-detection/editor",
    "camera-debugger-page",
  ],
  [
    "http.development-camera-pages.get.dev-camera-detection-ai",
    "/dev/camera-detection/ai",
    "camera-debugger-page",
  ],
  [
    "http.development-camera-pages.get.dev-camera-detection-benchmarks",
    "/dev/camera-detection/benchmarks",
    "camera-debugger-page",
  ],
  [
    "http.development-camera-pages.get.dev-camera-detection-capture",
    "/dev/camera-detection/capture",
    "camera-debugger-page",
  ],
];
const PINS = {
  "dependency:express/application.js": [
    require.resolve("express/lib/application"),
    "6d7e08355025786982d17042fc0355b6a5e9339545dc27e2782b3aaa28a7bc04",
  ],
  "dependency:express/express.js": [
    require.resolve("express/lib/express"),
    "4f35e8273a5e78c35e778d14e4a8c80a81ca3e1fc8047dc87d2077b860404572",
  ],
  "dependency:express/index.js": [
    require.resolve("express"),
    "4d2f5afc192178c5b0dc418d2da5826d52a8b6998771b011aede7fdba9118140",
  ],
  "dependency:express/request.js": [
    require.resolve("express/lib/request"),
    "a9fda39c4472aeaa4d696f4324f58cc1d036f84ed04145d6d56a12a59578e751",
  ],
  "dependency:express/response.js": [
    require.resolve("express/lib/response"),
    "efe24afe2978d0bf2ad52d5b163a7af0d25d965e5dfc75979c4fcc883c60a510",
  ],
  "dependency:router/index.js": [
    require.resolve("router"),
    "fcc39d49329e5701e3fbd195060834398434b8e136a59949a654f6f402f6e31b",
  ],
  "dependency:router/layer.js": [
    require.resolve("router/lib/layer"),
    "569771db2d3ade3d695ae9259063e8b685ed734e78c2e0ff7648e0a6bf436119",
  ],
  "dependency:router/route.js": [
    require.resolve("router/lib/route"),
    "77e83b1ceca13bdbdaf42b79d90527489c46249db2ad4226e328352dfe68f83d",
  ],
  "dependency:typescript": [
    require.resolve("typescript"),
    "569177652966bd528c319171c7dd22860dbf72bde116cbc4f644f1d02bb12e39",
  ],
  "runtime:node": [
    process.execPath,
    "b2959781cc5a74c357ffa02367efa8a0330cbb1c9cb347732fdfaaaca381cbcd",
  ],
  [INVENTORY]: [
    path.join(__dirname, "inventory.json"),
    "ca1d16a2c473f6316240face62cde823f4b79d596ef309138217191342395f58",
  ],
  [CONTRACT]: [
    path.join(__dirname, "backendOperations.ts"),
    "132a4ac6e10a581e74f182dfde564ebb98a528b744ed4ae056e983a84d3cf591",
  ],
  [REPO_SOURCES.camera]: [
    null,
    "83ae40846c5bb4843585bbd93c49b438ceaa43bb4579140db338886f185670fd",
  ],
  [REPO_SOURCES.development]: [
    null,
    "896824d9af005f6004bf006030a21e914b2ba4bd6c396dd99c3fe7be1b15de0b",
  ],
  [REPO_SOURCES.server]: [
    null,
    "2a800de0e1b1c078f731d9422f7a8d0a427a358ab0273b239350914ee5d26ff7",
  ],
  [REPO_SOURCES.static]: [
    null,
    "c06e1aece7c4518cd0af50014c05302349a9634a8c19894daa2e6f4e18acf93e",
  ],
};
const FIXTURE_HOST = "fixture.invalid";

// reject listener and outbound socket use before fixture composition
function noNetwork() {
  assert.fail("development public inventory is memory-only");
}

net.Server.prototype.listen = noNetwork;
net.Socket.prototype.connect = noNetwork;

// hash one exact source or executable input
function hash(bytes) {
  return createHash("sha256").update(bytes).digest("hex");
}

// verify executed dependencies and selected source before evaluation
function loadPinnedInputs(sourceRoot) {
  const sourcePins = {};
  const sources = {};
  let contract;
  let inventory;
  // reject any source, compiler, framework, router, or runtime drift
  for (const [name, [configuredPath, expected]] of Object.entries(PINS)) {
    const inputPath = configuredPath ?? path.join(sourceRoot, name);
    const bytes = readFileSync(inputPath);
    assert.equal(hash(bytes), expected, name);
    sourcePins[name] = expected;
    // retain only selected repository text for AST extraction
    if (configuredPath === null) {
      const key = Object.entries(REPO_SOURCES).find(
        ([, value]) => value === name
      )[0];
      sources[key] = bytes.toString("utf8");
    } else if (name === INVENTORY) {
      inventory = JSON.parse(bytes);
    } else if (name === CONTRACT) {
      contract = bytes.toString("utf8");
    }
  }
  assert.equal(inventory.formatVersion, "ferry-fyi-backend-operations-v5");
  assert.equal(inventory.manifestVersion, MANIFEST);
  assert.equal(inventory.manifestVersion, `p2-${inventory.semanticHash}`);
  assert.ok(contract.includes(JSON.stringify(MANIFEST)));
  return { contract, inventory, sourcePins, sources };
}

// compile one selected typescript fragment with inert named bindings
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

// select one exact top-level variable declaration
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

// extract the real development public-router statements in source order
function developmentCompositionSource(source) {
  const parsed = ts.createSourceFile(
    REPO_SOURCES.development,
    source,
    ts.ScriptTarget.Latest,
    true
  );
  const declarations = parsed.statements
    .filter(ts.isVariableStatement)
    .flatMap((statement) => statement.declarationList.declarations)
    .filter(
      (declaration) => declaration.name.getText() === "startDevelopmentServer"
    );
  assert.equal(declarations.length, 1);
  const body = declarations[0].initializer.body;
  assert.ok(ts.isBlock(body));
  const statements = body.statements.filter((statement) => {
    const text = statement.getText();
    return (
      text.includes("publicRouter = Router()") ||
      text.startsWith("publicRouter.use(")
    );
  });
  assert.equal(statements.length, 3);
  const selected = statements.map((statement) => statement.getText());
  assert.match(selected[0], /const publicRouter = Router\(\)/u);
  assert.match(selected[1], /createStaticPolicyRouter\(clientDirectory/u);
  assert.match(
    selected[2],
    /"\/dev\/camera-detection"[\s\S]*createCameraDetectionDebuggerPageRouter\(\)/u
  );
  return `${selected.join("\n")}\nreturn { publicRouter };`;
}

// prove createApp places public routing before vite and static fallback
function assertApplicationMountOrder(source) {
  const statements = [
    "app.use(publicMiddleware);",
    "app.use(webMiddleware);",
    'app.use("/", staticHandler);',
  ];
  let offset = -1;
  // preserve actual application precedence
  for (const statement of statements) {
    const next = source.indexOf(statement);
    assert.ok(next > offset, statement);
    offset = next;
  }
}

// trace whether one actual nested router responds or passes downstream
function tracedRouter(owner, router, trace) {
  return (request, response, next) => {
    const marker = { passed: false };
    trace.push(`${owner}:enter`);
    const finish = () => {
      // only a router that did not pass can own the completed response
      if (!marker.passed) {
        trace.push(`${owner}:response`);
      }
    };
    response.once("finish", finish);
    router(request, response, (error) => {
      marker.passed = true;
      response.off("finish", finish);
      trace.push(`${owner}:pass`);
      next(error);
    });
  };
}

// load actual static policy declarations with an inert options-only limiter
function staticPolicyFactory(source, trace) {
  let limiterConfiguration;
  const selected = [
    variableSource(source, "createStaticPolicyRateLimiter"),
    variableSource(source, "createStaticPolicyRouter"),
    "return { createStaticPolicyRouter };",
  ].join("\n");
  const factory = load(selected, {
    MINUTE: 60_000,
    Router: express.Router,
    rateLimit(configuration) {
      limiterConfiguration = configuration;
      return () => assert.fail("OPTIONS invoked GET policy middleware");
    },
  });
  return (...args) => {
    const router = factory.createStaticPolicyRouter(...args);
    assert.deepEqual(limiterConfiguration, {
      identifier: "static-policy",
      legacyHeaders: false,
      limit: 600,
      standardHeaders: "draft-8",
      windowMs: 60_000,
    });
    return tracedRouter("static-policy", router, trace);
  };
}

// load the actual camera debugger GET factory without filesystem reads
function cameraPageFactory(source, trace) {
  const selected = [
    variableSource(source, "createCameraDetectionDebuggerPageRouter"),
    "return { createCameraDetectionDebuggerPageRouter };",
  ].join("\n");
  const factory = load(selected, {
    Router: express.Router,
    defaultDebuggerHtmlFile: "/synthetic/debugger.html",
    readFile() {
      assert.fail("OPTIONS read debugger HTML");
    },
  });
  return (...args) =>
    tracedRouter(
      "camera-debugger-page",
      factory.createCameraDetectionDebuggerPageRouter(...args),
      trace
    );
}

// compose only actual public statements before an explicit vite boundary
function composeFixture(sources, dist) {
  const trace = [];
  const composition = load(developmentCompositionSource(sources.development), {
    Router: express.Router,
    clientDirectory: dist,
    createCameraDetectionDebuggerPageRouter: cameraPageFactory(
      sources.camera,
      trace
    ),
    createStaticPolicyRouter: staticPolicyFactory(sources.static, trace),
    path,
  });
  const app = express();
  app.disable("x-powered-by");
  app.use(composition.publicRouter);
  // close memory transport without inventing a vite result
  app.use((request, response) => {
    trace.push(`vite-runtime-gate:${request.path}`);
    response.socket.destroy();
  });
  return {
    app,
    resetTrace() {
      trace.length = 0;
    },
    trace,
  };
}

// exchange one ordinary options request over an in-memory socket
function exchange(app, target, trace) {
  return new Promise((resolve, reject) => {
    const chunks = [];
    const server = http.createServer(app);
    const socket = new Duplex({
      read() {},
      write(chunk, _encoding, done) {
        chunks.push(Buffer.from(chunk));
        done();
      },
    });
    socket.remoteAddress = "127.0.0.1";
    socket.on("error", reject);
    socket.on("finish", () => socket.destroy());
    socket.on("close", () => {
      const wire = Buffer.concat(chunks).toString("utf8");
      const split = wire.indexOf("\r\n\r\n");
      // incomplete bytes are valid only at the explicit vite gate
      if (split < 0) {
        if (trace.some((entry) => entry.startsWith("vite-runtime-gate:"))) {
          resolve({ outcome: "explicit-unresolved-runtime-gate" });
          return;
        }
        reject(new Error("incomplete response outside vite gate"));
        return;
      }
      const [statusLine, ...headerLines] = wire.slice(0, split).split("\r\n");
      const headers = Object.fromEntries(
        headerLines.map((line) => {
          const index = line.indexOf(": ");
          assert.ok(index > 0);
          return [line.slice(0, index).toLowerCase(), line.slice(index + 2)];
        })
      );
      resolve({
        allow: headers.allow,
        body: wire.slice(split + 4),
        contentType: headers["content-type"],
        outcome: "observed-response",
        status: Number(statusLine.split(" ", 2)[1]),
      });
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

// retain only deterministic owner, response, and unresolved-gate evidence
async function observe(fixture, input) {
  fixture.resetTrace();
  const response = await exchange(fixture.app, input.path, fixture.trace);
  const observation = {
    id: input.id,
    canonicalId: input.canonicalId,
    path: input.path,
    method: "OPTIONS",
    owner: input.owner,
    ownerEvidence: input.ownerEvidence,
    mountStage: input.mountStage,
    outcome: response.outcome,
    outcomeCategory:
      response.outcome === "observed-response"
        ? "actual-source-router-automatic-options"
        : "explicit-unresolved-runtime-gate",
    trace: [...fixture.trace],
  };
  // include response facts only when extracted routing completed them
  if (response.outcome === "observed-response") {
    observation.status = response.status;
    observation.allow = response.allow;
    observation.contentType = response.contentType;
    observation.body = response.body;
    observation.bodyBytes = Buffer.byteLength(response.body);
    observation.ended = true;
    observation.passedToNext = false;
  } else {
    observation.gate = "vite.middlewares";
    observation.unresolvedGate =
      "actual Vite middleware is not executed by this candidate fixture";
    observation.passedToNext = true;
  }
  return observation;
}

// produce and self-check the bounded development public inventory
async function inventory(sourceRoot, dist) {
  const {
    inventory: canonical,
    sourcePins,
    sources,
  } = loadPinnedInputs(sourceRoot);
  assertApplicationMountOrder(sources.server);
  const fixture = composeFixture(sources, dist);
  const canonicalRows = new Map(
    canonical.httpOperations.map((row) => [row.id, row])
  );
  const cases = EXPECTED_ROWS.map(([canonicalId, routePath, owner]) => {
    const row = canonicalRows.get(canonicalId);
    assert.equal(row.path, routePath, canonicalId);
    assert.deepEqual(row.methods, ["GET", "HEAD"], canonicalId);
    return {
      id: `development-options:${canonicalId}`,
      canonicalId,
      path: routePath,
      owner:
        owner === "static-policy"
          ? "createStaticPolicyRouter"
          : "createCameraDetectionDebuggerPageRouter",
      ownerEvidence: row.source,
      mountStage:
        owner === "static-policy"
          ? "public:static-policy"
          : "public:camera-debugger-page",
    };
  });
  const viteRow = canonicalRows.get(VITE_CANONICAL_ID);
  assert.equal(viteRow.path, "/{*path}");
  assert.deepEqual(viteRow.methods, ["*"]);
  assert.equal(
    viteRow.source,
    "server/development.ts:startDevelopmentServer:createApp webMiddleware"
  );
  cases.push({
    id: "development-vite-options-unresolved",
    canonicalId: VITE_CANONICAL_ID,
    path: "/not-a-public-prefix",
    owner: "vite.middlewares",
    ownerEvidence: viteRow.source,
    mountStage: "web:development-vite",
  });
  const observations = [];
  // preserve deterministic case order
  for (const input of cases) {
    observations.push(await observe(fixture, input));
  }
  // all eleven real GET rows must supply automatic options evidence
  for (const row of observations.slice(0, EXPECTED_ROWS.length)) {
    assert.equal(row.outcome, "observed-response", row.id);
    assert.equal(row.status, 200, row.id);
    assert.equal(row.allow, "GET, HEAD", row.id);
    assert.equal(row.contentType, "text/plain", row.id);
    assert.equal(row.body, "GET, HEAD", row.id);
    assert.equal(row.bodyBytes, 9, row.id);
    assert.equal(row.ended, true, row.id);
    assert.equal(row.passedToNext, false, row.id);
  }
  const unresolved = observations.at(-1);
  assert.equal(unresolved.outcome, "explicit-unresolved-runtime-gate");
  assert.equal(unresolved.canonicalId, VITE_CANONICAL_ID);
  assert.equal(unresolved.gate, "vite.middlewares");
  assert.ok(!Object.hasOwn(unresolved, "status"));
  assert.ok(!Object.hasOwn(unresolved, "allow"));
  const rows = observations.map((observation) => {
    const row = observation.canonicalId
      ? canonicalRows.get(observation.canonicalId)
      : null;
    return {
      canonicalId: observation.canonicalId,
      path: row?.path ?? observation.path,
      probePath: observation.path,
      methods: row?.methods ?? null,
      surface: row?.surface ?? null,
      environment: row?.environment ?? "development-runtime-gate",
      source: row?.source ?? observation.ownerEvidence,
    };
  });
  return {
    schema: "ferry-p2-candidate-development-public-options-v1",
    candidateKind: "development-public-options-inventory",
    scope: "candidate-only-development-public-routing-before-vite",
    candidateOnly: true,
    canonicalMutation: false,
    runtimeAuthority: false,
    p2Complete: false,
    binding: {
      manifestVersion: canonical.manifestVersion,
      semanticHash: canonical.semanticHash,
      inventorySha256: sourcePins[INVENTORY],
      contractSha256: sourcePins[CONTRACT],
    },
    inspectedFiles: Object.values(REPO_SOURCES),
    sourcePins,
    rows,
    observations,
  };
}

// accept only the documented packet fixture invocation
async function main() {
  assert.equal(process.argv.length, 5);
  assert.equal(process.argv[2], "--emit-json");
  assert.equal(process.argv[3], "--dist");
  const sourceRoot = path.join(__dirname, "source");
  process.stdout.write(
    `${JSON.stringify(await inventory(sourceRoot, process.argv[4]))}\n`
  );
}

main().catch((error) => {
  process.stderr.write(`${error.stack ?? error.message}\n`);
  process.exitCode = 1;
});
