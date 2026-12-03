import assert from "node:assert/strict";
import { Buffer } from "node:buffer";
import { createHash } from "node:crypto";
import { readFileSync } from "node:fs";
import path from "node:path";
import { pathToFileURL } from "node:url";

const scannerPath = "scripts/inventory-shared-types.mjs";
const inventoryPath = "docs/backend-inventory/shared-contract-inventory.json";
const documentationPath = "docs/backend-inventory/shared-contracts.md";
const contractRelative = "shared/contracts/backendOperations.ts";
const scannerPin =
  "953a60f911b003ffedda2a8ff70addf7d7b003c36929dd0b1b93e3f87ddd13f6";
const inventoryPin =
  "5ba81bb4869cdcafb4f9a51007434d070604181f263ef056e23573eba72caa21";
const documentationPin =
  "dd09cd7781a72bf4e19882fa2adc3464cf5c557c8eb21440fddbae1807155810";
const contractPin =
  "4ebc43ec60beaaee11dcee82a84ac0c318d3b7568cc0e3cf4fc701021a459c84";
const changedBindingNames = new Set([
  "BACKEND_OPERATIONS_FORMAT_VERSION",
  "BACKEND_OPERATIONS_MANIFEST_VERSION",
  "BACKEND_OPERATIONS_SEMANTIC_HASH",
  "backendOperationsDiscovery",
]);
const reboundBindingIds = new Set([
  "shared/contracts/admin.ts#AdminConfirmationAction",
  "shared/contracts/terminals.ts#Terminal",
  "shared/contracts/vessels.ts#Vessel",
]);

// hash exact generated or source bytes
const sha256 = (bytes) => createHash("sha256").update(bytes).digest("hex");

// read one reviewed current input under its exact identity
function pinned(root, relative, expected) {
  const bytes = readFileSync(path.join(root, relative));
  assert.equal(sha256(bytes), expected, relative);
  return bytes;
}

// replace one exact scanner fragment and reject drift or ambiguity
function replaceOnce(source, before, after) {
  const pieces = source.split(before);
  assert.equal(pieces.length, 2, `shared v5 anchor drift: ${before}`);
  return pieces.join(after);
}

// load the reviewed scanner with an optional in-memory contract
async function loadScanner(root, scannerSource, contractText = null) {
  const compiler = pathToFileURL(
    path.join(root, "node_modules/typescript/lib/typescript.js")
  ).href;
  let source = replaceOnce(
    scannerSource,
    'import ts from "typescript";',
    `import ts from ${JSON.stringify(compiler)};`
  );
  source = replaceOnce(
    source,
    "if (process.argv[1] === fileURLToPath(import.meta.url)) {",
    'if (import.meta.url.startsWith("file:") && process.argv[1] === fileURLToPath(import.meta.url)) {'
  );
  // leave the predecessor path on the ordinary filesystem
  if (contractText === null) {
    return import(
      `data:text/javascript;base64,${Buffer.from(source).toString("base64")}`
    );
  }
  const contractPath = path.join(root, contractRelative);
  source = replaceOnce(
    source,
    'import fs from "node:fs";',
    `import realFs from "node:fs";
const virtualContract = ${JSON.stringify(contractPath)};
const virtualContractText = ${JSON.stringify(contractText)};
const fs = Object.freeze({ ...realFs, readFileSync(name, options) {
  return path.resolve(name) === virtualContract
    ? options === "utf8" || options?.encoding === "utf8"
      ? virtualContractText
      : Buffer.from(virtualContractText)
    : realFs.readFileSync(name, options);
} });`
  );
  source = replaceOnce(
    source,
    `  const program = ts.createProgram({
    options: parsed.options,
    rootNames: sourcePaths,
  });`,
    `  // bind the candidate contract without creating a checkout file
  const host = ts.createCompilerHost(parsed.options);
  const getSourceFile = host.getSourceFile.bind(host);
  const readFile = host.readFile.bind(host);
  const fileExists = host.fileExists.bind(host);
  const isContract = (filename) => path.resolve(filename) === virtualContract;
  host.readFile = (filename) => isContract(filename) ? virtualContractText : readFile(filename);
  host.fileExists = (filename) => isContract(filename) || fileExists(filename);
  host.getSourceFile = (filename, target, ...args) =>
    isContract(filename)
      ? ts.createSourceFile(filename, virtualContractText, target, true)
      : getSourceFile(filename, target, ...args);
  const program = ts.createProgram({
    options: parsed.options,
    rootNames: sourcePaths,
    host,
  });`
  );
  return import(
    `data:text/javascript;base64,${Buffer.from(source).toString("base64")}`
  );
}

