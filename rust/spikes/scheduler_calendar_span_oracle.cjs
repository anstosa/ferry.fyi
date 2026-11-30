"use strict";

/* global __dirname, __filename, process */

const assert = require("node:assert/strict");
const { spawnSync } = require("node:child_process");
const { createHash } = require("node:crypto");
const dns = require("node:dns");
const fs = require("node:fs");
const http = require("node:http");
const https = require("node:https");
const net = require("node:net");
const path = require("node:path");

const NODE = "/home/ubuntu/n/bin/node";
const ROOT = path.resolve(__dirname, "../..");
const RECEIPT = path.join(
  ROOT,
  ".omx/performance/backend/rust-rewrite-20261113/p3/scheduler-calendar-utc-v1.json"
);
const RECEIPT_HASH =
  "70b5626a5c9061bbeb7e37d2e1f610ab366f4deaf573ba0426f643a98d8e8ad5";
const PROCESS_ZONES = ["UTC", "America/Los_Angeles"];
const SOURCE_HASHES = new Map([
  [
    "node_modules/node-schedule/index.js",
    "ab6418de3220df9659094a8207ab0b788aca8cc190f345beb6954bbaaa051288",
  ],
  [
    "node_modules/node-schedule/lib/Invocation.js",
    "db7a47b73958e67308b0be50992e8243f7c5bf322ac43cea34693e8fb9628253",
  ],
  [
    "node_modules/cron-parser/lib/date.js",
    "8f142c74d02f51cb896a2f5cb6e3bd9236a39dbe204c5123cda271f903a48c57",
  ],
  [
    "node_modules/luxon/build/node/luxon.js",
    "89f0e65bc957cb4574f66f8b4b76b855631d810e5249bf7f5fb98e1e30ace7ca",
  ],
]);
const TRANSITIONS = [
  Date.parse("2026-03-08T10:00:00.000Z"),
  Date.parse("2026-11-01T09:00:00.000Z"),
];

// reject accidental timers, listeners and provider transport
function denyEffects() {
  // count every attempted effect before failing it
  function deny() {
    throw new Error("unexpected calendar witness effect");
  }
  globalThis.fetch = deny;
  globalThis.setInterval = deny;
  globalThis.setTimeout = deny;
  dns.lookup = deny;
  net.Server.prototype.listen = deny;
  net.Socket.prototype.connect = deny;
  http.request = deny;
  http.get = deny;
  https.request = deny;
  https.get = deny;
}

// authenticate one exact input without retaining transformed source
function readReceipt() {
  const bytes = fs.readFileSync(RECEIPT);
  assert.equal(createHash("sha256").update(bytes).digest("hex"), RECEIPT_HASH);
  const receipt = JSON.parse(bytes);
  assert.equal(receipt.processZone, "UTC");
  assert.equal(receipt.rows.length, 21);
  assert.deepEqual(receipt.versions, {
    node: "v24.16.0",
    icu: "78.3",
    tzdata: "2026b",
    typescript: "6.0.3",
    nodeSchedule: "2.1.1",
    cronParser: "4.9.0",
    luxon: "3.7.2",
  });
  // ignore the old output vectors and retain only source-derived declarations
  return receipt.rows.map(({ label, owner, rule }, index) => ({
    id: `r${String(index).padStart(2, "0")}`,
    label,
    owner,
    rule,
  }));
}

// bind the direct recurrence implementation sources, not only package labels
function checkSourceHashes() {
  // verify each direct source before loading the scheduler package
  for (const [relative, expected] of SOURCE_HASHES) {
    const actual = createHash("sha256")
      .update(fs.readFileSync(path.join(ROOT, relative)))
      .digest("hex");
    assert.equal(actual, expected, relative);
  }
}

// refuse delimiters in opaque identity fields
function checkedText(value) {
  assert.equal(typeof value, "string");
  assert.doesNotMatch(value, /[\t\r\n]/);
  return value;
}

// encode only the current recurrence grammar
function ruleRow(row) {
  assert.match(row.id, /^r[0-9]{2}$/);
  checkedText(row.owner);
  checkedText(row.label);
  const keys = Object.keys(row.rule).sort();
  assert.equal(
    keys.every((key) => ["hour", "minute", "second", "tz"].includes(key)),
    true
  );
  const zone = row.rule.tz === undefined ? "process" : row.rule.tz;
  assert.equal(["process", "America/Los_Angeles"].includes(zone), true);
  const hour = row.rule.hour === undefined ? "*" : String(row.rule.hour);
  const minute =
    row.rule.minute === undefined
      ? "*"
      : Array.isArray(row.rule.minute)
        ? row.rule.minute.join(",")
        : String(row.rule.minute);
  const second = row.rule.second === undefined ? "0" : String(row.rule.second);
  assert.match(hour, /^(?:\*|[0-9]{1,2})$/);
  assert.match(minute, /^(?:\*|[0-9]{1,2}(?:,[0-9]{1,2})*)$/);
  assert.match(second, /^[0-9]{1,2}$/);
  return [
    "rule",
    row.id,
    zone === "process" ? "process" : "Pacific",
    hour,
    minute,
    second,
  ].join("\t");
}

