import fs from "node:fs";
import os from "node:os";
import path from "node:path";

import { afterEach, describe, expect, it, vi } from "vitest";

import {
  DEFAULT_DOCUMENTATION_PATH,
  DEFAULT_INVENTORY_PATH,
  discoverSharedInventory,
  expectedClassification,
  expectedImplementationAction,
  mergeInventoryReviews,
  renderSharedInventory,
  renderSharedInventoryDocumentation,
  requiredAnyMapping,
  requiredBindingTestEvidence,
  requiredComputedDataPolicy,
  requiredLibraryMapping,
  requiredRetainedScopes,
  requiredUnknownPolicies,
  runSharedInventory,
  validateSharedInventory,
} from "../../scripts/inventory-shared-types.mjs";

// allow bounded compiler and filesystem scans under parallel CI load
vi.setConfig({ testTimeout: 30_000 });

type Inventory = ReturnType<typeof discoverSharedInventory>;
type Binding = Inventory["bindings"][number];

const directories: string[] = [];
const libraryConstructs = new Set([
  "Buffer",
  "Date",
  "LuxonDateTime",
  "Promise",
  "React",
  "URL",
  "Uint8Array",
]);

// create a portable compiler fixture
const createFixture = (): string => {
  const root = fs.mkdtempSync(
    path.join(os.tmpdir(), "ferry-shared-inventory-")
  );
  directories.push(root);
  fs.mkdirSync(path.join(root, "docs"), {
    recursive: true,
  });
  fs.mkdirSync(path.join(root, "server"), { recursive: true });
  fs.mkdirSync(path.join(root, "shared/data"), { recursive: true });
  fs.mkdirSync(path.join(root, "tests/scripts"), { recursive: true });
  fs.mkdirSync(path.join(root, "node_modules/luxon"), { recursive: true });
  fs.writeFileSync(
    path.join(root, "docs/rust-backend-adr.md"),
    "# fixture rust backend adr\n\n## D1\n\n## D8\n"
  );
  fs.writeFileSync(
    path.join(root, "tests/scripts/shared-types-inventory.test.ts"),
    "export {};\n"
  );
  fs.writeFileSync(
    path.join(root, "node_modules/luxon/index.d.ts"),
    "export declare class DateTime {}\n"
  );
  fs.writeFileSync(
    path.join(root, "node_modules/luxon/package.json"),
    '{"name":"luxon","types":"index.d.ts"}\n'
  );
  fs.writeFileSync(
    path.join(root, "server/tsconfig.json"),
    JSON.stringify(
      {
        compilerOptions: {
          module: "ESNext",
          moduleResolution: "Bundler",
          rootDir: "..",
          skipLibCheck: true,
          strict: true,
          target: "ES2022",
        },
      },
      null,
      2
    )
  );
  fs.writeFileSync(
    path.join(root, "shared/base.ts"),
    `interface PrivateShape { value: string }
export interface NamedShape { nested: PrivateShape; optional?: number }
export interface MergedShape { first: string }
export interface MergedShape { second: number }
export interface CallableShape {
  (input: string): number;
  new (input: string): { value: string };
}
export const literalValue = { enabled: true, label: "base" } as const;
export const callableValue = (input: string): string => input.trim();
const localValue = "local" as const;
export { localValue as namedAlias };
export default interface DefaultShape { id: string }
`
  );
  fs.writeFileSync(
    path.join(root, "shared/star.ts"),
    "export type StarShape = { star: true };\n"
  );
  fs.writeFileSync(
    path.join(root, "shared/namespace.ts"),
    "export interface NamespaceShape { namespace: true }\n"
  );
  fs.writeFileSync(
    path.join(root, "shared/reexports.ts"),
    `export { NamedShape as RenamedShape } from "./base";
export * from "./star";
export * as grouped from "./namespace";
`
  );
  fs.writeFileSync(
    path.join(root, "shared/cycle-a.ts"),
    `export interface CycleA { a: true }
export * from "./cycle-b";
`
  );
  fs.writeFileSync(
    path.join(root, "shared/cycle-b.ts"),
    `export interface CycleB { b: true }
export * from "./cycle-a";
`
  );
  fs.writeFileSync(path.join(root, "shared/zero.ts"), "const hidden = 1;\n");
  fs.writeFileSync(
    path.join(root, "shared/variant.mts"),
    "export type MtsShape = string;\n"
  );
  fs.writeFileSync(
    path.join(root, "shared/variant.cts"),
    "export type CtsShape = string;\n"
  );
  fs.writeFileSync(
    path.join(root, "shared/variant.tsx"),
    "export interface TsxShape { ok: true }\n"
  );
  fs.writeFileSync(
    path.join(root, "shared/ambient.d.ts"),
    "export interface AmbientShape { ok: true }\n"
  );
  fs.writeFileSync(
    path.join(root, "shared/ambient.d.mts"),
    "export type AmbientMts = true;\n"
  );
  fs.writeFileSync(
    path.join(root, "shared/ambient.d.cts"),
    "export type AmbientCts = true;\n"
  );
  fs.writeFileSync(
    path.join(root, "shared/data/example.json"),
    '{"ok":true}\n'
  );
  return root;
};

