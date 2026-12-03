"use strict";

const fs = require("node:fs");
const process = require("node:process");
const vm = require("node:vm");
const ts = require("typescript");

const contractSource = fs.readFileSync(
  "shared/lib/leaderboardAutomaticContracts.ts",
  "utf8"
);
const leaderboardsSource = fs.readFileSync(
  "shared/contracts/leaderboards.ts",
  "utf8"
);
const controllerSource = fs.readFileSync(
  "server/controllers/api/leaderboardAutomaticNative.ts",
  "utf8"
);

// extract one exact top-level declaration by its stable start and next marker
const between = (source, start, end, label) => {
  const startIndex = source.indexOf(start);
  const endIndex = source.indexOf(end, startIndex);
  // reject source drift before compiling any selected block
  if (startIndex < 0 || endIndex < 0) {
    throw new Error(`missing ${label} source boundaries`);
  }
  return source.slice(startIndex, endIndex);
};

const schemaDeclaration = leaderboardsSource.match(
  /^export const AUTOMATIC_CHECKIN_SCHEMA_VERSION = .*;$/mu
)?.[0];
const outcomesDeclaration = between(
  leaderboardsSource,
  "export const AUTOMATIC_CHECKIN_OUTCOMES = [",
  "export type AutomaticCheckinOutcome",
  "outcome declaration"
);

// fail closed when the generated schema declarations drift
if (!schemaDeclaration) {
  throw new Error("missing automatic check-in schema declaration");
}

const sharedHelpers = between(
  contractSource,
  "const UINT32_MAX = ",
  "// parse aggregate enrollment status",
  "shared response parser"
);
const sharedProjection = `${schemaDeclaration}\n${outcomesDeclaration}\n${sharedHelpers}\nmodule.exports = { AUTOMATIC_CHECKIN_OUTCOMES, parseAutomaticCheckinResponseV1 };`;
const sharedTranspiled = ts.transpileModule(sharedProjection, {
  compilerOptions: {
    module: ts.ModuleKind.CommonJS,
    target: ts.ScriptTarget.ES2022,
  },
  reportDiagnostics: true,
});

// reject syntax diagnostics instead of testing a changed extraction
if (sharedTranspiled.diagnostics?.length) {
  throw new Error(
    ts.formatDiagnosticsWithColorAndContext(sharedTranspiled.diagnostics, {
      getCanonicalFileName: (fileName) => fileName,
      getCurrentDirectory: () => process.cwd(),
      getNewLine: () => "\n",
    })
  );
}

const sharedModule = { exports: {} };
vm.runInNewContext(sharedTranspiled.outputText, {
  module: sharedModule,
  exports: sharedModule.exports,
  Set,
});
const { AUTOMATIC_CHECKIN_OUTCOMES, parseAutomaticCheckinResponseV1 } =
  sharedModule.exports;

const controllerRetryable = between(
  controllerSource,
  "const RETRYABLE_OUTCOMES = new Set<AutomaticCheckinOutcome>([",
  "// recognize the candidate wire route",
  "controller retryable outcomes"
);
const candidateRequest = between(
  controllerSource,
  "const isCandidateRequest = (request: Request): boolean =>",
  "// map boundary failures into the candidate contract",
  "candidate request selector"
);
const candidateOutcome = between(
  controllerSource,
  "const candidateOutcomeFor = (",
  "// apply the native cache boundary",
  "candidate outcome selector"
);
const safeGeneration = between(
  controllerSource,
  "const safePolicyGeneration = (",
  "// parse one exact revoke result",
  "safe policy generation"
);
const candidateFailure = between(
  controllerSource,
  "const sendCandidateFailure = (",
  "// send a detail-free native error",
  "candidate failure projection"
);
const nativeFailure = between(
  controllerSource,
  "const sendNativeError = (",
  "// read one strict bearer token",
  "native failure projections"
);
const handlerContainer = between(
  controllerSource,
  "  // run one candidate request",
  "  // run one self-revocation request",
  "candidate handler"
);
const handlerStart = handlerContainer.indexOf(
  "    const authentication = requestContext(request);"
);
const handlerEnd = handlerContainer.lastIndexOf("\n  };");

