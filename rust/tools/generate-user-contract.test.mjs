import assert from "node:assert/strict";
import crypto from "node:crypto";
import { spawnSync } from "node:child_process";
import fs from "node:fs";
import path from "node:path";
import process from "node:process";
import test from "node:test";
import { fileURLToPath, URL } from "node:url";

import { generateUserContract } from "./generate-user-contract.mjs";

const GENERATOR = fileURLToPath(
  new URL("./generate-user-contract.mjs", import.meta.url)
);
const CANONICAL_PATH = fileURLToPath(
  new URL("../../shared/contracts/user.ts", import.meta.url)
);
const GENERATED_PATH = fileURLToPath(
  new URL("../src/contract/generated_user.rs", import.meta.url)
);
const RUST_TEST_PATH = fileURLToPath(
  new URL("../src/contract/generated_user_tests.rs", import.meta.url)
);
const canonical = fs.readFileSync(CANONICAL_PATH, "utf8");

// hash exact canonical bytes for generated metadata assertions
function sha256(value) {
  return crypto.createHash("sha256").update(value).digest("hex");
}

// compile and execute the standalone Rust contract at one optimization profile
function runRustProfile(t, optimization) {
  const scratch = fs.mkdtempSync(
    path.join("/dev/shm", `ferry-user-contract-opt${optimization}-`)
  );
  t.after(() => fs.rmSync(scratch, { recursive: true }));
  const binary = path.join(scratch, "generated-user-tests");
  const compile = spawnSync(
    process.env.RUSTC ??
      "/home/linuxbrew/.linuxbrew/Cellar/rust/1.97.1/bin/rustc",
    [
      "--edition",
      "2024",
      "--test",
      RUST_TEST_PATH,
      "-D",
      "warnings",
      "-C",
      `opt-level=${optimization}`,
      "-o",
      binary,
    ],
    { encoding: "utf8", timeout: 120_000 }
  );
  assert.equal(
    compile.status,
    0,
    `opt-level ${optimization} Rust compile failed:\n${compile.stdout}\n${compile.stderr}`
  );
  const execute = spawnSync(binary, ["--test-threads=1"], {
    encoding: "utf8",
    timeout: 120_000,
  });
  assert.equal(
    execute.status,
    0,
    `opt-level ${optimization} Rust tests failed:\n${execute.stdout}\n${execute.stderr}`
  );
  assert.match(
    execute.stdout,
    /^test result: ok\. 6 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out/m
  );
}

// compile the standalone Rust contract with warnings and default Clippy lints denied
function runRustClippy(t) {
  const scratch = fs.mkdtempSync(
    path.join("/dev/shm", "ferry-user-contract-clippy-")
  );
  t.after(() => fs.rmSync(scratch, { recursive: true }));
  const output = path.join(scratch, "generated-user-tests.rmeta");
  const lint = spawnSync(
    process.env.CLIPPY_DRIVER ??
      "/home/linuxbrew/.linuxbrew/Cellar/rust/1.97.1/bin/clippy-driver",
    [
      "--edition",
      "2024",
      "--test",
      RUST_TEST_PATH,
      "-D",
      "warnings",
      "-D",
      "clippy::all",
      "--emit=metadata",
      "-o",
      output,
    ],
    { encoding: "utf8", timeout: 120_000 }
  );
  assert.equal(
    lint.status,
    0,
    `strict Clippy failed:\n${lint.stdout}\n${lint.stderr}`
  );
}

test("generation is deterministic and covers all ten reviewed exports", () => {
  const output = generateUserContract({ sourceText: canonical });
  assert.equal(output, generateUserContract({ sourceText: canonical }));
  assert.equal(output, fs.readFileSync(GENERATED_PATH, "utf8"));
  assert.match(output, new RegExp(sha256(canonical)));
  assert.match(output, /USER_CONTRACT_GENERATED_EXPORT_COUNT: usize = 10/);
  assert.match(
    output,
    /pub use crate::contract::generated_alert_subscriptions::AlertSubscriptionChannel/
  );
  assert.match(
    output,
    /pub use crate::contract::generated_supporter::SupporterSummary/
  );
  assert.match(
    output,
    /pub use crate::contract::generated_seo::\{JsonObject, JsonValue\}/
  );
  assert.match(
    output,
    /additional_properties: BTreeMap<String, CurrentUserValue>/
  );
});

