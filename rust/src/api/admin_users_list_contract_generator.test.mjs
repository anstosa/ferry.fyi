import assert from "node:assert/strict";
import fs from "node:fs";
import path from "node:path";
import test from "node:test";
import { fileURLToPath } from "node:url";

import { generateAdminContractSource } from "../../tools/generate-schedule-contract.mjs";
import { generateAdminUsersListContractSource } from "./admin_users_list_contract_generator.mjs";

const REPOSITORY_ROOT = path.resolve(
  path.dirname(fileURLToPath(import.meta.url)),
  "../../.."
);
const SOURCE = fs.readFileSync(
  path.join(REPOSITORY_ROOT, "shared/contracts/admin.ts"),
  "utf8"
);
const fixtureRoots = [];

// write one bounded canonical source in private memory
function writeFixture(source = SOURCE) {
  const root = fs.mkdtempSync(path.join("/dev/shm", "ferry-admin-users-"));
  fixtureRoots.push(root);
  const sourcePath = path.join(root, "shared/contracts/admin.ts");
  const canonicalOutputPath = path.join(
    root,
    "rust/src/contract/generated_admin.rs"
  );
  fs.mkdirSync(path.dirname(sourcePath), { recursive: true });
  fs.mkdirSync(path.dirname(canonicalOutputPath), { recursive: true });
  fs.writeFileSync(sourcePath, source);
  fs.writeFileSync(
    canonicalOutputPath,
    generateAdminContractSource({ adminPath: sourcePath })
  );
  return { canonicalOutputPath, sourcePath };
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
    generateAdminUsersListContractSource(writeFixture()),
    generateAdminUsersListContractSource(writeFixture())
  );
});

// preserve the privacy-minimized directory response through canonical identity
test("generation reexports canonical admin directory types", () => {
  const generated = generateAdminUsersListContractSource(writeFixture());
  assert.match(
    generated,
    /pub use crate::contract::generated_admin::\{AdminUserList, AdminUserListItem\};/
  );
  assert.doesNotMatch(generated, /pub struct AdminUserList/);
  assert.match(generated, /ADMIN_USERS_LIST_SCHEMA_SHA256/);
  assert.match(generated, /ADMIN_USERS_LIST_SOURCE_SHA256/);
});

// fail closed when compatibility generation would target stale canonical Rust
test("generation rejects a stale canonical admin artifact", () => {
  const fixture = writeFixture();
  fs.appendFileSync(fixture.canonicalOutputPath, "\n// stale\n");
  assert.throws(
    () => generateAdminUsersListContractSource(fixture),
    /canonical admin contract is stale/
  );
});

// reject newly exposed identity fields
test("generation rejects widened directory items", () => {
  const source = SOURCE.replace(
    "  email?: string;\n  subject: string;",
    "  email?: string;\n  rawMetadata?: string;\n  subject: string;"
  );
  assert.throws(
    () => generateAdminUsersListContractSource(writeFixture(source)),
    /AdminUserListItem: expected fields/
  );
});

// reject email optionality drift
test("generation rejects required directory email", () => {
  const source = SOURCE.replace("  email?: string;", "  email: string;");
  assert.throws(
    () => generateAdminUsersListContractSource(writeFixture(source)),
    /AdminUserListItem.email: expected optional string/
  );
});

// reject paging wire type drift
test("generation rejects paging type drift", () => {
  const source = SOURCE.replace("  total: number;", "  total: string;");
  assert.throws(
    () => generateAdminUsersListContractSource(writeFixture(source)),
    /AdminUserList.total: expected required number/
  );
});

// retain source provenance independently of the schema
test("source provenance changes independently of schema", () => {
  const original = generateAdminUsersListContractSource(writeFixture());
  const mutated = generateAdminUsersListContractSource(
    writeFixture(`${SOURCE}\n// provenance mutation\n`)
  );
  assert.notEqual(mutated, original);
  assert.match(mutated, /ADMIN_USERS_LIST_SOURCE_SHA256/);
});
