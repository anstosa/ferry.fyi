// load only the canonical drain factory; never import the launcher
const assert = require("node:assert/strict");
const { readFileSync } = require("node:fs");
const console = require("node:console");
const process = require("node:process");
const { clearTimeout, setTimeout } = require("node:timers");
const { createServerLifecycle } = require("./serverLifecycle.ts");

// keep the process alive for the canonical implementation's unref timers
const sentry = setTimeout(() => {
  throw new Error("drain fixture did not settle");
}, 2_000);

// drive one shutdown against inert effects and retain ordered observations
async function observe(signal, failure) {
  const events = [];
  const lifecycle = createServerLifecycle({
    background: {
      async stop(deadline) {
        assert.equal(deadline, 105);
        events.push("background");
        return failure !== "background";
      },
    },
    async closeDatabase() {
      events.push("database");
      assert.notEqual(failure, "database");
    },
    async closeDevelopmentServer() {
      events.push("development");
      assert.notEqual(failure, "development");
    },
    deadlineMs: 5,
    exit: (code) => events.push(`exit:${code}`),
    now: () => 100,
    readiness: { markDraining: () => events.push("unready") },
    restart: () => events.push("restart"),
    server: {
      close(done) {
        events.push("start-http");
        // leave the callback unresolved to exercise the actual timer
        if (failure !== "http") {
          done();
        }
      },
      closeAllConnections: () => events.push("force-http"),
      closeIdleConnections: () => events.push("idle"),
    },
    telemetry: (stage) => events.push(stage.slice("drain-".length)),
  });
  const first = lifecycle.shutdown(signal);
  assert.equal(lifecycle.shutdown("SIGUSR2"), first);
  await first;
  assert.equal(lifecycle.shutdown("SIGINT"), first);
  return events.join(",");
}

// translate only the fixed shared fixture labels
async function run() {
  const signals = {
    terminate: "SIGTERM",
    interrupt: "SIGINT",
    restart: "SIGUSR2",
  };
  const rows = readFileSync("/fixture/lifecycle_cases.tsv", "utf8");
  // print observations in input order for the exact byte comparison
  for (const row of rows.trimEnd().split("\n")) {
    const [label, signal, failure] = row.split("\t");
    assert.ok(Object.hasOwn(signals, signal));
    console.log(`${label}\t${await observe(signals[signal], failure)}`);
  }
}

// propagate fixture errors and always remove the keepalive timer
run()
  .finally(() => clearTimeout(sentry))
  .catch((error) => {
    console.error(error);
    process.exitCode = 1;
  });
