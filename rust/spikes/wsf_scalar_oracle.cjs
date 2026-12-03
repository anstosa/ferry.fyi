"use strict";

/* global Buffer, process */

const assert = require("node:assert/strict");
const { createHash } = require("node:crypto");
const fs = require("node:fs");
const vm = require("node:vm");

const NODE = "/witness/node";
const NODE_VERSION = "v24.16.0";
const NODE_HASH = "b2959781cc5a74c357ffa02367efa8a0330cbb1c9cb347732fdfaaaca381cbcd";
const SOURCE = "/fixture/server/lib/wsf/tidalCancellations.ts";
const SOURCE_HASH = "f4f396431edb8e811233ab95a47e591a5e50cfe3f18d0a1e35888dba3faf8112";
const SOURCE_BINDING_HASH =
  "6f75b6027dcb08f28897eab01d4fe8041de95f967e250556cad815e26d5b972f";
const MAX_TRANSCRIPT_BYTES = 1_048_576;
const MAX_INPUT_BYTES = 4_096;
const RANDOM_CASES = 768;
const RANDOM_SEED = 0x6d2b79f5;

const numberBuffer = new ArrayBuffer(8);
const numberView = new DataView(numberBuffer);
const numberCases = [];
const numberNames = new Set();
const tideCases = [];
const tideNames = new Set();
let randomState = RANDOM_SEED;

// hash one pinned file before it affects the witness
function pinnedFile(filename, expected) {
  const bytes = fs.readFileSync(filename);
  assert.equal(createHash("sha256").update(bytes).digest("hex"), expected, filename);
  return bytes;
}

// encode arbitrary input without delimiter ambiguity
function utf8Hex(input) {
  return Buffer.from(input, "utf8").toString("hex");
}

// encode one ecmascript number as big-endian binary64
function binary64(value) {
  // canonicalize every nan spelling and payload
  if (Number.isNaN(value)) {
    return "nan";
  }
  numberView.setFloat64(0, value, false);
  return numberView.getBigUint64(0, false).toString(16).padStart(16, "0");
}

// retain one named Number string
function addNumber(name, input) {
  assert.match(name, /^[a-z0-9_]+$/);
  assert.equal(numberNames.has(name), false, name);
  assert.equal(Buffer.byteLength(input) <= MAX_INPUT_BYTES, true, name);
  numberNames.add(name);
  numberCases.push(Object.freeze({ input, name }));
}

// retain one named tide scalar input
function addTide(name, input, isPm = false) {
  assert.match(name, /^[a-z0-9_]+$/);
  assert.equal(tideNames.has(name), false, name);
  assert.equal(Buffer.byteLength(input) <= MAX_INPUT_BYTES, true, name);
  tideNames.add(name);
  tideCases.push(Object.freeze({ input, isPm, name }));
}

// advance one fixed xorshift32 stream
function nextRandom() {
  randomState ^= randomState << 13;
  randomState ^= randomState >>> 17;
  randomState ^= randomState << 5;
  randomState >>>= 0;
  return randomState;
}

// locate one exact source declaration with unique boundaries
function declarationBetween(source, start, end) {
  const startIndex = source.indexOf(start);
  assert.notEqual(startIndex, -1, start);
  assert.equal(source.indexOf(start, startIndex + start.length), -1, start);
  const endIndex = source.indexOf(end, startIndex + start.length);
  assert.notEqual(endIndex, -1, end);
  return source.slice(startIndex, endIndex).trim();
}