// require the exact current handler body before wrapping it with inert dependencies
if (handlerStart < 0 || handlerEnd < 0) {
  throw new Error("candidate handler body boundaries drifted");
}
const handlerBody = handlerContainer.slice(handlerStart, handlerEnd);
const nativeErrorHandler = between(
  controllerSource,
  "  // normalize parser and application failures",
  "  router.use(nativeErrorHandler);",
  "native error handler"
);
const controllerProjection = `${schemaDeclaration}\n${controllerRetryable}\n${candidateRequest}\n${candidateOutcome}\n${safeGeneration}\nconst applyNativeHeaders = () => {};\n${candidateFailure}\n${nativeFailure}\n
const projectCandidateResponse = async (body, authenticationServerPolicyGeneration) => {
  let selected = null;
  const response = {
    status(status) {
      selected = { status, body: null };
      return this;
    },
    json(projectedBody) {
      selected.body = projectedBody;
      return this;
    },
  };
  const request = { body: null };
  const requestContext = () => ({
    serverPolicyGeneration: authenticationServerPolicyGeneration,
  });
  const dependencies = { handleCandidate: async () => body };
  const handler = async () => {
${handlerBody}
  };
  await handler();
  return selected;
};
const authenticationContexts = new WeakMap();
${nativeErrorHandler}
// project one exact rejected candidate handler through the native error boundary
const projectCandidateFailure = async (authenticationServerPolicyGeneration, status) => {
  let selected = null;
  const response = {
    status(status) {
      selected = { status, body: null };
      return this;
    },
    json(projectedBody) {
      selected.body = projectedBody;
      return this;
    },
  };
  const request = { body: null, method: "POST", path: "/candidates" };
  const requestContext = () => ({
    serverPolicyGeneration: authenticationServerPolicyGeneration,
  });
  const dependencies = {
    handleCandidate: async () => {
      throw Object.assign(new Error("opaque"), { status });
    },
  };
  authenticationContexts.set(request, {
    serverPolicyGeneration: authenticationServerPolicyGeneration,
  });
  const handler = async () => {
${handlerBody}
  };
  // emulate Express forwarding without reading or projecting the raw error
  try {
    await handler();
  } catch (error) {
    nativeErrorHandler(error, request, response, () => {});
  }
  return selected;
};
module.exports = { projectCandidateFailure, projectCandidateResponse };`;
const controllerTranspiled = ts.transpileModule(controllerProjection, {
  compilerOptions: {
    module: ts.ModuleKind.CommonJS,
    target: ts.ScriptTarget.ES2022,
  },
  reportDiagnostics: true,
});

// reject handler syntax drift independently of shared-parser compilation
if (controllerTranspiled.diagnostics?.length) {
  throw new Error(
    ts.formatDiagnosticsWithColorAndContext(controllerTranspiled.diagnostics, {
      getCanonicalFileName: (fileName) => fileName,
      getCurrentDirectory: () => process.cwd(),
      getNewLine: () => "\n",
    })
  );
}

const controllerModule = { exports: {} };
vm.runInNewContext(controllerTranspiled.outputText, {
  AUTOMATIC_CHECKIN_OUTCOMES: sharedModule.exports.AUTOMATIC_CHECKIN_OUTCOMES,
  module: controllerModule,
  exports: controllerModule.exports,
  parseAutomaticCheckinResponseV1,
  Set,
});
const { projectCandidateFailure, projectCandidateResponse } =
  controllerModule.exports;

const RETRYABLE = new Set([
  "history_warming",
  "rate_limited",
  "temporarily_unavailable",
]);

// construct one semantically aligned service response
const response = (outcome) => ({
  credited: outcome === "credited",
  disposition: RETRYABLE.has(outcome) ? "retryable" : "final",
  outcome,
  schemaVersion: 1,
  serverPolicyGeneration: 11,
});

// replace one field without mutating the canonical fixture
const withField = (value, key, replacement) => ({
  ...value,
  [key]: replacement,
});

// encode binary64 bits while treating unspecified NaN payloads as one class
const numberToken = (value) => {
  if (value === null || value === undefined) {
    return "n";
  }
  if (Number.isNaN(value)) {
    return "nan";
  }
  const buffer = new ArrayBuffer(8);
  const view = new DataView(buffer);
  view.setFloat64(0, value, false);
  return `x${view.getBigUint64(0, false).toString(16).padStart(16, "0")}`;
};

// encode one parsed response with stable field order
const responseToken = (value) => {
  if (value === null) {
    return "invalid";
  }
  return [
    `credited=${Number(value.credited)}`,
    `disposition=${value.disposition}`,
    `outcome=${value.outcome}`,
    `retry=${numberToken(value.retryAfterSeconds)}`,
    `schema=${value.schemaVersion}`,
    `generation=${numberToken(value.serverPolicyGeneration)}`,
  ].join(";");
};

// encode one current handler response projection
const httpToken = (value) =>
  `status=${value.status};${responseToken(value.body)}`;

