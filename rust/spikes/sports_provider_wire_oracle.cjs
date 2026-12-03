"use strict";

/* global Buffer, ReadableStream, Response, process */

const assert = require("node:assert/strict");
const { createHash } = require("node:crypto");
const fs = require("node:fs");
const path = require("node:path");
const vm = require("node:vm");

const ts = require("typescript");

const NODE = "/witness/node";
const NODE_VERSION = "v24.16.0";
const NODE_HASH = "b2959781cc5a74c357ffa02367efa8a0330cbb1c9cb347732fdfaaaca381cbcd";
const SOURCE = path.resolve("server/lib/demandEvents/updateMajorSportsEvents.ts");
const SOURCE_HASH = "c1c6b6f303ae730ca10fe6287a0943e1ba6ff900d6e0d171538798dbc6dc14c7";
const EXTRACTED_HASH = "b445889be982b3eb945aaad57fa5d0789f0db06abd24e8bc0391ea4df5af065b";
const TRANSPILED_HASH = "e4b8ce4ca322893c05bd01594827733ba201cafcdc73475e5f076ed4879dcc64";
const UNDICI_SLICE_HASH = "bcd7f20742232bfcca5b3823dd4c366e08d735933a0a0c0b44e2b5c912d928b2";
const GRAPH_COUNT = 1;
const GRAPH_HASH = "01a667f0c27adbe6fc737627ceada2c201421e678469bc1e11da323f65fe35c3";
const REQUEST_URL =
  "https://statsapi.mlb.com/api/v1/schedule?endDate=2026-06-30&sportId=1&startDate=2026-05-30&teamId=136";
const PINS = new Map([
  [
    path.resolve("node_modules/typescript/package.json"),
    "9332e97c30d3e53ed54910b89207ed657fb444066484df6e5b6965bf130865e9"
  ],
  [
    path.resolve("node_modules/typescript/lib/typescript.js"),
    "569177652966bd528c319171c7dd22860dbf72bde116cbc4f644f1d02bb12e39"
  ]
]);

// encode exact synthetic wire bytes
function utf8(value) {
  return Buffer.from(value, "utf8").toString("hex");
}

const CASES = Object.freeze([
  Object.freeze({
    bodyHex: utf8('{"kind":"object","value":1}'),
    expectedText: '{"kind":"object","value":1}',
    expectedValue: { kind: "object", value: 1 },
    name: "status_200_object",
    outcome: "ok",
    status: 200
  }),
  Object.freeze({
    bodyHex: utf8("17"),
    contentType: "text/plain",
    expectedText: "17",
    expectedValue: 17,
    name: "status_201_primitive_ignores_content_type",
    outcome: "ok",
    status: 201
  }),
  Object.freeze({
    bodyHex: utf8('[true,null,"partial"]'),
    expectedText: '[true,null,"partial"]',
    expectedValue: [true, null, "partial"],
    name: "status_206_array",
    outcome: "ok",
    status: 206
  }),
  Object.freeze({
    bodyHex: utf8('"upper-bound"'),
    expectedText: '"upper-bound"',
    expectedValue: "upper-bound",
    name: "status_299_string",
    outcome: "ok",
    status: 299
  }),
  Object.freeze({
    bodyHex: "",
    expectedText: "",
    name: "status_204_empty_parses_and_rejects",
    outcome: "parse-fail",
    status: 204
  }),
  Object.freeze({
    bodyHex: "",
    expectedText: "",
    name: "status_205_empty_parses_and_rejects",
    outcome: "parse-fail",
    status: 205
  }),
  Object.freeze({
    bodyHex: utf8("not json"),
    name: "status_302_skips_invalid_body",
    outcome: "status-fail",
    status: 302
  }),
  Object.freeze({
    bodyHex: utf8('{"ignored":true}'),
    name: "status_400_skips_valid_body",
    outcome: "status-fail",
    status: 400
  }),
  Object.freeze({
    bodyHex: "fffe",
    name: "status_500_skips_malformed_utf8",
    outcome: "status-fail",
    status: 500
  }),
  Object.freeze({
    name: "status_503_skips_rejected_stream",
    outcome: "status-fail",
    status: 503,
    streamError: "synthetic skipped stream failure"
  }),
  Object.freeze({
    name: "transport_rejection",
    outcome: "transport-fail",
    transportError: "synthetic transport failure"
  }),
  Object.freeze({
    name: "status_200_native_body_read_error",
    outcome: "read-fail",
    status: 200,
    streamError: "synthetic body failure"
  }),
  Object.freeze({
    bodyHex: `efbbbf${utf8('{"bom":1}')}`,
    expectedText: '{"bom":1}',
    expectedValue: { bom: 1 },
    name: "one_bom_removed",
    outcome: "ok",
    status: 200
  }),
  Object.freeze({
    bodyHex: `efbbbfefbbbf${utf8('{"bom":2}')}`,
    expectedText: '{"bom":2}',
    expectedValue: { bom: 2 },
    name: "two_boms_removed",
    outcome: "ok",
    status: 200
  }),
  Object.freeze({
    bodyHex: `efbbbfefbbbfefbbbf${utf8('{"bom":3}')}`,
    expectedText: `\ufeff${'{"bom":3}'}`,
    name: "three_boms_leave_one_and_reject",
    outcome: "parse-fail",
    status: 200
  }),
  Object.freeze({
    bodyHex: "7b2276616c7565223a22c328227d",
    expectedText: '{"value":"\ufffd("}',
    expectedValue: { value: "\ufffd(" },
    name: "malformed_utf8_is_repaired",
    outcome: "ok",
    status: 200
  }),
  Object.freeze({
    bodyHex: utf8('{"truncated":'),
    expectedText: '{"truncated":',
    name: "truncated_json_rejects",
    outcome: "parse-fail",
    status: 200
  }),
  Object.freeze({
    bodyHex: utf8('{"value":1}x'),
    expectedText: '{"value":1}x',
    name: "trailing_syntax_rejects",
    outcome: "parse-fail",
    status: 200
  }),
  Object.freeze({
    bodyHex: utf8(" \t\nfalse\r\n "),
    contentType: "application/octet-stream",
    expectedText: " \t\nfalse\r\n ",
    expectedValue: false,
    name: "json_whitespace_ignores_binary_content_type",
    outcome: "ok",
    status: 200
  })
]);

