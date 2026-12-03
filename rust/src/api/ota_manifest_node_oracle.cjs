"use strict";

const assert = require("node:assert/strict");
const { Buffer } = require("node:buffer");
const { readFileSync } = require("node:fs");
const path = require("node:path");
const process = require("node:process");
const { compileFunction } = require("node:vm");

const express = require("express");
const request = require("supertest");
const ts = require("typescript");

const HERE = path.dirname(require.resolve("./ota_manifest_node_oracle.cjs"));
const REPOSITORY_ROOT = path.resolve(HERE, "../../..");
const CHECKSUM = "a".repeat(64);

let activeCase;
let trace = [];

// transpile one exact TypeScript module with explicit inert dependencies
function loadTypeScript(relativePath, dependencies) {
  const filename = path.join(REPOSITORY_ROOT, relativePath);
  const result = ts.transpileModule(readFileSync(filename, "utf8"), {
    compilerOptions: {
      esModuleInterop: true,
      module: ts.ModuleKind.CommonJS,
      target: ts.ScriptTarget.ES2022,
    },
    fileName: filename,
    reportDiagnostics: true,
  });
  // reject syntax errors in current source
  if (result.diagnostics?.length) {
    throw new Error(
      result.diagnostics
        .map((diagnostic) =>
          ts.flattenDiagnosticMessageText(diagnostic.messageText, "\n")
        )
        .join("\n")
    );
  }
  const module = { exports: {} };
  const exports = module.exports;
  // admit only reviewed module dependencies
  function load(specifier) {
    // reject an unreviewed runtime dependency
    if (!Object.hasOwn(dependencies, specifier)) {
      throw new Error(`unreviewed OTA oracle dependency: ${specifier}`);
    }
    return dependencies[specifier];
  }
  compileFunction(
    result.outputText,
    ["exports", "require", "module", "__filename", "__dirname"],
    { filename }
  )(exports, load, module, filename, path.dirname(filename));
  return module.exports;
}

// build one immutable release fixture
function release(channel, version, checksum = CHECKSUM) {
  return {
    channel,
    checksum,
    url: `https://updates.example.invalid/ferry-${version}.zip`,
    version,
  };
}

// return the selected raw release index fixture
function releaseIndex(name) {
  // return one production release
  if (name === "prod-2") return { releases: [release("production", "2.0.0")] };
  // return one staging release
  if (name === "staging-2") return { releases: [release("staging", "2.0.0")] };
  // return one native-prefix OTA release
  if (name === "native-3.6") {
    return { releases: [release("production", "3.6.788")] };
  }
  // return one stable release
  if (name === "stable-1")
    return { releases: [release("production", "1.0.0")] };
  // return one newer prerelease
  if (name === "prerelease-2") {
    return { releases: [release("production", "1.0.0-rc.2")] };
  }
  // return a build-only version difference
  if (name === "build-only") {
    return { releases: [release("production", "1.0.0+new")] };
  }
  // return one invalid checksum record
  if (name === "invalid-checksum") {
    return { releases: [release("production", "2.0.0", "bad")] };
  }
  // return duplicate channel records
  if (name === "duplicate") {
    return {
      releases: [
        release("production", "2.0.0"),
        release("production", "3.0.0"),
      ],
    };
  }
  throw new Error(`unknown OTA index fixture: ${name}`);
}

class GetObjectCommand {
  // retain the exact S3 request input
  constructor(input) {
    this.input = input;
  }
}

class S3Client {
  // return one inert indexed release body
  async send(command) {
    trace.push("load");
    assert.deepEqual(command.input, {
      Bucket: `fixture-${activeCase.name}`,
      Key: "releases.json",
    });
    // expose one private upstream failure
    if (activeCase.index === "error") {
      throw new Error("private S3 detail");
    }
    return {
      Body: {
        async transformToString() {
          return JSON.stringify(releaseIndex(activeCase.index));
        },
      },
    };
  }
}

const otaContract = loadTypeScript("shared/contracts/ota.ts", {});
const sharedOta = loadTypeScript("shared/lib/ota.ts", {
  "../contracts/ota": otaContract,
});
const otaService = loadTypeScript("server/lib/ota.ts", {
  "@aws-sdk/client-s3": { GetObjectCommand, S3Client },
  "shared/contracts/ota": otaContract,
  "shared/lib/ota": sharedOta,
});
const otaController = loadTypeScript("server/controllers/api/ota.ts", {
  "~/lib/ota": otaService,
  express,
});
const { httpCachePolicy } = loadTypeScript("server/lib/httpCachePolicy.ts", {});

