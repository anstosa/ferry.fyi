import assert from "node:assert/strict";
import fs from "node:fs";
import path from "node:path";
import test from "node:test";

import { generateContractSource } from "../../../scripts/generate-rust-contracts.mjs";

const PUBLIC_SOURCE = `
export const publicApiOperations = [
  {
    advertiseInLlms: true,
    auth: "public",
    cache: "live-no-store",
    documentInDataSources: true,
    freshness: "fixture",
    includeInOpenApi: true,
    method: "GET",
    operationId: "getFixture",
    path: "/api/fixtures/{fixtureId}",
    rate: "anonymous-read",
    responseClass: "resource",
    summary: "Get fixture",
  },
] as const;
`;

const SHARED_API_SOURCE = `
export interface WSFStatus {
  offline: boolean;
  coreReady?: boolean;
  warming?: boolean;
}
`;

const BACKEND_SOURCE = `
import { publicApiOperations } from "./publicApiOperations";
export const BACKEND_OPERATIONS_FORMAT_VERSION = "fixture-v1";
export const BACKEND_OPERATIONS_SEMANTIC_HASH = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
export const BACKEND_OPERATIONS_MANIFEST_VERSION = "p2-aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
export const backendPublicApiOperations = publicApiOperations;
export const backendPublicApiEffectReferences = [
  { effectIds: ["effect.fixture"], operationId: "getFixture" },
];
export const backendHttpOperations = [
  {
    auth: "public-or-route-specific",
    body: "none",
    effectEvidence: ["fixture"],
    effectIds: ["effect.telemetry.runtime"],
    effectScope: "fixture",
    environment: "all",
    handlerChain: ["sha256:fixture"],
    id: "http.health.get.healthz",
    implicitHead: true,
    inputType: "GET|HEAD /healthz",
    methods: ["GET", "HEAD"],
    order: 1,
    outputType: "fixture",
    path: "/healthz",
    policy: ["health-before-https"],
    source: "fixture",
    status: "inventoried-current-node-behavior",
    surface: "health",
  },
  {
    auth: "public-or-route-specific",
    body: "none",
    effectEvidence: ["fixture"],
    effectIds: ["effect.telemetry.runtime"],
    effectScope: "fixture",
    environment: "all",
    handlerChain: ["sha256:fixture"],
    id: "http.health.get.readyz",
    implicitHead: true,
    inputType: "GET|HEAD /readyz",
    methods: ["GET", "HEAD"],
    order: 2,
    outputType: "fixture",
    path: "/readyz",
    policy: ["health-before-https"],
    source: "fixture",
    status: "inventoried-current-node-behavior",
    surface: "health",
  },
];
`;

// create one isolated compiler fixture
function writeFixture(
  root,
  publicSource = PUBLIC_SOURCE,
  backendSource = BACKEND_SOURCE,
  sharedApiSource = SHARED_API_SOURCE
) {
  fs.mkdirSync(root, { recursive: true });
  const publicPath = path.join(root, "publicApiOperations.ts");
  const backendPath = path.join(root, "backendOperations.ts");
  const sharedApiPath = path.join(root, "api.ts");
  fs.writeFileSync(publicPath, publicSource);
  fs.writeFileSync(backendPath, backendSource);
  fs.writeFileSync(sharedApiPath, sharedApiSource);
  return { backendPath, publicPath, sharedApiPath };
}

// remove bounded fixture storage
test.after(() => {
  // clean every owned test directory
  for (const root of fixtureRoots) {
    fs.rmSync(root, { force: true, recursive: true });
  }
});

const fixtureRoots = [];

// allocate one bounded temporary root
function temporaryRoot() {
  const root = fs.mkdtempSync(path.join("/dev/shm", "ferry-contract-"));
  fixtureRoots.push(root);
  return root;
}

