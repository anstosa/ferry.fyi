import assert from "node:assert/strict";
import fs from "node:fs";
import path from "node:path";
import test from "node:test";
import { fileURLToPath } from "node:url";

import { generateAddressSuggestionsContractSource } from "./generate-address-suggestions-contract.mjs";

const REPOSITORY_ROOT = path.resolve(
  path.dirname(fileURLToPath(import.meta.url)),
  "../../.."
);
const CANONICAL_SOURCE = fs.readFileSync(
  path.join(REPOSITORY_ROOT, "shared/contracts/addressSuggestions.ts"),
  "utf8"
);
const fixtureRoots = [];

// write one bounded compiler root in private memory
function writeFixture(source = CANONICAL_SOURCE) {
  const root = fs.mkdtempSync(
    path.join("/dev/shm", "ferry-address-suggestions-contract-")
  );
  fixtureRoots.push(root);
  const sourcePath = path.join(root, "addressSuggestions.ts");
  fs.writeFileSync(sourcePath, source);
  return { sourcePath };
}

// remove only bounded fixture storage
test.after(() => {
  // clean every owned test directory
  for (const root of fixtureRoots) {
    fs.rmSync(root, { force: true, recursive: true });
  }
});

// prove source locations never enter generated output
test("generation is path independent", () => {
  assert.equal(
    generateAddressSuggestionsContractSource(writeFixture()),
    generateAddressSuggestionsContractSource(writeFixture())
  );
});

// prove the canonical response retains its sanitized public fields
test("generation preserves address suggestion response types", () => {
  const generated = generateAddressSuggestionsContractSource(writeFixture());
  assert.match(generated, /pub struct AddressSuggestion \{/);
  assert.match(generated, /pub place_id: String,/);
  assert.match(generated, /pub primary_text: String,/);
  assert.match(generated, /pub struct AddressSuggestionsResponse \{/);
  assert.match(generated, /pub available: bool,/);
  assert.match(generated, /pub suggestions: Vec<AddressSuggestion>,/);
  assert.match(generated, /pub const ADDRESS_SUGGESTIONS_SOURCE_SHA256: &str/);
});

// prove unexpected provider-facing fields fail closed
test("generation rejects widened suggestion objects", () => {
  const fixture = writeFixture(
    CANONICAL_SOURCE.replace(
      "  secondaryText: string;",
      "  secondaryText: string;\n  raw?: string;"
    )
  );
  assert.throws(
    () => generateAddressSuggestionsContractSource(fixture),
    /AddressSuggestion: expected fields/
  );
});

// prove response state cannot silently change shape
test("generation rejects changed response types", () => {
  const fixture = writeFixture(
    CANONICAL_SOURCE.replace("available: boolean", "available: string")
  );
  assert.throws(
    () => generateAddressSuggestionsContractSource(fixture),
    /AddressSuggestionsResponse\.available: expected required boolean/
  );
});

// prove source-only changes retain explicit provenance
test("source provenance changes independently of schema", () => {
  const original = generateAddressSuggestionsContractSource(writeFixture());
  const mutated = generateAddressSuggestionsContractSource(
    writeFixture(`${CANONICAL_SOURCE}\n// provenance mutation\n`)
  );
  assert.notEqual(mutated, original);
  assert.match(mutated, /pub const ADDRESS_SUGGESTIONS_SOURCE_SHA256: &str/);
});
