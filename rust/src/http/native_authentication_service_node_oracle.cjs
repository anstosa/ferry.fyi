const assert = require("node:assert/strict");
const fs = require("node:fs");
const { stripTypeScriptTypes } = require("node:module");
const process = require("node:process");
const vm = require("node:vm");

const enrollment = fs.readFileSync("server/services/leaderboardAutomaticEnrollment.ts", "utf8");
const contract = fs.readFileSync("shared/contracts/leaderboards.ts", "utf8");
const tokenPattern = enrollment.match(/^const BASE64URL_32_BYTE_PATTERN = [^\n]+;$/m);
const markers = [
  [contract, "// define exact native credential scopes", "// name one native credential scope"],
  [enrollment, "/** authenticates one scoped current or bounded predecessor bearer */",
    "// bucket one credential expiry without exact-time disclosure"],
];
assert(tokenPattern);
// extract only exact bounded current source
const statements = markers.map(([source, start, end]) => {
  assert.equal(source.split(start).length, 2);
  assert.equal(source.split(end).length, 2);
  assert(source.indexOf(start) < source.indexOf(end));
  return source.slice(source.indexOf(start), source.indexOf(end));
});
const compiled = new vm.Script(
  stripTypeScriptTypes([tokenPattern[0], ...statements].join("\n"))
    .replace(/^export (?=const )/gm, "") + "\nauthenticateAutomaticEnrollmentBearer;"
);

// bind only inert fixture stages to the extracted discovery function
const run = async ([label, expectedResult, expectedTrace]) => {
  const trace = [];
  const one = Object.freeze({ enrollmentId: "one", subject: "alpha" });
  const two = Object.freeze({ enrollmentId: "two", subject: "zeta" });
  const scope = "automatic-checkins:candidates:write";
  const bearer = "9bcdefghijklmnopqrstuvwxyzabcdefghijklmnopq";
  const digest = "2f".repeat(32);
  const or = Symbol("or");
  const now = new Date(1000);
  const fixtureFailure = new Error("fixture failure");
  const authenticate = compiled.runInNewContext({
    // stand in only for configuration and the cryptographic effect
    resolveRuntime: () => {
      trace.push("prepare");
      // failed preparation does not reach the database
      if (label === "runtime-fault") {
        throw fixtureFailure;
      }
      return { now, pepper: "inert" };
    },
    // require the same original token before returning the fixture digest
    tokenDigest: (token, source) => {
      assert.equal(token, bearer);
      assert.equal(source, "inert");
      return digest;
    },
    Op: { or },
    LeaderboardAutomaticEnrollment: {
      // check the real selector and cap before returning any identities
      findAll: async ({ limit, where }) => {
        trace.push("discover");
        assert.equal(limit, 2);
        assert.deepEqual(Reflect.ownKeys(where), [or]);
        assert.equal(JSON.stringify(where[or]), JSON.stringify([
          { currentTokenDigest: digest }, { predecessorTokenDigest: digest },
        ]));
        // choose one disconnected fixture result
        switch (label) {
          case "lookup-fault": throw fixtureFailure;
          case "unknown": return [];
          case "conflict":
          case "conflict-fault": return [one, two];
          default: return [one];
        }
      },
    },
    // intercept the exact lock start for the unique identity
    withLeaderboardAutomaticPolicyTransaction: async ({ subject, enrollmentId }, callback) => {
      trace.push("unique");
      assert.equal(subject, one.subject);
      assert.equal(enrollmentId, one.enrollmentId);
      assert.equal(typeof callback, "function");
      // keep a failed lock or already-revoked enrollment distinct
      switch (label) {
        case "unique-fault": throw fixtureFailure;
        case "unique-revoked": return {
          authenticated: false, outcome: "enrollment_revoked", serverPolicyGeneration: 9,
        };
        default: return { authenticated: true, context: { serverPolicyGeneration: 7 } };
      }
    },
    // observe one retirement call with both originally discovered subjects
    revokeConflictingTokenMatches: async (matches, time) => {
      trace.push("conflict");
      assert.deepEqual(matches, [one, two]);
      assert.equal(time, now);
      // an unknown result remains an error rather than a successful denial
      if (label === "conflict-fault") {
        throw fixtureFailure;
      }
      return 14;
    },
  });
  let result;
  try {
    const observed = await authenticate(label === "malformed" ? "not-a-token" : bearer, scope);
    // project only fixed outcomes or generations
    if (observed.authenticated) {
      result = "authenticated:" + observed.context.serverPolicyGeneration;
    } else {
      assert(["authentication_failed", "enrollment_revoked"].includes(observed.outcome));
      const disposition = observed.outcome === "enrollment_revoked" ? "revoked" : "denied";
      result = disposition + ":" + (observed.serverPolicyGeneration ?? "-");
    }
  } catch (error) {
    assert.equal(error, fixtureFailure);
    result = "unavailable";
  }
  const observedTrace = trace.join(",") || "-";
  assert.deepEqual([result, observedTrace], [expectedResult, expectedTrace], label);
  process.stdout.write([label, result, observedTrace].join("\t") + "\n");
};

// compare all fixture outcomes in their recorded order
const main = async () => {
  const corpus = fs.readFileSync("rust/src/http/native_authentication_service_cases.tsv", "utf8");
  for (const row of corpus.trimEnd().split("\n")) {
    await run(row.split("\t"));
  }
};
void main();
