"use strict";

const assert = require("node:assert/strict");
const { readFileSync } = require("node:fs");
const path = require("node:path");
const process = require("node:process");
const { compileFunction } = require("node:vm");
const express = require("express");
const ts = require("typescript");

const here = path.dirname(require.resolve("./request_refresh_node_oracle.cjs"));
const root = path.resolve(here, "../../..");

// load current route/service source with only inert reviewed dependencies
function load(relative, dependencies, now) {
  const filename = path.join(root, relative);
  const output = ts.transpileModule(readFileSync(filename, "utf8"), {
    compilerOptions: {
      target: ts.ScriptTarget.ES2022,
      module: ts.ModuleKind.CommonJS,
    },
    fileName: filename,
    reportDiagnostics: true,
  });
  assert.deepEqual(output.diagnostics, []);
  const exports = {};
  // fail before an unreviewed dependency can initialize application code
  function inertRequire(dependency) {
    assert.ok(Object.hasOwn(dependencies, dependency), dependency);
    return dependencies[dependency];
  }
  compileFunction(output.outputText, ["exports", "require", "Date"], {
    filename,
  })(exports, inertRequire, { now });
  return exports;
}

// call one exact registered handler without opening a socket or starting the app
function handler(router, method, routePath) {
  const routes = router.stack
    .map(({ route }) => route)
    .filter((route) => route?.path === routePath && route.methods[method]);
  assert.equal(routes.length, 1);
  assert.equal(routes[0].stack.length, 1);
  return routes[0].stack[0].handle;
}

// capture the response status and JSON value produced by the handler
async function invoke(callback) {
  let status = 200;
  let body;
  const response = {
    // expose the status chaining used by express
    status(value) {
      status = value;
      return this;
    },
    // round trip numeric JSON values as on the actual response boundary
    send(value) {
      body = JSON.parse(JSON.stringify(value));
      return this;
    },
  };
  await callback({}, response);
  return [status, body];
}

// prove current handler branches through the canonical service with fake WSF
async function verifyBulletins() {
  let timestamp = null;
  let now = 1_800_000_000_000;
  let clockReads = 0;
  let work;
  const calls = [];
  const queuedReads = [];
  // log clock reads separately from the source marker
  function requestClock() {
    clockReads += 1;
    return now;
  }
  const service = load(
    "server/services/public/bulletins.ts",
    {
      "~/lib/wsf/updateTerminals": {
        // serve the next projected read without touching a provider
        getBulletinSourceUpdatedAt: () =>
          queuedReads.length ? queuedReads.shift() : timestamp,
        // keep refresh work until the oracle explicitly settles it
        updateTerminals(options) {
          calls.push(options);
          work = Promise.withResolvers();
          return work.promise;
        },
      },
    },
    requestClock
  );
  const { terminalRouter } = load(
    "server/controllers/api/terminals.ts",
    {
      express,
      "~/services/public/bulletins": service,
      "~/services/public/terminals": {},
    },
    requestClock
  );
  const get = handler(terminalRouter, "get", "/bulletins/freshness");
  const post = handler(terminalRouter, "post", "/bulletins/refresh");
  assert.deepEqual(await invoke(get), [200, { sourceUpdatedAt: null }]);
  assert.equal(clockReads, 0);
  // match the inclusive sixty-second edge and the second live read
  queuedReads.push(1_799_999_940.0, 1_799_999_940.25);
  assert.deepEqual(await invoke(post), [
    200,
    { sourceUpdatedAt: 1_799_999_940.25 },
  ]);
  // keep future and unordered marker branches on the fresh path
  for (const [input, output] of [
    [1_800_000_100, 1_800_000_100],
    [NaN, null],
  ]) {
    timestamp = input;
    assert.deepEqual(await invoke(post), [200, { sourceUpdatedAt: output }]);
  }
  assert.deepEqual(calls, []);

  now += 1;
  timestamp = 1_799_999_940.0;
  const first = invoke(post);
  const joined = invoke(post);
  assert.deepEqual(calls, [{ forceBulletins: true }]);
  work.reject(Error("private upstream detail"));
  assert.deepEqual(await first, [
    502,
    { error: "Unable to refresh bulletins" },
  ]);
  assert.deepEqual(await joined, [
    502,
    { error: "Unable to refresh bulletins" },
  ]);

  timestamp = null;
  const retried = invoke(post);
  assert.deepEqual(calls, [{ forceBulletins: true }, { forceBulletins: true }]);
  timestamp = 1_800_000_000.001;
  work.resolve(undefined);
  assert.deepEqual(await retried, [200, { sourceUpdatedAt: timestamp }]);
  process.stdout.write(
    "bulletin refresh: 7 canonical outcomes and exact effect receipt\n"
  );
}

