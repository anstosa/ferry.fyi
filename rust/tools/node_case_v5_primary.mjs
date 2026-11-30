import assert from "node:assert/strict";
import { Buffer } from "node:buffer";
import { createHash } from "node:crypto";
import { readFileSync } from "node:fs";
import path from "node:path";
import { pathToFileURL } from "node:url";

import { migrateCaseReviews } from "./node_case_inventory.mjs";

const generatorPath = "scripts/inventory-backend-operations.mjs";
const goldenPath = "tests/fixtures/backend-operations/inventory.json";
const coveragePath = "docs/backend-inventory/operation-coverage.json";
const documentationPath = "docs/backend-inventory/operations.md";
const authorityPath =
  "tests/fixtures/backend-operations/node-case-reviews.json";
const legacyReviewPath = "rust/tools/node-parity-cases.json";
const operationsTestPath = "tests/scripts/backend-operations-inventory.test.ts";
const sharedTestPath = "tests/shared/backend-operations.test.ts";
const helperPath = "scripts/backend-operation-case-evidence.mjs";
const contractPath = "shared/contracts/backendOperations.ts";

// hash exact staged inputs without retaining additional file copies
const sha256 = (value) => createHash("sha256").update(value).digest("hex");

// require exact anchors in the pinned v4 generator
function replaceOnce(source, before, after) {
  const split = source.split(before);
  assert.equal(split.length, 2, before);
  return split.join(after);
}

// remove the heuristic and integrate reviewed evidence inside the real generator
function generatorSource(source) {
  source = replaceOnce(
    source,
    'import ts from "typescript";',
    'import ts from "typescript";\n\nimport { buildCaseBoundInventory } from "./backend-operation-case-evidence.mjs";'
  );
  source = replaceOnce(
    source,
    'export const FORMAT_VERSION = "ferry-fyi-backend-operations-v4";\n',
    ""
  );
  const start = source.indexOf("// retain only real current tests");
  const end = source.indexOf("// build the complete keyed capability", start);
  assert.ok(start > 0 && end > start);
  source = source.slice(0, start) + source.slice(end);
  const heuristic = /^ +currentTsTests: currentTestsFor\(root, [^)]+\),\n/gmu;
  assert.equal(Array.from(source.matchAll(heuristic)).length, 4);
  source = source.replace(heuristic, "");
  source = replaceOnce(
    source,
    "// build one complete semantic inventory\nexport const buildInventory = (root) => {",
    "// discover operation semantics before reading case review evidence\nconst discoverOperationFacts = (root) => {"
  );
  source = replaceOnce(
    source,
    "  const operationCoverageHash = hashCanonical(operationCoverageEntries);\n",
    ""
  );
  source = replaceOnce(source, "    formatVersion: FORMAT_VERSION,\n", "");
  source = replaceOnce(
    source,
    `    operationCoverageReceipt: {
      count: Object.keys(operationCoverageEntries).length,
      sha256: operationCoverageHash,
      source: "docs/backend-inventory/operation-coverage.json",
    },
`,
    ""
  );
  source = replaceOnce(
    source,
    `  const semanticHash = hashCanonical(semantic);
  return {
    ...semantic,
    manifestVersion: \`p2-\${semanticHash}\`,
    operationCoverage: {
      coverageHash: operationCoverageHash,
      formatVersion: "ferry-fyi-backend-operation-coverage-v2",
      manifestVersion: \`p2-\${semanticHash}\`,
      operations: operationCoverageEntries,
      status:
        "current Node evidence inventoried; Rust implementations, Rust tests, and differential fixtures remain planned-not-implemented",
    },
    semanticHash,
  };
};`,
    `  return { ...semantic, operationCoverage: { operations: operationCoverageEntries } };
};

// check exact reviewed test bytes before publishing the manifest
export const buildInventory = (root) => {
  const facts = discoverOperationFacts(root);
  const review = JSON.parse(fs.readFileSync(path.join(root, "${authorityPath}"), "utf8"));
  // allow only the admitted relative test names resolved inside the checkout
  const readSource = (file) => {
    const target = path.resolve(root, file);
    // reject indirection or unbounded test inputs
    if (fs.realpathSync(target) !== target || fs.statSync(target).size > 262_144) {
      throw new Error(\`unexpected operation case source: \${file}\`);
    }
    return fs.readFileSync(target);
  };
  return buildCaseBoundInventory(facts, review, readSource, hashCanonical);
};`
  );
  source = replaceOnce(
    source,
    "        operationCoverageReceipt: inventory.operationCoverageReceipt,",
    "        operationCoverageReceipt: inventory.operationCoverageReceipt,\n        nodeCaseReviewReceipt: inventory.nodeCaseReviewReceipt,"
  );
  source = replaceOnce(
    source,
    "they are not claimed by this static P2 artifact.\n`;",
    "they are not claimed by this static P2 artifact.\n\nEach \\`currentNodeCases\\` entry binds a reviewed literal Vitest title and exact source hash, not a test execution or a parity result.\n`;"
  );
  assert.ok(!source.includes("currentTestsFor") && !source.includes(".omx/"));
  return source;
}

