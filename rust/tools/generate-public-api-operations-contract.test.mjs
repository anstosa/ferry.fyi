import assert from "node:assert/strict";
import { spawnSync } from "node:child_process";
import fs from "node:fs";
import path from "node:path";
import process from "node:process";
import test from "node:test";
import { fileURLToPath } from "node:url";

import {
  PUBLIC_API_OPERATION_BINDINGS,
  generatePublicApiOperationsContractSource,
} from "./generate-public-api-operations-contract.mjs";

const ROOT = path.resolve(
  path.dirname(fileURLToPath(import.meta.url)),
  "../.."
);
const SOURCE = "shared/contracts/publicApiOperations.ts";
const JSON_SOURCE = "shared/contracts/json.ts";
const SCHEMA_SOURCE = "shared/contracts/accountEmailVerification.ts";
const GENERATED = path.resolve(
  process.env.FERRY_PUBLIC_API_GENERATED ??
    path.join(ROOT, "rust/src/contract/generated_public_api_operations.rs")
);
const RUSTC = "/home/linuxbrew/.linuxbrew/Cellar/rust/1.97.1/bin/rustc";
const temporaryRoots = [];

// replace the exact authoritative source in memory
function mutate(sourcePath, replacement) {
  return generatePublicApiOperationsContractSource({
    root: ROOT,
    readFile: (filename) => {
      const text = fs.readFileSync(filename, "utf8");
      return filename === path.join(ROOT, sourcePath)
        ? replacement(text)
        : text;
    },
  });
}

// compile and execute the generated module and its focused Rust tests
function runRustTests() {
  const root = fs.mkdtempSync(path.join("/dev/shm", "ferry-public-api-"));
  temporaryRoots.push(root);
  const binary = path.join(root, "generated-public-api-tests");
  const compiled = spawnSync(
    RUSTC,
    ["--edition=2024", "-D", "warnings", "--test", GENERATED, "-o", binary],
    { encoding: "utf8" }
  );
  // surface exact compiler diagnostics
  if (compiled.status !== 0) {
    throw new Error(compiled.stderr || compiled.stdout);
  }
  const executed = spawnSync(binary, ["--quiet"], { encoding: "utf8" });
  // surface exact generated-contract test failures
  if (executed.status !== 0) {
    throw new Error(executed.stderr || executed.stdout);
  }
}

// remove only bounded compiler outputs from private memory
test.after(() => {
  // clean every temporary root even after a failed assertion
  for (const root of temporaryRoots) {
    fs.rmSync(root, { force: true, recursive: true });
  }
});

