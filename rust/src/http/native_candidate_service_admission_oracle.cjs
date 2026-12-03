"use strict";

const fs = require("node:fs");
const process = require("node:process");
const vm = require("node:vm");
const ts = require("typescript");

const candidateSource = fs.readFileSync(
  "server/services/leaderboardAutomaticCandidateReceipts.ts",
  "utf8"
);
const clockSource = fs.readFileSync(
  "shared/lib/leaderboardAutomaticClock.ts",
  "utf8"
);
const leaderboardsSource = fs.readFileSync(
  "shared/contracts/leaderboards.ts",
  "utf8"
);
const enrollmentSource = fs.readFileSync(
  "server/services/leaderboardAutomaticEnrollment.ts",
  "utf8"
);
const policySource = fs.readFileSync(
  "server/lib/leaderboardAutomaticPolicy.ts",
  "utf8"
);

// extract one exact source span by stable adjacent markers
const between = (source, start, end, label) => {
  const startIndex = source.indexOf(start);
  const endIndex = source.indexOf(end, startIndex);
  // source drift invalidates this differential instead of selecting nearby code
  if (startIndex < 0 || endIndex < 0) {
    throw new Error(`missing ${label} source boundaries`);
  }
  return source.slice(startIndex, endIndex);
};

// extract one exact terminal source span when the reviewed helper ends the file
const tailFrom = (source, start, label) => {
  const startIndex = source.indexOf(start);
  // a missing marker cannot fall back to an unreviewed suffix
  if (startIndex < 0 || !source.trimEnd().endsWith("};")) {
    throw new Error(`missing ${label} terminal source boundary`);
  }
  return source.slice(startIndex);
};

const retentionDeclaration = leaderboardsSource.match(
  /^export const AUTOMATIC_CHECKIN_CANDIDATE_RETENTION_MS = .*;$/mu
)?.[0];
// the server clock extraction must use the canonical shared retention constant
if (!retentionDeclaration) {
  throw new Error("missing automatic candidate retention declaration");
}
const scopesDeclaration = between(
  leaderboardsSource,
  "export const AUTOMATIC_CHECKIN_NATIVE_SCOPES = [",
  "// name one native credential scope",
  "native credential scopes"
);
const scopeDenial = between(
  enrollmentSource,
  "      // enforce exact least-privilege scope use",
  "      return {\n        authenticated: true,",
  "candidate scope denial"
);
// reject a changed authenticated-scope outcome before modeling the outer gate
if (
  !scopeDenial.includes("!enrollment.scopes.includes(requiredScope)") ||
  !scopeDenial.includes('outcome: "authentication_failed"')
) {
  throw new Error("candidate scope denial semantics drifted");
}

const clockProjection = between(
  clockSource,
  "const isSafeTimestamp = (value: number): boolean =>",
  "// order candidate work deterministically",
  "candidate server clock"
);
const policyProjection = tailFrom(
  policySource,
  "const subjectFlagEnabled = (flag: FeatureFlag, allowlisted: boolean): boolean =>",
  "automatic policy"
);
const denialProjection = between(
  candidateSource,
  "const policyDenial = (",
  "// validate an injected proof result",
  "candidate policy denial"
);
const admissionProjection = between(
  candidateSource,
  "const evaluateCandidateAdmission = async (",
  "// apply one candidate inside the exact policy transaction",
  "candidate admission"
);

const source = `${retentionDeclaration}
${scopesDeclaration}
${clockProjection}
const getServerPolicyGeneration = () => 0;
${policyProjection}
let activeTrace = null;
const observeAutomaticEnrollmentExpiry = async () => {
  activeTrace.push("expiry");
  return { observed: true, serverPolicyGeneration: 0 };
};
${denialProjection}
${admissionProjection}
module.exports = {
  AUTOMATIC_CHECKIN_NATIVE_SCOPES,
  classifyAutomaticCandidateServerTimeV1,
  evaluateCandidateAdmission,
  setTrace: (trace) => { activeTrace = trace; },
};`;
const transpiled = ts.transpileModule(source, {
  compilerOptions: {
    module: ts.ModuleKind.CommonJS,
    target: ts.ScriptTarget.ES2022,
  },
  reportDiagnostics: true,
});

