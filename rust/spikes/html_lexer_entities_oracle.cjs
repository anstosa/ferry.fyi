"use strict";

// Build a bounded exhaustive named-reference corpus from the installed compact trie.

const assert = require("node:assert/strict");
const { Buffer } = require("node:buffer");
const { createHash } = require("node:crypto");
const fs = require("node:fs");
const path = require("node:path");
const process = require("node:process");

const VALUE_LENGTH = 0xc000;
const FLAG13 = 0x2000;
const BRANCH_LENGTH = 0x1f80;
const JUMP_TABLE = 0x007f;
const EXPECTED = Object.freeze({
  "decode-codepoint.js": "98d97fd43e4db015e5afa7c69b1055cd1ade8114530ea01734add86184125271",
  "decode.js": "e318cd751279428b7d7e6e9e4c0dc7cc8a4c78e8c2bd00d42da9f8e7b3ef5c07",
  "generated/decode-data-html.js":
    "80b85ad02696af10d597c1353db7eb01fbbe4db5b922ac8693c29cbe18d53ac4"
});
const MISMATCHES = Object.freeze(["\0", "!", "0", ";", "=", "A", "a", "z", "\x7f", "é", "🚢"]);
const root = path.resolve(process.argv[2] ?? "node_modules/htmlparser2/node_modules/entities/dist/commonjs");

// hash one exact installed implementation input
function sha256(bytes) {
  return createHash("sha256").update(bytes).digest("hex");
}

// reject a partially updated or different installed oracle
for (const [relative, expected] of Object.entries(EXPECTED)) {
  const actual = sha256(fs.readFileSync(path.join(root, relative)));
  assert.equal(actual, expected, `installed oracle changed: ${relative}`);
}

const { DecodingMode, EntityDecoder, htmlDecodeTree } = require(path.join(root, "decode.js"));
assert.equal(htmlDecodeTree.length, 12_075);
const inputs = new Set();
const acceptedPaths = new Set();
const legacyPaths = new Set();
let compactRuns = 0;

// reproduce the installed trie's three branch encodings for corpus traversal
function determineBranch(current, nodeIndex, code) {
  const branchCount = (current & BRANCH_LENGTH) >> 7;
  const jumpOffset = current & JUMP_TABLE;
  // a zero count stores one exact branch byte inline
  if (branchCount === 0) {
    return jumpOffset !== 0 && code === jumpOffset ? nodeIndex : -1;
  }
  // a nonzero offset indexes a dense range with zero holes
  if (jumpOffset !== 0) {
    const value = code - jumpOffset;
    return value < 0 || value >= branchCount ? -1 : htmlDecodeTree[nodeIndex + value] - 1;
  }
  const packedSlots = (branchCount + 1) >> 1;
  let low = 0;
  let high = branchCount;
  // binary-search the packed sorted dictionary keys
  while (low < high) {
    const middle = (low + high) >> 1;
    const packed = htmlDecodeTree[nodeIndex + (middle >> 1)];
    const key = (packed >> ((middle & 1) * 8)) & 0xff;
    // retain the half that can contain this byte
    if (key < code) {
      low = middle + 1;
    } else {
      high = middle;
    }
  }
  // reject an insertion point without an exact key
  if (low >= branchCount) {
    return -1;
  }
  const packed = htmlDecodeTree[nodeIndex + (low >> 1)];
  const key = (packed >> ((low & 1) * 8)) & 0xff;
  return key === code ? htmlDecodeTree[nodeIndex + packedSlots + low] : -1;
}

// add eof branch compact-run and mismatch cases for every reachable trie path
function walk(startIndex, startPrefix, depth) {
  assert.ok(depth <= 64, `entity trie depth escaped bound at ${startIndex}: ${JSON.stringify(startPrefix)}`);
  let treeIndex = startIndex;
  let prefix = startPrefix;
  let current = htmlDecodeTree[treeIndex];
  let valueLength = (current & VALUE_LENGTH) >> 14;
  inputs.add(prefix);
  // expand the exact mandatory bytes represented by one compact run
  if (valueLength === 0 && (current & FLAG13) !== 0) {
    compactRuns += 1;
    const runLength = (current & BRANCH_LENGTH) >> 7;
    let run = String.fromCharCode(current & JUMP_TABLE);
    // unpack the remaining two-byte slots
    for (let index = 1; index < runLength; index += 1) {
      const packedIndex = index - 1;
      const packed = htmlDecodeTree[treeIndex + 1 + (packedIndex >> 1)];
      run += String.fromCharCode((packed >> ((packedIndex & 1) * 8)) & 0xff);
    }
    // exercise eof and mismatches at every point inside the mandatory run
    for (let index = 0; index < run.length; index += 1) {
      const partial = prefix + run.slice(0, index);
      inputs.add(partial);
      // include ascii attribute exceptions and non-ascii valid terminators
      for (const mismatch of MISMATCHES) {
        // retain only true mismatches at this position
        if (mismatch !== run[index]) {
          inputs.add(partial + mismatch);
        }
      }
    }
    prefix += run;
    treeIndex += 1 + (runLength >> 1);
    current = htmlDecodeTree[treeIndex];
    valueLength = (current & VALUE_LENGTH) >> 14;
    assert.equal(valueLength === 0 && (current & FLAG13) !== 0, false, "nested compact run");
    inputs.add(prefix);
  }
  // record each full semicolon-required or legacy value path
  if (valueLength !== 0) {
    const accepted = (current & FLAG13) !== 0 ? `${prefix};` : prefix;
    acceptedPaths.add(accepted);
    inputs.add(accepted);
    // make every legacy path face each relevant lookahead class
    if ((current & FLAG13) === 0) {
      legacyPaths.add(prefix);
      for (const mismatch of MISMATCHES) {
        inputs.add(prefix + mismatch);
      }
    }
  }
  const nodeIndex = treeIndex + Math.max(1, valueLength);
  const children = [];
  // inline one-word values are terminal because their low bits store the scalar
  if (valueLength !== 1) {
    // discover every ascii child from the trie itself rather than a name list
    for (let code = 0; code < 128; code += 1) {
      const child = determineBranch(current, nodeIndex, code);
      // retain actual branches while excluding dense-table holes
      if (child >= 0) {
        children.push([code, child]);
      }
    }
  }
  // exercise missing branches at each ordinary node
  for (const mismatch of MISMATCHES) {
    const code = mismatch.charCodeAt(0);
    // non-ascii values cannot be trie branches
    if (valueLength === 1 || code >= 128 || determineBranch(current, nodeIndex, code) < 0) {
      inputs.add(prefix + mismatch);
    }
  }
  // recurse after collecting this node's complete local witness set
  for (const [code, child] of children) {
    walk(child, prefix + String.fromCharCode(code), depth + 1);
  }
}

