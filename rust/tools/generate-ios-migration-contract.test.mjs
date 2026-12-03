import assert from "node:assert/strict";
import fs from "node:fs";
import path from "node:path";
import test from "node:test";
import { URL } from "node:url";

import { generateIosMigrationContractSource } from "./generate-schedule-contract.mjs";

const canonical = fs.readFileSync(
  new URL("../../shared/contracts/iosMigration.ts", import.meta.url),
  "utf8"
);
const generated = new URL(
  "../src/contract/generated_ios_migration.rs",
  import.meta.url
);

// compile mutations without changing the repository or evaluating Auth0 code
function generateFixture(t, source = canonical, foreign) {
  const scratch = fs.mkdtempSync("/dev/shm/ferry-ios-contract-");
  t.after(() => fs.rmSync(scratch, { recursive: true }));
  const iosPath = path.join(scratch, "iosMigration.ts");
  fs.writeFileSync(iosPath, source);
  // an imported alias must not silently become the canonical discriminant
  if (foreign) fs.writeFileSync(path.join(scratch, "foreign.ts"), foreign);
  return generateIosMigrationContractSource({ iosPath });
}

test("iOS generation is deterministic, path-independent, and checked in", (t) => {
  const first = generateFixture(t);
  assert.equal(first, generateFixture(t));
  assert.equal(first, fs.readFileSync(generated, "utf8"));
});

test("iOS state controls whether the response carries an email", (t) => {
  const output = generateFixture(t);
  assert.match(
    output,
    /Complete \{ email: String \},\s+Eligible \{ email: String \},\s+Unsupported,/
  );
  assert.match(output, /Self::Unsupported => IosMigrationState::Unsupported/);
  assert.match(
    output,
    /pub const AUTH0_DATABASE_CONNECTION: &str = "Username-Password-Authentication"/
  );
  assert.match(
    output,
    /pub const AUTH0_GOOGLE_CONNECTION: &str = "google-oauth2"/
  );
  assert.doesNotMatch(output, /pub fn is_ios_migration_link_request/);
});

test("tagged payloads retain optional required-null and inline shape changes", (t) => {
  const output = generateFixture(
    t,
    canonical.replace(
      "email: string; state:",
      "email: string; details?: { confirmedAt: string | null } | null; state:"
    )
  );
  assert.match(output, /pub confirmed_at: Option<String>/);
  const tagged = output.split("pub enum IosMigrationStatus {")[1];
  assert.equal(
    tagged.match(
      /details: Option<Option<IosMigrationStatusByCompleteEligibleDetails>>/g
    )?.length,
    2
  );
});

test("widened, missing, optional, and overlapping tags cannot be emitted", (t) => {
  assert.throws(
    () =>
      generateFixture(
        t,
        canonical.replace('Exclude<IosMigrationState, "unsupported">', "string")
      ),
    /state must resolve to canonical IosMigrationState literals/
  );
  assert.throws(
    () =>
      generateFixture(
        t,
        canonical.replace(
          'Exclude<IosMigrationState, "unsupported">',
          '"complete"'
        )
      ),
    /unhandled IosMigrationState literal/
  );
  assert.throws(
    () =>
      generateFixture(
        t,
        canonical.replace('state: "unsupported" }', 'state?: "unsupported" }')
      ),
    /expected one required state tag/
  );
  assert.throws(
    () =>
      generateFixture(
        t,
        canonical.replace(
          'Exclude<IosMigrationState, "unsupported">',
          "IosMigrationState"
        )
      ),
    /overlapping tag unsupported/
  );
});

test("additional data exports are generated and unknown value kinds fail closed", (t) => {
  assert.match(
    generateFixture(
      t,
      `${canonical}\nexport interface AdditionalIosResult { accepted: boolean; }`
    ),
    /pub struct AdditionalIosResult \{\s+pub accepted: bool,/
  );
  assert.throws(
    () =>
      generateFixture(t, `${canonical}\nexport const unknownRuntime = true;`),
    /unclassified export unknownRuntime/
  );
  assert.throws(
    () =>
      generateFixture(
        t,
        canonical.replace('= "google-oauth2"', '= "google-" + "oauth2"')
      ),
    /must be a const string literal/
  );
  assert.throws(
    () => generateFixture(t, `${canonical}\nexport type TsNumber = "wrong";`),
    /reserved Rust output name TsNumber/
  );
});

test("shadowed Exclude and external aliases cannot define discriminants", (t) => {
  assert.throws(
    () =>
      generateFixture(
        t,
        `type Exclude<T, U> = "complete" | "eligible";\n${canonical}`
      ),
    /from a local declaration or built-in Exclude/
  );
  assert.throws(
    () =>
      generateFixture(
        t,
        `import type { MatchingTags } from "./foreign";\n${canonical.replace(
          'Exclude<IosMigrationState, "unsupported">',
          "MatchingTags"
        )}`,
        'export type MatchingTags = "complete" | "eligible";'
      ),
    /from a local declaration or built-in Exclude/
  );
});
