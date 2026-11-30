import assert from "node:assert/strict";
import { spawnSync } from "node:child_process";
import fs from "node:fs";
import path from "node:path";
import test from "node:test";
import { fileURLToPath } from "node:url";

import { generateSsrDocumentContractSource } from "./generate-ssr-document-contract.mjs";

const REPOSITORY_ROOT = path.resolve(
  path.dirname(fileURLToPath(import.meta.url)),
  "../.."
);
const SOURCE = fs.readFileSync(
  path.join(REPOSITORY_ROOT, "shared/contracts/ssrDocument.ts"),
  "utf8"
);
const PINNED_RUSTC = "/home/linuxbrew/.linuxbrew/Cellar/rust/1.97.1/bin/rustc";
const fixtureRoots = [];

// write one bounded compiler root in private memory
function writeFixture(source = SOURCE) {
  const root = fs.mkdtempSync(path.join("/dev/shm", "ferry-ssr-document-"));
  fixtureRoots.push(root);
  const sourcePath = path.join(root, "ssrDocument.ts");
  fs.writeFileSync(sourcePath, source);
  return { root, sourcePath };
}

// compile and execute one generated rust byte harness
function runRustParity(fixture, generated, body) {
  const generatedPath = path.join(
    fixture.root,
    "generated_document_contract.rs"
  );
  const harnessPath = path.join(fixture.root, "document_contract_parity.rs");
  const binaryPath = path.join(fixture.root, "document_contract_parity");
  fs.writeFileSync(generatedPath, generated);
  fs.writeFileSync(
    harnessPath,
    `#![forbid(unsafe_code)]
#[path = "generated_document_contract.rs"]
mod generated;
use generated::*;

#[test]
fn generated_document_bytes_and_modes_match() {
${body}
}
`
  );
  const compiled = spawnSync(
    PINNED_RUSTC,
    [
      "--edition",
      "2024",
      "-D",
      "warnings",
      "--test",
      harnessPath,
      "-o",
      binaryPath,
    ],
    { encoding: "utf8" }
  );
  // surface the exact compiler rejection
  if (compiled.status !== 0) {
    throw new Error(compiled.stderr || compiled.stdout);
  }
  const executed = spawnSync(binaryPath, ["--quiet"], { encoding: "utf8" });
  // surface the exact parity rejection
  if (executed.status !== 0) {
    throw new Error(executed.stderr || executed.stdout);
  }
}

// remove only bounded compiler fixtures
test.after(() => {
  // clean every owned temporary root
  for (const root of fixtureRoots) {
    fs.rmSync(root, { force: true, recursive: true });
  }
});

// prove source locations never enter generated output
test("generation is path independent", () => {
  assert.equal(
    generateSsrDocumentContractSource(writeFixture()),
    generateSsrDocumentContractSource(writeFixture())
  );
});

