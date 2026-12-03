#!/usr/bin/env node

import crypto from "node:crypto";
import fs from "node:fs";
import path from "node:path";
import process from "node:process";
import { spawnSync } from "node:child_process";
import { fileURLToPath, pathToFileURL } from "node:url";
import vm from "node:vm";

import ts from "typescript";

const ROOT = path.resolve(
  path.dirname(fileURLToPath(import.meta.url)),
  "../.."
);
const SOURCES = Object.freeze({
  backend: "shared/contracts/backendOperations.ts",
  publicApi: "shared/contracts/publicApiOperations.ts",
  ssrRoutes: "shared/lib/ssrRoutes.ts",
});
const OUTPUT = "rust/src/contract/generated_backend_operation_values.rs";

// expose exact source-to-symbol ownership to the coverage registry
export const BACKEND_OPERATION_VALUE_BINDINGS = Object.freeze([
  {
    path: SOURCES.backend,
    name: "backendBootJobSelectors",
    rustSymbol: "BACKEND_BOOT_JOB_SELECTORS",
  },
  {
    path: SOURCES.backend,
    name: "backendOperationsDiscovery",
    rustSymbol: "BACKEND_OPERATIONS_DISCOVERY",
  },
  {
    path: SOURCES.backend,
    name: "backendP1Compatibility",
    rustSymbol: "BACKEND_P1_COMPATIBILITY",
  },
  {
    path: SOURCES.backend,
    name: "backendPublicApiOperations",
    rustSymbol: "BACKEND_PUBLIC_API_OPERATIONS",
  },
  {
    path: SOURCES.backend,
    name: "backendPublicSsrRouteManifest",
    rustSymbol: "BACKEND_PUBLIC_SSR_ROUTE_MANIFEST",
  },
  {
    path: SOURCES.backend,
    name: "backendRuntimeSemantics",
    rustSymbol: "BACKEND_RUNTIME_SEMANTICS",
  },
  {
    path: SOURCES.ssrRoutes,
    name: "PUBLIC_SSR_ROUTE_MANIFEST",
    rustSymbol: "BACKEND_PUBLIC_SSR_ROUTE_MANIFEST",
  },
]);

// report one stable fail-closed generation error
export class BackendOperationValuesGenerationError extends Error {
  // retain a stable error identity for callers and mutation tests
  constructor(message) {
    super(message);
    this.name = "BackendOperationValuesGenerationError";
  }
}

// hash exact canonical source bytes
function sha256(value) {
  return crypto.createHash("sha256").update(value).digest("hex");
}

// reject source shapes that cannot be represented exactly
function requireShape(condition, sourceId, detail) {
  // fail closed on every unsupported authority shape
  if (!condition) {
    throw new BackendOperationValuesGenerationError(`${sourceId}: ${detail}`);
  }
}

// recognize only explicitly exported declarations
function exported(statement) {
  return (
    statement.modifiers?.some(
      (modifier) => modifier.kind === ts.SyntaxKind.ExportKeyword
    ) ?? false
  );
}

// remove only compile-time wrappers that preserve a value
function unwrapExpression(node) {
  let current = node;
  // discard only type-level expression wrappers
  while (
    ts.isAsExpression(current) ||
    ts.isSatisfiesExpression(current) ||
    ts.isParenthesizedExpression(current) ||
    ts.isTypeAssertionExpression(current)
  ) {
    current = current.expression;
  }
  return current;
}

// build one compiler authority with exact injectable source bytes
function compilerAuthority(root, sourceTexts) {
  const resolved = new Map(
    Object.entries(SOURCES).map(([key, relative]) => [
      key,
      path.join(root, relative),
    ])
  );
  const options = {
    module: ts.ModuleKind.ESNext,
    moduleResolution: ts.ModuleResolutionKind.Bundler,
    noEmit: true,
    skipLibCheck: true,
    strict: true,
    target: ts.ScriptTarget.ES2022,
  };
  const host = ts.createCompilerHost(options, true);
  const defaultReadFile = host.readFile.bind(host);
  // substitute only the three reviewed source authorities
  host.readFile = (filename) => {
    const entry = [...resolved].find(
      ([, candidate]) => path.resolve(filename) === path.resolve(candidate)
    );
    return entry ? sourceTexts[entry[0]] : defaultReadFile(filename);
  };
  const program = ts.createProgram({
    host,
    options,
    rootNames: [...resolved.values()],
  });
  const sourceFiles = new Map();
  // require every exact compiler root
  for (const [key, filename] of resolved) {
    const source = program.getSourceFile(filename);
    requireShape(source, SOURCES[key], "compiler did not load source");
    sourceFiles.set(key, source);
  }
  const ownedFiles = new Set(
    [...resolved.values()].map((filename) => path.resolve(filename))
  );
  const diagnostics = ts
    .getPreEmitDiagnostics(program)
    .filter(
      (diagnostic) =>
        diagnostic.file &&
        ownedFiles.has(path.resolve(diagnostic.file.fileName))
    );
  requireShape(
    diagnostics.length === 0,
    "backend-operation-values",
    diagnostics
      .map((diagnostic) =>
        ts.flattenDiagnosticMessageText(diagnostic.messageText, "\n")
      )
      .join("; ")
  );
  return { checker: program.getTypeChecker(), sourceFiles };
}

// obtain one unique initialized exported const
function valueDeclaration(source, name, sourceId) {
  const matches = [];
  // inspect only top-level exported const statements
  for (const statement of source.statements) {
    // skip every non-exported or non-variable statement
    if (!exported(statement) || !ts.isVariableStatement(statement)) {
      continue;
    }
    requireShape(
      (statement.declarationList.flags & ts.NodeFlags.Const) !== 0,
      sourceId,
      "expected const authority"
    );
    // inspect each declaration in the exported statement
    for (const declaration of statement.declarationList.declarations) {
      // retain only the requested direct identifier
      if (ts.isIdentifier(declaration.name) && declaration.name.text === name) {
        matches.push(declaration);
      }
    }
  }
  requireShape(
    matches.length === 1 && matches[0].initializer,
    sourceId,
    "expected exactly one initialized exported const"
  );
  return matches[0];
}

// read one stable static object key
function propertyName(node, sourceId) {
  requireShape(
    ts.isIdentifier(node) ||
      ts.isStringLiteral(node) ||
      ts.isNumericLiteral(node),
    sourceId,
    "computed property names are unsupported"
  );
  return node.text;
}

