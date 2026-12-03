"use strict";

/* global __filename, process */

const assert = require("node:assert/strict");
const { Buffer } = require("node:buffer");
const { createHash } = require("node:crypto");
const fs = require("node:fs");

const NODE = "/witness/node";
const ORACLE = "/fixture/oracle.cjs";
const NODE_VERSION = "v24.16.0";
const NODE_HASH = "b2959781cc5a74c357ffa02367efa8a0330cbb1c9cb347732fdfaaaca381cbcd";
const MAX_TRANSCRIPT_BYTES = 1_048_576;
const cases = new Map();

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

// encode text as its lowercase utf8 byte spelling
function utf8Hex(text) {
  return Buffer.from(text, "utf8").toString("hex");
}

// encode every javascript utf16 unit without scalar normalization
function utf16Hex(text) {
  let hex = "";
  // retain every unit in its original order
  for (let index = 0; index < text.length; index += 1) {
    hex += text.charCodeAt(index).toString(16).padStart(4, "0");
  }
  return hex;
}

// classify one complete untrimmed json string token through node
function observe(input) {
  try {
    const value = JSON.parse(input);
    // reject valid json values that are not string tokens
    if (typeof value !== "string") {
      return Object.freeze(["invalid", "-", "-", "-", "-"]);
    }
    const quoted = JSON.stringify(value);
    assert.equal(typeof quoted, "string");
    return Object.freeze([
      "ok",
      utf16Hex(value),
      utf8Hex(value),
      value.isWellFormed() ? "1" : "0",
      utf8Hex(quoted)
    ]);
  } catch (error) {
    // classify only syntax rejection as an invalid token
    assert.equal(error instanceof SyntaxError, true);
    return Object.freeze(["invalid", "-", "-", "-", "-"]);
  }
}

// retain one uniquely named complete token and optional reviewed result
function addCase(name, input, expected) {
  assert.match(name, /^[a-z0-9_]+$/);
  assert.equal(cases.has(name), false, name);
  assert.equal(typeof input, "string");
  // keep outer json whitespace outside the witness contract
  if (input.length > 0) {
    const outerWhitespace = [0x09, 0x0a, 0x0d, 0x20];
    assert.equal(outerWhitespace.includes(input.charCodeAt(0)), false, name);
    assert.equal(outerWhitespace.includes(input.charCodeAt(input.length - 1)), false, name);
  }
  const result = observe(input);
  // verify independently reviewed anchor results
  if (expected !== undefined) {
    assert.deepEqual(result, expected, name);
  }
  cases.set(name, Object.freeze({ input, result }));
}

// spell one bmp unit as a json unicode escape
function unicodeEscape(codeUnit) {
  return `\\u${codeUnit.toString(16).padStart(4, "0")}`;
}

// add fixed lexical and projection anchors
function addAnchors() {
  addCase("empty", '""', ["ok", "", "", "1", "2222"]);
  addCase("ascii", '"ferry"', ["ok", "00660065007200720079", "6665727279", "1", "22666572727922"]);
  addCase("escape_quote", '"\\""', ["ok", "0022", "22", "1", "225c2222"]);
  addCase("escape_backslash", '"\\\\"', ["ok", "005c", "5c", "1", "225c5c22"]);
  addCase("escape_solidus", '"\\/"', ["ok", "002f", "2f", "1", "222f22"]);
  addCase("escape_backspace", '"\\b"', ["ok", "0008", "08", "1", "225c6222"]);
  addCase("escape_form_feed", '"\\f"', ["ok", "000c", "0c", "1", "225c6622"]);
  addCase("escape_newline", '"\\n"', ["ok", "000a", "0a", "1", "225c6e22"]);
  addCase("escape_carriage_return", '"\\r"', ["ok", "000d", "0d", "1", "225c7222"]);
  addCase("escape_tab", '"\\t"', ["ok", "0009", "09", "1", "225c7422"]);
  addCase("escape_unicode_nul", '"\\u0000"', ["ok", "0000", "00", "1", "225c753030303022"]);
  addCase("literal_precomposed", '"é"', ["ok", "00e9", "c3a9", "1", "22c3a922"]);
  addCase("literal_combining", '"é"', ["ok", "00650301", "65cc81", "1", "2265cc8122"]);
  addCase("literal_astral", '"𝄞"', ["ok", "d834dd1e", "f09d849e", "1", "22f09d849e22"]);
  addCase("escaped_astral", '"\\ud834\\udd1e"', ["ok", "d834dd1e", "f09d849e", "1", "22f09d849e22"]);
  addCase("escaped_lone_high", '"\\ud800"', ["ok", "d800", "efbfbd", "0", "225c756438303022"]);
  addCase("escaped_lone_low", '"\\udc00"', ["ok", "dc00", "efbfbd", "0", "225c756463303022"]);
  addCase("escaped_pair_boundary", '"\\ud800\\udc00"', ["ok", "d800dc00", "f0908080", "1", "22f090808022"]);
  addCase("literal_line_separator", '" "', ["ok", "2028", "e280a8", "1", "22e280a822"]);
  addCase("escaped_line_separator", '"\\u2028"', ["ok", "2028", "e280a8", "1", "22e280a822"]);
  addCase("literal_paragraph_separator", '" "', ["ok", "2029", "e280a9", "1", "22e280a922"]);
  addCase("escaped_paragraph_separator", '"\\u2029"', ["ok", "2029", "e280a9", "1", "22e280a922"]);
}

