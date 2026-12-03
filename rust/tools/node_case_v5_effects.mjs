import assert from "node:assert/strict";
import { Buffer } from "node:buffer";
import { createHash } from "node:crypto";
import { readFileSync, realpathSync, statSync } from "node:fs";
import path from "node:path";

const scannerPath = "scripts/inventory-backend-effects.mjs";
const ledgerPath = "server/contracts/backendEffects.ts";
const contractPath = "shared/contracts/backendOperations.ts";
const reviewPath = "tests/fixtures/backend-effects/reviewed-source-hashes.json";
const generatedPaths = [
  "docs/backend-inventory/effects.json",
  "docs/backend-inventory/persistence-effects.md",
  "docs/backend-inventory/persistence.json",
];
const pins = {
  [scannerPath]:
    "2938e1c18e6103dbcf9082c19ea63c8d619a47919b1e1125ee63c8834a9c1860",
  [ledgerPath]:
    "06f1e11dc03f6c39aad87773a789af9963124dbf2450ea0953731d53daa3b50a",
  [contractPath]:
    "4ebc43ec60beaaee11dcee82a84ac0c318d3b7568cc0e3cf4fc701021a459c84",
  [reviewPath]:
    "22b94e9789068c49ebc56d9ff5a6de07cd6fb35eb470f941892496d32b2538e5",
  [generatedPaths[0]]:
    "172e882cce2d940a72313cbe27ea26eea8a58732d5bbd0f7f9f78b24af50573a",
  [generatedPaths[1]]:
    "80ae3a1ea2760bee4f62004ab5cfc25d6ae51506f9a397358a96536720ece88b",
  [generatedPaths[2]]:
    "ec80bb9a3c13b21f9f98c4a3c5f96881bde41a55aa1c84a337642337d421219d",
};

// hash exact source and artifact bytes
const sha256 = (value) => createHash("sha256").update(value).digest("hex");

// sort object keys without changing semantic array order
function canonicalize(value) {
  // preserve declared order inside arrays
  if (Array.isArray(value)) return value.map(canonicalize);
  // sort only ordinary object keys
  if (value && typeof value === "object") {
    return Object.fromEntries(
      Object.entries(value)
        .sort(([left], [right]) => left.localeCompare(right))
        .map(([key, child]) => [key, canonicalize(child)])
    );
  }
  return value;
}

// match the scanner's canonical JSON encoding
const stableStringify = (value) =>
  `${JSON.stringify(canonicalize(value), null, 2)}\n`;

// replace one exact reviewed source anchor
function replaceOnce(source, before, after) {
  const pieces = source.split(before);
  assert.equal(pieces.length, 2, `effect bridge anchor drift: ${before}`);
  return pieces.join(after);
}

// read one pinned regular file without accepting an indirect path
function pinned(root, relative) {
  const target = path.join(root, relative);
  assert.equal(realpathSync(target), target, relative);
  const before = statSync(target);
  assert.ok(before.isFile(), relative);
  const bytes = readFileSync(target);
  const after = statSync(target);
  assert.deepEqual(
    [before.dev, before.ino, before.size, before.mtimeMs, before.ctimeMs],
    [after.dev, after.ino, after.size, after.mtimeMs, after.ctimeMs],
    relative
  );
  assert.equal(sha256(bytes), pins[relative], relative);
  return bytes.toString("utf8");
}

