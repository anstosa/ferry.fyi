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

// extract one exact current source block between stable boundaries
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
const bucketDeclaration = between(
  leaderboardsSource,
  "export const AUTOMATIC_CHECKIN_CREDENTIAL_EXPIRY_BUCKETS = [",
  "export type AutomaticCheckinCredentialExpiryBucket",
  "credential expiry buckets"
);

// fail closed when the generated schema declaration moves or changes shape
if (!schemaDeclaration) {
  throw new Error("missing automatic check-in schema declaration");
}

const sharedHelpers = between(
  contractSource,
  "// narrow plain objects",
  "// require a uint32",
  "shared status helpers"
);
const statusParser = between(
  contractSource,
  "/** parses one fixed server policy status */",
  "// validate a terminal region",
  "shared status parser"
);
const sharedProjection = `${schemaDeclaration}\n${bucketDeclaration}\n${sharedHelpers}\n${statusParser}\nmodule.exports = { AUTOMATIC_CHECKIN_CREDENTIAL_EXPIRY_BUCKETS, parseAutomaticNativePolicyStatusV1 };`;
const sharedTranspiled = ts.transpileModule(sharedProjection, {
  compilerOptions: {
    module: ts.ModuleKind.CommonJS,
    target: ts.ScriptTarget.ES2022,
  },
  reportDiagnostics: true,
});

// reject syntax diagnostics rather than testing a changed extraction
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
const {
  AUTOMATIC_CHECKIN_CREDENTIAL_EXPIRY_BUCKETS,
  parseAutomaticNativePolicyStatusV1,
} = sharedModule.exports;

const safeGeneration = between(
  controllerSource,
  "const safePolicyGeneration = (",
  "// parse one exact revoke result",
  "safe policy generation"
);
const candidateRequest = between(
  controllerSource,
  "const isCandidateRequest = (request: Request): boolean =>",
  "// map boundary failures into the candidate contract",
  "candidate request selector"
);
const nativeError = between(
  controllerSource,
  "const sendNativeError = (",
  "// send the route-specific failure shape",
  "native error projection"
);
const nativeFailure = between(
  controllerSource,
  "const sendNativeFailure = (",
  "// read one strict bearer token",
  "native failure projection"
);
const statusContainer = between(
  controllerSource,
  "  // run one status request",
  "  // run one candidate request",
  "status handler"
);
const statusStart = statusContainer.indexOf(
  "    const authentication = requestContext(request);"
);
const statusEnd = statusContainer.lastIndexOf("\n  };");

// require the exact current handler body before wrapping inert dependencies
if (statusStart < 0 || statusEnd < 0) {
  throw new Error("status handler body boundaries drifted");
}
const statusHandlerBody = statusContainer.slice(statusStart, statusEnd);
const nativeErrorHandler = between(
  controllerSource,
  "  // normalize parser and application failures",
  "  router.use(nativeErrorHandler);",
  "native error handler"
);
const controllerProjection = `${schemaDeclaration}\n${safeGeneration}\n${candidateRequest}\nconst applyNativeHeaders = () => {};\n${nativeError}\n${nativeFailure}\n
// project the exact current status handler without running a real service
const projectStatusResponse = async (body, authenticationServerPolicyGeneration) => {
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
  const request = {};
  const requestContext = () => ({
    serverPolicyGeneration: authenticationServerPolicyGeneration,
  });
  const dependencies = { getStatus: async () => body };
  const handler = async () => {
${statusHandlerBody}
  };
  await handler();
  return selected;
};
const authenticationContexts = new WeakMap();
${nativeErrorHandler}
// project one rejected status handler through the exact native error boundary
const projectStatusFailure = async (failureStatus, authenticationServerPolicyGeneration) => {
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
  const request = { method: "GET", path: "/status" };
  const requestContext = () => ({
    serverPolicyGeneration: authenticationServerPolicyGeneration,
  });
  const dependencies = {
    getStatus: async () => {
      const error = new Error("opaque");
      // retain only the two source-recognized parser status tags
      if (failureStatus !== null) {
        error.status = failureStatus;
      }
      throw error;
    },
  };
  authenticationContexts.set(request, {
    serverPolicyGeneration: authenticationServerPolicyGeneration,
  });
  const handler = async () => {
${statusHandlerBody}
  };
  // emulate Express forwarding without inspecting the raw error
  try {
    await handler();
  } catch (error) {
    nativeErrorHandler(error, request, response, () => {});
  }
  return selected;
};
module.exports = { projectStatusFailure, projectStatusResponse };`;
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
  module: controllerModule,
  exports: controllerModule.exports,
  parseAutomaticNativePolicyStatusV1,
});
const { projectStatusFailure, projectStatusResponse } =
  controllerModule.exports;

// construct one canonical status object
const status = (bucket = "expired") => ({
  automaticEnabled: true,
  credentialExpiryBucket: bucket,
  rotateRecommended: false,
  schemaVersion: 1,
  serverPolicyGeneration: 11,
});

