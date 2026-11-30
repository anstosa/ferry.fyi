"use strict";

const { Buffer } = require("node:buffer");
const fs = require("node:fs");
const process = require("node:process");
const { URL } = require("node:url");
const { TextEncoder } = require("node:util");
const vm = require("node:vm");
const ts = require("typescript");

const contractSource = fs.readFileSync(
  "shared/lib/leaderboardAutomaticContracts.ts",
  "utf8"
);
const helperStart = contractSource.indexOf("const UINT32_MAX = ");

// fail closed before compiling anything except the current helper implementation
if (helperStart < 0) {
  throw new Error("native configuration source boundary drifted");
}

const helperSource = contractSource.slice(helperStart);
const projectionSource = `
const AUTOMATIC_CHECKIN_SCHEMA_VERSION = 1;
const AUTOMATIC_CHECKIN_CANDIDATE_RETENTION_MS = 12 * 60 * 60 * 1000;
${helperSource}
module.exports = { parseAutomaticNativeConfigV1 };
`;
const transpiled = ts.transpileModule(projectionSource, {
  compilerOptions: {
    module: ts.ModuleKind.CommonJS,
    target: ts.ScriptTarget.ES2022,
  },
  reportDiagnostics: true,
});

// reject syntax diagnostics instead of exercising a partial extraction
if (transpiled.diagnostics?.length) {
  throw new Error(
    ts.formatDiagnosticsWithColorAndContext(transpiled.diagnostics, {
      getCanonicalFileName: (fileName) => fileName,
      getCurrentDirectory: () => process.cwd(),
      getNewLine: () => "\n",
    })
  );
}

let digestFailure = false;
const cryptoPort = {
  subtle: {
    // delegate every successful operation to Node's actual WebCrypto implementation
    digest: async (...arguments_) => {
      // fail only the explicit adapter-unavailable differential case
      if (digestFailure) {
        throw new Error("injected digest failure");
      }
      return globalThis.crypto.subtle.digest(...arguments_);
    },
  },
};
const moduleRecord = { exports: {} };
vm.runInNewContext(transpiled.outputText, {
  Array,
  JSON,
  Math,
  Number,
  Object,
  Promise,
  Set,
  TextEncoder,
  URL,
  crypto: cryptoPort,
  exports: moduleRecord.exports,
  module: moduleRecord,
});
const { parseAutomaticNativeConfigV1 } = moduleRecord.exports;

const BASE_HASH =
  "c888d2c514e598433ccdc43731a71e88664ef6fe89668a6b7a5a57e26dd21e85";
const UNICODE_HASH =
  "e014def1f87323198c67404915953297e67d93288e3f5553a570003b7177ceac";
const BOUNDARY_HASH =
  "50f3135997755914d05496257bbde27ae8672467990f5e84a4aa4746e77f4f2d";

// construct one exact generation-bound terminal region
const region = (terminalId) => ({
  configGeneration: 7,
  latitudeE7: 473_000_000,
  longitudeE7: -1_225_000_000,
  radiusMillimeters: 304_800,
  terminalId,
});

// construct one complete activation-ready native configuration
const config = () => ({
  configGeneration: 7,
  contentHash: BASE_HASH,
  detectors: { terminalEnabled: true, vesselEnabled: false },
  generatedAtMs: 1_720_000_000_000,
  parameters: {
    candidateRetentionMs: 43_200_000,
    fleetContextMaxAgeMs: 120_000,
    futureToleranceMs: 30_000,
    maxLocationAccuracyMillimeters: 100_000,
    maxPendingCandidates: 24,
  },
  regions: [region("1"), region("2")],
  schemaVersion: 1,
  serverPolicyGeneration: 11,
  serverTimeMs: 1_720_000_001_000,
  urls: {
    candidates: "https://ferry.fyi/api/leaderboards/native/candidates",
    config: "https://ferry.fyi/api/leaderboards/native/config",
    enrollment: "https://ferry.fyi/api/leaderboards/native/enrollment",
    status: "https://ferry.fyi/api/leaderboards/native/status",
  },
});

// replace one top-level field without mutating the canonical factory
const withField = (value, key, replacement) => ({
  ...value,
  [key]: replacement,
});

