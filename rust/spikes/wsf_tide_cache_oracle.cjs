"use strict";

/* global process, queueMicrotask */

const assert = require("node:assert/strict");
const { Buffer } = require("node:buffer");
const { createHash } = require("node:crypto");
const fs = require("node:fs");
const vm = require("node:vm");

const NODE = "/witness/node";
const ORACLE = "/fixture/oracle.cjs";
const SOURCE = "/fixture/server/lib/wsf/tidalCancellations.ts";
const NODE_VERSION = "v24.16.0";
const NODE_HASH = "b2959781cc5a74c357ffa02367efa8a0330cbb1c9cb347732fdfaaaca381cbcd";
const SOURCE_HASH = "f4f396431edb8e811233ab95a47e591a5e50cfe3f18d0a1e35888dba3faf8112";
const URL = "https://wsdot.com/ferries/schedule/AddCancelBySimpleRoute.aspx?routeid=8";
const TTL_MS = 3_600_000;
const MAX_TRANSCRIPT = 128 * 1024;
const MAX_FLUSH = 16;

// hash and retain one exact bounded application source
function pinnedSource() {
  const body = fs.readFileSync(SOURCE);
  assert.equal(body.length < 32 * 1024, true);
  assert.equal(createHash("sha256").update(body).digest("hex"), SOURCE_HASH);
  return body.toString("utf8");
}

// select one unique source interval without parsing unrelated declarations
function sourceSlice(source, startMarker, endMarker) {
  const start = source.indexOf(startMarker);
  assert.notEqual(start, -1, `missing source marker: ${startMarker}`);
  assert.equal(source.indexOf(startMarker, start + startMarker.length), -1, `duplicate source marker: ${startMarker}`);
  const end = source.indexOf(endMarker, start + startMarker.length);
  assert.notEqual(end, -1, `missing end marker: ${endMarker}`);
  return source.slice(start, end).trim();
}

// replace one exact TypeScript-only spelling and reject source-shape ambiguity
function replaceOnce(source, before, after) {
  const start = source.indexOf(before);
  assert.notEqual(start, -1, `missing TypeScript spelling: ${before}`);
  assert.equal(source.indexOf(before, start + before.length), -1, `duplicate TypeScript spelling: ${before}`);
  return source.slice(0, start) + after + source.slice(start + before.length);
}

// extract only the actual cache declarations and erase their type annotations
function cacheProgram(source) {
  const constants = [
    sourceSlice(source, "const API_TIDAL_CANCELLATIONS =", "const COUPEVILLE_TERMINAL_ID"),
    sourceSlice(source, "const CACHE_TTL_MS =", "const TIDAL_ROUTE_KEYS")
  ].join("\n");
  let state = sourceSlice(source, "let cachedCancellations:", "// reset cancellation cache");
  state = replaceOnce(
    state,
    "let cachedCancellations: TidalCancellation[] | null = null;",
    "let cachedCancellations = null;"
  );
  state = replaceOnce(
    state,
    "let inFlightFetch: Promise<TidalCancellation[]> | null = null;",
    "let inFlightFetch = null;"
  );
  let reset = sourceSlice(source, "export const resetTidalCancellationCache", "// normalize spaces");
  reset = replaceOnce(
    reset,
    "export const resetTidalCancellationCache = (): void => {",
    "const resetTidalCancellationCache = () => {"
  );
  let fetchSource = sourceSlice(source, "export const fetchTidalCancellations", "// get cancellations by schedule pair/date");
  fetchSource = replaceOnce(
    fetchSource,
    "export const fetchTidalCancellations = async (): Promise<\n  TidalCancellation[]\n> => {",
    "const fetchTidalCancellations = async () => {"
  );
  const program = [
    '"use strict";',
    constants,
    state,
    reset,
    fetchSource,
    "module.exports = { fetchTidalCancellations, resetTidalCancellationCache };"
  ].join("\n");
  assert.equal(program.includes("export "), false);
  assert.equal(program.includes("TidalCancellation[]"), false);
  assert.equal(program.includes("Promise<"), false);
  return program;
}