// append independent parser and handler observations for one synthetic service result
const caseLines = async (
  name,
  value,
  authenticationServerPolicyGeneration = 11
) => {
  const parsed = parseAutomaticCheckinResponseV1(value);
  const projected = await projectCandidateResponse(
    value,
    authenticationServerPolicyGeneration
  );
  return [
    `parse/${name}=${responseToken(parsed)}`,
    `route/${name}=${httpToken(projected)}`,
  ];
};

// build exact-source synthetic validation and route cases
const buildLines = async () => {
  const cases = AUTOMATIC_CHECKIN_OUTCOMES.map((outcome) => [
    outcome,
    response(outcome),
  ]);
  cases.push(
    [
      "pre-auth-null",
      withField(
        response("authentication_failed"),
        "serverPolicyGeneration",
        null
      ),
    ],
    ["retry-hint", { ...response("rate_limited"), retryAfterSeconds: 1 }],
    [
      "retry-hint-max",
      {
        ...response("temporarily_unavailable"),
        retryAfterSeconds: 0xffffffff,
      },
    ],
    [
      "negative-zero-generation",
      withField(response("outside_terminal"), "serverPolicyGeneration", -0),
    ],
    [
      "utf16-outcome",
      withField(response("outside_terminal"), "outcome", "outside_terminal"),
    ],
    ["null", null],
    ["array", []],
    ["schema", withField(response("outside_terminal"), "schemaVersion", 2)],
    [
      "credited-type",
      withField(response("outside_terminal"), "credited", "false"),
    ],
    [
      "disposition",
      withField(response("outside_terminal"), "disposition", "other"),
    ],
    ["outcome", withField(response("outside_terminal"), "outcome", "unknown")],
    [
      "generation-negative",
      withField(response("outside_terminal"), "serverPolicyGeneration", -1),
    ],
    [
      "generation-fraction",
      withField(response("outside_terminal"), "serverPolicyGeneration", 1.5),
    ],
    [
      "generation-unsafe",
      withField(
        response("outside_terminal"),
        "serverPolicyGeneration",
        Number.MAX_SAFE_INTEGER + 1
      ),
    ],
    [
      "retryable-as-final",
      withField(response("rate_limited"), "disposition", "final"),
    ],
    [
      "final-as-retryable",
      withField(response("outside_terminal"), "disposition", "retryable"),
    ],
    ["credited-false", withField(response("credited"), "credited", false)],
    [
      "noncredited-true",
      withField(response("outside_terminal"), "credited", true),
    ],
    [
      "protected-null",
      withField(response("outside_terminal"), "serverPolicyGeneration", null),
    ],
    [
      "hint-nonretryable",
      { ...response("outside_terminal"), retryAfterSeconds: 1 },
    ],
    ["hint-zero", { ...response("rate_limited"), retryAfterSeconds: 0 }],
    [
      "hint-negative-zero",
      { ...response("rate_limited"), retryAfterSeconds: -0 },
    ],
    ["hint-fraction", { ...response("rate_limited"), retryAfterSeconds: 1.5 }],
    [
      "hint-above-u32",
      { ...response("rate_limited"), retryAfterSeconds: 0x100000000 },
    ],
    ["hint-null", { ...response("rate_limited"), retryAfterSeconds: null }],
    [
      "missing",
      Object.fromEntries(
        Object.entries(response("outside_terminal")).filter(
          ([key]) => key !== "outcome"
        )
      ),
    ],
    ["extra", { ...response("outside_terminal"), extra: null }]
  );
  const lines = [];
  for (const [name, value] of cases) {
    lines.push(...(await caseLines(name, value)));
  }
  lines.push(
    ...(await caseLines(
      "invalid-auth-generation",
      withField(response("outside_terminal"), "schemaVersion", 2),
      Number.NaN
    ))
  );
  lines.push(
    `route/effect-unavailable=${httpToken(await projectCandidateFailure(11))}`,
    `route/effect-malformed=${httpToken(await projectCandidateFailure(11, 400))}`,
    `route/effect-too-large=${httpToken(await projectCandidateFailure(11, 413))}`
  );
  return lines;
};

buildLines().then((lines) => {
  // reject accidental fixture loss before emitting or reporting success
  if (lines.length !== 111) {
    throw new Error(
      `native candidate response fixture count drifted: ${lines.length}`
    );
  }
  // emit only the protocol when the cross-language checker requests it
  if (process.argv.includes("--emit")) {
    process.stdout.write(`${lines.join("\n")}\n`);
  } else {
    process.stdout.write(
      `native candidate response oracle: ${lines.length} exact-source observations passed\n`
    );
  }
});
