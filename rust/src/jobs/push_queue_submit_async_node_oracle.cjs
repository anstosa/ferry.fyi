"use strict";

const assert = require("node:assert/strict");
const fs = require("node:fs");
const path = require("node:path");
const { compileFunction } = require("node:vm");
const ts = require("typescript");

const root = path.resolve(__dirname, "../../..");
const filename = path.join(root, "server/lib/push.ts");
const compiled = ts.transpileModule(fs.readFileSync(filename, "utf8"), {
  fileName: filename,
  compilerOptions: {
    module: ts.ModuleKind.CommonJS,
    target: ts.ScriptTarget.ES2020,
    esModuleInterop: true,
  },
  reportDiagnostics: true,
});
assert.deepEqual(compiled.diagnostics, []);

// evaluate the real module with only explicit synthetic effect dependencies
const createQueue = (ports) => {
  const modules = new Map([
    [
      "./firebase",
      {
        firebaseMessaging: { send: ports.provider },
        hasFirebaseCode: (error, code) => error?.code === code,
      },
    ],
    ["./time", { delay: ports.delay }],
    ["~/lib/admin/notificationPolicy", { getNotificationPolicy: ports.policy }],
    [
      "~/lib/admin/notificationStatus",
      {
        notificationQueued: ports.queued,
        notificationDequeued: ports.dequeued,
        notificationFinished: ports.finished,
      },
    ],
    ["~/models/UserSettings", { UserSettings: { findByPk: ports.findByPk } }],
  ]);
  const exports = {};
  compileFunction(compiled.outputText, ["require", "exports", "console"])(
    (name) => {
      // source imports must resolve only to fixture authorities
      assert.equal(modules.has(name), true, name);
      return modules.get(name);
    },
    exports,
    { warn: ports.warn }
  );
  assert.equal(typeof exports.sendPush, "function");
  return exports.sendPush;
};

// construct one manually controlled promise without real timers
const deferred = () => {
  let resolve;
  const promise = new Promise((settle) => {
    resolve = settle;
  });
  return { promise, resolve };
};

// allow source promise continuations to settle without a time-based assertion
const flush = async () => {
  for (let turn = 0; turn < 64; turn += 1) {
    await Promise.resolve();
  }
};

const message = (id) => ({
  token: "synthetic-token",
  data: { userId: id },
});

// project only the provider acceptance boundary and exact not-submitted reasons
const outcome = (result) =>
  result.providerSubmission === "accepted" ? "accepted" : result.reason;

// run independently settling queue admissions while the first provider is pending
const concurrentObservation = async () => {
  const events = [];
  const providers = [];
  const completed = [];
  const gates = [deferred(), deferred(), deferred()];
  const pendingProvider = deferred();
  let queued = 0;
  const sendPush = createQueue({
    queued() {
      const index = queued++;
      events.push(`queued:${index + 1}`);
      return gates[index].promise;
    },
    async dequeued() {
      events.push("dequeued");
    },
    async finished(status) {
      events.push(`finished:${status}`);
    },
    async policy() {
      events.push("policy:unpaused");
      return { paused: false };
    },
    async provider(input) {
      const id = input.data.userId;
      providers.push(id);
      events.push(`provider:${id}`);
      if (id === "B") {
        await pendingProvider.promise;
      }
    },
    async delay() {
      assert.fail("unexpected retry");
    },
    async findByPk() {
      assert.fail("unexpected token cleanup");
    },
    warn() {
      assert.fail("unexpected warning");
    },
  });
  // start A and B together, then allow B's queued-status await to resolve first
  const start = (id) =>
    sendPush(message(id)).then((result) => {
      completed.push(`${id}:${outcome(result)}`);
    });
  const a = start("A");
  const b = start("B");
  await flush();
  assert.equal(queued, 2);
  gates[1].resolve();
  await flush();
  assert.deepEqual(providers, ["B"]);
  gates[0].resolve();
  await flush();
  const c = start("C");
  await flush();
  assert.equal(queued, 3);
  gates[2].resolve();
  await flush();
  assert.deepEqual(providers, ["B"]);
  assert.deepEqual(completed, []);
  pendingProvider.resolve();
  await Promise.all([a, b, c]);
  assert.deepEqual(providers, ["B", "A", "C"]);
  assert.deepEqual(completed, ["B:accepted", "A:accepted", "C:accepted"]);
  return ["push-concurrent", [events, completed]];
};