// add malformed tokens and nonstring json values
function addInvalidCases() {
  const fixtures = [
    ["missing_token", ""],
    ["missing_open_quote", 'ferry"'],
    ["missing_close_quote", '"ferry'],
    ["only_quote", '"'],
    ["trailing_backslash", '"ferry\\'],
    ["bad_escape_x", '"\\x41"'],
    ["bad_escape_v", '"\\v"'],
    ["bad_escape_single_quote", '"\\\'"'],
    ["bad_escape_zero", '"\\0"'],
    ["bad_unicode_empty", '"\\u"'],
    ["bad_unicode_one_digit", '"\\u0"'],
    ["bad_unicode_two_digits", '"\\u00"'],
    ["bad_unicode_three_digits", '"\\u000"'],
    ["bad_unicode_nondigit_first", '"\\ug000"'],
    ["bad_unicode_nondigit_last", '"\\u000g"'],
    ["raw_quote", '"""'],
    ["trailing_letter", '"ok"x'],
    ["trailing_string", '"ok""x"'],
    ["trailing_null", '"ok"null'],
    ["trailing_comma", '"ok",'],
    ["nonstring_null", "null"],
    ["nonstring_bool", "true"],
    ["nonstring_number", "1"],
    ["nonstring_array", "[]"],
    ["nonstring_object", "{}"]
  ];
  // retain each reviewed invalid class once
  for (const [name, input] of fixtures) {
    addCase(name, input, ["invalid", "-", "-", "-", "-"]);
  }
}

// cover every c0 byte in both forbidden literal and escaped forms
function addControlCases() {
  // traverse the complete c0 range
  for (let codeUnit = 0; codeUnit <= 0x1f; codeUnit += 1) {
    const hex = codeUnit.toString(16).padStart(2, "0");
    addCase(`raw_c0_${hex}`, `"${String.fromCharCode(codeUnit)}"`, ["invalid", "-", "-", "-", "-"]);
    addCase(`escaped_c0_${hex}`, `"${unicodeEscape(codeUnit)}"`);
  }
}

// cover every isolated utf16 surrogate unit exactly once
function addSurrogateUnitCases() {
  // traverse both complete surrogate ranges
  for (let codeUnit = 0xd800; codeUnit <= 0xdfff; codeUnit += 1) {
    const hex = codeUnit.toString(16);
    addCase(`surrogate_unit_${hex}`, `"${unicodeEscape(codeUnit)}"`, [
      "ok",
      hex,
      "efbfbd",
      "0",
      utf8Hex(`"${unicodeEscape(codeUnit)}"`)
    ]);
  }
}

// cover pairing direction, adjacency and boundary combinations
function addSurrogateCombinationCases() {
  const highs = [0xd800, 0xd834, 0xdbff];
  const lows = [0xdc00, 0xdd1e, 0xdfff];
  // combine selected boundary and interior high units
  for (const high of highs) {
    // combine selected boundary and interior low units
    for (const low of lows) {
      const highHex = high.toString(16);
      const lowHex = low.toString(16);
      addCase(`pair_${highHex}_${lowHex}`, `"${unicodeEscape(high)}${unicodeEscape(low)}"`);
      addCase(`reversed_${lowHex}_${highHex}`, `"${unicodeEscape(low)}${unicodeEscape(high)}"`);
      addCase(`separated_${highHex}_${lowHex}`, `"${unicodeEscape(high)}a${unicodeEscape(low)}"`);
    }
  }
  addCase("two_high_then_low", '"\\ud800\\ud834\\udd1e"');
  addCase("high_then_two_low", '"\\ud834\\udd1e\\udfff"');
  addCase("high_combining_low", '"\\ud800\\u0301\\udc00"');
  addCase("pair_then_ascii_then_pair", '"\\ud800\\udc00a\\udbff\\udfff"');
}

// cover literal and escaped unicode noncharacters
function addNoncharacterCases() {
  const codePoints = [0xfdd0, 0xfdef, 0xfffe, 0xffff];
  // retain both lexical spellings for each bmp noncharacter
  for (const codePoint of codePoints) {
    const hex = codePoint.toString(16);
    addCase(`literal_noncharacter_${hex}`, `"${String.fromCodePoint(codePoint)}"`);
    addCase(`escaped_noncharacter_${hex}`, `"${unicodeEscape(codePoint)}"`);
  }
  addCase("literal_noncharacter_1fffe", `"${String.fromCodePoint(0x1fffe)}"`);
  addCase("literal_noncharacter_10ffff", `"${String.fromCodePoint(0x10ffff)}"`);
  addCase("escaped_noncharacter_10ffff", '"\\udbff\\udfff"');
}

// render and validate the exact tab-separated transcript
function renderTranscript() {
  const lines = [];
  // render each uniquely named token once in insertion order
  for (const [name, entry] of cases) {
    const line = ["case", name, utf8Hex(entry.input), ...entry.result].join("\t");
    assert.match(
      line,
      /^case\t[a-z0-9_]+\t[0-9a-f]*\t(?:ok\t[0-9a-f]*\t[0-9a-f]*\t[01]\t[0-9a-f]+|invalid\t-\t-\t-\t-)$/u
    );
    lines.push(line);
  }
  assert.equal(lines.length, cases.size);
  const transcript = `${lines.join("\n")}\n`;
  assert.equal(Buffer.byteLength(transcript, "ascii") < MAX_TRANSCRIPT_BYTES, true);
  return transcript;
}

// pin the runtime before it can produce evidence
assert.equal(process.execPath, NODE);
assert.equal(__filename, ORACLE);
assert.equal(process.version, NODE_VERSION);
assert.equal(sha256File(NODE), NODE_HASH);

addAnchors();
addInvalidCases();
addControlCases();
addSurrogateUnitCases();
addSurrogateCombinationCases();
addNoncharacterCases();
process.stdout.write(renderTranscript());