// replace one field without mutating the canonical fixture
const withField = (value, key, replacement) => ({
  ...value,
  [key]: replacement,
});

// encode binary64 bits while classifying unspecified NaN payloads together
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

// encode one parsed status with stable field order
const statusToken = (value) => {
  if (value === null) {
    return "invalid";
  }
  return [
    `automatic=${Number(value.automaticEnabled)}`,
    `bucket=${value.credentialExpiryBucket}`,
    `rotate=${Number(value.rotateRecommended)}`,
    `schema=${value.schemaVersion}`,
    `generation=${numberToken(value.serverPolicyGeneration)}`,
  ].join(";");
};

// encode one exact status handler response
const httpToken = (value) => {
  // distinguish the fixed error body from a validated status
  if (Object.prototype.hasOwnProperty.call(value.body, "error")) {
    return [
      `status=${value.status}`,
      `error=${value.body.error}`,
      `schema=${value.body.schemaVersion}`,
      `generation=${numberToken(value.body.serverPolicyGeneration)}`,
    ].join(";");
  }
  return `status=${value.status};${statusToken(value.body)}`;
};

// append parser and handler observations for one synthetic service result
const caseLines = async (
  name,
  value,
  authenticationServerPolicyGeneration = 7
) => {
  const parsed = parseAutomaticNativePolicyStatusV1(value);
  const projected = await projectStatusResponse(
    value,
    authenticationServerPolicyGeneration
  );
  return [
    `parse/${name}=${statusToken(parsed)}`,
    `route/${name}=${httpToken(projected)}`,
  ];
};

// build the exact-source validation and projection corpus
const buildLines = async () => {
  const cases = AUTOMATIC_CHECKIN_CREDENTIAL_EXPIRY_BUCKETS.map((bucket) => [
    bucket,
    status(bucket),
    7,
  ]);
  cases.push(
    [
      "boolean-combination",
      { ...status(), automaticEnabled: false, rotateRecommended: true },
      7,
    ],
    [
      "generation-negative-zero",
      withField(status(), "serverPolicyGeneration", -0),
      7,
    ],
    [
      "generation-max-safe",
      withField(status(), "serverPolicyGeneration", Number.MAX_SAFE_INTEGER),
      7,
    ],
    [
      "utf16-bucket",
      withField(status(), "credentialExpiryBucket", "expired"),
      7,
    ],
    ["null", null, 7],
    ["array", [], 7],
    ["schema", withField(status(), "schemaVersion", 2), 7],
    ["automatic-type", withField(status(), "automaticEnabled", "true"), 7],
    ["rotate-type", withField(status(), "rotateRecommended", "false"), 7],
    ["bucket", withField(status(), "credentialExpiryBucket", "unknown"), 7],
    [
      "generation-negative",
      withField(status(), "serverPolicyGeneration", -1),
      7,
    ],
    [
      "generation-fraction",
      withField(status(), "serverPolicyGeneration", 1.5),
      7,
    ],
    [
      "generation-unsafe",
      withField(
        status(),
        "serverPolicyGeneration",
        Number.MAX_SAFE_INTEGER + 1
      ),
      7,
    ],
    [
      "generation-nan",
      withField(status(), "serverPolicyGeneration", Number.NaN),
      7,
    ],
    [
      "generation-infinity",
      withField(status(), "serverPolicyGeneration", Number.POSITIVE_INFINITY),
      7,
    ],
    [
      "missing",
      Object.fromEntries(
        Object.entries(status()).filter(
          ([key]) => key !== "credentialExpiryBucket"
        )
      ),
      7,
    ],
    ["extra", { ...status(), extra: null }, 7],
    ["invalid-auth-nan", withField(status(), "schemaVersion", 2), Number.NaN],
    ["invalid-auth-negative-zero", withField(status(), "schemaVersion", 2), -0]
  );
  const lines = [];
  // observe every case in stable order
  for (const [name, value, generation] of cases) {
    lines.push(...(await caseLines(name, value, generation)));
  }
  lines.push(
    `route/effect-unavailable=${httpToken(await projectStatusFailure(null, 7))}`,
    `route/effect-malformed=${httpToken(await projectStatusFailure(400, 7))}`,
    `route/effect-too-large=${httpToken(await projectStatusFailure(413, 7))}`
  );
  return lines;
};

buildLines().then((lines) => {
  // reject accidental fixture loss before emitting success
  if (lines.length !== 51) {
    throw new Error(
      `native policy status fixture count drifted: ${lines.length}`
    );
  }
  // emit only the protocol when the checker requests it
  if (process.argv.includes("--emit")) {
    process.stdout.write(`${lines.join("\n")}\n`);
  } else {
    process.stdout.write(
      `native policy status oracle: ${lines.length} exact-source observations passed\n`
    );
  }
});