// extract one regex literal following an exact source prefix
function regexFromSource(source, prefix) {
  const prefixIndex = source.indexOf(prefix);
  assert.notEqual(prefixIndex, -1, prefix);
  assert.equal(source.indexOf(prefix, prefixIndex + prefix.length), -1, prefix);
  const start = prefixIndex + prefix.length;
  assert.equal(source[start], "/", prefix);
  let escaped = false;
  let inClass = false;
  let end = -1;
  // scan javascript regex syntax without accepting a second expression
  for (let index = start + 1; index < source.length; index += 1) {
    const character = source[index];
    // consume the character protected by one backslash
    if (escaped) {
      escaped = false;
      continue;
    }
    // preserve the next regex character literally
    if (character === "\\") {
      escaped = true;
      continue;
    }
    // enter one character class
    if (character === "[") {
      inClass = true;
      continue;
    }
    // leave one character class
    if (character === "]" && inClass) {
      inClass = false;
      continue;
    }
    // stop at the first unescaped delimiter outside a class
    if (character === "/" && !inClass) {
      end = index + 1;
      break;
    }
  }
  assert.notEqual(end, -1, prefix);
  // include only literal regexp flags
  while (end < source.length && /[a-z]/i.test(source[end])) {
    end += 1;
  }
  const literal = source.slice(start, end);
  const regularExpression = vm.runInNewContext(literal, Object.create(null), {
    filename: "/pinned/tide-regex.js",
    timeout: 1_000
  });
  assert.equal(regularExpression instanceof RegExp, false);
  assert.equal(Object.prototype.toString.call(regularExpression), "[object RegExp]");
  return Object.freeze({ literal, regularExpression });
}

// compile the two scalar declarations directly from pinned application source
function extractedScalarFunctions(normalizeDeclaration, timeDeclaration) {
  const normalizeType = "(input: string | null | undefined): string =>";
  const timeType = [
    "(\n  timeText: string,",
    "  period: string",
    "): {",
    "  hour: number;",
    "  minute: number;",
    "} | null =>"
  ].join("\n");
  assert.equal(normalizeDeclaration.includes(normalizeType), true);
  assert.equal(timeDeclaration.includes(timeType), true);
  const normalizeJavaScript = normalizeDeclaration.replace(normalizeType, "(input) =>");
  const timeJavaScript = timeDeclaration.replace(timeType, "(timeText, period) =>");
  assert.equal(normalizeJavaScript.includes(":"), false);
  assert.equal(timeJavaScript.includes(": string"), false);
  const context = vm.createContext({ module: { exports: null } });
  vm.runInContext(
    `${normalizeJavaScript}\n${timeJavaScript}\nmodule.exports = { normalizeText, parseCancellationTime };`,
    context,
    { filename: "/pinned/tide-scalars.js", timeout: 1_000 }
  );
  assert.equal(typeof context.module.exports.normalizeText, "function");
  assert.equal(typeof context.module.exports.parseCancellationTime, "function");
  return context.module.exports;
}

