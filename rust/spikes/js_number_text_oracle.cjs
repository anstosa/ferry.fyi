"use strict";

/* global process */

const assert = require("node:assert/strict");
const { Buffer } = require("node:buffer");
const { createHash } = require("node:crypto");
const fs = require("node:fs");

const NODE = "/witness/node";
const NODE_VERSION = "v24.16.0";
const NODE_HASH = "b2959781cc5a74c357ffa02367efa8a0330cbb1c9cb347732fdfaaaca381cbcd";
const TARGET_ROWS = 16_384;
const MAX_TRANSCRIPT_BYTES = 1_048_576;
const MASK_64 = 0xffffffffffffffffn;
const SIGN_MASK = 0x8000000000000000n;
const FRACTION_MASK = 0x000fffffffffffffn;
const EXPONENT_MASK = 0x7ff0000000000000n;
const RANDOM_SEED = 0x243f6a8885a308d3n;

const ANCHORS = Object.freeze([
  Object.freeze(["0000000000000000", "0"]),
  Object.freeze(["8000000000000000", "0"]),
  Object.freeze(["3ff0000000000000", "1"]),
  Object.freeze(["bff0000000000000", "-1"]),
  Object.freeze(["7ff0000000000000", "Infinity"]),
  Object.freeze(["fff0000000000000", "-Infinity"]),
  Object.freeze(["7ff0000000000001", "NaN"]),
  Object.freeze(["7ff8000000000000", "NaN"]),
  Object.freeze(["7fffffffffffffff", "NaN"]),
  Object.freeze(["fff0000000000001", "NaN"]),
  Object.freeze(["fff8000000000000", "NaN"]),
  Object.freeze(["ffffffffffffffff", "NaN"]),
  Object.freeze(["0000000000000001", "5e-324"]),
  Object.freeze(["8000000000000001", "-5e-324"]),
  Object.freeze(["000fffffffffffff", "2.225073858507201e-308"]),
  Object.freeze(["0010000000000000", "2.2250738585072014e-308"]),
  Object.freeze(["7fefffffffffffff", "1.7976931348623157e+308"]),
  Object.freeze(["ffefffffffffffff", "-1.7976931348623157e+308"]),
  Object.freeze(["433fffffffffffff", "9007199254740991"]),
  Object.freeze(["4340000000000000", "9007199254740992"]),
  Object.freeze(["3e7ad7f29abcaf48", "1e-7"]),
  Object.freeze(["3eb0c6f7a0b5ed8c", "9.999999999999997e-7"]),
  Object.freeze(["3eb0c6f7a0b5ed8d", "0.000001"]),
  Object.freeze(["4415af1d78b58c40", "100000000000000000000"]),
  Object.freeze(["444b1ae4d6e2ef4f", "999999999999999900000"]),
  Object.freeze(["444b1ae4d6e2ef50", "1e+21"]),
  Object.freeze(["430c6bf526340002", "1000000000000000.2"]),
  Object.freeze(["c30c6bf526340002", "-1000000000000000.2"]),
  Object.freeze(["430c6bf526340006", "1000000000000000.8"]),
  Object.freeze(["431c6bf52633ffff", "1999999999999999.8"]),
  Object.freeze(["0060000000000000", "7.120236347223045e-307"]),
  Object.freeze(["3e60000000000000", "2.9802322387695312e-8"]),
  Object.freeze(["4300000000000002", "562949953421312.2"]),
  Object.freeze(["4310000000000001", "1125899906842624.2"])
]);

const buffer = new ArrayBuffer(8);
const view = new DataView(buffer);
const cases = new Set();
let randomState = RANDOM_SEED;

// hash one file without retaining its bytes
function sha256File(filename) {
  const hash = createHash("sha256");
  const chunk = Buffer.allocUnsafe(65_536);
  const descriptor = fs.openSync(filename, "r");
  try {
    // consume the complete executable
    for (;;) {
      const length = fs.readSync(descriptor, chunk, 0, chunk.length, null);
      // stop only at the file boundary
      if (length === 0) {
        break;
      }
      hash.update(chunk.subarray(0, length));
    }
  } finally {
    fs.closeSync(descriptor);
  }
  return hash.digest("hex");
}

// decode one big-endian ieee-754 word
function numberFromBits(bits) {
  assert.equal(bits >= 0n && bits <= MASK_64, true);
  view.setBigUint64(0, bits, false);
  assert.equal(view.getBigUint64(0, false), bits);
  return view.getFloat64(0, false);
}

// encode one number as a big-endian ieee-754 word
function bitsFromNumber(value) {
  view.setFloat64(0, value, false);
  return view.getBigUint64(0, false);
}

// retain one unique raw word
function addBits(bits) {
  assert.equal(bits >= 0n && bits <= MASK_64, true);
  cases.add(bits);
}

// retain nearby words on both sign branches
function addNeighborhood(center, radius) {
  // traverse the requested ulp radius
  for (let offset = -radius; offset <= radius; offset += 1) {
    const bits = center + BigInt(offset);
    assert.equal(bits >= 0n && bits < SIGN_MASK, true);
    addBits(bits);
    addBits(bits | SIGN_MASK);
  }
}

// advance one fixed splitmix64 stream
function nextRandom() {
  randomState = (randomState + 0x9e3779b97f4a7c15n) & MASK_64;
  let mixed = randomState;
  mixed = ((mixed ^ (mixed >> 30n)) * 0xbf58476d1ce4e5b9n) & MASK_64;
  mixed = ((mixed ^ (mixed >> 27n)) * 0x94d049bb133111ebn) & MASK_64;
  return mixed ^ (mixed >> 31n);
}

