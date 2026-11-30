import assert from "node:assert/strict";
import { spawnSync } from "node:child_process";
import fs from "node:fs";
import path from "node:path";
import test from "node:test";
import { fileURLToPath } from "node:url";

import {
  generateSsrRendererContractSource,
  generateSsrRendererDataSource,
} from "./generate-ssr-renderer-contract.mjs";

const ROOT = path.resolve(
  path.dirname(fileURLToPath(import.meta.url)),
  "../.."
);
const SOURCE = fs.readFileSync(
  path.join(ROOT, "shared/contracts/ssrRenderer.ts"),
  "utf8"
);
const PROTOCOL_SOURCE = fs.readFileSync(
  path.join(ROOT, "server/ssr/renderer/protocol.ts"),
  "utf8"
);
const OPERATIONS_SOURCE = fs.readFileSync(
  path.join(ROOT, "shared/contracts/backendOperations.ts"),
  "utf8"
);
const OPERATION_MANIFEST_VERSION = OPERATIONS_SOURCE.match(
  /BACKEND_OPERATIONS_MANIFEST_VERSION\s*=\s*"([^"]+)"/
)?.[1];
const GENERATED_PATH = path.join(
  ROOT,
  "rust/src/ssr/generated_renderer_contract.rs"
);
const RUSTC = "/home/linuxbrew/.linuxbrew/Cellar/rust/1.97.1/bin/rustc";
const fixtureRoots = [];

// write one bounded compiler root in memory
function writeFixture(source = SOURCE) {
  const root = fs.mkdtempSync(path.join("/dev/shm", "ferry-ssr-renderer-"));
  fixtureRoots.push(root);
  const sourcePath = path.join(root, "ssrRenderer.ts");
  fs.writeFileSync(sourcePath, source);
  return { root, sourcePath };
}

// write one bounded startup-protocol source beside an existing fixture
function writeProtocolFixture(fixture, source = PROTOCOL_SOURCE) {
  const protocolSourcePath = path.join(fixture.root, "protocol.ts");
  fs.writeFileSync(protocolSourcePath, source);
  return { ...fixture, protocolSourcePath };
}

// write one bounded backend-operations identity source beside a fixture
function writeOperationsFixture(fixture, source = OPERATIONS_SOURCE) {
  const operationsSourcePath = path.join(fixture.root, "backendOperations.ts");
  fs.writeFileSync(operationsSourcePath, source);
  return { ...fixture, operationsSourcePath };
}