// build exact semantic review mappings
const mappingsFor = (binding: Binding) => {
  const mappings: Array<{
    construct: string;
    direction: string;
    evidence: string[];
    occurrenceId: string | null;
    owner: string;
    policy: string;
    symbolEvidence: string[];
    targetDomain: string;
  }> = [];
  // allow callable any only by named exception
  if (binding.constructFlags.includes("any")) {
    mappings.push(requiredAnyMapping(binding));
  }
  // retain exact unknown policies
  if (binding.constructFlags.includes("unknown")) {
    // add every source-backed policy
    for (const required of requiredUnknownPolicies(binding)) {
      mappings.push(required);
    }
  }
  // retain every reviewed library boundary
  for (const construct of binding.constructFlags.filter((item) =>
    libraryConstructs.has(item)
  )) {
    mappings.push(requiredLibraryMapping(binding, construct));
  }
  const computed = requiredComputedDataPolicy(binding);
  // retain reviewed computed data extraction contracts
  if (computed) {
    mappings.push(computed);
  }
  return mappings;
};

// attach independent review rows
const reviewDiscovery = (discovered: Inventory): Inventory => {
  const reviewed = structuredClone(discovered);
  // review every effective binding
  for (const binding of reviewed.bindings) {
    const classification = expectedClassification(binding);
    const retainedScopes = requiredRetainedScopes(binding);
    const implementationEvidence = [
      binding.id,
      ...new Set(retainedScopes.flatMap((scope) => scope.evidence)),
    ];
    binding.review = {
      classification,
      implementation: {
        action: expectedImplementationAction(classification, retainedScopes),
        evidence: implementationEvidence,
      },
      owner: "inventory-test",
      reason: "fixture binding reviewed for exhaustive inventory coverage",
      retainedScopes,
      semanticMappings: mappingsFor(binding),
      testEvidence: requiredBindingTestEvidence(binding),
    };
  }
  // review every filesystem source independently of exports
  for (const item of reviewed.sourceFiles) {
    item.review = {
      classification: "typescript-source",
      implementation: null,
      owner: "inventory-test",
      reason: "fixture source reviewed independently of exported bindings",
      retainedScopes: [],
      semanticMappings: [],
      testEvidence: ["tests/scripts/shared-types-inventory.test.ts"],
    };
  }
  // review every raw JSON file
  for (const item of reviewed.rawJson) {
    item.review = {
      classification: item.id.includes("/fixtures/") ? "fixture" : "data",
      implementation: null,
      owner: "inventory-test",
      reason: "fixture raw JSON reviewed for exhaustive inventory coverage",
      retainedScopes: [],
      semanticMappings: [],
      testEvidence: ["tests/scripts/shared-types-inventory.test.ts"],
    };
  }
  return mergeInventoryReviews(discovered, reviewed);
};

