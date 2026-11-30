import { Buffer } from "node:buffer";

import { auditCaseReferences, auditNodeCases } from "./audit_node_cases.mjs";

const projectionFormat = "ferry-fyi-operation-case-subject-v1";
const operationsFormat = "ferry-fyi-backend-operations-v5";
const coverageFormat = "ferry-fyi-backend-operation-coverage-v3";

// order reviewed references without locale or registry insertion order
function compareCases(left, right) {
  const a = JSON.stringify([left.file, left.titles]);
  const b = JSON.stringify([right.file, right.titles]);
  return a < b ? -1 : a > b ? 1 : 0;
}

// keep generated identities outside the evidence subject
function evidenceSubject(base) {
  const { operationCoverage, ...facts } = base;
  delete facts.formatVersion;
  delete facts.manifestVersion;
  delete facts.semanticHash;
  delete facts.operationCoverageReceipt;
  const operations = Object.fromEntries(
    Object.entries(operationCoverage.operations).map(([id, row]) => {
      // remove the v4 heuristic, not any operation facts
      const operation = { ...row };
      delete operation.currentTsTests;
      return [id, operation];
    })
  );
  return { format: projectionFormat, facts, operations };
}

// reject a partial review set instead of falling back to domain suite names
function requireComplete(report) {
  // require a source-verified case for each operation
  if (report.missing.length) {
    throw new Error(`missing reviewed cases: ${report.missing.join(", ")}`);
  }
}

// migrate once from the exact predecessor while preserving all reviewed fields
export function migrateCaseReviews(base, review, readSource, hashCanonical) {
  const coverage = Buffer.from(
    `${JSON.stringify(base.operationCoverage, null, 2)}\n`
  );
  requireComplete(auditNodeCases(coverage, review, readSource));
  const subject = evidenceSubject(base);
  return {
    schema: 2,
    operationProjectionSha256: hashCanonical(subject),
    operations: Object.fromEntries(
      Object.entries(subject.operations).map(
        // keep one source-backed review binding per operation
        ([id, row]) => [
          id,
          {
            operationSha256: hashCanonical(row),
            cases: review.operations[id].toSorted(compareCases),
          },
        ]
      )
    ),
  };
}

// assemble v5 from discovery and portable reviews, independent of v5 outputs
export function buildCaseBoundInventory(
  base,
  review,
  readSource,
  hashCanonical
) {
  const subject = evidenceSubject(base);
  const operationProjectionSha256 = hashCanonical(subject);
  // reject stale reviews before reading referenced test files
  if (
    review?.schema !== 2 ||
    review.operationProjectionSha256 !== operationProjectionSha256 ||
    Object.keys(review).length !== 3 ||
    review.operations === null ||
    typeof review.operations !== "object" ||
    Array.isArray(review.operations)
  ) {
    throw new Error("case reviews do not match the operation evidence subject");
  }
  const reviews = Object.fromEntries(
    Object.entries(review.operations).map(([id, entry]) => {
      // bind every reviewed case set to the exact operation row
      if (
        !Object.hasOwn(subject.operations, id) ||
        entry?.operationSha256 !== hashCanonical(subject.operations[id]) ||
        !Object.hasOwn(entry, "cases") ||
        Object.keys(entry).length !== 2
      ) {
        throw new Error(`case review operation drift: ${id}`);
      }
      return [id, entry.cases];
    })
  );
  const result = auditCaseReferences(subject.operations, reviews, readSource);
  requireComplete(result);
  const operations = Object.fromEntries(
    Object.entries(subject.operations).map(([id, row]) => {
      // project admitted evidence fields without importing or running tests
      const currentNodeCases = reviews[id]
        .toSorted(compareCases)
        .map(({ file, titles, sourceSha256, behavior }) => ({
          file,
          titles: [...titles],
          sourceSha256,
          behavior,
        }));
      return [id, { ...row, currentNodeCases }];
    })
  );
  const coverageHash = hashCanonical(operations);
  const semantic = {
    formatVersion: operationsFormat,
    ...subject.facts,
    nodeCaseReviewReceipt: {
      operationProjectionSha256,
      operationCount: result.operationCount,
      referenceCount: Object.values(operations).reduce(
        (total, row) => total + row.currentNodeCases.length,
        0
      ),
      status: "source-reviewed-not-execution",
    },
    operationCoverageReceipt: {
      count: Object.keys(operations).length,
      sha256: coverageHash,
      source: "docs/backend-inventory/operation-coverage.json",
    },
  };
  const semanticHash = hashCanonical(semantic);
  const manifestVersion = `p2-${semanticHash}`;
  return {
    ...semantic,
    semanticHash,
    manifestVersion,
    operationCoverage: {
      coverageHash,
      formatVersion: coverageFormat,
      manifestVersion,
      operations,
      status:
        "reviewed literal Node source cases inventoried; execution, Rust implementations, Rust tests, and differential fixtures are not established by this inventory",
    },
  };
}