// syntax diagnostics indicate extraction drift rather than a candidate result
if (transpiled.diagnostics?.length) {
  throw new Error(
    ts.formatDiagnosticsWithColorAndContext(transpiled.diagnostics, {
      getCanonicalFileName: (fileName) => fileName,
      getCurrentDirectory: () => process.cwd(),
      getNewLine: () => "\n",
    })
  );
}

const moduleObject = { exports: {} };
vm.runInNewContext(transpiled.outputText, {
  Date,
  module: moduleObject,
  exports: moduleObject.exports,
  Number,
  Promise,
});
const {
  AUTOMATIC_CHECKIN_NATIVE_SCOPES,
  classifyAutomaticCandidateServerTimeV1,
  evaluateCandidateAdmission,
  setTrace,
} = moduleObject.exports;

const NOW = 100_000_000;
const FUTURE_TOLERANCE = 60_000;
const RETENTION = 43_200_000;
const CANDIDATE_SCOPE = AUTOMATIC_CHECKIN_NATIVE_SCOPES.find((scope) =>
  scope.endsWith(":candidates:write")
);
// the source must still expose exactly one candidate-write scope
if (
  CANDIDATE_SCOPE !== "automatic-checkins:candidates:write" ||
  AUTOMATIC_CHECKIN_NATIVE_SCOPES.filter((scope) =>
    scope.endsWith(":candidates:write")
  ).length !== 1
) {
  throw new Error("candidate-write scope drifted");
}

// construct one fully admitted locked policy fixture
const admittedPolicy = () => ({
  parentFlag: { enabled: true, killSwitch: false },
  parentAllowlisted: false,
  automaticFlag: { enabled: true, killSwitch: false },
  automaticAllowlisted: false,
  profile: { automaticCheckinsEnabled: true, optedOut: false },
});

// construct the addressed enrollment independently of policy flags
const admittedEnrollment = () => ({
  detectorEnabled: true,
  enrollmentId: "enrollment",
  health: "healthy",
  revokedAt: null,
  tokenExpiresAt: new Date(NOW + 1),
});

// apply one fixture through the real source helpers and outer scope gate
const fixtureToken = async (fixture) => {
  const trace = ["scope"];
  // least-privilege authentication denies before candidate service policy
  if (!fixture.scopes.includes(CANDIDATE_SCOPE)) {
    return `${fixture.label}|authentication_failed|trace=${trace.join(",")}`;
  }
  setTrace(trace);
  const enrollment = { ...admittedEnrollment(), ...fixture.enrollment };
  const policy = { ...admittedPolicy(), ...fixture.policy, enrollments: [enrollment] };
  const result = await evaluateCandidateAdmission(
    {
      candidate: { capturedAtMs: fixture.capturedAtMs },
      dbNow: new Date(NOW),
      enrollment,
      policy,
    },
    fixture.futureToleranceMs ?? FUTURE_TOLERANCE
  );
  // only a null admission reaches later domain and proof work
  if (result === null) {
    trace.push("proof");
    return `${fixture.label}|admitted|trace=${trace.join(",")}`;
  }
  return `${fixture.label}|${result.outcome}|trace=${trace.join(",")}`;
};

