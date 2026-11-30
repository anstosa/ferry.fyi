import assert from "node:assert/strict";
import { spawnSync } from "node:child_process";
import crypto from "node:crypto";
import fs from "node:fs";
import path from "node:path";
import process from "node:process";
import { fileURLToPath } from "node:url";
import test from "node:test";

import {
  generateSharedCompositeContractSource,
  parseMode,
} from "./generate-shared-composite-contract.mjs";

const ROOT = path.resolve(
  path.dirname(fileURLToPath(import.meta.url)),
  "../.."
);
const GENERATOR = path.join(
  ROOT,
  "rust/tools/generate-shared-composite-contract.mjs"
);
const GENERATED = path.join(
  ROOT,
  "rust/src/contract/generated_shared_composites.rs"
);
const SOURCES = [
  "shared/api/schedules.ts",
  "shared/contracts/schedules.ts",
  "shared/contracts/json.ts",
  "shared/data/boardingRules.ts",
  "shared/lib/fareCollectionPolicy.ts",
  "shared/lib/seo.ts",
  "shared/lib/ssrCachePolicy.ts",
  "shared/lib/ssrSailingDay.ts",
];

// Mutate one compiler input in memory while retaining every imported dependency.
function mutate(source, change) {
  return generateSharedCompositeContractSource({
    root: ROOT,
    readFile(filename) {
      const text = fs.readFileSync(filename, "utf8");
      return path.resolve(filename) === path.join(ROOT, source)
        ? change(text)
        : text;
    },
  });
}

// Execute the actual CLI without shell expansion or application code.
function runGenerator(...args) {
  return spawnSync(process.execPath, [GENERATOR, ...args], {
    cwd: ROOT,
    encoding: "utf8",
  });
}

// Bind the exact output bytes, eight source authorities and seven mappings.
test("canonical composites and source receipts", () => {
  const generated = generateSharedCompositeContractSource();
  assert.equal(generated, fs.readFileSync(GENERATED, "utf8"));
  // Every direct or resolved TypeScript authority contributes an exact receipt.
  for (const filename of SOURCES) {
    const hash = crypto
      .createHash("sha256")
      .update(fs.readFileSync(path.join(ROOT, filename)))
      .digest("hex");
    assert.ok(generated.includes(hash), filename);
  }
  assert.equal([...generated.matchAll(/^\/\/ Source binding: /gmu)].length, 7);
  assert.match(generated, /pub struct GetScheduleResponse/);
  assert.match(generated, /pub enum JsonScalar/);
  assert.match(generated, /pub mates_count: usize/);
  assert.doesNotMatch(generated, /SORTED_LEVELS/);
  assert.doesNotMatch(generated, /pub enum FareCatalogResult/);
  assert.doesNotMatch(generated, /pub enum FareQuoteApiResponse/);
});

// Retain the exact scalar union and field optionality/modifier contract.
test("rejects scalar, optionality and modifier drift", () => {
  assert.throws(
    () =>
      mutate("shared/contracts/json.ts", (text) =>
        text.replace(
          "boolean | null | number | string",
          "boolean | number | string"
        )
      ),
    /JsonScalar union/u
  );
  assert.throws(
    () =>
      mutate("shared/lib/fareCollectionPolicy.ts", (text) =>
        text.replace("noFareMessage?: string", "noFareMessage: string")
      ),
    /TypeScript diagnostics|fields: FareCollectionPolicy/u
  );
  assert.throws(
    () =>
      mutate("shared/api/schedules.ts", (text) =>
        text.replace("timestamp: number", "readonly timestamp: number")
      ),
    /property: GetScheduleResponse/u
  );
});

// Preserve the reviewed SEO inheritance and cardinality-only unknown mapping.
test("rejects SEO inheritance and cardinality drift", () => {
  assert.throws(
    () =>
      mutate("shared/lib/seo.ts", (text) =>
        text.replace("extends SeoTerminal", "extends OtherTerminal")
      ),
    /TypeScript diagnostics|interface heritage/u
  );
  assert.throws(
    () =>
      mutate("shared/lib/seo.ts", (text) =>
        text.replace("readonly unknown[]", "readonly string[]")
      ),
    /fields: SeoRouteTerminal/u
  );
});