// evaluate the deliberately closed literal subset without executing source
function literalValue(node, sourceId) {
  const value = unwrapExpression(node);
  // preserve exact string literals
  if (ts.isStringLiteral(value) || ts.isNoSubstitutionTemplateLiteral(value)) {
    return value.text;
  }
  // preserve finite numeric literals
  if (ts.isNumericLiteral(value)) {
    const number = Number(value.text);
    requireShape(Number.isFinite(number), sourceId, "non-finite number");
    return number;
  }
  // preserve primitive keyword literals
  if (value.kind === ts.SyntaxKind.TrueKeyword) return true;
  if (value.kind === ts.SyntaxKind.FalseKeyword) return false;
  if (value.kind === ts.SyntaxKind.NullKeyword) return null;
  // recursively evaluate closed arrays
  if (ts.isArrayLiteralExpression(value)) {
    return value.elements.map((element, index) => {
      requireShape(
        !ts.isSpreadElement(element) && !ts.isOmittedExpression(element),
        `${sourceId}[${index}]`,
        "spreads and holes are unsupported"
      );
      return literalValue(element, `${sourceId}[${index}]`);
    });
  }
  // recursively evaluate plain objects
  if (ts.isObjectLiteralExpression(value)) {
    const output = {};
    // reject spreads, shorthand properties, accessors, and methods
    for (const property of value.properties) {
      requireShape(
        ts.isPropertyAssignment(property),
        sourceId,
        `${ts.SyntaxKind[property.kind]} is unsupported`
      );
      const key = propertyName(property.name, sourceId);
      requireShape(
        !Object.hasOwn(output, key),
        sourceId,
        `duplicate property ${key}`
      );
      output[key] = literalValue(property.initializer, `${sourceId}.${key}`);
    }
    return output;
  }
  throw new BackendOperationValuesGenerationError(
    `${sourceId}: unsupported ${ts.SyntaxKind[value.kind]}`
  );
}

// compile and run one pure no-import TypeScript authority in a restricted VM
function evaluatePureModule(sourceText, filename) {
  const source = ts.createSourceFile(
    filename,
    sourceText,
    ts.ScriptTarget.ES2022,
    true,
    ts.ScriptKind.TS
  );
  // prohibit runtime imports before any source execution
  for (const statement of source.statements) {
    // type-only imports disappear during compilation and are safe
    if (ts.isImportDeclaration(statement)) {
      requireShape(
        statement.importClause?.isTypeOnly === true,
        filename,
        "runtime imports are unsupported"
      );
    }
  }
  const compiled = ts.transpileModule(sourceText, {
    compilerOptions: {
      module: ts.ModuleKind.CommonJS,
      target: ts.ScriptTarget.ES2022,
    },
    fileName: filename,
    reportDiagnostics: true,
  });
  const diagnostics = compiled.diagnostics ?? [];
  requireShape(
    diagnostics.length === 0,
    filename,
    diagnostics
      .map((diagnostic) =>
        ts.flattenDiagnosticMessageText(diagnostic.messageText, "\n")
      )
      .join("; ")
  );
  const module = { exports: {} };
  const context = vm.createContext({ exports: module.exports, module });
  try {
    vm.runInContext(compiled.outputText, context, {
      filename,
      timeout: 1_000,
    });
  } catch (error) {
    throw new BackendOperationValuesGenerationError(
      `${filename}: compiled authority failed: ${error.message}`
    );
  }
  return module.exports;
}

// require one exact object key set
function expectKeys(value, expected, sourceId) {
  requireShape(
    value !== null && typeof value === "object" && !Array.isArray(value),
    sourceId,
    "expected object"
  );
  const actual = Object.keys(value).sort();
  const wanted = [...expected].sort();
  requireShape(
    actual.join("\0") === wanted.join("\0"),
    sourceId,
    `expected fields ${wanted.join(", ")}; received ${actual.join(", ")}`
  );
}

// require one exact required-plus-optional object shape
function expectOptionalKeys(value, required, optional, sourceId) {
  requireShape(
    value !== null && typeof value === "object" && !Array.isArray(value),
    sourceId,
    "expected object"
  );
  const keys = Object.keys(value);
  const allowed = new Set([...required, ...optional]);
  requireShape(
    required.every((key) => Object.hasOwn(value, key)) &&
      keys.every((key) => allowed.has(key)),
    sourceId,
    "required or optional fields drifted"
  );
}

// require one primitive string
function expectString(value, sourceId) {
  requireShape(typeof value === "string", sourceId, "expected string");
  return value;
}

// require one finite unsigned integer
function expectUnsigned(value, sourceId) {
  requireShape(
    Number.isSafeInteger(value) && value >= 0 && value <= 0xffff_ffff,
    sourceId,
    "expected unsigned 32-bit integer"
  );
  return value;
}

// require one primitive boolean
function expectBoolean(value, sourceId) {
  requireShape(typeof value === "boolean", sourceId, "expected boolean");
  return value;
}

// require one exact string array
function expectStringArray(value, sourceId) {
  requireShape(Array.isArray(value), sourceId, "expected array");
  // reject non-string array members
  for (const [index, item] of value.entries()) {
    expectString(item, `${sourceId}[${index}]`);
  }
  return value;
}

// validate the two imported authorities remain direct aliases
function validateAuthorityAliases(authority) {
  const backend = authority.sourceFiles.get("backend");
  const expected = [
    [
      "backendPublicApiOperations",
      "publicApiOperations",
      "./publicApiOperations",
      "publicApi",
    ],
    [
      "backendPublicSsrRouteManifest",
      "PUBLIC_SSR_ROUTE_MANIFEST",
      "../lib/ssrRoutes",
      "ssrRoutes",
    ],
  ];
  const imports = new Map();
  // collect only named imports from the backend authority
  for (const statement of backend.statements) {
    // ignore non-import statements
    if (!ts.isImportDeclaration(statement)) continue;
    const bindings = statement.importClause?.namedBindings;
    requireShape(
      !bindings || ts.isNamedImports(bindings),
      SOURCES.backend,
      "namespace imports are unsupported"
    );
    // collect each named import with its source module
    for (const element of bindings?.elements ?? []) {
      imports.set(element.name.text, {
        imported: element.propertyName?.text ?? element.name.text,
        module: statement.moduleSpecifier.text,
      });
    }
  }
  // prove both backend exports preserve imported identity exactly
  for (const [exportName, importedName, moduleName, sourceKey] of expected) {
    const declaration = valueDeclaration(
      backend,
      exportName,
      `${SOURCES.backend}#${exportName}`
    );
    const initializer = unwrapExpression(declaration.initializer);
    requireShape(
      ts.isIdentifier(initializer) && initializer.text === importedName,
      `${SOURCES.backend}#${exportName}`,
      `must directly alias ${importedName}`
    );
    const imported = imports.get(importedName);
    requireShape(
      imported?.imported === importedName && imported.module === moduleName,
      `${SOURCES.backend}#${exportName}`,
      "authority import drifted"
    );
    const symbol = authority.checker.getSymbolAtLocation(initializer);
    const target =
      symbol && (symbol.flags & ts.SymbolFlags.Alias) !== 0
        ? authority.checker.getAliasedSymbol(symbol)
        : symbol;
    const targetSource = authority.sourceFiles.get(sourceKey);
    requireShape(
      target?.declarations?.some(
        (candidate) => candidate.getSourceFile() === targetSource
      ),
      `${SOURCES.backend}#${exportName}`,
      "compiler alias does not resolve to the reviewed source"
    );
  }
}

// validate and extract the four literal backend authorities
function backendLiteralValues(authority) {
  const source = authority.sourceFiles.get("backend");
  const names = [
    "backendBootJobSelectors",
    "backendOperationsDiscovery",
    "backendP1Compatibility",
    "backendRuntimeSemantics",
  ];
  const values = new Map();
  // extract only the four reviewed literal roots
  for (const name of names) {
    const declaration = valueDeclaration(
      source,
      name,
      `${SOURCES.backend}#${name}`
    );
    values.set(
      name,
      literalValue(declaration.initializer, `${SOURCES.backend}#${name}`)
    );
  }
  return values;
}

