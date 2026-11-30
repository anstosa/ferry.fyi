import assert from "node:assert/strict";
import fs from "node:fs";
import path from "node:path";
import test from "node:test";
import { URL } from "node:url";

import { generateSupporterContractSource } from "./generate-schedule-contract.mjs";

const canonical = fs.readFileSync(
  new URL("../../shared/contracts/supporter.ts", import.meta.url),
  "utf8"
);

// compile a private copy without running any supporter service callables
function generateFixture(t, source = canonical) {
  const scratch = fs.mkdtempSync("/dev/shm/ferry-supporter-contract-");
  t.after(() => fs.rmSync(scratch, { recursive: true }));
  const supporterPath = path.join(scratch, "supporter.ts");
  fs.writeFileSync(supporterPath, source);
  return generateSupporterContractSource({ supporterPath });
}

test("supporter output is deterministic and includes exact inherited fields and aliases", (t) => {
  const output = generateFixture(t);
  assert.equal(output, generateFixture(t));
  assert.equal(
    output,
    fs.readFileSync(
      new URL("../src/contract/generated_supporter.rs", import.meta.url),
      "utf8"
    )
  );
  const status = output.split("pub struct SupporterStatus {")[1].split("}")[0];
  assert.match(status, /pub revision: String,/);
  assert.match(status, /pub active_until: Option<String>,/);
  assert.match(status, /pub last_verified_at: Option<String>,/);
  assert.match(status, /pub sources: Vec<SupporterSource>,/);
  assert.match(output, /Self::VerificationPending => "verification_pending"/);
  assert.doesNotMatch(
    output,
    /pub fn (?:is_supporter_revision|get_inactive_supporter_summary)/
  );
});

test("supporter base edits propagate into both object shapes without losing absence", (t) => {
  const output = generateFixture(
    t,
    canonical.replace(
      "activeUntil: string | null;",
      "activeUntil?: string | null;"
    )
  );
  for (const name of ["SupporterStatus", "SupporterSummary"]) {
    const fields = output.split(`pub struct ${name} {`)[1].split("}")[0];
    assert.match(fields, /pub active_until: Option<Option<String>>,/);
  }
});

test("changed inheritance and unreviewed runtime exports fail closed", (t) => {
  assert.throws(
    () =>
      generateFixture(t, canonical.replace(" extends SupporterSummary", "")),
    /expected exact inheritance from SupporterSummary/
  );
  assert.throws(
    () =>
      generateFixture(
        t,
        canonical.replace(
          "export interface SupporterSummary",
          "interface SupporterSummary"
        )
      ),
    /required export SupporterSummary is missing/
  );
  assert.throws(
    () =>
      generateFixture(
        t,
        `${canonical}\nexport const other = "new classification";`
      ),
    /unclassified export other/
  );
});
