#!/usr/bin/env node

import fs from "node:fs";
import path from "node:path";
import process from "node:process";
import { fileURLToPath, pathToFileURL } from "node:url";

import { generateTicketContract } from "../../tools/generate-ticket-contract.mjs";

const ROOT = path.resolve(
  path.dirname(fileURLToPath(import.meta.url)),
  "../../.."
);
const OUTPUT = path.join(ROOT, "rust/src/api/generated_ticket.rs");
const CANONICAL_OUTPUT = path.join(
  ROOT,
  "rust/src/contract/generated_tickets.rs"
);

// report one compatibility surface generation failure
class TicketCompatibilityGenerationError extends Error {
  // retain a stable generator error for the checked legacy entrypoint
  constructor(message) {
    super(message);
    this.name = "TicketCompatibilityGenerationError";
  }
}

// render only re-exports from the canonical generated contract
export function generateTicketContractSource() {
  // validate the canonical TS-derived artifact before exposing compatibility names
  const canonical = generateTicketContract();
  // reject a stale shared type graph before validating the compatibility surface
  if (
    !fs.existsSync(CANONICAL_OUTPUT) ||
    fs.readFileSync(CANONICAL_OUTPUT, "utf8") !== canonical
  ) {
    throw new TicketCompatibilityGenerationError(
      "canonical ticket contract is stale; run rust/tools/generate-ticket-contract.mjs --write"
    );
  }
  return `// @generated compatibility surface; canonical source is rust/src/contract/generated_tickets.rs.

pub use crate::contract::generated_tickets::{
    ReservationAccount, ReservationAccountType, TICKET_LOOKUP_USER_AGENT_PROFILES,
    TICKET_SCHEMA_SHA256, TICKET_SOURCE_SHA256, Ticket, TicketCodeFormat,
    TicketLookupAdminSettings, TicketLookupUserAgentProfile, TicketLookupUserAgentProfileId,
    TicketLookupUserAgentProfileRecord, TicketStorage, TicketStorageType,
};
`;
}

// parse one narrow compatibility generator mode
function parseMode(args) {
  // preserve the historical default drift check
  if (args.length === 0) {
    return "check";
  }
  // accept one explicit supported command only
  if (
    args.length === 1 &&
    ["--check", "--stdout", "--write"].includes(args[0])
  ) {
    return args[0].slice(2);
  }
  throw new TicketCompatibilityGenerationError(
    "usage: generate-ticket-contract.mjs [--check|--stdout|--write]"
  );
}

// execute the compatibility drift check or atomic write
function main(args) {
  const mode = parseMode(args);
  const source = generateTicketContractSource();
  // print without repository mutation
  if (mode === "stdout") {
    process.stdout.write(source);
    return;
  }
  // update the one generated compatibility file atomically
  if (mode === "write") {
    const temporary = `${OUTPUT}.${process.pid}.tmp`;
    fs.writeFileSync(temporary, source, { flag: "wx" });
    fs.renameSync(temporary, OUTPUT);
    process.stdout.write("wrote rust/src/api/generated_ticket.rs\n");
    return;
  }
  // reject missing or stale compatibility output
  if (!fs.existsSync(OUTPUT) || fs.readFileSync(OUTPUT, "utf8") !== source) {
    throw new TicketCompatibilityGenerationError(
      "generated ticket compatibility surface is stale; run with --write"
    );
  }
  process.stdout.write("generated ticket compatibility surface is current\n");
}

const isEntrypoint =
  process.argv[1] !== undefined &&
  pathToFileURL(path.resolve(process.argv[1])).href === import.meta.url;
// execute only as a direct command
if (isEntrypoint) {
  try {
    main(process.argv.slice(2));
  } catch (error) {
    const message = error instanceof Error ? error.message : String(error);
    process.stderr.write(`generate-ticket-contract: ${message}\n`);
    process.exitCode = 1;
  }
}