// hash one byte sequence without coercion
function sha256(bytes) {
  return createHash("sha256").update(bytes).digest("hex");
}

// render one string as utf8 bytes
function textHex(value) {
  return Buffer.from(value, "utf8").toString("hex");
}

// pin one file before it can influence the witness
function assertFileHash(filename, expected) {
  assert.equal(sha256(fs.readFileSync(filename)), expected, filename);
}

// select one unique source interval
function sourceSlice(source, startMarker, endMarker) {
  const start = source.indexOf(startMarker);
  assert.notEqual(start, -1, `missing source marker: ${startMarker}`);
  assert.equal(source.indexOf(startMarker, start + 1), -1, `duplicate source marker: ${startMarker}`);
  const end = source.indexOf(endMarker, start + startMarker.length);
  assert.notEqual(end, -1, `missing source end marker: ${endMarker}`);
  return source.slice(start, end);
}

// extract only the actual top-level fetch helper with the typescript ast
function extractFetchJson(source) {
  const sourceFile = ts.createSourceFile(SOURCE, source, ts.ScriptTarget.Latest, true, ts.ScriptKind.TS);
  const matches = [];
  // inspect only top-level declarations
  for (const statement of sourceFile.statements) {
    // retain only variable statements
    if (!ts.isVariableStatement(statement)) {
      continue;
    }
    // inspect each declaration in the statement
    for (const declaration of statement.declarationList.declarations) {
      // match the exact identifier
      if (ts.isIdentifier(declaration.name) && declaration.name.text === "fetchJson") {
        matches.push(statement);
      }
    }
  }
  assert.equal(matches.length, 1);
  const statement = matches[0];
  return source.slice(statement.getStart(sourceFile), statement.end);
}

// compile the pinned extracted text without loading the application
function compileFetchJson(extracted) {
  const compiled = ts.transpileModule(`${extracted}\nmodule.exports = { fetchJson };\n`, {
    compilerOptions: {
      module: ts.ModuleKind.CommonJS,
      target: ts.ScriptTarget.ES2022
    },
    fileName: "/pinned/updateMajorSportsEvents.fetchJson.ts",
    reportDiagnostics: true
  });
  assert.deepEqual(compiled.diagnostics, []);
  return compiled.outputText;
}

// pin the native response byte decoder and json parser implementation
function nativeUndiciSlice() {
  const source = process.binding("natives")["internal/deps/undici/undici"];
  assert.equal(typeof source, "string");
  const decoder = sourceSlice(
    source,
    "function utf8DecodeBytes(buffer) {",
    '    __name(utf8DecodeBytes, "utf8DecodeBytes");'
  );
  const parser = sourceSlice(
    source,
    "function parseJSONFromBytes(bytes) {",
    '    __name(parseJSONFromBytes, "parseJSONFromBytes");'
  );
  return `${decoder}\n${parser}`;
}