// remove only declaration location and content identities for comparison
function withoutDeclarationIdentity(binding) {
  const value = JSON.parse(JSON.stringify(binding));
  // retain tuple ownership and declaration names while permitting new bytes
  for (const key of ["bindingDeclarations", "canonicalDeclarations"]) {
    value[key] = value[key].map((tuple) => tuple.slice(0, 3));
  }
  return value;
}

// compare reviewed rows by stable id
function rowsById(rows) {
  return new Map(rows.map((row) => [row.id, row]));
}

// remove only consumer evidence that a new direct test import can expand
function withoutUsageEvidence(binding) {
  const value = JSON.parse(JSON.stringify(binding));
  delete value.usageEvidence;
  delete value.review.testEvidence;
  return value;
}

// regenerate current v4 and explicitly rebind only new direct test imports
async function currentInventory(root, scannerSource, previous, documentation) {
  const scanner = await loadScanner(root, scannerSource);
  const discovered = scanner.discoverSharedInventory(root);
  const oldById = rowsById(previous.bindings);
  const refreshed = [];
  // bind every changed dependency reference to scanner-derived usage
  for (const binding of discovered.bindings) {
    const old = oldById.get(binding.id);
    assert.ok(old, binding.id);
    const expected = scanner.requiredBindingTestEvidence(binding);
    if (JSON.stringify(expected) !== JSON.stringify(old.review.testEvidence)) {
      refreshed.push(binding.id);
    }
  }
  assert.deepEqual(refreshed, [...reboundBindingIds].sort());
  const reviews = {
    ...previous,
    bindings: previous.bindings.map((row) =>
      reboundBindingIds.has(row.id)
        ? {
            ...row,
            review: {
              ...row.review,
              testEvidence: scanner.requiredBindingTestEvidence(
                discovered.bindings.find((binding) => binding.id === row.id)
              ),
            },
          }
        : row
    ),
  };
  const inventory = scanner.mergeInventoryReviews(discovered, reviews);
  assert.deepEqual(
    scanner.validateSharedInventory(inventory, reviews, root),
    []
  );
  assert.deepEqual(inventory.counts, previous.counts);
  assert.deepEqual(inventory.sourceFiles, previous.sourceFiles);
  assert.deepEqual(inventory.rawJson, previous.rawJson);
  const currentById = rowsById(inventory.bindings);
  for (const [id, old] of oldById) {
    const current = currentById.get(id);
    // new imports change only actual usage and corresponding test evidence
    if (reboundBindingIds.has(id)) {
      assert.deepEqual(
        withoutUsageEvidence(current),
        withoutUsageEvidence(old),
        id
      );
    } else {
      assert.deepEqual(current, old, id);
    }
  }
  assert.notEqual(
    scanner.renderSharedInventory(inventory),
    `${JSON.stringify(previous, null, 2)}\n`
  );
  assert.notEqual(
    scanner.renderSharedInventoryDocumentation(inventory),
    documentation
  );
  return { inventory, scanner, reviews, refreshed };
}

