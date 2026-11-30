"use strict";

const assert = require("node:assert/strict");
const fs = require("node:fs");
const path = require("node:path");
const { compileFunction } = require("node:vm");
const ts = require("typescript");

const root = path.resolve(__dirname, "../../..");

// read the actual current controller without importing the application runtime
function source(relative) {
  const filename = path.join(root, relative);
  return ts.createSourceFile(
    filename,
    fs.readFileSync(filename, "utf8"),
    ts.ScriptTarget.ES2022,
    true
  );
}

// extract one exact top-level variable declaration by name
function declaration(input, name) {
  const matches = input.statements.filter(
    (node) =>
      ts.isVariableStatement(node) &&
      node.declarationList.declarations.some(
        (item) => item.name.getText(input) === name
      )
  );
  assert.equal(matches.length, 1, name);
  return matches[0].getText(input);
}

// transpile only the selected controller closure against inert capabilities
function compile(text, bindings) {
  const result = ts.transpileModule(text, {
    compilerOptions: {
      module: ts.ModuleKind.CommonJS,
      target: ts.ScriptTarget.ES2022,
    },
    reportDiagnostics: true,
  });
  assert.equal(result.diagnostics?.length ?? 0, 0);
  const exports = {};
  compileFunction(result.outputText, ["exports", ...Object.keys(bindings)])(
    exports,
    ...Object.values(bindings)
  );
  return exports;
}

// observe one source scenario without opening a socket, database or provider
async function observe(scenario) {
  const trace = [];
  let deferred;
  const body = Buffer.from('{"event":{"id":"event-route"}}');
  const envelope = {
    appId: "app",
    appUserIds: ["00000000-0000-4000-8000-000000000007"],
    environment: "production",
    eventId: "event-route",
    eventTimestamp: new Date(123),
    eventType: "RENEWAL",
  };
  const response = {
    status(value) {
      trace.push(["status", value]);
      return this;
    },
    send(value) {
      trace.push(["send", value]);
      // response rejection remains inside the controller try/catch
      if (scenario === "ack-failure") throw Error("ack");
      return this;
    },
  };
  const request = {
    body: scenario === "invalid-body" ? {} : body,
    get(name) {
      return name === "authorization" ? "authorization" : "signature";
    },
  };
  const next = (error) => trace.push(["next", error.message]);
  const { handleWebhook } = compile(
    `${declaration(
      source("server/controllers/revenueCatWebhook.ts"),
      "handleWebhook"
    )}\nexports.handleWebhook = handleWebhook;`,
    {
      hashRevenueCatWebhookBody(value) {
        assert.equal(value, body);
        trace.push(["hash"]);
        return "a".repeat(64);
      },
      ingestRevenueCatWebhook: async (parsed, hash) => {
        assert.equal(parsed, envelope);
        assert.equal(hash, "a".repeat(64));
        trace.push(["ingest"]);
        // commit rejection prevents response publication and deferral
        if (scenario === "ingest-failure") throw Error("ingest");
        return { duplicate: true, eventId: "event-route" };
      },
      logger: {
        error(message, context) {
          trace.push(["log", message, context]);
        },
      },
      parseRevenueCatWebhook(value, environment) {
        assert.equal(value, body);
        assert.equal(environment, "production");
        trace.push(["parse"]);
        // scalar coercion failures escape the controller as generic async errors
        if (scenario === "parse-failure") throw Error("parse");
        return scenario === "invalid-event" ? null : envelope;
      },
      processRevenueCatWebhookEvent: async (eventId) => {
        assert.equal(eventId, "event-route");
        trace.push(["process"]);
        // source telemetry observes a rejected deferred promise
        if (scenario === "processor-failure") throw Error("processor");
      },
      setImmediate(callback) {
        trace.push(["immediate"]);
        deferred = callback;
      },
      verifyRevenueCatWebhook(input) {
        assert.equal(input.authorization, "authorization");
        assert.equal(input.body, body);
        assert.equal(input.environment, "production");
        assert.equal(input.signature, "signature");
        trace.push(["verify"]);
        // configuration rejection is forwarded while bad credentials are a 401
        if (scenario === "verify-failure") throw Error("verify");
        return scenario !== "invalid-signature";
      },
    }
  );
  await handleWebhook("production")(request, response, next);
  // invoke only work actually admitted by the source setImmediate boundary
  if (deferred) {
    deferred();
    await Promise.resolve();
    await Promise.resolve();
  }
  return trace;
}

// prove source stage ordering and all no-deferral branches used by the Rust bridge
async function main() {
  const success = await observe("success");
  assert.deepEqual(success, [
    ["verify"],
    ["parse"],
    ["hash"],
    ["ingest"],
    ["status", 200],
    ["send", { duplicate: true, received: true }],
    ["immediate"],
    ["process"],
  ]);
  const processor = await observe("processor-failure");
  assert.deepEqual(processor.slice(-2), [
    ["process"],
    [
      "log",
      "RevenueCat webhook reconciliation deferred",
      { environment: "production" },
    ],
  ]);
  assert.deepEqual(await observe("invalid-body"), [
    ["status", 400],
    ["send", { error: "invalid_body" }],
  ]);
  assert.deepEqual(await observe("invalid-signature"), [
    ["verify"],
    ["status", 401],
    ["send", { error: "invalid_webhook_signature" }],
  ]);
  assert.deepEqual(await observe("verify-failure"), [
    ["verify"],
    ["next", "verify"],
  ]);
  await assert.rejects(observe("parse-failure"), /parse/);
  assert.deepEqual(await observe("invalid-event"), [
    ["verify"],
    ["parse"],
    ["status", 400],
    ["send", { error: "invalid_webhook_event" }],
  ]);
  assert.deepEqual(await observe("ingest-failure"), [
    ["verify"],
    ["parse"],
    ["hash"],
    ["ingest"],
    ["next", "ingest"],
  ]);
  assert.deepEqual((await observe("ack-failure")).slice(-3), [
    ["status", 200],
    ["send", { duplicate: true, received: true }],
    ["next", "ack"],
  ]);
  console.log("Actual RevenueCat route bridge: 9 source cases");
}

main().catch((error) => {
  console.error(error);
  process.exitCode = 1;
});