// evaluate only the compiled helper against the fake fetch boundary
function loadFetchJson(compiled, fakeFetch) {
  const moduleRecord = { exports: {} };
  const context = vm.createContext(
    {
      fetch: fakeFetch,
      module: moduleRecord
    },
    { codeGeneration: { strings: false, wasm: false } }
  );
  vm.runInContext(compiled, context, {
    filename: "/pinned/updateMajorSportsEvents.fetchJson.js",
    timeout: 1_000
  });
  assert.deepEqual(Object.keys(moduleRecord.exports), ["fetchJson"]);
  assert.equal(typeof moduleRecord.exports.fetchJson, "function");
  return moduleRecord.exports.fetchJson;
}

// construct one actual native response from synthetic wire input
function makeResponse(fixture, active) {
  let body;
  // expose an actual rejected web stream where requested
  if (fixture.streamError !== undefined) {
    body = new ReadableStream({
      // reject the first native body consumption
      start(controller) {
        controller.error(new Error(fixture.streamError));
      }
    });
  } else {
    const noBodyStatus = fixture.status === 204 || fixture.status === 205;
    body = noBodyStatus ? null : Buffer.from(fixture.bodyHex, "hex");
  }
  const headers = fixture.contentType === undefined ? undefined : { "Content-Type": fixture.contentType };
  const response = new Response(body, { headers, status: fixture.status });
  const nativeJson = response.json.bind(response);
  Object.defineProperty(response, "json", {
    configurable: true,
    enumerable: false,
    // count the actual helper's body method call before delegating natively
    value() {
      assert.notEqual(active.current, null);
      active.current.bodyReads += 1;
      return nativeJson();
    },
    writable: true
  });
  return response;
}

// provide exactly one fake fetch result per active case
async function fakeFetchBoundary(url, options, fixture, active) {
  assert.equal(url, REQUEST_URL);
  assert.equal(options !== null && typeof options === "object" && !Array.isArray(options), true);
  assert.deepEqual(Reflect.ownKeys(options), ["headers"]);
  assert.equal(options.headers !== null && typeof options.headers === "object", true);
  assert.deepEqual(Reflect.ownKeys(options.headers), ["Accept"]);
  assert.equal(options.headers.Accept, "application/json");
  assert.notEqual(active.current, null);
  active.current.fetchCalls += 1;
  // reject before any response exists
  if (fixture.transportError !== undefined) {
    throw new Error(fixture.transportError);
  }
  return makeResponse(fixture, active);
}

// describe the synthetic input independently from observed execution
function inputLine(fixture) {
  // distinguish transport rejection from every response
  if (fixture.transportError !== undefined) {
    return `reject\t${textHex(`Error: ${fixture.transportError}`)}`;
  }
  // distinguish a stream failure from response bytes
  if (fixture.streamError !== undefined) {
    return `response\t${fixture.status}\tfailure\t${textHex(`Error: ${fixture.streamError}`)}`;
  }
  return `response\t${fixture.status}\tbytes\t${fixture.bodyHex}`;
}

// assert one observed case without deriving its outcome from its input record
function assertObserved(fixture, observed) {
  assert.equal(observed.fetchCalls, 1);
  // check successful native json completion
  if (fixture.outcome === "ok") {
    assert.equal(observed.bodyReads, 1);
    assert.equal(observed.parse.state, "ok");
    assert.equal(observed.parse.text, fixture.expectedText);
    assert.deepEqual(observed.parse.value, fixture.expectedValue);
    assert.equal(observed.result.state, "ok");
    assert.deepEqual(observed.result.value, fixture.expectedValue);
    return;
  }
  // check native json syntax rejection
  if (fixture.outcome === "parse-fail") {
    assert.equal(observed.bodyReads, 1);
    assert.equal(observed.parse.state, "reject");
    assert.equal(observed.parse.text, fixture.expectedText);
    assert.equal(observed.result.state, "fail");
    assert.equal(observed.result.cause, observed.parse.cause);
    return;
  }
  assert.equal(observed.parse, null);
  assert.equal(observed.result.state, "fail");
  // check rejection before a response exists
  if (fixture.outcome === "transport-fail") {
    assert.equal(observed.bodyReads, 0);
    assert.equal(observed.result.cause, `Error: ${fixture.transportError}`);
    return;
  }
  // check a native body consumption failure
  if (fixture.outcome === "read-fail") {
    assert.equal(observed.bodyReads, 1);
    assert.equal(observed.result.cause, `Error: ${fixture.streamError}`);
    return;
  }
  assert.equal(fixture.outcome, "status-fail");
  assert.equal(observed.bodyReads, 0);
  assert.equal(
    observed.result.cause,
    `Error: Sports schedule request failed ${fixture.status}: ${REQUEST_URL}`
  );
}

