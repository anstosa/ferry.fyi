"use strict";

const assert = require("node:assert/strict");
const fs = require("node:fs");
const path = require("node:path");
const { compileFunction } = require("node:vm");
const ts = require("typescript");

const root = path.resolve(__dirname, "../../..");

// Parse one exact current source file without importing application startup code.
function parse(relative) {
  const filename = path.join(root, relative);
  return ts.createSourceFile(
    filename,
    fs.readFileSync(filename, "utf8"),
    ts.ScriptTarget.ES2022,
    true
  );
}

// Extract one actual top-level variable declaration by exact name.
function declaration(source, name) {
  const matches = source.statements.filter(
    (node) =>
      ts.isVariableStatement(node) &&
      node.declarationList.declarations.some(
        (item) => item.name.getText(source) === name
      )
  );
  assert.equal(matches.length, 1, name);
  return matches[0].getText(source);
}

// Compile only the actual parser and its direct pure helpers.
function actualParser(bindings) {
  const revenue = parse("server/lib/revenueCat.ts");
  const source = [
    declaration(parse("shared/lib/objects.ts"), "isObject"),
    declaration(revenue, "parseIdentifier"),
    declaration(revenue, "addAppUserId"),
    declaration(revenue, "parseRevenueCatWebhook"),
    "export {parseRevenueCatWebhook};",
  ].join("\n");
  const result = ts.transpileModule(source, {
    compilerOptions: {
      module: ts.ModuleKind.CommonJS,
      target: ts.ScriptTarget.ES2022,
    },
    reportDiagnostics: true,
  });
  assert.equal(result.diagnostics.length, 0);
  const exports = {};
  compileFunction(result.outputText, ["exports", ...Object.keys(bindings)])(
    exports,
    ...Object.values(bindings)
  );
  return exports.parseRevenueCatWebhook;
}

// Exercise source structure, coercion, TimeClip, UUID filtering and route binding.
function observe() {
  const trace = [];
  function SourceNumber(value) {
    const result = Number(value);
    trace.push(`number:${String(result)}`);
    return result;
  }
  SourceNumber.isFinite = Number.isFinite;
  SourceNumber.isNaN = Number.isNaN;
  class SourceDate extends Date {
    constructor(value) {
      trace.push(`date:${String(value)}`);
      super(value);
    }
  }
  const parseWebhook = actualParser({
    Date: SourceDate,
    Number: SourceNumber,
    String: (value) => {
      const result = String(value);
      trace.push(`string:${result.toLowerCase()}`);
      return result;
    },
  });
  const body = (event) => Buffer.from(JSON.stringify({ event }));
  assert.equal(parseWebhook(Buffer.from("{"), "production"), null);
  assert.equal(parseWebhook(Buffer.from("null"), "production"), null);
  assert.equal(parseWebhook(Buffer.from("[]"), "production"), null);
  assert.equal(parseWebhook(body(null), "production"), null);
  assert.deepEqual(trace, []);

  const a = "00000000-0000-4000-8000-00000000000A";
  const b = "00000000-0000-4000-B000-00000000000b";
  const complete = parseWebhook(
    body({
      id: "event",
      type: "TEST",
      event_timestamp_ms: 123.9,
      app_id: "app",
      environment: "PRODUCTION",
      app_user_id: b,
      original_app_user_id: a,
      aliases: [a, "00000000-0000-5000-8000-00000000000c", 1],
      transferred_from: [b],
      transferred_to: [a],
    }),
    "production"
  );
  assert.equal(complete.appId, "app");
  assert.deepEqual(complete.appUserIds, [a.toLowerCase(), b.toLowerCase()]);
  assert.equal(complete.environment, "production");
  assert.equal(complete.eventId, "event");
  assert.equal(complete.eventTimestamp.getTime(), 123);
  assert.equal(complete.eventType, "TEST");
  assert.deepEqual(trace.splice(0), [
    "number:123.9",
    "date:123.9",
    "string:production",
  ]);

  const base = { id: "event", type: "TEST", event_timestamp_ms: 123.9 };
  assert.equal(
    parseWebhook(body({ ...base, environment: "sandbox" }), "production"),
    null
  );
  assert.equal(
    parseWebhook(body({ ...base, id: "😀".repeat(257) }), "production"),
    null
  );
  assert.deepEqual(trace.splice(0), [
    "number:123.9",
    "date:123.9",
    "string:sandbox",
    "number:123.9",
    "date:123.9",
    "string:",
  ]);

  for (const [value, expected] of [
    [null, 0],
    ["123.9", 123],
    [[], 0],
    [["123.9"], 123],
    ["8640000000000001", null],
  ]) {
    const result = parseWebhook(
      body({ ...base, event_timestamp_ms: value }),
      "production"
    );
    assert.equal(result?.eventTimestamp.getTime() ?? null, expected);
  }
  assert.equal(
    parseWebhook(body({ ...base, environment: true }), "sandbox").environment,
    "sandbox"
  );
  assert.equal(
    parseWebhook(body({ ...base, app_id: "😀".repeat(257) }), "production")
      .appId,
    null
  );
  console.log("Actual RevenueCat webhook envelope: 14 source cases");
}

observe();
