import assert from "node:assert/strict";
import { Buffer } from "node:buffer";
import { createHash } from "node:crypto";
import { test } from "node:test";

import { hashCanonical } from "../../scripts/inventory-backend-operations.mjs";
import {
  buildCaseBoundInventory,
  migrateCaseReviews,
} from "./node_case_inventory.mjs";

const file = "tests/server/case-binding.test.ts";
const syntax = Buffer.from(`import { describe, it } from "vitest";
describe("service", () => {
  it("hits the database seam", () => {});
  it("blocks writes", () => {});
});`);

// bind one exact fixture byte stream
const sha256 = (bytes) => createHash("sha256").update(bytes).digest("hex");

// make mutable copies of the JSON-only fixtures
const clone = (value) => JSON.parse(JSON.stringify(value));

// supply small source-derived operation shapes and their predecessor reviews
function fixture() {
  const operations = {
    "http.data": {
      id: "http.data",
      currentTsTests: ["tests/shared/backend-operations.test.ts"],
      inputDescriptor: {
        method: "POST",
        path: "/api/data",
        auth: "owner",
        body: "json",
      },
      currentImplementation: {
        source: "server/data.ts",
        handlerChain: ["bound"],
      },
      effectIds: ["effect.db.write"],
      outputDescriptor: { status: 200, policy: "no-store" },
    },
    "job.cleanup": {
      id: "job.cleanup",
      currentTsTests: ["tests/shared/backend-operations.test.ts"],
      inputDescriptor: {
        cadence: "hourly",
        timezone: "local",
        selector: "production",
      },
      outputDescriptor: {
        lease: "db",
        retry: "none",
        shutdown: "tracked",
      },
    },
  };
  const manifestVersion = `p2-${"a".repeat(64)}`;
  const base = {
    formatVersion: "ferry-fyi-backend-operations-v4",
    manifestVersion,
    semanticHash: "a".repeat(64),
    lifecycle: { drainTimeoutMs: 25_000 },
    operationCoverage: {
      formatVersion: "ferry-fyi-backend-operation-coverage-v2",
      manifestVersion,
      operations,
    },
  };
  // construct a reference from a declared literal test title
  const ref = (title) => ({
    file,
    titles: ["service", title],
    sourceSha256: sha256(syntax),
    behavior: "fixture seam",
  });
  const registry = {
    schema: 1,
    manifestVersion,
    coverageSha256: sha256(
      `${JSON.stringify(base.operationCoverage, null, 2)}\n`
    ),
    operations: {
      "http.data": [ref("hits the database seam"), ref("blocks writes")],
      "job.cleanup": [ref("hits the database seam")],
    },
  };
  // read only the exact synthetic source
  const read = (relative) => {
    assert.equal(relative, file);
    return syntax;
  };
  const portable = migrateCaseReviews(base, registry, read, hashCanonical);
  return { base, registry, portable, read };
}

// prove regenerated evidence is independent of the output files and title insertion order
test("replaces heuristic paths with exact cases and binds the final manifest", () => {
  const { base, portable, read } = fixture();
  const result = buildCaseBoundInventory(base, portable, read, hashCanonical);
  const { semanticHash, manifestVersion, operationCoverage, ...payload } =
    result;
  const { "http.data": row } = operationCoverage.operations;
  assert.equal(Object.hasOwn(row, "currentTsTests"), false);
  assert.deepEqual(
    row.currentNodeCases.map(({ titles }) => titles[1]),
    ["blocks writes", "hits the database seam"]
  );
  assert.deepEqual(
    row.inputDescriptor,
    base.operationCoverage.operations["http.data"].inputDescriptor
  );
  assert.equal(semanticHash, hashCanonical(payload));
  assert.equal(manifestVersion, `p2-${semanticHash}`);
  assert.equal(
    operationCoverage.coverageHash,
    hashCanonical(operationCoverage.operations)
  );
  assert.equal(result.nodeCaseReviewReceipt.referenceCount, 3);
  portable.operations["http.data"].cases.reverse();
  assert.deepEqual(
    buildCaseBoundInventory(base, portable, read, hashCanonical),
    result
  );
  const changed = clone(portable);
  changed.operations["http.data"].cases[0].behavior = "changed review";
  assert.notEqual(
    buildCaseBoundInventory(base, changed, read, hashCanonical).manifestVersion,
    manifestVersion
  );
});

