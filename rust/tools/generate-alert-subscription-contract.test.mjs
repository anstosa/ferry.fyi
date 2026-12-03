import assert from "node:assert/strict";
import crypto from "node:crypto";
import { spawnSync } from "node:child_process";
import fs from "node:fs";
import path from "node:path";
import process from "node:process";
import test from "node:test";
import { fileURLToPath, URL } from "node:url";

import { generateAlertSubscriptionContract } from "./generate-alert-subscription-contract.mjs";

const GENERATOR = fileURLToPath(
  new URL("./generate-alert-subscription-contract.mjs", import.meta.url)
);
const CANONICAL_PATH = fileURLToPath(
  new URL("../../shared/lib/alertSubscriptions.ts", import.meta.url)
);
const USER_PATH = fileURLToPath(
  new URL("../../shared/contracts/user.ts", import.meta.url)
);
const GENERATED_PATH = fileURLToPath(
  new URL("../src/contract/generated_alert_subscriptions.rs", import.meta.url)
);
const RUST_TEST_PATH = fileURLToPath(
  new URL(
    "../src/contract/generated_alert_subscriptions_tests.rs",
    import.meta.url
  )
);
const canonical = fs.readFileSync(CANONICAL_PATH, "utf8");
const canonicalUser = fs.readFileSync(USER_PATH, "utf8");

// hash exact source bytes for generated metadata assertions
function sha256(value) {
  return crypto.createHash("sha256").update(value).digest("hex");
}

// compile and execute the standalone Rust contract at one optimization profile
function runRustProfile(t, optimization) {
  const scratch = fs.mkdtempSync(
    path.join("/dev/shm", `ferry-alert-subscriptions-opt${optimization}-`)
  );
  t.after(() => fs.rmSync(scratch, { recursive: true }));
  const binary = path.join(scratch, "generated-alert-subscriptions-tests");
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
  assert.match(execute.stdout, /test result: ok\. 4 passed; 0 failed/);
}

// compile the standalone Rust contract with strict default Clippy lints
function runRustClippy(t) {
  const scratch = fs.mkdtempSync(
    path.join("/dev/shm", "ferry-alert-subscriptions-clippy-")
  );
  t.after(() => fs.rmSync(scratch, { recursive: true }));
  const binary = path.join(scratch, "generated-alert-subscriptions-clippy");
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
      "-o",
      binary,
    ],
    { encoding: "utf8", timeout: 120_000 }
  );
  assert.equal(
    lint.status,
    0,
    `strict Clippy failed:\n${lint.stdout}\n${lint.stderr}`
  );
}

