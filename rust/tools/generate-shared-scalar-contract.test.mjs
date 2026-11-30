import assert from "node:assert/strict";
import fs from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";
import test from "node:test";

import {
  SHARED_SCALAR_BINDINGS,
  generateSharedScalarContractSource,
} from "./generate-shared-scalar-contract.mjs";

const ROOT = path.resolve(
  path.dirname(fileURLToPath(import.meta.url)),
  "../.."
);

// mutate exactly one canonical source in memory to exercise fail-closed generation
function mutate(sourcePath, replacement) {
  return generateSharedScalarContractSource({
    root: ROOT,
    readFile: (filename) => {
      const text = fs.readFileSync(filename, "utf8");
      return filename === path.join(ROOT, sourcePath)
        ? replacement(text)
        : text;
    },
  });
}

// all exact selected bindings and scalar domains are generated from current source
test("generates every selected binding deterministically", () => {
  const generated = generateSharedScalarContractSource();
  assert.equal(
    generated,
    fs.readFileSync(
      path.join(ROOT, "rust/src/contract/generated_shared_scalars.rs"),
      "utf8"
    )
  );
  assert.equal(SHARED_SCALAR_BINDINGS.length, 14);
  for (const binding of SHARED_SCALAR_BINDINGS) {
    assert.ok(
      generated.includes(`// Source binding: ${binding.path}#${binding.name}`)
    );
  }
  assert.match(generated, /Self::Desc => "desc"/);
  assert.match(generated, /Self::Asc => "asc"/);
  assert.match(generated, /EARLY_DEPARTURE_TOLERANCE_SECONDS: f64 = 300\.0;/);
  assert.match(generated, /SAILING_DAY_BOUNDARY_HOUR: u8 = 3;/);
  assert.match(generated, /SSR_REFRESH_WINDOW_HOURS: \[u8; 2\] = \[3, 15\];/);
  assert.match(generated, /pub tide_level_m: Option<f64>/);
  assert.match(generated, /pub fare_line_item_id: f64/);
  assert.match(generated, /Self::Number4 => Some\(4\)/);
  assert.match(generated, /pub enum FareSourceValidation<T>/);
  assert.match(generated, /pub const WSDOT_FARE_API_CAPABILITIES:/);
  assert.match(generated, /exposure: WsdotFareCredentialExposure::ServerOnly/);
  assert.match(generated, /pub const WSDOT_FARE_SERVER_ENV_KEYS:/);
});

// preserve separate numeric/text fare variants and the source validation discriminant
test("rejects unreviewed fare literal and generic union drift", () => {
  assert.throws(
    () =>
      mutate("shared/contracts/fares.ts", (text) =>
        text.replace(
          '"Depart" | "Either" | "Return" | "Total" | 1 | 2 | 3 | 4',
          '"Depart" | "Either" | "Return" | "Total" | 1 | 2 | 3 | 5'
        )
      ),
    /changed fare total literal domain/
  );
  assert.throws(
    () =>
      mutate("shared/contracts/fares.ts", (text) =>
        text.replace(
          "{ errors: string[]; ok: false } | { ok: true; value: T }",
          "{ errors: string[]; ok: false } | { ok: true; value: string }"
        )
      ),
    /changed validation payload domain/
  );
});

// changing a reviewed credential requirement or literal domain requires explicit review
test("rejects fare capability authority drift", () => {
  assert.throws(
    () =>
      mutate("shared/contracts/fares.ts", (text) =>
        text.replace(
          "requiresApiAccessCode: false,",
          "requiresApiAccessCode: true,"
        )
      ),
    /changed credential requirement/
  );
  assert.throws(
    () =>
      mutate("shared/contracts/fares.ts", (text) =>
        text.replace('exposure: "server-only";', "exposure: string;")
      ),
    /changed literal type/
  );
});

// inherited required fields must never disappear from a supposedly closed object
test("rejects inherited or generic fare capability interfaces", () => {
  assert.throws(
    () =>
      mutate("shared/contracts/fares.ts", (text) =>
        text.replace(
          "export interface WsdotFareEndpointCapability {",
          "interface AddedEndpointFields { extraRequiredField: string }\nexport interface WsdotFareEndpointCapability extends AddedEndpointFields {"
        )
      ),
    /expected source object type/
  );
  assert.throws(
    () =>
      mutate("shared/contracts/fares.ts", (text) =>
        text.replace(
          "export interface WsdotFareCapabilityMetadata {",
          "export interface WsdotFareCapabilityMetadata<T> {"
        )
      ),
    /expected source object type/
  );
});

// a permitted numeric source change updates both the exact value and source pin
test("recomputes an exact reviewed integral expression", () => {
  const generated = mutate("shared/lib/projectedTiming.ts", (text) =>
    text.replace(
      "EARLY_DEPARTURE_TOLERANCE_SECONDS = 5 * 60",
      "EARLY_DEPARTURE_TOLERANCE_SECONDS = 6 * 60"
    )
  );
  assert.match(generated, /EARLY_DEPARTURE_TOLERANCE_SECONDS: f64 = 360\.0;/);
  assert.notEqual(generated, generateSharedScalarContractSource());
});

// unsupported value or declaration drift cannot silently become a Rust default
test("rejects unsupported numeric, clock and enum shapes", () => {
  assert.throws(
    () =>
      mutate("shared/lib/projectedTiming.ts", (text) =>
        text.replace(
          "EARLY_DEPARTURE_TOLERANCE_SECONDS = 5 * 60",
          "EARLY_DEPARTURE_TOLERANCE_SECONDS = Number(300)"
        )
      ),
    /unsupported numeric expression/
  );
  assert.throws(
    () =>
      mutate("shared/lib/ssrCachePolicy.ts", (text) =>
        text.replace(
          "SAILING_DAY_BOUNDARY_HOUR = 3",
          "SAILING_DAY_BOUNDARY_HOUR = 24"
        )
      ),
    /expected local clock hour/
  );
  assert.throws(
    () =>
      mutate("shared/lib/arrays.ts", (text) =>
        text.replace('ASC = "asc"', 'ASC = "desc"')
      ),
    /ambiguous enum representation/
  );
});

// an optional key or unreviewed type must not be conflated with required nullability
test("rejects changed required field and unsupported type", () => {
  assert.throws(
    () =>
      mutate("shared/lib/tidalCancellationRisk.ts", (text) =>
        text.replace("tideLevelM: number | null", "tideLevelM?: number | null")
      ),
    /expected required primitive property/
  );
  assert.throws(
    () =>
      mutate("shared/lib/tidalCancellationRisk.ts", (text) =>
        text.replace("tideLevelM: number | null", "tideLevelM: unknown")
      ),
    /unsupported primitive field type/
  );
});