// validate the closed boot-selector object
function validateBootSelectors(value) {
  const sourceId = `${SOURCES.backend}#backendBootJobSelectors`;
  expectKeys(value, ["configuration", "entrypoint"], sourceId);
  expectKeys(
    value.configuration,
    ["google-monitoring-all-three-truthy", "none"],
    `${sourceId}.configuration`
  );
  expectKeys(
    value.entrypoint,
    ["all-web-entrypoints", "production-entrypoint"],
    `${sourceId}.entrypoint`
  );
  expectStringArray(value.configuration.none, `${sourceId}.configuration.none`);
  expectStringArray(
    value.configuration["google-monitoring-all-three-truthy"],
    `${sourceId}.configuration.google-monitoring-all-three-truthy`
  );
  expectStringArray(
    value.entrypoint["all-web-entrypoints"],
    `${sourceId}.entrypoint.all-web-entrypoints`
  );
  expectStringArray(
    value.entrypoint["production-entrypoint"],
    `${sourceId}.entrypoint.production-entrypoint`
  );
}

// validate the typed runtime-semantics object
function validateRuntimeSemantics(value) {
  const sourceId = `${SOURCES.backend}#backendRuntimeSemantics`;
  expectKeys(
    value,
    ["effectScopes", "lifecycle", "notificationBoundary"],
    sourceId
  );
  expectKeys(
    value.effectScopes,
    ["domainOperations", "sharedMiddleware"],
    `${sourceId}.effectScopes`
  );
  expectString(
    value.effectScopes.domainOperations,
    `${sourceId}.effectScopes.domainOperations`
  );
  requireShape(
    Array.isArray(value.effectScopes.sharedMiddleware),
    `${sourceId}.effectScopes.sharedMiddleware`,
    "expected array"
  );
  // validate each shared middleware description
  for (const [index, row] of value.effectScopes.sharedMiddleware.entries()) {
    const rowId = `${sourceId}.effectScopes.sharedMiddleware[${index}]`;
    expectKeys(row, ["effectIds", "id", "source"], rowId);
    expectStringArray(row.effectIds, `${rowId}.effectIds`);
    expectString(row.id, `${rowId}.id`);
    expectString(row.source, `${rowId}.source`);
  }
  expectKeys(
    value.lifecycle,
    ["backgroundRegistry", "drainTimeoutMs", "honestGap", "shutdownOrder"],
    `${sourceId}.lifecycle`
  );
  expectString(
    value.lifecycle.backgroundRegistry,
    `${sourceId}.lifecycle.backgroundRegistry`
  );
  expectUnsigned(
    value.lifecycle.drainTimeoutMs,
    `${sourceId}.lifecycle.drainTimeoutMs`
  );
  expectString(value.lifecycle.honestGap, `${sourceId}.lifecycle.honestGap`);
  expectString(
    value.lifecycle.shutdownOrder,
    `${sourceId}.lifecycle.shutdownOrder`
  );
  expectKeys(
    value.notificationBoundary,
    [
      "acceptanceMeaning",
      "finalPolicy",
      "permanentTokenHandling",
      "queue",
      "retry",
    ],
    `${sourceId}.notificationBoundary`
  );
  // validate every notification boundary statement as text
  for (const [name, text] of Object.entries(value.notificationBoundary)) {
    expectString(text, `${sourceId}.notificationBoundary.${name}`);
  }
}

// validate the typed P1 compatibility receipt
function validateP1Compatibility(value) {
  const sourceId = `${SOURCES.backend}#backendP1Compatibility`;
  expectKeys(
    value,
    [
      "baselineFormatVersion",
      "baselineManifestVersion",
      "differences",
      "projection",
    ],
    sourceId
  );
  expectString(
    value.baselineFormatVersion,
    `${sourceId}.baselineFormatVersion`
  );
  expectString(
    value.baselineManifestVersion,
    `${sourceId}.baselineManifestVersion`
  );
  expectStringArray(value.differences, `${sourceId}.differences`);
  expectKeys(
    value.projection,
    [
      "adminRegistryRows",
      "routeCallRows",
      "scenarioMappingRows",
      "scheduleDeclarationRows",
      "sourceHashRows",
      "totalSemanticRows",
    ],
    `${sourceId}.projection`
  );
  // validate every projection count as an unsigned integer
  for (const [name, count] of Object.entries(value.projection)) {
    expectUnsigned(count, `${sourceId}.projection.${name}`);
  }
}

// validate one discovery authority receipt
function validateCountAuthority(value, sourceId) {
  expectKeys(value, ["count", "source", "sourceSha256"], sourceId);
  expectUnsigned(value.count, `${sourceId}.count`);
  expectString(value.source, `${sourceId}.source`);
  expectString(value.sourceSha256, `${sourceId}.sourceSha256`);
}