// extract only reusable case validation, leaving v4 migration tools detached
function caseEvidenceSource(readPinned) {
  const auditor = readPinned("rust/tools/audit_node_cases.mjs");
  const subject = readPinned("rust/tools/node_case_inventory.mjs");
  const body = auditor.slice(
    auditor.indexOf("const shaPattern"),
    auditor.indexOf("/** join reviewed evidence to exactly")
  );
  const facts = subject.slice(
    subject.indexOf("const projectionFormat"),
    subject.indexOf("// migrate once")
  );
  const assembly = subject.slice(subject.indexOf("// assemble v5"));
  assert.match(body, /export function auditCaseReferences/u);
  assert.match(facts, /function requireComplete/u);
  assert.match(assembly, /export function buildCaseBoundInventory/u);
  return `import { createHash } from "node:crypto";

import ts from "typescript";

${body}${facts}${assembly}`;
}

// load a source-only renderer as a data module without creating a fixture file
const dataModule = (text) =>
  `data:text/javascript;base64,${Buffer.from(text).toString("base64")}`;

// execute only the generator, substituting the reviewed data in memory
async function detachedGenerator(root, source, portable, helper) {
  const compiler = import.meta.resolve("typescript");
  const virtualHelper = dataModule(
    replaceOnce(
      helper,
      'from "typescript";',
      `from ${JSON.stringify(compiler)};`
    )
  );
  // bind exact location-independent module specifiers for the data module
  for (const [specifier, replacement] of [
    ["typescript", compiler],
    ["prettier", import.meta.resolve("prettier")],
    ["./backend-operation-case-evidence.mjs", virtualHelper],
  ]) {
    source = replaceOnce(
      source,
      `from "${specifier}";`,
      `from ${JSON.stringify(replacement)};`
    );
  }
  source = replaceOnce(
    source,
    'import fs from "node:fs";',
    `import disk from "node:fs";
// replace only the review input that does not exist in the v4 checkout
const fs = { ...disk, readFileSync(target, options) {
  // keep all discovered source reads on the predecessor checkout
  if (target === ${JSON.stringify(path.join(root, authorityPath))}) {
    return ${JSON.stringify(portable)};
  }
  return disk.readFileSync(target, options);
} };`
  );
  return import(
    dataModule(`${source}\nexport { renderTypeScript, renderDocumentation };\n`)
  );
}

