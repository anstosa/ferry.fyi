#!/usr/bin/env node

import crypto from "node:crypto";
import { spawnSync } from "node:child_process";
import fs from "node:fs";
import path from "node:path";
import process from "node:process";
import { fileURLToPath, URL } from "node:url";

import ts from "typescript";

const REPOSITORY_ROOT = path.resolve(
  path.dirname(fileURLToPath(import.meta.url)),
  "../.."
);
const DEFAULT_SOURCE = path.join(
  REPOSITORY_ROOT,
  "shared/contracts/backendOperations.ts"
);
const DEFAULT_OUTPUT = fileURLToPath(
  new URL("../src/contract/generated_backend_operations.rs", import.meta.url)
);
const EXPECTED_EXPORTS = new Set([
  "BACKEND_OPERATIONS_FORMAT_VERSION",
  "BACKEND_OPERATIONS_MANIFEST_VERSION",
  "BACKEND_OPERATIONS_SEMANTIC_HASH",
  "BackendHttpOperation",
  "BackendJobConfigurationSelector",
  "BackendJobDefinition",
  "BackendJobEntrypointSelector",
  "BackendJobInvocation",
  "BackendPublicApiEffectReference",
  "BackendRuntimeEnvironment",
  "backendBootJobSelectors",
  "backendHttpOperations",
  "backendJobDefinitions",
  "backendJobInvocations",
  "backendOperationsDiscovery",
  "backendP1Compatibility",
  "backendPublicApiEffectReferences",
  "backendPublicApiOperations",
  "backendPublicSsrRouteManifest",
  "backendRouteGuards",
  "backendRuntimeSemantics",
]);
const EXPECTED_COUNTS = Object.freeze({
  backendHttpOperations: 150,
  backendJobDefinitions: 29,
  backendJobInvocations: 59,
  backendPublicApiEffectReferences: 22,
  backendRouteGuards: 1,
});
const BOOT_KINDS = new Set(["startup", "deferred-startup", "scheduled"]);
const REQUEST_KINDS = new Set([
  "admin-request",
  "deferred-request",
  "nested-best-effort",
  "nested-notification",
  "request",
  "request-notification",
]);

// identify one grounded generation failure
export class BackendOperationsGenerationError extends Error {
  // retain a stable error class for mutation tests and callers
  constructor(message) {
    super(message);
    this.name = "BackendOperationsGenerationError";
  }
}

// hash exact canonical bytes
function sha256(value) {
  return crypto.createHash("sha256").update(value).digest("hex");
}

// unwrap compile-time-only expression wrappers
function unwrapExpression(node) {
  let current = node;
  // remove only wrappers with no runtime value
  while (
    ts.isAsExpression(current) ||
    ts.isSatisfiesExpression(current) ||
    ts.isParenthesizedExpression(current)
  ) {
    current = current.expression;
  }
  return current;
}

// read one static object key
function propertyName(node, label) {
  // admit only source-stable property spellings
  if (ts.isIdentifier(node) || ts.isStringLiteral(node)) {
    return node.text;
  }
  throw new BackendOperationsGenerationError(
    `${label}: computed property is unsupported`
  );
}

// evaluate the deliberately closed literal subset without executing typescript
function evaluateLiteral(node, label) {
  const value = unwrapExpression(node);
  // preserve string literals exactly
  if (ts.isStringLiteral(value) || ts.isNoSubstitutionTemplateLiteral(value)) {
    return value.text;
  }
  // preserve finite numeric literals exactly as numbers
  if (ts.isNumericLiteral(value)) {
    const number = Number(value.text);
    // reject values rust cannot represent as a finite f64
    if (!Number.isFinite(number)) {
      throw new BackendOperationsGenerationError(`${label}: non-finite number`);
    }
    return number;
  }
  // preserve boolean and null literals
  if (value.kind === ts.SyntaxKind.TrueKeyword) {
    return true;
  }
  if (value.kind === ts.SyntaxKind.FalseKeyword) {
    return false;
  }
  if (value.kind === ts.SyntaxKind.NullKeyword) {
    return null;
  }
  // recursively evaluate arrays without spreads or holes
  if (ts.isArrayLiteralExpression(value)) {
    return value.elements.map((element, index) => {
      // reject spread syntax explicitly
      if (ts.isSpreadElement(element) || ts.isOmittedExpression(element)) {
        throw new BackendOperationsGenerationError(
          `${label}[${index}]: spreads and holes are unsupported`
        );
      }
      return evaluateLiteral(element, `${label}[${index}]`);
    });
  }
  // recursively evaluate plain property assignments
  if (ts.isObjectLiteralExpression(value)) {
    const output = {};
    // inspect every property to fail closed on shorthand, methods, and spreads
    for (const property of value.properties) {
      // accept only explicit key/value assignments
      if (!ts.isPropertyAssignment(property)) {
        throw new BackendOperationsGenerationError(
          `${label}: ${ts.SyntaxKind[property.kind]} is unsupported`
        );
      }
      const key = propertyName(property.name, label);
      // reject duplicate keys before javascript can overwrite them
      if (Object.hasOwn(output, key)) {
        throw new BackendOperationsGenerationError(
          `${label}: duplicate property ${key}`
        );
      }
      output[key] = evaluateLiteral(property.initializer, `${label}.${key}`);
    }
    return output;
  }
  throw new BackendOperationsGenerationError(
    `${label}: unsupported ${ts.SyntaxKind[value.kind]}`
  );
}

// require an exact set of object fields
function expectKeys(value, expected, label) {
  // reject arrays and null before enumerating fields
  if (value === null || typeof value !== "object" || Array.isArray(value)) {
    throw new BackendOperationsGenerationError(`${label}: expected object`);
  }
  const actual = Object.keys(value).sort();
  const wanted = [...expected].sort();
  // reject additions and omissions equally
  if (JSON.stringify(actual) !== JSON.stringify(wanted)) {
    throw new BackendOperationsGenerationError(
      `${label}: expected fields ${wanted.join(", ")}; received ${actual.join(", ")}`
    );
  }
}

// require one string value
function expectString(value, label) {
  // reject widened runtime data
  if (typeof value !== "string") {
    throw new BackendOperationsGenerationError(`${label}: expected string`);
  }
  return value;
}

// require one boolean value
function expectBoolean(value, label) {
  // reject widened runtime data
  if (typeof value !== "boolean") {
    throw new BackendOperationsGenerationError(`${label}: expected boolean`);
  }
  return value;
}

// require one finite numeric value
function expectNumber(value, label) {
  // reject widened runtime data
  if (typeof value !== "number" || !Number.isFinite(value)) {
    throw new BackendOperationsGenerationError(`${label}: expected number`);
  }
  return value;
}

