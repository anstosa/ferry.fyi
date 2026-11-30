import assert from "node:assert/strict";
import { spawnSync } from "node:child_process";
import fs from "node:fs";
import path from "node:path";
import process from "node:process";
import test from "node:test";
import { fileURLToPath } from "node:url";

import {
  SSR_SHARED_TYPE_BINDINGS,
  generateSsrSharedTypesSource,
} from "./generate-ssr-shared-types.mjs";

const ROOT = path.resolve(
  path.dirname(fileURLToPath(import.meta.url)),
  "../.."
);
const GENERATED = path.resolve(
  process.env.FERRY_SSR_SHARED_GENERATED ??
    path.join(ROOT, "rust/src/contract/generated_ssr_shared_types.rs")
);
const ROUTING_GENERATED = path.resolve(
  process.env.FERRY_SSR_ROUTING_GENERATED ??
    path.join(ROOT, "rust/src/contract/generated_ssr_routing.rs")
);
const RUSTC = "/home/linuxbrew/.linuxbrew/Cellar/rust/1.97.1/bin/rustc";
const temporaryRoots = [];

// replace one exact authoritative source in memory
function mutate(sourcePath, replacement) {
  return generateSsrSharedTypesSource({
    root: ROOT,
    readFile: (filename) => {
      const text = fs.readFileSync(filename, "utf8");
      return filename === path.join(ROOT, sourcePath)
        ? replacement(text)
        : text;
    },
  });
}

// compile dependencies and execute the generated module's focused Rust tests
function runRustTests() {
  const root = fs.mkdtempSync(path.join("/dev/shm", "ferry-ssr-shared-"));
  temporaryRoots.push(root);
  const harness = path.join(root, "ssr-shared-harness.rs");
  const binary = path.join(root, "ssr-shared-tests");
  const ads = path.join(ROOT, "rust/src/contract/generated_ads.rs");
  fs.writeFileSync(
    harness,
    `#![forbid(unsafe_code)]
#[path = ${JSON.stringify(ads)}]
pub mod generated_ads;
#[path = ${JSON.stringify(ROUTING_GENERATED)}]
pub mod generated_ssr_routing;
#[path = ${JSON.stringify(GENERATED)}]
pub mod generated_ssr_shared_types;
`
  );
  const compiled = spawnSync(
    RUSTC,
    ["--edition=2024", "-D", "warnings", "--test", harness, "-o", binary],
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

// utility aliases must retain exact TypeScript default-library provenance
test("rejects local Readonly and Record shadows", () => {
  assert.throws(
    () =>
      mutate(
        "shared/lib/ssrQueryPolicy.ts",
        (source) => `type Readonly<T> = T;\n${source}`
      ),
    /expected TypeScript default-library Readonly/u
  );
  assert.throws(
    () =>
      mutate(
        "shared/lib/ssrQueryPolicy.ts",
        (source) =>
          `type Record<K extends PropertyKey, V> = { [P in K]: V };\n${source}`
      ),
    /expected TypeScript default-library Record/u
  );
});

// all seven selected source bindings have deterministic concrete Rust ownership
test("generates seven typed SSR shared declarations", () => {
  const generated = generateSsrSharedTypesSource();
  assert.equal(generated, fs.readFileSync(GENERATED, "utf8"));
  assert.equal(SSR_SHARED_TYPE_BINDINGS.length, 7);
  // prove every exact inventory id is present in generated evidence
  for (const binding of SSR_SHARED_TYPE_BINDINGS) {
    assert.ok(
      generated.includes(`// Source binding: ${binding.path}#${binding.name}`)
    );
  }
  assert.match(generated, /pub struct PublicSsrAdRouteIdentity \{/u);
  assert.match(generated, /pub route_id: PublicSsrRouteId/u);
  assert.match(generated, /pub creative: Option<AdCampaignCreative>/u);
  assert.match(generated, /pub values: BTreeMap<String, String>/u);
  assert.match(generated, /pub enum PublicSsrHostProfile \{/u);
  assert.match(generated, /pub struct PublicSsrRouteMatch \{/u);
  assert.match(generated, /pub params: PublicSsrRouteParams/u);
  assert.match(generated, /pub query: NormalizedPublicQuery/u);
  assert.match(generated, /pub route: PublicSsrRouteDefinition/u);
  assert.doesNotMatch(generated, /serde_json|_JSON\b|Value/u);
});

// inherited ad placement fields are concrete and not hidden behind a base blob
test("flattens the canonical ad serving interface inheritance", () => {
  const generated = generateSsrSharedTypesSource();
  const serving = generated.match(
    /pub struct PublicSsrAdServingBinding \{(?<body>[\s\S]*?)\n\}/u
  );
  assert.ok(serving?.groups);
  assert.match(serving.groups.body, /pub placement_key: String/u);
  assert.match(
    serving.groups.body,
    /pub route_identity: PublicSsrAdRouteIdentity/u
  );
  assert.match(
    serving.groups.body,
    /pub creative: Option<AdCampaignCreative>/u
  );
  assert.match(serving.groups.body, /pub fingerprint: String/u);
});

// unsupported nullability, library mapping, and literal drift fail closed
test("rejects unrepresentable SSR shared type mutations", () => {
  assert.throws(
    () =>
      mutate("shared/lib/ssrAdPlacement.ts", (source) =>
        source.replace(
          "readonly arrivalTerminalId: string | null;",
          "readonly arrivalTerminalId?: string | null;"
        )
      ),
    /expected required named property/u
  );
  assert.throws(
    () =>
      mutate("shared/lib/ssrQueryPolicy.ts", (source) =>
        source.replace(
          "values: Readonly<Record<string, string>>;",
          "values: Readonly<Record<string, number>>;"
        )
      ),
    /Record<string, number>|expected Readonly/u
  );
  assert.throws(
    () =>
      mutate("shared/lib/ssrRouteMatch.ts", (source) =>
        source.replace(
          '"ferry.fyi" | "howmanyboats.today"',
          '"ferry.fyi" | 404'
        )
      ),
    /PublicSsrHostProfile|expected only string literals/u
  );
  assert.throws(
    () =>
      mutate("shared/lib/ssrRouteMatch.ts", (source) =>
        source.replace("query: NormalizedPublicQuery;", "query: unknown;")
      ),
    /type 'unknown'|unsupported shared SSR field type/u
  );
});

// imported types must retain their exact canonical TypeScript authority
test("rejects imported type authority substitution", () => {
  assert.throws(
    () =>
      mutate("shared/lib/ssrAdPlacement.ts", (source) =>
        source.replace(
          "type AdCampaignCreative,",
          "type AdCampaign as AdCampaignCreative,"
        )
      ),
    /does not resolve to shared\/contracts\/ads\.ts#AdCampaignCreative/u
  );
});

// strict Rust compilation proves dependency reuse and all concrete carriers
test("generated SSR shared Rust compiles and passes", () => {
  runRustTests();
});