// write a clean reviewed fixture artifact
const writeReviewedFixture = (root: string): Inventory => {
  const inventory = reviewDiscovery(discoverSharedInventory(root));
  const inventoryPath = path.join(root, DEFAULT_INVENTORY_PATH);
  const documentationPath = path.join(root, DEFAULT_DOCUMENTATION_PATH);
  fs.mkdirSync(path.dirname(inventoryPath), { recursive: true });
  fs.writeFileSync(inventoryPath, renderSharedInventory(inventory));
  fs.writeFileSync(
    documentationPath,
    renderSharedInventoryDocumentation(inventory)
  );
  return inventory;
};

// read a fixture artifact
const readFixtureInventory = (root: string): Inventory =>
  JSON.parse(fs.readFileSync(path.join(root, DEFAULT_INVENTORY_PATH), "utf8"));

// write a mutated fixture artifact
const writeFixtureInventory = (root: string, inventory: Inventory): void => {
  fs.writeFileSync(
    path.join(root, DEFAULT_INVENTORY_PATH),
    `${JSON.stringify(inventory, null, 2)}\n`
  );
};

// remove temporary repositories
afterEach(() => {
  // clean every bounded fixture
  for (const directory of directories.splice(0)) {
    fs.rmSync(directory, { force: true, recursive: true });
  }
});