// compile and execute one generated Rust schema and envelope harness
function runRustParity(fixture, generated) {
  const generatedPath = path.join(
    fixture.root,
    "generated_renderer_contract.rs"
  );
  const harnessPath = path.join(fixture.root, "renderer_contract_parity.rs");
  const binaryPath = path.join(fixture.root, "renderer-contract-parity");
  fs.writeFileSync(generatedPath, generated);
  fs.writeFileSync(
    harnessPath,
    `#![forbid(unsafe_code)]
#[path = "generated_renderer_contract.rs"]
mod generated;
use generated::*;

#[test]
fn generated_renderer_schema_builds_the_exact_input_envelope() {
    assert_eq!(SSR_RENDERER_CONTRACT_SOURCE_SHA256.len(), 64);
    assert_eq!(SSR_RENDERER_PROTOCOL_SOURCE_SHA256.len(), 64);
    assert_eq!(SSR_RENDERER_CONTRACT_SCHEMA_SHA256.len(), 64);
    assert_eq!(PUBLIC_SSR_RENDERER_ARTIFACT_VERSION, 1);
    assert_eq!(SSR_RENDERER_PROTOCOL_VERSION, 1);
    assert_eq!(PUBLIC_SSR_RENDER_DOCUMENT_MODE, "snapshot");
    assert!(PUBLIC_SSR_RENDERER_CALLABLE_CLASSIFICATION.contains("Node-only"));
    assert!(PUBLIC_SSR_RENDERER_SNAPSHOT_BOUNDARY.contains("OwnedValidatedSnapshot"));
    assert_eq!(PUBLIC_SSR_RENDER_INPUT_FIELDS.map(|field| field.name), ["renderedAt", "requestUrl", "seoBaseUrl", "seoHost", "seoPathname", "snapshot", "template"]);
    assert_eq!(PUBLIC_SSR_RENDER_INPUT_FIELDS[5].kind, SsrRendererFieldKind::ValidatedSnapshotJson);
    assert_eq!(PUBLIC_SSR_RENDER_RESULT_FIELDS.map(|field| field.name), ["html", "mode"]);
    assert_eq!(PUBLIC_SSR_RENDER_RESULT_FIELDS[1].kind, SsrRendererFieldKind::SnapshotMode);
    let values: [&[u8]; 7] = [b"17", br#""https://ferry.fyi/about""#, br#""https://ferry.fyi""#, br#""ferry.fyi""#, br#""/about""#, br#"{"version":6}"#, br#""<html></html>""#];
    let mut envelope = Vec::new();
    for (fragment, value) in PUBLIC_SSR_RENDER_INPUT_JSON_FRAGMENTS[..7].iter().zip(values) {
        envelope.extend_from_slice(fragment);
        envelope.extend_from_slice(value);
    }
    envelope.extend_from_slice(PUBLIC_SSR_RENDER_INPUT_JSON_FRAGMENTS[7]);
    assert_eq!(envelope, br#"{"renderedAt":17,"requestUrl":"https://ferry.fyi/about","seoBaseUrl":"https://ferry.fyi","seoHost":"ferry.fyi","seoPathname":"/about","snapshot":{"version":6},"template":"<html></html>"}"#);
    let mut ready = Vec::new();
    ready.extend_from_slice(SSR_RENDERER_READY_JSON_FRAGMENTS[0]);
    ready.extend_from_slice(b"p8-test-build");
    ready.extend_from_slice(SSR_RENDERER_READY_JSON_FRAGMENTS[1]);
    ready.extend_from_slice(${JSON.stringify(OPERATION_MANIFEST_VERSION)}.as_bytes());
    ready.extend_from_slice(SSR_RENDERER_READY_JSON_FRAGMENTS[2]);
    assert_eq!(ready, format!(r#"{{"artifactVersion":1,"buildIdentity":"p8-test-build","kind":"ready","operationManifestVersion":"{}","protocolVersion":1}}"#, ${JSON.stringify(OPERATION_MANIFEST_VERSION)}).as_bytes());
}
`
  );
  const compiled = spawnSync(
    RUSTC,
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
  // surface the exact pinned compiler rejection
  if (compiled.status !== 0) {
    throw new Error(compiled.stderr || compiled.stdout);
  }
  const executed = spawnSync(binaryPath, ["--quiet"], { encoding: "utf8" });
  // surface the exact generated-envelope failure
  if (executed.status !== 0) {
    throw new Error(executed.stderr || executed.stdout);
  }
}

// remove only bounded compiler fixtures owned by this test process
test.after(() => {
  // clean every temporary root even after an assertion failure
  for (const root of fixtureRoots) {
    fs.rmSync(root, { force: true, recursive: true });
  }
});

// generation depends on source bytes and schema, never temporary path names
test("generation is deterministic and path independent", () => {
  assert.equal(
    generateSsrRendererContractSource(writeFixture()),
    generateSsrRendererContractSource(writeFixture())
  );
});

// compiler-generated Rust preserves schema, classifications, and exact envelope order
test("compiled Rust preserves renderer schema and actual request fragments", () => {
  const fixture = writeFixture();
  const generated = generateSsrRendererContractSource(fixture);
  assert.match(generated, /PUBLIC_SSR_RENDERER_ARTIFACT_VERSION: u16 = 1;/);
  assert.match(generated, /SSR_RENDERER_PROTOCOL_VERSION: u16 = 1;/);
  assert.match(generated, /SSR_RENDERER_READY_JSON_FRAGMENTS/);
  assert.match(generated, /renderPublicSsrDocument: Node-only callable/);
  assert.match(
    generated,
    /snapshot: unknown requires existing OwnedValidatedSnapshot/
  );
  runRustParity(fixture, generated);
});

// checked-in output is the deterministic current canonical generation
test("checked-in renderer projection is current", () => {
  assert.equal(
    fs.readFileSync(GENERATED_PATH, "utf8"),
    generateSsrRendererContractSource()
  );
});

// canonical Rust serializers consume generated fragments without second field lists
test("render and ready serializers use generated ordered fragments", () => {
  const consumer = fs.readFileSync(
    path.join(ROOT, "rust/src/ssr/render_request.rs"),
    "utf8"
  );
  const generated = fs.readFileSync(GENERATED_PATH, "utf8");
  assert.match(consumer, /PUBLIC_SSR_RENDER_INPUT_JSON_FRAGMENTS/);
  assert.doesNotMatch(consumer, /const FIELDS/);
  assert.doesNotMatch(generated, /fn serialize/);
  assert.match(generated, /operationManifestVersion/);
});

// reject field reorder, widening, optionality, and unknown snapshot erosion
test("generation rejects renderer input schema drift", () => {
  const mutations = [
    SOURCE.replace("  requestUrl: string;", "  requestUrl?: string;"),
    SOURCE.replace(
      "  renderedAt: number;\n  requestUrl: string;",
      "  requestUrl: string;\n  renderedAt: number;"
    ),
    SOURCE.replace("  snapshot: unknown;", "  snapshot: string;"),
    SOURCE.replace(
      "  template: string;",
      "  template: string;\n  extra: string;"
    ),
  ];
  // each unsupported semantic change must fail before Rust generation
  for (const source of mutations) {
    assert.throws(
      () => generateSsrRendererContractSource(writeFixture(source)),
      /PublicSsrRenderDocumentInput|requestUrl|renderedAt|snapshot/
    );
  }
});

// reject result mode changes and callable signature substitutions
test("generation rejects renderer result and callable drift", () => {
  const mutations = [
    SOURCE.replace('  mode: "snapshot";', '  mode: "private";'),
    SOURCE.replace(
      "): Promise<PublicSsrRenderDocumentResult>;",
      "): PublicSsrRenderDocumentResult;"
    ),
    SOURCE.replace(
      "renderPublicSsrDocument(",
      "renderPublicSsrDocument?: ("
    ).replace(
      "): Promise<PublicSsrRenderDocumentResult>;",
      ") => Promise<PublicSsrRenderDocumentResult>;"
    ),
  ];
  // result shape and Node-only method syntax remain fail-closed
  for (const source of mutations) {
    assert.throws(
      () => generateSsrRendererContractSource(writeFixture(source)),
      /mode|renderPublicSsrDocument|typescript compiler rejected/
    );
  }
});

// same-spelled local generics must not masquerade as the built-in asynchronous Promise
test("generation rejects local Promise interface and alias shadows", () => {
  const declarations = [
    "interface Promise<T> { fake: T }",
    "type Promise<T> = { fake: T };",
  ];
  // both legal local declarations change the actual callable return semantics
  for (const declaration of declarations) {
    assert.throws(
      () =>
        generateSsrRendererContractSource(
          writeFixture(`${declaration}\n${SOURCE}`)
        ),
      /expected compiler default-library Promise/
    );
  }
});

// artifact version is independent from and never substituted for transport protocol
test("generation rejects artifact version and version-reference drift", () => {
  const mutations = [
    SOURCE.replace("= 1 as const", "= 2 as const"),
    SOURCE.replace("typeof PUBLIC_SSR_RENDERER_ARTIFACT_VERSION", "number"),
  ];
  // each version change fails at the artifact-specific boundary
  for (const source of mutations) {
    assert.throws(
      () => generateSsrRendererContractSource(writeFixture(source)),
      /ARTIFACT_VERSION|artifactVersion/
    );
  }
});

// startup protocol changes cannot silently weaken or reorder identity binding
test("generation rejects ready envelope and protocol version drift", () => {
  const mutations = [
    PROTOCOL_SOURCE.replace(
      "  buildIdentity: string;",
      "  buildIdentity?: string;"
    ),
    PROTOCOL_SOURCE.replace(
      '  kind: "ready";\n  operationManifestVersion: string;',
      '  operationManifestVersion: string;\n  kind: "ready";'
    ),
    PROTOCOL_SOURCE.replace(
      "export const SSR_RENDERER_PROTOCOL_VERSION = 1 as const;",
      "export const SSR_RENDERER_PROTOCOL_VERSION = 2 as const;"
    ),
  ];
  // each unsupported handshake mutation fails before Rust generation
  for (const protocolSource of mutations) {
    const fixture = writeProtocolFixture(writeFixture(), protocolSource);
    assert.throws(
      () => generateSsrRendererContractSource(fixture),
      /buildIdentity|kind|PROTOCOL_VERSION/
    );
  }
});

// the generated contract provenance and semantic hash follow manifest identity
test("generation binds canonical operation manifest identity", () => {
  assert.ok(OPERATION_MANIFEST_VERSION);
  const replacement = `p2-${"0".repeat(64)}`;
  const fixture = writeOperationsFixture(
    writeFixture(),
    OPERATIONS_SOURCE.replace(OPERATION_MANIFEST_VERSION, replacement)
  );
  const original = generateSsrRendererContractSource(writeFixture());
  const mutated = generateSsrRendererContractSource(fixture);
  assert.notEqual(mutated, original);
  assert.notEqual(
    original.match(
      /SSR_RENDERER_CONTRACT_SCHEMA_SHA256[^\n]*\n?\s*"([a-f0-9]+)"/
    )?.[1],
    mutated.match(
      /SSR_RENDERER_CONTRACT_SCHEMA_SHA256[^\n]*\n?\s*"([a-f0-9]+)"/
    )?.[1]
  );
  const invalid = writeOperationsFixture(
    writeFixture(),
    OPERATIONS_SOURCE.replace(OPERATION_MANIFEST_VERSION, "p2-invalid")
  );
  assert.throws(
    () => generateSsrRendererContractSource(invalid),
    /BACKEND_OPERATIONS_MANIFEST_VERSION/
  );
});

// new exports require deliberate classification rather than silent omission
test("generation rejects unclassified renderer exports", () => {
  assert.throws(
    () =>
      generateSsrRendererContractSource(
        writeFixture(`${SOURCE}\nexport const SSR_RENDERER_EXTRA = true;\n`)
      ),
    /expected exports/
  );
});

// source provenance changes independently from the validated semantic schema
test("source provenance changes independently from schema", () => {
  const original = generateSsrRendererContractSource(writeFixture());
  const mutated = generateSsrRendererContractSource(
    writeFixture(`${SOURCE}\n// provenance mutation\n`)
  );
  assert.notEqual(mutated, original);
  assert.match(mutated, /SSR_RENDERER_CONTRACT_SOURCE_SHA256/);
});

// verified data shapes are materialized independently of the descriptor projection
test("generated renderer data retains typed unvalidated snapshot and exact result", () => {
  const generated = generateSsrRendererDataSource();
  assert.equal(
    generated,
    fs.readFileSync(
      path.join(ROOT, "rust/src/ssr/generated_renderer_data.rs"),
      "utf8"
    )
  );
  assert.match(generated, /pub struct PublicSsrRenderDocumentInput/);
  assert.match(generated, /pub snapshot: UnvalidatedJson<PublicSsrSnapshot>/);
  assert.match(generated, /OwnedValidatedSnapshot::from_json\(self.bytes\)/);
  assert.match(generated, /pub mode: PublicSsrRenderMode/);
  assert.throws(() =>
    generateSsrRendererDataSource(
      writeFixture(SOURCE.replace("snapshot: unknown;", "snapshot: string;"))
    )
  );
});