const fixtures = [
  {
    label: "scope-before-expiry",
    scopes: [],
    capturedAtMs: NOW,
    enrollment: { tokenExpiresAt: new Date(NOW), revokedAt: new Date(NOW - 1) },
  },
  { label: "future-over", scopes: [CANDIDATE_SCOPE], capturedAtMs: NOW + 60_001 },
  {
    label: "future-inclusive",
    scopes: [CANDIDATE_SCOPE],
    capturedAtMs: NOW + 60_000,
  },
  {
    label: "candidate-expired",
    scopes: [CANDIDATE_SCOPE],
    capturedAtMs: NOW - RETENTION,
    enrollment: { tokenExpiresAt: new Date(NOW), revokedAt: new Date(NOW - 1) },
  },
  {
    label: "credential-expired-revoked",
    scopes: [CANDIDATE_SCOPE],
    capturedAtMs: NOW,
    enrollment: { tokenExpiresAt: new Date(NOW), revokedAt: new Date(NOW - 1) },
  },
  {
    label: "revoked-before-detector",
    scopes: [CANDIDATE_SCOPE],
    capturedAtMs: NOW,
    enrollment: { detectorEnabled: false, revokedAt: new Date(NOW - 1) },
    policy: { parentFlag: { enabled: true, killSwitch: true } },
  },
  {
    label: "detector-before-policy",
    scopes: [CANDIDATE_SCOPE],
    capturedAtMs: NOW,
    enrollment: { detectorEnabled: false },
    policy: { parentFlag: { enabled: true, killSwitch: true } },
  },
  {
    label: "parent-kill",
    scopes: [CANDIDATE_SCOPE],
    capturedAtMs: NOW,
    policy: { parentFlag: { enabled: true, killSwitch: true } },
  },
  {
    label: "parent-allowlist",
    scopes: [CANDIDATE_SCOPE],
    capturedAtMs: NOW,
    policy: {
      parentFlag: { enabled: false, killSwitch: false },
      parentAllowlisted: true,
    },
  },
  {
    label: "automatic-kill",
    scopes: [CANDIDATE_SCOPE],
    capturedAtMs: NOW,
    policy: { automaticFlag: { enabled: true, killSwitch: true } },
  },
  {
    label: "automatic-allowlist",
    scopes: [CANDIDATE_SCOPE],
    capturedAtMs: NOW,
    policy: {
      automaticFlag: { enabled: false, killSwitch: false },
      automaticAllowlisted: true,
    },
  },
  {
    label: "missing-profile",
    scopes: [CANDIDATE_SCOPE],
    capturedAtMs: NOW,
    policy: { profile: null },
  },
  {
    label: "profile-opted-out",
    scopes: [CANDIDATE_SCOPE],
    capturedAtMs: NOW,
    policy: { profile: { automaticCheckinsEnabled: true, optedOut: true } },
  },
  {
    label: "automatic-preference-off",
    scopes: [CANDIDATE_SCOPE],
    capturedAtMs: NOW,
    policy: { profile: { automaticCheckinsEnabled: false, optedOut: false } },
  },
  {
    label: "unhealthy-enrollment",
    scopes: [CANDIDATE_SCOPE],
    capturedAtMs: NOW,
    enrollment: { health: "degraded" },
  },
  { label: "admitted", scopes: [CANDIDATE_SCOPE], capturedAtMs: NOW },
];

const clockFixtures = [
  ["valid", 100, 100, 0],
  ["negative-zero", -0, 0, 0],
  ["captured-negative", -1, 0, 0],
  ["captured-fraction", 0.5, 1, 0],
  ["captured-nan", Number.NaN, 1, 0],
  ["captured-infinity", Number.POSITIVE_INFINITY, 1, 0],
  ["captured-unsafe", Number.MAX_SAFE_INTEGER + 1, Number.MAX_SAFE_INTEGER, 1],
  ["now-negative", 0, -1, 0],
  ["tolerance-negative", 0, 0, -1],
  ["tolerance-fraction", 0, 0, 0.5],
  ["future-inclusive", 60_000, 0, 60_000],
  ["future-beyond", 60_001, 0, 60_000],
  ["expiry-before", 1, RETENTION, 0],
  ["expiry-inclusive", 0, RETENTION, 0],
];

// emit the complete exact-source protocol in stable fixture order
const emit = async () => {
  const observations = [];
  // classify malformed and boundary clocks directly through the shared helper
  for (const [label, captured, now, tolerance] of clockFixtures) {
    observations.push(
      `clock-${label}|${classifyAutomaticCandidateServerTimeV1(captured, now, tolerance)}`
    );
  }
  // apply every policy fixture through the extracted service function
  for (const fixture of fixtures) {
    observations.push(await fixtureToken(fixture));
  }
  process.stdout.write(`${observations.join("\n")}\n`);
};

// accept only the checker's explicit emission mode
if (process.argv.length !== 3 || process.argv[2] !== "--emit") {
  throw new Error("usage: native_candidate_service_admission_oracle.cjs --emit");
}

emit().catch((error) => {
  process.stderr.write(`${error instanceof Error ? error.stack : String(error)}\n`);
  process.exitCode = 1;
});