// require one exact string array
function expectStringArray(value, label) {
  // reject non-array values
  if (!Array.isArray(value)) {
    throw new BackendOperationsGenerationError(`${label}: expected array`);
  }
  return value.map((item, index) => expectString(item, `${label}[${index}]`));
}

// require a value from a closed string set
function expectChoice(value, choices, label) {
  const result = expectString(value, label);
  // reject unmodeled enum values
  if (!choices.has(result)) {
    throw new BackendOperationsGenerationError(
      `${label}: unsupported value ${result}`
    );
  }
  return result;
}

// require a unique stable identity field across one collection
function expectUnique(values, field, label) {
  const seen = new Set();
  // inspect every identity once
  for (const [index, value] of values.entries()) {
    const identity = expectString(value[field], `${label}[${index}].${field}`);
    // reject ambiguous generated lookup identity
    if (seen.has(identity)) {
      throw new BackendOperationsGenerationError(
        `${label}: duplicate ${field} ${identity}`
      );
    }
    seen.add(identity);
  }
}

// validate the public api effect reference rows
function validateEffectReferences(values) {
  // require the reviewed coverage count
  if (values.length !== EXPECTED_COUNTS.backendPublicApiEffectReferences) {
    throw new BackendOperationsGenerationError(
      `backendPublicApiEffectReferences: expected ${EXPECTED_COUNTS.backendPublicApiEffectReferences} rows; received ${values.length}`
    );
  }
  // validate each exact row shape
  for (const [index, value] of values.entries()) {
    const label = `backendPublicApiEffectReferences[${index}]`;
    expectKeys(value, ["effectIds", "operationId"], label);
    expectStringArray(value.effectIds, `${label}.effectIds`);
    expectString(value.operationId, `${label}.operationId`);
  }
  expectUnique(values, "operationId", "backendPublicApiEffectReferences");
}

// validate the effective http operation ledger
function validateHttpOperations(values) {
  const required = [
    "auth",
    "body",
    "effectIds",
    "effectScope",
    "environment",
    "id",
    "implicitHead",
    "inputType",
    "methods",
    "order",
    "outputType",
    "path",
    "policy",
    "source",
    "status",
    "surface",
  ];
  const optional = new Set(["effectEvidence", "handlerChain"]);
  // require the reviewed coverage count
  if (values.length !== EXPECTED_COUNTS.backendHttpOperations) {
    throw new BackendOperationsGenerationError(
      `backendHttpOperations: expected ${EXPECTED_COUNTS.backendHttpOperations} rows; received ${values.length}`
    );
  }
  // validate every operation without normalizing methods or paths
  for (const [index, value] of values.entries()) {
    const label = `backendHttpOperations[${index}]`;
    const expected = [...required];
    // preserve each explicitly present optional field
    for (const field of optional) {
      // admit the optional field only when canonical source supplies it
      if (Object.hasOwn(value, field)) {
        expected.push(field);
      }
    }
    expectKeys(value, expected, label);
    for (const field of [
      "auth",
      "body",
      "effectScope",
      "id",
      "inputType",
      "outputType",
      "path",
      "source",
      "surface",
    ]) {
      expectString(value[field], `${label}.${field}`);
    }
    expectChoice(
      value.environment,
      new Set(["all", "development", "production", "test"]),
      `${label}.environment`
    );
    expectChoice(
      value.status,
      new Set(["inventoried-current-node-behavior"]),
      `${label}.status`
    );
    expectBoolean(value.implicitHead, `${label}.implicitHead`);
    expectNumber(value.order, `${label}.order`);
    for (const field of ["effectIds", "methods", "policy"]) {
      expectStringArray(value[field], `${label}.${field}`);
    }
    // validate optional arrays without synthesizing absent values
    for (const field of optional) {
      // inspect only canonical present fields
      if (Object.hasOwn(value, field)) {
        expectStringArray(value[field], `${label}.${field}`);
      }
    }
  }
  expectUnique(values, "id", "backendHttpOperations");
  const orders = new Set();
  // preserve one unambiguous operation ordering key per row
  for (const value of values) {
    // reject duplicate order numbers
    if (orders.has(value.order)) {
      throw new BackendOperationsGenerationError(
        `backendHttpOperations: duplicate order ${value.order}`
      );
    }
    orders.add(value.order);
  }
}

// validate the single route mount guard contract
function validateRouteGuards(values) {
  // require the reviewed guard count
  if (values.length !== EXPECTED_COUNTS.backendRouteGuards) {
    throw new BackendOperationsGenerationError(
      `backendRouteGuards: expected ${EXPECTED_COUNTS.backendRouteGuards} rows; received ${values.length}`
    );
  }
  // validate every exact guard and nested row
  for (const [index, value] of values.entries()) {
    const label = `backendRouteGuards[${index}]`;
    expectKeys(
      value,
      [
        "admittedMethods",
        "blockedDeclarations",
        "effectIds",
        "environment",
        "id",
        "pathPrefix",
        "rejection",
        "source",
      ],
      label
    );
    expectString(value.id, `${label}.id`);
    expectChoice(
      value.environment,
      new Set(["all", "development", "production", "test"]),
      `${label}.environment`
    );
    expectString(value.pathPrefix, `${label}.pathPrefix`);
    expectStringArray(value.admittedMethods, `${label}.admittedMethods`);
    expectStringArray(value.effectIds, `${label}.effectIds`);
    expectKeys(value.rejection, ["body", "stage", "status"], `${label}.rejection`);
    const rejectionStatus = expectNumber(
      value.rejection.status,
      `${label}.rejection.status`
    );
    // preserve a valid rust u16 http status without accepting arbitrary numbers
    if (
      !Number.isInteger(rejectionStatus) ||
      rejectionStatus < 100 ||
      rejectionStatus > 599
    ) {
      throw new BackendOperationsGenerationError(
        `${label}.rejection.status: expected integer HTTP status from 100 through 599`
      );
    }
    expectString(value.rejection.body, `${label}.rejection.body`);
    expectString(value.rejection.stage, `${label}.rejection.stage`);
    expectKeys(
      value.source,
      [
        "apiMountHandlerExpressionsSha256",
        "file",
        "handlerExpressionsSha256",
        "receiver",
      ],
      `${label}.source`
    );
    for (const field of Object.keys(value.source)) {
      expectString(value.source[field], `${label}.source.${field}`);
    }
    // require an explicit blocked declaration array
    if (!Array.isArray(value.blockedDeclarations)) {
      throw new BackendOperationsGenerationError(
        `${label}.blockedDeclarations: expected array`
      );
    }
    for (const [blockedIndex, blocked] of value.blockedDeclarations.entries()) {
      const blockedLabel = `${label}.blockedDeclarations[${blockedIndex}]`;
      expectKeys(blocked, ["method", "path"], blockedLabel);
      expectString(blocked.method, `${blockedLabel}.method`);
      expectString(blocked.path, `${blockedLabel}.path`);
    }
  }
  expectUnique(values, "id", "backendRouteGuards");
}