// Derive bounded numeric expressions without executing their source module.
test("updates literal products and rejects executable initializers", () => {
  assert.match(
    mutate("shared/data/boardingRules.ts", (text) =>
      text.replace("3 * 60", "4 * 60")
    ),
    /BOARDING_CUTOFF_SECONDS: f64 = 240.0/u
  );
  assert.throws(
    () =>
      mutate("shared/data/boardingRules.ts", (text) =>
        text.replace("3 * 60", "Math.random()")
      ),
    /integer expression/u
  );
  assert.throws(
    () =>
      mutate("shared/data/boardingRules.ts", (text) =>
        text.replace(
          "export const BOARDING_CUTOFF_SECONDS",
          "export let BOARDING_CUTOFF_SECONDS"
        )
      ),
    /resolved declaration/u
  );
});

// Reject local shadowing even when the expected import text remains present.
test("rejects compiler-invalid imported symbol shadowing", () => {
  assert.throws(
    () =>
      mutate(
        "shared/api/schedules.ts",
        (text) => `${text}\nexport interface Schedule { local: true }\n`
      ),
    /TypeScript diagnostics/u
  );
  assert.throws(
    () =>
      mutate(
        "shared/lib/ssrSailingDay.ts",
        (text) => `${text}\nconst SAILING_DAY_ZONE = "shadow";\n`
      ),
    /TypeScript diagnostics/u
  );
});

// Resolve imported and reexported aliases to their exact canonical target files.
test("rejects import, reexport and target-owner drift", () => {
  assert.throws(
    () =>
      mutate("shared/api/schedules.ts", (text) =>
        text.replace("shared/contracts/schedules", "shared/contracts/other")
      ),
    /TypeScript diagnostics|resolved declaration/u
  );
  assert.throws(
    () =>
      mutate("shared/contracts/schedules.ts", (text) =>
        text.replace(
          "export interface Schedule {",
          "export interface RenamedSchedule {"
        )
      ),
    /TypeScript diagnostics|resolved declaration/u
  );
  assert.throws(
    () =>
      mutate("shared/lib/ssrSailingDay.ts", (text) =>
        text.replace(
          "export { SAILING_DAY_BOUNDARY_HOUR, SAILING_DAY_ZONE }",
          "export { SAILING_DAY_BOUNDARY_HOUR }"
        )
      ),
    /export: SAILING_DAY_ZONE/u
  );
  assert.throws(
    () =>
      mutate("shared/lib/ssrCachePolicy.ts", (text) =>
        text.replace(
          "export const SAILING_DAY_ZONE",
          "export const RENAMED_SAILING_DAY_ZONE"
        )
      ),
    /TypeScript diagnostics|resolved declaration/u
  );
});

// Default invocation checks current bytes and never rewrites the output.
test("default CLI is a mutation-free check", () => {
  assert.equal(parseMode([]), "check");
  const before = fs.statSync(GENERATED, { bigint: true });
  const result = runGenerator();
  const after = fs.statSync(GENERATED, { bigint: true });
  assert.equal(result.status, 0, result.stderr);
  assert.match(result.stdout, /^verified /u);
  assert.equal(after.mtimeNs, before.mtimeNs);
  assert.throws(() => parseMode(["--unknown"]), /usage:/u);
});

// Explicit write uses atomic replacement and leaves no temporary artifact.
test("explicit write replaces only the generated output", () => {
  const expected = fs.readFileSync(GENERATED, "utf8");
  const result = runGenerator("--write");
  assert.equal(result.status, 0, result.stderr);
  assert.equal(fs.readFileSync(GENERATED, "utf8"), expected);
  const prefix = `${path.basename(GENERATED)}.`;
  const leftovers = fs
    .readdirSync(path.dirname(GENERATED))
    .filter((name) => name.startsWith(prefix) && name.endsWith(".tmp"));
  assert.deepEqual(leftovers, []);
});
