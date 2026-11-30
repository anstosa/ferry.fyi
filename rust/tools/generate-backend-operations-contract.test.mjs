import assert from "node:assert/strict";
import { spawnSync } from "node:child_process";
import fs from "node:fs";
import path from "node:path";
import process from "node:process";
import test from "node:test";
import { fileURLToPath, URL } from "node:url";

import ts from "typescript";

import { generateBackendOperationsContract } from "./generate-backend-operations-contract.mjs";

const CANONICAL_PATH = fileURLToPath(
  new URL("../../shared/contracts/backendOperations.ts", import.meta.url)
);
const GENERATED_PATH = fileURLToPath(
  new URL("../src/contract/generated_backend_operations.rs", import.meta.url)
);
const RUST_TEST_PATH = fileURLToPath(
  new URL("../src/contract/generated_backend_operations_tests.rs", import.meta.url)
);
const canonical = fs.readFileSync(CANONICAL_PATH, "utf8");

// remove the first row from one exported literal array without changing its type annotation
function removeFirstArrayRow(source, exportName) {
  const sourceFile = ts.createSourceFile(
    CANONICAL_PATH,
    source,
    ts.ScriptTarget.Latest,
    true,
    ts.ScriptKind.TS
  );
  let target;
  // find the requested exported declaration
  for (const statement of sourceFile.statements) {
    // ignore non-variable statements
    if (!ts.isVariableStatement(statement)) {
      continue;
    }
    for (const declaration of statement.declarationList.declarations) {
      // retain only the requested declaration
      if (ts.isIdentifier(declaration.name) && declaration.name.text === exportName) {
        target = declaration.initializer;
      }
    }
  }
  // remove type-only expression wrappers
  while (
    target &&
    (ts.isAsExpression(target) ||
      ts.isSatisfiesExpression(target) ||
      ts.isParenthesizedExpression(target))
  ) {
    target = target.expression;
  }
  // require at least two rows for a source-safe splice
  if (!target || !ts.isArrayLiteralExpression(target) || target.elements.length < 2) {
    throw new Error(`cannot find array ${exportName}`);
  }
  const start = target.elements[0].getStart(sourceFile);
  const end = target.elements[1].getStart(sourceFile);
  return `${source.slice(0, start)}${source.slice(end)}`;
}

// collect direct literal identities from one canonical exported array
function collectLiteralField(source, exportName, fieldName) {
  const sourceFile = ts.createSourceFile(
    CANONICAL_PATH,
    source,
    ts.ScriptTarget.Latest,
    true,
    ts.ScriptKind.TS
  );
  let target;
  // find the requested exported declaration
  for (const statement of sourceFile.statements) {
    // ignore non-variable statements
    if (!ts.isVariableStatement(statement)) {
      continue;
    }
    for (const declaration of statement.declarationList.declarations) {
      // retain only the requested declaration
      if (ts.isIdentifier(declaration.name) && declaration.name.text === exportName) {
        target = declaration.initializer;
      }
    }
  }
  // remove type-only expression wrappers
  while (
    target &&
    (ts.isAsExpression(target) ||
      ts.isSatisfiesExpression(target) ||
      ts.isParenthesizedExpression(target))
  ) {
    target = target.expression;
  }
  // require one literal source array
  if (!target || !ts.isArrayLiteralExpression(target)) {
    throw new Error(`cannot find array ${exportName}`);
  }
  return target.elements.map((element, index) => {
    // reject non-object rows in the test authority reader
    if (!ts.isObjectLiteralExpression(element)) {
      throw new Error(`${exportName}[${index}] is not an object`);
    }
    const property = element.properties.find(
      (candidate) =>
        ts.isPropertyAssignment(candidate) &&
        ((ts.isIdentifier(candidate.name) && candidate.name.text === fieldName) ||
          (ts.isStringLiteral(candidate.name) && candidate.name.text === fieldName))
    );
    // require a direct string identity field
    if (
      !property ||
      !ts.isPropertyAssignment(property) ||
      !ts.isStringLiteral(property.initializer)
    ) {
      throw new Error(`${exportName}[${index}].${fieldName} is not a string literal`);
    }
    return property.initializer.text;
  });
}