// verify the shared inventory successor without writing canonical files
export async function verifyV5Shared(root, contractText) {
  const normalizedRoot = path.resolve(root);
  assert.match(
    contractText,
    /export const BACKEND_OPERATIONS_FORMAT_VERSION =\s*"ferry-fyi-backend-operations-v5"/u
  );
  assert.match(contractText, /nodeCaseReviewReceipt/u);
  const scannerBytes = pinned(normalizedRoot, scannerPath, scannerPin);
  const previousBytes = pinned(normalizedRoot, inventoryPath, inventoryPin);
  const documentationBytes = pinned(
    normalizedRoot,
    documentationPath,
    documentationPin
  );
  pinned(normalizedRoot, contractRelative, contractPin);
  const previous = JSON.parse(previousBytes.toString("utf8"));
  const {
    inventory: reproduced,
    reviews,
    refreshed,
  } = await currentInventory(
    normalizedRoot,
    scannerBytes.toString("utf8"),
    previous,
    documentationBytes.toString("utf8")
  );

  const scanner = await loadScanner(
    normalizedRoot,
    scannerBytes.toString("utf8"),
    contractText
  );
  const discovered = scanner.discoverSharedInventory(normalizedRoot);
  const candidate = scanner.mergeInventoryReviews(discovered, reviews);
  assert.deepEqual(
    scanner.validateSharedInventory(candidate, reviews, normalizedRoot),
    []
  );
  assert.deepEqual(candidate.counts, previous.counts);
  assert.deepEqual(candidate.compiler, previous.compiler);
  assert.equal(candidate.formatVersion, previous.formatVersion);
  assert.deepEqual(candidate.rawJson, reproduced.rawJson);

  const oldSources = rowsById(reproduced.sourceFiles);
  const newSources = rowsById(candidate.sourceFiles);
  assert.deepEqual([...newSources.keys()], [...oldSources.keys()]);
  for (const [id, oldRow] of oldSources) {
    const newRow = newSources.get(id);
    // only the supplied generated contract bytes and line count may change
    if (id === contractRelative) {
      assert.deepEqual(newRow.exportedBindingIds, oldRow.exportedBindingIds);
      assert.deepEqual(newRow.review, oldRow.review);
      assert.equal(newRow.bytes, Buffer.byteLength(contractText));
      assert.equal(newRow.contentHash, sha256(contractText));
      assert.equal(newRow.lines, contractText.split(/\r?\n/u).length);
    } else {
      assert.deepEqual(newRow, oldRow, id);
    }
  }

  const oldBindings = rowsById(reproduced.bindings);
  const newBindings = rowsById(candidate.bindings);
  assert.deepEqual([...newBindings.keys()], [...oldBindings.keys()]);
  const observedChanges = [];
  for (const [id, oldRow] of oldBindings) {
    const newRow = newBindings.get(id);
    // no other shared binding or review may change
    if (!id.startsWith(`${contractRelative}#`)) {
      assert.deepEqual(newRow, oldRow, id);
      continue;
    }
    assert.deepEqual(newRow.review, oldRow.review, id);
    assert.deepEqual(newRow.usageEvidence, oldRow.usageEvidence, id);
    // exact source identities may change only for four generated receipts
    if (changedBindingNames.has(newRow.exportName)) {
      assert.deepEqual(
        withoutDeclarationIdentity(newRow),
        withoutDeclarationIdentity(oldRow),
        id
      );
      observedChanges.push(id);
    } else {
      assert.deepEqual(newRow, oldRow, id);
    }
  }
  assert.deepEqual(
    observedChanges,
    [...changedBindingNames].map((name) => `${contractRelative}#${name}`).sort()
  );
  assert.notEqual(candidate.contentHash, reproduced.contentHash);

  const inventoryText = scanner.renderSharedInventory(candidate);
  const documentationText =
    scanner.renderSharedInventoryDocumentation(candidate);
  const reboundInventoryText = scanner.renderSharedInventory(reproduced);
  const reboundDocumentationText =
    scanner.renderSharedInventoryDocumentation(reproduced);
  return {
    outputs: {
      [inventoryPath]: inventoryText,
      [documentationPath]: documentationText,
    },
    evidence: {
      predecessorContentHash: previous.contentHash,
      reboundContentHash: reproduced.contentHash,
      candidateContentHash: candidate.contentHash,
      bindings: candidate.counts.bindings,
      sourceFiles: candidate.counts.sourceFiles,
      rawJson: candidate.counts.rawJson,
      reboundBindingIds: refreshed,
      changedBindingIds: observedChanges,
      contract: {
        bytes: Buffer.byteLength(contractText),
        sha256: sha256(contractText),
      },
      outputs: {
        [inventoryPath]: sha256(inventoryText),
        [documentationPath]: sha256(documentationText),
      },
      reboundOutputs: {
        [inventoryPath]: sha256(reboundInventoryText),
        [documentationPath]: sha256(reboundDocumentationText),
      },
    },
  };
}
