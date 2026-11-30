#!/usr/bin/env node
// Verify the fare field-order generator is deterministic and current.

import assert from "node:assert/strict";
import { spawnSync } from "node:child_process";
import path from "node:path";
import { fileURLToPath } from "node:url";

const HERE = path.dirname(fileURLToPath(import.meta.url));
const GENERATOR = path.join(HERE, "public_fare_route_wire_generate.mjs");

// Run check mode through the installed Node executable.
const result = spawnSync(process.execPath, [GENERATOR, "--check"], {
  encoding: "utf8",
});
assert.equal(result.status, 0, result.stderr || result.stdout);