// validate the typed discovery evidence tree
function validateDiscovery(value) {
  const sourceId = `${SOURCES.backend}#backendOperationsDiscovery`;
  expectKeys(
    value,
    [
      "effectPolicyReceipt",
      "operationCoverageReceipt",
      "nodeCaseReviewReceipt",
      "publicApiAuthority",
      "sourceDiscovery",
      "ssrAuthority",
    ],
    sourceId
  );
  expectKeys(
    value.effectPolicyReceipt,
    ["effectCount", "exclusionCount", "sha256", "source"],
    `${sourceId}.effectPolicyReceipt`
  );
  expectUnsigned(
    value.effectPolicyReceipt.effectCount,
    `${sourceId}.effectPolicyReceipt.effectCount`
  );
  expectUnsigned(
    value.effectPolicyReceipt.exclusionCount,
    `${sourceId}.effectPolicyReceipt.exclusionCount`
  );
  expectString(
    value.effectPolicyReceipt.sha256,
    `${sourceId}.effectPolicyReceipt.sha256`
  );
  expectString(
    value.effectPolicyReceipt.source,
    `${sourceId}.effectPolicyReceipt.source`
  );
  expectKeys(
    value.operationCoverageReceipt,
    ["count", "sha256", "source"],
    `${sourceId}.operationCoverageReceipt`
  );
  expectUnsigned(
    value.operationCoverageReceipt.count,
    `${sourceId}.operationCoverageReceipt.count`
  );
  expectString(
    value.operationCoverageReceipt.sha256,
    `${sourceId}.operationCoverageReceipt.sha256`
  );
  expectString(
    value.operationCoverageReceipt.source,
    `${sourceId}.operationCoverageReceipt.source`
  );
  expectKeys(
    value.nodeCaseReviewReceipt,
    ["operationCount", "operationProjectionSha256", "referenceCount", "status"],
    `${sourceId}.nodeCaseReviewReceipt`
  );
  expectUnsigned(
    value.nodeCaseReviewReceipt.operationCount,
    `${sourceId}.nodeCaseReviewReceipt.operationCount`
  );
  expectString(
    value.nodeCaseReviewReceipt.operationProjectionSha256,
    `${sourceId}.nodeCaseReviewReceipt.operationProjectionSha256`
  );
  expectUnsigned(
    value.nodeCaseReviewReceipt.referenceCount,
    `${sourceId}.nodeCaseReviewReceipt.referenceCount`
  );
  expectString(
    value.nodeCaseReviewReceipt.status,
    `${sourceId}.nodeCaseReviewReceipt.status`
  );
  validateCountAuthority(
    value.publicApiAuthority,
    `${sourceId}.publicApiAuthority`
  );
  validateCountAuthority(value.ssrAuthority, `${sourceId}.ssrAuthority`);
  expectKeys(
    value.sourceDiscovery,
    [
      "asyncInitiators",
      "compositionSources",
      "expressRegistrations",
      "routeBearingSources",
      "schedulerSource",
    ],
    `${sourceId}.sourceDiscovery`
  );
  requireShape(
    Array.isArray(value.sourceDiscovery.asyncInitiators),
    `${sourceId}.sourceDiscovery.asyncInitiators`,
    "expected array"
  );
  // validate every asynchronous initiator
  for (const [index, row] of value.sourceDiscovery.asyncInitiators.entries()) {
    const rowId = `${sourceId}.sourceDiscovery.asyncInitiators[${index}]`;
    expectKeys(row, ["callee", "functionName", "line", "source"], rowId);
    expectString(row.callee, `${rowId}.callee`);
    expectString(row.functionName, `${rowId}.functionName`);
    expectUnsigned(row.line, `${rowId}.line`);
    expectString(row.source, `${rowId}.source`);
  }
  requireShape(
    Array.isArray(value.sourceDiscovery.compositionSources),
    `${sourceId}.sourceDiscovery.compositionSources`,
    "expected array"
  );
  // validate every composition source hash
  for (const [
    index,
    row,
  ] of value.sourceDiscovery.compositionSources.entries()) {
    const rowId = `${sourceId}.sourceDiscovery.compositionSources[${index}]`;
    expectKeys(row, ["path", "sha256"], rowId);
    expectString(row.path, `${rowId}.path`);
    expectString(row.sha256, `${rowId}.sha256`);
  }
  requireShape(
    Array.isArray(value.sourceDiscovery.expressRegistrations),
    `${sourceId}.sourceDiscovery.expressRegistrations`,
    "expected array"
  );
  // validate every Express registration fact
  for (const [
    index,
    row,
  ] of value.sourceDiscovery.expressRegistrations.entries()) {
    const rowId = `${sourceId}.sourceDiscovery.expressRegistrations[${index}]`;
    expectKeys(
      row,
      [
        "chained",
        "environment",
        "functionName",
        "handlerExpressionsSha256",
        "line",
        "method",
        "paths",
        "receiver",
        "receiverKind",
        "source",
      ],
      rowId
    );
    expectBoolean(row.chained, `${rowId}.chained`);
    expectString(row.environment, `${rowId}.environment`);
    expectString(row.functionName, `${rowId}.functionName`);
    expectString(
      row.handlerExpressionsSha256,
      `${rowId}.handlerExpressionsSha256`
    );
    expectUnsigned(row.line, `${rowId}.line`);
    expectString(row.method, `${rowId}.method`);
    requireShape(Array.isArray(row.paths), `${rowId}.paths`, "expected array");
    // retain absent Express path arguments as explicit null entries
    for (const [pathIndex, routePath] of row.paths.entries()) {
      requireShape(
        routePath === null || typeof routePath === "string",
        `${rowId}.paths[${pathIndex}]`,
        "expected string or null"
      );
    }
    expectString(row.receiver, `${rowId}.receiver`);
    expectString(row.receiverKind, `${rowId}.receiverKind`);
    expectString(row.source, `${rowId}.source`);
  }
  expectStringArray(
    value.sourceDiscovery.routeBearingSources,
    `${sourceId}.sourceDiscovery.routeBearingSources`
  );
  expectString(
    value.sourceDiscovery.schedulerSource,
    `${sourceId}.sourceDiscovery.schedulerSource`
  );
}

// validate exact public API operation rows and optional fields
function validatePublicApiOperations(value) {
  const sourceId = `${SOURCES.backend}#backendPublicApiOperations`;
  requireShape(Array.isArray(value), sourceId, "expected array");
  const required = [
    "advertiseInLlms",
    "auth",
    "cache",
    "documentInDataSources",
    "freshness",
    "includeInOpenApi",
    "method",
    "operationId",
    "path",
    "rate",
    "responseClass",
    "summary",
  ];
  const optional = ["featureGate", "requestExample"];
  const identities = new Set();
  // validate every compiler-derived public operation
  for (const [index, row] of value.entries()) {
    const rowId = `${sourceId}[${index}]`;
    expectOptionalKeys(row, required, optional, rowId);
    expectBoolean(row.advertiseInLlms, `${rowId}.advertiseInLlms`);
    expectBoolean(row.documentInDataSources, `${rowId}.documentInDataSources`);
    expectBoolean(row.includeInOpenApi, `${rowId}.includeInOpenApi`);
    // validate every required textual operation field
    for (const name of [
      "auth",
      "cache",
      "freshness",
      "method",
      "operationId",
      "path",
      "rate",
      "responseClass",
      "summary",
    ]) {
      expectString(row[name], `${rowId}.${name}`);
    }
    // validate the optional feature gate when present
    if (row.featureGate !== undefined) {
      expectString(row.featureGate, `${rowId}.featureGate`);
    }
    // validate request examples as actual structured JSON values
    if (row.requestExample !== undefined) {
      validateJsonValue(row.requestExample, `${rowId}.requestExample`, true);
    }
    const identity = `${row.method} ${row.path}`;
    requireShape(
      !identities.has(identity),
      rowId,
      `duplicate method/path identity ${identity}`
    );
    identities.add(identity);
  }
  return value;
}

// validate one structured JSON value used by a typed request example
function validateJsonValue(value, sourceId, requireObject = false) {
  // enforce the source interface's object root
  if (requireObject) {
    requireShape(
      value !== null && typeof value === "object" && !Array.isArray(value),
      sourceId,
      "expected JSON object"
    );
  }
  // primitive JSON values need no recursion
  if (
    value === null ||
    typeof value === "string" ||
    typeof value === "boolean"
  ) {
    return;
  }
  // retain only finite JSON numbers
  if (typeof value === "number") {
    requireShape(Number.isFinite(value), sourceId, "non-finite JSON number");
    return;
  }
  // validate every array member recursively
  if (Array.isArray(value)) {
    for (const [index, item] of value.entries()) {
      validateJsonValue(item, `${sourceId}[${index}]`);
    }
    return;
  }
  requireShape(
    value !== null && typeof value === "object",
    sourceId,
    "unsupported JSON value"
  );
  // validate every object field recursively
  for (const [name, item] of Object.entries(value)) {
    validateJsonValue(item, `${sourceId}.${name}`);
  }
}

