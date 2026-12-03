import assert from "node:assert/strict";
import { Buffer } from "node:buffer";
import { createHash } from "node:crypto";
import { readFileSync, realpathSync, statSync } from "node:fs";
import path from "node:path";
import process from "node:process";
import { fileURLToPath, pathToFileURL, URL } from "node:url";

const root = realpathSync(fileURLToPath(new URL("../../", import.meta.url)));
const adoptionPath =
  ".omx/performance/backend/rust-rewrite-20261113/p2/operations-v5-canonical-adoption-v1.json";
const adoptionSha =
  "c4b2d657c256caf01d953c8a0e8649ca5e24693280786e1d5f83cd66599feb09";
const operationPath = "tests/fixtures/backend-operations/inventory.json";
const casePath = "tests/fixtures/backend-operations/node-case-reviews.json";
const effectPath = "server/contracts/backendEffects.ts";
const rendererDirectory = "server/ssr/renderer/";
const additions = [
  "process.ts",
  "protocol.ts",
  "rendererProcess.test.ts",
  "rendererProcess.ts",
  "testProcessEntry.ts",
  "testRendererArtifact.ts",
].map((name) => rendererDirectory + name);

// bind raw bytes without following a repository leaf or parent symlink
function read(relative, limit = 4_194_304) {
  const filename = path.resolve(root, relative);
  assert.equal(path.relative(root, filename), relative);
  assert.equal(realpathSync(filename), filename);
  const stat = statSync(filename);
  assert.ok(stat.isFile() && stat.size <= limit);
  const bytes = readFileSync(filename);
  assert.equal(bytes.length, stat.size);
  return bytes;
}

// compare identifiers without relying on ambient locale
const hash = (bytes) => createHash("sha256").update(bytes).digest("hex");
const keySet = (value) => Object.keys(value).sort();

// copy each row before removing one generation's evidence annotation
function semanticRows(rows, evidenceKey) {
  return Object.fromEntries(
    Object.entries(rows).map(([id, source]) => {
      const row = { ...source };
      delete row[evidenceKey];
      return [id, row];
    })
  );
}

// remove only identities appended by the applicable evidence builder
function semanticFacts(inventory) {
  const values = { ...inventory };
  for (const key of [
    "operationCoverage",
    "formatVersion",
    "manifestVersion",
    "semanticHash",
    "operationCoverageReceipt",
    "nodeCaseReviewReceipt",
  ]) {
    delete values[key];
  }
  return values;
}

// recheck every adopted file without replacing or granting authority to it
function verifyAdopted() {
  const raw = read(adoptionPath);
  assert.equal(hash(raw), adoptionSha);
  const adoption = JSON.parse(raw);
  assert.equal(adoption.p2_complete, false);
  assert.equal(adoption.execution_authorized, false);
  assert.equal(adoption.storage_admitted, false);
  // preserve the same exact baseline file list, bytes and modes
  for (const [relative, expected] of Object.entries(adoption.canonical_files)) {
    const mode = statSync(path.join(root, relative)).mode & 0o7777;
    assert.equal(
      mode.toString(8).padStart(4, "0"),
      adoption.canonical_modes[relative]
    );
    assert.equal(hash(read(relative)), expected, relative);
  }
  return adoption;
}

// expose only pinned generator functions in an in-memory module, never its writer
async function scanner(relative, imports, expose, footer = null) {
  let source = read(relative).toString("utf8");
  // resolve only known scanner dependencies, never application modules
  for (const [name, url] of imports) {
    const marker = `from ${JSON.stringify(name)};`;
    assert.equal(source.split(marker).length, 2, name);
    source = source.replace(marker, `from ${JSON.stringify(url)};`);
  }
  // the effects generator has an unconditional CLI footer; keep it out of this module
  if (footer !== null) {
    assert.equal(source.split(footer).length, 2);
    source = source.split(footer)[0];
    source = source.replace(
      "path.dirname(fileURLToPath(import.meta.url)),",
      `${JSON.stringify(path.join(root, "scripts"))},`
    );
  }
  const inline = `${source}\nexport { ${expose} };\n`;
  return import(
    `data:text/javascript;base64,${Buffer.from(inline).toString("base64")}`
  );
}

