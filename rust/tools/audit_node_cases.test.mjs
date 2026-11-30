import assert from "node:assert/strict";
import { Buffer } from "node:buffer";
import { createHash } from "node:crypto";
import { test } from "node:test";

import { auditNodeCases, literalCaseTitles } from "./audit_node_cases.mjs";

const manifestVersion = `p2-${"a".repeat(64)}`;
const file = "tests/server/readiness.test.ts";
const basic = `import { describe, it } from "vitest";
describe("readiness", () => { it("reports draining", () => {}); });`;

/** pin one in-memory capture
 * @param {Buffer} raw
 */
const digest = (raw) => createHash("sha256").update(raw).digest("hex");

// build a review with one represented operation and one outstanding operation
function fixture(source = basic) {
  const raw = Buffer.from(source);
  const coverage = Buffer.from(
    JSON.stringify({
      formatVersion: "ferry-fyi-backend-operation-coverage-v2",
      manifestVersion,
      operations: { ready: { id: "ready" }, pending: { id: "pending" } },
    })
  );
  const ref = {
    file,
    titles: ["readiness", "reports draining"],
    sourceSha256: digest(raw),
    behavior: "returns 503",
  };
  const registry = {
    schema: 1,
    manifestVersion,
    coverageSha256: digest(coverage),
    operations: { ready: [ref] },
  };
  /** resolve only the synthetic test source
   * @param {string} name
   */
  const read = (name) => {
    assert.equal(name, file);
    return raw;
  };
  return { coverage, ref, registry, read };
}

// report exactly which operations are still missing reviewed cases
test("distinguishes inspected references from missing operations", () => {
  const { coverage, registry, read } = fixture();
  assert.deepEqual(auditNodeCases(coverage, registry, read), {
    manifestVersion,
    operationCount: 2,
    reviewedCount: 1,
    missing: ["pending"],
  });
});

// hold stale rows before trying to parse their sources
test("rejects changed inventory bytes and invented operations", () => {
  const { coverage, ref, registry, read } = fixture();
  assert.throws(
    () =>
      auditNodeCases(
        Buffer.concat([coverage, Buffer.from("\n")]),
        registry,
        read
      ),
    /current operation inventory/
  );
  Object.assign(registry.operations, { unknown: [ref] });
  assert.throws(
    () => auditNodeCases(coverage, registry, read),
    /unknown operation: unknown/
  );
});

// exclude path-based metadata and byte drift
test("rejects generic inventory suites and changed test source", () => {
  const { coverage, ref, registry, read } = fixture();
  ref.file = "tests/shared/backend-operations.test.ts";
  assert.throws(
    () => auditNodeCases(coverage, registry, read),
    /not a behavioral test path/
  );
  ref.file = file;
  ref.sourceSha256 = "0".repeat(64);
  assert.throws(
    () => auditNodeCases(coverage, registry, read),
    /test source drift/
  );
});

// require one exact qualified title rather than just a file or substring
test("rejects missing and ambiguous cases and duplicate review references", () => {
  const one = fixture();
  one.registry.operations.ready.push(one.ref);
  assert.throws(
    () => auditNodeCases(one.coverage, one.registry, one.read),
    /duplicate case reference/
  );
  one.registry.operations.ready.pop();
  one.ref.titles[1] = "draining";
  assert.throws(
    () => auditNodeCases(one.coverage, one.registry, one.read),
    /missing or ambiguous case/
  );
  const two = fixture(
    `${basic}\ndescribe("readiness", () => { it("reports draining", () => {}); });`
  );
  assert.throws(
    () => auditNodeCases(two.coverage, two.registry, two.read),
    /missing or ambiguous case/
  );
});

// do not count deliberately dormant registrations
test("unmodified Vitest registration names and literal suites are required", () => {
  const source = `${basic}
it.skip("skipped", () => {});
it.only("only", () => {});
it.todo("todo");
describe.skip("inactive", () => { it("hidden", () => {}); });
describe("shadow", () => { const it = () => {}; it("hidden", () => {}); });
if (false) it("conditional", () => {});
it(variable, () => {});
const other = it; other("indirect", () => {});
function unused() { it("uninvoked", () => {}); }
`;
  assert.deepEqual(literalCaseTitles(file, source), [
    ["readiness", "reports draining"],
  ]);
  assert.deepEqual(
    literalCaseTitles(
      file,
      `import { test as it } from "vitest"; it("aliased", () => {});`
    ),
    []
  );
  assert.throws(
    () => literalCaseTitles(file, `${basic}\nconst broken =`),
    /invalid test syntax/
  );
});