// validate exact SSR manifest rows and nonuniform optional fields
function validateSsrManifest(value) {
  const sourceId = `${SOURCES.backend}#backendPublicSsrRouteManifest`;
  requireShape(Array.isArray(value), sourceId, "expected array");
  const required = [
    "allowedQuery",
    "boundaryLabel",
    "id",
    "indexabilityPolicy",
    "kind",
    "loader",
    "path",
    "placeholder",
    "refresh",
    "requiredSources",
  ];
  const optional = ["browserMount", "redirectTo", "view"];
  const ids = new Set();
  // validate every compiled public SSR route definition
  for (const [index, row] of value.entries()) {
    const rowId = `${sourceId}[${index}]`;
    expectOptionalKeys(row, required, optional, rowId);
    expectStringArray(row.allowedQuery, `${rowId}.allowedQuery`);
    expectStringArray(row.requiredSources, `${rowId}.requiredSources`);
    // validate every required textual route field
    for (const name of [
      "boundaryLabel",
      "id",
      "indexabilityPolicy",
      "kind",
      "loader",
      "path",
      "placeholder",
      "refresh",
    ]) {
      expectString(row[name], `${rowId}.${name}`);
    }
    // retain all optional route fields distinctly
    if (row.browserMount !== undefined) {
      expectBoolean(row.browserMount, `${rowId}.browserMount`);
    }
    if (row.redirectTo !== undefined) {
      expectString(row.redirectTo, `${rowId}.redirectTo`);
    }
    if (row.view !== undefined) {
      expectString(row.view, `${rowId}.view`);
    }
    requireShape(!ids.has(row.id), rowId, `duplicate route id ${row.id}`);
    ids.add(row.id);
  }
  return value;
}

// encode one Rust string literal without losing Unicode
function rustString(value, sourceId) {
  expectString(value, sourceId);
  return JSON.stringify(value).replace(
    /\\u([0-9a-fA-F]{4})/gu,
    (_match, digits) => `\\u{${digits}}`
  );
}

// convert one source literal into a stable Rust variant
function rustVariant(value, sourceId) {
  expectString(value, sourceId);
  const words = value
    .replace(/([a-z0-9])([A-Z])/gu, "$1 $2")
    .split(/[^A-Za-z0-9]+/gu)
    .filter(Boolean);
  const variant = words
    .map((word) => word[0].toUpperCase() + word.slice(1).toLowerCase())
    .join("");
  requireShape(
    /^[A-Z][A-Za-z0-9]*$/u.test(variant),
    sourceId,
    `unsupported Rust variant for ${JSON.stringify(value)}`
  );
  return variant;
}

// render one static string slice
function renderStringSlice(values, sourceId) {
  return `&[${values
    .map((value, index) => rustString(value, `${sourceId}[${index}]`))
    .join(", ")}]`;
}

// render one optional static string
function renderOptionalString(value, sourceId) {
  return value === undefined ? "None" : `Some(${rustString(value, sourceId)})`;
}

// render one optional primitive boolean
function renderOptionalBoolean(value) {
  return value === undefined ? "None" : `Some(${value})`;
}

// render one source literal as a generated enum value
function renderEnumValue(typeName, value, sourceId) {
  return `${typeName}::${rustVariant(value, sourceId)}`;
}

// format generated Rust through the repository toolchain
function formatRust(source) {
  const result = spawnSync(
    "rustfmt",
    ["--edition", "2021", "--emit", "stdout"],
    { encoding: "utf8", input: source }
  );
  requireShape(
    result.status === 0,
    OUTPUT,
    `rustfmt rejected generated source: ${result.stderr.trim()}`
  );
  return result.stdout;
}