// create one externally controlled promise without timer behavior
function deferred() {
  let resolve;
  let reject;
  const promise = new Promise((accept, decline) => {
    resolve = accept;
    reject = decline;
  });
  return Object.freeze({ promise, reject, resolve });
}

// drain the bounded promise graph without introducing task-queue timing
async function flush() {
  // every source await and captured outcome needs fewer than this many turns
  for (let index = 0; index < MAX_FLUSH; index += 1) {
    await Promise.resolve();
  }
}

// turn one completed request into its stable tape spelling
function outcome(value, error) {
  // classify only fixture-controlled rejection values
  if (error !== undefined) {
    const message = String(error?.message ?? error);
    const namedFailure = new Map([
      ["transport failure", "transport"],
      ["body failure", "body"],
      ["parse failure", "parse"]
    ]).get(message);
    // retain one recognized non-http boundary
    if (namedFailure !== undefined) return namedFailure;
    const match = /^Tidal cancellation request failed: ([0-9]+)$/.exec(message);
    assert.notEqual(match, null, error?.stack);
    return `http:${match[1]}`;
  }
  assert.equal(Array.isArray(value), true);
  // distinguish the cacheable empty payload
  if (value.length === 0) return "empty";
  assert.equal(value.length, 1);
  assert.equal(Number.isSafeInteger(value[0]), true);
  return String(value[0]);
}

