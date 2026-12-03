import assert from "node:assert/strict";
import { spawnSync } from "node:child_process";
import fs from "node:fs";
import path from "node:path";
import test from "node:test";
import { fileURLToPath } from "node:url";

import { generateOtaManifestContractSource } from "./ota_manifest_contract_generator.mjs";

const REPOSITORY_ROOT = path.resolve(
  path.dirname(fileURLToPath(import.meta.url)),
  "../../.."
);
const SOURCE = fs.readFileSync(
  path.join(REPOSITORY_ROOT, "shared/contracts/ota.ts"),
  "utf8"
);
const PINNED_RUSTC = "/home/linuxbrew/.linuxbrew/Cellar/rust/1.97.1/bin/rustc";
const fixtureRoots = [];

// write one bounded canonical source in private memory
function writeFixture(source = SOURCE) {
  const root = fs.mkdtempSync(path.join("/dev/shm", "ferry-ota-manifest-"));
  fixtureRoots.push(root);
  const sourcePath = path.join(root, "shared/contracts/ota.ts");
  fs.mkdirSync(path.dirname(sourcePath), { recursive: true });
  fs.writeFileSync(sourcePath, source);
  return { sourcePath };
}

// compile and execute one generated rust parity harness
function runRustParity(fixture, generated, body) {
  const root = path.resolve(path.dirname(fixture.sourcePath), "../..");
  const generatedPath = path.join(root, "ota_manifest_generated.rs");
  const harnessPath = path.join(root, "ota_parity.rs");
  const binaryPath = path.join(root, "ota_parity");
  fs.writeFileSync(generatedPath, generated);
  fs.writeFileSync(
    harnessPath,
    `#![forbid(unsafe_code)]
#[path = "ota_manifest_generated.rs"]
mod generated;
use generated::*;

#[test]
fn generated_environment_bytes_and_types_match() {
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
    generateOtaManifestContractSource(writeFixture()),
    generateOtaManifestContractSource(writeFixture())
  );
});

// preserve the complete route-reachable wire graph
test("generation preserves OTA manifest types", () => {
  const generated = generateOtaManifestContractSource(writeFixture());
  assert.match(generated, /pub struct OtaUpdateRequest \{/);
  assert.match(generated, /pub enum OtaUpdateManifest \{/);
  assert.match(generated, /pub struct OtaRelease \{/);
  assert.match(generated, /Self::Production => "production",/);
  assert.match(generated, /pub message: Option<String>,/);
});

// preserve all ordered environment keys and exact client configuration types
test("generation preserves OTA environment metadata types", () => {
  const generated = generateOtaManifestContractSource(writeFixture());
  assert.match(generated, /pub const OTA_CLIENT_ENV_KEYS: &\[&str\]/);
  assert.match(generated, /pub const OTA_SERVER_ENV_KEYS: &\[&str\]/);
  assert.match(generated, /pub const OTA_PUBLISH_ENV_KEYS: &\[&str\]/);
  assert.match(generated, /pub const OTA_INFRA_ENV_KEYS: &\[&str\]/);
  assert.ok(
    generated.indexOf('"VITE_OTA_CHANNEL"') <
      generated.indexOf('"VITE_OTA_MANIFEST_URL"')
  );
  assert.match(generated, /pub enum OtaClientEnvKey \{/);
  assert.match(generated, /Self::ViteOtaChannel => "VITE_OTA_CHANNEL",/);
  assert.match(
    generated,
    /pub type OtaClientEnvironment = BTreeMap<OtaClientEnvKey, Option<String>>;/
  );
  assert.match(generated, /pub struct OtaClientConfig \{/);
  assert.match(generated, /pub channel: OtaChannel,/);
  assert.match(generated, /pub manifest_url: String,/);
});

// prove exact bytes and missing-versus-present-undefined semantics in rust
test("compiled rust preserves OTA environment byte and presence semantics", () => {
  const fixture = writeFixture();
  const generated = generateOtaManifestContractSource(fixture);
  runRustParity(
    fixture,
    generated,
    `    assert_eq!(OTA_CLIENT_ENV_KEYS, &["VITE_OTA_CHANNEL", "VITE_OTA_MANIFEST_URL"]);
    assert_eq!(OTA_SERVER_ENV_KEYS, &["OTA_DEFAULT_CHANNEL", "OTA_RELEASES_BUCKET"]);
    assert_eq!(OTA_PUBLISH_ENV_KEYS, &["OTA_CHANNEL", "OTA_RELEASE_VERSION"]);
    assert_eq!(OTA_INFRA_ENV_KEYS, &["OTA_BUCKET_NAME", "OTA_DISTRIBUTION_DOMAIN"]);
    assert_eq!(OtaClientEnvKey::ViteOtaManifestUrl.as_str().as_bytes(), b"VITE_OTA_MANIFEST_URL");
    let mut environment = OtaClientEnvironment::new();
    assert_eq!(environment.get(&OtaClientEnvKey::ViteOtaChannel), None);
    environment.insert(OtaClientEnvKey::ViteOtaChannel, None);
    assert_eq!(environment.get(&OtaClientEnvKey::ViteOtaChannel), Some(&None));
    environment.insert(OtaClientEnvKey::ViteOtaManifestUrl, Some("https://ferry.fyi/api/ota/manifest".into()));
    assert_eq!(environment.get(&OtaClientEnvKey::ViteOtaManifestUrl).and_then(Option::as_deref), Some("https://ferry.fyi/api/ota/manifest"));
    let config = OtaClientConfig { channel: OtaChannel::Production, manifest_url: "https://ferry.fyi/api/ota/manifest".into() };
    assert_eq!(config.channel.as_str().as_bytes(), b"production");`
  );
});

// reject environment key widening and reordering
test("generation rejects OTA environment key drift", () => {
  const widened = SOURCE.replace(
    '"VITE_OTA_MANIFEST_URL",',
    '"VITE_OTA_MANIFEST_URL",\n  "VITE_OTA_EXTRA",'
  );
  assert.throws(
    () => generateOtaManifestContractSource(writeFixture(widened)),
    /OTA_CLIENT_ENV_KEYS: expected/
  );
  const reordered = SOURCE.replace(
    '"OTA_DEFAULT_CHANNEL",\n  "OTA_RELEASES_BUCKET",',
    '"OTA_RELEASES_BUCKET",\n  "OTA_DEFAULT_CHANNEL",'
  );
  assert.throws(
    () => generateOtaManifestContractSource(writeFixture(reordered)),
    /OTA_SERVER_ENV_KEYS: expected/
  );
});

// reject a client key alias widened beyond its compiler-bound tuple
test("generation rejects widened client environment key aliases", () => {
  const source = SOURCE.replace(
    "(typeof OTA_CLIENT_ENV_KEYS)[number]",
    '(typeof OTA_CLIENT_ENV_KEYS)[number] | "VITE_OTA_EXTRA"'
  );
  assert.throws(
    () => generateOtaManifestContractSource(writeFixture(source)),
    /OtaClientEnvKey: expected/
  );
});

// reject local aliases that impersonate standard-library utilities
test("generation rejects shadowed client environment builtins", () => {
  const partial = `type Partial<T> = T;\n${SOURCE}`;
  assert.throws(
    () => generateOtaManifestContractSource(writeFixture(partial)),
    /OtaClientEnvironment: expected exact default-library/
  );
  const record = `type Record<K extends string, V> = { [P in K]: V };\n${SOURCE}`;
  assert.throws(
    () => generateOtaManifestContractSource(writeFixture(record)),
    /OtaClientEnvironment: expected exact default-library/
  );
});

// reject client configuration optionality or reference drift
test("generation rejects changed client configuration", () => {
  const optional = SOURCE.replace(
    "manifestUrl: string;",
    "manifestUrl?: string;"
  );
  assert.throws(
    () => generateOtaManifestContractSource(writeFixture(optional)),
    /OtaClientConfig: unsupported member/
  );
  const widened = SOURCE.replace(
    "export interface OtaClientConfig {\n  channel: OtaChannel;",
    "export interface OtaClientConfig {\n  channel: string;"
  );
  assert.throws(
    () => generateOtaManifestContractSource(writeFixture(widened)),
    /OtaClientConfig: unsupported field type/
  );
});

// reject new direct exports until this file-level projection classifies them
test("generation rejects unclassified OTA exports", () => {
  const source = `${SOURCE}\nexport const OTA_UNCLASSIFIED = ["value"] as const;\n`;
  assert.throws(
    () => generateOtaManifestContractSource(writeFixture(source)),
    /OTA contract: expected exports/
  );
});

// reject request widening instead of ignoring a new device field
test("generation rejects widened requests", () => {
  const source = SOURCE.replace(
    "  version_os: string;\n}",
    "  version_os: string;\n  private_debug?: string;\n}"
  );
  assert.throws(
    () => generateOtaManifestContractSource(writeFixture(source)),
    /OtaUpdateRequest: expected fields/
  );
});

// reject new rollout channels before runtime selection changes
test("generation rejects channel drift", () => {
  const source = SOURCE.replace(
    '["development", "staging", "production"]',
    '["development", "staging", "production", "preview"]'
  );
  assert.throws(
    () => generateOtaManifestContractSource(writeFixture(source)),
    /OTA_CHANNELS: expected/
  );
});

// reject assertions or mutability that widen the canonical channel tuple
test("generation rejects widened OTA channel tuple assertions", () => {
  const canonical =
    'export const OTA_CHANNELS = ["development", "staging", "production"] as const;';
  // reject widened assertions and mutable declaration syntax independently
  for (const replacement of [
    'export const OTA_CHANNELS = ["development", "staging", "production"] as any;',
    'export const OTA_CHANNELS = ["development", "staging", "production"] as string[];',
    'export let OTA_CHANNELS = ["development", "staging", "production"] as const;',
  ]) {
    const source = SOURCE.replace(canonical, replacement);
    assert.throws(
      () => generateOtaManifestContractSource(writeFixture(source)),
      /OTA_CHANNELS: expected one readonly string tuple/
    );
  }
});

// reject no-update compatibility literal drift
test("generation rejects no-update literal drift", () => {
  const source = SOURCE.replace(
    'error: "no_new_version_available";',
    'error: "no_update";'
  );
  assert.throws(
    () => generateOtaManifestContractSource(writeFixture(source)),
    /OtaNoUpdate.error: expected required/
  );
});

// retain source provenance independently of the schema
test("source provenance changes independently of schema", () => {
  const original = generateOtaManifestContractSource(writeFixture());
  const mutated = generateOtaManifestContractSource(
    writeFixture(`${SOURCE}\n// provenance mutation\n`)
  );
  assert.notEqual(mutated, original);
  assert.match(mutated, /OTA_MANIFEST_SOURCE_SHA256/);
});
