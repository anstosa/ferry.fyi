"use strict";

const { Buffer } = require("node:buffer");
const fs = require("node:fs");
const process = require("node:process");
const { TextEncoder } = require("node:util");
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
const helperStart = contractSource.indexOf("const UINT32_MAX = ");
const helperEnd = contractSource.indexOf(
  "// parse a bounded JSON candidate",
  helperStart
);
const schemaDeclaration = leaderboardsSource.match(
  /^export const AUTOMATIC_CHECKIN_SCHEMA_VERSION = .*;$/mu
)?.[0];

// fail closed before compiling anything except the exact current helper block
if (helperStart < 0 || helperEnd < 0 || !schemaDeclaration) {
  throw new Error("native candidate semantic source boundaries drifted");
}

const helperSource = contractSource.slice(helperStart, helperEnd);
const projectionSource = `${schemaDeclaration}\n${helperSource}\nmodule.exports = { parseAutomaticCheckinCandidateV1 };`;
const transpiled = ts.transpileModule(projectionSource, {
  compilerOptions: {
    module: ts.ModuleKind.CommonJS,
    target: ts.ScriptTarget.ES2022,
  },
  reportDiagnostics: true,
});

// reject syntax diagnostics instead of testing a changed extraction
if (transpiled.diagnostics?.length) {
  const diagnosticText = ts.formatDiagnosticsWithColorAndContext(
    transpiled.diagnostics,
    {
      getCanonicalFileName: (fileName) => fileName,
      getCurrentDirectory: () => process.cwd(),
      getNewLine: () => "\n",
    }
  );
  throw new Error(diagnosticText);
}

const moduleRecord = { exports: {} };
vm.runInNewContext(transpiled.outputText, {
  module: moduleRecord,
  exports: moduleRecord.exports,
  Set,
  TextEncoder,
});
const { parseAutomaticCheckinCandidateV1 } = moduleRecord.exports;

const CANDIDATE_ID = "abcdefghijklmnopqrstuA";

// construct the canonical terminal candidate fixture
const terminal = () => ({
  accuracyMillimeters: 25,
  candidateId: CANDIDATE_ID,
  capturedAtMs: 1_700_000_000_000,
  kind: "terminal",
  latitudeE7: 473_000_000,
  longitudeE7: -1_223_000_000,
  schemaVersion: 1,
  configGeneration: 7,
  terminalId: "terminal-1",
});

// construct the canonical vessel candidate fixture
const vessel = () => ({
  accuracyMillimeters: 25,
  candidateId: CANDIDATE_ID,
  capturedAtMs: 1_700_000_000_000,
  kind: "vessel",
  latitudeE7: 473_000_000,
  longitudeE7: -1_223_000_000,
  schemaVersion: 1,
  sailingId: "sailing-1",
  vesselId: "vessel-1",
});

// encode binary64 bits while treating unspecified NaN payloads as one class
const numberToken = (value) => {
  if (Number.isNaN(value)) {
    return "nan";
  }
  const buffer = new ArrayBuffer(8);
  const view = new DataView(buffer);
  view.setFloat64(0, value, false);
  return `x${view.getBigUint64(0, false).toString(16).padStart(16, "0")}`;
};

// encode canonical UTF-8 bytes without display behavior
const textToken = (value) =>
  Buffer.from(new TextEncoder().encode(value)).toString("hex");

// encode one parsed union member with stable field order
const candidateToken = (value) => {
  if (value === null) {
    return "invalid";
  }
  const base = [
    `candidate=${textToken(value.candidateId)}`,
    `captured=${numberToken(value.capturedAtMs)}`,
    `latitude=${numberToken(value.latitudeE7)}`,
    `longitude=${numberToken(value.longitudeE7)}`,
    `accuracy=${numberToken(value.accuracyMillimeters)}`,
  ];
  // terminal output includes its generation and terminal identifier
  if (value.kind === "terminal") {
    return [
      "terminal",
      ...base,
      `config=${numberToken(value.configGeneration)}`,
      `terminal=${textToken(value.terminalId)}`,
      `schema=${value.schemaVersion}`,
    ].join(";");
  }
  return [
    "vessel",
    ...base,
    `sailing=${textToken(value.sailingId)}`,
    `vessel=${textToken(value.vesselId)}`,
    `schema=${value.schemaVersion}`,
  ].join(";");
};

// parse and encode one synthetic decoded value
const line = (name, value) =>
  `${name}=${candidateToken(parseAutomaticCheckinCandidateV1(value))}`;

// replace one field without mutating the canonical fixture factory
const withField = (value, key, replacement) => ({
  ...value,
  [key]: replacement,
});

// omit one field without using a parser or transport
const withoutField = (value, omitted) =>
  Object.fromEntries(Object.entries(value).filter(([key]) => key !== omitted));

