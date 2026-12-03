import assert from "node:assert/strict";
import fs from "node:fs";
import path from "node:path";
import test from "node:test";
import { URL } from "node:url";

import { generateAdminContractSource } from "./generate-schedule-contract.mjs";

const canonical = fs.readFileSync(
  new URL("../../shared/contracts/admin.ts", import.meta.url),
  "utf8"
);

// keep edited compiler fixtures outside the repository
function generateFixture(t, source = canonical) {
  const scratch = fs.mkdtempSync("/dev/shm/ferry-admin-contract-");
  t.after(() => fs.rmSync(scratch, { recursive: true }));
  const adminPath = path.join(scratch, "admin.ts");
  fs.writeFileSync(adminPath, source);
  return generateAdminContractSource({ adminPath });
}

test("admin generation preserves every ordered confirmation action and directory payload", (t) => {
  const output = generateFixture(t);
  assert.equal(output, generateFixture(t));
  assert.equal(
    output,
    fs.readFileSync(
      new URL("../src/contract/generated_admin.rs", import.meta.url),
      "utf8"
    )
  );
  const list = canonical
    .split("adminConfirmationActions = [")[1]
    .split("] as const")[0];
  assert.deepEqual(
    [...output.matchAll(/Self::\w+ => "([^"]+)",/g)].map((match) => match[1]),
    [...list.matchAll(/"([^"]+)"/g)].map((match) => match[1])
  );
  assert.match(output, /pub action: AdminConfirmationAction,/);
  assert.match(output, /pub email: Option<String>,\s+pub subject: String,/);
  assert.match(output, /pub items: Vec<AdminUserListItem>,/);
});

test("admin action allowlist changes flow to the typed array and parser", (t) => {
  const output = generateFixture(
    t,
    canonical.replace(
      '"clear-cache",',
      '"clear-cache",\n  "reviewed-new-action",'
    )
  );
  assert.match(
    output,
    /AdminConfirmationAction::ClearCache,\s+AdminConfirmationAction::ReviewedNewAction,/
  );
  assert.match(
    output,
    /"reviewed-new-action" => Some\(Self::ReviewedNewAction\)/
  );
});

test("admin tuple widening, unexpected runtime values and normalization collisions are rejected", (t) => {
  assert.throws(
    () => generateFixture(t, canonical.replace("] as const;", "];")),
    /must be an as-const string tuple/
  );
  assert.throws(
    () =>
      generateFixture(
        t,
        canonical.replace('"schedule-ad-campaign",', '"force sign out",')
      ),
    /duplicate Rust enum variant/
  );
  assert.throws(
    () =>
      generateFixture(
        t,
        `${canonical}\nexport const unspecifiedOperation = true;`
      ),
    /unclassified export unspecifiedOperation/
  );
});