test("field, optionality, index, and imported authority mutations fail closed", () => {
  assert.throws(
    () =>
      generateUserContract({
        sourceText: canonical.replace(
          "  daysOfWeek: number[];",
          "  daysOfWeek: string[];"
        ),
      }),
    /AlertRule\.daysOfWeek: expected mutable number\[\]/
  );
  assert.throws(
    () =>
      generateUserContract({
        sourceText: canonical.replace(
          "  enabled?: boolean;",
          "  enabled: boolean;"
        ),
      }),
    /AlertRule\.enabled: expected mutable optional boolean/
  );
  assert.throws(
    () =>
      generateUserContract({
        sourceText: canonical.replace(
          "  channels: AlertSubscriptionChannel[];",
          "  readonly channels: AlertSubscriptionChannel[];"
        ),
      }),
    /AlertRule\.channels: expected mutable AlertSubscriptionChannel\[\]/
  );
  assert.throws(
    () =>
      generateUserContract({
        sourceText: canonical.replace(
          "AppMetadata | JsonValue | string[] | SupporterSummary | undefined",
          "AppMetadata | JsonValue | string[] | SupporterSummary"
        ),
      }),
    /typescript compiler rejected user contract|CurrentUser: unexpected dynamic property signature/
  );
  assert.throws(
    () =>
      generateUserContract({
        sourceText: canonical.replace(
          "  [key: string]:",
          "  readonly [key: string]:"
        ),
      }),
    /CurrentUser: unexpected dynamic property signature/
  );
  assert.throws(
    () =>
      generateUserContract({
        sourceText: canonical.replace(
          'import type { SupporterSummary } from "./supporter";',
          'import type { SupporterStatus as SupporterSummary } from "./supporter";'
        ),
      }),
    /typescript compiler rejected user contract|expected canonical type imports|aliased type imports are unsupported/
  );
  assert.throws(
    () =>
      generateUserContract({
        sourceText: canonical.replace(
          "export interface UserUpdatePayload {",
          "export interface AddedContract {}\n\nexport interface UserUpdatePayload {"
        ),
      }),
    /exports: expected exactly/
  );
});

test("union, alias, literal, and constant mutations fail closed", () => {
  assert.throws(
    () =>
      generateUserContract({
        sourceText: canonical.replace(
          '  | "wait-times";',
          '  | "wait-times"\n  | "unknown";'
        ),
      }),
    /AlertSubscriptionChannel: canonical literals changed/
  );
  assert.throws(
    () =>
      generateUserContract({
        sourceText: canonical.replace(
          "Record<string, AlertSubscriptionChannel[]>",
          "Map<string, AlertSubscriptionChannel[]>"
        ),
      }),
    /AlertSubscriptions: expected Record/
  );
  assert.throws(
    () =>
      generateUserContract({
        sourceText: canonical.replace(
          'export const ACCOUNT_DELETION_CONFIRMATION = "DELETE";',
          'export const ACCOUNT_DELETION_CONFIRMATION = "REMOVE";'
        ),
      }),
    /expected inferred const "DELETE"/
  );
  assert.throws(
    () =>
      generateUserContract({
        sourceText: canonical.replace(
          '  status: "complete";',
          '  status: "done";'
        ),
      }),
    /AccountDeletionResult\.status: expected mutable "complete"/
  );
  assert.throws(
    () =>
      generateUserContract({
        sourceText: `${canonical}\nexport type AlertRule = never;\n`,
      }),
    /typescript compiler rejected user contract|AlertRule: duplicate declaration/
  );
});

test("CLI drift check and stdout preserve the checked artifact", () => {
  const check = spawnSync(process.execPath, [GENERATOR, "--check"], {
    encoding: "utf8",
    timeout: 120_000,
  });
  assert.equal(check.status, 0, `${check.stdout}\n${check.stderr}`);
  assert.match(check.stdout, /contract is current/);
  const stdout = spawnSync(process.execPath, [GENERATOR, "--stdout"], {
    encoding: "utf8",
    timeout: 120_000,
  });
  assert.equal(stdout.status, 0, stdout.stderr);
  assert.equal(stdout.stdout, fs.readFileSync(GENERATED_PATH, "utf8"));
});

test("generated Rust passes debug, optimized, and strict Clippy profiles", (t) => {
  runRustProfile(t, 0);
  runRustProfile(t, 3);
  runRustClippy(t);
});