// compile and execute the standalone generated rust tests at one optimization profile
function runRustProfile(t, optimization) {
  const scratch = fs.mkdtempSync(
    path.join("/dev/shm", `ferry-backend-operations-opt${optimization}-`)
  );
  t.after(() => fs.rmSync(scratch, { recursive: true }));
  const binary = path.join(scratch, "generated-backend-operations-tests");
  const compile = spawnSync(
    process.env.RUSTC ?? "rustc",
    [
      "--edition",
      "2024",
      "--test",
      RUST_TEST_PATH,
      "-D",
      "warnings",
      "-C",
      `opt-level=${optimization}`,
      "-o",
      binary,
    ],
    { encoding: "utf8", timeout: 120_000 }
  );
  assert.equal(
    compile.status,
    0,
    `opt-level ${optimization} rust compile failed:\n${compile.stderr}`
  );
  const execute = spawnSync(binary, ["--test-threads=1"], {
    encoding: "utf8",
    timeout: 120_000,
  });
  assert.equal(
    execute.status,
    0,
    `opt-level ${optimization} rust tests failed:\n${execute.stdout}\n${execute.stderr}`
  );
  assert.match(execute.stdout, /test result: ok\. 4 passed; 0 failed/);
}

// compile the standalone generated rust tests with the strict default clippy group
function runRustClippy(t) {
  const scratch = fs.mkdtempSync(
    path.join("/dev/shm", "ferry-backend-operations-clippy-")
  );
  t.after(() => fs.rmSync(scratch, { recursive: true }));
  const binary = path.join(scratch, "generated-backend-operations-clippy");
  const lint = spawnSync(
    process.env.CLIPPY_DRIVER ?? "clippy-driver",
    [
      "--edition",
      "2024",
      "--test",
      RUST_TEST_PATH,
      "-D",
      "warnings",
      "-D",
      "clippy::all",
      "-o",
      binary,
    ],
    { encoding: "utf8", timeout: 120_000 }
  );
  assert.equal(lint.status, 0, `strict clippy failed:\n${lint.stdout}\n${lint.stderr}`);
}

