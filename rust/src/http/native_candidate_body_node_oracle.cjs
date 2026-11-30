"use strict";

/* global Buffer, __dirname, process */

const assert = require("node:assert/strict");
const fs = require("node:fs");
const path = require("node:path");
const { EventEmitter } = require("node:events");
const { Readable } = require("node:stream");
const { compileFunction } = require("node:vm");
const express = require("express");
const ts = require("typescript");
const contracts = require("../../../shared/contracts/leaderboards.ts");
const contractParsers = require("../../../shared/lib/leaderboardAutomaticContracts.ts");

const root = path.resolve(__dirname, "../../..");
const mount = "/api/leaderboards/native";

// compile the current route module against explicitly inert imports
function loadSource(filename, bindings) {
  const source = ts.transpileModule(fs.readFileSync(filename, "utf8"), {
    fileName: filename,
    compilerOptions: {
      esModuleInterop: true,
      module: ts.ModuleKind.CommonJS,
      target: ts.ScriptTarget.ES2022,
    },
  }).outputText;
  const exports = {};
  const load = (name) => {
    assert.ok(Object.hasOwn(bindings, name), name);
    return bindings[name];
  };
  compileFunction(source, ["exports", "require", "process"])(
    exports,
    load,
    Object.freeze({ env: Object.freeze({}) })
  );
  return exports;
}

// fail if parsing reaches authentication, quotas, storage or application work
function unexpected() {
  throw new Error("native body oracle crossed the parser boundary");
}

// validate the installed parser options while retaining its real implementation
const fixtureExpress = {
  Router: express.Router,
  json(options) {
    assert.deepEqual(options, {
      inflate: false,
      limit: contracts.AUTOMATIC_CHECKIN_MAX_BODY_BYTES,
      strict: true,
      type: "application/json",
    });
    return express.json(options);
  },
};

const routeModule = loadSource(
  path.join(root, "server/controllers/api/leaderboardAutomaticNative.ts"),
  {
    express: fixtureExpress,
    sequelize: { QueryTypes: { SELECT: "SELECT" } },
    "shared/contracts/leaderboards": contracts,
    "shared/lib/leaderboardAutomaticContracts": contractParsers,
    "~/lib/db": { db: { query: unexpected } },
    "~/lib/httpApiPolicy": {
      createAutomaticNativeRateLimitMiddleware() {
        return unexpected;
      },
    },
    "~/services/leaderboardAutomaticCandidateReceipts": {
      AUTOMATIC_RECEIPT_FUTURE_TOLERANCE_MS: 60_000,
      createLeaderboardAutomaticCandidateHandler: unexpected,
    },
    "~/services/leaderboardAutomaticEnrollment": {
      authenticateAutomaticEnrollmentBearer: unexpected,
      automaticEnrollmentNativeUrls: unexpected,
      getAuthenticatedAutomaticEnrollmentConfigPolicy: unexpected,
      getAuthenticatedAutomaticEnrollmentStatus: unexpected,
      nativeRevokeAutomaticEnrollment: unexpected,
    },
    "~/services/leaderboardAutomaticNativeConfig": {
      loadCurrentAutomaticTerminalConfig: unexpected,
    },
    "~/services/leaderboardAutomaticTerminalProof": {
      AUTOMATIC_TERMINAL_MAX_LOCATION_ACCURACY_MILLIMETERS: 100_000,
      createLeaderboardAutomaticTerminalProofEvaluator: () => unexpected,
    },
  }
);

// mount only the selected native parser with inert downstream dependencies
function application() {
  const app = express();
  app.disable("x-powered-by");
  app.set("etag", "strong");
  app.use(
    mount,
    routeModule.createAutomaticLeaderboardNativeRouter({
      authenticate: unexpected,
      enforceHttps: false,
      enforceOrigin: false,
      getConfig: unexpected,
      getStatus: unexpected,
      handleCandidate: unexpected,
      revoke: unexpected,
    })
  );
  return app;
}

// execute one in-memory request without constructing a listener or real socket
function observe(app, fixture) {
  return new Promise((resolve, reject) => {
    const request = Readable.from([fixture.body]);
    Object.setPrototypeOf(request, express.request);
    const socket = Object.assign(new EventEmitter(), {
      encrypted: true,
      remoteAddress: "127.0.0.1",
      destroy() {},
    });
    const headers = {
      host: "ferry.fyi",
      ...(fixture.media ? { "content-type": fixture.media } : {}),
      ...(fixture.length !== undefined
        ? { "content-length": String(fixture.length) }
        : {}),
      ...(fixture.chunked ? { "transfer-encoding": "chunked" } : {}),
    };
    Object.assign(request, {
      app,
      connection: socket,
      headers,
      method: "POST",
      originalUrl: `${mount}/candidates`,
      socket,
      url: `${mount}/candidates`,
    });
    const output = new Map();
    const response = Object.assign(Object.create(express.response), {
      app,
      req: request,
      statusCode: 200,
      getHeader(name) {
        return output.get(name.toLowerCase());
      },
      getHeaders() {
        return Object.fromEntries(output);
      },
      removeHeader(name) {
        output.delete(name.toLowerCase());
      },
      setHeader(name, value) {
        output.set(name.toLowerCase(), String(value));
      },
      end(value, encoding) {
        resolve({
          body:
            value === undefined ? "-" : Buffer.from(value, encoding).toString(),
          headers: output,
          id: fixture.id,
          status: this.statusCode,
        });
      },
    });
    request.res = response;
    app.handle(request, response, reject);
  });
}

// emit exact public response fields for the Rust body-parser comparison
function row(observation) {
  const field = (name) => observation.headers.get(name) ?? "-";
  return [
    observation.id,
    observation.status,
    observation.body,
    field("cache-control"),
    field("cdn-cache-control"),
    field("surrogate-control"),
    field("x-robots-tag"),
    field("content-type"),
    field("content-length"),
    field("etag"),
  ].join("\t");
}

async function main() {
  const app = application();
  const fixtures = [
    {
      body: Buffer.alloc(0),
      id: "declared-zero-json",
      length: 0,
      media: "application/json",
    },
    {
      body: Buffer.alloc(0),
      id: "absent-media-body",
    },
    {
      body: Buffer.from("{}"),
      id: "unsupported-charset",
      length: 2,
      media: "application/json; charset=us-ascii",
    },
    {
      body: Buffer.from("{}", "utf16le"),
      id: "utf16le-empty-object",
      length: 4,
      media: "application/json; charset=utf-16le",
    },
    {
      body: Buffer.from('{"incomplete":'),
      id: "malformed-strict-json",
      length: 14,
      media: "application/json",
    },
    {
      body: Buffer.from("{}".padEnd(4_097, " ")),
      chunked: true,
      id: "chunked-over-limit",
      media: "application/json",
    },
    {
      body: Buffer.from("{}"),
      id: "declared-over-limit",
      length: 4_097,
      media: "application/json",
    },
  ];
  for (const fixture of fixtures) {
    process.stdout.write(`${row(await observe(app, fixture))}\n`);
  }
}

main().catch((error) => {
  process.stderr.write(`${error.stack ?? error}\n`);
  process.exitCode = 1;
});