// replace one nested field without mutating its owner
const withNested = (value, owner, key, replacement) => ({
  ...value,
  [owner]: { ...value[owner], [key]: replacement },
});

// remove one own field from a decoded object
const withoutField = (value, omitted) =>
  Object.fromEntries(Object.entries(value).filter(([key]) => key !== omitted));

// encode one admitted configuration in the same stable typed order as Rust
const configurationToken = (value) => {
  // invalid parser results expose no partial configuration values
  if (value === null) {
    return "invalid";
  }
  const regions = value.regions
    .map(
      (entry) =>
        `${Buffer.from(new TextEncoder().encode(entry.terminalId)).toString(
          "hex"
        )}:${entry.latitudeE7}:${entry.longitudeE7}:${entry.radiusMillimeters}`
    )
    .join("|");
  return [
    "valid",
    `generation=${value.configGeneration}`,
    `hash=${value.contentHash}`,
    `detectors=${Number(value.detectors.terminalEnabled)}:${Number(
      value.detectors.vesselEnabled
    )}`,
    `parameters=${value.parameters.candidateRetentionMs}:${value.parameters.fleetContextMaxAgeMs}:${value.parameters.futureToleranceMs}:${value.parameters.maxLocationAccuracyMillimeters}:${value.parameters.maxPendingCandidates}`,
    `regions=${regions}`,
    `schema=${value.schemaVersion}`,
    `policy=${value.serverPolicyGeneration}`,
    `time=${value.generatedAtMs}:${value.serverTimeMs}`,
    `config-url=${value.urls.config}`,
  ].join(";");
};

// evaluate one actual TypeScript parser case with real WebCrypto hashing
const line = async (
  name,
  value,
  expectedOrigin = "https://ferry.fyi",
  failDigest = false
) => {
  digestFailure = failDigest;
  const parsed = await parseAutomaticNativeConfigV1(value, expectedOrigin);
  digestFailure = false;
  return `${name}=${configurationToken(parsed)}`;
};