// validate all executable job definitions
function validateJobDefinitions(values) {
  const required = [
    "effectIds",
    "id",
    "lease",
    "notifications",
    "retry",
    "shutdown",
    "source",
  ];
  // require the reviewed definition count
  if (values.length !== EXPECTED_COUNTS.backendJobDefinitions) {
    throw new BackendOperationsGenerationError(
      `backendJobDefinitions: expected ${EXPECTED_COUNTS.backendJobDefinitions} rows; received ${values.length}`
    );
  }
  // validate each definition and optional registry identity
  for (const [index, value] of values.entries()) {
    const label = `backendJobDefinitions[${index}]`;
    const expected = [...required];
    // preserve exact absence rather than emitting an empty registry operation
    if (Object.hasOwn(value, "registryOperation")) {
      expected.push("registryOperation");
    }
    expectKeys(value, expected, label);
    expectStringArray(value.effectIds, `${label}.effectIds`);
    for (const field of [
      "id",
      "lease",
      "notifications",
      "retry",
      "shutdown",
      "source",
    ]) {
      expectString(value[field], `${label}.${field}`);
    }
    // validate only a present optional registry name
    if (Object.hasOwn(value, "registryOperation")) {
      expectString(value.registryOperation, `${label}.registryOperation`);
    }
  }
  expectUnique(values, "id", "backendJobDefinitions");
}

// validate discriminated invocation rows and selector presence
function validateJobInvocations(values) {
  const common = [
    "cadence",
    "environment",
    "id",
    "kind",
    "mode",
    "operationId",
    "source",
    "timezone",
  ];
  // require the reviewed invocation count
  if (values.length !== EXPECTED_COUNTS.backendJobInvocations) {
    throw new BackendOperationsGenerationError(
      `backendJobInvocations: expected ${EXPECTED_COUNTS.backendJobInvocations} rows; received ${values.length}`
    );
  }
  // validate every discriminated branch without widening selectors
  for (const [index, value] of values.entries()) {
    const label = `backendJobInvocations[${index}]`;
    const kind = expectString(value.kind, `${label}.kind`);
    // preserve required boot selectors on boot-capable invocations
    if (BOOT_KINDS.has(kind)) {
      const expected = [...common, "configurationSelector", "entrypointSelector"];
      // preserve the exact optional startup source tuple
      if (Object.hasOwn(value, "startupSources")) {
        expected.push("startupSources");
      }
      expectKeys(value, expected, label);
      expectChoice(
        value.entrypointSelector,
        new Set(["all-web-entrypoints", "production-entrypoint"]),
        `${label}.entrypointSelector`
      );
      expectChoice(
        value.configurationSelector,
        new Set(["none", "google-monitoring-all-three-truthy"]),
        `${label}.configurationSelector`
      );
      // validate the optional exact two-source tuple
      if (Object.hasOwn(value, "startupSources")) {
        const sources = expectStringArray(value.startupSources, `${label}.startupSources`);
        // reject tuple widening or truncation
        if (sources.length !== 2) {
          throw new BackendOperationsGenerationError(
            `${label}.startupSources: expected exact two-item tuple`
          );
        }
      }
    } else {
      expectChoice(kind, REQUEST_KINDS, `${label}.kind`);
      expectKeys(value, common, label);
    }
    for (const field of [
      "cadence",
      "id",
      "mode",
      "operationId",
      "source",
      "timezone",
    ]) {
      expectString(value[field], `${label}.${field}`);
    }
    expectChoice(
      value.environment,
      new Set(["all", "development", "production", "test"]),
      `${label}.environment`
    );
  }
  expectUnique(values, "id", "backendJobInvocations");
}

// validate closed selector definitions used by discriminated invocation fields
function validateBootSelectors(value) {
  expectKeys(value, ["configuration", "entrypoint"], "backendBootJobSelectors");
  expectKeys(
    value.configuration,
    ["google-monitoring-all-three-truthy", "none"],
    "backendBootJobSelectors.configuration"
  );
  expectKeys(
    value.entrypoint,
    ["all-web-entrypoints", "production-entrypoint"],
    "backendBootJobSelectors.entrypoint"
  );
  for (const [name, values] of Object.entries(value.configuration)) {
    expectStringArray(values, `backendBootJobSelectors.configuration.${name}`);
  }
  for (const [name, values] of Object.entries(value.entrypoint)) {
    expectStringArray(values, `backendBootJobSelectors.entrypoint.${name}`);
  }
}

// validate closed non-row exports before preserving their canonical json
function validateClosedMetadata(values) {
  expectKeys(
    values.backendRuntimeSemantics,
    ["effectScopes", "lifecycle", "notificationBoundary"],
    "backendRuntimeSemantics"
  );
  expectKeys(
    values.backendRuntimeSemantics.effectScopes,
    ["domainOperations", "sharedMiddleware"],
    "backendRuntimeSemantics.effectScopes"
  );
  expectKeys(
    values.backendRuntimeSemantics.lifecycle,
    ["backgroundRegistry", "drainTimeoutMs", "honestGap", "shutdownOrder"],
    "backendRuntimeSemantics.lifecycle"
  );
  expectKeys(
    values.backendRuntimeSemantics.notificationBoundary,
    [
      "acceptanceMeaning",
      "finalPolicy",
      "permanentTokenHandling",
      "queue",
      "retry",
    ],
    "backendRuntimeSemantics.notificationBoundary"
  );
  expectKeys(
    values.backendP1Compatibility,
    ["baselineFormatVersion", "baselineManifestVersion", "differences", "projection"],
    "backendP1Compatibility"
  );
  expectKeys(
    values.backendP1Compatibility.projection,
    [
      "adminRegistryRows",
      "routeCallRows",
      "scenarioMappingRows",
      "scheduleDeclarationRows",
      "sourceHashRows",
      "totalSemanticRows",
    ],
    "backendP1Compatibility.projection"
  );
  expectKeys(
    values.backendOperationsDiscovery,
    [
      "effectPolicyReceipt",
      "nodeCaseReviewReceipt",
      "operationCoverageReceipt",
      "publicApiAuthority",
      "sourceDiscovery",
      "ssrAuthority",
    ],
    "backendOperationsDiscovery"
  );
  expectKeys(
    values.backendOperationsDiscovery.sourceDiscovery,
    [
      "asyncInitiators",
      "compositionSources",
      "expressRegistrations",
      "routeBearingSources",
      "schedulerSource",
    ],
    "backendOperationsDiscovery.sourceDiscovery"
  );
}

// normalize one type node without hiding syntax-level widening
function typeFingerprint(node, sourceFile) {
  return node.getText(sourceFile).replace(/\s+/g, "");
}