// add reviewed ecmascript syntax and binary64 boundaries
function addDirectedNumbers() {
  const cases = [
    ["empty", ""],
    ["plus_only", "+"],
    ["minus_only", "-"],
    ["dot_only", "."],
    ["zero", "0"],
    ["negative_zero", "-0"],
    ["positive_zero", "+0"],
    ["zero_decimal", "0.0"],
    ["negative_zero_exponent", "-0e9999"],
    ["leading_decimal", ".5"],
    ["trailing_decimal", "5."],
    ["signed_leading_decimal", "-.5"],
    ["infinity", "Infinity"],
    ["positive_infinity", "+Infinity"],
    ["negative_infinity", "-Infinity"],
    ["nan_text", "NaN"],
    ["lower_infinity", "infinity"],
    ["lower_nan", "nan"],
    ["rust_inf", "inf"],
    ["rust_negative_inf", "-inf"],
    ["rust_underscore_decimal", "1_000"],
    ["rust_underscore_hex", "0xff_ff"],
    ["rust_type_suffix", "1f64"],
    ["rust_hex_float", "0x1.8p1"],
    ["rust_upper_exponent", "1D2"],
    ["hex_one", "0x1"],
    ["hex_upper", "0Xabcdef"],
    ["hex_missing_digits", "0x"],
    ["signed_hex", "+0x1"],
    ["negative_hex", "-0x1"],
    ["binary_one", "0b1"],
    ["binary_upper", "0B101010"],
    ["binary_invalid_digit", "0b102"],
    ["octal_one", "0o1"],
    ["octal_upper", "0O777"],
    ["octal_invalid_digit", "0o8"],
    ["legacy_octal_decimal", "077"],
    ["decimal_multiple_dots", "1.2.3"],
    ["decimal_missing_exponent", "1e"],
    ["decimal_missing_positive_exponent", "1e+"],
    ["decimal_missing_negative_exponent", "1e-"],
    ["decimal_double_sign", "--1"],
    ["decimal_embedded_space", "1 2"],
    ["decimal_comma", "1,000"],
    ["unicode_minus", "−1"],
    ["arabic_digits", "١٢٣"],
    ["fullwidth_digits", "１２３"],
    ["min_subnormal_short", "5e-324"],
    ["min_subnormal_exact", "4.9406564584124654e-324"],
    ["subnormal_half_below", "2.4703282292062326e-324"],
    ["subnormal_half", "2.4703282292062327e-324"],
    ["subnormal_half_above", "2.4703282292062328e-324"],
    ["largest_subnormal", "2.225073858507201e-308"],
    ["normal_boundary_low", "2.2250738585072011e-308"],
    ["normal_boundary_mid", "2.2250738585072012e-308"],
    ["normal_boundary_high", "2.2250738585072014e-308"],
    ["max_finite", "1.7976931348623157e308"],
    ["max_finite_round", "1.7976931348623158e308"],
    ["overflow", "1.7976931348623159e308"],
    ["positive_overflow", "1e309"],
    ["negative_overflow", "-1e309"],
    ["underflow", "1e-4000"],
    ["negative_underflow", "-1e-4000"],
    ["safe_integer", "9007199254740991"],
    ["unsafe_integer_even", "9007199254740992"],
    ["unsafe_integer_half_down", "9007199254740993"],
    ["unsafe_integer_half_up", "9007199254740995"],
    ["decimal_round_down", "1.00000000000000011102230246251565404236316680908203125"],
    ["decimal_round_up", "1.00000000000000011102230246251565404236316680908203126"],
    ["decimal_long_nines", `0.${"9".repeat(1_024)}`],
    ["decimal_long_zeros_one", `0.${"0".repeat(1_023)}1`],
    ["nul_suffix", "1\0"],
    ["bom_inside", "1\ufeff2"],
    ["line_comment_text", "1//2"],
    ["regex_text", "/1/"]
  ];
  // retain the reviewed cases in stable order
  for (const [name, input] of cases) {
    addNumber(name, input);
  }
}

// cover every ecmascript whitespace code point and rejected lookalikes
function addWhitespaceNumbers() {
  const spaces = [
    ["tab", "\u0009"],
    ["line_feed", "\u000a"],
    ["vertical_tab", "\u000b"],
    ["form_feed", "\u000c"],
    ["carriage_return", "\u000d"],
    ["space", "\u0020"],
    ["no_break_space", "\u00a0"],
    ["ogham_space", "\u1680"],
    ["en_quad", "\u2000"],
    ["em_quad", "\u2001"],
    ["en_space", "\u2002"],
    ["em_space", "\u2003"],
    ["three_per_em", "\u2004"],
    ["four_per_em", "\u2005"],
    ["six_per_em", "\u2006"],
    ["figure_space", "\u2007"],
    ["punctuation_space", "\u2008"],
    ["thin_space", "\u2009"],
    ["hair_space", "\u200a"],
    ["line_separator", "\u2028"],
    ["paragraph_separator", "\u2029"],
    ["narrow_no_break_space", "\u202f"],
    ["medium_math_space", "\u205f"],
    ["ideographic_space", "\u3000"],
    ["byte_order_mark", "\ufeff"]
  ];
  // check empty trimming and trimming around a signed decimal
  for (const [name, space] of spaces) {
    addNumber(`whitespace_only_${name}`, space);
    addNumber(`whitespace_wrap_${name}`, `${space}-12.5${space}`);
  }
  addNumber("whitespace_mixed", "\ufeff\t\r\n 123.25 \u2029\u3000");
  addNumber("not_whitespace_mongolian_vowel", "\u180e1\u180e");
  addNumber("not_whitespace_zero_width", "\u200b1\u200b");
  addNumber("not_whitespace_word_joiner", "\u20601\u2060");
}