// cover the real repository gate
describe("shared TypeScript contract inventory", () => {
  // prove the checked-in artifact is current
  it("passes the real repository check with no unclassified or unsupported rows", () => {
    const result = runSharedInventory({ repositoryRoot: process.cwd() });

    expect(result.errors).toEqual([]);
    expect(result.inventory.counts.sourceFiles).toBeGreaterThan(0);
    expect(result.inventory.counts.bindings).toBeGreaterThan(0);
    expect(result.inventory.counts.rawJson).toBeGreaterThan(0);
    expect(result.inventory.bindings.every((binding) => binding.review)).toBe(
      true
    );
  });

  // prove all source variants and export forms are effective
  it("discovers source variants, zero-export files, aliases, stars, namespaces, defaults, and cycles", () => {
    const root = createFixture();
    const inventory = writeReviewedFixture(root);
    const source = (id: string) =>
      inventory.sourceFiles.find((item) => item.id === id);
    const ids = new Set(inventory.bindings.map((binding) => binding.id));

    expect(source("shared/zero.ts")?.exportedBindingIds).toEqual([]);
    expect(source("shared/variant.mts")).toBeDefined();
    expect(source("shared/variant.cts")).toBeDefined();
    expect(source("shared/variant.tsx")).toBeDefined();
    expect(source("shared/ambient.d.ts")).toBeDefined();
    expect(source("shared/ambient.d.mts")).toBeDefined();
    expect(source("shared/ambient.d.cts")).toBeDefined();
    expect(ids).toContain("shared/base.ts#default");
    expect(ids).toContain("shared/reexports.ts#RenamedShape");
    expect(ids).toContain("shared/reexports.ts#StarShape");
    expect(ids).toContain("shared/reexports.ts#grouped");
    expect(ids).toContain("shared/reexports.ts#grouped.NamespaceShape");
    expect(ids).toContain("shared/cycle-a.ts#CycleB");
    expect(ids).toContain("shared/cycle-b.ts#CycleA");
    // inspect merged and callable declaration facts
    const merged = inventory.bindings.find(
      (binding) => binding.id === "shared/base.ts#MergedShape"
    );
    const callable = inventory.bindings.find(
      (binding) => binding.id === "shared/base.ts#CallableShape"
    );
    expect(merged?.canonicalDeclarations).toHaveLength(2);
    expect(callable?.signatureCounts.call).toBeGreaterThan(0);
    expect(callable?.signatureCounts.construct).toBeGreaterThan(0);
  });

  // prove review disposition follows semantics rather than broad shapes
  it("generates ordinary declarations, ports mixed callables, and retains computed data", () => {
    const inventory = discoverSharedInventory(process.cwd());
    const ordinary = inventory.bindings.find(
      (binding) =>
        binding.id ===
        "shared/contracts/addressSuggestions.ts#AddressSuggestion"
    );
    const callable = inventory.bindings.find(
      (binding) => binding.id === "shared/contracts/ads.ts#getAdPlacementKey"
    );
    const nodeOnlyIds = inventory.bindings
      .filter(
        (binding) => expectedClassification(binding) === "node-only-callable"
      )
      .map((binding) => binding.id);
    const computedIds = [
      "shared/contracts/publicApiOperations.ts#advertisedPublicApiOperations",
      "shared/contracts/publicApiOperations.ts#dataSourcesPublicApiOperations",
      "shared/contracts/publicApiOperations.ts#openApiOperations",
      "shared/lib/alertSubscriptions.ts#ALERT_SUBSCRIPTION_CHANNEL_IDS",
      "shared/lib/fareCollectionPolicy.ts#FARE_COLLECTION_POLICY",
      "shared/lib/ssrRoutes.ts#PUBLIC_SSR_ROUTE_MANIFEST",
    ];

    expect(expectedClassification(ordinary!)).toBe("generated-data");
    expect(expectedClassification(callable!)).toBe("executable-nondata");
    expect(nodeOnlyIds).toEqual([
      "shared/contracts/ssrRenderer.ts#PublicSsrRendererArtifact",
      "shared/lib/ssrDocumentTemplate.ts#assemblePublicSsrDocument",
      "shared/lib/ssrDocumentTemplate.ts#serializePublicSsrSnapshot",
      "shared/lib/ssrStream.ts#renderSsrStreamToString",
      "shared/lib/ssrStream.ts#SsrStreamRenderer",
    ]);
    // inspect every reviewed computed-data exception
    for (const id of computedIds) {
      const binding = inventory.bindings.find((item) => item.id === id);
      expect(binding?.executableInitializer).toBe(true);
      expect(expectedClassification(binding!)).toBe("generated-data");
      expect(requiredComputedDataPolicy(binding!)).not.toBeNull();
    }
  });

  // prove runtime retention follows actual consumers rather than callable shape
  it("records browser, renderer, and dual browser/Rust retained scopes", () => {
    const inventory = discoverSharedInventory(process.cwd());
    const binding = (id: string) =>
      inventory.bindings.find((item) => item.id === id)!;
    const seoScopes = requiredRetainedScopes(
      binding("shared/lib/seo.ts#getSeoSchema")
    );
    const rendererScopes = requiredRetainedScopes(
      binding("shared/lib/ssrDocumentTemplate.ts#assemblePublicSsrDocument")
    );
    const alertScopes = requiredRetainedScopes(
      binding("shared/lib/alertSubscriptions.ts#getRouteSubscriptionKey")
    );
    const browserOnlyScopes = requiredRetainedScopes(
      binding(
        "shared/lib/alertSubscriptions.ts#getAlertSubscriptionChannelLabel"
      )
    );

    expect(seoScopes.map((scope) => scope.scope)).toEqual([
      "browser-client",
      "rust-manual-port",
    ]);
    expect(rendererScopes).toEqual([
      {
        evidence: ["client/entry-server.tsx#assemblePublicSsrDocument"],
        scope: "node-renderer",
      },
    ]);
    expect(alertScopes.map((scope) => scope.scope)).toEqual([
      "browser-client",
      "rust-manual-port",
    ]);
    expect(browserOnlyScopes.map((scope) => scope.scope)).toEqual([
      "browser-client",
    ]);
    expect(
      expectedImplementationAction("executable-nondata", browserOnlyScopes)
    ).toBe("retain-browser-client");
    expect(
      expectedImplementationAction("executable-nondata", alertScopes)
    ).toBe("retain-multiple-scopes");
  });

  // prove every filesystem source addition changes the result
  it("detects empty and declaration-file additions without a source allowlist", () => {
    const root = createFixture();
    writeReviewedFixture(root);
    fs.writeFileSync(path.join(root, "shared/new-empty.ts"), "");
    fs.writeFileSync(
      path.join(root, "shared/new-contract.d.mts"),
      "export interface NewAmbient { id: string }\n"
    );

    const result = runSharedInventory({ repositoryRoot: root });

    expect(result.errors.join("\n")).toMatch(/New unreviewed bindings/);
    expect(result.errors.join("\n")).toMatch(/Inventory bytes are stale/);
    expect(
      result.inventory.sourceFiles.some(
        (item) => item.id === "shared/new-empty.ts"
      )
    ).toBe(true);
  });

  // prove every export-shape mutation is surfaced
  it("detects exported types, values, callables, inferred values, aliases, namespace, default, and star targets", () => {
    const root = createFixture();
    writeReviewedFixture(root);
    fs.appendFileSync(
      path.join(root, "shared/star.ts"),
      `export interface AddedType { field: string }
export const addedValue = { value: 1 };
export const addedCallable = (value: string) => value;
export const inferredAny = JSON.parse("{}");
export { addedValue as addedAlias };
export namespace AddedNamespace { export interface Nested { ok: true } }
export default interface AddedDefault { ok: true }
`
    );

    const result = runSharedInventory({ repositoryRoot: root });
    const message = result.errors.join("\n");

    expect(message).toContain("shared/star.ts#AddedType");
    expect(message).toContain("shared/star.ts#addedValue");
    expect(message).toContain("shared/star.ts#addedCallable");
    expect(message).toContain("shared/star.ts#inferredAny");
    expect(message).toContain("shared/star.ts#addedAlias");
    expect(message).toContain("shared/star.ts#AddedNamespace.Nested");
    expect(message).toContain("shared/star.ts#default");
    expect(message).toContain("shared/reexports.ts#AddedType");
  });

  // prove field, literal, and optionality mutations alter canonical bytes
  it("changes inventory bytes for field, literal, and optionality mutations", () => {
    const root = createFixture();
    const before = writeReviewedFixture(root);
    const sourcePath = path.join(root, "shared/base.ts");
    const source = fs.readFileSync(sourcePath, "utf8");
    fs.writeFileSync(
      sourcePath,
      source
        .replace("optional?: number", "optional: number; added: boolean")
        .replace('label: "base"', 'label: "changed"')
    );

    const after = mergeInventoryReviews(discoverSharedInventory(root), before);

    expect(renderSharedInventory(after)).not.toBe(
      renderSharedInventory(before)
    );
    expect(after.contentHash).not.toBe(before.contentHash);
    expect(
      after.bindings
        .find((binding) => binding.id === "shared/base.ts#NamedShape")
        ?.constructFlags.includes("optionalQuestionToken")
    ).toBe(false);
  });

  // prove same-id shape changes invalidate old review decisions
  it("rejects a stale classification when a value becomes callable", () => {
    const root = createFixture();
    const before = writeReviewedFixture(root);
    const sourcePath = path.join(root, "shared/base.ts");
    fs.writeFileSync(
      sourcePath,
      fs
        .readFileSync(sourcePath, "utf8")
        .replace(
          'export const literalValue = { enabled: true, label: "base" } as const;',
          "export const literalValue = (value: string): string => value;"
        )
    );

    const after = mergeInventoryReviews(discoverSharedInventory(root), before);
    const errors = validateSharedInventory(after, null, root);

    expect(errors.join("\n")).toContain(
      "Stale classification for shared/base.ts#literalValue"
    );
  });

  // prove deletion and rename are not silently accepted
  it("detects deleted and renamed sources and bindings", () => {
    const root = createFixture();
    writeReviewedFixture(root);
    fs.rmSync(path.join(root, "shared/zero.ts"));
    fs.renameSync(
      path.join(root, "shared/variant.mts"),
      path.join(root, "shared/renamed.mts")
    );

    const result = runSharedInventory({ repositoryRoot: root });
    const message = result.errors.join("\n");

    expect(message).toContain("Removed or renamed bindings still in inventory");
    expect(message).toContain("shared/variant.mts#MtsShape");
    expect(message).toContain("shared/renamed.mts#MtsShape");
  });

  // prove artifact corruption is rejected
  it("rejects duplicate, extra, and invalid classification rows", () => {
    const root = createFixture();
    writeReviewedFixture(root);
    const duplicate = readFixtureInventory(root);
    duplicate.bindings.push(structuredClone(duplicate.bindings[0]));
    duplicate.bindings[1].review!.classification = "invented-class";
    duplicate.bindings[2].review!.classification = "unsupported-build-failure";
    duplicate.bindings[2].review!.implementation = {
      action: "unsupported",
      evidence: ["tests/scripts/shared-types-inventory.test.ts"],
    };
    duplicate.bindings[2].review!.reason =
      "replace the unsupported fixture declaration";
    duplicate.bindings.push({
      ...structuredClone(duplicate.bindings[0]),
      id: "shared/extra.ts#extra",
    });
    writeFixtureInventory(root, duplicate);

    const result = runSharedInventory({ repositoryRoot: root });
    const message = result.errors.join("\n");

    expect(message).toContain("Duplicate binding ids");
    expect(message).toContain("Removed or renamed bindings still in inventory");
    expect(message).toContain("Invalid classification");
    expect(message).toContain("Unsupported binding");
  });

  // prove raw JSON is independently exhaustive
  it("requires explicit review for every new raw JSON file", () => {
    const root = createFixture();
    writeReviewedFixture(root);
    fs.writeFileSync(path.join(root, "shared/data/new.json"), '{"new":true}\n');

    const result = runSharedInventory({ repositoryRoot: root });
    const message = result.errors.join("\n");

    expect(message).toContain("New unreviewed raw JSON files");
    expect(message).toContain("shared/data/new.json");
    expect(message).toContain("Unclassified raw JSON");
  });

  // prove unsupported links never escape the root
  it("rejects shared symlinks instead of skipping or following them", () => {
    const root = createFixture();
    const outside = path.join(root, "outside.ts");
    fs.writeFileSync(outside, "export interface Outside { hidden: true }\n");
    fs.symlinkSync(outside, path.join(root, "shared/linked.ts"));

    expect(() => discoverSharedInventory(root)).toThrow(
      /Unsupported shared symlink/
    );
  });

  // prove the shared root itself cannot redirect discovery
  it("rejects a symlinked shared root", () => {
    const root = createFixture();
    const realShared = path.join(root, "shared-real");
    fs.renameSync(path.join(root, "shared"), realShared);
    fs.symlinkSync(realShared, path.join(root, "shared"));

    expect(() => discoverSharedInventory(root)).toThrow(
      /Unsupported shared symlink: shared/
    );
  });

  // prove compiler failures are actionable
  it("reports compiler diagnostics with stable source locations", () => {
    const root = createFixture();
    fs.writeFileSync(
      path.join(root, "shared/invalid.ts"),
      "export const invalid: MissingType = {};\n"
    );

    expect(() => discoverSharedInventory(root)).toThrow(
      /shared\/invalid\.ts:1:\d+ TS2304/
    );
  });

  // prove data any and unknown cannot hide behind broad labels
  it("rejects actionable data any and unknown mappings", () => {
    const root = createFixture();
    fs.writeFileSync(
      path.join(root, "shared/unsafe.ts"),
      `export interface UnknownData { payload: unknown }
export interface AnyData { payload: any }
`
    );
    const discovered = discoverSharedInventory(root);
    const reviewed = reviewDiscovery(discovered);
    const unknown = reviewed.bindings.find(
      (binding) => binding.id === "shared/unsafe.ts#UnknownData"
    );
    const any = reviewed.bindings.find(
      (binding) => binding.id === "shared/unsafe.ts#AnyData"
    );
    unknown!.review!.semanticMappings = [
      {
        construct: "unknown",
        direction: "data",
        evidence: ["shared/unsafe.ts#UnknownData.payload"],
        occurrenceId: "shared/unsafe.ts#UnknownData.payload:UnknownKeyword",
        owner: "inventory-test",
        policy: "opaque-json",
        symbolEvidence: ["shared/unsafe.ts#UnknownData.payload"],
        targetDomain: "OpaqueJson",
      },
    ];

    const errors = validateSharedInventory(reviewed, null, root);

    expect(errors.join("\n")).toContain("Invalid semantic mapping");
    expect(errors.join("\n")).toContain("Unmapped unknown occurrence");
    expect(errors.join("\n")).toContain(`Unsupported data any in ${any!.id}`);
  });

  // prove unknown review is exact per occurrence and direction
  it("rejects a second unknown field and a callable unknown output", () => {
    const root = createFixture();
    fs.mkdirSync(path.join(root, "shared/contracts"), { recursive: true });
    fs.writeFileSync(
      path.join(root, "shared/contracts/ssrRenderer.ts"),
      `export interface PublicSsrRenderDocumentInput {
  snapshot: unknown;
  second: unknown;
}
`
    );
    fs.writeFileSync(
      path.join(root, "shared/unknown-output.ts"),
      "export const unknownOutput = (): unknown => ({ value: true });\n"
    );
    const reviewed = reviewDiscovery(discoverSharedInventory(root));
    const errors = validateSharedInventory(reviewed, null, root).join("\n");

    expect(errors).toContain(
      "Unmapped unknown occurrence in shared/contracts/ssrRenderer.ts#PublicSsrRenderDocumentInput"
    );
    expect(errors).toContain(
      "Unmapped unknown occurrence in shared/unknown-output.ts#unknownOutput"
    );
  });

  // prove source-backed symbol evidence must resolve exactly
  it("rejects invented symbol evidence for an unknown occurrence", () => {
    const root = createFixture();
    fs.writeFileSync(
      path.join(root, "shared/validator.ts"),
      "export const isValue = (value: unknown): value is string => typeof value === 'string';\n"
    );
    const reviewed = reviewDiscovery(discoverSharedInventory(root));
    const binding = reviewed.bindings.find(
      (item) => item.id === "shared/validator.ts#isValue"
    );
    binding!.review!.semanticMappings[0].symbolEvidence = [
      "shared/validator.ts#missing",
    ];

    expect(validateSharedInventory(reviewed, null, root).join("\n")).toContain(
      "Unresolvable symbol evidence for shared/validator.ts#isValue"
    );
  });

  // prove cosmetic evidence swaps cannot preserve a valid snapshot mapping
  it("requires exact mapping, implementation, and review evidence identities", () => {
    const reviewed = reviewDiscovery(discoverSharedInventory(process.cwd()));
    const swapped = structuredClone(reviewed);
    const snapshot = swapped.bindings.find(
      (binding) =>
        binding.id ===
        "shared/contracts/ssrRenderer.ts#PublicSsrRenderDocumentInput"
    );
    const snapshotMapping = snapshot!.review!.semanticMappings.find(
      (mapping) => mapping.policy === "unvalidated-public-ssr-snapshot"
    );
    snapshotMapping!.evidence = ["tests/does-not-exist.test.ts"];
    snapshot!.review!.implementation!.evidence = [
      "tests/does-not-exist.test.ts",
    ];
    snapshot!.review!.testEvidence = ["tests/does-not-exist.test.ts"];

    const swappedErrors = validateSharedInventory(
      swapped,
      null,
      process.cwd()
    ).join("\n");
    expect(swappedErrors).toContain("Invalid review test evidence");
    expect(swappedErrors).toContain("Invalid implementation disposition");
    expect(swappedErrors).toContain("Semantic mapping evidence mismatch");
    expect(swappedErrors).toContain("tests/does-not-exist.test.ts");

    const omitted = structuredClone(reviewed);
    const omittedSnapshot = omitted.bindings.find(
      (binding) => binding.id === snapshot!.id
    );
    const omittedMapping = omittedSnapshot!.review!.semanticMappings.find(
      (mapping) => mapping.policy === "unvalidated-public-ssr-snapshot"
    );
    omittedMapping!.evidence = omittedMapping!.evidence.slice(1);

    expect(
      validateSharedInventory(omitted, null, process.cwd()).join("\n")
    ).toContain("Semantic mapping evidence mismatch");
  });

  // prove actual private library imports still require mapping
  it("resolves private Date and aliased Luxon fields from their declarations", () => {
    const root = createFixture();
    fs.writeFileSync(
      path.join(root, "shared/private-temporal.ts"),
      `import { DateTime, DateTime as LuxonAlias } from "luxon";
interface PrivateTemporal { at: Date; zoned: DateTime; aliased: LuxonAlias }
export interface PublicTemporal { value: PrivateTemporal }
`
    );

    const binding = discoverSharedInventory(root).bindings.find(
      (item) => item.id === "shared/private-temporal.ts#PublicTemporal"
    );

    expect(binding?.constructFlags).toEqual(
      expect.arrayContaining(["Date", "LuxonDateTime"])
    );
    expect(expectedClassification(binding!)).toBe(
      "explicit-semantic-library-mapping"
    );
  });

  // prove local names cannot impersonate Date or Luxon
  it("rejects locally shadowed Date and DateTime library markers", () => {
    const root = createFixture();
    fs.writeFileSync(
      path.join(root, "shared/shadowed-temporal.ts"),
      `class Date {}
class DateTime {}
interface PrivateTemporal { at: Date; zoned: DateTime }
export interface PublicTemporal { value: PrivateTemporal }
`
    );

    const binding = discoverSharedInventory(root).bindings.find(
      (item) => item.id === "shared/shadowed-temporal.ts#PublicTemporal"
    );

    expect(binding?.constructFlags).not.toEqual(
      expect.arrayContaining(["Date", "LuxonDateTime"])
    );
    expect(expectedClassification(binding!)).toBe("generated-data");
  });

  // prove callable any requires its exact exception
  it("allows callable any only with the explicit non-data exception", () => {
    const root = createFixture();
    fs.writeFileSync(
      path.join(root, "shared/callable-any.ts"),
      "export const callableAny = (value: any): any => value;\n"
    );
    const discovered = discoverSharedInventory(root);
    const reviewed = reviewDiscovery(discovered);
    const binding = reviewed.bindings.find(
      (item) => item.id === "shared/callable-any.ts#callableAny"
    );
    binding!.review!.semanticMappings = [];

    expect(validateSharedInventory(reviewed, null, root).join("\n")).toContain(
      "requires the callable-nondata-exception"
    );

    binding!.review!.semanticMappings = mappingsFor(binding!);
    expect(validateSharedInventory(reviewed, null, root)).toEqual([]);
  });

  // prove update writes pending rows but remains failing
  it("writes null review rows on update and keeps the gate failing", () => {
    const root = createFixture();
    writeReviewedFixture(root);
    fs.writeFileSync(
      path.join(root, "shared/new.ts"),
      "export interface PendingReview { id: string }\n"
    );
    fs.writeFileSync(
      path.join(root, "shared/private-only.ts"),
      "const hidden = 1;\nexport {};\n"
    );

    const result = runSharedInventory({ mode: "update", repositoryRoot: root });
    const written = readFixtureInventory(root);

    expect(result.errors.join("\n")).toContain("New unreviewed bindings");
    expect(result.errors.join("\n")).toContain("New unreviewed source files");
    expect(
      written.bindings.find(
        (binding) => binding.id === "shared/new.ts#PendingReview"
      )?.review
    ).toBeNull();
    expect(
      written.sourceFiles.find(
        (source) => source.id === "shared/private-only.ts"
      )?.review
    ).toBeNull();
  });

  // prove path-independent deterministic output
  it("renders byte-identical content and hashes across two roots", () => {
    const firstRoot = createFixture();
    const first = writeReviewedFixture(firstRoot);
    const secondRoot = fs.mkdtempSync(
      path.join(os.tmpdir(), "ferry-shared-inventory-copy-")
    );
    directories.push(secondRoot);
    fs.cpSync(firstRoot, secondRoot, { recursive: true });

    const second = mergeInventoryReviews(
      discoverSharedInventory(secondRoot),
      readFixtureInventory(secondRoot)
    );

    expect(second.contentHash).toBe(first.contentHash);
    expect(renderSharedInventory(second)).toBe(renderSharedInventory(first));
    expect(renderSharedInventoryDocumentation(second)).toBe(
      renderSharedInventoryDocumentation(first)
    );
  });
});
