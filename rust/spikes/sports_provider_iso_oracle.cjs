"use strict";

/* global Buffer, __filename, process */

const assert = require("node:assert/strict");
const { createHash } = require("node:crypto");
const fs = require("node:fs");
const path = require("node:path");
const vm = require("node:vm");

const ts = require("typescript");
const { DateTime, Settings } = require("luxon");

const NODE = "/witness/node";
const SOURCE = path.resolve("server/lib/demandEvents/updateMajorSportsEvents.ts");
const SOURCE_HASH = "c1c6b6f303ae730ca10fe6287a0943e1ba6ff900d6e0d171538798dbc6dc14c7";
const EXPRESSION_HASH = "c4be8099ac09d369b5580bd23df8e530e6b95e4b159211e29564ec06396822d9";
const GRAPH_COUNT = 3;
const GRAPH_HASH = "1c471a7bd40e155d782b9ae497406933a4cc68002ce1358accb03d2152175c8f";
const NORMAL_NOW = 1_781_524_800_000;
const WINTER_NOW = 1_768_478_400_000;
const SUMMER_NOW = 1_784_116_800_000;
const PINS = new Map([
  [path.resolve("node_modules/typescript/package.json"), "9332e97c30d3e53ed54910b89207ed657fb444066484df6e5b6965bf130865e9"],
  [path.resolve("node_modules/typescript/lib/typescript.js"), "569177652966bd528c319171c7dd22860dbf72bde116cbc4f644f1d02bb12e39"],
  [path.resolve("node_modules/luxon/package.json"), "bf8c55f4072d01467c1c0c49807722f79577680ac1ff7fa7c030a83716d3db4f"],
  [path.resolve("node_modules/luxon/build/node/luxon.js"), "89f0e65bc957cb4574f66f8b4b76b855631d810e5249bf7f5fb98e1e30ace7ca"]
]);

// retain every fixture as a literal known timestamp, never a computed expectation
function known(name, input, expected, now = NORMAL_NOW) {
  return Object.freeze({ expected, input, name, now });
}

