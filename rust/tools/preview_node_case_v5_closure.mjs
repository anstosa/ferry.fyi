import assert from "node:assert/strict";
import { Buffer } from "node:buffer";
import { createHash } from "node:crypto";
import { existsSync, readFileSync, realpathSync, statSync } from "node:fs";
import path from "node:path";
import process from "node:process";
import { fileURLToPath, URL } from "node:url";

import { verifyV5Boot } from "./node_case_v5_boot.mjs";
import { verifyV5Effects } from "./node_case_v5_effects.mjs";
import { verifyV5Primary } from "./node_case_v5_primary.mjs";
import { verifyV5Shared } from "./node_case_v5_shared.mjs";

const root = realpathSync(fileURLToPath(new URL("../../", import.meta.url)));
const evidence = ".omx/performance/backend/rust-rewrite-20261113/p2";
const staticPin =
  "70d4b4549f9932cae3c700446fc33b30b138d0c702ada720abe33b05ac47035c";
const previewPin =
  "6cf68396b3a559cf1af0382fcc569c08b841518dff3aad15de12f93852e94832";
const portablePath = "tests/fixtures/backend-operations/node-case-reviews.json";
const maxPacket = 8_388_608;
const changed = [
  "docs/backend-inventory/effects.json",
  "docs/backend-inventory/operation-coverage.json",
  "docs/backend-inventory/operations.md",
  "docs/backend-inventory/persistence-effects.md",
  "docs/backend-inventory/shared-contract-inventory.json",
  "docs/backend-inventory/shared-contracts.md",
  "scripts/backend-operation-case-evidence.mjs",
  "scripts/inventory-backend-operations.mjs",
  "shared/contracts/backendOperations.ts",
  "tests/fixtures/backend-effects/reviewed-source-hashes.json",
  "tests/fixtures/backend-operations/inventory.json",
  portablePath,
  "tests/scripts/backend-job-eligibility.check.mjs",
  "tests/scripts/backend-operations-inventory.test.ts",
  "tests/shared/backend-operations.test.ts",
];
const unchangedRendered = "docs/backend-inventory/persistence.json";

// hash exact input and output identities
const sha256 = (value) => createHash("sha256").update(value).digest("hex");

// admit one pinned local file without traversing indirect paths
function read(relative, expected) {
  const target = path.join(root, relative);
  assert.equal(realpathSync(target), target, relative);
  const stat = statSync(target);
  assert.ok(stat.isFile() && stat.size <= 4_194_304, relative);
  const raw = readFileSync(target);
  assert.equal(raw.length, stat.size, relative);
  assert.equal(sha256(raw), expected, relative);
  return raw.toString("utf8");
}

// merge disjoint outputs and require an exact changed-file allowlist
function collect(staticFiles, ...renders) {
  const sources = {};
  // preserve distinct ownership across primary and downstream generators
  for (const render of renders) {
    // reject duplicates rather than taking the last writer
    for (const [relative, text] of Object.entries(render.outputs)) {
      assert.equal(Object.hasOwn(sources, relative), false, relative);
      assert.equal(typeof text, "string", relative);
      sources[relative] = text;
    }
  }
  assert.deepEqual(
    Object.keys(sources).sort(),
    [...changed, unchangedRendered].sort()
  );
  const outputPins = {};
  // require the unchanged persistence file to match exactly
  for (const [relative, text] of Object.entries(sources).sort()) {
    const digest = sha256(text);
    assert.equal(
      digest === staticFiles[relative],
      relative === unchangedRendered,
      relative
    );
    outputPins[relative] = { bytes: Buffer.byteLength(text), sha256: digest };
  }
  return { sources, outputPins };
}

// assemble a deterministic receipt and optionally stream the fixed test packet
async function main() {
  const args = process.argv.slice(2);
  assert.ok(args.length === 0 || (args.length === 1 && args[0] === "--packet"));
  assert.equal(process.version, "v24.16.0");
  assert.equal(process.permission?.has("fs.write", root), false);
  assert.equal(process.permission.has("child"), false);
  const adopted = JSON.parse(
    read(
      `${evidence}/operations-v4-canonical-static-current-v1.json`,
      staticPin
    )
  );
  const preview = JSON.parse(
    read(`${evidence}/operations-v5-node-case-preview-v2.json`, previewPin)
  );
  const staticFiles = adopted.canonical_files;
  assert.equal(Object.keys(staticFiles).length, 21);
  assert.equal(preview.authority, false);
  assert.equal(existsSync(path.join(root, portablePath)), false);
  assert.equal(
    existsSync(path.join(root, "scripts/backend-operation-case-evidence.mjs")),
    false
  );
  // verify all canonical inputs before staging the successor in memory
  for (const [relative, digest] of Object.entries(staticFiles))
    read(relative, digest);
  const readPinned = (relative) =>
    read(
      relative,
      staticFiles[relative] ??
        preview.inputs[relative] ??
        preview.provenance.transformers[relative]
    );
  const primary = await verifyV5Primary(root, readPinned, preview);
  const { contractText, inventory } = primary;
  // serialize bridges that install temporary virtual file adapters
  const effects = await verifyV5Effects(root, contractText);
  const shared = await verifyV5Shared(root, contractText);
  const boot = await verifyV5Boot(
    root,
    contractText,
    inventory.manifestVersion
  );
  const { sources, outputPins } = collect(
    staticFiles,
    primary,
    effects,
    shared,
    boot
  );
  const transformers = {};
  // record exact source identities for this bounded transformation
  for (const name of [
    "audit_node_cases.mjs",
    "node_case_inventory.mjs",
    ...["primary", "effects", "shared", "boot"].map(
      (name) => `node_case_v5_${name}.mjs`
    ),
    "preview_node_case_v5_closure.mjs",
  ]) {
    const relative = `rust/tools/${name}`;
    transformers[relative] = sha256(readFileSync(path.join(root, relative)));
  }
  // revalidate the adopted inputs after every bridge is finished
  for (const [relative, digest] of Object.entries(staticFiles))
    read(relative, digest);
  const receipt = {
    schema: "ferry-fyi-node-case-static-closure-preview-v1",
    predecessorPin: staticPin,
    primaryPreviewPin: previewPin,
    manifestVersion: inventory.manifestVersion,
    caseReview: inventory.nodeCaseReviewReceipt,
    transformers,
    outputs: outputPins,
    effects: effects.evidence,
    shared: shared.evidence,
    boot: boot.evidence,
    adoptedInputsUnchanged: true,
    authority: false,
  };
  const raw = `${JSON.stringify(args.length ? { receipt, sources } : receipt)}\n`;
  assert.ok(Buffer.byteLength(raw) <= maxPacket);
  process.stdout.write(raw);
}

try {
  await main();
} catch (error) {
  // avoid dumping entire in-memory modules in diagnostic stack frames
  process.stderr.write(`${String(error.message ?? error).slice(0, 2000)}\n`);
  process.exitCode = 1;
}