// cover decimal exponent bands that cross range and notation edges
function addExponentNumbers() {
  const exponents = [
    -4000, -1075, -1074, -1073, -1024, -324, -323, -309, -308, -307, -23, -7, -6,
    -5, -1, 0, 1, 20, 21, 22, 307, 308, 309, 1023, 1024, 4000
  ];
  // emit positive and negative powers around each reviewed exponent
  for (const exponent of exponents) {
    addNumber(`power_positive_${exponent < 0 ? "m" : "p"}${Math.abs(exponent)}`, `1e${exponent}`);
    addNumber(`power_negative_${exponent < 0 ? "m" : "p"}${Math.abs(exponent)}`, `-1e${exponent}`);
    addNumber(
      `power_fraction_${exponent < 0 ? "m" : "p"}${Math.abs(exponent)}`,
      `9.9999999999999995e${exponent}`
    );
  }
}

// spell one nondecimal bigint using Number string grammar
function baseInput(value, base) {
  const prefixes = new Map([
    [2, "0b"],
    [8, "0o"],
    [16, "0x"]
  ]);
  assert.equal(prefixes.has(base), true);
  return `${prefixes.get(base)}${value.toString(base)}`;
}

// cover round, sticky, and overflow thresholds in every integer grammar
function addLargeIntegerNumbers() {
  const roundValues = [
    (1n << 53n) - 1n,
    1n << 53n,
    (1n << 53n) + 1n,
    (1n << 53n) + 2n,
    (1n << 53n) + 3n,
    (1n << 100n) + (1n << 47n),
    (1n << 100n) + (1n << 47n) + 1n,
    (1n << 100n) + (3n << 46n),
    (1n << 511n) + (1n << 458n),
    (1n << 511n) + (1n << 458n) + 1n
  ];
  // cross-check decimal, binary, octal, and hexadecimal rounding
  for (let index = 0; index < roundValues.length; index += 1) {
    const value = roundValues[index];
    addNumber(`large_decimal_${index}`, value.toString(10));
    // cover each supported integer prefix
    for (const base of [2, 8, 16]) {
      addNumber(`large_base_${base}_${index}`, baseInput(value, base));
    }
  }
  const infinityTie = (1n << 1024n) - (1n << 970n);
  const thresholds = [
    ["below", infinityTie - 1n],
    ["tie", infinityTie],
    ["above", infinityTie + 1n],
    ["power_1023", 1n << 1023n],
    ["power_1024", 1n << 1024n],
    ["all_1024_bits", (1n << 1024n) - 1n]
  ];
  // retain the exact finite-to-infinity integer threshold
  for (const [label, value] of thresholds) {
    addNumber(`threshold_decimal_${label}`, value.toString(10));
    // apply the same threshold to all prefixed grammars
    for (const base of [2, 8, 16]) {
      addNumber(`threshold_base_${base}_${label}`, baseInput(value, base));
    }
  }
}

