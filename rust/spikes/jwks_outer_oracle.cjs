"use strict";

const assert = require("node:assert/strict");
const { Buffer } = require("node:buffer");
const { createHash } = require("node:crypto");
const fs = require("node:fs");
const path = require("node:path");
const process = require("node:process");
const { setImmediate } = require("node:timers");
const vm = require("node:vm");
const { URL } = require("node:url");

const NODE = "/home/ubuntu/n/bin/node";
const INDEX = path.resolve("node_modules/express-oauth2-jwt-bearer/dist/index.js");
const REMOTE = path.resolve(
  "node_modules/express-oauth2-jwt-bearer/node_modules/jose/dist/node/cjs/jwks/remote.js"
);
const CASES = path.resolve("rust/spikes/jwks_outer_cases.txt");
const INDEX_HASH = "2eca5c8831188ceb4f85af681e8eb7fb73733bb58315e39e06292805a90d5bb6";
const REMOTE_HASH = "32f67043cbd12af09899c7cef1031fcd212c276d7353de0a52399b218372cb56";
const BASE_MS = 1_700_000_000_000;
const EARLIEST_MS = Date.UTC(2000, 0, 1);
const LATEST_MS = Date.UTC(2100, 0, 1);
const LABEL = /^[a-z][a-z0-9_]*$/;

class JWKSInvalid extends Error {}
class JWKSNoMatchingKey extends Error {}
class MetadataError extends Error {}
class KeyTransportError extends Error {}

// accept only the fixture's opaque synthetic key
function isSyntheticKey(key) {
  return (
    key !== null &&
    typeof key === "object" &&
    !Array.isArray(key) &&
    Number.isSafeInteger(key.version) &&
    key.version > 0
  );
}

// apply a stricter shape than the installed shallow check
function isJWKSLike(jwks) {
  return (
    jwks !== null &&
    typeof jwks === "object" &&
    Array.isArray(jwks.keys) &&
    jwks.keys.every(isSyntheticKey)
  );
}

class LocalJWKSet {
  // retain one synthetic published set
  constructor(jwks) {
    assert.equal(isJWKSLike(jwks), true);
    this._jwks = jwks;
  }

  // replace local jwk selection with an opaque version
  async getKey(protectedHeader) {
    const selector = protectedHeader.selector;
    assert.equal(typeof selector, "string");
    // select the only populated synthetic key
    if (selector === "*" && this._jwks.keys.length !== 0) {
      return this._jwks.keys[0].version;
    }
    const requested = /^(?:0|[1-9][0-9]*)$/.test(selector) ? Number(selector) : NaN;
    // inspect only opaque version numbers
    for (const key of this._jwks.keys) {
      // return one exact synthetic match
      if (key.version === requested) {
        return key.version;
      }
    }
    throw new JWKSNoMatchingKey("synthetic key not found");
  }
}

// defer until the current promise queue drains
function flush() {
  return new Promise((resolve) => setImmediate(resolve));
}

// extract one unique installed source interval
function sourceSlice(source, startMarker, endMarker) {
  const start = source.indexOf(startMarker);
  assert.notEqual(start, -1, `missing source marker: ${startMarker}`);
  assert.equal(source.indexOf(startMarker, start + 1), -1, `duplicate source marker: ${startMarker}`);
  const end = source.indexOf(endMarker, start + startMarker.length);
  assert.notEqual(end, -1, `missing source marker: ${endMarker}`);
  return source.slice(start, end);
}