// compare the source retry path, including the fresh final policy read
const retryObservation = async () => {
  const events = [];
  let reads = 0;
  const sendPush = createQueue({
    async queued() {
      events.push("queued");
    },
    async dequeued() {
      events.push("dequeued");
    },
    async finished(status) {
      events.push(`finished:${status}`);
    },
    async policy() {
      const paused = reads++ !== 0;
      events.push(`policy:${paused ? "paused" : "unpaused"}`);
      return { paused };
    },
    async provider(input) {
      events.push(`provider:${input.data.userId}`);
      throw { code: "synthetic-temporary" };
    },
    async delay(milliseconds) {
      events.push(`delay:${milliseconds}`);
    },
    async findByPk() {
      assert.fail("unexpected token cleanup");
    },
    warn() {
      events.push("retry");
    },
  });
  const result = await sendPush(message("retry"));
  assert.equal(outcome(result), "paused");
  return ["push-retry", [events, outcome(result)]];
};

// exercise permanent token cleanup and isolation of all status storage failures
const permanentObservation = async () => {
  const events = [];
  const sendPush = createQueue({
    async queued() {
      events.push("queued-error");
      throw new Error("synthetic status failure");
    },
    async dequeued() {
      events.push("dequeued-error");
      throw new Error("synthetic status failure");
    },
    async finished(status) {
      events.push(`finished-error:${status}`);
      throw new Error("synthetic status failure");
    },
    async policy() {
      events.push("policy:unpaused");
      return { paused: false };
    },
    async provider(input) {
      events.push(`provider:${input.data.userId}`);
      throw { code: "messaging/mismatched-credential" };
    },
    async delay() {
      assert.fail("unexpected retry");
    },
    async findByPk(subject) {
      events.push(`token-find:${subject}`);
      return {
        appMetadata: { alertRules: [], fcmToken: "synthetic-token" },
        async update({ appMetadata }) {
          assert.deepEqual(appMetadata, { alertRules: [], fcmToken: null });
          events.push("token-clear");
        },
      };
    },
    warn() {
      assert.fail("unexpected warning");
    },
  });
  const result = await sendPush(message("permanent"));
  assert.equal(outcome(result), "failed");
  return ["push-permanent", [events, outcome(result)]];
};

// capture every doubled delay and the terminal exhaustion branch
const exhaustionObservation = async () => {
  const delays = [];
  const events = [];
  let attempts = 0;
  let policies = 0;
  const sendPush = createQueue({
    async queued() {},
    async dequeued() {},
    async finished(status) {
      events.push(`finished:${status}`);
    },
    async policy() {
      policies += 1;
      return { paused: false };
    },
    async provider() {
      attempts += 1;
      throw { code: "synthetic-temporary" };
    },
    async delay(milliseconds) {
      delays.push(milliseconds);
    },
    async findByPk() {
      assert.fail("unexpected token cleanup");
    },
    warn(text) {
      if (text.startsWith("Permanent")) {
        events.push("exhausted");
      }
    },
  });
  const result = await sendPush(message("exhaustion"));
  assert.equal(outcome(result), "failed");
  assert.equal(policies, attempts);
  return [
    "push-exhaustion",
    [attempts, policies, delays, events, outcome(result)],
  ];
};

// print deterministic source observations without any external service access
const main = async () => {
  console.log(JSON.stringify(await concurrentObservation()));
  console.log(JSON.stringify(await retryObservation()));
  console.log(JSON.stringify(await permanentObservation()));
  console.log(JSON.stringify(await exhaustionObservation()));
};

main().catch((error) => {
  console.error(error);
  process.exitCode = 1;
});