// require exactly one declaration for one canonical schema name
function exactlyOneDeclaration(declarations, name, kind) {
  const matches = declarations.get(name) ?? [];
  // reject declaration merging and missing declarations equally
  if (matches.length !== 1) {
    throw new BackendOperationsGenerationError(
      `${name}: expected exactly one ${kind} declaration; received ${matches.length}`
    );
  }
  return matches[0];
}

// validate exact readonly property names, optionality, order, and type syntax
function validateTypeLiteral(node, expected, sourceFile, label) {
  let literal = node;
  // remove only grouping parentheses around a type branch
  while (ts.isParenthesizedTypeNode(literal)) {
    literal = literal.type;
  }
  // reject mapped, indexed, interface, and reference substitutions
  if (!ts.isTypeLiteralNode(literal)) {
    throw new BackendOperationsGenerationError(`${label}: expected type literal`);
  }
  // reject extra and missing fields before field-level checks
  if (literal.members.length !== expected.length) {
    throw new BackendOperationsGenerationError(
      `${label}: expected ${expected.length} fields; received ${literal.members.length}`
    );
  }
  // compare each canonical member in declared order
  for (const [index, descriptor] of expected.entries()) {
    const member = literal.members[index];
    // reject methods, indexes, computed members, and missing types
    if (!ts.isPropertySignature(member) || !member.name || !member.type) {
      throw new BackendOperationsGenerationError(
        `${label}: unsupported member at index ${index}`
      );
    }
    const actualName = propertyName(member.name, label);
    const actualReadonly =
      member.modifiers?.some(
        (modifier) => modifier.kind === ts.SyntaxKind.ReadonlyKeyword
      ) ?? false;
    const unsupportedModifiers =
      member.modifiers?.filter(
        (modifier) => modifier.kind !== ts.SyntaxKind.ReadonlyKeyword
      ) ?? [];
    // reject any modifier outside the exact readonly contract
    if (unsupportedModifiers.length > 0) {
      throw new BackendOperationsGenerationError(
        `${label}.${actualName}: unsupported property modifier`
      );
    }
    const actualOptional = member.questionToken !== undefined;
    const actualType = typeFingerprint(member.type, sourceFile);
    // reject name, readonly, optionality, ordering, or type drift
    if (
      actualName !== descriptor.name ||
      !actualReadonly ||
      actualOptional !== descriptor.optional ||
      actualType !== descriptor.type
    ) {
      throw new BackendOperationsGenerationError(
        `${label}.${descriptor.name}: expected readonly=${true}, optional=${descriptor.optional}, type=${descriptor.type}; received name=${actualName}, readonly=${actualReadonly}, optional=${actualOptional}, type=${actualType}`
      );
    }
  }
}

// validate one exact interface declaration and its properties
function validateInterfaceDeclaration(declaration, expected, sourceFile, label) {
  // reject generic or inherited schema widening
  if (
    (declaration.typeParameters?.length ?? 0) !== 0 ||
    (declaration.heritageClauses?.length ?? 0) !== 0
  ) {
    throw new BackendOperationsGenerationError(
      `${label}: generics and inheritance are unsupported`
    );
  }
  validateTypeLiteral(
    ts.factory.createTypeLiteralNode(declaration.members),
    expected,
    sourceFile,
    label
  );
}

// validate the exact intersection and discriminated union invocation declaration
function validateJobInvocationDeclaration(declaration, sourceFile) {
  // reject generic aliases
  if ((declaration.typeParameters?.length ?? 0) !== 0) {
    throw new BackendOperationsGenerationError(
      "BackendJobInvocation: generic declaration is unsupported"
    );
  }
  const type = declaration.type;
  // require one common shape intersected with one grouped union
  if (!ts.isIntersectionTypeNode(type) || type.types.length !== 2) {
    throw new BackendOperationsGenerationError(
      "BackendJobInvocation: expected exact intersection of common fields and discriminated union"
    );
  }
  validateTypeLiteral(
    type.types[0],
    [
      { name: "cadence", optional: false, type: "string" },
      { name: "environment", optional: false, type: "BackendRuntimeEnvironment" },
      { name: "id", optional: false, type: "string" },
      { name: "mode", optional: false, type: "string" },
      { name: "operationId", optional: false, type: "string" },
      { name: "source", optional: false, type: "string" },
      { name: "timezone", optional: false, type: "string" },
    ],
    sourceFile,
    "BackendJobInvocation.common"
  );
  const groupedUnion = type.types[1];
  // require explicit parentheses around the two union branches
  if (
    !ts.isParenthesizedTypeNode(groupedUnion) ||
    !ts.isUnionTypeNode(groupedUnion.type) ||
    groupedUnion.type.types.length !== 2
  ) {
    throw new BackendOperationsGenerationError(
      "BackendJobInvocation: expected exactly two parenthesized union branches"
    );
  }
  validateTypeLiteral(
    groupedUnion.type.types[0],
    [
      {
        name: "kind",
        optional: false,
        type: '"startup"|"deferred-startup"|"scheduled"',
      },
      {
        name: "entrypointSelector",
        optional: false,
        type: "BackendJobEntrypointSelector",
      },
      {
        name: "configurationSelector",
        optional: false,
        type: "BackendJobConfigurationSelector",
      },
      {
        name: "startupSources",
        optional: true,
        type: 'readonly["server/server.ts:startServer:initializeWsfSeed","server/development.ts:startDevelopmentServer:initializeWsfSeed",]',
      },
    ],
    sourceFile,
    "BackendJobInvocation.boot"
  );
  validateTypeLiteral(
    groupedUnion.type.types[1],
    [
      {
        name: "kind",
        optional: false,
        type: '|"admin-request"|"deferred-request"|"nested-best-effort"|"nested-notification"|"request"|"request-notification"',
      },
      { name: "entrypointSelector", optional: true, type: "never" },
      { name: "configurationSelector", optional: true, type: "never" },
      { name: "startupSources", optional: true, type: "never" },
    ],
    sourceFile,
    "BackendJobInvocation.request"
  );
}