// evaluate only the pinned installed inner resolver
function loadRemote(source, transport, now) {
  const moduleRecord = { exports: {} };
  // expose only the inner resolver's three imports
  function controlledRequire(identifier) {
    // map every allowed import to a synthetic boundary
    switch (identifier) {
      case "../runtime/fetch_jwks.js":
        return { default: transport };
      case "../util/errors.js":
        return { JWKSInvalid, JWKSNoMatchingKey };
      case "./local.js":
        return { LocalJWKSet, isJWKSLike };
      default:
        throw new Error(`unexpected remote require: ${identifier}`);
    }
  }
  const context = vm.createContext(
    {
      Date: Object.freeze({ now }),
      URL,
      exports: moduleRecord.exports,
      module: moduleRecord,
      require: controlledRequire
    },
    { codeGeneration: { strings: false, wasm: false } }
  );
  vm.runInContext(source, context, {
    filename: "/pinned/jose/jwks/remote.js",
    timeout: 1_000
  });
  assert.deepEqual(Object.keys(moduleRecord.exports).sort(), ["createRemoteJWKSet"]);
  return moduleRecord.exports.createRemoteJWKSet;
}

// evaluate only the installed outer cache declarations
function loadOuter(source, createRemoteJWKSet, discover, now) {
  const lru = sourceSlice(source, "class LRUCache {", "\nconst OIDC_DISCOVERY");
  const wrappers = sourceSlice(source, "var discovery =", "\nvar validate =");
  const moduleRecord = { exports: {} };
  const code = `${lru}\n${wrappers}\nmodule.exports = { discovery, getKeyFn };`;
  const forbiddenCrypto = Object.freeze({
    // reject the unused secret branch
    createSecretKey() {
      throw new Error("secret branch outside fixture scope");
    }
  });
  const context = vm.createContext(
    {
      Buffer,
      Date: Object.freeze({ now }),
      URL,
      crypto: forbiddenCrypto,
      discover,
      jose: Object.freeze({ createRemoteJWKSet }),
      module: moduleRecord
    },
    { codeGeneration: { strings: false, wasm: false } }
  );
  vm.runInContext(code, context, {
    filename: "/pinned/express-oauth2-jwt-bearer/cache-slices.js",
    timeout: 1_000
  });
  assert.deepEqual(Object.keys(moduleRecord.exports).sort(), ["discovery", "getKeyFn"]);
  return moduleRecord.exports;
}

// expose one stable outcome class
function rejectionStatus(error) {
  const status = new Map([
    [JWKSNoMatchingKey, "miss"],
    [MetadataError, "meta-fail"],
    [KeyTransportError, "key-fail"]
  ]).get(error.constructor);
  assert.notEqual(status, undefined, error.stack);
  return status;
}

