"use strict";

const assert = require("node:assert/strict");
const { createHash } = require("node:crypto");
const fs = require("node:fs");
const path = require("node:path");
const vm = require("node:vm");
const { URL } = require("node:url");

const NODE = "/home/ubuntu/n/bin/node";
const REMOTE = path.resolve(
  "node_modules/express-oauth2-jwt-bearer/node_modules/jose/dist/node/cjs/jwks/remote.js"
);
const CASES = path.resolve("rust/spikes/jwks_cache_cases.txt");
const REMOTE_HASH = "32f67043cbd12af09899c7cef1031fcd212c276d7353de0a52399b218372cb56";
const BASE_MS = 1_700_000_000_000;
const EARLIEST_MS = Date.UTC(2000, 0, 1);
const LATEST_MS = Date.UTC(2100, 0, 1);

class JWKSInvalid extends Error {}
class JWKSNoMatchingKey extends Error {}
class OtherKeyError extends Error {}
class TransportError extends Error {}

// recognize only the synthetic key shape used by this fixture
function isSyntheticKey(key) {
  return (
    key !== null &&
    typeof key === "object" &&
    !Array.isArray(key) &&
    Number.isSafeInteger(key.version) &&
    key.version > 0
  );
}

// apply a stricter synthetic shape than the installed shallow jwks check
function isJWKSLike(jwks) {
  return (
    jwks !== null &&
    typeof jwks === "object" &&
    Array.isArray(jwks.keys) &&
    jwks.keys.every(isSyntheticKey)
  );
}

class LocalJWKSet {
  // retain the currently published synthetic set
  constructor(jwks) {
    assert.equal(isJWKSLike(jwks), true);
    this._jwks = jwks;
  }

  // replace actual local jwk checks with an opaque observable version
  async getKey(protectedHeader) {
    const selector = protectedHeader.selector;
    assert.equal(typeof selector, "string");
    // preserve a non-no-match rejection for catch-boundary coverage
    if (selector === "!") {
      throw new OtherKeyError("synthetic selector rejection");
    }
    // let the wildcard select the sole populated synthetic set
    if (selector === "*" && this._jwks.keys.length !== 0) {
      return this._jwks.keys[0].version;
    }
    const requested = /^(?:0|[1-9][0-9]*)$/.test(selector) ? Number(selector) : NaN;
    // find an exact version without applying jwt or key semantics
    for (const key of this._jwks.keys) {
      // return only a matching positive version
      if (key.version === requested) {
        return key.version;
      }
    }
    throw new JWKSNoMatchingKey("synthetic key not found");
  }
}

// defer one turn so all promise continuations become observable
function flush() {
  return new Promise((resolve) => setImmediate(resolve));
}

// create one isolated evaluation of the pinned installed module
function loadRemote(source, transport, now) {
  const moduleRecord = { exports: {} };
  // expose only the three imports used by the pinned source
  function controlledRequire(identifier) {
    // map each known relative import to a synthetic boundary
    switch (identifier) {
      case "../runtime/fetch_jwks.js":
        return { default: transport };
      case "../util/errors.js":
        return { JWKSInvalid, JWKSNoMatchingKey };
      case "./local.js":
        return { LocalJWKSet, isJWKSLike };
      default:
        throw new Error(`unexpected require: ${identifier}`);
    }
  }
  const sandbox = {
    Date: Object.freeze({ now }),
    URL,
    exports: moduleRecord.exports,
    module: moduleRecord,
    require: controlledRequire,
  };
  const context = vm.createContext(sandbox, {
    codeGeneration: { strings: false, wasm: false },
  });
  vm.runInContext(source, context, {
    filename: "/pinned/jose/jwks/remote.js",
    timeout: 1_000,
  });
  assert.deepEqual(Object.keys(moduleRecord.exports).sort(), ["createRemoteJWKSet"]);
  return moduleRecord.exports.createRemoteJWKSet;
}

// classify the only four rejection classes allowed by the matrix
function rejectionStatus(error) {
  const status = new Map([
    [JWKSNoMatchingKey, "miss"],
    [OtherKeyError, "other"],
    [TransportError, "fail"],
    [JWKSInvalid, "invalid"],
  ]).get(error.constructor);
  assert.notEqual(status, undefined, error.stack);
  return status;
}

