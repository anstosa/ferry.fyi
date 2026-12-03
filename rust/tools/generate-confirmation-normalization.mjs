#!/usr/bin/env node

import assert from "node:assert/strict";
import { Buffer } from "node:buffer";
import fs from "node:fs";
import process from "node:process";
import { fileURLToPath, pathToFileURL, URL } from "node:url";

import ts from "typescript";

const output = fileURLToPath(
  new URL(
    "../src/http/generated_confirmation_normalization.rs",
    import.meta.url
  )
);
const controller = new URL(
  "../../server/controllers/api/admin/confirmation.ts",
  import.meta.url
);

// enumerate scalar values without turning unpaired UTF-16 into rust strings
function* unicodeScalars() {
  for (let code = 0; code <= 0x10ffff; code += 1) {
    if (code < 0xd800 || code > 0xdfff) yield code;
  }
}

// use the ECMAScript whitespace set, not the Unicode White_Space property
function isWhitespace(character) {
  return /^\s$/u.test(character);
}

// include precisely the observable confirmation alphabet plus removable whitespace
function isDomainCharacter(character) {
  const code = character.codePointAt(0);
  return (code >= 0x21 && code <= 0x7e) || isWhitespace(character);
}

// test every decomposed codepoint without losing supplementary-plane identity
function isInDomain(text) {
  for (const character of text) {
    if (!isDomainCharacter(character)) return false;
  }
  return true;
}

// require the same pinned Node normalization data and controller rule as the baseline
function verifyBasis() {
  assert.deepEqual(
    [process.versions.node, process.versions.unicode, process.versions.icu],
    ["24.16.0", "17.0", "78.3"],
    "review the normalization projection before changing the Node or ICU version"
  );
  const source = ts.createSourceFile(
    fileURLToPath(controller),
    fs.readFileSync(controller, "utf8"),
    ts.ScriptTarget.Latest,
    true
  );
  // bind to the actual top-level arrow body, never a comment or string match
  const declarations = source.statements
    .filter(ts.isVariableStatement)
    .flatMap(({ declarationList }) => declarationList.declarations)
    .filter(
      ({ name }) => ts.isIdentifier(name) && name.text === "normalizePhrase"
    );
  assert.equal(
    declarations.length,
    1,
    "controller normalization declaration changed"
  );
  const [{ initializer }] = declarations;
  assert.ok(initializer && ts.isArrowFunction(initializer));
  assert.equal(
    initializer.body.getText(source),
    String.raw`input.normalize("NFKC").trim().replace(/\s+/g, " ")`,
    "controller normalization changed; review the projection before generating"
  );
}

// pack one short decomposition into an architecture-independent little-endian word
function packAscii(text) {
  const bytes = [...text].map((character) =>
    isWhitespace(character) ? 0x20 : character.codePointAt(0)
  );
  assert.ok(bytes.length > 0 && bytes.length <= 4);
  assert.ok(bytes.every((byte) => byte >= 0x20 && byte <= 0x7e));
  return bytes.reduce((word, byte, index) => word + byte * 2 ** (8 * index), 0);
}

// prove the restricted domain is closed under decomposition, ordering and composition
export function buildConfirmationProjection() {
  verifyBasis();
  const alphabet = new Set();
  const nonAscii = [];
  let scalarCount = 0;
  // sample no codepoints: verify the closure obligation for every Unicode scalar
  for (const code of unicodeScalars()) {
    scalarCount += 1;
    const character = String.fromCodePoint(code);
    const decomposed = character.normalize("NFKD");
    const composed = character.normalize("NFKC");
    const admissible = isInDomain(decomposed);
    // decomposition of a valid pre-trim result may never introduce outside characters
    if (isDomainCharacter(character)) {
      assert.ok(admissible, `domain character U+${code.toString(16)} escaped`);
    }
    assert.equal(
      admissible,
      isInDomain(composed),
      `domain U+${code.toString(16)}`
    );
    if (admissible) {
      assert.equal(composed, decomposed, `composition U+${code.toString(16)}`);
      // gather canonical decomposition output rather than raw input characters
      for (const member of decomposed) alphabet.add(member);
      if (code > 0x7f) nonAscii.push([code, packAscii(decomposed)]);
    }
  }
  // adjacent canonical ordering and even unblocked composition must be identity
  for (const left of alphabet) {
    for (const right of alphabet) {
      const pair = left + right;
      assert.equal(
        pair.normalize("NFD"),
        pair,
        "domain ordering is not closed"
      );
      assert.equal(
        pair.normalize("NFC"),
        pair,
        "domain composition is not closed"
      );
    }
  }
  return { alphabet: [...alphabet], nonAscii, scalarCount };
}

// expose actual pinned Node normalization for standalone differential tests
export function nodeConfirmationProjection(text) {
  const normalized = text.normalize("NFKC").trim().replace(/\s+/g, " ");
  return /^[\x20-\x7e]*$/u.test(normalized) ? normalized : null;
}

