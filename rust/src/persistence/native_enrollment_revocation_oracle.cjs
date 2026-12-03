"use strict";

const fs = require("node:fs");
const process = require("node:process");
const vm = require("node:vm");
const ts = require("typescript");

const enrollmentSource = fs.readFileSync(
  "server/services/leaderboardAutomaticEnrollment.ts",
  "utf8"
);
const policySource = fs.readFileSync(
  "server/lib/leaderboardAutomaticPolicy.ts",
  "utf8"
);

/** Extract one exact current TypeScript block or fail closed on source drift. */
const sliceBetween = (source, startMarker, endMarker) => {
  const start = source.indexOf(startMarker);
  const end = source.indexOf(endMarker, start);
  // refuse a partial or reordered source extraction
  if (start < 0 || end < 0 || end <= start) {
    throw new Error(
      `native enrollment revocation source boundary drifted: ${startMarker}`
    );
  }
  return source.slice(start, end);
};

const projectionSource = `
${sliceBetween(enrollmentSource, "const UUID_PATTERN =", "const BASE64URL_32_BYTE_PATTERN")}
${sliceBetween(enrollmentSource, "export class AutomaticEnrollmentError", "/** authenticated enrollment application identity */")}
${sliceBetween(enrollmentSource, "const isUuid =", "// validate one canonical installation nonce")}
const LEADERBOARDS_FLAG = "leaderboards";
const AUTOMATIC_LEADERBOARD_CHECKINS_FLAG = "automaticLeaderboardCheckins";
${sliceBetween(policySource, "export const LEADERBOARD_AUTOMATIC_TRANSACTION_MAX_ATTEMPTS", "const MAX_SAFE_POLICY_GENERATION")}
${sliceBetween(policySource, "const MAX_SAFE_POLICY_GENERATION", "export interface LeaderboardAutomaticPolicyLockOptions")}
${sliceBetween(policySource, "// match only postgres transaction rollback states", "// lock one feature row deterministically")}

let fixture;
/** Record one ordered synthetic persistence effect. */
const record = (value) => fixture.trace.push(value);
/** Return the fixture feature row after recording global lock order. */
const lockFeatureFlag = async (name) => {
  record(name === LEADERBOARDS_FLAG ? "parent" : "automatic");
  return name === LEADERBOARDS_FLAG ? {} : fixture.automaticFlag;
};
/** Record one subject allowlist read under the feature locks. */
const isAllowlisted = async (name) => {
  record(name === LEADERBOARDS_FLAG ? "parent_allowlist" : "automatic_allowlist");
  return false;
};
/** Record the optional subject profile lock and inject callback failures. */
const lockProfile = async () => {
  record("profile");
  // inject one callback rollback state at the exact profile-lock point
  if (fixture.profileFailures.length !== 0) {
    throw fixture.profileFailures.shift();
  }
  return null;
};
/** Return the current attempt's exact subject-owned enrollment rows. */
const lockEnrollments = async () => {
  record("enrollment");
  return fixture.enrollments;
};
/** Preserve the source's unrequested receipt-lock no-op. */
const lockReceipts = async () => [];
/** Preserve the source's unrequested presence-lock no-op. */
const lockPresences = async () => [];
/** Preserve the source's unrequested check-in-lock no-op. */
const lockCheckins = async () => [];

${sliceBetween(policySource, "/** locks policy state in the one global order */", "/** runs one retry-bounded policy-linearized database transaction */")}

const db = {
  /** Run one rollback-isolated callback and optional commit failure. */
  transaction: async (callback) => {
    fixture.attempts += 1;
    fixture.enrollments = fixture.makeEnrollments();
    fixture.automaticFlag = fixture.makeAutomaticFlag();
    try {
      const value = await callback({ id: fixture.attempts, LOCK: { UPDATE: "update" } });
      // simulate a database-reported commit failure after the callback completes
      if (fixture.commitFailures.length !== 0) {
        throw fixture.commitFailures.shift();
      }
      return value;
    } catch (error) {
      fixture.aborts += 1;
      throw error;
    }
  },
};

/** Replace only the active connection-free fixture. */
const setFixture = (value) => {
  fixture = value;
};

${sliceBetween(policySource, "/** runs one retry-bounded policy-linearized database transaction */", "/** acquires presence then check-in proof locks after receipt creation */")}
${sliceBetween(policySource, "// normalize one bigint-backed generation", "// apply kill-before-global-before-allowlist precedence")}
${sliceBetween(enrollmentSource, "// select one locked enrollment", "// retire one newly observed expired enrollment")}
${sliceBetween(enrollmentSource, "/** revokes one auth0-owned or authenticated native enrollment */", "/** disables every auth0-owned automatic enrollment without rollout admission */")}

module.exports = {
  AutomaticEnrollmentError,
  revokeAutomaticEnrollment,
  setFixture,
};
`;

const transpiled = ts.transpileModule(projectionSource, {
  compilerOptions: {
    module: ts.ModuleKind.CommonJS,
    target: ts.ScriptTarget.ES2022,
  },
  reportDiagnostics: true,
});