// render all six exact backend value bindings as typed Rust data
function renderContract(sourceTexts, values) {
  const boot = values.backendBootJobSelectors;
  const runtime = values.backendRuntimeSemantics;
  const p1 = values.backendP1Compatibility;
  const discovery = values.backendOperationsDiscovery;
  const api = values.backendPublicApiOperations;
  const routes = values.backendPublicSsrRouteManifest;
  const routeRows = routes.flatMap((row, index) => {
    const sourceId = `${SOURCES.backend}#backendPublicSsrRouteManifest[${index}]`;
    return [
      "    BackendPublicSsrRouteDefinition {",
      `        allowed_query: &[${row.allowedQuery.map((value) => renderEnumValue("PublicSsrQueryName", value, sourceId)).join(", ")}],`,
      `        boundary_label: ${rustString(row.boundaryLabel, sourceId)},`,
      `        browser_mount: ${renderOptionalBoolean(row.browserMount)},`,
      `        id: ${renderEnumValue("PublicSsrRouteId", row.id, sourceId)},`,
      `        indexability_policy: ${renderEnumValue("PublicSsrIndexabilityPolicy", row.indexabilityPolicy, sourceId)},`,
      `        kind: ${renderEnumValue("PublicSsrRouteKind", row.kind, sourceId)},`,
      `        loader: ${renderEnumValue("PublicSsrLoader", row.loader, sourceId)},`,
      `        path: ${rustString(row.path, sourceId)},`,
      `        placeholder: ${renderEnumValue("PublicSsrPlaceholder", row.placeholder, sourceId)},`,
      `        redirect_to: ${renderOptionalString(row.redirectTo, sourceId)},`,
      `        refresh: ${renderEnumValue("PublicSsrRefresh", row.refresh, sourceId)},`,
      `        required_sources: &[${row.requiredSources.map((value) => renderEnumValue("PublicSsrSourceKey", value, sourceId)).join(", ")}],`,
      `        view: ${row.view === undefined ? "None" : `Some(${renderEnumValue("PublicSsrView", row.view, sourceId)})`},`,
      "    },",
    ];
  });
  const asyncRows = discovery.sourceDiscovery.asyncInitiators.flatMap((row) => [
    "            BackendDiscoveryAsyncInitiator {",
    `                callee: ${rustString(row.callee, "asyncInitiator.callee")},`,
    `                function_name: ${rustString(row.functionName, "asyncInitiator.functionName")},`,
    `                line: ${row.line},`,
    `                source: ${rustString(row.source, "asyncInitiator.source")},`,
    "            },",
  ]);
  const compositionRows = discovery.sourceDiscovery.compositionSources.flatMap(
    (row) => [
      "            BackendDiscoveryCompositionSource {",
      `                path: ${rustString(row.path, "compositionSource.path")},`,
      `                sha256: ${rustString(row.sha256, "compositionSource.sha256")},`,
      "            },",
    ]
  );
  const expressRows = discovery.sourceDiscovery.expressRegistrations.flatMap(
    (row) => [
      "            BackendDiscoveryExpressRegistration {",
      `                chained: ${row.chained},`,
      `                environment: ${rustString(row.environment, "expressRegistration.environment")},`,
      `                function_name: ${rustString(row.functionName, "expressRegistration.functionName")},`,
      `                handler_expressions_sha256: ${rustString(row.handlerExpressionsSha256, "expressRegistration.handlerExpressionsSha256")},`,
      `                line: ${row.line},`,
      `                method: ${rustString(row.method, "expressRegistration.method")},`,
      `                paths: &[${row.paths.map((routePath) => (routePath === null ? "None" : `Some(${rustString(routePath, "expressRegistration.paths")})`)).join(", ")}],`,
      `                receiver: ${rustString(row.receiver, "expressRegistration.receiver")},`,
      `                receiver_kind: ${rustString(row.receiverKind, "expressRegistration.receiverKind")},`,
      `                source: ${rustString(row.source, "expressRegistration.source")},`,
      "            },",
    ]
  );
  const middlewareRows = runtime.effectScopes.sharedMiddleware.flatMap(
    (row) => [
      "            BackendRuntimeSharedMiddleware {",
      `                effect_ids: ${renderStringSlice(row.effectIds, "sharedMiddleware.effectIds")},`,
      `                id: ${rustString(row.id, "sharedMiddleware.id")},`,
      `                source: ${rustString(row.source, "sharedMiddleware.source")},`,
      "            },",
    ]
  );
  const lines = [
    "// @generated by rust/tools/generate-backend-operation-values-contract.mjs; do not edit.",
    "",
    "use super::generated_public_api_operations::{PublicApiOperation, PUBLIC_API_OPERATIONS};",
    "use super::generated_ssr_routing::{",
    "    PublicSsrIndexabilityPolicy, PublicSsrLoader, PublicSsrPlaceholder, PublicSsrQueryName,",
    "    PublicSsrRefresh, PublicSsrRouteId, PublicSsrRouteKind, PublicSsrSourceKey, PublicSsrView,",
    "};",
    "",
    `pub const BACKEND_OPERATION_VALUES_SOURCE_SHA256: &str = ${rustString(sha256(sourceTexts.backend), SOURCES.backend)};`,
    `pub const BACKEND_OPERATION_VALUES_PUBLIC_API_SOURCE_SHA256: &str = ${rustString(sha256(sourceTexts.publicApi), SOURCES.publicApi)};`,
    `pub const BACKEND_OPERATION_VALUES_SSR_ROUTES_SOURCE_SHA256: &str = ${rustString(sha256(sourceTexts.ssrRoutes), SOURCES.ssrRoutes)};`,
    "",
    "#[derive(Clone, Copy, Debug, Eq, PartialEq)]",
    "pub struct BackendBootJobConfigurationSelectors {",
    "    pub none: &'static [&'static str],",
    "    pub google_monitoring_all_three_truthy: &'static [&'static str],",
    "}",
    "",
    "#[derive(Clone, Copy, Debug, Eq, PartialEq)]",
    "pub struct BackendBootJobEntrypointSelectors {",
    "    pub all_web_entrypoints: &'static [&'static str],",
    "    pub production_entrypoint: &'static [&'static str],",
    "}",
    "",
    "#[derive(Clone, Copy, Debug, Eq, PartialEq)]",
    "pub struct BackendBootJobSelectors {",
    "    pub configuration: BackendBootJobConfigurationSelectors,",
    "    pub entrypoint: BackendBootJobEntrypointSelectors,",
    "}",
    "",
    "#[derive(Clone, Copy, Debug, Eq, PartialEq)]",
    "pub struct BackendRuntimeSharedMiddleware {",
    "    pub effect_ids: &'static [&'static str],",
    "    pub id: &'static str,",
    "    pub source: &'static str,",
    "}",
    "",
    "#[derive(Clone, Copy, Debug, Eq, PartialEq)]",
    "pub struct BackendRuntimeEffectScopes {",
    "    pub domain_operations: &'static str,",
    "    pub shared_middleware: &'static [BackendRuntimeSharedMiddleware],",
    "}",
    "",
    "#[derive(Clone, Copy, Debug, Eq, PartialEq)]",
    "pub struct BackendRuntimeLifecycle {",
    "    pub background_registry: &'static str,",
    "    pub drain_timeout_ms: u32,",
    "    pub honest_gap: &'static str,",
    "    pub shutdown_order: &'static str,",
    "}",
    "",
    "#[derive(Clone, Copy, Debug, Eq, PartialEq)]",
    "pub struct BackendRuntimeNotificationBoundary {",
    "    pub acceptance_meaning: &'static str,",
    "    pub final_policy: &'static str,",
    "    pub permanent_token_handling: &'static str,",
    "    pub queue: &'static str,",
    "    pub retry: &'static str,",
    "}",
    "",
    "#[derive(Clone, Copy, Debug, Eq, PartialEq)]",
    "pub struct BackendRuntimeSemantics {",
    "    pub effect_scopes: BackendRuntimeEffectScopes,",
    "    pub lifecycle: BackendRuntimeLifecycle,",
    "    pub notification_boundary: BackendRuntimeNotificationBoundary,",
    "}",
    "",
    "#[derive(Clone, Copy, Debug, Eq, PartialEq)]",
    "pub struct BackendP1Projection {",
    "    pub admin_registry_rows: u32,",
    "    pub route_call_rows: u32,",
    "    pub scenario_mapping_rows: u32,",
    "    pub schedule_declaration_rows: u32,",
    "    pub source_hash_rows: u32,",
    "    pub total_semantic_rows: u32,",
    "}",
    "",
    "#[derive(Clone, Copy, Debug, Eq, PartialEq)]",
    "pub struct BackendP1Compatibility {",
    "    pub baseline_format_version: &'static str,",
    "    pub baseline_manifest_version: &'static str,",
    "    pub differences: &'static [&'static str],",
    "    pub projection: BackendP1Projection,",
    "}",
    "",
    "#[derive(Clone, Copy, Debug, Eq, PartialEq)]",
    "pub struct BackendDiscoveryEffectPolicyReceipt {",
    "    pub effect_count: u32,",
    "    pub exclusion_count: u32,",
    "    pub sha256: &'static str,",
    "    pub source: &'static str,",
    "}",
    "",
    "#[derive(Clone, Copy, Debug, Eq, PartialEq)]",
    "pub struct BackendDiscoveryOperationCoverageReceipt {",
    "    pub count: u32,",
    "    pub sha256: &'static str,",
    "    pub source: &'static str,",
    "}",
    "",
    "#[derive(Clone, Copy, Debug, Eq, PartialEq)]",
    "pub struct BackendDiscoveryNodeCaseReviewReceipt {",
    "    pub operation_projection_sha256: &'static str,",
    "    pub operation_count: u32,",
    "    pub reference_count: u32,",
    "    pub status: &'static str,",
    "}",
    "",
    "#[derive(Clone, Copy, Debug, Eq, PartialEq)]",
    "pub struct BackendDiscoveryCountAuthority {",
    "    pub count: u32,",
    "    pub source: &'static str,",
    "    pub source_sha256: &'static str,",
    "}",
    "",
    "#[derive(Clone, Copy, Debug, Eq, PartialEq)]",
    "pub struct BackendDiscoveryAsyncInitiator {",
    "    pub callee: &'static str,",
    "    pub function_name: &'static str,",
    "    pub line: u32,",
    "    pub source: &'static str,",
    "}",
    "",
    "#[derive(Clone, Copy, Debug, Eq, PartialEq)]",
    "pub struct BackendDiscoveryCompositionSource {",
    "    pub path: &'static str,",
    "    pub sha256: &'static str,",
    "}",
    "",
    "#[derive(Clone, Copy, Debug, Eq, PartialEq)]",
    "pub struct BackendDiscoveryExpressRegistration {",
    "    pub chained: bool,",
    "    pub environment: &'static str,",
    "    pub function_name: &'static str,",
    "    pub handler_expressions_sha256: &'static str,",
    "    pub line: u32,",
    "    pub method: &'static str,",
    "    pub paths: &'static [Option<&'static str>],",
    "    pub receiver: &'static str,",
    "    pub receiver_kind: &'static str,",
    "    pub source: &'static str,",
    "}",
    "",
    "#[derive(Clone, Copy, Debug, Eq, PartialEq)]",
    "pub struct BackendDiscoverySourceDiscovery {",
    "    pub async_initiators: &'static [BackendDiscoveryAsyncInitiator],",
    "    pub composition_sources: &'static [BackendDiscoveryCompositionSource],",
    "    pub express_registrations: &'static [BackendDiscoveryExpressRegistration],",
    "    pub route_bearing_sources: &'static [&'static str],",
    "    pub scheduler_source: &'static str,",
    "}",
    "",
    "#[derive(Clone, Copy, Debug, Eq, PartialEq)]",
    "pub struct BackendOperationsDiscovery {",
    "    pub effect_policy_receipt: BackendDiscoveryEffectPolicyReceipt,",
    "    pub operation_coverage_receipt: BackendDiscoveryOperationCoverageReceipt,",
    "    pub node_case_review_receipt: BackendDiscoveryNodeCaseReviewReceipt,",
    "    pub public_api_authority: BackendDiscoveryCountAuthority,",
    "    pub source_discovery: BackendDiscoverySourceDiscovery,",
    "    pub ssr_authority: BackendDiscoveryCountAuthority,",
    "}",
    "",
    "#[derive(Clone, Copy, Debug, Eq, PartialEq)]",
    "pub struct BackendPublicSsrRouteDefinition {",
    "    pub allowed_query: &'static [PublicSsrQueryName],",
    "    pub boundary_label: &'static str,",
    "    pub browser_mount: Option<bool>,",
    "    pub id: PublicSsrRouteId,",
    "    pub indexability_policy: PublicSsrIndexabilityPolicy,",
    "    pub kind: PublicSsrRouteKind,",
    "    pub loader: PublicSsrLoader,",
    "    pub path: &'static str,",
    "    pub placeholder: PublicSsrPlaceholder,",
    "    pub redirect_to: Option<&'static str>,",
    "    pub refresh: PublicSsrRefresh,",
    "    pub required_sources: &'static [PublicSsrSourceKey],",
    "    pub view: Option<PublicSsrView>,",
    "}",
    "",
    `// Source binding: ${SOURCES.backend}#backendBootJobSelectors`,
    "pub const BACKEND_BOOT_JOB_SELECTORS: BackendBootJobSelectors = BackendBootJobSelectors {",
    "    configuration: BackendBootJobConfigurationSelectors {",
    `        none: ${renderStringSlice(boot.configuration.none, "boot.configuration.none")},`,
    `        google_monitoring_all_three_truthy: ${renderStringSlice(boot.configuration["google-monitoring-all-three-truthy"], "boot.configuration.google")},`,
    "    },",
    "    entrypoint: BackendBootJobEntrypointSelectors {",
    `        all_web_entrypoints: ${renderStringSlice(boot.entrypoint["all-web-entrypoints"], "boot.entrypoint.all")},`,
    `        production_entrypoint: ${renderStringSlice(boot.entrypoint["production-entrypoint"], "boot.entrypoint.production")},`,
    "    },",
    "};",
    "",
    `// Source binding: ${SOURCES.backend}#backendRuntimeSemantics`,
    "pub const BACKEND_RUNTIME_SEMANTICS: BackendRuntimeSemantics = BackendRuntimeSemantics {",
    "    effect_scopes: BackendRuntimeEffectScopes {",
    `        domain_operations: ${rustString(runtime.effectScopes.domainOperations, "runtime.effectScopes.domainOperations")},`,
    "        shared_middleware: &[",
    ...middlewareRows,
    "        ],",
    "    },",
    "    lifecycle: BackendRuntimeLifecycle {",
    `        background_registry: ${rustString(runtime.lifecycle.backgroundRegistry, "runtime.lifecycle.backgroundRegistry")},`,
    `        drain_timeout_ms: ${runtime.lifecycle.drainTimeoutMs},`,
    `        honest_gap: ${rustString(runtime.lifecycle.honestGap, "runtime.lifecycle.honestGap")},`,
    `        shutdown_order: ${rustString(runtime.lifecycle.shutdownOrder, "runtime.lifecycle.shutdownOrder")},`,
    "    },",
    "    notification_boundary: BackendRuntimeNotificationBoundary {",
    `        acceptance_meaning: ${rustString(runtime.notificationBoundary.acceptanceMeaning, "runtime.notification.acceptanceMeaning")},`,
    `        final_policy: ${rustString(runtime.notificationBoundary.finalPolicy, "runtime.notification.finalPolicy")},`,
    `        permanent_token_handling: ${rustString(runtime.notificationBoundary.permanentTokenHandling, "runtime.notification.permanentTokenHandling")},`,
    `        queue: ${rustString(runtime.notificationBoundary.queue, "runtime.notification.queue")},`,
    `        retry: ${rustString(runtime.notificationBoundary.retry, "runtime.notification.retry")},`,
    "    },",
    "};",
    "",
    `// Source binding: ${SOURCES.backend}#backendP1Compatibility`,
    "pub const BACKEND_P1_COMPATIBILITY: BackendP1Compatibility = BackendP1Compatibility {",
    `    baseline_format_version: ${rustString(p1.baselineFormatVersion, "p1.baselineFormatVersion")},`,
    `    baseline_manifest_version: ${rustString(p1.baselineManifestVersion, "p1.baselineManifestVersion")},`,
    `    differences: ${renderStringSlice(p1.differences, "p1.differences")},`,
    "    projection: BackendP1Projection {",
    `        admin_registry_rows: ${p1.projection.adminRegistryRows},`,
    `        route_call_rows: ${p1.projection.routeCallRows},`,
    `        scenario_mapping_rows: ${p1.projection.scenarioMappingRows},`,
    `        schedule_declaration_rows: ${p1.projection.scheduleDeclarationRows},`,
    `        source_hash_rows: ${p1.projection.sourceHashRows},`,
    `        total_semantic_rows: ${p1.projection.totalSemanticRows},`,
    "    },",
    "};",
    "",
    `// Source binding: ${SOURCES.backend}#backendOperationsDiscovery`,
    "pub const BACKEND_OPERATIONS_DISCOVERY: BackendOperationsDiscovery = BackendOperationsDiscovery {",
    "    effect_policy_receipt: BackendDiscoveryEffectPolicyReceipt {",
    `        effect_count: ${discovery.effectPolicyReceipt.effectCount},`,
    `        exclusion_count: ${discovery.effectPolicyReceipt.exclusionCount},`,
    `        sha256: ${rustString(discovery.effectPolicyReceipt.sha256, "discovery.effectPolicy.sha256")},`,
    `        source: ${rustString(discovery.effectPolicyReceipt.source, "discovery.effectPolicy.source")},`,
    "    },",
    "    operation_coverage_receipt: BackendDiscoveryOperationCoverageReceipt {",
    `        count: ${discovery.operationCoverageReceipt.count},`,
    `        sha256: ${rustString(discovery.operationCoverageReceipt.sha256, "discovery.operationCoverage.sha256")},`,
    `        source: ${rustString(discovery.operationCoverageReceipt.source, "discovery.operationCoverage.source")},`,
    "    },",
    "    node_case_review_receipt: BackendDiscoveryNodeCaseReviewReceipt {",
    `        operation_projection_sha256: ${rustString(discovery.nodeCaseReviewReceipt.operationProjectionSha256, "discovery.nodeCase.operationProjectionSha256")},`,
    `        operation_count: ${discovery.nodeCaseReviewReceipt.operationCount},`,
    `        reference_count: ${discovery.nodeCaseReviewReceipt.referenceCount},`,
    `        status: ${rustString(discovery.nodeCaseReviewReceipt.status, "discovery.nodeCase.status")},`,
    "    },",
    "    public_api_authority: BackendDiscoveryCountAuthority {",
    `        count: ${discovery.publicApiAuthority.count},`,
    `        source: ${rustString(discovery.publicApiAuthority.source, "discovery.publicApi.source")},`,
    `        source_sha256: ${rustString(discovery.publicApiAuthority.sourceSha256, "discovery.publicApi.sourceSha256")},`,
    "    },",
    "    source_discovery: BackendDiscoverySourceDiscovery {",
    "        async_initiators: &[",
    ...asyncRows,
    "        ],",
    "        composition_sources: &[",
    ...compositionRows,
    "        ],",
    "        express_registrations: &[",
    ...expressRows,
    "        ],",
    `        route_bearing_sources: ${renderStringSlice(discovery.sourceDiscovery.routeBearingSources, "discovery.routeBearingSources")},`,
    `        scheduler_source: ${rustString(discovery.sourceDiscovery.schedulerSource, "discovery.schedulerSource")},`,
    "    },",
    "    ssr_authority: BackendDiscoveryCountAuthority {",
    `        count: ${discovery.ssrAuthority.count},`,
    `        source: ${rustString(discovery.ssrAuthority.source, "discovery.ssr.source")},`,
    `        source_sha256: ${rustString(discovery.ssrAuthority.sourceSha256, "discovery.ssr.sourceSha256")},`,
    "    },",
    "};",
    "",
    `// Source binding: ${SOURCES.backend}#backendPublicApiOperations`,
    `pub const BACKEND_PUBLIC_API_OPERATIONS: &[PublicApiOperation; ${api.length}] = &PUBLIC_API_OPERATIONS;`,
    "",
    `// Source binding: ${SOURCES.backend}#backendPublicSsrRouteManifest`,
    `// Source binding: ${SOURCES.ssrRoutes}#PUBLIC_SSR_ROUTE_MANIFEST`,
    `pub const BACKEND_PUBLIC_SSR_ROUTE_MANIFEST: &[BackendPublicSsrRouteDefinition; ${routes.length}] = &[`,
    ...routeRows,
    "];",
    "",
  ];
  return formatRust(lines.join("\n"));
}

