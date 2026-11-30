"use strict";

const assert = require("node:assert/strict");
const { readFileSync } = require("node:fs");
const path = require("node:path");
const { compileFunction } = require("node:vm");

const express = require("express");
const ts = require("typescript");

const HERE = path.dirname(
  require.resolve("./ota_manifest_route_node_fixture.cjs")
);
const ROOT = path.resolve(HERE, "../../..");
const CHECKSUM = "a".repeat(64);

let activeCase;
let registeredHandler;
let trace;

// capture the one actual controller registration without opening a listener
function Router() {
  return {
    post(route, handler) {
      assert.equal(route, "/manifest");
      registeredHandler = handler;
    },
  };
}

// transpile one exact source module with a closed dependency map
function loadTypeScript(relativePath, dependencies) {
  const filename = path.join(ROOT, relativePath);
  const compiled = ts.transpileModule(readFileSync(filename, "utf8"), {
    compilerOptions: {
      esModuleInterop: true,
      module: ts.ModuleKind.CommonJS,
      target: ts.ScriptTarget.ES2022,
    },
    fileName: filename,
    reportDiagnostics: true,
  });
  assert.equal(compiled.diagnostics?.length ?? 0, 0);
  const module = { exports: {} };
  // fail when the reviewed source closure changes
  function load(specifier) {
    assert.ok(Object.hasOwn(dependencies, specifier), specifier);
    return dependencies[specifier];
  }
  compileFunction(
    compiled.outputText,
    ["exports", "require", "module", "__filename", "__dirname"],
    { filename }
  )(module.exports, load, module, filename, path.dirname(filename));
  return module.exports;
}

class GetObjectCommand {
  // retain the exact private gateway input
  constructor(input) {
    this.input = input;
  }
}

class S3Client {
  // return only inert release-index fixtures
  async send(command) {
    trace.push("load");
    assert.deepEqual(command.input, {
      Bucket: `fixture-${activeCase}`,
      Key: "releases.json",
    });
    // preserve one hidden upstream failure
    if (activeCase === "failure") {
      throw new Error("private fixture failure");
    }
    return {
      Body: {
        async transformToString() {
          return JSON.stringify({
            releases: [
              {
                channel: "production",
                checksum: CHECKSUM,
                url: "https://updates.example.invalid/ferry-2.0.0.zip",
                version: "2.0.0",
              },
            ],
          });
        },
      },
    };
  }
}

const otaContract = loadTypeScript("shared/contracts/ota.ts", {});
const sharedOta = loadTypeScript("shared/lib/ota.ts", {
  "../contracts/ota": otaContract,
});
const service = loadTypeScript("server/lib/ota.ts", {
  "@aws-sdk/client-s3": { GetObjectCommand, S3Client },
  "shared/contracts/ota": otaContract,
  "shared/lib/ota": sharedOta,
});
loadTypeScript("server/controllers/api/ota.ts", {
  "~/lib/ota": service,
  express: { Router },
});
const { httpCachePolicy } = loadTypeScript("server/lib/httpCachePolicy.ts", {});
const app = express();
app.set("etag", "strong");

// construct one complete decoded request body
function requestBody(version) {
  return {
    app_id: "fyi.ferry",
    device_id: "device-id",
    is_emulator: false,
    is_prod: true,
    platform: "android",
    plugin_version: "8.50.2",
    version_build: "200",
    version_code: "200",
    version_name: version,
    version_os: "14",
    defaultChannel: "production",
  };
}

// execute the actual controller and Express sender without a bound socket
async function execute(name, body) {
  activeCase = name;
  trace = [];
  process.env.OTA_RELEASES_BUCKET = `fixture-${name}`;
  const request = Object.create(app.request);
  const response = Object.create(app.response);
  const headers = new Map();
  Object.assign(request, {
    app,
    body,
    connection: { encrypted: true, remoteAddress: "127.0.0.1" },
    headers: { host: "ferry.invalid" },
    method: "POST",
    originalUrl: "/api/ota/manifest",
    res: response,
    socket: { encrypted: true, remoteAddress: "127.0.0.1" },
    url: "/api/ota/manifest",
  });
  Object.defineProperty(response, "writableEnded", {
    value: false,
    writable: true,
  });
  Object.assign(response, {
    app,
    req: request,
    statusCode: 200,
    getHeader(key) {
      return headers.get(key.toLowerCase());
    },
    setHeader(key, value) {
      headers.set(key.toLowerCase(), value);
    },
    removeHeader(key) {
      headers.delete(key.toLowerCase());
    },
    end(chunk, encoding) {
      assert.equal(this.writableEnded, false);
      this.writableEnded = true;
      this.wire = Buffer.from(chunk === undefined ? "" : chunk, encoding);
    },
  });
  httpCachePolicy(request, response, () => undefined);
  await registeredHandler(request, response);
  assert.equal(response.writableEnded, true);
  return response;
}

// print stable byte-level evidence for the cross-language checker
function row(name, response) {
  return [
    name,
    response.statusCode,
    ...[
      "content-length",
      "etag",
      "cache-control",
      "cdn-cache-control",
      "surrogate-control",
      "content-type",
      "x-robots-tag",
    ].map((key) => response.getHeader(key) ?? "-"),
    response.wire.toString("hex"),
    trace.join(",") || "-",
  ].join("\t");
}

// compare available, current, invalid, and provider-failure branches
async function main() {
  const cases = [
    ["available", requestBody("1.0.0")],
    ["current", requestBody("2.0.0")],
    ["invalid", {}],
    ["failure", requestBody("1.0.0")],
  ];
  // preserve declared fixture order
  for (const [name, body] of cases) {
    console.log(row(name, await execute(name, body)));
  }
  delete process.env.OTA_RELEASES_BUCKET;
}

main().catch((error) => {
  console.error(error);
  process.exitCode = 1;
});