// instantiate the exact source program with fixture-controlled effects
function runtime(source) {
  let currentMs = 0;
  let starts = 0;
  let bodyReads = 0;
  let nextLoad = 0;
  let loads = new Map();
  let requests = new Map();
  let api;

  // retain each request outcome immediately so rejections are always handled
  function capture(requestId, promise) {
    assert.equal(Number.isSafeInteger(requestId) && requestId > 0, true);
    assert.equal(requests.has(requestId), false, `duplicate request ${requestId}`);
    const request = { reported: false, settled: false, value: undefined };
    request.promise = promise.then(
      // retain one successful application value
      (value) => {
        request.settled = true;
        request.value = outcome(value, undefined);
      },
      // retain one handled application rejection
      (error) => {
        request.settled = true;
        request.value = outcome(undefined, error);
      }
    );
    requests.set(requestId, request);
  }

  // begin one exact deferred synthetic transport
  function fixtureFetch(url, options) {
    assert.equal(url, URL);
    assert.equal(options !== null && typeof options === "object", true);
    assert.equal(Object.keys(options).join(","), "headers");
    assert.equal(options.headers !== null && typeof options.headers === "object", true);
    assert.equal(Object.keys(options.headers).join(","), "Accept");
    assert.equal(options.headers.Accept, "text/html");
    starts += 1;
    nextLoad += 1;
    const transport = deferred();
    const body = deferred();
    loads.set(nextLoad, {
      body,
      bodyRead: false,
      bodySettled: false,
      response: false,
      transport,
      transportSettled: false
    });
    return transport.promise;
  }

  // decode the body token or inject the parser's precise failure/probe window
  function parseTidalCancellations(token) {
    // inject one parser rejection
    if (token === "parse-fail") {
      throw new Error("parse failure");
    }
    // return one cacheable empty payload
    if (token === "empty") {
      return [];
    }
    const value = /^data:([1-9][0-9]*)$/.exec(token);
    // decode one ordinary successful value
    if (value) {
      return [Number(value[1])];
    }
    const probe = /^probe:([1-9][0-9]*):([1-9][0-9]*):(-?[0-9]+)$/.exec(token);
    assert.notEqual(probe, null, `unexpected body token: ${token}`);
    const [, data, requestId, nowMs] = probe;
    // run after the inner function publishes cache data but before the outer finally
    queueMicrotask(() => {
      currentMs = Number(nowMs);
      capture(Number(requestId), api.fetchTidalCancellations());
    });
    return [Number(data)];
  }

  const moduleRecord = { exports: {} };
  const context = vm.createContext(
    {
      Date: Object.freeze({ now: () => currentMs }),
      fetch: fixtureFetch,
      module: moduleRecord,
      parseTidalCancellations
    },
    { codeGeneration: { strings: false, wasm: false } }
  );
  vm.runInContext(cacheProgram(source), context, {
    filename: "/pinned/server/lib/wsf/tidalCancellations.cache.js",
    timeout: 1_000
  });
  api = moduleRecord.exports;
  assert.deepEqual(Object.keys(api).sort(), ["fetchTidalCancellations", "resetTidalCancellationCache"]);

  // reset all fixture bookkeeping only after the prior case is drained
  function beginCase() {
    api.resetTidalCancellationCache();
    currentMs = 0;
    starts = 0;
    bodyReads = 0;
    nextLoad = 0;
    loads = new Map();
    requests = new Map();
  }

  // start or join one request at an explicit wall-clock sample
  async function start(requestId, nowMs) {
    assert.equal(Number.isSafeInteger(nowMs), true);
    currentMs = nowMs;
    capture(requestId, api.fetchTidalCancellations());
    await flush();
    return starts;
  }

  // resolve or reject one synthetic transport and expose response body-read effects
  async function headers(loadId, status) {
    assert.equal(Number.isSafeInteger(loadId) && loadId > 0, true);
    const load = loads.get(loadId);
    assert.notEqual(load, undefined, `unknown load ${loadId}`);
    assert.equal(load.transportSettled, false, `settled load ${loadId}`);
    load.transportSettled = true;
    // choose the transport or response boundary
    if (status === "fail") {
      load.transport.reject(new Error("transport failure"));
    } else {
      assert.equal(Number.isSafeInteger(status), true);
      load.response = status >= 200 && status < 300;
      load.transport.resolve({
        ok: load.response,
        status,
        text() {
          assert.equal(load.bodyRead, false, `duplicate body read ${loadId}`);
          load.bodyRead = true;
          bodyReads += 1;
          return load.body.promise;
        }
      });
    }
    await flush();
    return bodyReads;
  }

  // finish one response body with data, absence or a named failure
  async function body(loadId, token) {
    assert.equal(Number.isSafeInteger(loadId) && loadId > 0, true);
    const load = loads.get(loadId);
    assert.notEqual(load, undefined, `unknown body ${loadId}`);
    assert.equal(load.transportSettled && load.response && load.bodyRead, true, `body before successful response ${loadId}`);
    assert.equal(load.bodySettled, false, `settled body ${loadId}`);
    load.bodySettled = true;
    // choose body rejection or parser input
    if (token === "body-fail") {
      load.body.reject(new Error("body failure"));
    } else {
      load.body.resolve(token === "parse-fail" ? token : token === "empty" ? token : `data:${token}`);
    }
    await flush();
  }

  // finish one body while arranging a stale request inside the publication/finally gap
  async function bodyWithProbe(loadId, data, requestId, nowMs) {
    assert.equal(Number.isSafeInteger(loadId) && loadId > 0, true);
    assert.equal(Number.isSafeInteger(data) && data > 0, true);
    assert.equal(Number.isSafeInteger(requestId) && requestId > 0, true);
    assert.equal(Number.isSafeInteger(nowMs), true);
    const load = loads.get(loadId);
    assert.notEqual(load, undefined, `unknown body ${loadId}`);
    assert.equal(load.transportSettled && load.response && load.bodyRead && !load.bodySettled, true);
    load.bodySettled = true;
    load.body.resolve(`probe:${data}:${requestId}:${nowMs}`);
    await flush();
    assert.equal(requests.has(requestId), true, "probe request did not run");
    return starts;
  }

  // read one actual completed outcome exactly once
  async function awaitRequest(requestId) {
    const request = requests.get(requestId);
    assert.notEqual(request, undefined, `unknown request ${requestId}`);
    assert.equal(request.settled, true, `premature outcome ${requestId}`);
    await request.promise;
    assert.equal(request.settled, true);
    assert.equal(request.reported, false, `duplicate outcome ${requestId}`);
    request.reported = true;
    return request.value;
  }

  // prove every operation has reached its intentional terminal boundary
  async function drained() {
    await flush();
    assert.equal([...requests.values()].every((request) => request.settled && request.reported), true);
    assert.equal(
      [...loads.values()].every((load) => load.transportSettled && (!load.response || load.bodySettled)),
      true
    );
    api.resetTidalCancellationCache();
  }

  return Object.freeze({
    awaitRequest,
    beginCase,
    body,
    bodyWithProbe,
    drained,
    headers,
    reset: api.resetTidalCancellationCache,
    start
  });
}

