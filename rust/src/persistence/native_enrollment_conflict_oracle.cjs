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

/** Extract one exact current TypeScript block or reject source drift. */
const sliceBetween = (source, startMarker, endMarker) => {
  const start = source.indexOf(startMarker);
  const end = source.indexOf(endMarker, start);
  // reject missing or reordered exact-source boundaries
  if (start < 0 || end < 0 || end <= start) {
    throw new Error(
      `native enrollment conflict source drifted: ${startMarker}`
    );
  }
  return source.slice(start, end);
};

const projectionSource = `
const LEADERBOARDS_FLAG = "leaderboards";
const AUTOMATIC_LEADERBOARD_CHECKINS_FLAG = "automaticLeaderboardCheckins";
${sliceBetween(policySource, "const MAX_SAFE_POLICY_GENERATION", "export interface LeaderboardAutomaticPolicyLockOptions")}

let fixture;
let currentSubject;
const automaticFlag = {
  /** Read the current subject's locked raw generation. */
  get serverPolicyGeneration() {
    return fixture.policies[currentSubject].generation;
  },
  /** Capture one exact per-subject generation update. */
  update: async (changes) => {
    fixture.generationUpdates.push(
      currentSubject + ":" + changes.serverPolicyGeneration
    );
  },
};
/** Record one global feature lock and return the synthetic row. */
const lockFeatureFlag = async (name) => {
  fixture.lockTrace.push(
    name === LEADERBOARDS_FLAG ? "parent" : "automatic"
  );
  return name === LEADERBOARDS_FLAG ? {} : automaticFlag;
};
/** Record one subject-bound allowlist read under both feature locks. */
const isAllowlisted = async (name, subject) => {
  // begin one observed policy sequence at the parent admission read
  if (name === LEADERBOARDS_FLAG) {
    currentSubject = subject;
    fixture.subjects.push(subject);
  }
  fixture.lockTrace.push(
    name === LEADERBOARDS_FLAG ? "parent_allowlist" : "automatic_allowlist"
  );
  return false;
};
/** Record the profile lock and inject the selected callback failure. */
const lockProfile = async (subject) => {
  fixture.lockTrace.push("profile");
  // fail only the selected subject's callback
  if (fixture.failProfileSubject === subject) {
    throw new Error("callback_" + subject);
  }
  return null;
};
const LeaderboardAutomaticEnrollment = {
  /** Capture the exact source query ordering and return every subject row. */
  findAll: async (query) => {
    fixture.lockTrace.push(
      "enrollment:" + query.order[0][0] + ":" + query.order[0][1]
    );
    return fixture.policies[query.where.subject].rows;
  },
};
/** Preserve the source's unrequested receipt-lock no-op. */
const lockReceipts = async () => [];
/** Preserve the source's unrequested presence-lock no-op. */
const lockPresences = async () => [];
/** Preserve the source's unrequested check-in-lock no-op. */
const lockCheckins = async () => [];

${sliceBetween(policySource, "// lock enrollments after the profile", "// lock receipts after their enrollment rows")}
${sliceBetween(policySource, "/** locks policy state in the one global order */", "/** runs one retry-bounded policy-linearized database transaction */")}
${sliceBetween(policySource, "// normalize one bigint-backed generation", "// apply kill-before-global-before-allowlist precedence")}
${sliceBetween(enrollmentSource, "// revoke one locked enrollment", "// retire one newly observed expired enrollment")}

const db = {
  /** Run the helper's one direct transaction without retrying. */
  transaction: async (callback) => {
    fixture.attempts += 1;
    try {
      const result = await callback({
        id: fixture.attempts,
        LOCK: { UPDATE: "update" },
      });
      // inject one unknown commit result after all callback effects
      if (fixture.commitError) {
        throw fixture.commitError;
      }
      fixture.commits += 1;
      return result;
    } catch (error) {
      fixture.aborts += 1;
      throw error;
    }
  },
};

/** Replace only the active connection-free fixture. */
const setFixture = (value) => {
  fixture = value;
  currentSubject = undefined;
};

${sliceBetween(enrollmentSource, "// revoke ambiguous token matches atomically", "/** authenticates one scoped current or bounded predecessor bearer */")}

module.exports = {
  revokeConflictingTokenMatches,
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

// reject a syntactically invalid exact-source extraction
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
  WeakSet,
  module: moduleRecord,
  exports: moduleRecord.exports,
});
const helpers = moduleRecord.exports;
const NOW_MS = 1_800_000_000_000;
const EMOJI_SUBJECT = "auth0|😀";
const PRIVATE_USE_SUBJECT = "auth0|\ue000";
const ID_A = "123e4567-e89b-12d3-a456-426614174000";
const ID_B = "223e4567-e89b-12d3-a456-426614174000";
const ID_C = "323e4567-e89b-12d3-a456-426614174000";
const ID_OTHER = "423e4567-e89b-12d3-a456-426614174000";

/** Create one synthetic locked enrollment row. */
const row = (fixture, enrollmentId, revoked = false) => ({
  enrollmentId,
  revokedAt: revoked ? new Date(NOW_MS - 1) : null,
  /** Capture the exact shared first-revocation fields. */
  update: async (changes) => {
    fixture.updates.push(
      [
        enrollmentId,
        String(changes.detectorEnabled),
        changes.health,
        changes.healthUpdatedAt.getTime(),
        changes.revokedAt.getTime(),
      ].join(":")
    );
  },
});

/** Create one connection-free transaction fixture and its source arguments. */
const createFixture = ({
  commitError,
  conflicts = [],
  failProfileSubject,
  policies = {},
} = {}) => {
  const fixture = {
    aborts: 0,
    attempts: 0,
    commitError,
    commits: 0,
    failProfileSubject,
    generationUpdates: [],
    lockTrace: [],
    policies: {},
    subjects: [],
    updates: [],
  };
  // materialize each explicit subject policy without a database connection
  for (const [subject, policy] of Object.entries(policies)) {
    fixture.policies[subject] = {
      generation: policy.generation,
      rows: policy.rows.map(([enrollmentId, revoked]) =>
        row(fixture, enrollmentId, revoked)
      ),
    };
  }
  return { conflicts, fixture };
};

/** Render one exact helper result and its atomic effects. */
const caseToken = async (name, options) => {
  const { conflicts, fixture } = createFixture(options);
  helpers.setFixture(fixture);
  let outcome;
  try {
    const result = await helpers.revokeConflictingTokenMatches(
      conflicts,
      new Date(NOW_MS)
    );
    outcome = `result:${result}`;
  } catch (error) {
    outcome = `error:${error.message}`;
  }
  return `${name}=${outcome};attempts:${fixture.attempts};subjects:${fixture.subjects.join(
    ">"
  )};locks:${fixture.lockTrace.join(">")};updates:${fixture.updates.join(
    ">"
  )};generations:${fixture.generationUpdates.join(
    ">"
  )};aborts:${fixture.aborts};commits:${fixture.commits}`;
};

/** Execute multi-subject, failure and generation edge fixtures. */
const buildLines = async () => [
  await caseToken("empty"),
  await caseToken("multi", {
    conflicts: [
      { enrollmentId: ID_A, subject: PRIVATE_USE_SUBJECT },
      { enrollmentId: ID_B, subject: EMOJI_SUBJECT },
      { enrollmentId: ID_C, subject: EMOJI_SUBJECT },
      { enrollmentId: ID_B, subject: EMOJI_SUBJECT },
    ],
    policies: {
      [PRIVATE_USE_SUBJECT]: {
        generation: 20,
        rows: [[ID_A, false]],
      },
      [EMOJI_SUBJECT]: {
        generation: 8,
        rows: [
          [ID_B, false],
          [ID_C, false],
          [ID_OTHER, false],
        ],
      },
    },
  }),
  await caseToken("unchanged-last", {
    conflicts: [
      { enrollmentId: ID_A, subject: "a" },
      { enrollmentId: ID_B, subject: "b" },
    ],
    policies: {
      a: { generation: 7, rows: [[ID_A, false]] },
      b: { generation: 12, rows: [[ID_B, true]] },
    },
  }),
  await caseToken("callback-second", {
    conflicts: [
      { enrollmentId: ID_A, subject: "a" },
      { enrollmentId: ID_B, subject: "b" },
    ],
    failProfileSubject: "b",
    policies: {
      a: { generation: 7, rows: [[ID_A, false]] },
      b: { generation: 12, rows: [[ID_B, false]] },
    },
  }),
  await caseToken("commit-40001", {
    commitError: Object.assign(new Error("commit_40001"), { code: "40001" }),
    conflicts: [{ enrollmentId: ID_A, subject: "a" }],
    policies: { a: { generation: 7, rows: [[ID_A, false]] } },
  }),
  await caseToken("invalid-generation", {
    conflicts: [{ enrollmentId: ID_A, subject: "a" }],
    policies: { a: { generation: "invalid", rows: [[ID_A, false]] } },
  }),
  await caseToken("max-generation", {
    conflicts: [{ enrollmentId: ID_A, subject: "a" }],
    policies: {
      a: { generation: Number.MAX_SAFE_INTEGER, rows: [[ID_A, false]] },
    },
  }),
];

/** Emit only the closed exact-source protocol requested by the checker. */
const main = async () => {
  const lines = await buildLines();
  // reject accidental exact-source fixture loss
  if (lines.length !== 7) {
    throw new Error(
      `native enrollment conflict fixture count drifted: ${lines.length}`
    );
  }
  // separate protocol emission from the standalone summary
  if (process.argv.includes("--emit")) {
    process.stdout.write(`${lines.join("\n")}\n`);
  } else {
    process.stdout.write(
      `native enrollment conflict oracle: ${lines.length} exact-source cases passed\n`
    );
  }
};

// report any closed-oracle harness failure without changing its details
main().catch((error) => {
  process.stderr.write(`${error.stack || error}\n`);
  process.exitCode = 1;
});
