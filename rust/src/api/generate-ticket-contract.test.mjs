import assert from "node:assert/strict";
import { spawnSync } from "node:child_process";
import fs from "node:fs";
import path from "node:path";
import process from "node:process";
import test from "node:test";
import { fileURLToPath, URL } from "node:url";

import { generateTicketContractSource } from "./generate-ticket-contract.mjs";

const GENERATOR = fileURLToPath(
  new URL("./generate-ticket-contract.mjs", import.meta.url)
);
const OUTPUT = fileURLToPath(new URL("./generated_ticket.rs", import.meta.url));
const CANONICAL = fileURLToPath(
  new URL("../contract/generated_tickets.rs", import.meta.url)
);

test("compatibility surface contains re-exports and no nominal ticket declarations", () => {
  const source = generateTicketContractSource();
  assert.equal(source, fs.readFileSync(OUTPUT, "utf8"));
  assert.match(source, /crate::contract::generated_tickets/);
  assert.doesNotMatch(source, /pub struct Ticket\s*\{/);
  assert.doesNotMatch(source, /pub enum TicketCodeFormat\s*\{/);
});

test("compatibility types are canonically identical in a compiled source graph", (t) => {
  const scratch = fs.mkdtempSync(
    path.join("/dev/shm", "ferry-ticket-compatibility-")
  );
  t.after(() => fs.rmSync(scratch, { recursive: true }));
  const root = path.join(scratch, "root.rs");
  fs.writeFileSync(
    root,
    `#![forbid(unsafe_code)]
pub mod contract {
    #[path = ${JSON.stringify(CANONICAL)}]
    pub mod generated_tickets;
}
pub mod api {
    #[path = ${JSON.stringify(OUTPUT)}]
    pub mod generated_ticket;
}
pub fn identity(value: contract::generated_tickets::Ticket) -> api::generated_ticket::Ticket {
    value
}
fn main() {}
`
  );
  const compiled = spawnSync(
    process.env.RUSTC ??
      "/home/linuxbrew/.linuxbrew/Cellar/rust/1.97.1/bin/rustc",
    [
      "--edition=2024",
      "-Dwarnings",
      root,
      "-o",
      path.join(scratch, "identity"),
    ],
    { encoding: "utf8", timeout: 120_000 }
  );
  assert.equal(
    compiled.status,
    0,
    `canonical identity compile failed:\n${compiled.stdout}\n${compiled.stderr}`
  );
});

test("CLI check and stdout modes preserve the exact compatibility artifact", () => {
  const current = spawnSync(process.execPath, [GENERATOR, "--check"], {
    encoding: "utf8",
    timeout: 120_000,
  });
  assert.equal(current.status, 0, `${current.stdout}\n${current.stderr}`);
  assert.match(current.stdout, /compatibility surface is current/);
  const stdout = spawnSync(process.execPath, [GENERATOR, "--stdout"], {
    encoding: "utf8",
    timeout: 120_000,
  });
  assert.equal(stdout.status, 0, stdout.stderr);
  assert.equal(stdout.stdout, fs.readFileSync(OUTPUT, "utf8"));
});

// exercise the actual standalone CLI in a bounded disposable source mirror
test("standalone check rejects stale canonical output", (t) => {
  const root = path.resolve(path.dirname(GENERATOR), "../../..");
  const scratch = fs.mkdtempSync(path.join("/dev/shm", "ferry-ticket-stale-"));
  t.after(() => fs.rmSync(scratch, { recursive: true }));
  const files = [
    "rust/src/api/generate-ticket-contract.mjs",
    "rust/src/api/generated_ticket.rs",
    "rust/tools/generate-ticket-contract.mjs",
    "rust/src/contract/generated_tickets.rs",
    "shared/contracts/tickets.ts",
    "shared/lib/tickets.ts",
    "shared/data/terminals.json",
    "shared/data/wsf-core.json",
  ];
  // copy only the source dependencies needed by the real generator
  for (const file of files) {
    const destination = path.join(scratch, file);
    fs.mkdirSync(path.dirname(destination), { recursive: true });
    fs.copyFileSync(path.join(root, file), destination);
  }
  fs.symlinkSync(
    path.join(root, "node_modules"),
    path.join(scratch, "node_modules"),
    "dir"
  );
  const cli = path.join(scratch, "rust/src/api/generate-ticket-contract.mjs");
  const options = { encoding: "utf8", timeout: 120_000 };
  const current = spawnSync(process.execPath, [cli, "--check"], options);
  assert.equal(current.status, 0, current.stderr);
  fs.appendFileSync(
    path.join(scratch, "rust/src/contract/generated_tickets.rs"),
    "// stale fixture\n"
  );
  const stale = spawnSync(process.execPath, [cli, "--check"], options);
  assert.equal(stale.status, 1, stale.stdout);
  assert.match(stale.stderr, /canonical ticket contract is stale/);
});