// generate deterministic typed Rust from exact compiler-checked authorities
export function generateBackendOperationValuesContractSource({
  root = ROOT,
  readFile = (filename) => fs.readFileSync(filename, "utf8"),
} = {}) {
  const sourceTexts = Object.fromEntries(
    Object.entries(SOURCES).map(([key, relative]) => [
      key,
      readFile(path.join(root, relative)),
    ])
  );
  const authority = compilerAuthority(root, sourceTexts);
  validateAuthorityAliases(authority);
  const literalValues = backendLiteralValues(authority);
  const boot = literalValues.get("backendBootJobSelectors");
  const discovery = literalValues.get("backendOperationsDiscovery");
  const p1 = literalValues.get("backendP1Compatibility");
  const runtime = literalValues.get("backendRuntimeSemantics");
  validateBootSelectors(boot);
  validateDiscovery(discovery);
  validateP1Compatibility(p1);
  validateRuntimeSemantics(runtime);
  const publicApiModule = evaluatePureModule(
    sourceTexts.publicApi,
    SOURCES.publicApi
  );
  const ssrRoutesModule = evaluatePureModule(
    sourceTexts.ssrRoutes,
    SOURCES.ssrRoutes
  );
  const publicApi = validatePublicApiOperations(
    publicApiModule.publicApiOperations
  );
  const routes = validateSsrManifest(ssrRoutesModule.PUBLIC_SSR_ROUTE_MANIFEST);
  requireShape(
    discovery.publicApiAuthority.count === publicApi.length,
    `${SOURCES.backend}#backendOperationsDiscovery.publicApiAuthority`,
    "count differs from compiler-derived public API authority"
  );
  requireShape(
    discovery.publicApiAuthority.source ===
      "shared/contracts/publicApiOperations.ts:publicApiOperations" &&
      discovery.publicApiAuthority.sourceSha256 ===
        sha256(sourceTexts.publicApi),
    `${SOURCES.backend}#backendOperationsDiscovery.publicApiAuthority`,
    "source identity or hash differs from compiler-derived public API authority"
  );
  requireShape(
    discovery.ssrAuthority.count === routes.length,
    `${SOURCES.backend}#backendOperationsDiscovery.ssrAuthority`,
    "count differs from compiler-derived SSR authority"
  );
  requireShape(
    discovery.ssrAuthority.source ===
      "shared/lib/ssrRoutes.ts:PUBLIC_SSR_ROUTE_MANIFEST" &&
      discovery.ssrAuthority.sourceSha256 === sha256(sourceTexts.ssrRoutes),
    `${SOURCES.backend}#backendOperationsDiscovery.ssrAuthority`,
    "source identity or hash differs from compiler-derived SSR authority"
  );
  return renderContract(sourceTexts, {
    backendBootJobSelectors: boot,
    backendOperationsDiscovery: discovery,
    backendP1Compatibility: p1,
    backendPublicApiOperations: publicApi,
    backendPublicSsrRouteManifest: routes,
    backendRuntimeSemantics: runtime,
  });
}