// instantiate one rule without registering it with the scheduler
function recurrence(RecurrenceRule, source) {
  const rule = new RecurrenceRule();
  Object.assign(rule, source);
  assert.equal(rule.isValid(), true);
  return rule;
}

// collect strict-future results while keeping duplicate inputs consistent
function observeRule(RecurrenceRule, processZone, row) {
  const rule = recurrence(RecurrenceRule, row.rule);
  const observed = new Map();
  const outputZone = processZone === "UTC" ? "UTC" : "Pacific";
  // record one result for an exact input instant
  function observe(after) {
    const next = rule.nextInvocationDate(new Date(after));
    assert.equal(next instanceof Date, true);
    assert.equal(Number.isSafeInteger(next.getTime()), true);
    assert.equal(
      next.getTime() > after,
      true,
      `${processZone}:${row.id}:${after}`
    );
    const old = observed.get(after);
    // overlapping boundary sequences must agree exactly
    assert.equal(old === undefined || old === next.getTime(), true);
    observed.set(after, next.getTime());
    return next.getTime();
  }
  // span both offset changes with a bounded consecutive chain
  for (const transition of TRANSITIONS) {
    let after = transition - 300_001;
    // eight successors cross the boundary for current minute/second rules
    for (let step = 0; step < 8; step += 1) {
      after = observe(after);
    }
    let dailyAfter = transition - 129_600_001;
    // three successors put one daily occurrence on both sides of the transition
    for (let step = 0; step < 3; step += 1) {
      dailyAfter = observe(dailyAfter);
    }
    // prove strict behavior one millisecond before, exactly at and after the transition
    observe(transition - 1);
    observe(transition);
    observe(transition + 1);
  }
  return [...observed.entries()]
    .sort(([left], [right]) => left - right)
    .map(([after, next]) =>
      ["next", outputZone, row.id, after, next].join("\t")
    );
}

// run one process-local timezone against all exact rule declarations
function child(processZone) {
  denyEffects();
  assert.equal(process.execPath, NODE);
  assert.equal(process.version, "v24.16.0");
  assert.equal(process.versions.icu, "78.3");
  assert.equal(process.versions.tz, "2026b");
  assert.equal(process.env.TZ, processZone);
  assert.equal(Intl.DateTimeFormat().resolvedOptions().timeZone, processZone);
  assert.equal(require("node-schedule/package.json").version, "2.1.1");
  assert.equal(require("cron-parser/package.json").version, "4.9.0");
  assert.equal(require("luxon/package.json").version, "3.7.2");
  checkSourceHashes();
  const { RecurrenceRule } = require("node-schedule");
  const rows = readReceipt();
  const output = [];
  // keep source declaration order separate from chronological order within a rule
  for (const row of rows) {
    output.push(...observeRule(RecurrenceRule, processZone, row));
  }
  process.stdout.write(`${output.join("\n")}\n`);
}

// isolate package globals and process-local timezone in fresh child processes
function main() {
  const selected = process.argv[2];
  // emit only outcome rows from a selected child
  if (selected !== undefined) {
    assert.equal(PROCESS_ZONES.includes(selected), true);
    child(selected);
    return;
  }
  assert.equal(process.execPath, NODE);
  const rows = readReceipt();
  const output = [
    "schema\tferry-p3-scheduler-calendar-span-v1",
    ...rows.map(ruleRow),
  ];
  // run both effective process zones without inheriting credentials or runtime configuration
  for (const processZone of PROCESS_ZONES) {
    const result = spawnSync(NODE, [__filename, processZone], {
      cwd: ROOT,
      encoding: "utf8",
      env: {
        HOME: "/nonexistent",
        LC_ALL: "C",
        NODE_DISABLE_COMPILE_CACHE: "1",
        PATH: "/usr/bin:/bin",
        TZ: processZone,
      },
      maxBuffer: 1_048_576,
      timeout: 5_000,
    });
    assert.equal(result.status, 0, result.stderr);
    assert.equal(result.signal, null);
    assert.equal(result.stderr, "");
    output.push(result.stdout.trimEnd());
  }
  process.stdout.write(`${output.join("\n")}\n`);
}

main();
