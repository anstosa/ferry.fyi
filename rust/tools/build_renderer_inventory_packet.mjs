import assert from "node:assert/strict";
import { Buffer } from "node:buffer";
import { execFileSync } from "node:child_process";
import { createHash } from "node:crypto";
import fs from "node:fs";
import process from "node:process";
import { fileURLToPath, pathToFileURL } from "node:url";

const canonical = "/canonical";
const trial = "/trial";
const evidence = ".omx/performance/backend/rust-rewrite-20261113/p2";
const preview = "rust/tools/preview_renderer_inventory_reconciliation.mjs";
const adoption = `${evidence}/operations-v5-canonical-adoption-v1.json`;
const review = `${evidence}/operations-v5-renderer-reconciliation-preview-v1.json`;
const pins = {
  [preview]: "3244a80be56975a6f056d5d79366e36f93cca5c60d2e8799dab07350061ce8df",
  [adoption]:
    "c4b2d657c256caf01d953c8a0e8649ca5e24693280786e1d5f83cd66599feb09",
  [review]: "d3dda8357ef70a0c767b906e0b9d3efa63e0d59b5e702bb2e973975fb265ea90",
};
const effectLedger = "server/contracts/backendEffects.ts";
const operationLedger = "shared/contracts/backendOperations.ts";
const caseReview = "tests/fixtures/backend-operations/node-case-reviews.json";
const sourceReview =
  "tests/fixtures/backend-effects/reviewed-source-hashes.json";
const operationInventory = "tests/fixtures/backend-operations/inventory.json";
const effectInventory = "docs/backend-inventory/effects.json";
const sharedInventory = "docs/backend-inventory/shared-contract-inventory.json";
const changed = [
  effectLedger,
  operationLedger,
  caseReview,
  sourceReview,
  operationInventory,
  effectInventory,
  sharedInventory,
  "docs/backend-inventory/operation-coverage.json",
  "docs/backend-inventory/operations.md",
  "docs/backend-inventory/persistence-effects.md",
  "docs/backend-inventory/shared-contracts.md",
].sort();
const inputs = [
  "server",
  "shared",
  "client",
  "tests",
  "scripts",
  "docs",
  "tsconfig.json",
  "package.json",
  ".omx/plans/rust-backend/adr.md",
];

// fingerprint bytes and mode without accepting a linked path
function fingerprint(root, relative) {
  const name = `${root}/${relative}`;
  assert.equal(fs.realpathSync(name), name);
  const stat = fs.lstatSync(name);
  assert.ok(stat.isFile() && stat.size <= 8_388_608, relative);
  return {
    sha256: createHash("sha256").update(fs.readFileSync(name)).digest("hex"),
    mode: (stat.mode & 0o7777).toString(8).padStart(4, "0"),
    size: stat.size,
  };
}

// replace one pinned source marker or fail before staging
function replaceOnce(source, marker, replacement) {
  assert.equal(source.split(marker).length, 2, marker);
  return source.replace(marker, () => replacement);
}

// use the reviewed preview guards and expose its exact draft rows
async function loadRecipe(proposed) {
  let source = fs.readFileSync(`${trial}/${preview}`, "utf8");
  source = replaceOnce(
    source,
    'realpathSync(fileURLToPath(new URL("../../", import.meta.url)))',
    JSON.stringify(trial)
  );
  // resolve bare dependencies before moving the module into memory
  for (const name of ["typescript", "prettier"]) {
    source = replaceOnce(
      source,
      `import.meta.resolve(${JSON.stringify(name)})`,
      JSON.stringify(import.meta.resolve(name))
    );
  }
  // bind both imports to the same snapshot used by the generators
  for (const file of [
    "backend-operation-case-evidence.mjs",
    "inventory-shared-types.mjs",
  ]) {
    source = replaceOnce(
      source,
      JSON.stringify(`../../scripts/${file}`),
      JSON.stringify(pathToFileURL(`${trial}/scripts/${file}`).href)
    );
  }
  source = replaceOnce(
    source,
    "shared.runSharedInventory()",
    "shared.runSharedInventory({ repositoryRoot: root })"
  );
  source = replaceOnce(
    source,
    "  process.stdout.write(\n",
    "  return [draft, sharedCandidate.inventory, (\n"
  );
  source = replaceOnce(
    source,
    "  );\n}\n\nawait preview();\n",
    "  )];\n}\n\nexport const recipe = await preview();\n"
  );
  // strip the in-memory source URL from failure stacks
  const {
    recipe: [draft, sharedPreview, summary],
  } = await import(
    `data:text/javascript;base64,${Buffer.from(source).toString("base64")}`
  ).catch((error) => {
    const trace = String(error?.stack ?? error).replace(
      /data:text\/javascript;base64,[A-Za-z\d+/=]+/gu,
      "<pinned-inventory-module>"
    );
    throw new Error(`Pinned inventory preview failed:\n${trace}`);
  });
  assert.deepEqual(JSON.parse(summary), proposed);
  return { draft, sharedPreview };
}

