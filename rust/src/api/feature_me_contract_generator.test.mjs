import assert from "node:assert/strict";
import fs from "node:fs";
import path from "node:path";
import test from "node:test";

import { generateFeatureMeContractSource } from "./feature_me_contract_generator.mjs";

const fixtureRoots = [];
const SOURCE = `
export const getFeatureFlagsForSubject = async (_subject: string) => ({
  automaticLeaderboardCheckinsEnabled: false,
  leaderboardsEnabled: true,
});
`;

// write one bounded compiler root in private memory
function writeFixture(source = SOURCE) {
  const root = fs.mkdtempSync(path.join("/dev/shm", "ferry-feature-me-"));
  fixtureRoots.push(root);
  const sourcePath = path.join(root, "server/lib/leaderboardFlags.ts");
  fs.mkdirSync(path.dirname(sourcePath), { recursive: true });
  fs.writeFileSync(sourcePath, source);
  return { sourcePath };
}

// remove only bounded compiler fixtures
test.after(() => {
  // clean every owned temporary root
  for (const root of fixtureRoots) {
    fs.rmSync(root, { force: true, recursive: true });
  }
});

// prove source paths never enter generated output
test("generation is path independent", () => {
  assert.equal(
    generateFeatureMeContractSource(writeFixture()),
    generateFeatureMeContractSource(writeFixture())
  );
});

// prove both inferred response booleans cross the compiler boundary
test("generation preserves the authenticated feature response", () => {
  const generated = generateFeatureMeContractSource(writeFixture());
  assert.match(generated, /pub struct FeatureMeFlags \{/);
  assert.match(generated, /pub automatic_leaderboard_checkins_enabled: bool,/);
  assert.match(generated, /pub leaderboards_enabled: bool,/);
});

// reject response widening instead of silently omitting a field
test("generation rejects widened responses", () => {
  const fixture = writeFixture(
    SOURCE.replace(
      "  leaderboardsEnabled: true,",
      "  leaderboardsEnabled: true,\n  privatePolicy: true,"
    )
  );
  assert.throws(
    () => generateFeatureMeContractSource(fixture),
    /expected fields/
  );
});

// reject inferred wire type drift
test("generation rejects non-boolean decisions", () => {
  const fixture = writeFixture(
    SOURCE.replace("leaderboardsEnabled: true", 'leaderboardsEnabled: "yes"')
  );
  assert.throws(
    () => generateFeatureMeContractSource(fixture),
    /leaderboardsEnabled: expected required boolean/
  );
});

// retain provenance changes even when the inferred schema is stable
test("source provenance changes independently of schema", () => {
  const original = generateFeatureMeContractSource(writeFixture());
  const mutated = generateFeatureMeContractSource(
    writeFixture(`${SOURCE}\n// provenance mutation\n`)
  );
  assert.notEqual(mutated, original);
  assert.match(mutated, /FEATURE_ME_SOURCE_SHA256/);
});