// print only recognized scalar results to keep exhaustive evidence bounded
function scalarOracle() {
  verifyBasis();
  const lines = [];
  for (const code of unicodeScalars()) {
    const value = nodeConfirmationProjection(String.fromCodePoint(code));
    // preserve an actual empty normalized result distinctly from rejection
    if (value !== null) lines.push(`${code.toString(16)}:\t${value}\n`);
  }
  return lines.join("");
}

// encode fixtures as hex instead of treating line breaks as delimiters in text
function encode(text) {
  return Buffer.from(text, "utf8").toString("hex");
}

// exercise ASCII, compatibility, diacritics, spacing, and composed sequences together
function sequenceOracle() {
  const { alphabet, nonAscii } = buildConfirmationProjection();
  const supported = [
    ...alphabet,
    ...nonAscii.map(([code]) => String.fromCodePoint(code)),
  ];
  const varied = [
    ...supported,
    "\u0301",
    "\u0327",
    "\u034f",
    "\u0085",
    "\u180e",
    "\u200b",
    "\u0000",
    "\u{1f600}",
    "\u1100",
    "\u1161",
    "\u11a8",
    "\ufffd",
  ];
  const samples = [
    "",
    " ",
    "\t\u{feff}\u{2028}\n",
    "e\u0301",
    "\u1100\u1161\u11a8",
    "CONFIRM clear-cache fixture:example",
    "\u{feff}ＣＯＮＦＩＲＭ\u{2000}clear-cache\u{2007}fixture：ﬃ\u{2029}",
    "a\u0085b",
    "a\u180eb",
    "a\u200bb",
    "a\u{1f600}b",
    "a\u0000b",
    "ﷺ",
  ];
  let state = 0x91743c86;
  // keep the differential corpus deterministic and independent of ambient randomness
  const next = (maximum) => {
    state = (Math.imul(state, 1664525) + 1013904223) >>> 0;
    return Math.floor((state / 2 ** 32) * maximum);
  };
  // use different alphabets so many full strings reach the successful path
  for (let index = 0; index < 4096; index += 1) {
    const alphabet = index % 2 === 0 ? supported : varied;
    const length = 1 + next(20);
    let input = "";
    for (let position = 0; position < length; position += 1) {
      input += alphabet[next(alphabet.length)];
    }
    samples.push(input);
  }
  return samples
    .map((input) => {
      const value = nodeConfirmationProjection(input);
      return `${encode(input)}\t${value === null ? "-" : encode(value)}\n`;
    })
    .join("");
}

// generate only the non-ascii table and exact prevalidated ASCII whitespace bytes
function renderRust() {
  const { alphabet, nonAscii, scalarCount } = buildConfirmationProjection();
  const asciiSpaces = alphabet
    .filter(
      (character) => character.codePointAt(0) <= 0x7f && isWhitespace(character)
    )
    .map(
      (character) =>
        `0x${character.codePointAt(0).toString(16).padStart(2, "0")}`
    )
    .join(", ");
  const rows = nonAscii
    .map(
      ([code, packed]) =>
        `    (0x${code.toString(16)}, 0x${packed.toString(16).padStart(8, "0")}),`
    )
    .join("\n");
  return `// @generated by rust/tools/generate-confirmation-normalization.mjs; do not edit.
// node 24.16.0 / ICU 78.3 / Unicode 17.0; all ${scalarCount} scalars checked.

/// exact ASCII bytes included in ECMAScript whitespace
pub(super) const ASCII_WHITESPACE: &[u8] = &[${asciiSpaces}];

/// codepoint and up to four ASCII bytes, low byte first; zero pads the end
pub(super) const NON_ASCII: &[(u32, u32)] = &[
${rows}
];
`;
}

// compare generated bytes by default and write only on explicit request
function main(args) {
  const mode = args[0] ?? "--check";
  if (
    args.length > 1 ||
    !["--check", "--write", "--stdout", "--oracle", "--corpus"].includes(mode)
  ) {
    throw new Error(
      "usage: generate-confirmation-normalization.mjs [--check|--write|--stdout|--oracle|--corpus]"
    );
  }
  if (mode === "--oracle") {
    process.stdout.write(scalarOracle());
    return;
  }
  if (mode === "--corpus") {
    process.stdout.write(sequenceOracle());
    return;
  }
  const source = renderRust();
  if (mode === "--stdout") {
    process.stdout.write(source);
  } else if (mode === "--write") {
    const temporary = `${output}.${process.pid}.tmp`;
    fs.writeFileSync(temporary, source, { flag: "wx" });
    fs.renameSync(temporary, output);
  } else {
    assert.equal(
      fs.readFileSync(output, "utf8"),
      source,
      "normalization table is stale"
    );
    process.stdout.write("confirmation normalization table is current\n");
  }
}

// keep compiler/test imports side-effect free
if (
  process.argv[1] &&
  import.meta.url === pathToFileURL(process.argv[1]).href
) {
  main(process.argv.slice(2));
}