// compare or atomically regenerate only the owned Rust output
function main(args) {
  const mode = args[0] ?? "--check";
  requireShape(
    args.length <= 1 && ["--check", "--stdout", "--write"].includes(mode),
    "generate-backend-operation-values-contract",
    "usage: [--check|--stdout|--write]"
  );
  const source = generateBackendOperationValuesContractSource();
  const destination = path.join(ROOT, OUTPUT);
  // stream source without mutating repository state
  if (mode === "--stdout") {
    process.stdout.write(source);
    return;
  }
  // compare exact generated bytes in the default mode
  if (mode === "--check") {
    requireShape(
      fs.existsSync(destination) &&
        fs.readFileSync(destination, "utf8") === source,
      OUTPUT,
      "generated output is stale; run --write"
    );
  } else {
    const temporary = `${destination}.${process.pid}.tmp`;
    fs.writeFileSync(temporary, source, { flag: "wx" });
    fs.renameSync(temporary, destination);
  }
  process.stdout.write(
    `backend operation values contract ${mode === "--check" ? "is current" : "generated"}\n`
  );
}

// execute only for the direct command entry point
if (
  process.argv[1] &&
  import.meta.url === pathToFileURL(process.argv[1]).href
) {
  try {
    main(process.argv.slice(2));
  } catch (error) {
    process.stderr.write(`${error.message}\n`);
    process.exitCode = 1;
  }
}
