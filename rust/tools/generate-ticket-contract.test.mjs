import assert from "node:assert/strict";
import crypto from "node:crypto";
import { spawnSync } from "node:child_process";
import fs from "node:fs";
import path from "node:path";
import process from "node:process";
import test from "node:test";
import { fileURLToPath, URL } from "node:url";

import { generateTicketContract } from "./generate-ticket-contract.mjs";

const GENERATOR = fileURLToPath(
  new URL("./generate-ticket-contract.mjs", import.meta.url)
);
const CONTRACT_PATH = fileURLToPath(
  new URL("../../shared/contracts/tickets.ts", import.meta.url)
);
const LIB_PATH = fileURLToPath(
  new URL("../../shared/lib/tickets.ts", import.meta.url)
);
const GENERATED_PATH = fileURLToPath(
  new URL("../src/contract/generated_tickets.rs", import.meta.url)
);
const RUST_TEST_PATH = fileURLToPath(
  new URL("../src/contract/generated_tickets_tests.rs", import.meta.url)
);
const canonicalContract = fs.readFileSync(CONTRACT_PATH, "utf8");
const canonicalLib = fs.readFileSync(LIB_PATH, "utf8");

// hash the exact canonical source bytes used by generated metadata
function sha256(value) {
  return crypto.createHash("sha256").update(value).digest("hex");
}

// read one generated hexadecimal metadata constant
function generatedHash(output, name) {
  const match = output.match(new RegExp(`${name}: &str =\\s*"([0-9a-f]{64})"`));
  assert.ok(match, `missing generated hash ${name}`);
  return match[1];
}

