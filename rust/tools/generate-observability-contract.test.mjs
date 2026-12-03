import assert from "node:assert/strict";
import fs from "node:fs";
import path from "node:path";
import test from "node:test";
import { URL } from "node:url";

import { generateObservabilityContractSource } from "./generate-observability-contract.mjs";

const canonical = fs.readFileSync(
  new URL("../../shared/lib/observability.ts", import.meta.url),
  "utf8"
);

// compile one private source fixture without touching the repository output
function generateFixture(t, source = canonical) {
  const scratch = fs.mkdtempSync("/dev/shm/ferry-observability-contract-");
  // remove bounded fixture bytes after each mutation
  t.after(() => fs.rmSync(scratch, { recursive: true }));
  const sourcePath = path.join(scratch, "observability.ts");
  fs.writeFileSync(sourcePath, source);
  return generateObservabilityContractSource({ sourcePath });
}

// pin deterministic full graph generation and the checked-in result
test("generates every classified observability contact deterministically", (t) => {
  const output = generateFixture(t);
  assert.equal(output, generateFixture(t));
  assert.equal(
    output,
    fs.readFileSync(
      new URL("../src/contract/generated_observability.rs", import.meta.url),
      "utf8"
    )
  );
  assert.match(output, /pub const OBSERVABILITY_SCHEMA_VERSION: u32 = 1;/);
  assert.match(output, /pub enum SourceAgeResult/);
  assert.match(output, /pub enum SourceTimestamp/);
  assert.match(output, /pub enum OperationLagOutcome/);
  assert.match(output, /pub struct OperationLagInput/);
  assert.match(output, /pub struct OperationLagResult/);
  assert.match(output, /pub struct AvailabilityInput/);
  assert.match(output, /pub struct AvailabilityResult/);
});

// reject field optionality nullability readonly and literal-set drift
test("rejects mutations to the seven exact data exports", (t) => {
  const mutations = [
    canonical.replace(
      "plannedMaintenanceAttempts?: number;",
      "plannedMaintenanceAttempts: number;"
    ),
    canonical.replace("endedAt: string | null;", "endedAt?: string | null;"),
    canonical.replace("cadenceMs: number;", "readonly cadenceMs: number;"),
    canonical.replace(
      '"future" | "invalid" | "unavailable"',
      '"future" | "invalid"'
    ),
    canonical.replace(
      '"failed" | "idle" | "running" | "succeeded"',
      '"failed" | "idle" | "paused" | "running" | "succeeded"'
    ),
    canonical.replace(
      "availability: number | null;",
      "availability?: number | null;"
    ),
  ];
  // each contract mutation must fail before rust rendering
  for (const source of mutations) {
    assert.throws(
      () => generateFixture(t, source),
      /expected|rejected|unsupported/
    );
  }
});

// reject callable widening and future unclassified exports
test("rejects readonly parameter nullish and export classification drift", (t) => {
  const mutations = [
    canonical.replace("values: readonly number[]", "values: number[]"),
    canonical.replace(
      "sourceTimestamp: string | null | undefined;",
      "sourceTimestamp: string | null;"
    ),
    canonical.replace(
      "): number | null => {",
      "): number | null | undefined => {"
    ),
  ];
  // each callable mutation must fail closed
  for (const source of mutations) {
    assert.throws(
      () => generateFixture(t, source),
      /expected|rejected|unsupported/
    );
  }
  assert.throws(
    () => generateFixture(t, `${canonical}\nexport const futureMetric = 1;\n`),
    /unclassified export futureMetric/
  );
  assert.throws(
    () =>
      generateFixture(
        t,
        canonical.replace("export type SourceAgeResult", "type SourceAgeResult")
      ),
    /required export SourceAgeResult is missing/
  );
});

// reject malformed input through the real typescript compiler
test("rejects compiler-invalid source before extraction", (t) => {
  assert.throws(
    () =>
      generateFixture(
        t,
        canonical.replace(
          "return numerator / denominator;",
          "return missingName;"
        )
      ),
    /typescript compiler rejected observability source/
  );
});