// prove separate snapshot reads and shared update errors from the actual vessel route
async function verifyVessels() {
  let work;
  const calls = [];
  const rows = [];
  const service = load("server/services/public/vessels.ts", {
    "shared/lib/objects": load("shared/lib/objects.ts", { "./arrays": {} }),
    "~/lib/wsf/api": {},
    "~/models/Vessel": {
      Vessel: {
        // settle or reject one canonical model read independently of the worker
        async getAll() {
          calls.push("read");
          const next = rows.shift();
          assert.ok(next);
          return next();
        },
      },
    },
  });
  const { vesselRouter } = load("server/controllers/api/vessels.ts", {
    express,
    "~/services/public/vessels": service,
    "~/lib/wsf/updateVessels": {
      // keep both requests attached to one explicit Promise
      updateVesselStatus() {
        calls.push("update");
        work = Promise.withResolvers();
        return work.promise;
      },
    },
  });
  const post = handler(vesselRouter, "post", "/refresh");
  const failure = [502, { error: "Unable to refresh vessel data" }];
  const rejected = [invoke(post), invoke(post)];
  assert.deepEqual(calls, ["update"]);
  work.reject(Error("private provider failure"));
  assert.deepEqual(await Promise.all(rejected), [failure, failure]);
  assert.deepEqual(calls, ["update"]);

  // a new successful update can have independently failing snapshot reads
  const success = [200, { sourceUpdatedAt: null, vessels: {} }];
  rows.push(
    () => {
      throw Error("private row failure");
    },
    () => ({})
  );
  const partial = [invoke(post), invoke(post)];
  assert.deepEqual(calls, ["update", "update"]);
  work.resolve();
  assert.deepEqual(await Promise.all(partial), [failure, success]);
  assert.deepEqual(calls, ["update", "update", "read", "read"]);

  rows.push(() => ({}));
  const retry = invoke(post);
  work.resolve();
  assert.deepEqual(await retry, success);
  assert.deepEqual(calls, [
    "update",
    "update",
    "read",
    "read",
    "update",
    "read",
  ]);
  process.stdout.write(
    "vessel refresh: 5 canonical outcomes and exact effect receipt\n"
  );
}

// observe the actual controller/service flight around one terminal publication
async function verifyActualBulletinBridge() {
  let marker = null;
  let clockReads = 0;
  let work;
  const calls = [];
  const clock = () => {
    clockReads += 1;
    return 1_795_550_430_000;
  };
  const service = load(
    "server/services/public/bulletins.ts",
    {
      "~/lib/wsf/updateTerminals": {
        getBulletinSourceUpdatedAt: () => marker,
        // the terminal actor owns the marker and only publishes after completion
        updateTerminals(options) {
          calls.push(options);
          work = Promise.withResolvers();
          return work.promise;
        },
      },
    },
    clock
  );
  const { terminalRouter } = load(
    "server/controllers/api/terminals.ts",
    {
      express,
      "~/services/public/bulletins": service,
      "~/services/public/terminals": {},
    },
    clock
  );
  const get = handler(terminalRouter, "get", "/bulletins/freshness");
  const post = handler(terminalRouter, "post", "/bulletins/refresh");
  const before = (await invoke(get))[1].sourceUpdatedAt;
  const first = invoke(post);
  const follower = invoke(post);
  assert.deepEqual(calls, [{ forceBulletins: true }]);
  const pending = (await invoke(get))[1].sourceUpdatedAt;
  assert.equal(pending, null);
  marker = 1_795_550_421.25;
  work.resolve(undefined);
  const [initial, joined] = await Promise.all([first, follower]);
  assert.deepEqual(initial, joined);
  const fresh = (await invoke(post))[1].sourceUpdatedAt;
  const result = {
    before,
    pending,
    after: joined[1].sourceUpdatedAt,
    fresh,
    refreshes: calls.length,
    clockReads,
  };
  process.stdout.write(
    `TRACE ${JSON.stringify(["bulletin-actual-bridge", result])}\n`
  );
}

// observe separate live snapshot reads after one actual shared vessel refresh
async function verifyActualVesselBridge() {
  let work;
  const calls = [];
  const rows = [
    { id: "74", name: "Chimacum", speed: 21.5 },
    { id: "74", name: "Chimacum updated", speed: 19 },
  ];
  const service = load("server/services/public/vessels.ts", {
    "shared/lib/objects": load("shared/lib/objects.ts", { "./arrays": {} }),
    "~/lib/wsf/api": {},
    "~/models/Vessel": {
      Vessel: {
        // each actual service read gets the next current model publication
        async getAll() {
          const publication = rows.shift();
          assert.ok(publication);
          return {
            74: {
              statusUpdatedAt: 1_800_000_500_000,
              serialize: () => publication,
            },
          };
        },
      },
    },
  });
  const { vesselRouter } = load("server/controllers/api/vessels.ts", {
    express,
    "~/services/public/vessels": service,
    "~/lib/wsf/updateVessels": {
      updateVesselStatus() {
        calls.push("update");
        work = Promise.withResolvers();
        return work.promise;
      },
    },
  });
  const post = handler(vesselRouter, "post", "/refresh");
  const first = invoke(post);
  const second = invoke(post);
  assert.deepEqual(calls, ["update"]);
  work.resolve(undefined);
  const [firstReply, secondReply] = await Promise.all([first, second]);
  const project = ([status, body]) => {
    assert.equal(status, 200);
    return [
      body.vessels["74"].name,
      body.vessels["74"].speed,
      body.sourceUpdatedAt,
    ];
  };
  process.stdout.write(
    `TRACE ${JSON.stringify(["vessel-actual-bridge", { updates: calls.length, first: project(firstReply), second: project(secondReply) }])}\n`
  );
}

const selected =
  process.argv[2] === "--actual-bulletin-bridge"
    ? Promise.resolve().then(verifyActualBulletinBridge)
    : process.argv[2] === "--actual-vessel-bridge"
      ? Promise.resolve().then(verifyActualVesselBridge)
      : Promise.resolve().then(verifyBulletins).then(verifyVessels);
selected.catch((error) => {
  process.stderr.write(`${error.stack ?? error}\n`);
  process.exitCode = 1;
});