// reject stable-ID runtime changes before any referenced test source is read
test("invalidates reviews on HTTP, job, and lifecycle semantic drift", () => {
  const { base, portable } = fixture();
  const paths = [
    ["http.data", "inputDescriptor", "method"],
    ["http.data", "inputDescriptor", "path"],
    ["http.data", "inputDescriptor", "auth"],
    ["http.data", "inputDescriptor", "body"],
    ["http.data", "currentImplementation", "source"],
    ["http.data", "currentImplementation", "handlerChain"],
    ["http.data", "outputDescriptor", "policy"],
    ["job.cleanup", "inputDescriptor", "cadence"],
    ["job.cleanup", "inputDescriptor", "timezone"],
    ["job.cleanup", "inputDescriptor", "selector"],
    ["job.cleanup", "outputDescriptor", "lease"],
    ["job.cleanup", "outputDescriptor", "retry"],
    ["job.cleanup", "outputDescriptor", "shutdown"],
  ];
  // refuse file access while rejecting semantic drift
  const unread = () => assert.fail("review source should not be read");
  // mutate one row field without changing the operation ID
  for (const [id, section, field] of paths) {
    const altered = clone(base);
    altered.operationCoverage.operations[id][section][field] = "drift";
    assert.throws(
      () => buildCaseBoundInventory(altered, portable, unread, hashCanonical),
      /do not match the operation evidence subject/
    );
  }
  const altered = clone(base);
  altered.operationCoverage.operations["http.data"].effectIds = [];
  assert.throws(
    () => buildCaseBoundInventory(altered, portable, unread, hashCanonical),
    /do not match the operation evidence subject/
  );
  altered.operationCoverage.operations["http.data"].effectIds = [
    "effect.db.write",
  ];
  altered.lifecycle.drainTimeoutMs = 0;
  assert.throws(
    () => buildCaseBoundInventory(altered, portable, unread, hashCanonical),
    /do not match the operation evidence subject/
  );
});

// require exact closure before producing a successor
test("rejects incomplete, extra, misbound, duplicate, and drifting evidence", () => {
  const { base, portable, read } = fixture();
  const without = clone(portable);
  delete without.operations["job.cleanup"];
  const extra = clone(portable);
  extra.operations.unregistered = extra.operations["job.cleanup"];
  const rebound = clone(portable);
  rebound.operations["job.cleanup"].operationSha256 = "a".repeat(64);
  const duplicate = clone(portable);
  duplicate.operations["job.cleanup"].cases.push(
    duplicate.operations["job.cleanup"].cases[0]
  );
  const wrongPath = clone(portable);
  wrongPath.operations["job.cleanup"].cases[0].file =
    "tests/server/../outside.test.ts";
  const emptyClaim = clone(portable);
  emptyClaim.operations["job.cleanup"].cases[0].behavior = " ";
  const cyclic = { ...portable, manifestVersion: base.manifestVersion };

  // persist no result when any evidence check fails
  for (const [candidate, error] of [
    [without, /missing reviewed cases: job.cleanup/],
    [extra, /case review operation drift: unregistered/],
    [rebound, /case review operation drift: job.cleanup/],
    [duplicate, /duplicate case reference/],
    [wrongPath, /not a behavioral test path/],
    [emptyClaim, /invalid case reference/],
    [cyclic, /do not match the operation evidence subject/],
  ]) {
    assert.throws(
      () => buildCaseBoundInventory(base, candidate, read, hashCanonical),
      error
    );
  }
  assert.throws(
    // return unrelated bytes under a valid path
    () =>
      buildCaseBoundInventory(
        base,
        portable,
        () => Buffer.from("changed"),
        hashCanonical
      ),
    /test source drift/
  );
});

// authenticate the original v4 bytes before migrating a legacy registry
test("rejects stale and incomplete predecessor evidence", () => {
  const { base, registry, read } = fixture();
  const low = clone(registry);
  delete low.operations["job.cleanup"];
  assert.throws(
    () => migrateCaseReviews(base, low, read, hashCanonical),
    /missing reviewed cases: job.cleanup/
  );
  base.operationCoverage.operations["http.data"].currentTsTests.push(
    "other.test.ts"
  );
  assert.throws(
    () => migrateCaseReviews(base, registry, read, hashCanonical),
    /case registry does not match the current operation inventory/
  );
});