// load a capture-only copy of the current scanner
async function loadScanner(root, source) {
  let transformed = source;
  transformed = replaceOnce(
    transformed,
    'import ts from "typescript";',
    `import ts from ${JSON.stringify(import.meta.resolve("typescript"))};`
  );
  transformed = replaceOnce(
    transformed,
    `const DEFAULT_ROOT = path.resolve(\n  path.dirname(fileURLToPath(import.meta.url)),\n  ".."\n);`,
    `const DEFAULT_ROOT = ${JSON.stringify(root)};`
  );
  const overlay = `
const VIRTUAL_ROOT = ${JSON.stringify(root)};
const VIRTUAL_CONTRACT_PATH = ${JSON.stringify(contractPath)};
const VIRTUAL_REVIEW_PATH = ${JSON.stringify(reviewPath)};
const VIRTUAL_OUTPUTS = ${JSON.stringify(generatedPaths)};

// replace only declared evidence inputs and capture only generated outputs
function withVirtualFiles(contractText, reviewText, callback) {
  const originals = {
    mkdirSync: fs.mkdirSync,
    readFileSync: fs.readFileSync,
    writeFileSync: fs.writeFileSync,
  };
  const captures = new Map();
  const contract = path.join(VIRTUAL_ROOT, VIRTUAL_CONTRACT_PATH);
  const review = path.join(VIRTUAL_ROOT, VIRTUAL_REVIEW_PATH);
  const outputs = new Set(
    VIRTUAL_OUTPUTS.map((relative) => path.join(VIRTUAL_ROOT, relative))
  );
  fs.readFileSync = function virtualRead(target, options) {
    const resolved = path.resolve(String(target));
    let content;
    // overlay only the proposed contract and its reviewed hash fixture
    if (resolved === contract) content = Buffer.from(contractText);
    else if (resolved === review) content = Buffer.from(reviewText);
    else return originals.readFileSync.call(fs, target, options);
    const encoding =
      typeof options === "string" ? options : options?.encoding ?? null;
    return encoding ? content.toString(encoding) : Buffer.from(content);
  };
  fs.writeFileSync = function virtualWrite(target, content) {
    const resolved = path.resolve(String(target));
    // reject writes outside the three ordinary scanner outputs
    if (!outputs.has(resolved)) throw new Error(\`unexpected effect write: \${resolved}\`);
    captures.set(resolved, Buffer.isBuffer(content) ? content.toString() : content);
  };
  fs.mkdirSync = function virtualMkdir(target) {
    const resolved = path.resolve(String(target));
    // suppress only the already existing generated output directory
    if (resolved !== path.join(VIRTUAL_ROOT, "docs/backend-inventory")) {
      throw new Error(\`unexpected effect directory: \${resolved}\`);
    }
  };
  try {
    return callback(captures);
  } finally {
    fs.mkdirSync = originals.mkdirSync;
    fs.readFileSync = originals.readFileSync;
    fs.writeFileSync = originals.writeFileSync;
  }
}

export function inspectVirtual(contractText, reviewText) {
  return withVirtualFiles(contractText, reviewText, () => ({
    effects: buildEffectsReport(
      VIRTUAL_ROOT,
      loadLedger(VIRTUAL_ROOT),
      loadOperationEffects(VIRTUAL_ROOT)
    ),
    operations: loadOperationEffects(VIRTUAL_ROOT),
    persistence: buildPersistenceReport(VIRTUAL_ROOT),
  }));
}

export function renderVirtual(contractText, reviewText) {
  return withVirtualFiles(contractText, reviewText, (captures) => {
    const priorArgv = process.argv;
    try {
      process.argv = ["node", "effects", "--root", VIRTUAL_ROOT, "--write"];
      main();
      return Object.fromEntries(
        [...captures].map(([target, content]) => [relativePath(VIRTUAL_ROOT, target), content])
      );
    } finally {
      process.argv = priorArgv;
    }
  });
}
`;
  transformed = replaceOnce(
    transformed,
    "const FORMAT_VERSION = 1;",
    `${overlay}\nconst FORMAT_VERSION = 1;`
  );
  transformed = replaceOnce(
    transformed,
    `// report actionable failures\ntry {\n  main();\n} catch (error) {\n  console.error(error instanceof Error ? error.message : error);\n  process.exitCode = 1;\n}\n`,
    "// execution is exposed only through the virtual-file bridge\n"
  );
  return import(
    `data:text/javascript;base64,${Buffer.from(transformed).toString("base64")}`
  );
}

// change only the reviewed hash for the candidate contract bytes
function candidateReview(source, contractSha256) {
  const review = JSON.parse(source);
  let changed = 0;
  // preserve every unrelated reviewed source identity
  review.sourceHashes = review.sourceHashes.map((entry) => {
    // replace the single generated contract identity
    if (entry.path !== contractPath) return entry;
    changed += 1;
    return { ...entry, hash: contractSha256 };
  });
  assert.equal(changed, 1);
  return stableStringify(review);
}

