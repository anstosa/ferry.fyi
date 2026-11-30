"use strict";

const assert = require("node:assert/strict");
const { readFileSync } = require("node:fs");
const process = require("node:process");

// compare pinned Node Date.parse directly with the isolated Rust date adapter
function run() {
  const previousZone = process.env.TZ;
  const input = readFileSync("/fixture/http_date_cases.tsv", "utf8")
    .trimEnd()
    .split("\n");
  try {
    // local cases run under the listed synthetic zone, never an ambient host setting
    for (const line of input) {
      const [id, scope, raw, zone, minutes, extra] = line.split("\t");
      assert.equal(extra, undefined);
      assert.ok(minutes === "-" || /^-?\d+$/u.test(minutes));
      assert.ok(["UTC", "America/Los_Angeles"].includes(zone));
      process.env.TZ = zone;
      // test the exact UTC string emitted by the existing file sender
      if (scope === "emit") {
        const date = new Date(Number(raw));
        const output = Number.isNaN(date.getTime())
          ? "invalid"
          : date.toUTCString();
        process.stdout.write(`${id}\t${output}\n`);
        continue;
      }
      const markers = { ABSENT: undefined, EMPTY: "", SPACE: " \t\uFEFF" };
      const timestamp = Date.parse(
        Object.hasOwn(markers, raw) ? markers[raw] : raw
      );
      let projection;
      // known deferred cases verify what the reference does without asserting parity
      if (scope === "comparable") {
        projection = Number.isNaN(timestamp) ? "invalid" : String(timestamp);
      } else {
        assert.ok(["deferred-accepted", "deferred-invalid"].includes(scope));
        assert.equal(
          !Number.isNaN(timestamp),
          scope === "deferred-accepted",
          id
        );
        projection = "deferred";
      }
      process.stdout.write(`${id}\t${projection}\n`);
    }
  } finally {
    // preserve other already-loaded fixtures' process environment
    if (previousZone === undefined) {
      delete process.env.TZ;
    } else {
      process.env.TZ = previousZone;
    }
  }
}

module.exports = run;