// preserve exact public DOM strings and complete ordered mode projections
test("generation preserves SSR document protocol types", () => {
  const generated = generateSsrDocumentContractSource(writeFixture());
  assert.match(
    generated,
    /PUBLIC_SSR_DOCUMENT_MODE_ATTRIBUTE: &str = "data-ferry-fyi-render-mode";/
  );
  assert.match(
    generated,
    /PUBLIC_SSR_SNAPSHOT_SCRIPT_ID: &str = "ferry-fyi-public-ssr-snapshot";/
  );
  assert.match(generated, /pub enum PublicSsrDocumentMode \{/);
  assert.match(generated, /Self::Snapshot => "snapshot",/);
  assert.match(
    generated,
    /PUBLIC_SSR_DOCUMENT_MODES: \[PublicSsrDocumentMode; 5\]/
  );
  assert.match(generated, /pub enum PublicSsrMarkerMode \{/);
  assert.match(
    generated,
    /PUBLIC_SSR_MARKER_MODES: \[PublicSsrMarkerMode; 4\]/
  );
  const markerEnum = generated.match(
    /pub enum PublicSsrMarkerMode \{(?<body>[\s\S]*?)\n\}/
  );
  assert.ok(markerEnum?.groups);
  assert.doesNotMatch(markerEnum.groups.body, /Snapshot/);
});

// prove generated rust retains exact bytes, order, and four-mode marker range
test("compiled rust preserves SSR document bytes and marker exclusion", () => {
  const fixture = writeFixture();
  const generated = generateSsrDocumentContractSource(fixture);
  runRustParity(
    fixture,
    generated,
    `    assert_eq!(SSR_DOCUMENT_SCHEMA_SHA256.len(), 64);
    assert_eq!(SSR_DOCUMENT_SOURCE_SHA256.len(), 64);
    assert_eq!(PUBLIC_SSR_DOCUMENT_MODE_ATTRIBUTE.as_bytes(), b"data-ferry-fyi-render-mode");
    assert_eq!(PUBLIC_SSR_SNAPSHOT_SCRIPT_ID.as_bytes(), b"ferry-fyi-public-ssr-snapshot");
    assert_eq!(PUBLIC_SSR_DOCUMENT_MODES.len(), 5);
    assert_eq!(PUBLIC_SSR_DOCUMENT_MODES.map(PublicSsrDocumentMode::as_str), ["snapshot", "private", "callback", "disabled", "failure"]);
    assert_eq!(PUBLIC_SSR_MARKER_MODES.len(), 4);
    assert_eq!(PUBLIC_SSR_MARKER_MODES.map(PublicSsrMarkerMode::as_str), ["private", "callback", "disabled", "failure"]);`
  );
});

// reject widened, reordered, or mutable mode tuples
test("generation rejects SSR document mode tuple drift", () => {
  const canonical = `export const PUBLIC_SSR_DOCUMENT_MODES = [
  "snapshot",
  "private",
  "callback",
  "disabled",
  "failure",
] as const;`;
  const replacements = [
    canonical.replace('  "failure",', '  "failure",\n  "preview",'),
    canonical.replace(
      '  "snapshot",\n  "private",',
      '  "private",\n  "snapshot",'
    ),
    canonical.replace("] as const;", "] as any;"),
    canonical.replace("export const", "export let"),
  ];
  // reject each completeness, ordering, assertion, and mutability drift
  for (const replacement of replacements) {
    const source = SOURCE.replace(canonical, replacement);
    assert.throws(
      () => generateSsrDocumentContractSource(writeFixture(source)),
      /PUBLIC_SSR_DOCUMENT_MODES: expected/
    );
  }
});

// reject a public mode alias widened beyond its compiler-bound tuple
test("generation rejects widened SSR document mode aliases", () => {
  const source = SOURCE.replace(
    "(typeof PUBLIC_SSR_DOCUMENT_MODES)[number]",
    '(typeof PUBLIC_SSR_DOCUMENT_MODES)[number] | "preview"'
  );
  assert.throws(
    () => generateSsrDocumentContractSource(writeFixture(source)),
    /PublicSsrDocumentMode: expected/
  );
});

// reject unsafe DOM lexical bytes before exact spelling drift
test("generation rejects unsafe SSR DOM literals", () => {
  const unsafeAttribute = SOURCE.replace(
    '"data-ferry-fyi-render-mode"',
    '"data-ferry-fyi-render-mode onload"'
  );
  assert.throws(
    () => generateSsrDocumentContractSource(writeFixture(unsafeAttribute)),
    /PUBLIC_SSR_DOCUMENT_MODE_ATTRIBUTE: unsafe DOM lexical value/
  );
  const unsafeScriptId = SOURCE.replace(
    '"ferry-fyi-public-ssr-snapshot"',
    '"ferry fyi public ssr snapshot"'
  );
  assert.throws(
    () => generateSsrDocumentContractSource(writeFixture(unsafeScriptId)),
    /PUBLIC_SSR_SNAPSHOT_SCRIPT_ID: unsafe DOM lexical value/
  );
});

// reject safe-looking changes to reviewed public protocol spellings
test("generation rejects changed SSR DOM protocol literals", () => {
  const attribute = SOURCE.replace(
    '"data-ferry-fyi-render-mode"',
    '"data-ferry-fyi-mode"'
  );
  assert.throws(
    () => generateSsrDocumentContractSource(writeFixture(attribute)),
    /PUBLIC_SSR_DOCUMENT_MODE_ATTRIBUTE: expected/
  );
  const scriptId = SOURCE.replace(
    '"ferry-fyi-public-ssr-snapshot"',
    '"ferry-fyi-ssr-snapshot"'
  );
  assert.throws(
    () => generateSsrDocumentContractSource(writeFixture(scriptId)),
    /PUBLIC_SSR_SNAPSHOT_SCRIPT_ID: expected/
  );
});

// retain the existing callable only as a compiler-classified node boundary
test("generation rejects changed SSR document mode callable signatures", () => {
  const source = SOURCE.replace(
    "): value is PublicSsrDocumentMode =>",
    "): boolean =>"
  );
  assert.throws(
    () => generateSsrDocumentContractSource(writeFixture(source)),
    /isPublicSsrDocumentMode: expected one const Node-only/
  );
});

// reject new exports until this complete file projection classifies them
test("generation rejects unclassified SSR document exports", () => {
  const source = `${SOURCE}\nexport const PUBLIC_SSR_EXTRA = "extra";\n`;
  assert.throws(
    () => generateSsrDocumentContractSource(writeFixture(source)),
    /SSR document contract: expected exports/
  );
});

// retain source provenance independently of the validated schema
test("source provenance changes independently of schema", () => {
  const original = generateSsrDocumentContractSource(writeFixture());
  const mutated = generateSsrDocumentContractSource(
    writeFixture(`${SOURCE}\n// provenance mutation\n`)
  );
  assert.notEqual(mutated, original);
  assert.match(mutated, /SSR_DOCUMENT_SOURCE_SHA256/);
});
