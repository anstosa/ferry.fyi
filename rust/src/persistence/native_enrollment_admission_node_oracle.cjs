"use strict";

const fs = require("node:fs");
const process = require("node:process");
const ts = require("typescript");
const vm = require("node:vm");

const enrollmentSource = fs.readFileSync(
  "server/services/leaderboardAutomaticEnrollment.ts",
  "utf8"
);
const policySource = fs.readFileSync(
  "server/lib/leaderboardAutomaticPolicy.ts",
  "utf8"
);
const enrollmentFile = ts.createSourceFile(
  "leaderboardAutomaticEnrollment.ts",
  enrollmentSource,
  ts.ScriptTarget.ESNext,
  true,
  ts.ScriptKind.TS
);
const policyFile = ts.createSourceFile(
  "leaderboardAutomaticPolicy.ts",
  policySource,
  ts.ScriptTarget.ESNext,
  true,
  ts.ScriptKind.TS
);

// find one variable statement by its declared identifier
const variableStatement = (sourceFile, name) => {
  let found;
  const visit = (node) => {
    if (
      ts.isVariableStatement(node) &&
      node.declarationList.declarations.some(
        (declaration) => declaration.name.getText(sourceFile) === name
      )
    ) {
      found = node.getText(sourceFile);
      return;
    }
    ts.forEachChild(node, visit);
  };
  visit(sourceFile);
  return found;
};

let lockedCallbackBody;
// select the actual policy-lock callback containing the digest decision
const findLockedCallback = (node) => {
  if (
    ts.isArrowFunction(node) &&
    ts.isBlock(node.body) &&
    node.parameters[0]?.name.getText(enrollmentFile) === "policy" &&
    node.body.getText(enrollmentFile).includes("const currentMatch")
  ) {
    lockedCallbackBody = node.body.getText(enrollmentFile);
    return;
  }
  ts.forEachChild(node, findLockedCallback);
};
findLockedCallback(enrollmentFile);

const generationMaximum = variableStatement(
  policyFile,
  "MAX_SAFE_POLICY_GENERATION"
);
const generationParser = variableStatement(policyFile, "policyGenerationNumber");
const generationReader = variableStatement(policyFile, "getServerPolicyGeneration");

// fail closed before compiling a changed or partial source closure
if (
  !enrollmentSource.includes(
    "export const authenticateAutomaticEnrollmentBearer"
  ) ||
  !lockedCallbackBody ||
  !generationMaximum ||
  !generationParser ||
  !generationReader
) {
  throw new Error("native enrollment admission source boundaries drifted");
}

const projectionSource = `
${generationMaximum}
${generationParser}
${generationReader}
class ExpiryObservationSignal extends Error {
  constructor(command) {
    super("observe expiry");
    this.command = command;
  }
}
const findLockedEnrollment = (policy, enrollmentId) =>
  policy.enrollments.find((enrollment) => enrollment.enrollmentId === enrollmentId);
let limiterCalls = 0;
const enrollmentLimiterDigest = () => {
  limiterCalls += 1;
  return "${"d".repeat(64)}";
};
const observeAutomaticEnrollmentExpiry = async (enrollment, _policy, now) => {
  throw new ExpiryObservationSignal({
    enrollmentId: enrollment.enrollmentId,
    expectedTokenExpiresAt: enrollment.tokenExpiresAt.getTime(),
    observedAt: now.getTime(),
  });
};
const executeLockedAdmission = async (fixture) => {
  limiterCalls = 0;
  const policy = {
    automaticFlag: { serverPolicyGeneration: fixture.generation },
    enrollments: fixture.enrollment ? [fixture.enrollment] : [],
  };
  const match = { enrollmentId: fixture.enrollmentId };
  const runtime = { now: new Date(fixture.now), pepper: "unused" };
  const digest = fixture.digest;
  const requiredScope = fixture.requiredScope;
  try {
    const result = await (async () => ${lockedCallbackBody})();
    return { limiterCalls, result };
  } catch (error) {
    if (error instanceof ExpiryObservationSignal) {
      return { command: error.command, limiterCalls };
    }
    return {
      error: error instanceof Error ? error.message : "unknown",
      limiterCalls,
    };
  }
};
module.exports = { executeLockedAdmission };
`;
const transpiled = ts.transpileModule(projectionSource, {
  compilerOptions: {
    module: ts.ModuleKind.CommonJS,
    target: ts.ScriptTarget.ES2022,
  },
  reportDiagnostics: true,
});

// reject syntax diagnostics instead of running a changed extraction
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
  Date,
  Error,
  Number,
  exports: moduleRecord.exports,
  module: moduleRecord,
});
const { executeLockedAdmission } = moduleRecord.exports;

const CURRENT = "a".repeat(64);
const PREDECESSOR = "b".repeat(64);
const OTHER = "c".repeat(64);
const ALL_SCOPES = [
  "automatic-checkins:config:read",
  "automatic-checkins:status:read",
  "automatic-checkins:candidates:write",
  "automatic-checkins:enrollment:revoke",
];
const STATUS_SCOPE = ["automatic-checkins:status:read"];

// construct the canonical locked enrollment fixture
const enrollment = () => ({
  currentTokenDigest: CURRENT,
  enrollmentId: "00000000-0000-4000-8000-000000000001",
  platform: "android",
  predecessorAcknowledgedAt: null,
  predecessorTokenDigest: PREDECESSOR,
  predecessorValidUntil: new Date(1_500),
  revokedAt: null,
  scopes: [...ALL_SCOPES],
  subject: "auth0|isolated",
  tokenExpiresAt: new Date(2_000),
});

