import assert from "node:assert/strict";
import { spawnSync } from "node:child_process";
import crypto from "node:crypto";
import fs from "node:fs";
import path from "node:path";
import process from "node:process";
import test from "node:test";
import { fileURLToPath } from "node:url";

import {
  describeOtaContract,
  generateOtaContractSource,
} from "./generate-ota-contract.mjs";

const ROOT = path.resolve(
  path.dirname(fileURLToPath(import.meta.url)),
  "../.."
);
const CONTRACT = fs.readFileSync(
  path.join(ROOT, "shared/contracts/ota.ts"),
  "utf8"
);
const LIBRARY = fs.readFileSync(path.join(ROOT, "shared/lib/ota.ts"), "utf8");
const GENERATED = path.join(ROOT, "rust/src/contract/generated_ota.rs");
const RUST_TESTS = path.join(ROOT, "rust/src/contract/generated_ota_tests.rs");

// write one isolated pair of canonical-shaped sources without touching the repository
function fixture(t, contract = CONTRACT, library = LIBRARY) {
  const scratch = fs.mkdtempSync("/dev/shm/ferry-ota-contract-");
  t.after(() => fs.rmSync(scratch, { recursive: true }));
  const contractPath = path.join(scratch, "shared/contracts/ota.ts");
  const libraryPath = path.join(scratch, "shared/lib/ota.ts");
  fs.mkdirSync(path.dirname(contractPath), { recursive: true });
  fs.mkdirSync(path.dirname(libraryPath), { recursive: true });
  fs.writeFileSync(contractPath, contract);
  fs.writeFileSync(libraryPath, library);
  return { contractPath, libraryPath, scratch };
}

// generate from one inert fixture through the actual TypeScript compiler
function generate(t, contract = CONTRACT, library = LIBRARY) {
  const paths = fixture(t, contract, library);
  return generateOtaContractSource(paths);
}

// run one local compiler command and retain its full failure output
function run(command, args) {
  const result = spawnSync(command, args, {
    cwd: ROOT,
    encoding: "utf8",
    env: { ...process.env, TMPDIR: "/dev/shm" },
  });
  // surface compiler diagnostics rather than reducing them to an exit code
  if (result.status !== 0) {
    throw new Error(
      `${command} ${args.join(" ")}\n${result.stdout}${result.stderr}`
    );
  }
  return `${result.stdout}${result.stderr}`;
}

test("OTA generation is deterministic, path-independent, and checked in", (t) => {
  const first = generate(t);
  assert.equal(first, generate(t));
  assert.equal(first, fs.readFileSync(GENERATED, "utf8"));
});

test("OTA source provenance changes independently from semantic identity", (t) => {
  const first = generate(t);
  const firstFixture = fixture(t);
  const descriptor = describeOtaContract(firstFixture);
  const commented = generate(
    t,
    `// provenance-only contract comment\n${CONTRACT}`,
    `// provenance-only library comment\n${LIBRARY}`
  );
  // read one generated provenance field without coupling to its concrete value
  const hash = (output, name) =>
    output.match(new RegExp(`${name}: &str =\\n    "([a-f0-9]{64})"`, "u"))[1];
  assert.notEqual(
    hash(first, "OTA_CONTRACT_SOURCE_SHA256"),
    hash(commented, "OTA_CONTRACT_SOURCE_SHA256")
  );
  assert.notEqual(
    hash(first, "OTA_LIBRARY_SOURCE_SHA256"),
    hash(commented, "OTA_LIBRARY_SOURCE_SHA256")
  );
  assert.equal(
    hash(first, "OTA_CONTRACT_SEMANTIC_SHA256"),
    hash(commented, "OTA_CONTRACT_SEMANTIC_SHA256")
  );
  assert.equal(
    hash(first, "OTA_CONTRACT_SEMANTIC_SHA256"),
    crypto.createHash("sha256").update(JSON.stringify(descriptor)).digest("hex")
  );
  const mutatedDescriptor = JSON.parse(JSON.stringify(descriptor));
  mutatedDescriptor.interfaces.OtaUpdateRequest[1][1] = false;
  assert.notEqual(
    hash(first, "OTA_CONTRACT_SEMANTIC_SHA256"),
    crypto
      .createHash("sha256")
      .update(JSON.stringify(mutatedDescriptor))
      .digest("hex")
  );
});