// adapt assertions to exact cases without removing existing semantic controls
function adaptedOperationsTest(source) {
  source = replaceOnce(
    source,
    "  currentTsTests: string[];",
    `  currentNodeCases: {
    file: string;
    titles: string[];
    sourceSha256: string;
    behavior: string;
  }[];`
  );
  source = replaceOnce(
    source,
    `  cpSync(path.join(repositoryRoot, "server"), path.join(root, "server"), {
    recursive: true,
  });
  mkdirSync(path.join(root, "shared/contracts"), { recursive: true });`,
    `  // copy only the portable review for pre-test semantic rejection
  mkdirSync(path.join(root, "tests/fixtures/backend-operations"), {
    recursive: true,
  });
  cpSync(
    path.join(
      repositoryRoot,
      "${authorityPath}"
    ),
    path.join(root, "${authorityPath}")
  );
  cpSync(path.join(repositoryRoot, "server"), path.join(root, "server"), {
    recursive: true,
  });
  mkdirSync(path.join(root, "shared/contracts"), { recursive: true });`
  );
  source = replaceOnce(
    source,
    `      ...inventory.publicApiEffectReferences.map(
        ({ operationId }) => operationId
      ),
      ...inventory.httpOperations.map(({ id }) => id),
      ...inventory.routeGuards.map(({ id }) => id),
      ...inventory.jobDefinitions.map(({ id }) => id),`,
    `      ...inventory.publicApiEffectReferences.map(
        ({ operationId }: { operationId: string }) => operationId
      ),
      ...inventory.httpOperations.map(({ id }: { id: string }) => id),
      ...inventory.routeGuards.map(({ id }: { id: string }) => id),
      ...inventory.jobDefinitions.map(({ id }: { id: string }) => id),`
  );
  source = replaceOnce(
    source,
    `      expect(row.currentTsTests).toContain(
        "tests/scripts/backend-operations-inventory.test.ts"
      );`,
    `      expect(row).not.toHaveProperty("currentTsTests");
      expect(row.currentNodeCases.length).toBeGreaterThan(0);
      // require literal source identity metadata without claiming execution
      for (const reference of row.currentNodeCases) {
        expect(reference.file).toMatch(/^tests\\/server\\//u);
        expect(reference.titles.length).toBeGreaterThan(0);
        expect(reference.sourceSha256).toMatch(/^[a-f0-9]{64}$/u);
        expect(reference.behavior.trim()).not.toBe("");
      }`
  );
  source = replaceOnce(
    source,
    '  // verify real auth, cadence, environment, and effect evidence mutations\n  test("fails or versions real semantic source mutations", () => {\n    const root = copiedInventoryRoot();\n    const baseline = buildInventory(root);',
    '  // verify real auth, cadence, environment, and effect evidence mutations\n  test("rejects real semantic source mutations that invalidate reviews", () => {\n    const root = copiedInventoryRoot();'
  );
  return replaceOnce(
    source,
    `    expect(buildInventory(root).manifestVersion).not.toBe(
      baseline.manifestVersion
    );`,
    `    expect(() => buildInventory(root)).toThrow(
      "case reviews do not match the operation evidence subject"
    );`
  );
}

// render the source-integrated v5 generator and compare the pinned preview
export async function verifyV5Primary(root, readPinned, preview) {
  const oldSource = readPinned(generatorPath);
  const predecessor = await import(
    pathToFileURL(path.join(root, generatorPath)).href
  );
  const base = predecessor.buildInventory(root);
  // require fresh discovery to reproduce the exact adopted predecessor
  assert.equal(`${JSON.stringify(base, null, 2)}\n`, readPinned(goldenPath));
  assert.equal(
    `${JSON.stringify(base.operationCoverage, null, 2)}\n`,
    readPinned(coveragePath)
  );
  assert.equal(base.manifestVersion, preview.supersedes);
  const review = migrateCaseReviews(
    base,
    JSON.parse(readPinned(legacyReviewPath)),
    // parse referenced tests as bounded source rather than executing them
    (relative) => readFileSync(path.join(root, relative)),
    predecessor.hashCanonical
  );
  const portable = `${JSON.stringify(review, null, 2)}\n`;
  const source = generatorSource(oldSource);
  const helper = caseEvidenceSource(readPinned);
  const renderer = await detachedGenerator(root, source, portable, helper);
  const inventory = renderer.buildInventory(root);
  const contractText = await renderer.renderTypeScript(inventory);
  const verified = {
    [contractPath]: contractText,
    [goldenPath]: `${JSON.stringify(inventory, null, 2)}\n`,
    [coveragePath]: `${JSON.stringify(inventory.operationCoverage, null, 2)}\n`,
    [documentationPath]: renderer.renderDocumentation(inventory),
    "portable-review-input": portable,
  };
  assert.equal(inventory.manifestVersion, preview.candidateManifestVersion);
  // compare actual generator output, not a hand-assembled substitute
  for (const [relative, text] of Object.entries(verified)) {
    assert.deepEqual(
      { bytes: Buffer.byteLength(text), sha256: sha256(text) },
      preview.outputs[relative],
      relative
    );
  }
  delete verified["portable-review-input"];
  return {
    contractText,
    inventory,
    outputs: {
      ...verified,
      [generatorPath]: source,
      [helperPath]: helper,
      [authorityPath]: portable,
      [operationsTestPath]: adaptedOperationsTest(
        readPinned(operationsTestPath)
      ),
      [sharedTestPath]: replaceOnce(
        readPinned(sharedTestPath),
        '"ferry-fyi-backend-operations-v4"',
        '"ferry-fyi-backend-operations-v5"'
      ),
    },
  };
}