walk(0, "", 0);
assert.equal(acceptedPaths.size, 2_231, "full named-reference mapping changed");
assert.equal(legacyPaths.size, 212, "unflagged value paths changed");
assert.equal([...legacyPaths].filter((name) => !name.endsWith(";")).length, 106,
  "semicolonless legacy set changed");
assert.ok(compactRuns > 0, "compact-run cases absent");

// add numeric starts replacement boundaries c1 values and both overflow grammars
function addNumericCases() {
  const starts = ["#", "#;", "#x", "#X", "#x;", "#Xg", "#-1"];
  // include every incomplete numeric start
  for (const input of starts) {
    inputs.add(input);
  }
  const boundaries = [
    0, 1, 9, 10, 13, 31, 32, 126, 127, 128, 129, 130, 131, 132, 133, 134, 135,
    136, 137, 138, 139, 140, 141, 142, 143, 144, 145, 146, 147, 148, 149, 150, 151,
    152, 153, 154, 155, 156, 157, 158, 159, 160, 255, 55295, 55296, 57343, 57344,
    65535, 65536, 1_114_110, 1_114_111, 1_114_112, 0xffff_ffff
  ];
  // cover both radices and terminator classes around every semantic boundary
  for (const value of boundaries) {
    const forms = [`#${value}`, `#x${value.toString(16)}`, `#X${value.toString(16).toUpperCase()}`];
    for (const form of forms) {
      for (const suffix of ["", ";", "!", "=", "é", "🚢"]) {
        inputs.add(form + suffix);
      }
    }
  }
  // force finite overflow and infinity-sized accumulation without unbounded fixtures
  for (const length of [32, 128, 512, 1_024]) {
    inputs.add(`#${"9".repeat(length)}`);
    inputs.add(`#${"9".repeat(length)};tail`);
    inputs.add(`#x${"f".repeat(length)}`);
    inputs.add(`#X${"F".repeat(length)};tail`);
  }
  let state = 0x6d2b79f5;
  // sample additional values reproducibly across the full u32 range
  for (let index = 0; index < 2_048; index += 1) {
    state = (Math.imul(state, 1_664_525) + 1_013_904_223) >>> 0;
    inputs.add(`#${state}${index % 2 === 0 ? ";" : "!"}`);
    inputs.add(`#x${state.toString(16)}${index % 3 === 0 ? ";" : "!"}`);
  }
}

addNumericCases();

// invoke the installed streaming decoder and finalize incomplete eof states
function oracle(input, mode) {
  let output = "";
  let emittedConsumed = null;
  const decoder = new EntityDecoder(htmlDecodeTree, (codePoint, consumed) => {
    output += String.fromCodePoint(codePoint);
    // both halves of a multi-unit value share one consumption count
    if (emittedConsumed !== null) {
      assert.equal(emittedConsumed, consumed);
    }
    emittedConsumed = consumed;
  });
  decoder.startEntity(mode);
  let consumed = decoder.write(input, 0);
  // finalize only the streaming decoder's incomplete sentinel
  if (consumed < 0) {
    consumed = decoder.end();
  }
  // a rejection emits no output
  if (consumed === 0) {
    assert.equal(output, "");
    return null;
  }
  assert.equal(emittedConsumed, consumed);
  const scalars = Array.from(output);
  assert.ok(scalars.length === 1 || scalars.length === 2, "unexpected decoded scalar count");
  return {
    consumed: consumed - 1,
    first: scalars[0].codePointAt(0),
    second: scalars.length === 2 ? scalars[1].codePointAt(0) : null
  };
}

const sortedInputs = Array.from(inputs).sort((left, right) => Buffer.compare(Buffer.from(left), Buffer.from(right)));
// emit both requested htmlparser2 modes for every generated input
for (const input of sortedInputs) {
  for (const mode of [DecodingMode.Legacy, DecodingMode.Attribute]) {
    const expected = oracle(input, mode);
    const inputHex = Buffer.from(input, "utf8").toString("hex") || "-";
    // use one simple tab record that rust can replay without a json dependency
    if (expected === null) {
      process.stdout.write(`${mode}\t${inputHex}\t-\t-\t-\n`);
    } else {
      const second = expected.second === null ? "-" : expected.second.toString(16);
      process.stdout.write(
        `${mode}\t${inputHex}\t${expected.consumed}\t${expected.first.toString(16)}\t${second}\n`
      );
    }
  }
}
