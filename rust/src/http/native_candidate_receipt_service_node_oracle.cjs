const assert = require("node:assert/strict");
const fs = require("node:fs");
const { stripTypeScriptTypes } = require("node:module");
const process = require("node:process");
const vm = require("node:vm");

// extract reviewed current source sections, failing if their boundaries move
const segment = (source, start, end) => {
  assert.equal(source.split(start).length, 2);
  assert.equal(source.split(end).length, 2);
  assert(source.indexOf(start) < source.indexOf(end));
  return source.slice(source.indexOf(start), source.indexOf(end));
};

const service = fs.readFileSync("server/services/leaderboardAutomaticCandidateReceipts.ts", "utf8");
const clockSource = fs.readFileSync("shared/lib/leaderboardAutomaticClock.ts", "utf8");
const contract = fs.readFileSync("shared/contracts/leaderboards.ts", "utf8");
const enrollmentSource = fs.readFileSync("server/services/leaderboardAutomaticEnrollment.ts", "utf8");
const compiled = new vm.Script(stripTypeScriptTypes([
  contract.match(/^export const AUTOMATIC_CHECKIN_SCHEMA_VERSION = [^\n]+;$/m)[0],
  contract.match(/^export const AUTOMATIC_CHECKIN_CANDIDATE_RETENTION_MS = [^\n]+;$/m)[0],
  segment(service, "const MAX_SAFE_POLICY_GENERATION", "/** fixed pre-transaction failures */"),
  segment(service, "/** detail-free candidate receipt failure */", "/** authenticated strict candidate input */"),
  segment(enrollmentSource, "// retire one newly observed expired enrollment", "/** checks whether the configured rotate-before window has opened */"),
  segment(clockSource, "// validate finite monotonic timestamps", "// validate a same-boot reading"),
  segment(clockSource, "// enforce the exact logical retention boundary", "// order candidate work deterministically"),
  segment(service, "// build one fixed authenticated envelope", "/** build the native candidate application primitive */"),
].join("\n")).replace(/^export (?=(?:const|class) )/gm, "") + "\napplyCandidate;");

const SUBJECT = "fixture-subject";
const ID = "01234567-abcd-4abc-8abc-0123456789ab";
const KEY = "0".repeat(64);
const PAYLOAD = "a".repeat(64);
const NOW = 100000;