// parse inventory input without importing the application
function readJson(root, relative) {
  return JSON.parse(fs.readFileSync(`${root}/${relative}`, "utf8"));
}

// retain the fixture serialization used by the existing generators
function writeJson(relative, value) {
  fs.writeFileSync(
    `${trial}/${relative}`,
    `${JSON.stringify(value, null, 2)}\n`
  );
}

// verify the canonical adoption modes and digests
function adoptedFiles() {
  const receipt = readJson(canonical, adoption);
  assert.equal(receipt.execution_authorized, false);
  assert.equal(receipt.p2_complete, false);
  const snapshot = Object.fromEntries(
    Object.entries(receipt.canonical_files).map(([name, sha256]) => {
      const value = fingerprint(canonical, name);
      assert.equal(value.sha256, sha256, name);
      assert.equal(value.mode, receipt.canonical_modes[name], name);
      return [name, value];
    })
  );
  assert.equal(Object.keys(snapshot).length, 23);
  return snapshot;
}

// copy the bounded static input tree and prohibit aliases or special files
function stage(relative) {
  const source = `${canonical}/${relative}`;
  const target = `${trial}/${relative}`;
  const stat = fs.lstatSync(source);
  // traverse only ordinary directories
  if (stat.isDirectory()) {
    fs.mkdirSync(target, { recursive: true });
    // stage each file under the same repository-relative name
    for (const entry of fs.readdirSync(source)) stage(`${relative}/${entry}`);
    return;
  }
  assert.ok(stat.isFile() && stat.size <= 16_777_216, relative);
  fs.mkdirSync(`${trial}/${relative.slice(0, relative.lastIndexOf("/") + 1)}`, {
    recursive: true,
  });
  fs.copyFileSync(source, target, fs.constants.COPYFILE_EXCL);
  fs.chmodSync(target, stat.mode & 0o777);
}

// execute repository generators only with the writable scratch cwd
function generate(script, ...args) {
  return execFileSync(process.execPath, [`scripts/${script}.mjs`, ...args], {
    cwd: trial,
    encoding: "utf8",
    maxBuffer: 65_536,
  });
}

// reject direct execution outside the bounded namespace and mounts
function assertSandbox() {
  assert.equal(process.argv.length, 2);
  assert.equal(process.cwd(), trial);
  assert.equal(
    fileURLToPath(import.meta.url),
    `${canonical}/rust/tools/build_renderer_inventory_packet.mjs`
  );
  assert.equal(process.version, "v24.16.0");
  assert.deepEqual(fs.readdirSync(trial), []);
  const mounts = fs.readFileSync("/proc/self/mountinfo", "utf8").split("\n");
  assert.ok(
    mounts.some(
      (line) => line.includes(" /trial rw,") && line.includes(" - tmpfs ")
    )
  );
  const canonMounts = mounts.filter((line) =>
    line.split(" ")[4]?.startsWith(`${canonical}/`)
  );
  assert.ok(canonMounts.length >= inputs.length);
  assert.ok(
    canonMounts.every((line) => line.split(" ")[5].split(",").includes("ro"))
  );
  const status = fs.readFileSync("/proc/self/status", "utf8");
  assert.match(status, /^CapEff:\s+0000000000000000$/m);
  assert.match(status, /^NoNewPrivs:\s+1$/m);
  // verify both namespace identities differ from the calling environment
  for (const [namespace, key] of [
    ["net", "HOST_NET"],
    ["pid", "HOST_PID"],
  ]) {
    const stat = fs.statSync(`/proc/self/ns/${namespace}`);
    assert.match(process.env[key] ?? "", /^\d+:\d+$/);
    assert.notEqual(`${stat.dev}:${stat.ino}`, process.env[key]);
  }
}