// build exact-source synthetic input cases
const buildLines = () => {
  const maximums = {
    ...terminal(),
    capturedAtMs: Number.MAX_SAFE_INTEGER,
    configGeneration: Number.MAX_SAFE_INTEGER,
    accuracyMillimeters: 0xffffffff,
    latitudeE7: 900000000,
    longitudeE7: -1800000000,
  };
  const cases = [
    ["valid-terminal", terminal()],
    [
      "valid-terminal-reversed",
      Object.fromEntries(Object.entries(terminal()).reverse()),
    ],
    ["valid-vessel-jp", withField(vessel(), "vesselId", "フェリー")],
    ["valid-vessel-utf16", withField(vessel(), "vesselId", "🚀")],
    ["valid-vessel-128-bytes", withField(vessel(), "vesselId", "é".repeat(64))],
    ["valid-maximums", maximums],
    [
      "valid-negative-zero-accuracy",
      withField(terminal(), "accuracyMillimeters", -0),
    ],
    [
      "valid-candidate-q",
      withField(terminal(), "candidateId", "abcdefghijklmnopqrstuQ"),
    ],
    [
      "valid-candidate-g",
      withField(terminal(), "candidateId", "abcdefghijklmnopqrstug"),
    ],
    [
      "valid-candidate-w",
      withField(terminal(), "candidateId", "abcdefghijklmnopqrstuw"),
    ],
    ["valid-c1-identifier", withField(terminal(), "terminalId", "\u0080")],
    ["invalid-null", null],
    ["invalid-array", []],
    ["invalid-boolean", false],
    ["invalid-schema", withField(terminal(), "schemaVersion", 2)],
    ["invalid-schema-string", withField(terminal(), "schemaVersion", "1")],
    ["invalid-captured-negative", withField(terminal(), "capturedAtMs", -1)],
    ["invalid-captured-fraction", withField(terminal(), "capturedAtMs", 1.5)],
    [
      "invalid-captured-unsafe",
      withField(terminal(), "capturedAtMs", Number.MAX_SAFE_INTEGER + 1),
    ],
    [
      "invalid-accuracy-above-u32",
      withField(terminal(), "accuracyMillimeters", 0x100000000),
    ],
    [
      "invalid-accuracy-nan",
      withField(terminal(), "accuracyMillimeters", Number.NaN),
    ],
    ["invalid-latitude-low", withField(terminal(), "latitudeE7", -900000001)],
    ["invalid-latitude-high", withField(terminal(), "latitudeE7", 900000001)],
    ["invalid-latitude-fraction", withField(terminal(), "latitudeE7", 1.5)],
    [
      "invalid-longitude-low",
      withField(terminal(), "longitudeE7", -1800000001),
    ],
    [
      "invalid-longitude-high",
      withField(terminal(), "longitudeE7", 1800000001),
    ],
    ["invalid-candidate-short", withField(terminal(), "candidateId", "short")],
    [
      "invalid-candidate-last",
      withField(terminal(), "candidateId", "abcdefghijklmnopqrstuZ"),
    ],
    [
      "invalid-candidate-unicode",
      withField(terminal(), "candidateId", "abcdefghijklmnopqrstéA"),
    ],
    ["invalid-config-zero", withField(terminal(), "configGeneration", 0)],
    [
      "invalid-config-unsafe",
      withField(terminal(), "configGeneration", Number.MAX_SAFE_INTEGER + 1),
    ],
    ["invalid-terminal-empty", withField(terminal(), "terminalId", "")],
    ["invalid-terminal-nul", withField(terminal(), "terminalId", "bad\0id")],
    ["invalid-terminal-del", withField(terminal(), "terminalId", "bad\u007fid")],
    [
      "invalid-terminal-lone-high",
      withField(terminal(), "terminalId", "\ud800"),
    ],
    [
      "invalid-terminal-lone-low",
      withField(terminal(), "terminalId", "\udc00"),
    ],
    [
      "invalid-terminal-130-bytes",
      withField(terminal(), "terminalId", "é".repeat(65)),
    ],
    ["invalid-vessel-empty-sailing", withField(vessel(), "sailingId", "")],
    ["invalid-vessel-control", withField(vessel(), "vesselId", "bad\nvalue")],
    ["invalid-vessel-surrogate", withField(vessel(), "vesselId", "\ud800")],
    ["invalid-number-type", withField(terminal(), "accuracyMillimeters", "25")],
    ["invalid-missing-key", withoutField(terminal(), "terminalId")],
    ["invalid-extra-key", { ...terminal(), extra: null }],
    ["invalid-mixed-terminal", { ...terminal(), vesselId: "vessel-1" }],
    ["invalid-mixed-vessel", { ...vessel(), configGeneration: 1 }],
    ["invalid-kind", withField(terminal(), "kind", "unknown")],
    ["valid-replaced-terminal", { ...terminal(), terminalId: "other" }],
  ];
  return cases.map(([name, value]) => line(name, value));
};

const lines = buildLines();

// reject accidental fixture loss before emitting or reporting success
if (lines.length !== 47) {
  throw new Error(`native candidate semantic fixture count drifted: ${lines.length}`);
}

// emit only the protocol when the cross-language checker requests it
if (process.argv.includes("--emit")) {
  process.stdout.write(`${lines.join("\n")}\n`);
} else {
  process.stdout.write(
    `native candidate semantics oracle: ${lines.length} exact-source cases passed\n`
  );
}