// execute storage-free controls around the actual candidate callback
const observe = async (name) => {
  const trace = [];
  let written = null;
  let generation = 7;
  const transaction = {};
  const now = new Date(NOW);
  const enrollment = {
    enrollmentId: ID,
    detectorEnabled: true,
    expiryObservedAt: null,
    tokenExpiresAt: new Date(name === "expired-revoked" ? NOW : NOW + 1),
    revokedAt: ["expired-revoked", "revoked-conflict"].includes(name) ? new Date(NOW - 1) : null,
    // observe the exact source fields for conflict and expiry mutations
    update: async (changes, options) => {
      assert.equal(options.transaction, transaction);
      assert.equal(changes.detectorEnabled, false);
      assert.equal(changes.health, "disabled");
      assert.equal(changes.healthUpdatedAt, now);
      const isRevocation = Object.hasOwn(changes, "revokedAt");
      assert.equal(Object.keys(changes).length, 4);
      assert.equal(isRevocation ? changes.revokedAt : changes.expiryObservedAt, now);
      trace.push(isRevocation ? "revoke" : "expiry");
      Object.assign(enrollment, changes);
    },
  };
  // create one locked receipt model that records exactly the persisted decision
  const makeReceipt = (fields) => ({
    ...fields,
    // no existing final replay may enter this callback
    update: async (changes, options) => {
      assert.equal(options.transaction, transaction);
      assert.equal(Object.keys(changes).length, 5);
      trace.push("persist");
      written = changes;
    },
  });
  const receipt = ["conflict", "revoked-conflict", "replay", "corrupt-replay", "retryable"].includes(name)
    ? makeReceipt({
        enrollmentId: ID, candidateKey: KEY, attemptCount: 3,
        payloadDigest: name.includes("conflict") ? KEY : PAYLOAD,
        state: name === "retryable" ? "retryable" : "final_credited",
        serverPolicyGeneration: name === "retryable" ? null : "4",
        outcome: name === "retryable" ? "history_warming" : name === "corrupt-replay" ? "policy_disabled" : "credited",
      })
    : null;
  const policy = {
    transaction,
    enrollments: name === "missing" ? [] : [enrollment],
    receipts: receipt ? [receipt] : [],
  };
  const apply = compiled.runInNewContext({
    // record the true locking inputs and then run the actual callback
    withLeaderboardAutomaticPolicyTransaction: async (options, callback) => {
      assert.equal(options.subject, SUBJECT);
      assert.equal(options.enrollmentId, ID);
      assert.equal(options.candidateKey, KEY);
      assert.equal(options.createProfile, false);
      assert.equal(options.lockReceipts, true);
      trace.push("begin", "parent", "automatic", "allow-parent", "allow-automatic", "profile", "enrollment");
      // the source does not acquire receipt locks for a missing enrollment
      if (policy.enrollments.length !== 0) {
        trace.push("receipt");
      }
      let response;
      try {
        response = await callback(policy);
      } catch (error) {
        trace.push("rollback");
        written = null;
        throw error;
      }
      trace.push("commit");
      // an unknown commit disconnect must withhold the response and provisional writes
      if (name === "unknown-commit") {
        trace.push("discard-commit");
        written = null;
        throw new Error("unknown-commit");
      }
      return response;
    },
    // read an inert Date from the exact transaction-stable clock boundary
    readDatabaseNow: async (owner) => {
      assert.equal(owner, transaction);
      trace.push("clock");
      return now;
    },
    getServerPolicyGeneration: () => generation,
    // retain only the exact once-only generation advance
    advanceServerPolicyGeneration: async (owner) => {
      assert.equal(owner, policy);
      trace.push("advance");
      generation += 1;
      return generation;
    },
    evaluateLeaderboardAutomaticPolicy: () => ({ automaticEnabled: true }),
    LeaderboardAutomaticCandidateReceipt: {
      // read only the original persistence parameters to prove no candidate bytes were stored
      create: async (fields, options) => {
        assert.equal(options.transaction, transaction);
        assert.equal(fields.attemptCount, 1);
        assert.equal(fields.enrollmentId, ID);
        assert.equal(fields.candidateKey, KEY);
        assert.equal(fields.payloadDigest, PAYLOAD);
        assert.equal(fields.state, "retryable");
        assert.equal(fields.outcome, "temporarily_unavailable");
        assert.equal(fields.serverPolicyGeneration, null);
        assert.equal(fields.checkinId, null);
        assert.equal(fields.expiresAt.getTime(), NOW + 43860000);
        assert.equal(Object.keys(fields).length, 9);
        trace.push("insert");
        return makeReceipt(fields);
      },
    },
    // confirm the new or retryable receipt is visible before presence locks
    lockLeaderboardAutomaticProofState: async (owner, options) => {
      assert.equal(owner, policy);
      assert(owner.receipts.length > 0);
      assert.equal(options.subject, SUBJECT);
      assert.equal(options.terminalId, "1");
      assert.equal(options.createPresence, true);
      assert.equal(options.lockPresence, true);
      assert.equal(options.lockCheckins, undefined);
      trace.push("presence");
      return { presences: [], checkins: [] };
    },
    Date,
  });
  const candidate = { capturedAtMs: name === "future" ? NOW + 60001 : NOW,
    kind: name === "vessel" ? "vessel" : "terminal", terminalId: "1" };
  // emulate only the returned proof, never a provider or a check-in
  const proof = async (input) => {
    assert.equal(input.candidate, candidate);
    assert.equal(input.dbNow, now);
    trace.push("proof");
    // retain the current finite proof shapes for this control
    switch (name) {
      case "retryable": return { credited: false, disposition: "retryable", outcome: "history_warming", retryAfterSeconds: 30 };
      case "vessel": return { credited: false, disposition: "final", outcome: "vessel_not_found" };
      default: return { credited: true, disposition: "final", outcome: "credited", checkinId: name === "invalid-proof" ? 0 : 11 };
    }
  };
  let publicResult;
  try {
    const result = await apply({ candidate, subject: SUBJECT, enrollmentId: ID }, KEY, PAYLOAD,
      { futureToleranceMs: 60000, receiptRetentionMs: 43860000 }, proof);
    publicResult = [result.outcome, result.credited, result.disposition, result.serverPolicyGeneration, result.retryAfterSeconds ?? "-"].join(":");
  } catch (error) {
    assert(["invalid_policy", "unknown-commit"].includes(error.message), error);
    publicResult = "unavailable";
  }
  const publishedWrite = written === null ? "-" : [
    written.state, written.outcome, written.attemptCount, written.checkinId ?? "-", written.serverPolicyGeneration ?? "-",
  ].join(":");
  process.stdout.write([name, publicResult, trace.join(","), publishedWrite].join("\t") + "\n");
};

// compare every source transaction trace in the same order as Rust
const main = async () => {
  for (const name of [
    "missing", "conflict", "revoked-conflict", "replay", "corrupt-replay", "retryable",
    "future", "expired-revoked", "credited", "vessel", "invalid-proof", "unknown-commit",
  ]) {
    await observe(name);
  }
};
void main();
