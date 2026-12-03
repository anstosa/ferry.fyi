import assert from "node:assert/strict";
import { Buffer } from "node:buffer";
import { createHash } from "node:crypto";
import {
  createReadStream,
  readFileSync,
  realpathSync,
  statSync,
} from "node:fs";
import path from "node:path";
import process from "node:process";
import { fileURLToPath, pathToFileURL, URL } from "node:url";

import {
  buildCaseBoundInventory,
  migrateCaseReviews,
} from "./node_case_inventory.mjs";

const root = fileURLToPath(new URL("../../", import.meta.url));
const generator = "scripts/inventory-backend-operations.mjs";
const golden = "tests/fixtures/backend-operations/inventory.json";
const coverage = "docs/backend-inventory/operation-coverage.json";
const review = "rust/tools/node-parity-cases.json";
const pins = {
  [generator]:
    "73e46b7d156c9915ccc8a0057a76b255511b17734dce2d5af63a27a6c1e146df",
  [golden]: "25fdde356d4bb315767f39a6e6fd100bb629590f4bce233b49f11f0649cae272",
  [coverage]:
    "44f22af3e0f2039e30dd3b51b1e93f2037a7dc391bcae885e206db96db4618a6",
  [review]: "25be8c780bfde31cdac75a0ac22832e66b03d7346406cf00801b5f624a421f81",
};
const toolEntries = {
  typescript: "node_modules/typescript/lib/typescript.js",
  prettier: "node_modules/prettier/index.mjs",
};
const nodePin =
  "b2959781cc5a74c357ffa02367efa8a0330cbb1c9cb347732fdfaaaca381cbcd";

// bind each exact input and output byte stream
const digest = (raw) => createHash("sha256").update(raw).digest("hex");

// cap reads without following any indirect project paths
function read(relative, maxBytes) {
  const target = path.join(root, relative);
  assert.equal(realpathSync(target), target);
  const before = statSync(target);
  assert.ok(before.isFile() && before.size <= maxBytes, relative);
  const raw = readFileSync(target);
  const after = statSync(target);
  assert.equal(raw.length, before.size, relative);
  assert.deepEqual(
    [before.dev, before.ino, before.size, before.mtimeMs, before.ctimeMs],
    [after.dev, after.ino, after.size, after.mtimeMs, after.ctimeMs],
    relative
  );
  return raw;
}

// read only the vetted literal test paths supplied by the auditor
const readTests = (file) => read(file, 262_144);

// hash the executable and tool entry files without copying them
async function profileFile(target, limit) {
  assert.equal(realpathSync(target), target);
  const before = statSync(target);
  assert.ok(before.isFile() && before.size <= limit);
  const hash = createHash("sha256");
  let observed = 0;
  // read one extra byte to detect growth beyond the initial size
  for await (const chunk of createReadStream(target, {
    end: before.size,
    highWaterMark: 1_048_576,
  })) {
    observed += chunk.length;
    hash.update(chunk);
  }
  assert.equal(observed, before.size);
  assert.equal(realpathSync(target), target);
  const after = statSync(target);
  assert.deepEqual(
    [before.dev, before.ino, before.size, before.mtimeMs, before.ctimeMs],
    [after.dev, after.ino, after.size, after.mtimeMs, after.ctimeMs]
  );
  return { bytes: observed, sha256: hash.digest("hex") };
}

// bind exact transformer sources and the observed development tool entries
async function provenance() {
  const transformers = {};
  // fingerprint the entire local transformation, not just the prior data
  for (const name of [
    "audit_node_cases.mjs",
    "node_case_inventory.mjs",
    "preview_node_case_inventory.mjs",
  ]) {
    const relative = `rust/tools/${name}`;
    transformers[relative] = digest(read(relative, 262_144));
  }
  const node = await profileFile(process.execPath, 134_217_728);
  assert.equal(process.version, "v24.16.0");
  assert.equal(node.sha256, nodePin);
  const tools = {};
  // verify package resolution and capture only each loaded entry and manifest
  for (const [name, relative] of Object.entries(toolEntries)) {
    const entry = path.join(root, relative);
    assert.equal(import.meta.resolve(name), pathToFileURL(entry).href);
    const metadata = read(`node_modules/${name}/package.json`, 65_536);
    tools[name] = {
      version: JSON.parse(metadata.toString("utf8")).version,
      packageJsonSha256: digest(metadata),
      entry: await profileFile(entry, 16_777_216),
    };
  }
  return {
    transformers,
    node: { version: process.version, ...node },
    tools,
    fullInstalledToolchainVerified: false,
  };
}

// require one exact static generator fragment before projecting its exports
function replaceOnce(source, before, after) {
  const pieces = source.split(before);
  assert.equal(pieces.length, 2, before);
  return pieces.join(after);
}