// preserve the old effect rows and map only the reviewed additions
function verifyEffectDelta(old, proposed) {
  const next = readJson(trial, effectInventory);
  const newIds = new Set(proposed.proposedEffects.map(({ id }) => id));
  assert.deepEqual(
    next.effects.filter(({ id }) => !newIds.has(id)),
    old.effects
  );
  assert.deepEqual(
    next.effects
      .filter(({ id }) => newIds.has(id))
      .map(({ id, slice, target, operationIds }) => {
        assert.deepEqual(operationIds, []);
        return { id, slice, target };
      })
      .sort((a, b) => a.id.localeCompare(b.id)),
    [...proposed.proposedEffects].sort((a, b) => a.id.localeCompare(b.id))
  );
  // compare the whole previous site projection, not just its count
  const siteKey = ({ path, symbol, kind }) => `${path}#${symbol}#${kind}`;
  const newBindings = new Set(proposed.effectBindings);
  assert.deepEqual(
    next.scan.classifiedSites.filter((site) => !newBindings.has(siteKey(site))),
    old.scan.classifiedSites
  );
  assert.deepEqual(
    next.scan.classifiedSites
      .filter((site) => newBindings.has(siteKey(site)))
      .map((site) => {
        assert.equal(site.effectIds.length, 1);
        assert.ok(newIds.has(site.effectIds[0]));
        return siteKey(site);
      })
      .sort(),
    [...newBindings].sort()
  );
  assert.deepEqual(next.exclusions, old.exclusions);
  assert.deepEqual(next.operationJoin, {
    ...old.operationJoin,
    manifestVersion: proposed.candidate,
  });
}

// allow no shared-inventory drift outside the regenerated operation contract
function verifySharedDelta(previewInventory) {
  const next = readJson(trial, sharedInventory);
  // compare the unaffected source graph and all non-operation bindings
  const compare = ({ bindings, sourceFiles, ...unchanged }) => {
    delete unchanged.contentHash;
    return {
      ...unchanged,
      bindings: bindings.filter(
        ({ id }) => !id.startsWith(`${operationLedger}#`)
      ),
      sourceFiles: sourceFiles.filter(({ id }) => id !== operationLedger),
    };
  };
  assert.deepEqual(compare(next), compare(previewInventory));
  const source = next.sourceFiles.find(({ id }) => id === operationLedger);
  const previous = previewInventory.sourceFiles.find(
    ({ id }) => id === operationLedger
  );
  assert.equal(source.contentHash, fingerprint(trial, operationLedger).sha256);
  assert.deepEqual(source.exportedBindingIds, previous.exportedBindingIds);
  assert.deepEqual(source.review, previous.review);
  return next.contentHash;
}

assertSandbox();
const before = adoptedFiles();
// copy all data before checking any candidate inputs, then keep them private
for (const input of [...inputs, ...Object.keys(pins)]) stage(input);
fs.symlinkSync(`${canonical}/node_modules`, `${trial}/node_modules`);
// verify the exact staged artifacts the preview will interpret
for (const [name, sha] of Object.entries(pins)) {
  assert.equal(fingerprint(trial, name).sha256, sha, name);
}
const proposed = readJson(trial, review);
assert.equal(proposed.authority, false);
assert.equal(proposed.executionAuthorized, false);
assert.equal(proposed.needsIndependentReview, true);
const priorEffects = readJson(trial, effectInventory);
const { draft, sharedPreview } = await loadRecipe(proposed);
const ledgerName = `${trial}/${effectLedger}`;
const ledger = fs.readFileSync(ledgerName, "utf8");
const { format } = await import("prettier");
const anchor = "  ],\n  exclusions: [],";
const formatted = await format(`const rows = ${JSON.stringify(draft)};`, {
  parser: "typescript",
  trailingComma: "es5",
  printWidth: 78,
});
assert.match(formatted, /^const rows = \[\n[\s\S]+\n\];\n$/);
const rows = formatted.slice("const rows = [\n".length, -"\n];\n".length);
assert.ok(rows.endsWith(","));
const indented = rows
  .split("\n")
  .map((line) => `  ${line}`)
  .join("\n");
