const assert = require("node:assert/strict");
const fs = require("node:fs");
const { stripTypeScriptTypes } = require("node:module");
const process = require("node:process");
const vm = require("node:vm");

// extract each current TypeScript function with unambiguous source boundaries
const between = (source, start, end) => {
  assert.equal(source.split(start).length, 2);
  const first = source.indexOf(start);
  // an omitted terminal marker is used only for the end of the module
  if (end === undefined) {
    return source.slice(first);
  }
  assert.equal(source.split(end).length, 2);
  assert(first < source.indexOf(end));
  return source.slice(first, source.indexOf(end));
};

const service = fs.readFileSync("server/services/leaderboardAutomaticEnrollment.ts", "utf8");
const policy = fs.readFileSync("server/lib/leaderboardAutomaticPolicy.ts", "utf8");
const contract = fs.readFileSync("shared/contracts/leaderboards.ts", "utf8");
const statements = [
  contract.match(/^export const AUTOMATIC_CHECKIN_SCHEMA_VERSION = [^\n]+;$/m)[0],
  service.match(/^const ONE_DAY_MS = [^\n]+;$/m)[0],
  service.match(/^const ONE_WEEK_MS = [^\n]+;$/m)[0],
  service.match(/^export const AUTOMATIC_ENROLLMENT_ROTATE_BEFORE_MS = [^\n]+;$/m)[0],
  policy.match(/^const MAX_SAFE_POLICY_GENERATION = [^\n]+;$/m)[0],
  between(policy, "// normalize one bigint-backed generation", "/** advances only the monotonic server policy generation */"),
  between(policy, "// apply kill-before-global-before-allowlist precedence"),
  between(service, "// select one locked enrollment", "// check one credential-active row"),
  between(service, "/** checks whether the configured rotate-before window has opened */", "/** creates one auth0-bound installation enrollment */"),
  between(service, "// bucket one credential expiry without exact-time disclosure", "/** returns one authenticated fixed native status */"),
  between(service, "/** returns bootstrap-safe authenticated detector policy */", "/** commits one authenticated native self-revocation */"),
];
const compiled = new vm.Script(
  stripTypeScriptTypes(statements.join("\n")).replace(/^export (?=const )/gm, "") +
  "\n({ serializeNativePolicyStatus, getAuthenticatedAutomaticEnrollmentConfigPolicy });"
);

// construct the already-locked test snapshot without a real credential
const run = async ([label, parent, auto, profile, healthy, detector, revoked, remaining, configScope, generation, expected]) => {
  const now = new Date(1000);
  const enrollment = {
    enrollmentId: "fixture",
    health: healthy === "1" ? "healthy" : "disabled",
    detectorEnabled: detector === "1",
    revokedAt: revoked === "1" ? new Date(999) : null,
    tokenExpiresAt: new Date(now.getTime() + Number(remaining)),
    expiryObservedAt: new Date(1000),
    scopes: [configScope === "1" ? "automatic-checkins:config:read" : "automatic-checkins:status:read"],
  };
  const snapshot = {
    parentFlag: { enabled: parent[0] === "1", killSwitch: parent[1] === "1" },
    parentAllowlisted: parent[2] === "1",
    automaticFlag: { enabled: auto[0] === "1", killSwitch: auto[1] === "1", serverPolicyGeneration: generation },
    automaticAllowlisted: auto[2] === "1",
    profile: profile === "missing" ? null : {
      optedOut: profile === "out",
      automaticCheckinsEnabled: profile !== "off",
    },
    enrollments: [enrollment],
  };
  const functions = compiled.runInNewContext({
    // execute the actual config callback in the synthetic lock scope
    withLeaderboardAutomaticPolicyTransaction: async (identity, callback) => {
      assert.equal(identity.enrollmentId, enrollment.enrollmentId);
      assert.equal(identity.subject, "fixture-subject");
      return callback(snapshot);
    },
    // fixture snapshots model only an already observed expiry
    observeAutomaticEnrollmentExpiry: async (row, policySnapshot, observedNow) => {
      assert.equal(row, enrollment);
      assert.equal(policySnapshot, snapshot);
      assert.equal(observedNow, now);
      assert.equal(row.expiryObservedAt.getTime(), 1000);
    },
  });
  const invalidGeneration = (error) => error.message === "Invalid server policy generation";
  const status = () => functions.serializeNativePolicyStatus(snapshot, enrollment, now);
  const config = () => functions.getAuthenticatedAutomaticEnrollmentConfigPolicy({
    enrollmentId: enrollment.enrollmentId,
    subject: "fixture-subject",
  }, now);
  let actual;
  // require both policy owners to reject an invalid generation
  if (expected === "invalid") {
    assert.throws(status, invalidGeneration);
    await assert.rejects(config, invalidGeneration);
    actual = "invalid";
  } else {
    const a = status();
    const b = await config();
    assert.equal(a.serverPolicyGeneration, b.serverPolicyGeneration);
    actual = [
      [a.automaticEnabled, a.credentialExpiryBucket, a.rotateRecommended, a.schemaVersion].join(":"),
      [b.terminalEnabled, b.vesselEnabled].join(":"),
      b.serverPolicyGeneration,
    ].join("|");
  }
  assert.equal(actual, expected, label);
  process.stdout.write([label, actual].join("\t") + "\n");
};

// project every complete output row for the pinned checker
const main = async () => {
  const corpus = fs.readFileSync("rust/src/http/native_locked_policy_view_cases.tsv", "utf8");
  for (const row of corpus.trimEnd().split("\n")) {
    await run(row.split("\t"));
  }
};
void main();