test("generation is deterministic and covers every canonical row identity", () => {
  const output = generateBackendOperationsContract({ sourceText: canonical });
  assert.equal(output, generateBackendOperationsContract({ sourceText: canonical }));
  assert.equal(output, fs.readFileSync(GENERATED_PATH, "utf8"));
  const collections = [
    ["backendHttpOperations", "id"],
    ["backendJobDefinitions", "id"],
    ["backendJobInvocations", "id"],
    ["backendPublicApiEffectReferences", "operationId"],
    ["backendRouteGuards", "id"],
  ];
  // require every canonical row identity to appear in generated rust
  for (const [exportName, fieldName] of collections) {
    for (const identity of collectLiteralField(canonical, exportName, fieldName)) {
      assert.ok(output.includes(JSON.stringify(identity)), `${exportName}: missing ${identity}`);
    }
  }
  assert.equal((output.match(/^ {4}BackendHttpOperation \{$/gm) ?? []).length, 150);
  assert.equal((output.match(/^ {4}BackendJobDefinition \{$/gm) ?? []).length, 29);
  assert.equal((output.match(/BackendJobInvocation::(?:Boot|Request)\(/g) ?? []).length, 59);
  assert.equal(
    (output.match(/^ {4}BackendPublicApiEffectReference \{$/gm) ?? []).length,
    22
  );
  assert.equal((output.match(/= &\[BackendRouteGuard \{/g) ?? []).length, 1);
  assert.equal((output.match(/effect_evidence: Some/g) ?? []).length, 144);
  assert.equal((output.match(/effect_evidence: None/g) ?? []).length, 6);
  assert.equal((output.match(/handler_chain: Some/g) ?? []).length, 144);
  assert.equal((output.match(/handler_chain: None/g) ?? []).length, 6);
  assert.equal((output.match(/registry_operation: Some/g) ?? []).length, 19);
  assert.equal((output.match(/registry_operation: None/g) ?? []).length, 10);
  assert.equal((output.match(/startup_sources: Some/g) ?? []).length, 1);
  assert.equal((output.match(/startup_sources: None/g) ?? []).length, 28);
});

test("row count, shape, export, discriminator, and authority mutations fail closed", () => {
  assert.throws(
    () =>
      generateBackendOperationsContract({
        sourceText: removeFirstArrayRow(canonical, "backendHttpOperations"),
      }),
    /backendHttpOperations: expected 150 rows; received 149/
  );
  assert.throws(
    () =>
      generateBackendOperationsContract({
        sourceText: canonical.replace(
          '    auth: "public-or-route-specific",',
          '    auth: "public-or-route-specific",\n    unsupportedField: true,'
        ),
      }),
    /(?:expected fields.*unsupportedField|unsupportedField.*does not exist)/
  );
  assert.throws(
    () =>
      generateBackendOperationsContract({
        sourceText: canonical.replace(
          '    id: "invoke.startup.initialize-wsf-seed",',
          '    id: "invoke.startup.initialize-wsf-seed",\n    unreviewedInvocationField: true,'
        ),
      }),
    /(?:unreviewedInvocationField.*does not exist|expected fields.*unreviewedInvocationField)/
  );
  assert.throws(
    () =>
      generateBackendOperationsContract({
        sourceText: canonical.replace('    kind: "startup",', '    kind: "request",'),
      }),
    /typescript compiler rejected backend operations/
  );
  assert.throws(
    () =>
      generateBackendOperationsContract({
        sourceText: canonical.replace(
          "export const backendPublicApiOperations = publicApiOperations;",
          "export const backendPublicApiOperations = [...publicApiOperations];"
        ),
      }),
    /must alias publicApiOperations directly/
  );
  assert.throws(
    () =>
      generateBackendOperationsContract({
        sourceText: `${canonical}\nexport const unreviewedBackendOperation = true;\n`,
      }),
    /backend operations exports drifted/
  );
});

test("declaration and route status mutations fail before rust emission", () => {
  assert.throws(
    () =>
      generateBackendOperationsContract({
        sourceText: `${canonical}\nexport interface BackendHttpOperation {}\n`,
      }),
    /BackendHttpOperation: expected exactly one interface declaration; received 2/
  );
  assert.throws(
    () =>
      generateBackendOperationsContract({
        sourceText: canonical.replace(
          "  readonly auth: string;",
          "  readonly auth: string | number;"
        ),
      }),
    /BackendHttpOperation\.auth: expected.*type=string/
  );
  assert.throws(
    () =>
      generateBackendOperationsContract({
        sourceText: canonical.replace("  readonly auth: string;", "  auth: string;"),
      }),
    /BackendHttpOperation\.auth: expected readonly=true.*readonly=false/
  );
  assert.throws(
    () =>
      generateBackendOperationsContract({
        sourceText: canonical.replace(
          "      readonly entrypointSelector?: never;",
          "      readonly entrypointSelector?: BackendJobEntrypointSelector;"
        ),
      }),
    /BackendJobInvocation\.request\.entrypointSelector: expected.*type=never/
  );
  assert.throws(
    () =>
      generateBackendOperationsContract({
        sourceText: canonical.replaceAll(
          "server/development.ts:startDevelopmentServer:initializeWsfSeed",
          "server/development.ts:startDevelopmentServer:initializeWsfSeedDrift"
        ),
      }),
    /BackendJobInvocation\.boot\.startupSources: expected/
  );
  assert.throws(
    () =>
      generateBackendOperationsContract({
        sourceText: canonical.replace("      status: 404,", "      status: 70000,"),
      }),
    /expected integer HTTP status from 100 through 599/
  );
});

test("standalone generated rust passes debug and optimized profiles", (t) => {
  runRustProfile(t, 0);
  runRustProfile(t, 3);
  runRustClippy(t);
});