// ensure canonical type declarations retain exact reviewed syntax and cardinality
function validateTypeDeclarations(sourceFile) {
  const interfaces = new Map();
  const aliases = new Map();
  // collect every schema declaration without permitting map overwrite
  for (const statement of sourceFile.statements) {
    // retain every interface declaration to detect merging
    if (ts.isInterfaceDeclaration(statement)) {
      const declarations = interfaces.get(statement.name.text) ?? [];
      declarations.push(statement);
      interfaces.set(statement.name.text, declarations);
    }
    // retain every alias declaration to detect duplicates
    if (ts.isTypeAliasDeclaration(statement)) {
      const declarations = aliases.get(statement.name.text) ?? [];
      declarations.push(statement);
      aliases.set(statement.name.text, declarations);
    }
  }
  const interfaceFields = new Map([
    [
      "BackendHttpOperation",
      [
        { name: "auth", optional: false, type: "string" },
        { name: "body", optional: false, type: "string" },
        { name: "effectEvidence", optional: true, type: "readonlystring[]" },
        { name: "effectIds", optional: false, type: "readonlystring[]" },
        { name: "effectScope", optional: false, type: "string" },
        { name: "environment", optional: false, type: "BackendRuntimeEnvironment" },
        { name: "handlerChain", optional: true, type: "readonlystring[]" },
        { name: "id", optional: false, type: "string" },
        { name: "implicitHead", optional: false, type: "boolean" },
        { name: "inputType", optional: false, type: "string" },
        { name: "methods", optional: false, type: "readonlystring[]" },
        { name: "order", optional: false, type: "number" },
        { name: "outputType", optional: false, type: "string" },
        { name: "path", optional: false, type: "string" },
        { name: "policy", optional: false, type: "readonlystring[]" },
        { name: "source", optional: false, type: "string" },
        {
          name: "status",
          optional: false,
          type: '"inventoried-current-node-behavior"',
        },
        { name: "surface", optional: false, type: "string" },
      ],
    ],
    [
      "BackendJobDefinition",
      [
        { name: "effectIds", optional: false, type: "readonlystring[]" },
        { name: "id", optional: false, type: "string" },
        { name: "lease", optional: false, type: "string" },
        { name: "notifications", optional: false, type: "string" },
        { name: "registryOperation", optional: true, type: "string" },
        { name: "retry", optional: false, type: "string" },
        { name: "shutdown", optional: false, type: "string" },
        { name: "source", optional: false, type: "string" },
      ],
    ],
    [
      "BackendPublicApiEffectReference",
      [
        { name: "effectIds", optional: false, type: "readonlystring[]" },
        { name: "operationId", optional: false, type: "string" },
      ],
    ],
  ]);
  // validate every exact interface declaration
  for (const [name, expected] of interfaceFields) {
    const declaration = exactlyOneDeclaration(interfaces, name, "interface");
    validateInterfaceDeclaration(declaration, expected, sourceFile, name);
  }
  const literalAliases = new Map([
    ["BackendRuntimeEnvironment", ["all", "development", "production", "test"]],
    [
      "BackendJobEntrypointSelector",
      ["all-web-entrypoints", "production-entrypoint"],
    ],
    [
      "BackendJobConfigurationSelector",
      ["none", "google-monitoring-all-three-truthy"],
    ],
  ]);
  // compare every closed string union and exact alias cardinality
  for (const [name, expected] of literalAliases) {
    const declaration = exactlyOneDeclaration(aliases, name, "type alias");
    // reject generic literal union aliases
    if ((declaration.typeParameters?.length ?? 0) !== 0) {
      throw new BackendOperationsGenerationError(
        `${name}: generic declaration is unsupported`
      );
    }
    const nodes = ts.isUnionTypeNode(declaration.type)
      ? declaration.type.types
      : [declaration.type];
    const actual = nodes.map((node) => {
      // reject widened or non-string union members
      if (!ts.isLiteralTypeNode(node) || !ts.isStringLiteral(node.literal)) {
        throw new BackendOperationsGenerationError(
          `${name}: expected string literal union`
        );
      }
      return node.literal.text;
    });
    // reject enum value drift
    if (JSON.stringify(actual) !== JSON.stringify(expected)) {
      throw new BackendOperationsGenerationError(
        `${name}: literal values drifted; received ${actual.join(", ")}`
      );
    }
  }
  validateJobInvocationDeclaration(
    exactlyOneDeclaration(aliases, "BackendJobInvocation", "type alias"),
    sourceFile
  );
}

// create a type-checked program while optionally substituting canonical source bytes
function createCompiler(sourceText) {
  const options = {
    module: ts.ModuleKind.ESNext,
    moduleResolution: ts.ModuleResolutionKind.Bundler,
    noEmit: true,
    skipLibCheck: true,
    strict: true,
    target: ts.ScriptTarget.ES2022,
  };
  const host = ts.createCompilerHost(options);
  const originalGetSourceFile = host.getSourceFile.bind(host);
  // substitute only the canonical root so relative import authority remains real
  host.getSourceFile = (fileName, languageVersion, onError, shouldCreateNewSourceFile) => {
    // provide the edited mutation fixture at the canonical identity
    if (path.resolve(fileName) === path.resolve(DEFAULT_SOURCE)) {
      return ts.createSourceFile(
        fileName,
        sourceText,
        languageVersion,
        true,
        ts.ScriptKind.TS
      );
    }
    return originalGetSourceFile(
      fileName,
      languageVersion,
      onError,
      shouldCreateNewSourceFile
    );
  };
  const program = ts.createProgram([DEFAULT_SOURCE], options, host);
  const diagnostics = ts.getPreEmitDiagnostics(program);
  // reject any type error before extracting contract values
  if (diagnostics.length > 0) {
    throw new BackendOperationsGenerationError(
      `typescript compiler rejected backend operations:\n${diagnostics
        .map((diagnostic) =>
          ts.flattenDiagnosticMessageText(diagnostic.messageText, "\n")
        )
        .join("\n")}`
    );
  }
  const sourceFile = program.getSourceFile(DEFAULT_SOURCE);
  // require the exact canonical compiler root
  if (!sourceFile) {
    throw new BackendOperationsGenerationError(
      "typescript compiler did not load backendOperations.ts"
    );
  }
  return { program, sourceFile };
}

// validate imports that retain external public authorities by identity
function validateAuthorityAliases(sourceFile, declarations) {
  const imports = new Map();
  // collect named imports and their exact module source
  for (const statement of sourceFile.statements) {
    // ignore non-import declarations
    if (!ts.isImportDeclaration(statement) || !statement.importClause?.namedBindings) {
      continue;
    }
    // reject namespace import ambiguity
    if (!ts.isNamedImports(statement.importClause.namedBindings)) {
      throw new BackendOperationsGenerationError("namespace imports are unsupported");
    }
    for (const element of statement.importClause.namedBindings.elements) {
      imports.set(element.name.text, {
        imported: element.propertyName?.text ?? element.name.text,
        module: statement.moduleSpecifier.text,
      });
    }
  }
  const aliases = [
    [
      "backendPublicApiOperations",
      "publicApiOperations",
      "./publicApiOperations",
    ],
    [
      "backendPublicSsrRouteManifest",
      "PUBLIC_SSR_ROUTE_MANIFEST",
      "../lib/ssrRoutes",
    ],
  ];
  // validate each alias initializer and originating import
  for (const [exportName, importedName, moduleName] of aliases) {
    const declaration = declarations.get(exportName);
    const initializer = declaration?.initializer;
    // reject copied, invoked, or transformed authorities
    if (!initializer || !ts.isIdentifier(initializer) || initializer.text !== importedName) {
      throw new BackendOperationsGenerationError(
        `${exportName}: must alias ${importedName} directly`
      );
    }
    const imported = imports.get(importedName);
    // reject a moved or renamed authority source
    if (
      !imported ||
      imported.imported !== importedName ||
      imported.module !== moduleName
    ) {
      throw new BackendOperationsGenerationError(
        `${exportName}: authority import drifted`
      );
    }
  }
}

