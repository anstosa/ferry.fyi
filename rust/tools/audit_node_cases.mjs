import { createHash } from "node:crypto";
import { readFileSync, realpathSync } from "node:fs";
import path from "node:path";
import process from "node:process";
import { URL, fileURLToPath, pathToFileURL } from "node:url";

import ts from "typescript";

const coveragePath = "docs/backend-inventory/operation-coverage.json";
const schemaPath = "rust/tools/node-parity-cases.json";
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

/** join reviewed evidence to exactly one current inventory and exact test bytes
 * @param {import("node:buffer").Buffer} coverageRaw
 * @param {unknown} registry
 * @param {(file: string) => import("node:buffer").Buffer} readSource
 */
export function auditNodeCases(coverageRaw, registry, readSource) {
  const coverage = JSON.parse(coverageRaw.toString("utf8"));
  requireEvidence(
    coverage?.formatVersion === "ferry-fyi-backend-operation-coverage-v2" &&
      /^p2-[a-f0-9]{64}$/u.test(coverage.manifestVersion) &&
      isRecord(coverage.operations),
    "invalid operation inventory"
  );
  requireEvidence(
    isRecord(registry) &&
      registry.schema === 1 &&
      registry.manifestVersion === coverage.manifestVersion &&
      registry.coverageSha256 === sha256(coverageRaw) &&
      isRecord(registry.operations),
    "case registry does not match the current operation inventory"
  );
  return {
    manifestVersion: coverage.manifestVersion,
    ...auditCaseReferences(
      coverage.operations,
      registry.operations,
      readSource
    ),
  };
}

/** run a read-only audit of the checked-in inputs
 * @param {string[]} args
 */
function main(args) {
  requireEvidence(
    args.length === 0 ||
      (args.length === 1 && args[0] === "--require-complete"),
    "usage: node rust/tools/audit_node_cases.mjs [--require-complete]"
  );
  const root = fileURLToPath(new URL("../../", import.meta.url));
  /** read only the fixed inventory and registered test sources from the checkout
   * @param {string} relative
   */
  function read(relative) {
    const target = path.join(root, relative);
    requireEvidence(
      target === realpathSync(target),
      `unexpected checkout path: ${relative}`
    );
    return readFileSync(target);
  }
  const report = auditNodeCases(
    read(coveragePath),
    JSON.parse(read(schemaPath).toString("utf8")),
    read
  );
  process.stdout.write(`${JSON.stringify(report, null, 2)}\n`);
  return args.length && report.missing.length ? 1 : 0;
}

// imports expose the pure checker without performing file reads
if (
  process.argv[1] &&
  pathToFileURL(process.argv[1]).href === import.meta.url
) {
  try {
    process.exitCode = main(process.argv.slice(2));
  } catch (error) {
    process.stderr.write(
      `${error instanceof Error ? error.message : String(error)}\n`
    );
    process.exitCode = 2;
  }
}
