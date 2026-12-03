import assert from "node:assert/strict";
import { spawnSync } from "node:child_process";
import fs from "node:fs";
import path from "node:path";
import test from "node:test";
import { fileURLToPath } from "node:url";

import { generateBoardingRulesSource } from "./generate-boarding-rules.mjs";

const REPOSITORY_ROOT = path.resolve(
  path.dirname(fileURLToPath(import.meta.url)),
  "../../.."
);
const SOURCE = fs.readFileSync(
  path.join(REPOSITORY_ROOT, "shared/data/boardingRules.ts"),
  "utf8"
);
const ROUTES = fs.readFileSync(
  path.join(REPOSITORY_ROOT, "shared/data/route-terminal-ids.json"),
  "utf8"
);
const PINNED_RUSTC = "/home/linuxbrew/.linuxbrew/Cellar/rust/1.97.1/bin/rustc";
const roots = [];

// Write one bounded canonical-source fixture.
function fixture(source = SOURCE, routes = ROUTES) {
  const root = fs.mkdtempSync(path.join("/dev/shm", "ferry-boarding-rules-"));
  roots.push(root);
  const sourcePath = path.join(root, "boardingRules.ts");
  const routesPath = path.join(root, "route-terminal-ids.json");
  fs.writeFileSync(sourcePath, source);
  fs.writeFileSync(routesPath, routes);
  return { root, sourcePath, routesPath };
}

// Compile and execute one generated Rust policy in isolation.
function compileGenerated(root, generated) {
  const generatedPath = path.join(root, "generated_boarding_rules.rs");
  const harnessPath = path.join(root, "boarding_rules.rs");
  const binaryPath = path.join(root, "boarding_rules");
  fs.writeFileSync(generatedPath, generated);
  fs.writeFileSync(
    harnessPath,
    `#![forbid(unsafe_code)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum TravelMode { Bicycle, Drive, Transit, Walk }
#[path = "generated_boarding_rules.rs"] mod generated;
use generated::*;

#[test]
fn generated_policy_matches_observed_domain() {
    assert_eq!(BOARDING_RULES_SOURCE_SHA256.len(), 64);
    assert_eq!(BOARDING_ROUTES_SOURCE_SHA256.len(), 64);
    assert!(is_recommendation_direction("14", "5"));
    assert!(!is_recommendation_direction("14", "14"));
    assert!(!is_recommendation_direction("14", "999"));
    let drive = boarding_rule("14", "5", TravelMode::Drive).unwrap();
    assert_eq!(drive.advisory_seconds, 1200.0);
    assert_eq!(drive.cutoff_seconds, 180.0);
    assert_eq!(drive.verified_at, "2026-10-03");
    assert!(drive.source_url.ends_with("/first-time-riders"));
    let bicycle = boarding_rule("14", "5", TravelMode::Bicycle).unwrap();
    assert!(bicycle.source_url.ends_with("/bicycles"));
    assert_eq!(boarding_rule("999", "5", TravelMode::Walk), None);
}
`
  );
  const compiled = spawnSync(
    PINNED_RUSTC,
    [
      "--edition",
      "2024",
      "-D",
      "warnings",
      "--test",
      harnessPath,
      "-o",
      binaryPath,
    ],
    { encoding: "utf8" }
  );
  // Surface the exact compiler failure.
  if (compiled.status !== 0) {
    throw new Error(compiled.stderr || compiled.stdout);
  }
  const executed = spawnSync(binaryPath, ["--quiet"], { encoding: "utf8" });
  // Surface the exact runtime failure.
  if (executed.status !== 0) {
    throw new Error(executed.stderr || executed.stdout);
  }
}

test.after(() => {
  // Remove only the bounded fixture directories owned by this test.
  for (const root of roots) fs.rmSync(root, { force: true, recursive: true });
});

test("generation is path independent and matches the checked-in authority", () => {
  const first = fixture();
  const second = fixture();
  const generated = generateBoardingRulesSource(first);
  assert.equal(generated, generateBoardingRulesSource(second));
  assert.equal(
    generated,
    fs.readFileSync(
      path.join(REPOSITORY_ROOT, "rust/src/api/generated_boarding_rules.rs"),
      "utf8"
    )
  );
});

test("generated policy compiles and preserves exact route and mode results", () => {
  const input = fixture();
  compileGenerated(input.root, generateBoardingRulesSource(input));
});

test("generation rejects an unclassified export", () => {
  const input = fixture(`${SOURCE}\nexport const unexpectedPolicy = 1;\n`);
  assert.throws(
    () => generateBoardingRulesSource(input),
    /expected exports .*unexpectedPolicy/
  );
});

test("generation rejects route schema drift", () => {
  const parsed = JSON.parse(ROUTES);
  parsed["1"].unexpected = true;
  const input = fixture(SOURCE, JSON.stringify(parsed));
  assert.throws(() => generateBoardingRulesSource(input), /invalid route 1/);
});