// extract compiler-checked literal exports and metadata
function extractContract(sourceText) {
  const { program, sourceFile } = createCompiler(sourceText);
  const checker = program.getTypeChecker();
  const moduleSymbol = checker.getSymbolAtLocation(sourceFile);
  // require a module symbol for exhaustive export checks
  if (!moduleSymbol) {
    throw new BackendOperationsGenerationError("backend operations is not a module");
  }
  const exported = new Set(
    checker.getExportsOfModule(moduleSymbol).map((symbol) => symbol.name)
  );
  // reject every unclassified added or removed export
  if (
    JSON.stringify([...exported].sort()) !==
    JSON.stringify([...EXPECTED_EXPORTS].sort())
  ) {
    throw new BackendOperationsGenerationError(
      `backend operations exports drifted; received ${[...exported].sort().join(", ")}`
    );
  }
  validateTypeDeclarations(sourceFile);
  const declarations = new Map();
  // collect every variable declaration once
  for (const statement of sourceFile.statements) {
    // ignore non-variable statements
    if (!ts.isVariableStatement(statement)) {
      continue;
    }
    for (const declaration of statement.declarationList.declarations) {
      // reject destructured exported runtime authority
      if (!ts.isIdentifier(declaration.name)) {
        throw new BackendOperationsGenerationError(
          "destructured backend operation declarations are unsupported"
        );
      }
      declarations.set(declaration.name.text, declaration);
    }
  }
  validateAuthorityAliases(sourceFile, declarations);
  const literalNames = [
    "BACKEND_OPERATIONS_FORMAT_VERSION",
    "BACKEND_OPERATIONS_MANIFEST_VERSION",
    "BACKEND_OPERATIONS_SEMANTIC_HASH",
    "backendBootJobSelectors",
    "backendHttpOperations",
    "backendJobDefinitions",
    "backendJobInvocations",
    "backendOperationsDiscovery",
    "backendP1Compatibility",
    "backendPublicApiEffectReferences",
    "backendRouteGuards",
    "backendRuntimeSemantics",
  ];
  const values = {};
  // evaluate every admitted literal export directly from its declaration
  for (const name of literalNames) {
    const declaration = declarations.get(name);
    // reject a missing initializer
    if (!declaration?.initializer) {
      throw new BackendOperationsGenerationError(`${name}: missing initializer`);
    }
    values[name] = evaluateLiteral(declaration.initializer, name);
  }
  validateEffectReferences(values.backendPublicApiEffectReferences);
  validateHttpOperations(values.backendHttpOperations);
  validateRouteGuards(values.backendRouteGuards);
  validateJobDefinitions(values.backendJobDefinitions);
  validateJobInvocations(values.backendJobInvocations);
  validateBootSelectors(values.backendBootJobSelectors);
  validateClosedMetadata(values);
  expectString(
    values.BACKEND_OPERATIONS_FORMAT_VERSION,
    "BACKEND_OPERATIONS_FORMAT_VERSION"
  );
  const semanticHash = expectString(
    values.BACKEND_OPERATIONS_SEMANTIC_HASH,
    "BACKEND_OPERATIONS_SEMANTIC_HASH"
  );
  // reject malformed semantic hashes
  if (!/^[0-9a-f]{64}$/.test(semanticHash)) {
    throw new BackendOperationsGenerationError(
      "BACKEND_OPERATIONS_SEMANTIC_HASH: expected lowercase sha256"
    );
  }
  // bind manifest version to the exact semantic hash
  if (values.BACKEND_OPERATIONS_MANIFEST_VERSION !== `p2-${semanticHash}`) {
    throw new BackendOperationsGenerationError(
      "BACKEND_OPERATIONS_MANIFEST_VERSION must equal p2-<semantic hash>"
    );
  }
  return values;
}

// encode one rust string literal
function rustString(value) {
  return JSON.stringify(value).replace(
    /\\u([0-9a-fA-F]{4})/g,
    (_match, digits) => `\\u{${digits}}`
  );
}

// encode one optional static string slice
function rustOptionalSlice(value) {
  // preserve absent optional fields as None
  if (value === undefined) {
    return "None";
  }
  return `Some(&[${value.map(rustString).join(", ")}])`;
}

// encode one static string slice
function rustSlice(value) {
  return `&[${value.map(rustString).join(", ")}]`;
}

// convert one closed source spelling to a rust variant
function rustVariant(value) {
  const pieces = value.split(/[^A-Za-z0-9]+/).filter(Boolean);
  // reject empty enum spellings
  if (pieces.length === 0) {
    throw new BackendOperationsGenerationError(
      `cannot derive rust variant from ${value}`
    );
  }
  return pieces
    .map((piece) => `${piece[0].toUpperCase()}${piece.slice(1)}`)
    .join("");
}

// encode deterministic canonical json without evaluating it in rust
function rustJson(value) {
  const json = JSON.stringify(value, null, 2);
  let hashes = "#";
  // choose the shortest raw delimiter absent from canonical json
  while (json.includes(`"${hashes}`)) {
    hashes += "#";
  }
  return `r${hashes}"${json}"${hashes}`;
}

// format generated source through the installed rust formatter
function formatRust(source) {
  const result = spawnSync(
    "rustfmt",
    ["--edition", "2024", "--emit", "stdout"],
    { encoding: "utf8", input: source, maxBuffer: 16 * 1024 * 1024 }
  );
  // reject formatter launch failure
  if (result.error) {
    throw new BackendOperationsGenerationError(
      `rustfmt failed: ${result.error.message}`
    );
  }
  // reject invalid emitted rust
  if (result.status !== 0) {
    throw new BackendOperationsGenerationError(
      `rustfmt rejected generated backend operations: ${result.stderr.trim()}`
    );
  }
  return result.stdout;
}

// render one common invocation field set
function renderInvocationFields(value) {
  return `
            cadence: ${rustString(value.cadence)},
            environment: BackendRuntimeEnvironment::${rustVariant(value.environment)},
            id: ${rustString(value.id)},
            mode: ${rustString(value.mode)},
            operation_id: ${rustString(value.operationId)},
            source: ${rustString(value.source)},
            timezone: ${rustString(value.timezone)},`;
}