test("generation is deterministic and covers every classified export", () => {
  const output = generateAlertSubscriptionContract({
    sourceText: canonical,
    userSourceText: canonicalUser,
  });
  assert.equal(
    output,
    generateAlertSubscriptionContract({
      sourceText: canonical,
      userSourceText: canonicalUser,
    })
  );
  assert.equal(output, fs.readFileSync(GENERATED_PATH, "utf8"));
  assert.match(output, new RegExp(sha256(canonical)));
  assert.match(output, new RegExp(sha256(canonicalUser)));
  assert.equal(
    (output.match(/^    AlertSubscriptionChannelOption \{$/gm) ?? []).length,
    5
  );
  assert.match(
    output,
    /pub const ALERT_SUBSCRIPTION_CHANNEL_IDS: \[AlertSubscriptionChannel; 5\]/
  );
  assert.match(
    output,
    /pub const ONE_TIME_SAILING_ALERT_CHANNELS: \[AlertSubscriptionChannel; 3\]/
  );
  assert.match(output, /pub const WEEKDAY_DAYS: \[f64; 5\]/);
  assert.match(output, /pub const WEEKEND_DAYS: \[f64; 2\]/);
  assert.match(output, /pub const EVERY_DAY_DAYS: \[f64; 7\]/);
});

test("field, type, literal, identity, and collection mutations fail closed", () => {
  assert.throws(
    () =>
      generateAlertSubscriptionContract({
        sourceText: canonical.replace(
          "  description: string;",
          "  description?: string;"
        ),
        userSourceText: canonicalUser,
      }),
    /AlertSubscriptionChannelOption: only required mutable properties/
  );
  assert.throws(
    () =>
      generateAlertSubscriptionContract({
        sourceText: canonical.replace(
          '    label: "Delays",',
          '    label: "Delays".toUpperCase(),'
        ),
        userSourceText: canonicalUser,
      }),
    /ALERT_SUBSCRIPTION_CHANNELS\[0\]\.label: expected string literal/
  );
  assert.throws(
    () =>
      generateAlertSubscriptionContract({
        sourceText: canonical.replace(
          '    id: "cancellations",',
          '    id: "delays",'
        ),
        userSourceText: canonicalUser,
      }),
    /ALERT_SUBSCRIPTION_CHANNEL_IDS: duplicate values/
  );
  assert.throws(
    () =>
      generateAlertSubscriptionContract({
        sourceText: canonical.replace(
          "export const WEEKDAY_DAYS = [1, 2, 3, 4, 5];",
          "export const WEEKDAY_DAYS = [1, 2, 2, 4, 5];"
        ),
        userSourceText: canonicalUser,
      }),
    /WEEKDAY_DAYS: duplicate values/
  );
  assert.throws(
    () =>
      generateAlertSubscriptionContract({
        sourceText: canonical.replace(
          '  "delays",\n  "cancellations",',
          '  ...(["delays"] as AlertSubscriptionChannel[]),\n  "cancellations",'
        ),
        userSourceText: canonicalUser,
      }),
    /ONE_TIME_SAILING_ALERT_CHANNELS\[0\]: spreads and holes are unsupported/
  );
  assert.throws(
    () =>
      generateAlertSubscriptionContract({
        sourceText: canonical.replace(
          "export const ONE_TIME_SAILING_ALERT_CHANNELS: AlertSubscriptionChannel[]",
          "export const ONE_TIME_SAILING_ALERT_CHANNELS: Array<AlertSubscriptionChannel>"
        ),
        userSourceText: canonicalUser,
      }),
    /ONE_TIME_SAILING_ALERT_CHANNELS: expected source type AlertSubscriptionChannel\[\]/
  );
});

test("computed ID and canonical union authority mutations fail closed", () => {
  assert.throws(
    () =>
      generateAlertSubscriptionContract({
        sourceText: `${canonical}\nexport interface AlertSubscriptionChannelOption {}\n`,
        userSourceText: canonicalUser,
      }),
    /AlertSubscriptionChannelOption: duplicate interface declaration/
  );
  assert.throws(
    () =>
      generateAlertSubscriptionContract({
        sourceText: canonical.replace(
          "ALERT_SUBSCRIPTION_CHANNELS.map(\n  ({ id }) => id\n)",
          "ALERT_SUBSCRIPTION_CHANNELS.map(({ id }) => id).reverse()"
        ),
        userSourceText: canonicalUser,
      }),
    /expected exact ALERT_SUBSCRIPTION_CHANNELS\.map projection/
  );
  assert.throws(
    () =>
      generateAlertSubscriptionContract({
        sourceText: canonical.replace(
          'import type { AlertRule, AlertSubscriptionChannel } from "../contracts/user";',
          'import type { AlertRule } from "../contracts/user";\n\ntype AlertSubscriptionChannel = "delays";'
        ),
        userSourceText: canonicalUser,
      }),
    /typescript compiler rejected alert subscription contracts|expected one canonical import/
  );
  assert.throws(
    () =>
      generateAlertSubscriptionContract({
        sourceText: canonical,
        userSourceText: canonicalUser.replace(
          '  | "wait-times";',
          '  | "wait-times"\n  | number;'
        ),
      }),
    /typescript compiler rejected alert subscription contracts|AlertSubscriptionChannel\[5\]: expected string literal/
  );
});

test("CLI drift check and stdout mode preserve the checked artifact", () => {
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