// cover exact decimal halfway values with adjacent significands and signs
function addDecimalHalfwayNumbers() {
  const minimumSubnormalHalf = 5n ** 1075n;
  const minimumSubnormalCases = [
    ["below", minimumSubnormalHalf - 1n],
    ["exact", minimumSubnormalHalf],
    ["above", minimumSubnormalHalf + 1n]
  ];
  // cross the exact 2^-1075 tie under both signs
  for (const [label, significand] of minimumSubnormalCases) {
    addNumber(`exact_subnormal_half_positive_${label}`, `${significand}e-1075`);
    addNumber(`exact_subnormal_half_negative_${label}`, `-${significand}e-1075`);
  }
  const oneHalfwayCases = [
    ["below", "1.00000000000000011102230246251565404236316680908203124"],
    ["exact", "1.00000000000000011102230246251565404236316680908203125"],
    ["above", "1.00000000000000011102230246251565404236316680908203126"]
  ];
  // cross a distant-digit halfway tie near one under both signs
  for (const [label, input] of oneHalfwayCases) {
    addNumber(`exact_one_half_positive_${label}`, input);
    addNumber(`exact_one_half_negative_${label}`, `-${input}`);
  }
}

// create deterministic varied accepted and rejected spellings
function addRandomNumbers() {
  // generate the fixed-size corpus from one local seed
  for (let index = 0; index < RANDOM_CASES; index += 1) {
    const first = nextRandom();
    const second = nextRandom();
    const third = nextRandom();
    const mode = index % 8;
    let input;
    // select one stable grammar family
    if (mode === 0) {
      const sign = first & 1 ? "-" : "";
      input = `${sign}${second}.${String(third).padStart(10, "0")}e${(first % 801) - 400}`;
    } else if (mode === 1) {
      const value = (BigInt(first) << 64n) | (BigInt(second) << 32n) | BigInt(third);
      input = value.toString(10);
    } else if (mode === 2) {
      const value = (1n << BigInt(64 + (first % 961))) | (BigInt(second) << 32n) | BigInt(third);
      input = baseInput(value, 2);
    } else if (mode === 3) {
      const value = (1n << BigInt(64 + (first % 961))) | (BigInt(second) << 32n) | BigInt(third);
      input = baseInput(value, 8);
    } else if (mode === 4) {
      const value = (1n << BigInt(64 + (first % 961))) | (BigInt(second) << 32n) | BigInt(third);
      input = baseInput(value, 16);
    } else if (mode === 5) {
      input = `${first}.${second}_${third}`;
    } else if (mode === 6) {
      input = `\u00a0${first % 10}.${second}e-${third % 400}\ufeff`;
    } else {
      input = `${first.toString(16)}p${second % 1025}`;
    }
    addNumber(`varied_${String(index).padStart(4, "0")}`, input);
  }
}