// encode one exact callback result or intercepted expiry command
const decisionToken = (observed) => {
  let decision;
  if (observed.command) {
    decision = `observe-expiry;enrollment=${observed.command.enrollmentId};expires=${observed.command.expectedTokenExpiresAt};at=${observed.command.observedAt}`;
  } else if (observed.error) {
    decision = "policy-error:invalid-generation";
  } else if (!observed.result.authenticated) {
    decision = `denied;outcome=${observed.result.outcome};generation=${observed.result.serverPolicyGeneration}`;
  } else {
    const context = observed.result.context;
    decision = `authenticated;enrollment=${context.enrollmentId};limiter=${context.enrollmentLimiterDigest};platform=${context.platform};scopes=${context.scopes.join(",")};generation=${context.serverPolicyGeneration};subject=${context.subject}`;
  }
  return `${decision};limiter-calls=${observed.limiterCalls}`;
};

// evaluate one source callback fixture after applying its locked-state mutation
const evaluate = async (name) => {
  let row = enrollment();
  let selected = row;
  let digest = CURRENT;
  let requiredScope = "automatic-checkins:status:read";
  let generation = 5;
  // mutate only the locked fact selected by this named case
  switch (name) {
    case "valid-current":
      break;
    case "valid-current-before-expiry":
      row.tokenExpiresAt = new Date(1_001);
      break;
    case "valid-current-malformed-predecessor":
      row.predecessorTokenDigest = "invalid";
      break;
    case "expired-current-equality":
      row.tokenExpiresAt = new Date(1_000);
      break;
    case "expired-current-before-predecessor":
      row.tokenExpiresAt = new Date(1_000);
      row.predecessorTokenDigest = CURRENT;
      break;
    case "valid-predecessor":
      digest = PREDECESSOR;
      break;
    case "expired-predecessor-equality":
      digest = PREDECESSOR;
      row.predecessorValidUntil = new Date(1_000);
      break;
    case "expired-predecessor-past":
      digest = PREDECESSOR;
      row.predecessorValidUntil = new Date(999);
      break;
    case "expired-predecessor-acknowledged":
      digest = PREDECESSOR;
      row.predecessorAcknowledgedAt = new Date(900);
      break;
    case "expired-predecessor-missing-until":
      digest = PREDECESSOR;
      row.predecessorValidUntil = null;
      break;
    case "valid-predecessor-despite-current-expiry":
      digest = PREDECESSOR;
      row.tokenExpiresAt = new Date(1_000);
      break;
    case "denied-missing":
      selected = null;
      break;
    case "denied-revoked-current":
      row.revokedAt = new Date(900);
      break;
    case "denied-revoked-unmatched":
      row.revokedAt = new Date(900);
      digest = OTHER;
      break;
    case "denied-unmatched":
      digest = OTHER;
      break;
    case "denied-scope-current":
      row.scopes = [...STATUS_SCOPE];
      requiredScope = "automatic-checkins:candidates:write";
      break;
    case "denied-scope-predecessor":
      row.scopes = [...STATUS_SCOPE];
      digest = PREDECESSOR;
      requiredScope = "automatic-checkins:candidates:write";
      break;
    case "policy-generation-negative":
      generation = -1;
      break;
    case "policy-generation-fraction":
      generation = 1.5;
      break;
    case "policy-generation-unsafe":
      generation = Number.MAX_SAFE_INTEGER + 1;
      break;
    case "policy-generation-nan":
      generation = Number.NaN;
      break;
    case "observe-expiry-before-invalid-generation":
      generation = Number.NaN;
      row.tokenExpiresAt = new Date(1_000);
      break;
    case "valid-generation-negative-zero":
      generation = -0;
      break;
    case "valid-generation-maximum":
      generation = Number.MAX_SAFE_INTEGER;
      break;
    case "observe-expiry-at-maximum":
      generation = Number.MAX_SAFE_INTEGER;
      row.tokenExpiresAt = new Date(1_000);
      break;
    default:
      throw new Error(`unknown fixture ${name}`);
  }
  const observed = await executeLockedAdmission({
    digest,
    enrollment: selected,
    enrollmentId: row.enrollmentId,
    generation,
    now: 1_000,
    requiredScope,
  });
  return `${name}=${decisionToken(observed)}`;
};

const names = [
  "valid-current",
  "valid-current-before-expiry",
  "valid-current-malformed-predecessor",
  "expired-current-equality",
  "expired-current-before-predecessor",
  "valid-predecessor",
  "expired-predecessor-equality",
  "expired-predecessor-past",
  "expired-predecessor-acknowledged",
  "expired-predecessor-missing-until",
  "valid-predecessor-despite-current-expiry",
  "denied-missing",
  "denied-revoked-current",
  "denied-revoked-unmatched",
  "denied-unmatched",
  "denied-scope-current",
  "denied-scope-predecessor",
  "policy-generation-negative",
  "policy-generation-fraction",
  "policy-generation-unsafe",
  "policy-generation-nan",
  "observe-expiry-before-invalid-generation",
  "valid-generation-negative-zero",
  "valid-generation-maximum",
  "observe-expiry-at-maximum",
];

// run sequentially because the extracted closure uses one instrumented digest adapter
const run = async () => {
  const lines = [];
  // preserve stable fixture order and isolate the adapter call count
  for (const name of names) {
    lines.push(await evaluate(name));
  }
  // reject accidental fixture loss before reporting success
  if (lines.length !== 25) {
    throw new Error(`native enrollment admission fixture drift: ${lines.length}`);
  }
  // emit raw rows only for the isolated differential checker
  if (process.argv.includes("--emit")) {
    process.stdout.write(`${lines.join("\n")}\n`);
    return;
  }
  process.stdout.write(
    `native enrollment admission oracle: ${lines.length} locked cases passed\n`
  );
};

run();