// classify the two renderer-local effects without importing server shutdown semantics
function rendererEffects() {
  const runtime = {
    cancellation: "this callback has no cancellation operation",
    dbCommitBoundary:
      "none; the pure renderer does not own a database transaction",
    effectClass: "naturally-idempotent",
    id: "effect.process.retained-ssr-renderer-status",
    evidence: [`${rendererDirectory}process.ts`],
    fenceTokenPropagation:
      "none; this assignment affects only the current child",
    idempotencyKeyScope:
      "assignment of failure exitCode to the same renderer child",
    initiationBoundary:
      "retained pure renderer child fails to load its explicit artifact or complete IPC",
    kind: "process",
    lease: "none; no scheduler or application lease",
    manualReconciliation:
      "inspect only sanitized child stderr and exact wait status",
    ordering:
      "sanitized stderr before setting the renderer child's failure exit status",
    operationIds: [],
    outcomeCertainty: "certain-after-return",
    owner: "rust-backend",
    parityTests: [`${rendererDirectory}rendererProcess.test.ts`],
    quarantine: "no application state is quarantined by this callback",
    recovery:
      "child retirement and any replacement belong to the separate Rust supervisor",
    retry: "no retry or render replay from this callback",
    shutdown:
      "setting exitCode does not terminate immediately or prove pipe or process retirement",
    slice: "ssr-renderer-supervision",
    sourceBindings: [
      {
        path: `${rendererDirectory}process.ts`,
        symbols: ["catch callback"],
        kinds: ["process-termination"],
      },
    ],
    takeover:
      "none; the callback neither transfers ownership nor claims successor readiness",
    target: "retained Node-only renderer child supervised by Rust",
    timeout: "no internal timer in the failure-status callback",
  };
  const verification = {
    cancellation:
      "the test helper does not implement cancellation of a pending child",
    dbCommitBoundary: "none; only the fixture artifact and pipes are used",
    effectClass: "at-least-once-ambiguous",
    id: "effect.process.ssr-renderer-verification",
    evidence: [`${rendererDirectory}rendererProcess.test.ts`],
    fenceTokenPropagation:
      "none; the fixture owns only the direct child handle it created",
    idempotencyKeyScope:
      "none; each invocation creates a fresh synthetic child",
    initiationBoundary:
      "explicit standalone fixture test, never a production route or scheduled job",
    kind: "process",
    lease: "none",
    manualReconciliation:
      "a missing close event is incomplete evidence for this invocation",
    operationIds: [],
    ordering:
      "spawn the fixed test renderer, end stdin after framed writes, await its close and collected stdio",
    outcomeCertainty: "unknown-after-handoff",
    owner: "rust-backend",
    parityTests: [`${rendererDirectory}rendererProcess.test.ts`],
    quarantine: "no production state or external effects to quarantine",
    recovery:
      "external checker retires its private fixture namespace; the helper does not restart",
    retry: "no automatic fixture retry",
    shutdown:
      "test failure sets the standalone runner's exitCode; child retirement is observed separately",
    slice: "verification-only",
    sourceBindings: [
      {
        path: `${rendererDirectory}rendererProcess.test.ts`,
        symbols: ["runChild"],
        kinds: ["process"],
      },
      {
        path: `${rendererDirectory}rendererProcess.test.ts`,
        symbols: ["catch callback"],
        kinds: ["process-termination"],
      },
    ],
    takeover:
      "none; the next invocation does not take ownership of an earlier fixture child",
    target: "isolated synthetic Node child and standalone test exit status",
    timeout:
      "no deadline in runChild; external fixture runs have their own bound",
  };
  return [runtime, verification];
}

// compare the exact hashed whole-tree membership against the accepted predecessor
function sourceDelta(oldEntries, observedEntries, digestKey) {
  const old = Object.fromEntries(
    oldEntries.map((entry) => [entry.path, entry[digestKey]])
  );
  const next = Object.fromEntries(
    observedEntries.map((entry) => [entry.path, entry[digestKey]])
  );
  const added = keySet(next).filter((name) => !Object.hasOwn(old, name));
  const removed = keySet(old).filter((name) => !Object.hasOwn(next, name));
  const changed = keySet(old).filter(
    (name) => Object.hasOwn(next, name) && old[name] !== next[name]
  );
  return { added, removed, changed };
}

