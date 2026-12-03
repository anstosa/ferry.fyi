"use strict";

const EXPECTED_NODE = "v24.16.0";
const EXPECTED_V8 = "13.6.233.17-node.49";
const DENSE_CASES = 8281;
const HALF_LIVES = [90, 5400, 86400, 604800, 15552000];
const bytes = new ArrayBuffer(8);
const view = new DataView(bytes);

// reject any runtime other than the reviewed pow implementation
if (process.version !== EXPECTED_NODE || process.versions.v8 !== EXPECTED_V8) {
  throw new Error(`unrecognized runtime ${process.version}/${process.versions.v8}`);
}

// convert one raw binary64 payload into a number
function numberFromBits(bits) {
  view.setBigUint64(0, bits, false);
  return view.getFloat64(0, false);
}

// return one number's complete binary64 payload
function bitsFromNumber(value) {
  view.setFloat64(0, value, false);
  return view.getBigUint64(0, false);
}

// evaluate the original constant-base source operation
function sourcePow2(exponent) {
  return 2 ** exponent;
}

const cases = [];

// retain one named exact boundary observation
function addCase(label, exponent) {
  cases.push([label, exponent]);
}

addCase("positive-zero", 0);
addCase("negative-zero", -0);
addCase("negative-one", -1);
addCase("negative-half", -0.5);
addCase("negative-third", -1 / 3);
addCase("positive-half-fold", 0.5);
addCase("positive-two-fold", 2);
addCase("positive-infinity", Number.POSITIVE_INFINITY);
addCase("negative-infinity", Number.NEGATIVE_INFINITY);
addCase("canonical-nan", Number.NaN);
addCase("payload-nan", numberFromBits(0x7ff0000000000001n));
addCase("negative-payload-nan", numberFromBits(0xfff8000000000042n));
addCase("negative-min-subnormal-exponent", numberFromBits(0x8000000000000001n));
addCase("negative-max-subnormal-exponent", numberFromBits(0x800fffffffffffffn));
addCase("negative-two-minus-65", -(2 ** -65));
addCase("negative-below-two-minus-65", numberFromBits(0xbbefffffffffffffn));
addCase("normal-output-floor", -1022);
addCase("subnormal-output", -1023);
addCase("min-subnormal-output", -1074);
addCase("underflow-tie", -1075);
addCase("underflow-below", numberFromBits(0xc090cc0000000001n));
addCase("observed-ulp-1179-5400", -1179 / 5400);
addCase("observed-ulp-82-604800", -82 / 604800);
addCase("observed-ulp-7373-15552000", -7373 / 15552000);

let state = 0x6a09e667f3bcc909n;
// cover the operational age-over-half-life domain densely and deterministically
for (let index = 0; index < DENSE_CASES; index += 1) {
  state = BigInt.asUintN(64, state * 6364136223846793005n + 1442695040888963407n);
  const ageWhole = Number(state % 20000001n);
  const ageFraction = Number((state >> 32n) & 1023n) / 1024;
  const halfLife = HALF_LIVES[index % HALF_LIVES.length];
  addCase(`dense-${index.toString().padStart(4, "0")}`, -(ageWhole + ageFraction) / halfLife);
}

process.stdout.write(`node=${process.version}\n`);
process.stdout.write(`v8=${process.versions.v8}\n`);
process.stdout.write(`cases=${cases.length}\n`);
// emit the exact input and source-result payload for every case
for (const [label, exponent] of cases) {
  const input = bitsFromNumber(exponent).toString(16).padStart(16, "0");
  const output = bitsFromNumber(sourcePow2(exponent)).toString(16).padStart(16, "0");
  process.stdout.write(`${label}\t${input}\t${output}\n`);
}
