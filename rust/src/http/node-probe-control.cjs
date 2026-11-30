"use strict";

const assert = require("node:assert/strict");
const { once } = require("node:events");
const { readFileSync } = require("node:fs");
const { request } = require("node:http");
const process = require("node:process");
const timers = require("node:timers");
const { compileFunction } = require("node:vm");
const express = require("express");
const { transpileModule, ModuleKind, ScriptTarget } = require("typescript");

const SOCKET = "/tmp/node-probe-control.sock";

// load the current probe module without importing the application bootstrap
function loadProbes(clock = timers) {
  const { outputText } = transpileModule(
    readFileSync("/fixture/serverRuntime.ts", "utf8"),
    {
      compilerOptions: {
        module: ModuleKind.CommonJS,
        target: ScriptTarget.ES2022,
      },
    }
  );
  const exports = {};
  // resolve only the directly required router package
  function load(name) {
    assert.equal(name, "express");
    return express;
  }
  compileFunction(outputText, ["exports", "require", "setTimeout", "clearTimeout"])(
    exports,
    load,
    clock.setTimeout,
    clock.clearTimeout
  );
  return exports;
}

// drive actual readiness code with settled queries and virtual timer events
async function checkReadinessLifecycle() {
  let now = 10_000;
  let registered;
  let cleared = 0;
  let reads = 0;
  let settleRead;
  const { createReadinessController } = loadProbes({
    setTimeout(callback, delay) {
      assert.equal(delay, 1_500);
      assert.equal(registered, undefined);
      registered = {
        callback,
        unreferenced: false,
        // capture that the probe timer does not keep the runtime alive
        unref() {
          this.unreferenced = true;
        },
      };
      return registered;
    },
    clearTimeout(handle) {
      assert.equal(handle, registered);
      assert.equal(registered.unreferenced, true);
      cleared += 1;
      registered = undefined;
    },
  });
  const readiness = createReadinessController({
    now: () => now,
    probe: () =>
      new Promise((resolve) => {
        reads += 1;
        settleRead = resolve;
      }),
  });
  assert.equal(await readiness.check(), false);
  assert.equal(reads, 0);
  readiness.markInitialized();
  const first = readiness.check();
  const follower = readiness.check();
  assert.equal(reads, 1);
  settleRead();
  assert.deepEqual(await Promise.all([first, follower]), [true, true]);
  assert.equal(cleared, 1);
  now += 4_999;
  assert.equal(await readiness.check(), true);
  assert.equal(reads, 1);
  now += 1;
  const deadline = readiness.check();
  assert.equal(reads, 2);
  const expiredProbe = settleRead;
  now += 1_500;
  registered.callback();
  assert.equal(await deadline, false);
  assert.equal(cleared, 2);
  expiredProbe();
  assert.equal(await readiness.check(), false);
  assert.equal(reads, 2);
  now += 5_000;
  const draining = readiness.check();
  readiness.markDraining();
  assert.equal(await readiness.check(), false);
  assert.equal(reads, 3);
  settleRead();
  assert.equal(await draining, false);
  assert.equal(cleared, 3);
  process.stdout.write("Node readiness lifecycle: six coalescing and expiry controls matched\n");
}

// collect just the response fields implemented by the rust probe slice
async function probe(method, path) {
  return new Promise((resolve, reject) => {
    const req = request({ socketPath: SOCKET, path, method }, (res) => {
      res.setEncoding("utf8");
      let body = "";
      // keep only the bounded text response
      res.on("data", (chunk) => {
        body += chunk;
        assert.ok(body.length <= 32);
      });
      res.on("error", reject);
      // compare actual wire output without generated date or unrelated headers
      res.on("end", () =>
        resolve([
          res.statusCode,
          res.headers["content-type"],
          res.headers["cache-control"],
          res.headers["content-length"],
          res.headers.etag,
          res.headers["retry-after"],
          body,
          res.headers.allow,
          res.headers["x-content-type-options"],
        ])
      );
    });
    req.on("error", reject);
    req.end();
  });
}

// run an ephemeral express instance over only the private unix socket
async function main() {
  await checkReadinessLifecycle();
  const { createHealthRouter, createReadinessController } = loadProbes();
  let probeCalls = 0;
  const readiness = createReadinessController({
    // count database-probe beginnings while preserving the resolved fixture
    probe: () => {
      probeCalls += 1;
      return Promise.resolve();
    },
  });
  const app = express();
  // use the same tag mode as the ferry application factory
  app.set("etag", "strong");
  app.use(createHealthRouter(readiness));
  app.use((_req, res) => {
    // detect any fallthrough before the imagined redirect boundary
    res.status(301).end();
  });
  const server = app.listen(SOCKET);
  await once(server, "listening");
  try {
    const common = ["text/plain; charset=utf-8", "no-store"];
    const healthy = [
      200,
      ...common,
      "2",
      '"2-eoX0dku9ba8cNUXvu/DyeabcC+s"',
      undefined,
      "ok",
      undefined,
      undefined,
    ];
    const unavailable = [
      503,
      ...common,
      "9",
      '"9-lwJY32wfPxstoe0hXIhqNeTxIQE"',
      "5",
      "not ready",
      undefined,
      undefined,
    ];
    assert.deepEqual(await probe("GET", "/healthz"), healthy);
    assert.deepEqual(await probe("GET", "/HEALTHZ/"), healthy);
    assert.deepEqual(await probe("GET", "/readyz"), unavailable);
    readiness.markInitialized();
    assert.deepEqual(await probe("HEAD", "/readyz"), [
      200,
      ...common,
      "5",
      '"5-dcBTNzDK8feFYcCIP7h7yNmO8Es"',
      undefined,
      "",
      undefined,
      undefined,
    ]);
    const options = [
      200,
      "text/plain",
      undefined,
      "9",
      undefined,
      undefined,
      "GET, HEAD",
      "GET, HEAD",
      "nosniff",
    ];
    assert.deepEqual(await probe("OPTIONS", "/healthz"), options);
    assert.deepEqual(await probe("OPTIONS", "/READYZ/?mode=fixture"), options);
    assert.equal(probeCalls, 1);
    readiness.markDraining();
    assert.deepEqual(await probe("GET", "/readyz"), unavailable);
    assert.deepEqual(await probe("GET", "/readyz?probe=web"), unavailable);
    process.stdout.write("Node probe contract: 8 responses matched\n");
  } finally {
    server.close();
  }
}

// surface a real fixture error rather than a misleading comparison result
function fail(error) {
  process.stderr.write(`${error.stack}\n`);
  process.exitCode = 1;
}

main().catch(fail);