// compare live-checkout discovery without substituting raw test evidence
async function preview() {
  assert.equal(process.argv.length, 2);
  assert.equal(process.version, "v24.16.0");
  const adoption = verifyAdopted();
  const old = JSON.parse(read(operationPath));
  const reviews = JSON.parse(read(casePath));
  assert.equal(adoption.manifest, old.manifestVersion);
  const rendererPins = additions.map((name) => [name, hash(read(name))]);
  const typescript = import.meta.resolve("typescript");
  const modules = await Promise.all([
    scanner(
      "scripts/inventory-backend-operations.mjs",
      [
        ["typescript", typescript],
        ["prettier", import.meta.resolve("prettier")],
        [
          "./backend-operation-case-evidence.mjs",
          pathToFileURL(
            path.join(root, "scripts/backend-operation-case-evidence.mjs")
          ).href,
        ],
      ],
      "discoverOperationFacts"
    ),
    scanner(
      "scripts/inventory-backend-effects.mjs",
      [["typescript", typescript]],
      "loadLedger, reconcileEffects, hashReviewedSources",
      "\n// report actionable failures\ntry {\n  main();\n"
    ),
    import("../../scripts/backend-operation-case-evidence.mjs"),
    import("../../scripts/inventory-shared-types.mjs"),
  ]);
  const [operations, effects, cases, shared] = modules;
  const facts = operations.discoverOperationFacts(root);
  const { hashCanonical } = operations;
  const expected = { added: additions, removed: [], changed: [] };
  const executableSources = sourceDelta(
    old.sourceDiscovery.compositionSources,
    facts.sourceDiscovery.compositionSources,
    "sha256"
  );
  assert.deepEqual(executableSources, expected);
  const currentSourceHashes = effects.hashReviewedSources(root);
  const sourceReview = sourceDelta(
    JSON.parse(
      read("tests/fixtures/backend-effects/reviewed-source-hashes.json")
    ).sourceHashes,
    currentSourceHashes,
    "hash"
  );
  assert.deepEqual(sourceReview, expected);
  // both scanners and the draft source receipt must observe the same bytes
  for (const [name, digest] of rendererPins) {
    assert.equal(
      facts.sourceDiscovery.compositionSources.find((row) => row.path === name)
        ?.sha256,
      digest
    );
    assert.equal(
      currentSourceHashes.find((row) => row.path === name)?.hash,
      digest
    );
  }
  const { sourceDiscovery: currentDiscovery, ...currentFacts } =
    semanticFacts(facts);
  const { sourceDiscovery: previousDiscovery, ...previousFacts } =
    semanticFacts(old);
  assert.deepEqual(currentFacts, previousFacts);
  // leave only source membership outside the semantic discovery equality check
  const stableDiscovery = (value) =>
    Object.fromEntries(
      Object.entries(value).filter(([key]) => key !== "compositionSources")
    );
  assert.deepEqual(
    stableDiscovery(currentDiscovery),
    stableDiscovery(previousDiscovery)
  );
  const prior = semanticRows(
    old.operationCoverage.operations,
    "currentNodeCases"
  );
  const next = semanticRows(
    facts.operationCoverage.operations,
    "currentTsTests"
  );
  assert.equal(hashCanonical(prior), hashCanonical(next));
  assert.deepEqual(keySet(reviews.operations), keySet(next));

  const ledger = effects.loadLedger(root);
  const draft = rendererEffects();
  const reference = ledger.effects.find(
    ({ id }) => id === "effect.process.runtime-termination"
  );
  assert.ok(reference);
  // use the existing row shape without copying its semantics into the draft
  for (const local of draft) assert.deepEqual(keySet(local), keySet(reference));
  const bindings = draft
    .flatMap(({ sourceBindings }) =>
      sourceBindings.flatMap(({ path: file, symbols, kinds }) =>
        symbols.flatMap((symbol) =>
          kinds.map((kind) => `${file}#${symbol}#${kind}`)
        )
      )
    )
    .sort();
  const discovered = effects.reconcileEffects(root, ledger);
  assert.deepEqual(discovered.staleBindings, []);
  assert.deepEqual(
    discovered.unclassified
      .map(({ path: file, symbol, kind }) => `${file}#${symbol}#${kind}`)
      .sort(),
    bindings
  );
  const draftLedger = { ...ledger, effects: [...ledger.effects, ...draft] };
  const reconciled = effects.reconcileEffects(root, draftLedger);
  assert.deepEqual(reconciled.unclassified, []);
  assert.deepEqual(reconciled.staleBindings, []);
  // a draft policy rebind removes only reverse operation links, like the real generator
  const projection = {
    effects: draftLedger.effects.map(({ operationIds, ...effect }) => {
      assert.ok(Array.isArray(operationIds));
      return effect;
    }),
    exclusions: draftLedger.exclusions,
    formatVersion: draftLedger.formatVersion,
  };
  facts.effectPolicyReceipt = {
    effectCount: projection.effects.length,
    exclusionCount: projection.exclusions.length,
    sha256: hashCanonical(projection),
    source: `${effectPath}:backendEffectInventory excluding operationIds`,
  };
  const proposal = hashCanonical({
    format: "ferry-fyi-operation-case-subject-v1",
    facts: semanticFacts(facts),
    operations: next,
  });
  const built = cases.buildCaseBoundInventory(
    facts,
    {
      ...reviews,
      operationProjectionSha256: proposal,
    },
    (name) => read(name, 262_144),
    hashCanonical
  );
  assert.equal(built.nodeCaseReviewReceipt.operationCount, 202);
  assert.equal(built.nodeCaseReviewReceipt.referenceCount, 231);

  const sharedCandidate = shared.runSharedInventory();
  const sharedOld = JSON.parse(
    read("docs/backend-inventory/shared-contract-inventory.json")
  );
  assert.deepEqual(sharedCandidate.inventory.counts, sharedOld.counts);
  assert.deepEqual(
    sharedCandidate.inventory.sourceFiles,
    sharedOld.sourceFiles
  );
  assert.deepEqual(sharedCandidate.inventory.rawJson, sharedOld.rawJson);
  assert.deepEqual(sharedCandidate.errors, [
    "Inventory bytes are stale: docs/backend-inventory/shared-contract-inventory.json; run --update and review the diff.",
    "Inventory documentation is stale: docs/backend-inventory/shared-contracts.md; run --update.",
  ]);
  // only renderer consumer evidence may differ from the sealed shared inventory
  const sharedChanged = [];
  for (const [index, row] of sharedCandidate.inventory.bindings.entries()) {
    const previous = sharedOld.bindings[index];
    assert.equal(row.id, previous.id);
    const { usageEvidence: usage, ...rest } = row;
    const { usageEvidence: previousUsage, ...priorRest } = previous;
    assert.deepEqual(rest, priorRest);
    if (hashCanonical(usage) !== hashCanonical(previousUsage)) {
      assert.ok(row.id.startsWith("shared/contracts/ssrRenderer.ts#"));
      assert.deepEqual(
        {
          ...usage,
          server: usage.server.filter(
            (item) => !item.startsWith(rendererDirectory)
          ),
        },
        previousUsage
      );
      sharedChanged.push(row.id);
    }
  }
  assert.equal(sharedChanged.length, 4);
  assert.deepEqual(
    additions.map((name) => [name, hash(read(name))]),
    rendererPins
  );
  verifyAdopted();
  // report source-bound draft evidence, never a reviewed or executed manifest
  process.stdout.write(
    `${JSON.stringify({
      schema: "ferry-p2-renderer-reconciliation-without-adoption-v1",
      authority: false,
      executionAuthorized: false,
      adopted: old.manifestVersion,
      candidate: built.manifestVersion,
      candidateOperationProjectionSha256: proposal,
      sourceReviewPending: rendererPins,
      operationRowsUnchanged: built.nodeCaseReviewReceipt.operationCount,
      caseSourcesAndTitlesRevalidated:
        built.nodeCaseReviewReceipt.referenceCount,
      effectBindings: bindings,
      proposedEffects: draft.map(({ id, slice, target }) => ({
        id,
        slice,
        target,
      })),
      sharedChanged,
      sharedCandidateHash: sharedCandidate.inventory.contentHash,
      needsIndependentReview: true,
    })}\n`
  );
}

await preview();
