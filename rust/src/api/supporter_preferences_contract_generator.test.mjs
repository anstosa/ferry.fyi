import assert from "node:assert/strict";
import fs from "node:fs";
import path from "node:path";
import test from "node:test";

import { generateSupporterPreferencesContractSource } from "./supporter_preferences_contract_generator.mjs";

const fixtureRoots = [];
const SOURCE = `
export type SupporterLifecycleState =
  | "active"
  | "billing-issue"
  | "cancelled-active"
  | "expired"
  | "grace"
  | "none"
  | "refunded"
  | "revoked"
  | "unknown-inactive";
export type SupporterPlanInterval = "month" | "unknown" | "year";
export type SupporterStore =
  "app_store" | "play_store" | "rc_billing" | "unknown";

export interface SupporterSummary {
  active: boolean;
  activeUntil: string | null;
  adsEnabled: boolean;
  lifecycleState: SupporterLifecycleState;
  resolved: boolean;
  revision: string;
}

export interface SupporterSource {
  activeUntil: string | null;
  lifecycleState: SupporterLifecycleState;
  planInterval: SupporterPlanInterval;
  productIdentifier: string;
  store: SupporterStore;
  willRenew: boolean;
}

export interface SupporterCheckoutAvailability {
  android: boolean;
  ios: boolean;
  web: boolean;
}

export interface SupporterStatus extends SupporterSummary {
  appUserId: string;
  checkoutAvailability: SupporterCheckoutAvailability;
  degradedCode: string | null;
  lastReconciledAt: string | null;
  lastVerifiedAt: string | null;
  supporterBadgeVisible: boolean;
  sources: SupporterSource[];
}
`;

// write one bounded compiler root in private memory
function writeFixture(source = SOURCE) {
  const root = fs.mkdtempSync(
    path.join("/dev/shm", "ferry-supporter-preferences-")
  );
  fixtureRoots.push(root);
  const sourcePath = path.join(root, "shared/contracts/supporter.ts");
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

// prove local paths never enter generated output
test("generation is path independent", () => {
  assert.equal(
    generateSupporterPreferencesContractSource(writeFixture()),
    generateSupporterPreferencesContractSource(writeFixture())
  );
});

// prove the complete reachable response graph crosses the compiler boundary
test("generation preserves the canonical supporter status graph", () => {
  const generated = generateSupporterPreferencesContractSource(writeFixture());
  // the preference-specific compiler proof must re-export rather than duplicate the canonical types
  assert.match(generated, /pub use crate::contract::generated_supporter::\{/);
  assert.match(generated, /SupporterStatus, SupporterStore, SupporterSummary,/);
  assert.doesNotMatch(generated, /pub (?:struct|enum) Supporter/);
});

// reject public response widening instead of silently dropping data
test("generation rejects an added status field", () => {
  const fixture = writeFixture(
    SOURCE.replace(
      "  sources: SupporterSource[];",
      "  sources: SupporterSource[];\n  privatePolicy: boolean;"
    )
  );
  assert.throws(
    () => generateSupporterPreferencesContractSource(fixture),
    /SupporterStatus: expected fields/
  );
});

// reject inheritance drift that changes flattened response fields
test("generation rejects status inheritance drift", () => {
  const fixture = writeFixture(
    SOURCE.replace(
      "interface SupporterStatus extends SupporterSummary",
      "interface SupporterStatus"
    )
  );
  assert.throws(
    () => generateSupporterPreferencesContractSource(fixture),
    /SupporterStatus: expected base SupporterSummary/
  );
});

// reject exact nullability and wire type drift
test("generation rejects nullable field drift", () => {
  const fixture = writeFixture(
    SOURCE.replace("  degradedCode: string | null;", "  degradedCode?: string;")
  );
  assert.throws(
    () => generateSupporterPreferencesContractSource(fixture),
    /SupporterStatus.degradedCode: expected required string \| null/
  );
});

// reject literal drift at the canonical enum boundary
test("generation rejects lifecycle literal drift", () => {
  const fixture = writeFixture(
    SOURCE.replace('  | "refunded"', '  | "refund"')
  );
  assert.throws(
    () => generateSupporterPreferencesContractSource(fixture),
    /SupporterLifecycleState: expected literals/
  );
});

// retain source provenance even when the reachable schema is stable
test("source provenance changes independently of schema", () => {
  const original = generateSupporterPreferencesContractSource(writeFixture());
  const mutated = generateSupporterPreferencesContractSource(
    writeFixture(`${SOURCE}\n// provenance mutation\n`)
  );
  assert.notEqual(mutated, original);
  assert.match(mutated, /SUPPORTER_PREFERENCES_SOURCE_SHA256/);
});
