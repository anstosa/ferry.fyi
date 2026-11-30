import assert from "node:assert/strict";
import fs from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";
import test from "node:test";

import { generateAutomaticUtilityContractSource } from "./generate-automatic-utility-contract.mjs";

const ROOT = path.resolve(
  path.dirname(fileURLToPath(import.meta.url)),
  "../.."
);

// mutate only intended source bytes while the compiler resolves every imported symbol
function mutate(source, change) {
  return generateAutomaticUtilityContractSource({
    root: ROOT,
    readFile(filename) {
      const text = fs.readFileSync(filename, "utf8");
      return filename === path.join(ROOT, source) ? change(text) : text;
    },
  });
}

// materialize exactly six compiler-verified source bindings
test("canonical utility contract generation", () => {
  const generated = generateAutomaticUtilityContractSource();
  assert.equal(
    generated,
    fs.readFileSync(
      path.join(ROOT, "rust/src/contract/generated_automatic_utility.rs"),
      "utf8"
    )
  );
  assert.equal([...generated.matchAll(/^\/\/ Source binding:/gm)].length, 6);
  assert.match(generated, /pub dropped: Vec<AutomaticCheckinCandidateV1>/);
  assert.match(generated, /pub server_time_ms: f64/);
  assert.match(generated, /Self::FutureTimestamp => "future_timestamp"/);
  assert.match(generated, /Self::SchemaInvalid => "schema_invalid"/);
});

// reject a changed clock field without silently narrowing the source type
test("rejects clock field and modifier drift", () => {
  assert.throws(
    () =>
      mutate("shared/lib/leaderboardAutomaticClock.ts", (text) =>
        text.replace("bootId: string;", "readonly bootId: string;")
      ),
    /field AutomaticTrustedClockAnchorV1.bootId/u
  );
  assert.throws(
    () =>
      mutate("shared/lib/leaderboardAutomaticClock.ts", (text) =>
        text.replace("serverTimeMs: number;", "serverTimeMs: string;")
      ),
    /automatic utility:/u
  );
});

// preserve canonical referenced candidate types rather than name-only references
test("rejects changed candidate arrays and local shadowing", () => {
  assert.throws(
    () =>
      mutate("shared/lib/leaderboardAutomaticClock.ts", (text) =>
        text.replace(
          "dropped: AutomaticCheckinCandidateV1[];",
          "dropped: string[];"
        )
      ),
    /automatic utility:/u
  );
  assert.throws(
    () =>
      mutate(
        "shared/lib/leaderboardAutomaticClock.ts",
        (text) => text + "\nexport type AutomaticCheckinCandidateV1 = string;"
      ),
    /automatic utility:/u
  );
});

// require the exact discriminated outcome shape
test("rejects JSON error and result domain drift", () => {
  assert.throws(
    () =>
      mutate("shared/lib/leaderboardAutomaticContracts.ts", (text) =>
        text.replace('"schema_invalid";', '"schema_invalid" | "other";')
      ),
    /changed literal union/u
  );
  assert.throws(
    () =>
      mutate("shared/lib/leaderboardAutomaticContracts.ts", (text) =>
        text.replace(
          "error: AutomaticCheckinCandidateJsonError; ok: false",
          "error: AutomaticCheckinCandidateJsonError; ok: true"
        )
      ),
    /automatic utility:/u
  );
});