fs.writeFileSync(
  ledgerName,
  replaceOnce(ledger, anchor, `${indented}\n${anchor}`)
);

const cases = readJson(trial, caseReview);
cases.operationProjectionSha256 = proposed.candidateOperationProjectionSha256;
writeJson(caseReview, cases);
assert.equal(
  generate("inventory-backend-operations", "--write").trim(),
  `wrote ${proposed.candidate}`
);
assert.equal(
  generate("inventory-backend-operations").trim(),
  `verified ${proposed.candidate}`
);
const operations = readJson(trial, operationInventory);
assert.equal(
  operations.nodeCaseReviewReceipt.operationCount,
  proposed.operationRowsUnchanged
);
assert.equal(
  operations.nodeCaseReviewReceipt.referenceCount,
  proposed.caseSourcesAndTitlesRevalidated
);

const sources = readJson(trial, sourceReview);
const hashes = new Map(
  sources.sourceHashes.map(({ path, hash }) => [path, hash])
);
assert.equal(hashes.size, sources.sourceHashes.length);
// replace exactly the two generated ledger inputs that changed
for (const name of [effectLedger, operationLedger]) {
  assert.equal(hashes.get(name), before[name].sha256);
  const { sha256 } = fingerprint(trial, name);
  assert.notEqual(sha256, hashes.get(name));
  hashes.set(name, sha256);
}
// add only the six renderer sources pinned by the independent draft
for (const [name, digest] of proposed.sourceReviewPending) {
  assert.ok(!hashes.has(name));
  assert.equal(fingerprint(trial, name).sha256, digest);
  hashes.set(name, digest);
}
sources.sourceHashes = [...hashes]
  .sort(([a], [b]) => a.localeCompare(b))
  .map(([path, hash]) => ({ hash, path }));
sources.provenance =
  "draft scratch projection only; no source review or adoption authority";
writeJson(sourceReview, sources);
const effectsWrite = generate("inventory-backend-effects", "--write", "--json");
assert.equal(
  generate("inventory-backend-effects", "--check", "--json"),
  effectsWrite
);
generate("inventory-shared-types", "--update");
generate("inventory-shared-types", "--check");
verifyEffectDelta(priorEffects, proposed);
const sharedContentHash = verifySharedDelta(sharedPreview);

const after = Object.fromEntries(
  Object.keys(before).map((name) => [name, fingerprint(trial, name)])
);
assert.deepEqual(
  Object.keys(after)
    .filter((name) => after[name].sha256 !== before[name].sha256)
    .sort(),
  changed
);
// enforce the baseline modes even for regenerated outputs
for (const [name, value] of Object.entries(after))
  assert.equal(value.mode, before[name].mode, name);
assert.deepEqual(adoptedFiles(), before);
// verify the repository's original evidence pins are still unchanged
for (const [name, sha] of Object.entries(pins)) {
  assert.equal(fingerprint(canonical, name).sha256, sha, name);
}
assert.equal(
  readJson(trial, effectInventory).contentHash,
  JSON.parse(effectsWrite).effectsHash
);
process.stdout.write(
  `${JSON.stringify(
    {
      schema: "ferry-p2-renderer-inventory-scratch-packet-v1",
      authority: false,
      adopted: false,
      executionAuthorized: false,
      independentReviewRequired: true,
      priorManifestVersion: proposed.adopted,
      manifestVersion: proposed.candidate,
      operationProjectionSha256: proposed.candidateOperationProjectionSha256,
      operationCount: proposed.operationRowsUnchanged,
      caseReferenceCount: proposed.caseSourcesAndTitlesRevalidated,
      sourceReviewPending: proposed.sourceReviewPending,
      effectBindings: proposed.effectBindings,
      staticEffectCheck: JSON.parse(effectsWrite),
      sharedInventoryContentHash: sharedContentHash,
      canonicalUnchanged: Object.keys(before).length,
      inputEvidence: pins,
      changes: Object.fromEntries(
        changed.map((name) => [
          name,
          { before: before[name], after: after[name] },
        ])
      ),
    },
    null,
    2
  )}\n`
);