// generate the dependency-free rust operation contract
export function generateBackendOperationsContract({ sourceText } = {}) {
  const canonical = sourceText ?? fs.readFileSync(DEFAULT_SOURCE, "utf8");
  const values = extractContract(canonical);
  const effectReferences = values.backendPublicApiEffectReferences
    .map(
      (value) => `    BackendPublicApiEffectReference {
        effect_ids: ${rustSlice(value.effectIds)},
        operation_id: ${rustString(value.operationId)},
    },`
    )
    .join("\n");
  const httpOperations = values.backendHttpOperations
    .map(
      (value) => `    BackendHttpOperation {
        auth: ${rustString(value.auth)},
        body: ${rustString(value.body)},
        effect_evidence: ${rustOptionalSlice(value.effectEvidence)},
        effect_ids: ${rustSlice(value.effectIds)},
        effect_scope: ${rustString(value.effectScope)},
        environment: BackendRuntimeEnvironment::${rustVariant(value.environment)},
        handler_chain: ${rustOptionalSlice(value.handlerChain)},
        id: ${rustString(value.id)},
        implicit_head: ${value.implicitHead},
        input_type: ${rustString(value.inputType)},
        methods: ${rustSlice(value.methods)},
        order: ${Number.isInteger(value.order) ? `${value.order}.0` : value.order},
        output_type: ${rustString(value.outputType)},
        path: ${rustString(value.path)},
        policy: ${rustSlice(value.policy)},
        source: ${rustString(value.source)},
        status: BackendHttpOperationStatus::InventoriedCurrentNodeBehavior,
        surface: ${rustString(value.surface)},
    },`
    )
    .join("\n");
  const routeGuards = values.backendRouteGuards
    .map(
      (value) => `    BackendRouteGuard {
        id: ${rustString(value.id)},
        environment: BackendRuntimeEnvironment::${rustVariant(value.environment)},
        path_prefix: ${rustString(value.pathPrefix)},
        admitted_methods: ${rustSlice(value.admittedMethods)},
        rejection: BackendRouteGuardRejection {
            status: ${value.rejection.status},
            body: ${rustString(value.rejection.body)},
            stage: ${rustString(value.rejection.stage)},
        },
        effect_ids: ${rustSlice(value.effectIds)},
        source: BackendRouteGuardSource {
            file: ${rustString(value.source.file)},
            receiver: ${rustString(value.source.receiver)},
            handler_expressions_sha256: ${rustString(value.source.handlerExpressionsSha256)},
            api_mount_handler_expressions_sha256: ${rustString(value.source.apiMountHandlerExpressionsSha256)},
        },
        blocked_declarations: &[${value.blockedDeclarations
          .map(
            (blocked) => `BackendBlockedRouteDeclaration {
                method: ${rustString(blocked.method)},
                path: ${rustString(blocked.path)},
            }`
          )
          .join(",")}],
    },`
    )
    .join("\n");
  const jobDefinitions = values.backendJobDefinitions
    .map(
      (value) => `    BackendJobDefinition {
        effect_ids: ${rustSlice(value.effectIds)},
        id: ${rustString(value.id)},
        lease: ${rustString(value.lease)},
        notifications: ${rustString(value.notifications)},
        registry_operation: ${value.registryOperation === undefined ? "None" : `Some(${rustString(value.registryOperation)})`},
        retry: ${rustString(value.retry)},
        shutdown: ${rustString(value.shutdown)},
        source: ${rustString(value.source)},
    },`
    )
    .join("\n");
  const invocations = values.backendJobInvocations
    .map((value) => {
      // render discriminated selectors only on boot variants
      if (BOOT_KINDS.has(value.kind)) {
        return `    BackendJobInvocation::Boot(BackendBootJobInvocation {${renderInvocationFields(value)}
            kind: BackendBootJobInvocationKind::${rustVariant(value.kind)},
            entrypoint_selector: BackendJobEntrypointSelector::${rustVariant(value.entrypointSelector)},
            configuration_selector: BackendJobConfigurationSelector::${rustVariant(value.configurationSelector)},
            startup_sources: ${rustOptionalSlice(value.startupSources)},
        }),`;
      }
      return `    BackendJobInvocation::Request(BackendRequestJobInvocation {${renderInvocationFields(value)}
            kind: BackendRequestJobInvocationKind::${rustVariant(value.kind)},
        }),`;
    })
    .join("\n");
  const configurationSelectors = Object.entries(
    values.backendBootJobSelectors.configuration
  )
    .map(
      ([selector, requirements]) => `    BackendJobConfigurationSelectorDefinition {
        selector: BackendJobConfigurationSelector::${rustVariant(selector)},
        required_environment: ${rustSlice(requirements)},
    },`
    )
    .join("\n");
  const entrypointSelectors = Object.entries(values.backendBootJobSelectors.entrypoint)
    .map(
      ([selector, entrypoints]) => `    BackendJobEntrypointSelectorDefinition {
        selector: BackendJobEntrypointSelector::${rustVariant(selector)},
        entrypoints: ${rustSlice(entrypoints)},
    },`
    )
    .join("\n");
  const source = `// @generated by rust/tools/generate-backend-operations-contract.mjs; do not edit.

pub const BACKEND_OPERATIONS_SOURCE_SHA256: &str = ${rustString(sha256(canonical))};
pub const BACKEND_OPERATIONS_FORMAT_VERSION: &str = ${rustString(values.BACKEND_OPERATIONS_FORMAT_VERSION)};
pub const BACKEND_OPERATIONS_SEMANTIC_HASH: &str = ${rustString(values.BACKEND_OPERATIONS_SEMANTIC_HASH)};
pub const BACKEND_OPERATIONS_MANIFEST_VERSION: &str = ${rustString(values.BACKEND_OPERATIONS_MANIFEST_VERSION)};
pub const BACKEND_PUBLIC_API_OPERATIONS_AUTHORITY: &str = "shared/contracts/publicApiOperations.ts:publicApiOperations";
pub const BACKEND_PUBLIC_SSR_ROUTE_MANIFEST_AUTHORITY: &str = "shared/lib/ssrRoutes.ts:PUBLIC_SSR_ROUTE_MANIFEST";
pub const BACKEND_HTTP_OPERATION_COUNT: usize = ${values.backendHttpOperations.length};
pub const BACKEND_JOB_DEFINITION_COUNT: usize = ${values.backendJobDefinitions.length};
pub const BACKEND_JOB_INVOCATION_COUNT: usize = ${values.backendJobInvocations.length};
pub const BACKEND_PUBLIC_API_EFFECT_REFERENCE_COUNT: usize = ${values.backendPublicApiEffectReferences.length};
pub const BACKEND_ROUTE_GUARD_COUNT: usize = ${values.backendRouteGuards.length};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum BackendRuntimeEnvironment {
    All,
    Development,
    Production,
    Test,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum BackendHttpOperationStatus {
    InventoriedCurrentNodeBehavior,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct BackendHttpOperation {
    pub auth: &'static str,
    pub body: &'static str,
    pub effect_evidence: Option<&'static [&'static str]>,
    pub effect_ids: &'static [&'static str],
    pub effect_scope: &'static str,
    pub environment: BackendRuntimeEnvironment,
    pub handler_chain: Option<&'static [&'static str]>,
    pub id: &'static str,
    pub implicit_head: bool,
    pub input_type: &'static str,
    pub methods: &'static [&'static str],
    pub order: f64,
    pub output_type: &'static str,
    pub path: &'static str,
    pub policy: &'static [&'static str],
    pub source: &'static str,
    pub status: BackendHttpOperationStatus,
    pub surface: &'static str,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct BackendPublicApiEffectReference {
    pub effect_ids: &'static [&'static str],
    pub operation_id: &'static str,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct BackendRouteGuardRejection {
    pub status: u16,
    pub body: &'static str,
    pub stage: &'static str,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct BackendRouteGuardSource {
    pub file: &'static str,
    pub receiver: &'static str,
    pub handler_expressions_sha256: &'static str,
    pub api_mount_handler_expressions_sha256: &'static str,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct BackendBlockedRouteDeclaration {
    pub method: &'static str,
    pub path: &'static str,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct BackendRouteGuard {
    pub id: &'static str,
    pub environment: BackendRuntimeEnvironment,
    pub path_prefix: &'static str,
    pub admitted_methods: &'static [&'static str],
    pub rejection: BackendRouteGuardRejection,
    pub effect_ids: &'static [&'static str],
    pub source: BackendRouteGuardSource,
    pub blocked_declarations: &'static [BackendBlockedRouteDeclaration],
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct BackendJobDefinition {
    pub effect_ids: &'static [&'static str],
    pub id: &'static str,
    pub lease: &'static str,
    pub notifications: &'static str,
    pub registry_operation: Option<&'static str>,
    pub retry: &'static str,
    pub shutdown: &'static str,
    pub source: &'static str,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum BackendJobEntrypointSelector {
    AllWebEntrypoints,
    ProductionEntrypoint,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum BackendJobConfigurationSelector {
    None,
    GoogleMonitoringAllThreeTruthy,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum BackendBootJobInvocationKind {
    Startup,
    DeferredStartup,
    Scheduled,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum BackendRequestJobInvocationKind {
    AdminRequest,
    DeferredRequest,
    NestedBestEffort,
    NestedNotification,
    Request,
    RequestNotification,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct BackendBootJobInvocation {
    pub cadence: &'static str,
    pub environment: BackendRuntimeEnvironment,
    pub id: &'static str,
    pub mode: &'static str,
    pub operation_id: &'static str,
    pub source: &'static str,
    pub timezone: &'static str,
    pub kind: BackendBootJobInvocationKind,
    pub entrypoint_selector: BackendJobEntrypointSelector,
    pub configuration_selector: BackendJobConfigurationSelector,
    pub startup_sources: Option<&'static [&'static str]>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct BackendRequestJobInvocation {
    pub cadence: &'static str,
    pub environment: BackendRuntimeEnvironment,
    pub id: &'static str,
    pub mode: &'static str,
    pub operation_id: &'static str,
    pub source: &'static str,
    pub timezone: &'static str,
    pub kind: BackendRequestJobInvocationKind,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum BackendJobInvocation {
    Boot(BackendBootJobInvocation),
    Request(BackendRequestJobInvocation),
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct BackendJobConfigurationSelectorDefinition {
    pub selector: BackendJobConfigurationSelector,
    pub required_environment: &'static [&'static str],
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct BackendJobEntrypointSelectorDefinition {
    pub selector: BackendJobEntrypointSelector,
    pub entrypoints: &'static [&'static str],
}

pub const BACKEND_PUBLIC_API_EFFECT_REFERENCES: &[BackendPublicApiEffectReference] = &[
${effectReferences}
];

pub const BACKEND_HTTP_OPERATIONS: &[BackendHttpOperation] = &[
${httpOperations}
];

pub const BACKEND_ROUTE_GUARDS: &[BackendRouteGuard] = &[
${routeGuards}
];

pub const BACKEND_JOB_DEFINITIONS: &[BackendJobDefinition] = &[
${jobDefinitions}
];

pub const BACKEND_JOB_INVOCATIONS: &[BackendJobInvocation] = &[
${invocations}
];

pub const BACKEND_JOB_CONFIGURATION_SELECTORS: &[BackendJobConfigurationSelectorDefinition] = &[
${configurationSelectors}
];

pub const BACKEND_JOB_ENTRYPOINT_SELECTORS: &[BackendJobEntrypointSelectorDefinition] = &[
${entrypointSelectors}
];

pub const BACKEND_BOOT_JOB_SELECTORS_JSON: &str = ${rustJson(values.backendBootJobSelectors)};
pub const BACKEND_RUNTIME_SEMANTICS_JSON: &str = ${rustJson(values.backendRuntimeSemantics)};
pub const BACKEND_P1_COMPATIBILITY_JSON: &str = ${rustJson(values.backendP1Compatibility)};
pub const BACKEND_OPERATIONS_DISCOVERY_JSON: &str = ${rustJson(values.backendOperationsDiscovery)};
`;
  return formatRust(source);
}

