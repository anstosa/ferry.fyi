"use strict";

const { strict: assert } = require("node:assert");
const { mkdirSync, mkdtempSync, rmSync, symlinkSync, writeFileSync } = require("node:fs");
const { tmpdir } = require("node:os");
const { dirname, join } = require("node:path");
const { test } = require("node:test");
const { assertDevNodeSafe } = require("../../scripts/assert-dev-node-safe.cjs");

// install fixture metadata only, not executable dependencies
function version(modules, name, value) {
  const manifest = join(modules, name, "package.json");
  mkdirSync(dirname(manifest), { recursive: true });
  writeFileSync(manifest, JSON.stringify({ version: value }));
}

// verify quarantine precedence and both published patch boundaries
test("dev Node startup fails closed before trusting the dependency tree", (t) => {
  const home = mkdtempSync(join(tmpdir(), "ferry-node-safety-"));
  // remove only the isolated fixture files
  t.after(() => rmSync(home, { recursive: true, force: true }));
  const modules = join(home, "node_modules");
  const quarantine = join(home, ".config", "ferry-fyi", "dev-node-quarantine.json");
  mkdirSync(dirname(quarantine), { recursive: true });
  symlinkSync(join(home, "missing-marker-target"), quarantine);
  assert.throws(
    // verify a dangling marker is still authoritative
    () => assertDevNodeSafe(home, modules),
    /quarantined/u
  );
  rmSync(quarantine);

  version(modules, "vite", "8.3.6");
  version(modules, "rolldown", "1.2.18");
  // an old vite blocks startup even with a safe rolldown version
  assert.throws(() => assertDevNodeSafe(home, modules), /clean install/u);
  version(modules, "vite", "8.3.7");
  version(modules, "rolldown", "1.2.17");
  // the independent rolldown floor must also hold
  assert.throws(() => assertDevNodeSafe(home, modules), /clean install/u);
  version(modules, "rolldown", "1.2.18");
  assertDevNodeSafe(home, modules);

  version(modules, "vite/node_modules/rolldown", "1.2.16");
  // a stale nested copy wins resolution before the safe hoisted package
  assert.throws(() => assertDevNodeSafe(home, modules), /clean install/u);
  version(modules, "vite/node_modules/rolldown", "1.2.19");
  assertDevNodeSafe(home, modules);
});