// compile and execute the standalone Rust contract under one optimization profile
function runRustProfile(t, optimization) {
  const scratch = fs.mkdtempSync(
    path.join("/dev/shm", `ferry-ticket-contract-opt${optimization}-`)
  );
  t.after(() => fs.rmSync(scratch, { recursive: true }));
  const binary = path.join(scratch, "ticket-contract-tests");
  const compile = spawnSync(
    process.env.RUSTC ??
      "/home/linuxbrew/.linuxbrew/Cellar/rust/1.97.1/bin/rustc",
    [
      "--edition=2024",
      "--test",
      RUST_TEST_PATH,
      "-Dwarnings",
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
    `opt-level ${optimization} compile failed:\n${compile.stdout}\n${compile.stderr}`
  );
  const execute = spawnSync(binary, ["--test-threads=1"], {
    encoding: "utf8",
    timeout: 120_000,
  });
  assert.equal(
    execute.status,
    0,
    `opt-level ${optimization} tests failed:\n${execute.stdout}\n${execute.stderr}`
  );
  assert.match(
    execute.stdout,
    /^test result: ok\. 4 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out;/m
  );
}

// lint the standalone generated contract and tests with warnings denied
function runRustClippy(t) {
  const scratch = fs.mkdtempSync(
    path.join("/dev/shm", "ferry-ticket-contract-clippy-")
  );
  t.after(() => fs.rmSync(scratch, { recursive: true }));
  const lint = spawnSync(
    process.env.CLIPPY_DRIVER ??
      "/home/linuxbrew/.linuxbrew/Cellar/rust/1.97.1/bin/clippy-driver",
    [
      "--edition=2024",
      "--test",
      RUST_TEST_PATH,
      "-Dwarnings",
      "-Dclippy::all",
      "--emit=metadata",
      "-o",
      path.join(scratch, "ticket-contract.rmeta"),
    ],
    { encoding: "utf8", timeout: 120_000 }
  );
  assert.equal(
    lint.status,
    0,
    `strict Clippy failed:\n${lint.stdout}\n${lint.stderr}`
  );
}

test("generation is deterministic and covers every classified data export", () => {
  const output = generateTicketContract({
    contractText: canonicalContract,
    libText: canonicalLib,
  });
  assert.equal(
    output,
    generateTicketContract({
      contractText: canonicalContract,
      libText: canonicalLib,
    })
  );
  assert.equal(output, fs.readFileSync(GENERATED_PATH, "utf8"));
  assert.match(output, new RegExp(sha256(canonicalContract)));
  assert.match(output, new RegExp(sha256(canonicalLib)));
  assert.match(output, /pub struct TicketStorage/);
  assert.match(output, /pub source_updated_at: Option<Option<f64>>/);
  assert.match(
    output,
    /pub const TICKET_LOOKUP_USER_AGENT_PROFILES: &\[TicketLookupUserAgentProfileRecord\]/
  );
  assert.match(output, /pub struct DisplayTicketInfo/);
  assert.match(output, /pub struct SavedTicketReference/);
  assert.match(output, /TICKET_GENERATED_DATA_DECLARATION_COUNT: usize = 10/);
  const commentOnly = generateTicketContract({
    contractText: canonicalContract.replace(
      "export interface Ticket {",
      "// comment-only provenance mutation\nexport interface Ticket {"
    ),
    libText: canonicalLib,
  });
  assert.equal(
    generatedHash(output, "TICKET_SCHEMA_SHA256"),
    generatedHash(commentOnly, "TICKET_SCHEMA_SHA256")
  );
  assert.notEqual(
    generatedHash(output, "TICKET_CONTRACT_SOURCE_SHA256"),
    generatedHash(commentOnly, "TICKET_CONTRACT_SOURCE_SHA256")
  );
});

test("interface inheritance, fields, optionality, and nested readonly mutations fail closed", () => {
  assert.throws(
    () =>
      generateTicketContract({
        contractText: canonicalContract.replace(
          "export interface TicketStorage extends Partial<Ticket>",
          "export interface TicketStorage"
        ),
        libText: canonicalLib,
      }),
    /TicketStorage: expected heritage Partial<Ticket>|typescript compiler rejected ticket contracts/
  );
  assert.throws(
    () =>
      generateTicketContract({
        contractText: canonicalContract.replace(
          "  expirationDate?: number;",
          "  expirationDate: number;"
        ),
        libText: canonicalLib,
      }),
    /Ticket.expirationDate: expected/
  );
  assert.throws(
    () =>
      generateTicketContract({
        contractText: canonicalContract.replace(
          "  userAgentProfiles: readonly {",
          "  userAgentProfiles: {"
        ),
        libText: canonicalLib,
      }),
    /expected readonly inline object array/
  );
  assert.throws(
    () =>
      generateTicketContract({
        contractText: canonicalContract,
        libText: canonicalLib.replace(
          "  routeName?: string;",
          "  routeName: string;"
        ),
      }),
    /DisplayTicketInfo.routeName: expected|typescript compiler rejected ticket contracts/
  );
});

test("literal unions, computed registry identity, and profile rows fail closed", () => {
  assert.throws(
    () =>
      generateTicketContract({
        contractText: canonicalContract.replace(
          'export type TicketCodeFormat = "barcode" | "qr";',
          'export type TicketCodeFormat = "barcode" | "aztec";'
        ),
        libText: canonicalLib,
      }),
    /TicketCodeFormat: unexpected literals|typescript compiler rejected ticket contracts/
  );
  assert.throws(
    () =>
      generateTicketContract({
        contractText: canonicalContract.replace(
          '(typeof TICKET_LOOKUP_USER_AGENT_PROFILES)[number]["id"]',
          '"identified-contact" | "identified-product" | "identified-minimal"'
        ),
        libText: canonicalLib,
      }),
    /expected exact computed registry ID projection/
  );
  assert.throws(
    () =>
      generateTicketContract({
        contractText: canonicalContract.replace(
          'label: "Ferry FYI minimal",',
          'label: "Ferry FYI".concat(" minimal"),'
        ),
        libText: canonicalLib,
      }),
    /expected string literal/
  );
  assert.throws(
    () =>
      generateTicketContract({
        contractText: `${canonicalContract}\nexport interface ExtraTicketData {}\n`,
        libText: canonicalLib,
      }),
    /unclassified data exports/
  );
  assert.throws(
    () =>
      generateTicketContract({
        contractText: canonicalContract,
        libText: `${canonicalLib}\nexport const EXTRA_TICKET_DATA = ["unreviewed"] as const;\n`,
      }),
    /unclassified exported variable EXTRA_TICKET_DATA/
  );
});

test("CLI current and stdout modes preserve the checked generated artifact", () => {
  const current = spawnSync(process.execPath, [GENERATOR, "--check"], {
    encoding: "utf8",
    timeout: 120_000,
  });
  assert.equal(current.status, 0, `${current.stdout}\n${current.stderr}`);
  assert.match(current.stdout, /contract is current/);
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