// render actual body, parse, and helper observations as one bounded record
function transcriptRecord(fixture, observed) {
  const lines = [`case\t${fixture.name}`, inputLine(fixture), `body-reads\t${observed.bodyReads}`];
  // emit only an observed parse record
  if (observed.parse === null) {
    lines.push("parse-none");
  } else if (observed.parse.state === "ok") {
    lines.push(`parse-ok\t${textHex(observed.parse.text)}`);
  } else {
    lines.push(`parse-reject\t${textHex(observed.parse.text)}\t${textHex(observed.parse.cause)}`);
  }
  // emit only an observed helper result
  if (observed.result.state === "ok") {
    lines.push("result\tok");
  } else {
    lines.push(`result\tfail\t${textHex(observed.result.cause)}`);
  }
  lines.push("end");
  return lines;
}

// execute one case through the actual extracted helper
async function runCase(fetchJson, fixture, active) {
  const observed = {
    bodyReads: 0,
    fetchCalls: 0,
    parse: null,
    result: null
  };
  active.current = observed;
  try {
    observed.result = { state: "ok", value: await fetchJson(REQUEST_URL) };
  } catch (error) {
    observed.result = { cause: String(error), state: "fail" };
  } finally {
    active.current = null;
  }
  assertObserved(fixture, observed);
  return transcriptRecord(fixture, observed);
}

// pin the complete loaded third-party javascript closure
function assertDependencyGraph() {
  const records = [];
  // retain only installed dependency modules
  for (const filename of Object.keys(require.cache).sort()) {
    // skip the oracle and node built-ins
    if (!filename.includes(`${path.sep}node_modules${path.sep}`)) {
      continue;
    }
    records.push(`${path.relative(process.cwd(), filename)}\0${sha256(fs.readFileSync(filename))}\n`);
  }
  assert.equal(records.length, GRAPH_COUNT);
  assert.equal(sha256(records.join("")), GRAPH_HASH);
}

// run the pinned witness without application or network startup
async function main() {
  assert.equal(process.execPath, NODE);
  assert.equal(process.version, NODE_VERSION);
  assertFileHash(NODE, NODE_HASH);
  assert.equal(ts.version, "6.0.3");
  assert.equal(require.resolve("typescript"), path.resolve("node_modules/typescript/lib/typescript.js"));
  // pin every package file used by compilation
  for (const [filename, expected] of PINS) {
    assertFileHash(filename, expected);
  }
  assertFileHash(SOURCE, SOURCE_HASH);
  const source = fs.readFileSync(SOURCE, "utf8");
  const extracted = extractFetchJson(source);
  assert.equal(sha256(extracted), EXTRACTED_HASH);
  const compiled = compileFetchJson(extracted);
  assert.equal(sha256(compiled), TRANSPILED_HASH);
  assert.equal(sha256(nativeUndiciSlice()), UNDICI_SLICE_HASH);

  // initialize native response internals before installing the parse spy
  assert.equal(await new Response("null").json(), null);
  const active = { current: null };
  const realParse = JSON.parse;
  const transcript = [];
  // observe the native response parser's actual text input
  JSON.parse = function observedParse(text, ...rest) {
    assert.notEqual(active.current, null);
    assert.equal(rest.length, 0);
    assert.equal(active.current.parse, null);
    const record = { state: "pending", text };
    active.current.parse = record;
    try {
      const value = realParse(text);
      record.state = "ok";
      record.value = value;
      return value;
    } catch (error) {
      record.state = "reject";
      record.cause = String(error);
      throw error;
    }
  };
  try {
    let fixture = null;
    const fetchJson = loadFetchJson(compiled, (url, options) =>
      fakeFetchBoundary(url, options, fixture, active)
    );
    // execute each isolated wire observation
    for (fixture of CASES) {
      transcript.push(...(await runCase(fetchJson, fixture, active)));
    }
  } finally {
    JSON.parse = realParse;
  }
  assert.equal(active.current, null);
  assertDependencyGraph();
  process.stdout.write(`${transcript.join("\n")}\n`);
}

main().catch((error) => {
  process.stderr.write(`${error.stack ?? String(error)}\n`);
  process.exitCode = 1;
});