// verify the independent literal expectations
function addAndCheckAnchors() {
  // check every reviewed node spelling
  for (const [hex, expected] of ANCHORS) {
    const bits = BigInt(`0x${hex}`);
    assert.equal(String(numberFromBits(bits)), expected, hex);
    addBits(bits);
  }
}

// cover all special encodings and finite edges
function addSpecialAndEdgeCases() {
  const nanPayloads = [
    1n,
    2n,
    3n,
    0x0003ffffffffffffn,
    0x0004000000000000n,
    0x0004000000000001n,
    0x0007ffffffffffffn,
    0x0008000000000000n,
    0x0008000000000001n,
    FRACTION_MASK
  ];
  // retain signaling and quiet nan payloads under both signs
  for (const payload of nanPayloads) {
    addBits(EXPONENT_MASK | payload);
    addBits(SIGN_MASK | EXPONENT_MASK | payload);
  }
  // cover the low subnormal edge directly
  for (let bits = 0n; bits <= 32n; bits += 1n) {
    addBits(bits);
    addBits(bits | SIGN_MASK);
  }
  addNeighborhood(0x0010000000000000n, 32);
  // cover the finite-to-infinite edge without entering nan payload space
  for (let offset = 0n; offset <= 32n; offset += 1n) {
    const bits = 0x7fefffffffffffffn - offset;
    addBits(bits);
    addBits(bits | SIGN_MASK);
  }
}

// cover every finite normal exponent and power-of-two boundary
function addBinaryExponentBands() {
  // traverse all biased finite normal exponents
  for (let exponent = 1; exponent <= 2046; exponent += 1) {
    const base = BigInt(exponent) << 52n;
    const patternA = (BigInt(exponent) * 0x9e3779b97f4a7n) & FRACTION_MASK;
    const patternB = (BigInt(exponent) * 0xd1b54a32d192edn) & FRACTION_MASK;
    addBits(base);
    addBits(base | SIGN_MASK);
    addBits(base - 1n);
    addBits(base + 1n);
    // alternate the patterned sign without changing its exponent stratum
    const signA = exponent % 2 === 0 ? 0n : SIGN_MASK;
    const signB = exponent % 2 === 0 ? SIGN_MASK : 0n;
    addBits(signA | base | patternA);
    addBits(signB | base | patternB);
  }
}

// cover decimal carries and notation transitions
function addDecimalBands() {
  // traverse every finite decimal power accepted by binary64
  for (let exponent = -323; exponent <= 308; exponent += 1) {
    const center = bitsFromNumber(Number(`1e${exponent}`));
    assert.equal(center > 0n && center < EXPONENT_MASK, true);
    addBits(center - 1n);
    addBits(center);
    addBits(center + 1n);
    addBits(center | SIGN_MASK);
  }
  const transitionCenters = [
    0x3e7ad7f29abcaf48n,
    0x3eb0c6f7a0b5ed8dn,
    0x3f1a36e2eb1c432dn,
    0x4415af1d78b58c40n,
    0x444b1ae4d6e2ef50n
  ];
  // deepen the ecmascript fixed/scientific boundaries
  for (const center of transitionCenters) {
    addNeighborhood(center, 12);
  }
}

// cover integer safety and reviewed halfway-even selections
function addIntegerAndTieCases() {
  addNeighborhood(0x433fffffffffffffn, 64);
  addNeighborhood(0x4340000000000000n, 64);
  const tieCenters = [
    0x0060000000000000n,
    0x3e60000000000000n,
    0x4300000000000002n,
    0x430c6bf526340002n,
    0x430c6bf526340006n,
    0x4310000000000001n,
    0x431c6bf52633ffffn
  ];
  // retain both sides of each decimal tie or interval boundary
  for (const center of tieCenters) {
    addNeighborhood(center, 8);
  }
}

// fill remaining rows with exponent-stratified raw words
function addStratifiedRandomCases() {
  let index = 0;
  // stop at the exact transcript row budget
  while (cases.size < TARGET_ROWS) {
    const exponent = (index * 811 + 37) % 2047;
    const fraction = (nextRandom() & FRACTION_MASK) | 1n;
    const sign = nextRandom() & SIGN_MASK;
    addBits(sign | (BigInt(exponent) << 52n) | fraction);
    index += 1;
  }
  assert.equal(cases.size, TARGET_ROWS);
}

// render and validate the exact ascii transcript
function renderTranscript() {
  const lines = [];
  // render each unique raw word once in insertion order
  for (const bits of cases) {
    const hex = bits.toString(16).padStart(16, "0");
    const text = String(numberFromBits(bits));
    const line = `${hex}\t${text}`;
    assert.match(
      line,
      /^[0-9a-f]{16}\t(?:NaN|-?Infinity|-?(?:0|[1-9][0-9]*)(?:\.[0-9]+)?(?:e[+-][0-9]+)?)$/
    );
    assert.equal(Buffer.byteLength(line, "ascii"), line.length);
    lines.push(line);
  }
  assert.equal(new Set(lines.map((line) => line.slice(0, 16))).size, lines.length);
  const transcript = `${lines.join("\n")}\n`;
  assert.equal(Buffer.byteLength(transcript, "ascii") < MAX_TRANSCRIPT_BYTES, true);
  return transcript;
}

// pin the runtime before it can produce evidence
assert.equal(process.execPath, NODE);
assert.equal(process.version, NODE_VERSION);
assert.equal(sha256File(NODE), NODE_HASH);

addAndCheckAnchors();
addSpecialAndEdgeCases();
addBinaryExponentBands();
addDecimalBands();
addIntegerAndTieCases();
assert.equal(cases.size <= TARGET_ROWS, true);
addStratifiedRandomCases();
process.stdout.write(renderTranscript());