// all eight selected source bindings have deterministic concrete Rust ownership
test("generates typed public API bindings and exact static collections", () => {
  const generated = generatePublicApiOperationsContractSource();
  assert.equal(generated, fs.readFileSync(GENERATED, "utf8"));
  assert.equal(PUBLIC_API_OPERATION_BINDINGS.length, 8);
  // prove every exact inventory id is present in generated evidence
  for (const binding of PUBLIC_API_OPERATION_BINDINGS) {
    assert.ok(
      generated.includes(`// Source binding: ${binding.path}#${binding.name}`)
    );
  }
  assert.match(generated, /pub enum PublicApiAuthClass \{/u);
  assert.match(generated, /pub enum PublicApiCacheClass \{/u);
  assert.match(generated, /pub enum PublicApiRateClass \{/u);
  assert.match(generated, /pub struct PublicApiOperation \{/u);
  assert.match(generated, /PUBLIC_API_JSON_SOURCE_SHA256/u);
  assert.match(generated, /PUBLIC_API_OPERATIONS: \[PublicApiOperation; 24\]/u);
  assert.match(
    generated,
    /ADVERTISED_PUBLIC_API_OPERATIONS: \[PublicApiOperation; 20\]/u
  );
  assert.match(
    generated,
    /DATA_SOURCES_PUBLIC_API_OPERATIONS: \[PublicApiOperation; 6\]/u
  );
  assert.match(generated, /OPEN_API_OPERATIONS: \[PublicApiOperation; 23\]/u);
});

// imported JSON bytes independently participate in generated provenance
test("tracks the explicit JSON source hash dependency", () => {
  const canonical = generatePublicApiOperationsContractSource();
  const changed = mutate(
    JSON_SOURCE,
    (source) => `${source}\n// provenance-only mutation\n`
  );
  assert.notEqual(changed, canonical);
  assert.match(changed, /PUBLIC_API_JSON_SOURCE_SHA256/u);
});

// request examples retain recursive typed JSON facts instead of an opaque string
test("generates typed request example objects", () => {
  const generated = generatePublicApiOperationsContractSource();
  assert.match(generated, /pub enum PublicApiJsonValue \{/u);
  assert.match(generated, /PublicApiJsonValue::Number\(5\.0\)/u);
  assert.match(generated, /PublicApiJsonValue::Object\(PublicApiJsonObject/u);
  assert.match(generated, /key: "confirmation"/u);
  assert.doesNotMatch(generated, /request_example_json|serde_json|_JSON\b/u);
});

// preserve verification schemas and reject executable and imprecise metadata
test("projects only closed verification schema objects and status codes", () => {
  const generated = generatePublicApiOperationsContractSource();
  assert.match(generated, /PUBLIC_API_SCHEMA_SOURCE_SHA256/u);
  assert.match(generated, /key: "maxProperties"/u);
  assert.match(generated, /key: "verified"/u);
  assert.match(
    generated,
    /error_statuses: Some\(&\[403, 405, 409, 413, 415\]\)/u
  );
  assert.throws(
    () =>
      mutate(SCHEMA_SOURCE, (source) =>
        source.replace("maxProperties: 0", "maxProperties: Number(0)")
      ),
    /CallExpression literal/u
  );
  assert.throws(
    () =>
      mutate(SOURCE, (source) =>
        source.replace("errorStatuses: [403, 405]", "errorStatuses: [200, 405]")
      ),
    /expected unique HTTP error status integers/u
  );
});

// unrepresentable literal and object drift fails before Rust generation
test("rejects unsupported union and executable object mutations", () => {
  assert.throws(
    () =>
      mutate(SOURCE, (source) =>
        source.replace(
          '"bearer" | "public" | "sensitive-id";',
          '"bearer" | "public" | "sensitive-id" | 7;'
        )
      ),
    /expected only string literals/u
  );
  assert.throws(
    () =>
      mutate(SOURCE, (source) =>
        source.replace(
          "    advertiseInLlms: false,",
          "    ...{ advertiseInLlms: false },"
        )
      ),
    /spreads, methods, and shorthand properties are unsupported/u
  );
});

// the imported JSON authority must remain direct, recursive, and modifier-free
test("rejects JSON authority merge, redirect, semantic, and modifier drift", () => {
  assert.throws(
    () =>
      mutate(
        JSON_SOURCE,
        (source) => `${source}\nexport interface JsonObject {}\n`
      ),
    /expected exactly one direct exported type declaration/u
  );
  assert.throws(
    () =>
      mutate(JSON_SOURCE, (source) =>
        source
          .replace(
            "JsonScalar | JsonValue[] | JsonObject",
            "JsonScalar | JsonValue[] | RedirectedJsonObject"
          )
          .replace(
            "export interface JsonObject {\n  [key: string]: JsonValue;\n}",
            "interface RedirectedJsonObject {\n  [key: string]: JsonValue;\n}\nexport { type RedirectedJsonObject as JsonObject };"
          )
      ),
    /expected exactly one direct exported type declaration/u
  );
  assert.throws(
    () =>
      mutate(JSON_SOURCE, (source) =>
        source.replace(
          "boolean | null | number | string",
          "boolean | null | number | string | undefined"
        )
      ),
    /expected boolean \| null \| number \| string/u
  );
  assert.throws(
    () =>
      mutate(JSON_SOURCE, (source) =>
        source.replace(
          "[key: string]: JsonValue",
          "readonly [key: string]: JsonValue"
        )
      ),
    /expected one mutable string index signature/u
  );
  assert.throws(
    () =>
      mutate(SOURCE, (source) =>
        source.replace(
          "requestExample?: JsonObject;",
          "readonly requestExample?: JsonObject;"
        )
      ),
    /expected only named typed properties/u
  );
});

// derived collections must remain direct truthy filters over canonical facts
test("rejects executable filter drift without running it", () => {
  assert.throws(
    () =>
      mutate(SOURCE, (source) =>
        source.replace(
          "  ({ advertiseInLlms }) => advertiseInLlms",
          "  ({ advertiseInLlms }) => !advertiseInLlms"
        )
      ),
    /expected exact advertiseInLlms truthy filter/u
  );
  assert.throws(
    () =>
      mutate(SOURCE, (source) =>
        source.replace(
          "publicApiOperations.filter(\n  ({ includeInOpenApi }) => includeInOpenApi\n)",
          "publicApiOperations.map(\n  ({ includeInOpenApi }) => includeInOpenApi\n)"
        )
      ),
    /expected direct publicApiOperations\.filter arrow/u
  );
});

// strict Rust compilation proves all concrete carriers and collection assertions
test("generated public API Rust compiles and passes", () => {
  runRustTests();
});