// execute the explicit check, stdout, or write command
function main(args) {
  const mode = args[0] ?? "--check";
  // reject ambiguous or unsupported commands
  if (args.length > 1 || !["--check", "--stdout", "--write"].includes(mode)) {
    throw new BackendOperationsGenerationError(
      "usage: generate-backend-operations-contract.mjs [--check|--stdout|--write]"
    );
  }
  const source = generateBackendOperationsContract();
  // present output without repository mutation
  if (mode === "--stdout") {
    process.stdout.write(source);
    return;
  }
  // compare the exact generated artifact in check mode
  if (mode === "--check") {
    // reject absent or stale generated state
    if (!fs.existsSync(DEFAULT_OUTPUT) || fs.readFileSync(DEFAULT_OUTPUT, "utf8") !== source) {
      throw new BackendOperationsGenerationError(
        "backend operations contract is stale; run generate-backend-operations-contract.mjs --write"
      );
    }
  } else {
    const temporary = `${DEFAULT_OUTPUT}.${process.pid}.tmp`;
    fs.writeFileSync(temporary, source, { flag: "wx" });
    fs.renameSync(temporary, DEFAULT_OUTPUT);
  }
  process.stdout.write(
    `Rust backend operations contract ${mode === "--check" ? "is current" : `wrote ${path.basename(DEFAULT_OUTPUT)}`}\n`
  );
}

const isDirect =
  process.argv[1] !== undefined &&
  path.resolve(process.argv[1]) === fileURLToPath(import.meta.url);
// run cli behavior only for direct execution
if (isDirect) {
  try {
    main(process.argv.slice(2));
  } catch (error) {
    process.stderr.write(`generate-backend-operations-contract: ${error.message}\n`);
    process.exitCode = 1;
  }
}
