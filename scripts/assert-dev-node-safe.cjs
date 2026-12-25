"use strict";

const console = require("node:console");
const { lstatSync, readFileSync } = require("node:fs");
const { homedir } = require("node:os");
const { dirname, join, resolve } = require("node:path");
const process = require("node:process");

// read metadata only, never load executable files from the dependency tree
function patchedVersion(packagePath, floor) {
  let version;
  try {
    version = JSON.parse(readFileSync(packagePath, "utf8")).version;
  } catch {
    return false;
  }
  const stable =
    typeof version === "string" &&
    /^(\d{1,6})\.(\d{1,6})\.(\d{1,6})$/u.exec(version);
  // require an installed stable patch with an ordered version tuple
  if (!stable) {
    return false;
  }
  const installed = stable.slice(1).map(Number);
  // compare the major, minor, and patch in order
  for (let index = 0; index < floor.length; index += 1) {
    // the first differing component decides
    if (installed[index] !== floor[index]) {
      return installed[index] > floor[index];
    }
  }
  return true;
}

// treat a dangling quarantine symlink or an unreadable marker as blocked
function existsOrUnreadable(path) {
  try {
    lstatSync(path);
    return true;
  } catch (error) {
    return error.code !== "ENOENT";
  }
}

// gate ordinary dev startup before reading local credentials or importing vite
function assertDevNodeSafe(
  home = homedir(),
  modules = resolve(dirname(module.filename), "..", "node_modules")
) {
  // an incident marker takes precedence over installed package versions
  if (
    existsOrUnreadable(join(home, ".config", "ferry-fyi", "dev-node-quarantine.json"))
  ) {
    throw new Error(
      "Development Node stack is quarantined; complete incident recovery first."
    );
  }
  const vite = join(modules, "vite");
  const nestedRolldown = join(vite, "node_modules", "rolldown");
  // prefer the actual vite-local dependency when one has been installed
  const rolldown = existsOrUnreadable(nestedRolldown)
    ? nestedRolldown
    : join(modules, "rolldown");
  // refuse missing or unpatched packages before executing their code
  if (
    !patchedVersion(join(vite, "package.json"), [8, 3, 7]) ||
    !patchedVersion(join(rolldown, "package.json"), [1, 2, 18])
  ) {
    throw new Error(
      "Development requires a clean install of Vite 8.3.7 and Rolldown 1.2.18 or newer."
    );
  }
}

// report a fixed nonsecret failure without continuing the launcher
function gateDevNode() {
  try {
    assertDevNodeSafe();
  } catch (error) {
    console.error(error.message);
    process.exit(1);
  }
}

module.exports = { assertDevNodeSafe, gateDevNode };

// support direct invocation by the client and server package commands
if (require.main === module) {
  gateDevNode();
}