// add punctuation, unicode, date, clock, href, and position inputs
function addDirectedTides() {
  const cases = [
    ["empty", "", false],
    ["ascii_space", "   ", false],
    ["mixed_whitespace", "\t  2026\n\r  1/2 \u00a0  9:05  ", false],
    ["unicode_spaces", "\u2003A\u2028B\u3000C\ufeff", false],
    ["nul_text", "A\0B", false],
    ["punctuation_ascii", "(2026), [1/2]; 9:05!", false],
    ["punctuation_unicode", "—2026— ‘1/2’ 9：05 ⚓", false],
    ["year_plain", "2026", false],
    ["year_words", "Tidal cancellations for 2026 season", false],
    ["year_first_of_two", "2026 then 2027", false],
    ["year_three_digits", "999", false],
    ["year_five_digits", "12026", false],
    ["year_letters_touch", "x2026x", false],
    ["year_underscore_touch", "_2026_", false],
    ["year_unicode_touch", "é2026é", false],
    ["year_zero", "0000", false],
    ["date_simple", "1/2", false],
    ["date_leading_zero", "01/02", false],
    ["date_invalid_calendar", "13/40", false],
    ["date_zero", "0/0", false],
    ["date_two_digit_zero", "00/00", false],
    ["date_first_of_two", "1/2 and 12/31", false],
    ["date_three_digit_month", "123/4", false],
    ["date_three_digit_day", "1/234", false],
    ["date_letters_touch", "a1/2b", false],
    ["date_unicode_digits", "١/٢", false],
    ["date_backslash", "1\\2", false],
    ["date_fullwidth_slash", "1／2", false],
    ["clock_one_digit_am", "1:02", false],
    ["clock_one_digit_pm", "1:02", true],
    ["clock_midnight_am", "12:00", false],
    ["clock_noon_pm", "12:00", true],
    ["clock_zero_am", "00:00", false],
    ["clock_zero_pm", "00:00", true],
    ["clock_thirteen_am", "13:59", false],
    ["clock_thirteen_pm", "13:59", true],
    ["clock_invalid_minute", "9:60", false],
    ["clock_two_digit_hour", "99:99", true],
    ["clock_three_digit_hour", "123:00", false],
    ["clock_one_digit_minute", "1:2", false],
    ["clock_seconds", "1:02:03", false],
    ["clock_internal_space", "1: 02", false],
    ["clock_outer_space", "  9:05\n", true],
    ["clock_unicode_colon", "9：05", false],
    ["href_query", "https://example.test/v?vessel_id=123", false],
    ["href_ampersand", "https://example.test/v?a=1&vessel_id=0042&b=2", false],
    ["href_uppercase", "https://example.test/v?VESSEL_ID=77", false],
    ["href_first_of_two", "https://example.test/v?vessel_id=12&vessel_id=34", false],
    ["href_fragment_ampersand", "https://example.test/v#x&vessel_id=55", false],
    ["href_missing_digits", "https://example.test/v?vessel_id=", false],
    ["href_negative", "https://example.test/v?vessel_id=-1", false],
    ["href_letters", "https://example.test/v?vessel_id=abc", false],
    ["href_wrong_separator", "https://example.test/v/vessel_id=88", false],
    ["href_encoded_key", "https://example.test/v?%76essel_id=99", false],
    ["position_zero", "0", false],
    ["position_negative_zero", "-0", false],
    ["position_decimal", "  12.5  ", false],
    ["position_infinity", "Infinity", false],
    ["position_nan", "NaN", false],
    ["position_invalid", "deck 2", false],
    ["position_binary", "0b101", false],
    ["position_subnormal", "2.4703282292062327e-324", false],
    ["combined_am", "2026 1/2 9:05 https://x.test/?vessel_id=42", false],
    ["combined_pm", "2026 1/2 9:05 https://x.test/?vessel_id=42", true]
  ];
  // retain the reviewed tide cases in stable order
  for (const [name, input, isPm] of cases) {
    addTide(name, input, isPm);
  }
  const spaces = ["\t", "\n", "\r", "\u000b", "\u000c", "\u00a0", "\u2003", "\u2028", "\u2029", "\u3000", "\ufeff"];
  // bind normalization and position parsing across whitespace forms
  for (let index = 0; index < spaces.length; index += 1) {
    addTide(`space_wrap_${String(index).padStart(2, "0")}`, `${spaces[index]}12.5${spaces[index]}`, false);
  }
}

// evaluate one tide input through source-bound scalar operations
function tideRow(fixture, operations) {
  const normalized = operations.normalizeText(fixture.input);
  const yearMatch = operations.yearRegex.exec(normalized);
  const year = Number(yearMatch?.[1]);
  const dateMatch = operations.dateRegex.exec(normalized);
  const monthDay = dateMatch ? `${Number(dateMatch[1])}:${Number(dateMatch[2])}` : "-";
  const time = operations.parseCancellationTime(fixture.input, fixture.isPm ? "pm" : "am");
  const hourMinute = time ? `${time.hour}:${time.minute}` : "-";
  const vesselMatch = operations.vesselRegex.exec(fixture.input);
  const vesselId = vesselMatch?.[1] ?? "-";
  const position = normalized ? binary64(Number(normalized)) : "-";
  return [
    "tide",
    fixture.name,
    utf8Hex(fixture.input),
    fixture.isPm ? "1" : "0",
    utf8Hex(normalized),
    year ? String(year) : "-",
    monthDay,
    hourMinute,
    vesselId,
    position
  ].join("\t");
}