// verify v5 effect and persistence outputs without modifying the checkout
export async function verifyV5Effects(root, contractText) {
  const resolvedRoot = realpathSync(root);
  assert.equal(resolvedRoot, path.resolve(root));
  assert.equal(typeof contractText, "string");
  assert.ok(Buffer.byteLength(contractText) < 1_048_576);
  assert.equal(
    [
      ...contractText.matchAll(
        /export const BACKEND_OPERATIONS_FORMAT_VERSION\s*=\s*"ferry-fyi-backend-operations-v5";/gu
      ),
    ].length,
    1
  );
  const inputs = Object.fromEntries(
    Object.keys(pins).map((relative) => [
      relative,
      pinned(resolvedRoot, relative),
    ])
  );
  const scanner = await loadScanner(resolvedRoot, inputs[scannerPath]);

  // first reproduce every adopted v4 artifact from current sources
  const baseline = scanner.renderVirtual(
    inputs[contractPath],
    inputs[reviewPath]
  );
  assert.deepEqual(Object.keys(baseline).sort(), [...generatedPaths].sort());
  // compare every regenerated v4 byte stream to its adopted artifact
  for (const relative of generatedPaths) {
    assert.equal(baseline[relative], inputs[relative], relative);
  }

  const candidateReviewText = candidateReview(
    inputs[reviewPath],
    sha256(contractText)
  );
  const inspection = scanner.inspectVirtual(contractText, candidateReviewText);
  assert.match(inspection.operations.manifestVersion, /^p2-[a-f0-9]{64}$/u);
  assert.equal(inspection.operations.operations.length, 202);
  assert.equal(
    new Set(inspection.operations.operations.map(({ id }) => id)).size,
    202
  );
  const candidate = scanner.renderVirtual(contractText, candidateReviewText);
  assert.deepEqual(Object.keys(candidate).sort(), [...generatedPaths].sort());

  const baselineEffects = JSON.parse(inputs[generatedPaths[0]]);
  const candidateEffects = JSON.parse(candidate[generatedPaths[0]]);
  const baselinePersistence = JSON.parse(inputs[generatedPaths[2]]);
  const candidatePersistence = JSON.parse(candidate[generatedPaths[2]]);
  assert.equal(candidateEffects.effects.length, 43);
  assert.equal(candidateEffects.scan.classifiedSites.length, 718);
  assert.equal(candidateEffects.operationJoin.operationCount, 202);
  assert.equal(candidatePersistence.migrations.count, 57);
  assert.equal(
    candidateEffects.operationJoin.manifestVersion,
    inspection.operations.manifestVersion
  );
  assert.deepEqual(candidateEffects.operationJoin.missingEffectIds, []);
  assert.deepEqual(candidateEffects.operationJoin.reverseJoinMismatches, []);
  assert.deepEqual(candidateEffects.effects, baselineEffects.effects);
  assert.deepEqual(candidateEffects.exclusions, baselineEffects.exclusions);
  assert.deepEqual(candidateEffects.scan, baselineEffects.scan);
  assert.deepEqual(candidatePersistence, baselinePersistence);
  assert.equal(candidate[generatedPaths[2]], inputs[generatedPaths[2]]);
  assert.equal(
    candidateEffects.effects.filter(({ operationIds }) => !operationIds.length)
      .length,
    3
  );

  const expectedHashes = baselineEffects.reviewedSourceHashes.map((entry) =>
    entry.path === contractPath
      ? { ...entry, hash: sha256(contractText) }
      : entry
  );
  assert.deepEqual(candidateEffects.reviewedSourceHashes, expectedHashes);
  assert.deepEqual(candidateEffects.sourceReview, baselineEffects.sourceReview);
  const expectedJoin = {
    ...baselineEffects.operationJoin,
    manifestVersion: inspection.operations.manifestVersion,
  };
  assert.deepEqual(candidateEffects.operationJoin, expectedJoin);

  const comparableEffects = { ...candidateEffects };
  comparableEffects.contentHash = baselineEffects.contentHash;
  comparableEffects.operationJoin = baselineEffects.operationJoin;
  comparableEffects.reviewedSourceHashes = baselineEffects.reviewedSourceHashes;
  assert.deepEqual(comparableEffects, baselineEffects);
  const expectedMarkdown = replaceOnce(
    replaceOnce(
      inputs[generatedPaths[1]],
      baselineEffects.operationJoin.manifestVersion,
      candidateEffects.operationJoin.manifestVersion
    ),
    baselineEffects.contentHash,
    candidateEffects.contentHash
  );
  assert.equal(candidate[generatedPaths[1]], expectedMarkdown);

  return {
    outputs: {
      [reviewPath]: candidateReviewText,
      ...candidate,
    },
    evidence: {
      manifestVersion: candidateEffects.operationJoin.manifestVersion,
      effects: candidateEffects.effects.length,
      classifiedSites: candidateEffects.scan.classifiedSites.length,
      zeroOperationEffects: candidateEffects.effects.filter(
        ({ operationIds }) => !operationIds.length
      ).length,
      migrations: candidatePersistence.migrations.count,
      reverseJoinMismatches:
        candidateEffects.operationJoin.reverseJoinMismatches.length,
      missingEffectIds: candidateEffects.operationJoin.missingEffectIds.length,
      changedReviewedSources: [contractPath],
      contractSha256: sha256(contractText),
      contentHash: candidateEffects.contentHash,
      persistenceSha256: sha256(candidate[generatedPaths[2]]),
      outputs: Object.fromEntries(
        Object.entries({ [reviewPath]: candidateReviewText, ...candidate }).map(
          ([relative, content]) => [
            relative,
            { bytes: Buffer.byteLength(content), sha256: sha256(content) },
          ]
        )
      ),
    },
  };
}