test("OTA literals and wire branches are generated exhaustively", (t) => {
  const output = generate(t);
  assert.match(
    output,
    /pub enum OtaChannel \{\s+Development,\s+Staging,\s+Production,/u
  );
  assert.match(output, /"production" => Some\(Self::Production\)/u);
  assert.match(
    output,
    /pub enum OtaUpdateManifest \{\s+Available\(OtaAvailableUpdate\),\s+NoUpdate\(OtaNoUpdate\),/u
  );
  assert.match(output, /pub custom_id: Option<String>/u);
  assert.doesNotMatch(output, /pub error: Option/u);
  assert.match(
    output,
    /pub type OtaClientEnvironment = BTreeMap<OtaClientEnvKey, Option<String>>/u
  );
  assert.match(
    output,
    /OTA_APP_VERSION_PATTERN_SOURCE: &str = "\(\?:0\|\[1-9\]\\\\d\*\)\\\\\.\(\?:0\|\[1-9\]\\\\d\*\)"/u
  );
});

test("OTA compiler graph rejects export, tuple, and computed-alias drift", (t) => {
  assert.throws(
    () => generate(t, `${CONTRACT}\nexport type Unreviewed = string;`),
    /OTA contract exports/u
  );
  assert.throws(
    () =>
      generate(
        t,
        CONTRACT.replace(
          '["development", "staging", "production"]',
          '["development", "production", "staging"]'
        )
      ),
    /OTA_CHANNELS/u
  );
  assert.throws(
    () =>
      generate(
        t,
        CONTRACT.replace(
          "(typeof OTA_CHANNELS)[number]",
          '"development" | "staging" | "production"'
        )
      ),
    /OtaChannel/u
  );
});

test("OTA optional, never, template, and discriminant mutations fail closed", (t) => {
  assert.throws(
    () =>
      generate(t, CONTRACT.replace("custom_id?: string", "custom_id: string")),
    /OtaUpdateRequest/u
  );
  assert.throws(
    () => generate(t, CONTRACT.replace("error?: never", "error?: string")),
    /OtaAvailableUpdate/u
  );
  assert.throws(
    () =>
      generate(t, CONTRACT.replace('kind: "up_to_date"', 'kind: "current"')),
    /OtaNoUpdate/u
  );
  assert.throws(
    () =>
      generate(
        t,
        CONTRACT.replace(
          "`${number}.${number}`",
          "`${number}.${number}.${number}`"
        )
      ),
    /OtaAppVersion/u
  );
});

test("OTA library data stays literal and Rust passes both compiler profiles", (t) => {
  assert.throws(
    () =>
      generate(
        t,
        CONTRACT,
        LIBRARY.replace(
          '"(?:0|[1-9]\\\\d*)\\\\.(?:0|[1-9]\\\\d*)"',
          "String.raw`(?:0|[1-9]\\\\d*)\\\\.(?:0|[1-9]\\\\d*)`"
        )
      ),
    /OTA_APP_VERSION_PATTERN_SOURCE/u
  );
  const scratch = fs.mkdtempSync("/dev/shm/ferry-ota-rust-");
  t.after(() => fs.rmSync(scratch, { recursive: true }));
  run("rustfmt", ["--edition=2024", "--check", GENERATED, RUST_TESTS]);
  // require identical behavior under unoptimized and optimized code generation
  for (const profile of ["0", "3"]) {
    const binary = path.join(scratch, `ota-${profile}`);
    // lint both the production artifact and its tests under the selected profile
    for (const [mode, source, output] of [
      ["--crate-type=rlib", GENERATED, `ota-lib-${profile}.rmeta`],
      ["--test", RUST_TESTS, `ota-tests-${profile}.rmeta`],
    ]) {
      run("clippy-driver", [
        "--edition=2024",
        mode,
        "-Dwarnings",
        "-C",
        `opt-level=${profile}`,
        "--emit=metadata",
        "-o",
        path.join(scratch, output),
        source,
      ]);
    }
    run("rustc", [
      "--edition=2024",
      "--crate-type=rlib",
      "-Dwarnings",
      "-C",
      `opt-level=${profile}`,
      "-o",
      path.join(scratch, `ota-${profile}.rlib`),
      GENERATED,
    ]);
    run("rustc", [
      "--edition=2024",
      "--test",
      "-Dwarnings",
      "-C",
      `opt-level=${profile}`,
      "-o",
      binary,
      RUST_TESTS,
    ]);
    const output = run(binary, ["--test-threads=1"]);
    assert.match(
      output,
      /test result: ok\. 6 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out/u
    );
  }
});