// verify source pins and return the exact scalar operations
function sourceOperations() {
  const source = pinnedFile(SOURCE, SOURCE_HASH).toString("utf8");
  const normalizeDeclaration = declarationBetween(
    source,
    "const normalizeText =",
    "\n\n// parse vessel legend"
  );
  const vesselDeclaration = declarationBetween(
    source,
    "const parseVesselLegend =",
    "\n\n// parse sailing date"
  );
  const dateDeclaration = declarationBetween(
    source,
    "const parseCancellationDate =",
    "\n\n// parse sailing time"
  );
  const timeDeclaration = declarationBetween(
    source,
    "const parseCancellationTime =",
    "\n\n// parse cancellation cell"
  );
  const cellDeclaration = declarationBetween(
    source,
    "const parseCancellationCell =",
    "\n\nexport const parseTidalCancellations"
  );
  const parseDeclaration = declarationBetween(
    source,
    "export const parseTidalCancellations =",
    "\n\n// fetch tidal cancellations"
  );
  const bindings = [
    normalizeDeclaration,
    vesselDeclaration,
    dateDeclaration,
    timeDeclaration,
    cellDeclaration,
    parseDeclaration
  ].join("\n");
  assert.equal(createHash("sha256").update(bindings).digest("hex"), SOURCE_BINDING_HASH);
  const scalars = extractedScalarFunctions(normalizeDeclaration, timeDeclaration);
  const date = regexFromSource(dateDeclaration, "const match = dateText.match(");
  const vessel = regexFromSource(vesselDeclaration, "const vesselId = link.href.match(");
  const year = regexFromSource(
    parseDeclaration,
    'normalizeText(monthBox.querySelector("h4")?.textContent).match(\n          '
  );
  assert.equal(date.literal, "/\\b(\\d{1,2})\\/(\\d{1,2})\\b/");
  assert.equal(vessel.literal, "/[?&]vessel_id=(\\d+)/i");
  assert.equal(year.literal, "/\\b(\\d{4})\\b/");
  assert.equal(
    cellDeclaration.includes("? { vesselPosition: Number(vesselPositionText) }"),
    true
  );
  return Object.freeze({
    dateRegex: date.regularExpression,
    normalizeText: scalars.normalizeText,
    parseCancellationTime: scalars.parseCancellationTime,
    vesselRegex: vessel.regularExpression,
    yearRegex: year.regularExpression
  });
}

// build and validate one bounded deterministic transcript
function transcript() {
  assert.equal(process.execPath, NODE);
  assert.equal(process.version, NODE_VERSION);
  assert.deepEqual(process.argv, [NODE, "/fixture/oracle.cjs"]);
  pinnedFile(NODE, NODE_HASH);
  const operations = sourceOperations();
  addDirectedNumbers();
  addWhitespaceNumbers();
  addExponentNumbers();
  addLargeIntegerNumbers();
  addDecimalHalfwayNumbers();
  addRandomNumbers();
  addDirectedTides();
  const rows = [];
  // compute every Number expectation in the pinned node runtime
  for (const fixture of numberCases) {
    rows.push(["num", fixture.name, utf8Hex(fixture.input), binary64(Number(fixture.input))].join("\t"));
  }
  // compute every tide scalar expectation from extracted operations
  for (const fixture of tideCases) {
    rows.push(tideRow(fixture, operations));
  }
  // verify exact wire arity before emission
  for (const row of rows) {
    const fields = row.split("\t");
    assert.equal(fields.length, fields[0] === "num" ? 4 : 10, row);
  }
  const output = `${rows.join("\n")}\n`;
  assert.equal(Buffer.byteLength(output) <= MAX_TRANSCRIPT_BYTES, true);
  return output;
}

process.stdout.write(transcript());