// replay the bounded composed-cache matrix
async function execute(indexSource, remoteSource, input) {
  let scenario = null;
  let currentMs = BASE_MS;
  let operation = 0;
  let nextLoad = 0;
  let modes = null;
  let completed = [];
  let metaEvents = [];
  let keyEvents = [];
  let pendingMeta = new Map();
  let pendingKeys = new Map();
  let outstanding = new Set();
  let seenRequests = new Set();
  const seenCases = new Set();
  const transcript = [];

  // read only the matrix-controlled wall clock
  function now() {
    return currentMs;
  }

  // start one synthetic metadata operation
  function discover(issuer, opts) {
    assert.match(issuer, LABEL);
    const mode = opts.agent;
    assert.ok(mode === "r" || mode === "o");
    assert.equal(opts.timeoutDuration, 5_000);
    const key = `${mode}:${issuer}`;
    assert.equal(pendingMeta.has(key), false, `${scenario}: duplicate metadata ${key}`);
    metaEvents.push(key);
    let resolve;
    let reject;
    // expose only matrix-owned completion controls
    const promise = new Promise((accept, decline) => {
      resolve = accept;
      reject = decline;
    });
    pendingMeta.set(key, { reject, resolve });
    return promise;
  }

  // start one synthetic inner key transport operation
  function transport(url, timeout, options) {
    assert.equal(url.origin, "https://keys.invalid");
    const uri = url.pathname.slice(1);
    assert.match(uri, LABEL);
    assert.equal(timeout, 5_000);
    const mode = options.agent;
    assert.ok(mode === "r" || mode === "o");
    nextLoad += 1;
    keyEvents.push(`${nextLoad}:${mode}:${uri}`);
    let resolve;
    let reject;
    // expose only matrix-owned completion controls
    const promise = new Promise((accept, decline) => {
      resolve = accept;
      reject = decline;
    });
    pendingKeys.set(nextLoad, { reject, resolve });
    return promise;
  }

  const createRemoteJWKSet = loadRemote(remoteSource, transport, now);
  const outer = loadOuter(indexSource, createRemoteJWKSet, discover, now);

  // create one middleware-local pair of installed caches
  function createMode(mode) {
    const options = {
      agent: mode,
      cache: undefined,
      cacheMaxAge: 600_000,
      cooldownDuration: 30_000,
      secret: undefined,
      timeoutDuration: 5_000
    };
    return {
      getDiscovery: outer.discovery(options),
      getKeyFn: outer.getKeyFn(options)
    };
  }

  // enforce empty state at every case boundary, including the initialized state
  function assertDrained() {
    assert.equal(pendingMeta.size, 0, `${scenario}: pending metadata`);
    assert.equal(pendingKeys.size, 0, `${scenario}: pending keys`);
    assert.equal(outstanding.size, 0, `${scenario}: pending lookups`);
    assert.equal(metaEvents.length, 0, `${scenario}: unreported metadata event`);
    assert.equal(keyEvents.length, 0, `${scenario}: unreported key event`);
    assert.equal(completed.length, 0, `${scenario}: unreported outcomes`);
  }

  // record one completed composed lookup
  function record(id, status) {
    assert.equal(outstanding.delete(id), true);
    completed.push({ id, status });
  }

  // begin one composed discovery and key lookup
  function lookup(mode, id, issuer, selector) {
    assert.ok(mode === "r" || mode === "o");
    assert.equal(Number.isSafeInteger(id) && id > 0, true);
    assert.match(issuer, LABEL);
    assert.match(selector, /^(?:\*|[1-9][0-9]*)$/);
    assert.equal(seenRequests.has(id), false, `${scenario}: duplicate request ${id}`);
    seenRequests.add(id);
    outstanding.add(id);
    modes[mode].getDiscovery(issuer)
      // compose the exact cached metadata and resolver wrappers
      .then((metadata) => modes[mode].getKeyFn(metadata.jwks_uri)({ selector }))
      .then(
        // expose only the selected opaque version
        (version) => {
          assert.equal(Number.isSafeInteger(version) && version > 0, true);
          record(id, `hit${version}`);
        },
        // expose only the bounded synthetic error class
        (error) => record(id, rejectionStatus(error))
      );
  }

  // complete one active metadata operation
  function settleMetadata(mode, issuer, uri, failed) {
    assert.ok(mode === "r" || mode === "o");
    assert.match(issuer, LABEL);
    const key = `${mode}:${issuer}`;
    const deferred = pendingMeta.get(key);
    assert.notEqual(deferred, undefined, `${scenario}: no metadata ${key}`);
    pendingMeta.delete(key);
    // choose success or a normal discovery failure
    if (failed) {
      deferred.reject(new MetadataError("synthetic discovery failure"));
    } else {
      assert.match(uri, LABEL);
      deferred.resolve({ jwks_uri: `https://keys.invalid/${uri}` });
    }
  }

  // complete one active synthetic key transport
  function settleKeys(load, version, failed) {
    assert.equal(Number.isSafeInteger(load) && load > 0, true);
    const deferred = pendingKeys.get(load);
    assert.notEqual(deferred, undefined, `${scenario}: no key load ${load}`);
    pendingKeys.delete(load);
    // choose success or a normal transport failure
    if (failed) {
      deferred.reject(new KeyTransportError("synthetic key transport failure"));
    } else {
      assert.equal(Number.isSafeInteger(version) && version > 0, true);
      deferred.resolve({ keys: [{ version }] });
    }
  }

  // emit events and outcomes from one operation
  function emit() {
    completed.sort((left, right) => left.id - right.id);
    const outcomes = completed.length === 0
      ? "-"
      : completed.map(({ id, status }) => `${id}=${status}`).join(",");
    transcript.push([
      scenario,
      operation,
      metaEvents.length === 0 ? "-" : metaEvents.join(","),
      keyEvents.length === 0 ? "-" : keyEvents.join(","),
      outcomes
    ].join("\t"));
    completed = [];
    metaEvents = [];
    keyEvents = [];
  }

  const lines = input.split(/\r?\n/);
  // apply each matrix operation in source order
  for (const [lineIndex, original] of lines.entries()) {
    const line = original.trim();
    // ignore annotations without creating operations
    if (line === "" || line.startsWith("#")) {
      continue;
    }
    const fields = line.split(/\s+/);
    // reset both middleware instances at a case boundary
    if (fields[0] === "case") {
      assert.equal(fields.length, 2, `line ${lineIndex + 1}`);
      assert.match(fields[1], LABEL);
      assert.equal(seenCases.has(fields[1]), false, `duplicate case ${fields[1]}`);
      assertDrained();
      scenario = fields[1];
      seenCases.add(scenario);
      currentMs = BASE_MS;
      operation = 0;
      nextLoad = 0;
      completed = [];
      metaEvents = [];
      keyEvents = [];
      pendingMeta = new Map();
      pendingKeys = new Map();
      outstanding = new Set();
      seenRequests = new Set();
      modes = { o: createMode("o"), r: createMode("r") };
      continue;
    }
    assert.notEqual(scenario, null, `line ${lineIndex + 1}: operation before case`);
    operation += 1;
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
      case "lookup":
        assert.equal(fields.length, 5, `line ${lineIndex + 1}`);
        lookup(fields[1], Number(fields[2]), fields[3], fields[4]);
        break;
      case "meta":
        assert.equal(fields.length, 4, `line ${lineIndex + 1}`);
        settleMetadata(fields[1], fields[2], fields[3], false);
        break;
      case "meta-fail":
        assert.equal(fields.length, 3, `line ${lineIndex + 1}`);
        settleMetadata(fields[1], fields[2], undefined, true);
        break;
      case "keys":
        assert.equal(fields.length, 3, `line ${lineIndex + 1}`);
        settleKeys(Number(fields[1]), Number(fields[2]), false);
        break;
      case "keys-fail":
        assert.equal(fields.length, 2, `line ${lineIndex + 1}`);
        settleKeys(Number(fields[1]), undefined, true);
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
const indexBytes = fs.readFileSync(INDEX);
const remoteBytes = fs.readFileSync(REMOTE);
assert.equal(createHash("sha256").update(indexBytes).digest("hex"), INDEX_HASH);
assert.equal(createHash("sha256").update(remoteBytes).digest("hex"), REMOTE_HASH);
const input = fs.readFileSync(CASES, "utf8");

// prove invalid boundaries do not admit or carry unfinished operations
async function checkCaseBoundaries(indexSource, remoteSource) {
  await assert.rejects(execute(indexSource, remoteSource, "lookup r 1 a *\n"), {
    code: "ERR_ASSERTION",
    message: /operation before case/
  });
  const unfinished = "case unfinished\nlookup r 1 a *\n";
  await assert.rejects(execute(indexSource, remoteSource, `${unfinished}case next\n`), {
    code: "ERR_ASSERTION",
    message: /unfinished: pending metadata/
  });
  await assert.rejects(execute(indexSource, remoteSource, unfinished), {
    code: "ERR_ASSERTION",
    message: /unfinished: pending metadata/
  });
}

// prove deterministic execution from identical bytes
async function main() {
  const indexSource = indexBytes.toString("utf8");
  const remoteSource = remoteBytes.toString("utf8");
  await checkCaseBoundaries(indexSource, remoteSource);
  const first = await execute(indexSource, remoteSource, input);
  const second = await execute(indexSource, remoteSource, input);
  assert.equal(second, first);
  process.stdout.write(first);
}

// report a deterministic fixture failure
function fail(error) {
  process.stderr.write(`${error.stack}\n`);
  process.exitCode = 1;
}

main().catch(fail);
