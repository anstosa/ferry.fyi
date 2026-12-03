"use strict";

// Regenerate the compact HTML entity trie from the exact installed entities package.

const assert = require("node:assert/strict");
const { Buffer } = require("node:buffer");
const { createHash } = require("node:crypto");
const fs = require("node:fs");
const path = require("node:path");
const process = require("node:process");

const PACKAGE_VERSION = "7.0.1";
const PACKAGE_HASH = "b33b5d3fd4a8e196d3245c10ebb8feb2e076fc8d392f99a1050377d6e2b8b641";
const SOURCE_HASH = "80b85ad02696af10d597c1353db7eb01fbbe4db5b922ac8693c29cbe18d53ac4";
const TREE_HASH = "c3200b73383ea3d1dea17594f714d6d6862ddd9a32c325c3d738ab52bee5cd2a";
const TREE_WORDS = 12_075;
const PACKAGE_ROOT = path.resolve(
  process.argv[2] ?? path.join(process.cwd(), "node_modules/htmlparser2/node_modules/entities")
);
const PACKAGE = path.join(PACKAGE_ROOT, "package.json");
const SOURCE = path.join(PACKAGE_ROOT, "dist/commonjs/generated/decode-data-html.js");

// hash one pinned local source without normalizing bytes
function sha256(bytes) {
  return createHash("sha256").update(bytes).digest("hex");
}

const packageBytes = fs.readFileSync(PACKAGE);
const sourceBytes = fs.readFileSync(SOURCE);
assert.equal(sha256(packageBytes), PACKAGE_HASH, "installed entities package metadata changed");
assert.equal(sha256(sourceBytes), SOURCE_HASH, "installed HTML decode data changed");
const metadata = JSON.parse(packageBytes.toString("utf8"));
assert.equal(metadata.version, PACKAGE_VERSION, "unexpected installed entities version");

// load only the generated local data after its bytes and package version are pinned
const { htmlDecodeTree } = require(SOURCE);
assert.equal(htmlDecodeTree.length, TREE_WORDS, "unexpected HTML decode tree length");
const treeBytes = Buffer.allocUnsafe(htmlDecodeTree.length * 2);
// serialize words explicitly so the tree hash is host-endian independent
for (let index = 0; index < htmlDecodeTree.length; index += 1) {
  treeBytes.writeUInt16LE(htmlDecodeTree[index], index * 2);
}
assert.equal(sha256(treeBytes), TREE_HASH, "unexpected HTML decode tree contents");

// emit the exact compact little-endian words consumed by the dependency-free rust decoder
process.stdout.write(treeBytes);