// execute the common matrix once and return its stable transcript
async function execute(source, input) {
  let scenario = null;
  let currentMs = BASE_MS;
  let started = 0;
  let pendingFetch = null;
  let remote = null;
  let op = 0;
  let completed = [];
  let outstanding = new Set();
  let seenIds = new Set();
  const seenCases = new Set();
  const transcript = [];

  // expose a single deferred transport operation to the module
  function transport() {
    assert.equal(pendingFetch, null);
    started += 1;
    let resolveFetch;
    let rejectFetch;
    // capture the completion controls without starting real transport
    const promise = new Promise((resolve, reject) => {
      resolveFetch = resolve;
      rejectFetch = reject;
    });
    pendingFetch = { reject: rejectFetch, resolve: resolveFetch };
    return promise;
  }

  // make time fully controlled by matrix operations
  function now() {
    return currentMs;
  }

  const createRemoteJWKSet = loadRemote(source, transport, now);

  // enforce empty state at every boundary, including the initial state
  function assertDrained() {
    const boundary = scenario ?? "initial boundary";
    assert.equal(pendingFetch, null, `${boundary}: pending fetch`);
    assert.equal(outstanding.size, 0, `${boundary}: pending requests`);
  }

  // record one settled request in the current operation
  function record(id, status) {
    assert.equal(outstanding.delete(id), true);
    completed.push({ id, status });
  }

  // start a request but let the matrix control its completion
  function request(id, selector) {
    assert.equal(Number.isSafeInteger(id) && id >= 0, true);
    assert.equal(seenIds.has(id), false, `${scenario}: duplicate request ${id}`);
    seenIds.add(id);
    outstanding.add(id);
    remote({ selector }).then(
      // expose a successful opaque synthetic version
      (version) => {
        assert.equal(Number.isSafeInteger(version) && version > 0, true);
        record(id, `hit${version}`);
      },
      // expose only the rejection class, never key or token material
      (error) => record(id, rejectionStatus(error))
    );
  }

  // complete the currently pending synthetic fetch
  function settle(kind, argument) {
    assert.notEqual(pendingFetch, null, `${scenario}: no pending fetch for ${kind}`);
    const deferred = pendingFetch;
    pendingFetch = null;
    // choose one controlled completion shape
    switch (kind) {
      case "ok":
        deferred.resolve({ keys: [{ version: argument }] });
        break;
      case "empty":
        deferred.resolve({ keys: [] });
        break;
      case "fail":
        deferred.reject(new TransportError("synthetic transport failure"));
        break;
      case "invalid":
        deferred.resolve({ value: "synthetic malformed set" });
        break;
      default:
        assert.fail(`unknown settlement: ${kind}`);
    }
  }

  // emit the state observed after one input operation
  function emit() {
    // order concurrent completions by their stable request identifier
    completed.sort((left, right) => left.id - right.id);
    // format every completion without exposing synthetic key objects
    const outcomes = completed.length === 0
      ? "-"
      : completed.map(({ id, status }) => `${id}=${status}`).join(",");
    transcript.push(
      [scenario, op, started, pendingFetch === null ? 0 : 1, outcomes].join("\t")
    );
    completed = [];
  }

  const lines = input.split(/\r?\n/);
  // apply each static matrix operation in source order
  for (const [lineIndex, original] of lines.entries()) {
    const line = original.trim();
    // ignore comments and whitespace without creating an operation
    if (line === "" || line.startsWith("#")) {
      continue;
    }
    const fields = line.split(/\s+/);
    // begin a fresh cache instance at each named case
    if (fields[0] === "case") {
      assert.equal(fields.length, 2, `line ${lineIndex + 1}`);
      assert.match(fields[1], /^[a-z][a-z0-9_]*$/);
      assert.equal(seenCases.has(fields[1]), false, `duplicate case ${fields[1]}`);
      assertDrained();
      scenario = fields[1];
      seenCases.add(scenario);
      currentMs = BASE_MS;
      started = 0;
      pendingFetch = null;
      op = 0;
      completed = [];
      outstanding = new Set();
      seenIds = new Set();
      remote = createRemoteJWKSet(new URL("https://keys.invalid/jwks"));
      continue;
    }
    assert.notEqual(scenario, null, `line ${lineIndex + 1}: operation before case`);
    op += 1;
    // dispatch only the bounded matrix language
    switch (fields[0]) {
      case "at": {
        assert.equal(fields.length, 2, `line ${lineIndex + 1}`);
        const offset = Number(fields[1]);
        assert.equal(Number.isSafeInteger(offset), true);
        currentMs = BASE_MS + offset;
        assert.equal(currentMs >= EARLIEST_MS && currentMs <= LATEST_MS, true);
        break;
      }
      case "get": {
        assert.equal(fields.length, 3, `line ${lineIndex + 1}`);
        request(Number(fields[1]), fields[2]);
        break;
      }
      case "ok": {
        assert.equal(fields.length, 2, `line ${lineIndex + 1}`);
        const version = Number(fields[1]);
        assert.equal(Number.isSafeInteger(version) && version > 0, true);
        settle("ok", version);
        break;
      }
      case "empty":
      case "fail":
      case "invalid":
        assert.equal(fields.length, 1, `line ${lineIndex + 1}`);
        settle(fields[0]);
        break;
      default:
        assert.fail(`line ${lineIndex + 1}: unknown operation ${fields[0]}`);
    }
    await flush();
    emit();
  }
  assertDrained();
  assert.equal(seenCases.size > 0, true);
  return `${transcript.join("\n")}\n`;
}

assert.equal(process.version, "v24.16.0");
assert.equal(process.execPath, NODE);
assert.equal(path.resolve(process.argv[2] || ""), CASES);
const sourceBytes = fs.readFileSync(REMOTE);
assert.equal(createHash("sha256").update(sourceBytes).digest("hex"), REMOTE_HASH);
const input = fs.readFileSync(CASES, "utf8");

// reject pending work at every boundary and operations outside a case
async function checkCaseBoundaries(source) {
  const eagerFetchSource = `
    require("../runtime/fetch_jwks.js").default();
    exports.createRemoteJWKSet = () => undefined;
  `;
  await assert.rejects(execute(eagerFetchSource, "case first\n"), {
    code: "ERR_ASSERTION",
    message: /^initial boundary: pending fetch\b/,
  });
  await assert.rejects(execute(source, "get 1 *\n"), {
    code: "ERR_ASSERTION",
    message: /operation before case/,
  });
  const unfinished = "case unfinished\nget 1 *\n";
  for (const suffix of ["case next\n", ""]) {
    // distinguish a pending fetch from a grammar failure
    await assert.rejects(execute(source, unfinished + suffix), {
      code: "ERR_ASSERTION",
      message: /unfinished: pending fetch/,
    });
  }
}

// prove the same bytes yield the same transcript twice
async function main() {
  const source = sourceBytes.toString("utf8");
  await checkCaseBoundaries(source);
  const first = await execute(source, input);
  const second = await execute(source, input);
  assert.equal(second, first);
  process.stdout.write(first);
}

// report a deterministic fixture failure without hiding its stack
function fail(error) {
  process.stderr.write(`${error.stack}\n`);
  process.exitCode = 1;
}

main().catch(fail);
