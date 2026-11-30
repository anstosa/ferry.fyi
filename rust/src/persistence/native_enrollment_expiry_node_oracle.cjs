const assert = require("node:assert/strict");
const fs = require("node:fs");
const { stripTypeScriptTypes } = require("node:module");
const process = require("node:process");
const vm = require("node:vm");

// read only uniquely bounded current TypeScript functions
const sourceBetween = (path, start, end) => {
  const text = fs.readFileSync(path, "utf8");
  assert.equal(text.split(start).length, 2);
  assert.equal(text.split(end).length, 2);
  const bounds = [text.indexOf(start), text.indexOf(end)];
  assert(bounds[0] < bounds[1]);
  return text.slice(...bounds);
};

const policy = sourceBetween(
  "server/lib/leaderboardAutomaticPolicy.ts",
  "// normalize one bigint-backed generation",
  "// apply kill-before-global-before-allowlist precedence"
);
const service = sourceBetween(
  "server/services/leaderboardAutomaticEnrollment.ts",
  "// retire one newly observed expired enrollment",
  "/** checks whether the configured rotate-before window has opened */"
);
const observe = vm.runInNewContext(
  stripTypeScriptTypes(policy + service).replace(/^export (?=const )/gm, "") +
    "\nobserveAutomaticEnrollmentExpiry;",
  { MAX_SAFE_POLICY_GENERATION: Number.MAX_SAFE_INTEGER }
);

// validate literal field payload and transaction custody before projecting a trace
const runCase = async ([label, expires, observed, generation, fault, expected, events]) => {
  const trace = [];
  const now = new Date(1000);
  const transaction = Object.freeze({});
  const expiryFault = new Error("expiry-failed");
  const advanceFault = new Error("advance-failed");
  const enrollment = {
    expiryObservedAt: observed === "-" ? null : new Date(Number(observed)),
    tokenExpiresAt: new Date(Number(expires)),
    // capture the real service write intent without persistence
    update: async (payload, options) => {
      trace.push("expiry");
      assert.deepEqual(Object.keys(payload).sort(), [
        "detectorEnabled", "expiryObservedAt", "health", "healthUpdatedAt",
      ]);
      assert.equal(payload.detectorEnabled, false);
      assert.equal(payload.expiryObservedAt, now);
      assert.equal(payload.healthUpdatedAt, now);
      assert.equal(payload.health, "disabled");
      assert.equal(options.transaction, transaction);
      // inject a known failure without exposing any backend error fields
      if (fault === "expiry") {
        throw expiryFault;
      }
    },
  };
  const automaticFlag = {
    // pass the original bigint-backed string through current source normalization
    get serverPolicyGeneration() {
      trace.push("generation");
      return generation;
    },
    // capture the only allowed generation update
    update: async (payload, options) => {
      assert.deepEqual(Object.keys(payload), ["serverPolicyGeneration"]);
      assert.equal(options.transaction, transaction);
      trace.push(`advance:${payload.serverPolicyGeneration}`);
      // inject the failure after recording the attempted write
      if (fault === "advance") {
        throw advanceFault;
      }
    },
  };
  let result;
  try {
    const outcome = await observe(enrollment, { automaticFlag, transaction }, now);
    result = `ok:${outcome.observed}:${outcome.serverPolicyGeneration}`;
  } catch (error) {
    // classify exact known control failures and reject any unexpected exception
    if (error === expiryFault || error === advanceFault) {
      result = error.message;
    } else if (error.message === "Invalid server policy generation") {
      result = "invalid";
    } else if (error.message === "Server policy generation exhausted") {
      result = "exhausted";
    } else {
      throw error;
    }
  }
  const observedTrace = trace.join(",");
  assert.deepEqual([result, observedTrace], [expected, events], label);
  process.stdout.write(`${label}\t${result}\t${observedTrace}\n`);
};

// preserve fixture order so the parent compares the full observations
const main = async () => {
  const text = fs.readFileSync("rust/src/persistence/native_enrollment_expiry_cases.tsv", "utf8");
  for (const row of text.trimEnd().split("\n")) {
    await runCase(row.split("\t"));
  }
};
void main();