// expose the predecessor's existing renderers without editing its checkout
async function loadRenderer(source) {
  // resolve the two already installed development tools
  for (const name of ["prettier", "typescript"]) {
    source = replaceOnce(
      source,
      `from "${name}";`,
      `from ${JSON.stringify(import.meta.resolve(name))};`
    );
  }
  source = replaceOnce(
    source,
    "        operationCoverageReceipt: inventory.operationCoverageReceipt,",
    "        operationCoverageReceipt: inventory.operationCoverageReceipt,\n        nodeCaseReviewReceipt: inventory.nodeCaseReviewReceipt,"
  );
  return import(
    `data:text/javascript;base64,${Buffer.from(
      `${source}\nexport { renderTypeScript, renderDocumentation };\n`
    ).toString("base64")}`
  );
}

// preserve every policy fact and row field other than reviewed test evidence
function verifyEvidenceOnly(base, next, unsignedHash) {
  // compare operation facts by key rather than count alone
  for (const [id, row] of Object.entries(base.operationCoverage.operations)) {
    const oldFacts = { ...row };
    delete oldFacts.currentTsTests;
    const { currentNodeCases: cases, ...newFacts } =
      next.operationCoverage.operations[id];
    assert.deepEqual(newFacts, oldFacts, id);
    assert.ok(cases.length, id);
  }
  const mutable = new Set([
    "formatVersion",
    "manifestVersion",
    "nodeCaseReviewReceipt",
    "operationCoverage",
    "operationCoverageReceipt",
    "semanticHash",
  ]);
  assert.deepEqual(
    Object.keys(next).sort(),
    [...Object.keys(base), "nodeCaseReviewReceipt"].sort()
  );
  // keep unregenerated route/effect/scheduler facts byte-equivalent
  for (const key of Object.keys(base)) {
    if (!mutable.has(key)) assert.deepEqual(next[key], base[key], key);
  }
  assert.deepEqual(
    Object.keys(next.operationCoverage.operations).sort(),
    Object.keys(base.operationCoverage.operations).sort()
  );
  const { manifestVersion, operationCoverage, semanticHash, ...semantic } =
    next;
  assert.equal(semanticHash, unsignedHash(semantic));
  assert.equal(manifestVersion, `p2-${semanticHash}`);
  assert.equal(operationCoverage.manifestVersion, manifestVersion);
  assert.equal(
    operationCoverage.coverageHash,
    unsignedHash(operationCoverage.operations)
  );
  assert.equal(
    next.operationCoverageReceipt.sha256,
    operationCoverage.coverageHash
  );
}

// generate candidate hashes only with an enforced read-only permission set
async function preview() {
  assert.equal(process.argv.length, 2);
  assert.equal(process.permission?.has("fs.write", root), false);
  assert.equal(process.permission.has("child"), false);
  const profile = await provenance();
  const bytes = new Map();
  // consume only exact pins from the adopted static checkout
  for (const [file, hash] of Object.entries(pins)) {
    const input = read(file, 4_194_304);
    assert.equal(digest(input), hash, file);
    bytes.set(file, input);
  }
  const renderer = await loadRenderer(bytes.get(generator).toString("utf8"));
  const {
    buildInventory,
    hashCanonical,
    renderDocumentation,
    renderTypeScript,
  } = renderer;
  const base = buildInventory(root);
  assert.equal(digest(`${JSON.stringify(base, null, 2)}\n`), pins[golden]);
  assert.equal(
    digest(`${JSON.stringify(base.operationCoverage, null, 2)}\n`),
    pins[coverage]
  );
  const portable = migrateCaseReviews(
    base,
    JSON.parse(bytes.get(review).toString("utf8")),
    readTests,
    hashCanonical
  );
  const candidate = buildCaseBoundInventory(
    base,
    portable,
    readTests,
    hashCanonical
  );
  verifyEvidenceOnly(base, candidate, hashCanonical);
  const rows = Object.values(candidate.operationCoverage.operations);
  const render = {
    "shared/contracts/backendOperations.ts": await renderTypeScript(candidate),
    [golden]: `${JSON.stringify(candidate, null, 2)}\n`,
    [coverage]: `${JSON.stringify(candidate.operationCoverage, null, 2)}\n`,
    "docs/backend-inventory/operations.md":
      renderDocumentation(candidate) +
      "\nEach `currentNodeCases` entry binds a reviewed literal Vitest title and exact source hash, not a test execution or a parity result.\n",
    "portable-review-input": `${JSON.stringify(portable, null, 2)}\n`,
  };
  const outputs = Object.fromEntries(
    Object.entries(render).map(
      // persist identities rather than copies of the candidate checkout
      ([file, raw]) => [
        file,
        { bytes: Buffer.byteLength(raw), sha256: digest(raw) },
      ]
    )
  );
  const receipt = {
    schema: "ferry-fyi-node-case-inventory-preview-v2",
    inputs: pins,
    provenance: profile,
    supersedes: base.manifestVersion,
    candidateManifestVersion: candidate.manifestVersion,
    operationProjectionSha256: portable.operationProjectionSha256,
    candidateCoverageHash: candidate.operationCoverage.coverageHash,
    operations: rows.length,
    references: rows.reduce((sum, row) => sum + row.currentNodeCases.length, 0),
    changedOperationFacts: 0,
    outputs,
    authority: false,
  };
  process.stdout.write(`${JSON.stringify(receipt, null, 2)}\n`);
}

// run the detached preview without a write mode
if (pathToFileURL(process.argv[1] ?? "").href === import.meta.url) {
  await preview();
}
