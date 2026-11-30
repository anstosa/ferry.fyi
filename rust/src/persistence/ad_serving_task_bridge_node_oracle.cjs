"use strict";

const assert = require("node:assert/strict");
const { execFileSync } = require("node:child_process");
const path = require("node:path");

const oracle = path.join(__dirname, "ad_exposure_issue_node_oracle.cjs");
const output = execFileSync(
  process.execPath,
  ["--unhandled-rejections=strict", oracle],
  { encoding: "utf8" }
);
const sourceMarker = "AD_EXPOSURE_SOURCE\t6\tfirst-rejection-and-survivors";
assert.equal(output.split(sourceMarker).length - 1, 1);
const sql = output
  .split("\n")
  .filter((line) => line.startsWith("AD_EXPOSURE_SQL\t"));
assert.equal(sql.length, 4);
process.stdout.write(`${sourceMarker}\n${sql.join("\n")}\n`);
console.log("AD_SERVING_TASK_BRIDGE_SOURCE\tfirst-rejection-survivors-insert");