// execute the bounded cache-operation language and append actual observations
async function execute(source, cases) {
  const fixture = runtime(source);
  const transcript = [];
  // keep every case's ids and totals independent
  for (const testCase of cases) {
    fixture.beginCase();
    transcript.push(`C\t${testCase.name}`);
    // apply cache operations in their declared order
    for (const operation of testCase.operations) {
      const [kind, ...fields] = operation;
      // dispatch one operation without implicit timing
      switch (kind) {
        case "S": {
          const [requestId, nowMs] = fields;
          const starts = await fixture.start(requestId, nowMs);
          transcript.push(`S\t${requestId}\t${nowMs}\t${starts}`);
          break;
        }
        case "H": {
          const [loadId, status] = fields;
          const reads = await fixture.headers(loadId, status);
          transcript.push(`H\t${loadId}\t${status}\t${reads}`);
          break;
        }
        case "B": {
          const [loadId, token] = fields;
          await fixture.body(loadId, token);
          transcript.push(`B\t${loadId}\t${token}`);
          break;
        }
        case "W": {
          const [loadId, data, requestId, nowMs] = fields;
          const starts = await fixture.bodyWithProbe(loadId, data, requestId, nowMs);
          transcript.push(`W\t${loadId}\t${data}\t${requestId}\t${nowMs}\t${starts}`);
          break;
        }
        case "X":
          fixture.reset();
          transcript.push("X");
          break;
        case "A": {
          const [requestId] = fields;
          transcript.push(`A\t${requestId}\t${await fixture.awaitRequest(requestId)}`);
          break;
        }
        default:
          assert.fail(`unknown cache operation: ${kind}`);
      }
    }
    await fixture.drained();
    transcript.push("Z");
  }
  return `${transcript.join("\n")}\n`;
}