const CASES = Object.freeze([
  known("utc_uppercase", "2026-01-02T03:04:05.678Z", 1_767_323_045_678),
  known("utc_lowercase", "2026-01-02t03:04:05.678z", 1_767_323_045_678),
  known("naive_seattle_winter", "2026-01-02T03:04:05.678", 1_767_351_845_678),
  known("naive_seattle_summer", "2026-07-02T03:04:05.678", 1_782_986_645_678, WINTER_NOW),
  known("explicit_positive_offset", "2026-01-02T03:04:05+05:30", 1_767_303_245_000),
  known("explicit_negative_zero_offset", "2026-01-02T03:04:05-00:30", 1_767_324_845_000),
  known("explicit_hour_offset", "2026-01-02T03:04:05-08", 1_767_351_845_000),
  known("unbounded_numeric_offset", "2026-01-02T03:04:05+99:99", 1_766_960_705_000),
  known("fraction_one_digit", "2026-01-02T03:04:05.1Z", 1_767_323_045_100),
  known("fraction_two_comma", "2026-01-02T03:04:05,12Z", 1_767_323_045_120),
  known("fraction_three_digits", "2026-01-02T03:04:05.123Z", 1_767_323_045_123),
  known("fraction_four_truncates", "2026-01-02T03:04:05.1239Z", 1_767_323_045_123),
  known("fraction_submillisecond_truncates", "2026-01-02T03:04:05.000999999Z", 1_767_323_045_000),
  known("fraction_thirty_rounds_out_of_range", "2026-01-02T03:04:05.999999999999999999999999999999Z", "invalid"),
  known("calendar_date_only", "2026-01-02", 1_767_340_800_000),
  known("calendar_year_month", "2026-02", 1_769_932_800_000),
  known("calendar_year_only", "2026", 1_767_254_400_000),
  known("calendar_basic", "20260102T030405.006Z", 1_767_323_045_006),
  known("week_extended", "2026-W01-5T03:04:05Z", 1_767_323_045_000),
  known("week_basic", "2026W015T030405Z", 1_767_323_045_000),
  known("week_53_crosses_calendar_year", "2020-W53-7T0720+0130", 1_609_653_000_000),
  known("week_zero_fields_use_current_day", "0000-W00", 1_781_506_800_000),
  known("week_zero_explicit_zero_weekday", "0000-W00-0", 1_781_506_800_000),
  known("week_zero_with_real_weekday_rejected", "0000-W00-1", "invalid"),
  known("week_out_of_range", "2026-W54-1", "invalid"),
  known("ordinal_extended", "2026-032T03:04:05Z", 1_769_915_045_000),
  known("ordinal_basic", "2026032T030405Z", 1_769_915_045_000),
  known("ordinal_leap_year_end", "2024-366T00:00Z", 1_735_603_200_000),
  known("ordinal_out_of_range", "2026-366", "invalid"),
  known("time_only_naive", "03:04:05", 1_781_517_845_000),
  known("time_only_utc", "03:04:05Z", 1_781_492_645_000),
  known("time_only_offset", "03:04:05+05:30", 1_781_472_845_000),
  known("time_only_named_utc", "03:04:05[UTC]", 1_781_492_645_000),
  known("time_only_leading_t_rejected", "T03:04:05", "invalid"),
  known("time_only_midnight_24", "24:00:00", 1_781_593_200_000),
  known("calendar_midnight_24", "2026-01-02T24:00:00Z", 1_767_398_400_000),
  known("calendar_midnight_24_with_second", "2026-01-02T24:00:01Z", "invalid"),
  known("hour_only", "2026-01-02T03Z", 1_767_322_800_000),
  known("minute_only", "2026-01-02T03:04Z", 1_767_323_040_000),
  known("mixed_basic_and_extended_fields", "2026-0102T03:0405z", 1_767_323_045_000),
  known("expanded_positive_year", "+002024-01-02T03:04:05Z", 1_704_164_645_000),
  known("named_new_york", "2026-01-02T03:04:05[America/New_York]", 1_767_341_045_000),
  known("numeric_offset_with_new_york", "2026-11-01T01:30:00-04:00[America/New_York]", 1_793_511_000_000),
  known("conflicting_offset_new_york", "2026-01-02T03:04:05+03:00[America/New_York]", 1_767_341_045_000),
  known("named_kiritimati_skipped_day", "1994-12-31T12:00:00[Pacific/Kiritimati]", 788_911_200_000),
  known("named_utc", "2026-01-02T03:04:05[UTC]", 1_767_323_045_000),
  known("named_zone_unsupported", "2026-01-02T03:04:05[Mars/Olympus]", "invalid"),
  known("seattle_dst_gap_moves_forward", "2026-03-08T02:30:00", 1_772_965_800_000, WINTER_NOW),
  known("seattle_fold_winter_guess", "2026-11-01T01:30:00", 1_793_525_400_000, WINTER_NOW),
  known("seattle_fold_summer_guess", "2026-11-01T01:30:00", 1_793_521_800_000, SUMMER_NOW),
  known("invalid_month", "2026-13-01T00:00:00Z", "invalid"),
  known("invalid_nonleap_day", "2026-02-29T00:00:00Z", "invalid"),
  known("leap_second_rejected", "2026-01-02T03:04:60Z", "invalid"),
  known("trailing_line_feed_rejected", "2026-01-02T03:04:05Z\n", "invalid"),
  known("leading_space_rejected", " 2026-01-02T03:04:05Z", "invalid"),
  known("empty_rejected", "", "invalid")
]);

// read one pinned file before it can affect the reference
function pinned(file, expected) {
  const bytes = fs.readFileSync(file);
  assert.equal(createHash("sha256").update(bytes).digest("hex"), expected, file);
  return bytes;
}

const sourceBytes = pinned(SOURCE, SOURCE_HASH);
const sourceText = sourceBytes.toString("utf8");
const sourceFile = ts.createSourceFile(SOURCE, sourceText, ts.ScriptTarget.Latest, true);

// find one exact top-level variable declaration
function topLevelVariable(name) {
  const matches = sourceFile.statements.filter((statement) =>
    ts.isVariableStatement(statement) &&
    statement.declarationList.declarations.some(
      (declaration) => ts.isIdentifier(declaration.name) && declaration.name.text === name
    )
  );
  assert.equal(matches.length, 1, `expected one declaration for ${name}`);
  return matches[0];
}

