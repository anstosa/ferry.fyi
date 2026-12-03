import { createHash } from "node:crypto";

import ts from "typescript";

const shaPattern = /^[a-f0-9]{64}$/u;
const testPath = /^tests\/(?:[\w-]+\/)*[\w-]+\.test\.tsx?$/u;
const metadataOnly = new Set([
  "tests/scripts/backend-operations-inventory.test.ts",
  "tests/shared/backend-operations.test.ts",
]);

/** hash exact source bytes
 * @param {import("node:buffer").Buffer} bytes
 */
const sha256 = (bytes) => createHash("sha256").update(bytes).digest("hex");

/** distinguish object records from arrays and null
 * @param {unknown} value
 * @returns {value is Record<string, unknown>}
 */
const isRecord = (value) =>
  value !== null && typeof value === "object" && !Array.isArray(value);

/** reject stale or malformed evidence
 * @param {unknown} condition
 * @param {string} message
 * @returns {asserts condition}
 */
function requireEvidence(condition, message) {
  // invalid evidence cannot appear as reviewed
  if (!condition) throw new Error(message);
}

/** find direct static Vitest registrations without importing a test or the app
 * @param {string} file
 * @param {string} sourceText
 */
export function literalCaseTitles(file, sourceText) {
  const source = ts.createSourceFile(
    file,
    sourceText,
    ts.ScriptTarget.Latest,
    true
  );
  const options = { noLib: true, noResolve: true, types: [] };
  const compiler = ts.createProgram([file], options, {
    ...ts.createCompilerHost(options),
    // bind local scopes without reading imports or libraries
    getSourceFile: (name) => (name === file ? source : undefined),
  });
  requireEvidence(
    compiler.getSyntacticDiagnostics(source).length === 0,
    `invalid test syntax: ${file}`
  );
  const check = compiler.getTypeChecker();
  const vitest = new Set();
  // admit only bare named bindings from Vitest
  for (const statement of source.statements) {
    const binding =
      ts.isImportDeclaration(statement) &&
      ts.isStringLiteral(statement.moduleSpecifier) &&
      statement.moduleSpecifier.text === "vitest" &&
      !statement.importClause?.isTypeOnly &&
      statement.importClause?.namedBindings;
    // leave namespace and indirect registrations outside this checker
    if (!binding || !ts.isNamedImports(binding)) continue;
    // do not infer identities from aliased or type-only imports
    for (const { name, propertyName, isTypeOnly } of binding.elements) {
      // retain only registration names used below
      if (
        !propertyName &&
        !isTypeOnly &&
        ["describe", "test", "it"].includes(name.text)
      ) {
        const symbol = check.getSymbolAtLocation(name);
        requireEvidence(symbol, `unbound Vitest registration: ${file}`);
        vitest.add(symbol);
      }
    }
  }

  /** @type {string[][]} */
  const titles = [];
  /** descend only through plain static suite callbacks
   * @param {readonly ts.Statement[]} statements
   * @param {string[]} prefix
   */
  function visit(statements, prefix) {
    // inspect direct registrations rather than searching arbitrary expressions
    for (const statement of statements) {
      // do not count calls behind conditions or property modifiers
      if (
        !ts.isExpressionStatement(statement) ||
        !ts.isCallExpression(statement.expression)
      )
        continue;
      const {
        expression: callee,
        arguments: args,
        questionDotToken,
      } = statement.expression;
      // require a direct call of an imported registration function
      if (
        !ts.isIdentifier(callee) ||
        questionDotToken ||
        !vitest.has(check.getSymbolAtLocation(callee))
      )
        continue;
      const [title, callback] = args;
      // require a literal title and an inline callback
      if (
        !title ||
        !ts.isStringLiteralLike(title) ||
        !callback ||
        !(ts.isArrowFunction(callback) || ts.isFunctionExpression(callback))
      )
        continue;
      const qualified = [...prefix, title.text];
      // suites can contain other literal registrations but are not cases
      if (callee.text === "describe") {
        // do not follow suite parameters or computed callback bodies
        if (!callback.parameters.length && ts.isBlock(callback.body)) {
          visit(callback.body.statements, qualified);
        }
      } else {
        titles.push(qualified);
      }
    }
  }

  visit(source.statements, []);
  return titles;
}

/** verify reviewed cases against regenerated rows and exact test bytes
 * @param {Record<string, unknown>} operations
 * @param {Record<string, unknown>} reviews
 * @param {(file: string) => import("node:buffer").Buffer} readSource
 */
export function auditCaseReferences(operations, reviews, readSource) {
  const ids = Object.keys(operations).sort();
  requireEvidence(ids.length > 0, "empty operation inventory");
  /** @type {Map<string, { digest: string; titles: string[][] }>} */
  const sources = new Map();
  // check every review rather than ignoring obsolete or invented operation ids
  for (const [id, references] of Object.entries(reviews)) {
    const operation = operations[id];
    requireEvidence(
      Object.hasOwn(operations, id) &&
        isRecord(operation) &&
        operation.id === id,
      `unknown operation: ${id}`
    );
    requireEvidence(
      Array.isArray(references) && references.length > 0,
      `no cases for ${id}`
    );
    const seen = new Set();
    // verify each reviewed assertion is tied to a unique current registration
    for (const reference of references) {
      const { file, titles, sourceSha256, behavior } = reference ?? {};
      requireEvidence(
        typeof file === "string" &&
          testPath.test(file) &&
          !metadataOnly.has(file),
        `not a behavioral test path for ${id}: ${file}`
      );
      requireEvidence(
        Array.isArray(titles) &&
          titles.length > 0 &&
          titles.every(
            (title) => typeof title === "string" && title.trim() !== ""
          ) &&
          typeof behavior === "string" &&
          behavior.trim() !== "" &&
          typeof sourceSha256 === "string" &&
          shaPattern.test(sourceSha256),
        `invalid case reference for ${id}`
      );
      const key = JSON.stringify(titles);
      const identity = JSON.stringify([file, titles]);
      requireEvidence(
        !seen.has(identity),
        `duplicate case reference for ${id}: ${identity}`
      );
      seen.add(identity);
      // share each exact file read and parse across its reviewed operations
      if (!sources.has(file)) {
        const raw = readSource(file);
        const digest = sha256(raw);
        requireEvidence(digest === sourceSha256, `test source drift: ${file}`);
        sources.set(file, {
          digest,
          titles: literalCaseTitles(file, raw.toString("utf8")),
        });
      }
      const observed = sources.get(file);
      requireEvidence(
        observed?.digest === sourceSha256,
        `test source drift: ${file}`
      );
      requireEvidence(
        observed.titles.filter((title) => JSON.stringify(title) === key)
          .length === 1,
        `missing or ambiguous case for ${id}: ${identity}`
      );
    }
  }
  const missing = ids.filter((id) => !Object.hasOwn(reviews, id));
  return {
    operationCount: ids.length,
    reviewedCount: ids.length - missing.length,
    missing,
  };
}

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