// declare the directed lifetime, failure and reset-race matrix
function cases() {
  const matrix = [
    {
      name: "ttl_backward_and_exact_boundary",
      operations: [
        ["S", 1, 1_000], ["H", 1, 200], ["B", 1, "7"], ["A", 1],
        ["S", 2, -5_000], ["A", 2],
        ["S", 3, TTL_MS + 999], ["A", 3],
        ["S", 4, TTL_MS + 1_000], ["H", 2, 299], ["B", 2, "8"], ["A", 4]
      ]
    },
    {
      name: "join_transport_and_body",
      operations: [
        ["S", 1, 0], ["S", 2, 10], ["H", 1, 200], ["S", 3, 20],
        ["B", 1, "4"], ["A", 1], ["A", 2], ["A", 3]
      ]
    },
    {
      name: "start_timestamp_not_completion",
      operations: [
        ["S", 1, 100], ["H", 1, 200], ["S", 2, 900_000_000], ["B", 1, "5"],
        ["A", 1], ["A", 2], ["S", 3, TTL_MS + 100],
        ["H", 2, 200], ["B", 2, "6"], ["A", 3]
      ]
    },
    {
      name: "empty_is_cacheable",
      operations: [
        ["S", 1, 0], ["H", 1, 204], ["B", 1, "empty"], ["A", 1],
        ["S", 2, 1], ["A", 2]
      ]
    },
    {
      name: "failures_clear_active_request",
      operations: [
        ["S", 1, 0], ["H", 1, "fail"], ["A", 1],
        ["S", 2, 1], ["H", 2, 199], ["A", 2],
        ["S", 3, 2], ["H", 3, 300], ["A", 3],
        ["S", 4, 3], ["H", 4, 200], ["B", 4, "body-fail"], ["A", 4],
        ["S", 5, 4], ["H", 5, 200], ["B", 5, "parse-fail"], ["A", 5],
        ["S", 6, 5], ["H", 6, 200], ["B", 6, "9"], ["A", 6]
      ]
    },
    {
      name: "reset_old_publication_serves_during_new_load",
      operations: [
        ["S", 1, 100], ["X"], ["S", 2, 200], ["H", 1, 200], ["B", 1, "1"],
        ["S", 3, 101], ["A", 1], ["A", 3],
        ["S", 4, TTL_MS + 100], ["H", 2, 200], ["B", 2, "2"], ["A", 2], ["A", 4],
        ["S", 5, 201], ["A", 5]
      ]
    },
    {
      name: "reset_old_completion_overwrites_newer",
      operations: [
        ["S", 1, 100], ["X"], ["S", 2, 200], ["H", 2, 200], ["B", 2, "2"], ["A", 2],
        ["H", 1, 200], ["B", 1, "1"], ["A", 1], ["S", 3, 201], ["A", 3]
      ]
    },
    {
      name: "publication_before_outer_retirement",
      operations: [
        ["S", 1, 0], ["H", 1, 200], ["W", 1, 5, 2, TTL_MS], ["A", 1], ["A", 2],
        ["S", 3, TTL_MS], ["H", 2, 200], ["B", 2, "6"], ["A", 3]
      ]
    },
    {
      name: "failed_refresh_retains_backward_cache_hit",
      operations: [
        ["S", 1, 100], ["H", 1, 200], ["B", 1, "8"], ["A", 1],
        ["S", 2, TTL_MS + 100], ["H", 2, "fail"], ["A", 2],
        ["S", 3, 99], ["A", 3]
      ]
    },
    {
      name: "reset_clears_completed_cache",
      operations: [
        ["S", 1, 0], ["H", 1, 200], ["B", 1, "3"], ["A", 1], ["X"],
        ["S", 2, 1], ["H", 2, 200], ["B", 2, "4"], ["A", 2]
      ]
    }
  ];
  assert.equal(matrix.length, 10);
  assert.equal(matrix.reduce((total, testCase) => total + testCase.operations.length, 0), 110);
  assert.equal(new Set(matrix.map(({ name }) => name)).size, matrix.length);
  return Object.freeze(matrix);
}

// require the pinned runtime and deterministic repeated observation
async function main() {
  assert.equal(process.execPath, NODE);
  assert.deepEqual(process.argv, [NODE, ORACLE]);
  assert.equal(process.version, NODE_VERSION);
  assert.equal(process.env.TZ, "UTC");
  assert.equal(createHash("sha256").update(fs.readFileSync(NODE)).digest("hex"), NODE_HASH);
  const source = pinnedSource();
  const matrix = cases();
  const first = await execute(source, matrix);
  const second = await execute(source, matrix);
  assert.equal(second, first);
  assert.equal(Buffer.byteLength(first) <= MAX_TRANSCRIPT, true);
  process.stdout.write(first);
}

// expose a normal nonzero fixture failure without provider input
main().catch((error) => {
  process.stderr.write(`${error.stack}\n`);
  process.exitCode = 1;
});