// build only the top-level OTA route outside WSF wrapping
function createApp() {
  const app = express();
  app.set("etag", "strong");
  app.use(express.json());
  app.use(httpCachePolicy);
  app.use("/api/ota", otaController.otaRouter);
  return app;
}

// parse the cross-language fixture without widening its schema
function readCases() {
  const lines = readFileSync(path.join(HERE, "ota_manifest_cases.tsv"), "utf8")
    .trimEnd()
    .split("\n");
  const header = lines.shift();
  assert.equal(
    header,
    "case\tinput\trequest_channel\tenv_channel\tcurrent\tindex\tstatus\ttrace\texpected"
  );
  // bind every declared fixture column
  return lines.map((line) => {
    const fields = line.split("\t");
    assert.equal(fields.length, 9);
    const [
      name,
      input,
      requestChannel,
      envChannel,
      current,
      index,
      status,
      expectedTrace,
      expected,
    ] = fields;
    return {
      current,
      envChannel,
      expected,
      expectedTrace,
      index,
      input,
      name,
      requestChannel,
      status: Number(status),
    };
  });
}

// build one updater request fixture
function requestBody(scenario) {
  const body = {
    app_id: "fyi.ferry",
    device_id: "device-id",
    is_emulator: false,
    is_prod: true,
    platform: scenario.input === "ios" ? "ios" : "android",
    plugin_version: "8.50.2",
    version_build: "200",
    version_code: "200",
    version_name: scenario.current,
    version_os: "14",
  };
  // remove one required field for invalid input
  if (scenario.input === "invalid") delete body.app_id;
  // preserve an explicit request channel
  if (scenario.requestChannel !== "-") {
    body.defaultChannel = scenario.requestChannel;
  }
  return body;
}

// return the fixed public no-update protocol body
function noUpdate() {
  return {
    error: "no_new_version_available",
    kind: "up_to_date",
    message: "No new version available",
  };
}

// return the exact selected release body
function expectedBody(scenario) {
  // preserve compatibility failures as successful no-update bodies
  if (scenario.expected === "no_update") return noUpdate();
  const channel = scenario.envChannel === "staging" ? "staging" : "production";
  return release(channel, scenario.expected);
}

// compare the actual service/controller closure with every fixture row
async function main() {
  const app = createApp();
  const cases = readCases();
  // execute one isolated top-level manifest request per case
  for (const scenario of cases) {
    activeCase = scenario;
    trace = [];
    delete process.env.OTA_DEFAULT_CHANNEL;
    delete process.env.OTA_RELEASES_URL;
    process.env.OTA_RELEASES_BUCKET = `fixture-${scenario.name}`;
    // install only one valid configured fallback
    if (scenario.envChannel !== "-") {
      process.env.OTA_DEFAULT_CHANNEL = scenario.envChannel;
    }
    const response = await request(app)
      .post("/api/ota/manifest")
      .send(requestBody(scenario))
      .expect(scenario.status);
    const body = expectedBody(scenario);
    assert.deepEqual(response.body, body, scenario.name);
    assert.equal(
      response.headers["content-type"],
      "application/json; charset=utf-8",
      scenario.name
    );
    assert.equal(response.headers["cache-control"], undefined, scenario.name);
    assert.equal(
      response.headers["cdn-cache-control"],
      undefined,
      scenario.name
    );
    assert.equal(
      response.headers["surrogate-control"],
      undefined,
      scenario.name
    );
    assert.equal(response.headers["x-robots-tag"], undefined, scenario.name);
    assert.equal(
      response.headers["content-length"],
      String(Buffer.byteLength(JSON.stringify(body))),
      scenario.name
    );
    assert.equal(trace.join(",") || "-", scenario.expectedTrace, scenario.name);
  }
  delete process.env.OTA_DEFAULT_CHANNEL;
  delete process.env.OTA_RELEASES_BUCKET;
  process.stdout.write(`node ota-manifest parity: ${cases.length} cases\n`);
}

// surface the exact oracle failure
main().catch((error) => {
  process.stderr.write(`${error.stack}\n`);
  process.exitCode = 1;
});
