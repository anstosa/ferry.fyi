"use strict";

const fs = require("node:fs");
const process = require("node:process");
const vm = require("node:vm");
const { Buffer } = require("node:buffer");
const { createHmac, webcrypto } = require("node:crypto");
const { TextEncoder } = require("node:util");
const ts = require("typescript");

const contractSource = fs.readFileSync(
  "shared/lib/leaderboardAutomaticContracts.ts",
  "utf8"
);
const receiptSource = fs.readFileSync(
  "server/services/leaderboardAutomaticCandidateReceipts.ts",
  "utf8"
);
const digestFixture = JSON.parse(
  fs.readFileSync(
    "shared/fixtures/leaderboard-automatic-payload-digest-v1.json",
    "utf8"
  )
);

// extract one exact source span by stable adjacent markers
const between = (source, start, end, label) => {
  const startIndex = source.indexOf(start);
  const endIndex = source.indexOf(end, startIndex);
  // source drift must fail instead of selecting nearby code
  if (startIndex < 0 || endIndex < 0) {
    throw new Error(`missing ${label} source boundaries`);
  }
  return source.slice(startIndex, endIndex);
};

const candidateParser = between(
  contractSource,
  "const UINT32_MAX = 0xffffffff;",
  "// parse a bounded JSON candidate",
  "candidate parser"
);
const candidateEncoding = between(
  contractSource,
  "// append a big-endian uint32",
  "// serialize generation-independent region content",
  "candidate encoding"
);
const candidateKey = between(
  receiptSource,
  "// require one dedicated candidate-key secret",
  "// read transaction-stable Postgres time once",
  "candidate key"
);
const pepperMinimum = receiptSource.match(
  /^export const AUTOMATIC_RECEIPT_MINIMUM_PEPPER_BYTES = 32;$/mu
)?.[0];
// the oracle cannot substitute a guessed pepper boundary
if (!pepperMinimum) {
  throw new Error("missing candidate-key pepper minimum");
}

const source = `
const AUTOMATIC_CHECKIN_SCHEMA_VERSION = 1;
${pepperMinimum}
class LeaderboardAutomaticCandidateReceiptError extends Error {
  constructor(code) { super(code); this.code = code; }
}
${candidateParser}
${candidateEncoding}
${candidateKey}
module.exports = {
  automaticCandidateKeyV1,
  bytesToLowerHex,
  canonicalAutomaticCheckinCandidateBytesV1,
  parseAutomaticCheckinCandidateV1,
  payloadDigestV1,
};`;
const transpiled = ts.transpileModule(source, {
  compilerOptions: {
    module: ts.ModuleKind.CommonJS,
    target: ts.ScriptTarget.ES2022,
  },
  reportDiagnostics: true,
});

// syntax diagnostics indicate extraction drift rather than a vector result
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
  Buffer,
  TextEncoder,
  __createHmac: createHmac,
  createHmac,
  crypto: webcrypto,
  module: moduleObject,
  exports: moduleObject.exports,
  Uint8Array,
});
const {
  automaticCandidateKeyV1,
  bytesToLowerHex,
  canonicalAutomaticCheckinCandidateBytesV1,
  parseAutomaticCheckinCandidateV1,
  payloadDigestV1,
} = moduleObject.exports;

const PEPPER = "0123456789abcdef0123456789abcdef";
const customVectors = [
  {
    name: "vessel-escapes-negative-zero",
    candidate: {
      schemaVersion: 1,
      candidateId: "abcdefghijklmnopqrstuA",
      capturedAtMs: -0,
      kind: "vessel",
      latitudeE7: -0,
      longitudeE7: -0,
      accuracyMillimeters: -0,
      vesselId: 'v"',
      sailingId: "s\\",
    },
  },
];

// derive every vector through the extracted source and real Node cryptography
const vectorToken = async ({ name, candidate, canonicalHex, digestHex }) => {
  const parsed = parseAutomaticCheckinCandidateV1(candidate);
  // a fixture rejected by the current parser cannot remain a golden vector
  if (!parsed) {
    throw new Error(`invalid source candidate: ${name}`);
  }
  const actualCanonical = bytesToLowerHex(
    canonicalAutomaticCheckinCandidateBytesV1(parsed)
  );
  const actualDigest = await payloadDigestV1(parsed);
  // published fixture bytes remain an independent source assertion
  if (
    (canonicalHex !== undefined && canonicalHex !== actualCanonical) ||
    (digestHex !== undefined && digestHex !== actualDigest)
  ) {
    throw new Error(`published digest vector drifted: ${name}`);
  }
  const key = automaticCandidateKeyV1(parsed.candidateId, PEPPER);
  return `${name}|${actualCanonical}|${actualDigest}|${key}`;
};

// emit one closed protocol only after pepper boundary controls pass
const main = async () => {
  // byte length, not JavaScript code-unit length, owns the string boundary
  for (const invalid of ["", "a".repeat(31), new Uint8Array(31)]) {
    let rejected = false;
    try {
      automaticCandidateKeyV1("abcdefghijklmnopqrstuA", invalid);
    } catch (error) {
      rejected = error?.code === "invalid_pepper";
    }
    // a weak secret must not reach HMAC
    if (!rejected) {
      throw new Error("weak candidate-key pepper admitted");
    }
  }
  automaticCandidateKeyV1("abcdefghijklmnopqrstuA", "é".repeat(16));
  automaticCandidateKeyV1("abcdefghijklmnopqrstuA", new Uint8Array(32));
  const vectors = [...digestFixture.vectors, ...customVectors];
  const tokens = await Promise.all(vectors.map(vectorToken));
  // ordinary validation does not print candidate-derived receipt material
  if (process.argv.length === 3 && process.argv[2] === "--emit") {
    process.stdout.write(`${tokens.join("\n")}\n`);
  } else if (process.argv.length !== 2) {
    throw new Error("unexpected oracle arguments");
  }
};

main().catch((error) => {
  process.stderr.write(`${String(error?.stack ?? error)}\n`);
  process.exitCode = 1;
});