// find one function's only DateTime.fromISO expression
function isoCall(functionName) {
  const statement = topLevelVariable(functionName);
  const matches = [];
  // walk only this function so unrelated parsing cannot enter the witness
  function visit(node) {
    if (
      ts.isCallExpression(node) &&
      ts.isPropertyAccessExpression(node.expression) &&
      ts.isIdentifier(node.expression.expression) &&
      node.expression.expression.text === "DateTime" &&
      node.expression.name.text === "fromISO"
    ) {
      matches.push(node);
    }
    ts.forEachChild(node, visit);
  }
  visit(statement);
  assert.equal(matches.length, 1, `expected one fromISO in ${functionName}`);
  return sourceText.slice(matches[0].pos, matches[0].end).trim();
}

// bind both exact application expressions to synthetic provider records
function evaluator() {
  const zone = sourceText.slice(
    topLevelVariable("SEATTLE_ZONE").pos,
    topLevelVariable("SEATTLE_ZONE").end
  ).trim();
  const mlb = isoCall("getMarinersEvents");
  const espn = isoCall("getEspnEvents");
  const extracted = `${zone}\n${mlb}\n${espn}`;
  assert.equal(createHash("sha256").update(extracted).digest("hex"), EXPRESSION_HASH);
  return (input) => {
    const context = vm.createContext({
      DateTime,
      event: Object.freeze({ date: input }),
      game: Object.freeze({ gameDate: input }),
      module: { exports: null }
    });
    const code = `${zone}\nmodule.exports = [${mlb}, ${espn}];`;
    vm.runInContext(code, context, {
      filename: "/pinned/sports-provider-iso.js",
      timeout: 1_000
    });
    return context.module.exports;
  };
}

// encode arbitrary source text without tab or newline ambiguity
function hex(input) {
  return Buffer.from(input, "utf8").toString("hex");
}

// emit one exact parser outcome from both provider expressions
function runCase(evaluate, fixture) {
  Settings.resetCaches();
  Settings.now = () => fixture.now;
  const results = evaluate(fixture.input);
  assert.equal(results.length, 2);
  // both application sites intentionally share one parser contract
  for (const result of results) {
    const actual = result.isValid ? result.toMillis() : "invalid";
    assert.equal(actual, fixture.expected, fixture.name);
  }
  process.stdout.write(
    ["iso", fixture.name, fixture.now, hex(fixture.input), fixture.expected].join("\t") + "\n"
  );
}

// pin every installed javascript dependency loaded by the oracle
function dependencyGraph() {
  const nodeModules = `${path.resolve("node_modules")}${path.sep}`;
  const oracle = path.resolve(__filename);
  const rows = [];
  // admit only this oracle and installed dependency modules
  for (const file of Object.keys(require.cache)) {
    const absolute = path.resolve(file);
    if (absolute === oracle) {
      continue;
    }
    assert.equal(absolute.startsWith(nodeModules), true, `unexpected module ${absolute}`);
    const relative = path.relative(nodeModules, absolute).split(path.sep).join("/");
    const hash = createHash("sha256").update(fs.readFileSync(absolute)).digest("hex");
    rows.push(`${relative}\0${hash}\n`);
  }
  rows.sort();
  return {
    count: rows.length,
    hash: createHash("sha256").update(rows.join("")).digest("hex")
  };
}

// verify all source identities before emitting the fixed case matrix
function main() {
  assert.equal(process.version, "v24.16.0");
  assert.equal(process.execPath, NODE);
  assert.equal(ts.version, "6.0.3");
  assert.equal(require("luxon/package.json").version, "3.7.2");
  for (const [file, hash] of PINS) {
    pinned(file, hash);
  }
  const evaluate = evaluator();
  const priorNow = Settings.now;
  try {
    // isolate the current-time offset guess for each declared fixture
    for (const fixture of CASES) {
      runCase(evaluate, fixture);
    }
  } finally {
    Settings.now = priorNow;
    Settings.resetCaches();
  }
  const graph = dependencyGraph();
  assert.equal(graph.count, GRAPH_COUNT, JSON.stringify(graph));
  assert.equal(graph.hash, GRAPH_HASH, JSON.stringify(graph));
}

// surface a deterministic fixture failure without a partial success status
function fail(error) {
  process.stderr.write(`${error.stack}\n`);
  process.exitCode = 1;
}

try {
  main();
} catch (error) {
  fail(error);
}