// fail before execution when the exact extraction is no longer syntactically valid
if (transpiled.diagnostics?.length) {
  throw new Error(
    ts.formatDiagnosticsWithColorAndContext(transpiled.diagnostics, {
      getCanonicalFileName: (fileName) => fileName,
      getCurrentDirectory: () => process.cwd(),
      getNewLine: () => "\n",
    })
  );
}

const moduleRecord = { exports: {} };
vm.runInNewContext(transpiled.outputText, {
  Error,
  Number,
  RegExp,
  WeakSet,
  module: moduleRecord,
  exports: moduleRecord.exports,
});
const helpers = moduleRecord.exports;
const ID = "123e4567-e89b-12d3-a456-426614174000";
const NOW_MS = 1_800_000_000_000;

/** Create one rollback-isolated synthetic transaction state. */
const createFixture = ({
  commitFailures = [],
  generation = 11,
  profileFailures = [],
  revoked = false,
  row = true,
} = {}) => {
  const trace = [];
  const enrollmentUpdates = [];
  const generationUpdates = [];
  /** Create one fresh enrollment row for a transaction attempt. */
  const makeEnrollment = () => ({
    enrollmentId: ID,
    revokedAt: revoked ? new Date(NOW_MS - 1) : null,
    /** Capture the exact first-revocation update. */
    update: async (changes) => {
      enrollmentUpdates.push({
        detectorEnabled: changes.detectorEnabled,
        health: changes.health,
        healthUpdatedAt: changes.healthUpdatedAt.getTime(),
        revokedAt: changes.revokedAt.getTime(),
      });
    },
  });
  const value = {
    aborts: 0,
    attempts: 0,
    automaticFlag: undefined,
    commitFailures: [...commitFailures],
    enrollments: [],
    enrollmentUpdates,
    generationUpdates,
    /** Create one fresh automatic flag for a transaction attempt. */
    makeAutomaticFlag: () => ({
      serverPolicyGeneration: generation,
      /** Capture one monotonic generation update. */
      update: async (changes) => {
        generationUpdates.push(changes.serverPolicyGeneration);
      },
    }),
    /** Create only the requested owned enrollment rows. */
    makeEnrollments: () => (row ? [makeEnrollment()] : []),
    profileFailures: [...profileFailures],
    trace,
  };
  return value;
};

/** Render the exact public result or fixed source error. */
const outcomeToken = async (enrollmentId, options) => {
  const fixture = createFixture(options);
  helpers.setFixture(fixture);
  try {
    const result = await helpers.revokeAutomaticEnrollment(
      "auth0|subject",
      enrollmentId,
      new Date(NOW_MS)
    );
    return {
      fixture,
      outcome: `result:${result.revoked}:${result.serverPolicyGeneration}`,
    };
  } catch (error) {
    // retain fixed service errors separately from synthetic driver failures
    if (error instanceof helpers.AutomaticEnrollmentError) {
      return { fixture, outcome: `error:${error.code}:${error.status}` };
    }
    return { fixture, outcome: `error:${error.message}` };
  }
};

/** Summarize only transaction effects shared with the Rust projection. */
const caseToken = async (name, enrollmentId, options) => {
  const { fixture, outcome } = await outcomeToken(enrollmentId, options);
  return `${name}=${outcome};attempts:${fixture.attempts};locks:${fixture.trace.join(
    ">"
  )};enrollment_updates:${fixture.enrollmentUpdates.length};generation_updates:${fixture.generationUpdates.length};aborts:${fixture.aborts}`;
};

/** Execute exact source cases that fix service ordering and retry decisions. */
const buildLines = async () => [
  await caseToken("invalid", "not-a-uuid"),
  await caseToken("active", ID),
  await caseToken("already", ID, { revoked: true }),
  await caseToken("missing-invalid-generation", ID, {
    generation: "invalid",
    row: false,
  }),
  await caseToken("active-invalid-generation", ID, { generation: "invalid" }),
  await caseToken("already-invalid-generation", ID, {
    generation: "invalid",
    revoked: true,
  }),
  await caseToken("active-max-generation", ID, {
    generation: Number.MAX_SAFE_INTEGER,
  }),
  await caseToken("callback-40001", ID, {
    profileFailures: [{ code: "40001", message: "serialization" }],
  }),
  await caseToken("callback-40P01", ID, {
    profileFailures: [{ code: "40P01", message: "deadlock" }],
  }),
  await caseToken("commit-40001", ID, {
    commitFailures: [{ code: "40001", message: "serialization" }],
  }),
  await caseToken("commit-unknown", ID, {
    commitFailures: [new Error("unknown_commit")],
  }),
];

/** Emit only the closed exact-source protocol requested by the checker. */
const main = async () => {
  const lines = await buildLines();
  // reject accidental fixture loss before reporting a passing oracle
  if (lines.length !== 11) {
    throw new Error(
      `native enrollment revocation fixture count drifted: ${lines.length}`
    );
  }
  // separate protocol emission from the human-readable standalone result
  if (process.argv.includes("--emit")) {
    process.stdout.write(`${lines.join("\n")}\n`);
  } else {
    process.stdout.write(
      `native enrollment revocation oracle: ${lines.length} exact-source cases passed\n`
    );
  }
};

// report any closed-oracle harness failure without changing its details
main().catch((error) => {
  process.stderr.write(`${error.stack || error}\n`);
  process.exitCode = 1;
});
