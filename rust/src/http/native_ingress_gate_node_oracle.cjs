"use strict";

const assert = require("node:assert/strict");
const { readFileSync } = require("node:fs");
const process = require("node:process");
const { compileFunction } = require("node:vm");
const express = require("express");
const ts = require("typescript");

const MOUNT = "/api/leaderboards/native";

// load only the actual route module and explicitly bound inert imports
function loadSource(filename, bindings) {
  const source = ts.transpileModule(readFileSync(filename, "utf8"), {
    fileName: filename,
    compilerOptions: {
      esModuleInterop: true,
      module: ts.ModuleKind.CommonJS,
      target: ts.ScriptTarget.ES2022,
    },
  }).outputText;
  const exports = {};
  // do not let the fixture import server startup, pg or provider code
  function load(name) {
    assert.ok(Object.hasOwn(bindings, name), name);
    return bindings[name];
  }
  compileFunction(source, ["exports", "require", "process"])(
    exports, load, Object.freeze({ env: Object.freeze({}) })
  );
  return exports;
}

// fail rather than accidentally performing work after the guard boundary
function unexpected() {
  throw new Error("native ingress fixture crossed a guarded effect boundary");
}

const contracts = loadSource("shared/contracts/leaderboards.ts", {});
const fixtureExpress = {
  Router: express.Router,
  // retain all real route guards and stop when the selected parser would start
  json(options) {
    assert.deepEqual(options, {
      inflate: false,
      limit: contracts.AUTOMATIC_CHECKIN_MAX_BODY_BYTES,
      strict: true,
      type: "application/json",
    });
    return (_request, response) => response.json({ fixtureEndpoint: "candidate" });
  },
};

const { createAutomaticLeaderboardNativeRouter } = loadSource(
  "server/controllers/api/leaderboardAutomaticNative.ts",
  {
    express: fixtureExpress,
    sequelize: {},
    "shared/contracts/leaderboards": contracts,
    "shared/lib/leaderboardAutomaticContracts": {
      parseAutomaticCheckinCandidateV1: unexpected,
      parseAutomaticCheckinResponseV1: unexpected,
      parseAutomaticNativeConfigV1: unexpected,
      parseAutomaticNativePolicyStatusV1: unexpected,
    },
    "~/lib/db": { db: { query: unexpected } },
    "~/lib/httpApiPolicy": {
      // configuration/status/revoke are observed before real limiter/auth work
      createAutomaticNativeRateLimitMiddleware({ routeClass }) {
        return (request, response) => {
          assert.equal(routeClass, "ip-burst");
          const endpoint = request.path === "/enrollment" ? "revoke" : request.path.slice(1);
          response.json({ fixtureEndpoint: endpoint });
        };
      },
    },
    "~/services/leaderboardAutomaticCandidateReceipts": {
      createLeaderboardAutomaticCandidateHandler: unexpected,
    },
    "~/services/leaderboardAutomaticEnrollment": {},
    "~/services/leaderboardAutomaticNativeConfig": {},
    "~/services/leaderboardAutomaticTerminalProof": {
      // module startup installs a closure without evaluating a proof
      createLeaderboardAutomaticTerminalProofEvaluator: () => unexpected,
    },
  }
);

// interpret a missing fixture value without manufacturing a request header
function optional(value) {
  return value === "-" ? undefined : value;
}

// run one real nested Router with no listener, request bytes or service effects
async function observe(line) {
  const [
    label, method, target, protocol, host, enforceHttps, enforceOrigin, trustedOrigin,
    browserOrigin, encoding, media, length, expected
  ] = line.split("\t");
  const headers = {};
  // include only explicitly supplied request headers
  for (const [key, value] of [
    ["host", optional(host)],
    ["origin", optional(browserOrigin)],
    ["content-encoding", encoding === "MIXED" ? " \tIdEnTiTy \t" : optional(encoding)],
    ["content-type", media === "json" ? "application/json" : media === "text" ? "text/plain" : undefined],
    ["content-length", optional(length)],
  ]) {
    // let the actual middleware distinguish missing from supplied
    if (value !== undefined) headers[key] = value;
  }
  const app = express();
  app.disable("x-powered-by");
  app.use(MOUNT, createAutomaticLeaderboardNativeRouter({
    enforceHttps: enforceHttps === "1",
    enforceOrigin: enforceOrigin === "1",
    trustedOrigin: optional(trustedOrigin),
    authenticate: unexpected,
    getConfig: unexpected,
    getStatus: unexpected,
    handleCandidate: unexpected,
    revoke: unexpected,
  }));
  const request = Object.assign(Object.create(express.request), {
    method,
    url: target,
    headers,
    socket: { encrypted: protocol === "https" },
  });
  const output = new Map();
  const observed = await new Promise((resolve, reject) => {
    const response = Object.assign(Object.create(express.response), {
      statusCode: 200,
      req: request,
      // preserve Express's actual native header writes before every terminal result
      setHeader(key, value) { output.set(key.toLowerCase(), value); },
      getHeader(key) { return output.get(key.toLowerCase()); },
      json(body) {
        assert.equal(output.get("cache-control"), "no-store");
        assert.equal(output.get("cdn-cache-control"), "no-store");
        assert.equal(output.get("surrogate-control"), "no-store");
        assert.equal(output.get("x-robots-tag"), "noindex, noarchive");
        assert.match(output.get("content-type"), /^application\/json(?:;|$)/u);
        // a selected endpoint is observed before actual parsing or authorization
        if (body.fixtureEndpoint) {
          resolve(`endpoint:${body.fixtureEndpoint}`);
          return this;
        }
        assert.equal(body.schemaVersion, contracts.AUTOMATIC_CHECKIN_SCHEMA_VERSION);
        assert.equal(body.serverPolicyGeneration, null);
        // preserve the exact early failure shape and public code
        if (body.outcome) {
          assert.equal(body.credited, false);
          assert.equal(body.disposition, "final");
          resolve(`${this.statusCode}:candidate:${body.outcome}`);
        } else {
          resolve(`${this.statusCode}:native:${body.error}`);
        }
        return this;
      },
    });
    request.res = response;
    app.handle(request, response, (error) => {
      // only the sibling mount sentinel may fall through
      if (error) reject(error);
      else resolve("no-native");
    });
  });
  assert.equal(observed, expected, label);
  return `${label}\t${observed}\n`;
}

// execute the current native routing module on every shared synthetic case
async function main() {
  const cases = readFileSync("rust/src/http/native_ingress_gate_cases.tsv", "utf8")
    .trimEnd().split("\n");
  // execute serially without an active worker or shared route state
  for (const line of cases) {
    process.stdout.write(await observe(line));
  }
}

module.exports = { loadSource };

// keep the loader reusable without running the early-ingress matrix on import
if (require.main === module) {
  main().catch((error) => {
    process.stderr.write(`${error.stack}\n`);
    process.exitCode = 1;
  });
}