// prove absolute source paths never enter output
test("generation is path independent", () => {
  const first = writeFixture(temporaryRoot());
  const second = writeFixture(temporaryRoot());
  assert.equal(generateContractSource(first), generateContractSource(second));
});

// prove a canonical literal mutation changes rust output
test("typescript mutations change generated output", () => {
  const original = writeFixture(temporaryRoot());
  const mutated = writeFixture(
    temporaryRoot(),
    PUBLIC_SOURCE.replace(
      'operationId: "getFixture"',
      'operationId: "readFixture"'
    ),
    BACKEND_SOURCE.replace(
      'operationId: "getFixture"',
      'operationId: "readFixture"'
    )
  );
  assert.notEqual(
    generateContractSource(original),
    generateContractSource(mutated)
  );
});

// prove erased any cannot cross generation
test("generation rejects any", () => {
  const fixture = writeFixture(
    temporaryRoot(),
    PUBLIC_SOURCE.replace(
      'path: "/api/fixtures/{fixtureId}"',
      'path: ("/api/fixtures/{fixtureId}" as any)'
    )
  );
  assert.throws(
    () => generateContractSource(fixture),
    /any or unknown is not generatable/
  );
});

// prove an unclassified field fails closed
test("generation rejects unclassified fields", () => {
  const fixture = writeFixture(
    temporaryRoot(),
    PUBLIC_SOURCE.replace(
      'summary: "Get fixture"',
      'newPolicy: "unknown",\n    summary: "Get fixture"'
    )
  );
  assert.throws(
    () => generateContractSource(fixture),
    /unclassified field newPolicy/
  );
});

// prove wrong literal shapes fail with the owning field
test("generation rejects invalid field shapes", () => {
  const fixture = writeFixture(
    temporaryRoot(),
    PUBLIC_SOURCE.replace("advertiseInLlms: true", 'advertiseInLlms: "yes"')
  );
  assert.throws(
    () => generateContractSource(fixture),
    /advertiseInLlms: expected a boolean literal/
  );
});

// prove partial parameter syntax cannot widen route matching
test("generation rejects malformed route parameters", () => {
  const fixture = writeFixture(
    temporaryRoot(),
    PUBLIC_SOURCE.replace(
      "/api/fixtures/{fixtureId}",
      "/api/fixtures/prefix-{fixtureId}"
    )
  );
  assert.throws(
    () => generateContractSource(fixture),
    /malformed parameter segment/
  );
});

// prove the manifest version remains bound to its semantic hash
test("generation rejects an unbound manifest version", () => {
  const fixture = writeFixture(
    temporaryRoot(),
    PUBLIC_SOURCE,
    BACKEND_SOURCE.replace(
      'BACKEND_OPERATIONS_MANIFEST_VERSION = "p2-aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa"',
      'BACKEND_OPERATIONS_MANIFEST_VERSION = "p2-bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb"'
    )
  );
  assert.throws(
    () => generateContractSource(fixture),
    /must bind the semantic hash/
  );
});

// prove shared optionality cannot drift into a hand-maintained mapping
test("generation rejects wsf status optionality drift", () => {
  const fixture = writeFixture(
    temporaryRoot(),
    PUBLIC_SOURCE,
    BACKEND_SOURCE,
    SHARED_API_SOURCE.replace("coreReady?: boolean", "coreReady: boolean")
  );
  assert.throws(
    () => generateContractSource(fixture),
    /WSFStatus.coreReady: expected optional boolean/
  );
});

// prove backend identity cannot be copied silently
test("generation requires the canonical backend alias", () => {
  const fixture = writeFixture(
    temporaryRoot(),
    PUBLIC_SOURCE,
    BACKEND_SOURCE.replace(
      "backendPublicApiOperations = publicApiOperations",
      "backendPublicApiOperations = [...publicApiOperations]"
    )
  );
  assert.throws(
    () => generateContractSource(fixture),
    /must directly alias publicApiOperations/
  );
});