// build every independent differential mutation in stable order
const buildLines = async () => {
  const base = config();
  const defaultPort = config();
  defaultPort.urls = Object.fromEntries(
    Object.entries(defaultPort.urls).map(([key, value]) => [
      key,
      value.replace("ferry.fyi/", "ferry.fyi:443/"),
    ])
  );
  const unicode = config();
  unicode.contentHash = UNICODE_HASH;
  unicode.regions = [region("é"), region("🚀")];
  const boundary = config();
  boundary.configGeneration = Number.MAX_SAFE_INTEGER;
  boundary.generatedAtMs = Number.MAX_SAFE_INTEGER;
  boundary.serverPolicyGeneration = Number.MAX_SAFE_INTEGER;
  boundary.serverTimeMs = Number.MAX_SAFE_INTEGER;
  boundary.contentHash = BOUNDARY_HASH;
  boundary.regions = [
    {
      configGeneration: Number.MAX_SAFE_INTEGER,
      latitudeE7: -0,
      longitudeE7: -0,
      radiusMillimeters: 1,
      terminalId: 'a"',
    },
    {
      configGeneration: Number.MAX_SAFE_INTEGER,
      latitudeE7: 900_000_000,
      longitudeE7: 1_800_000_000,
      radiusMillimeters: 0xffffffff,
      terminalId: "b\\",
    },
  ];
  const wrongUtf8Order = config();
  wrongUtf8Order.regions = [region("🚀"), region("é")];
  const lines = await Promise.all([
    line("valid", base),
    line("valid-reversed-top", Object.fromEntries(Object.entries(base).reverse())),
    line("valid-default-port", defaultPort, "https://ferry.fyi:443"),
    line("valid-unicode", unicode),
    line("valid-boundary", boundary),
    line("invalid-nonobject", null),
    line("invalid-extra-top", { ...base, subject: "auth0|private" }),
    line("invalid-missing-top", withoutField(base, "serverTimeMs")),
    line("invalid-schema", withField(base, "schemaVersion", 2)),
    line("invalid-zero-generation", withField(base, "configGeneration", 0)),
    line("invalid-uppercase-hash", withField(base, "contentHash", BASE_HASH.toUpperCase())),
    line("invalid-mismatched-hash", withField(base, "contentHash", "0".repeat(64))),
    line("invalid-unsafe-generated", withField(base, "generatedAtMs", Number.MAX_SAFE_INTEGER + 1)),
    line("invalid-detector-type", withNested(base, "detectors", "terminalEnabled", 1)),
    line("invalid-extra-detector", { ...base, detectors: { ...base.detectors, private: null } }),
    line("invalid-retention", withNested(base, "parameters", "candidateRetentionMs", 43_200_001)),
    line("invalid-zero-fleet-age", withNested(base, "parameters", "fleetContextMaxAgeMs", 0)),
    line("invalid-future-u32", withNested(base, "parameters", "futureToleranceMs", 0x100000000)),
    line("invalid-zero-accuracy", withNested(base, "parameters", "maxLocationAccuracyMillimeters", 0)),
    line("invalid-zero-pending", withNested(base, "parameters", "maxPendingCandidates", -0)),
    line("invalid-http-endpoint", withNested(base, "urls", "config", "http://ferry.fyi/api/leaderboards/native/config")),
    line("invalid-endpoint-query", withNested(base, "urls", "config", "https://ferry.fyi/api/leaderboards/native/config?debug=1")),
    line("invalid-split-origin", withNested(base, "urls", "status", "https://example.com/api/leaderboards/native/status")),
    line("invalid-endpoint-credentials", withNested(base, "urls", "config", "https://user:pass@ferry.fyi/api/leaderboards/native/config")),
    line("invalid-expected-origin", base, "https://example.com"),
    line("invalid-expected-path", base, "https://ferry.fyi/untrusted-path"),
    line("invalid-expected-http", base, "http://ferry.fyi"),
    line("invalid-empty-regions", withField(base, "regions", [])),
    line("invalid-missing-region", withField(base, "regions", [withoutField(region("1"), "radiusMillimeters"), region("2")])),
    line("invalid-mixed-generation", withField(base, "regions", [region("1"), { ...region("2"), configGeneration: 8 }])),
    line("invalid-latitude-high", withField(base, "regions", [{ ...region("1"), latitudeE7: 900_000_001 }, region("2")])),
    line("invalid-latitude-fraction", withField(base, "regions", [{ ...region("1"), latitudeE7: 1.5 }, region("2")])),
    line("invalid-longitude-low", withField(base, "regions", [{ ...region("1"), longitudeE7: -1_800_000_001 }, region("2")])),
    line("invalid-zero-radius", withField(base, "regions", [{ ...region("1"), radiusMillimeters: 0 }, region("2")])),
    line("invalid-empty-terminal", withField(base, "regions", [{ ...region("1"), terminalId: "" }, region("2")])),
    line("invalid-control-terminal", withField(base, "regions", [{ ...region("1"), terminalId: "bad\nterminal" }, region("2")])),
    line("invalid-surrogate-terminal", withField(base, "regions", [{ ...region("1"), terminalId: "\ud800" }, region("2")])),
    line("invalid-oversized-terminal", withField(base, "regions", [{ ...region("1"), terminalId: "é".repeat(65) }, region("2")])),
    line("invalid-duplicate-terminal", withField(base, "regions", [region("1"), region("1")])),
    line("invalid-reversed-regions", withField(base, "regions", [region("2"), region("1")])),
    line("invalid-utf8-order", wrongUtf8Order),
  ]);
  // inject the process-wide WebCrypto failure only after all successful digests settle
  lines.push(await line("invalid-digest-port", base, "https://ferry.fyi", true));
  return lines;
};

buildLines().then((lines) => {
  // reject accidental fixture loss before emitting a success token
  if (lines.length !== 42) {
    throw new Error(`native configuration fixture count drifted: ${lines.length}`);
  }
  // emit raw protocol rows only for the closed cross-language checker
  if (process.argv.includes("--emit")) {
    process.stdout.write(`${lines.join("\n")}\n`);
    return;
  }
  process.stdout.write(
    `native configuration oracle: ${lines.length} exact-source cases passed\n`
  );
});
