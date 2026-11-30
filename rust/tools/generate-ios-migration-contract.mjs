#!/usr/bin/env node

import fs from "node:fs";
import path from "node:path";
import process from "node:process";
import { fileURLToPath, URL } from "node:url";

import { generateIosMigrationContractSource } from "./generate-schedule-contract.mjs";

const output = fileURLToPath(
  new URL("../src/contract/generated_ios_migration.rs", import.meta.url)
);

// generate an exact output or refuse an unrecognized command
function main(args) {
  const mode = args[0] ?? "--check";
  if (args.length > 1 || !["--check", "--stdout", "--write"].includes(mode)) {
    throw new Error(
      "usage: generate-ios-migration-contract.mjs [--check|--stdout|--write]"
    );
  }
  const source = generateIosMigrationContractSource();
  // present content without creating generated repository state
  if (mode === "--stdout") {
    process.stdout.write(source);
    return;
  }
  // compare against the pinned generated copy unless explicitly regenerating
  if (mode === "--check") {
    if (!fs.existsSync(output) || fs.readFileSync(output, "utf8") !== source) {
      throw new Error(
        "iOS migration contract output is stale; run generate-ios-migration-contract.mjs --write"
      );
    }
  } else {
    const temporary = `${output}.${process.pid}.tmp`;
    fs.writeFileSync(temporary, source, { flag: "wx" });
    fs.renameSync(temporary, output);
  }
  process.stdout.write(
    `Rust iOS migration contract ${mode === "--check" ? "is current" : `wrote ${path.basename(output)}`}\n`
  );
}

try {
  main(process.argv.slice(2));
} catch (error) {
  process.stderr.write(`generate-ios-migration-contract: ${error.message}\n`);
  process.exitCode = 1;
}
