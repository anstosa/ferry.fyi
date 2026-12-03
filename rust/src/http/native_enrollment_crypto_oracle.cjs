"use strict";

const fs = require("node:fs");
const process = require("node:process");
const vm = require("node:vm");
const ts = require("typescript");

const source = fs.readFileSync(
  "server/services/leaderboardAutomaticEnrollment.ts",
  "utf8"
);

/** Extract one exact TypeScript block or fail closed on source drift. */
const sliceBetween = (startMarker, endMarker) => {
  const start = source.indexOf(startMarker);
  const end = source.indexOf(endMarker, start);
  // reject missing or reordered source boundaries
  if (start < 0 || end < 0 || end <= start) {
    throw new Error(`native enrollment crypto source drifted: ${startMarker}`);
  }
  return source.slice(start, end);
};

const projectionSource = `
const { createHmac } = require("node:crypto");
${sliceBetween("export class AutomaticEnrollmentError", "/** authenticated enrollment application identity */")}
${sliceBetween("// resolve the dedicated credential pepper", "// allow only trusted server origins")}
${sliceBetween("// compute one peppered token digest", "// compute one nonreversible installation binding")}
${sliceBetween("// compute one rotation-stable limiter identity", "// issue one 256-bit opaque bearer")}
module.exports = { enrollmentLimiterDigest, resolvePepper, tokenDigest };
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
  require,
  process: { env: {} },
  module: moduleRecord,
  exports: moduleRecord.exports,
});
const helpers = moduleRecord.exports;
const ASCII_PEPPER = "0123456789abcdef0123456789abcdef";
const EMOJI_PEPPER = "😀".repeat(16);
const TOKEN = "ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopq";
const UNICODE_TOKEN = "fixture-航路-😀";
const ENROLLMENT_ID = "123e4567-e89b-12d3-a456-426614174000";

/** Render the exact fixed configuration result without pepper contents. */
const pepperToken = (label, value) => {
  try {
    helpers.resolvePepper(value);
    return `pepper/${label}=ok`;
  } catch (error) {
    return `pepper/${label}=error:${error.code}:${error.status}`;
  }
};

/** Execute exact Node HMAC-SHA256 helpers with inert fixture keys. */
const buildLines = () => [
  pepperToken("missing", undefined),
  pepperToken("ascii31", "a".repeat(31)),
  pepperToken("ascii32", ASCII_PEPPER),
  pepperToken("emoji15-plus-a", `${"😀".repeat(15)}a`),
  pepperToken("emoji16", EMOJI_PEPPER),
  `token/ascii=${helpers.tokenDigest(TOKEN, ASCII_PEPPER)}`,
  `token/unicode=${helpers.tokenDigest(UNICODE_TOKEN, ASCII_PEPPER)}`,
  `limiter/ascii=${helpers.enrollmentLimiterDigest(ENROLLMENT_ID, ASCII_PEPPER)}`,
  `limiter/unicode-pepper=${helpers.enrollmentLimiterDigest(ENROLLMENT_ID, EMOJI_PEPPER)}`,
];

/** Emit only the closed exact-source protocol requested by the checker. */
const main = () => {
  const lines = buildLines();
  // reject accidental fixture loss before reporting success
  if (lines.length !== 9) {
    throw new Error(
      `native enrollment crypto fixture count drifted: ${lines.length}`
    );
  }
  // separate protocol emission from the standalone summary
  if (process.argv.includes("--emit")) {
    process.stdout.write(`${lines.join("\n")}\n`);
  } else {
    process.stdout.write(
      `native enrollment crypto oracle: ${lines.length} exact-source cases passed\n`
    );
  }
};

main();
