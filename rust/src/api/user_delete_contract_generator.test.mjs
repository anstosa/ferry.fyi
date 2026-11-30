import assert from "node:assert/strict";
import fs from "node:fs";
import path from "node:path";
import test from "node:test";
import { fileURLToPath } from "node:url";

import { generateUserDeleteContractSource } from "./user_delete_contract_generator.mjs";

const REPOSITORY_ROOT = path.resolve(
  path.dirname(fileURLToPath(import.meta.url)),
  "../../.."
);
const CONTRACT_DIRECTORY = path.join(REPOSITORY_ROOT, "shared/contracts");
const USER_SOURCE = fs.readFileSync(
  path.join(CONTRACT_DIRECTORY, "user.ts"),
  "utf8"
);
const JSON_SOURCE = fs.readFileSync(
  path.join(CONTRACT_DIRECTORY, "json.ts"),
  "utf8"
);
const SUPPORTER_SOURCE = fs.readFileSync(
  path.join(CONTRACT_DIRECTORY, "supporter.ts"),
  "utf8"
);
const fixtureRoots = [];

// write one bounded user contract graph in private memory
function writeFixture(source = USER_SOURCE) {
  const root = fs.mkdtempSync(path.join("/dev/shm", "ferry-user-delete-"));
  fixtureRoots.push(root);
  const directory = path.join(root, "shared/contracts");
  fs.mkdirSync(directory, { recursive: true });
  fs.writeFileSync(path.join(directory, "json.ts"), JSON_SOURCE);
  fs.writeFileSync(path.join(directory, "supporter.ts"), SUPPORTER_SOURCE);
  const sourcePath = path.join(directory, "user.ts");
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

// prove source locations never enter generated output
test("generation is path independent", () => {
  assert.equal(
    generateUserDeleteContractSource(writeFixture()),
    generateUserDeleteContractSource(writeFixture())
  );
});

// preserve confirmation, acknowledgement, and result literals
test("generation preserves deletion request and result", () => {
  const generated = generateUserDeleteContractSource(writeFixture());
  assert.match(
    generated,
    /pub use crate::contract::generated_user::\{\s+ACCOUNT_DELETION_CONFIRMATION, AccountDeletionResult, AccountDeletionStatus,\s+\};/
  );
  assert.match(generated, /pub struct AccountDeletionPayload \{/);
  assert.match(generated, /pub continuing_billing_acknowledged: Option<bool>,/);
  assert.doesNotMatch(generated, /pub enum AccountDeletionStatus/);
});

// track destructive confirmation changes through generated output
test("generation tracks confirmation drift", () => {
  const source = USER_SOURCE.replace(
    'ACCOUNT_DELETION_CONFIRMATION = "DELETE"',
    'ACCOUNT_DELETION_CONFIRMATION = "YES"'
  );
  const generated = generateUserDeleteContractSource(writeFixture(source));
  assert.match(generated, /USER_DELETE_SCHEMA_SHA256/);
  assert.notEqual(generated, generateUserDeleteContractSource(writeFixture()));
});

// reject request field widening instead of ignoring it
test("generation rejects widened payloads", () => {
  const source = USER_SOURCE.replace(
    "  continuingBillingAcknowledged?: boolean;",
    "  continuingBillingAcknowledged?: boolean;\n  rawProviderState?: string;"
  );
  assert.throws(
    () => generateUserDeleteContractSource(writeFixture(source)),
    /AccountDeletionPayload: expected fields/
  );
});

// reject optionality drift on the billing acknowledgement
test("generation rejects acknowledgement type drift", () => {
  const source = USER_SOURCE.replace(
    "  continuingBillingAcknowledged?: boolean;",
    "  continuingBillingAcknowledged: string;"
  );
  assert.throws(
    () => generateUserDeleteContractSource(writeFixture(source)),
    /continuingBillingAcknowledged: expected optional boolean/
  );
});

// retain provenance changes even when schema stays stable
test("source provenance changes independently of schema", () => {
  const original = generateUserDeleteContractSource(writeFixture());
  const mutated = generateUserDeleteContractSource(
    writeFixture(`${USER_SOURCE}\n// provenance mutation\n`)
  );
  assert.notEqual(mutated, original);
  assert.match(mutated, /USER_DELETE_SOURCE_SHA256/);
});
