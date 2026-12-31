#!/usr/bin/env node

import crypto from "node:crypto";
import { spawnSync } from "node:child_process";
import fs from "node:fs";
import path from "node:path";
import process from "node:process";
import { fileURLToPath, pathToFileURL } from "node:url";
import ts from "typescript";

import {
  ACCOUNT_EMAIL_VERIFICATION_SCHEMA_FILE,
  accountEmailVerificationSchemaInitializer,
} from "../../scripts/public-api-schema-authority.mjs";

const ROOT = path.resolve(
  path.dirname(fileURLToPath(import.meta.url)),
  "../.."
);
const SOURCE = "shared/contracts/publicApiOperations.ts";
const JSON_SOURCE = "shared/contracts/json.ts";
const SCHEMA_SOURCE = `shared/contracts/${ACCOUNT_EMAIL_VERIFICATION_SCHEMA_FILE}`;
const OUTPUT = "rust/src/contract/generated_public_api_operations.rs";
const JSON_FIELDS = [
  "requestExample",
  "requestSchema",
  "responseExample",
  "responseSchema",
];

const TYPE_BINDINGS = Object.freeze([
  { name: "PublicApiAuthClass", kind: "string-union" },
  { name: "PublicApiCacheClass", kind: "string-union" },
  { name: "PublicApiOperation", kind: "interface" },
  { name: "PublicApiRateClass", kind: "string-union" },
]);

const COLLECTION_BINDINGS = Object.freeze([
  {
    name: "advertisedPublicApiOperations",
    rustSymbol: "ADVERTISED_PUBLIC_API_OPERATIONS",
    flag: "advertiseInLlms",
  },
  {
    name: "dataSourcesPublicApiOperations",
    rustSymbol: "DATA_SOURCES_PUBLIC_API_OPERATIONS",
    flag: "documentInDataSources",
  },
  {
    name: "openApiOperations",
    rustSymbol: "OPEN_API_OPERATIONS",
    flag: "includeInOpenApi",
  },
]);

// expose exact source-to-symbol ownership to the coverage registry
export const PUBLIC_API_OPERATION_BINDINGS = Object.freeze([
  ...TYPE_BINDINGS.map(({ name, kind }) => ({
    path: SOURCE,
    name,
    rustSymbol: name,
    kind,
  })),
  {
    path: SOURCE,
    name: "publicApiOperations",
    rustSymbol: "PUBLIC_API_OPERATIONS",
    kind: "canonical-static-collection",
  },
  ...COLLECTION_BINDINGS.map(({ name, rustSymbol }) => ({
    path: SOURCE,
    name,
    rustSymbol,
    kind: "derived-static-collection",
  })),
]);

// report one stable fail-closed generation error
class GenerationError extends Error {
  constructor(message) {
    super(message);
    this.name = "GenerationError";
  }
}

// hash exact source bytes for generated identity
function sha256(value) {
  return crypto.createHash("sha256").update(value).digest("hex");
}

// reject source shapes that cannot be represented exactly
function requireShape(condition, sourceId, detail) {
  // fail closed on unsupported source authority
  if (!condition) {
    throw new GenerationError(`${sourceId}: ${detail}`);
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

// remove only type-level wrappers that preserve the literal value
function unwrapExpression(node) {
  let current = node;
  // retain literal semantics while removing type-only syntax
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

// build one compiler authority while overriding both owned source inputs
function compilerAuthority(root, readFile) {
  const sourcePath = path.join(root, SOURCE);
  const jsonPath = path.join(root, JSON_SOURCE);
  const schemaPath = path.join(root, SCHEMA_SOURCE);
  const sourceTexts = new Map([
    [sourcePath, readFile(sourcePath)],
    [jsonPath, readFile(jsonPath)],
    [schemaPath, readFile(schemaPath)],
  ]);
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
  // serve mutation bytes only for exact canonical sources
  host.readFile = (filename) =>
    sourceTexts.get(path.resolve(filename)) ?? defaultReadFile(filename);
  const program = ts.createProgram({
    host,
    options,
    rootNames: [sourcePath, jsonPath],
  });
  const source = program.getSourceFile(sourcePath);
  const jsonSource = program.getSourceFile(jsonPath);
  requireShape(source, SOURCE, "compiler did not load source");
  requireShape(jsonSource, JSON_SOURCE, "compiler did not load source");
  const ownedFiles = new Set([sourcePath, jsonPath, schemaPath]);
  const diagnostics = ts
    .getPreEmitDiagnostics(program)
    .filter((diagnostic) => ownedFiles.has(diagnostic.file?.fileName));
  requireShape(
    diagnostics.length === 0,
    SOURCE,
    diagnostics
      .map((diagnostic) =>
        ts.flattenDiagnosticMessageText(diagnostic.messageText, "\n")
      )
      .join("; ")
  );
  return {
    checker: program.getTypeChecker(),
    jsonSource,
    jsonText: sourceTexts.get(jsonPath),
    schemaText: sourceTexts.get(schemaPath),
    source,
    text: sourceTexts.get(sourcePath),
  };
}

// enumerate exact compiler exports for the canonical module
function moduleExports(
  authority,
  source = authority.source,
  sourceId = SOURCE
) {
  const symbol = authority.checker.getSymbolAtLocation(source) ?? source.symbol;
  requireShape(symbol, sourceId, "compiler did not create module symbol");
  return new Map(
    authority.checker
      .getExportsOfModule(symbol)
      .map((item) => [item.name, item])
  );
}

// obtain one unique direct exported type declaration
function typeDeclaration(source, name, sourceId = SOURCE) {
  const matches = [];
  // inspect every canonical top-level statement
  for (const statement of source.statements) {
    // retain one matching exported type declaration
    if (
      exported(statement) &&
      (ts.isTypeAliasDeclaration(statement) ||
        ts.isInterfaceDeclaration(statement)) &&
      statement.name.text === name
    ) {
      matches.push(statement);
    }
  }
  requireShape(
    matches.length === 1,
    `${sourceId}#${name}`,
    "expected exactly one direct exported type declaration"
  );
  return matches[0];
}

// obtain one unique direct exported const declaration
function valueDeclaration(source, name) {
  const matches = [];
  // inspect every exported variable statement
  for (const statement of source.statements) {
    // skip non-exported and non-variable statements
    if (!exported(statement) || !ts.isVariableStatement(statement)) {
      continue;
    }
    requireShape(
      (statement.declarationList.flags & ts.NodeFlags.Const) !== 0,
      `${SOURCE}#${name}`,
      "expected const authority"
    );
    // inspect every declaration in the exported const statement
    for (const declaration of statement.declarationList.declarations) {
      // retain one exact named value
      if (ts.isIdentifier(declaration.name) && declaration.name.text === name) {
        matches.push(declaration);
      }
    }
  }
  requireShape(
    matches.length === 1 && matches[0].initializer,
    `${SOURCE}#${name}`,
    "expected exactly one initialized exported const"
  );
  return matches[0];
}

// convert one source token into a stable Rust variant identifier
function rustVariant(value, sourceId) {
  const words = value
    .replace(/([a-z0-9])([A-Z])/g, "$1 $2")
    .split(/[^A-Za-z0-9]+/u)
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

// convert one source property into a stable Rust field identifier
function rustField(value, sourceId) {
  const field = value
    .replace(/([A-Z])([A-Z][a-z])/g, "$1_$2")
    .replace(/([a-z0-9])([A-Z])/g, "$1_$2")
    .toLowerCase();
  requireShape(
    /^[a-z][a-z0-9_]*$/u.test(field),
    sourceId,
    `unsupported Rust field for ${JSON.stringify(value)}`
  );
  return field;
}

// extract one exact nonempty string-literal union
function stringUnion(node, sourceId) {
  const parts = ts.isUnionTypeNode(node) ? node.types : [node];
  requireShape(
    parts.length > 0,
    sourceId,
    "expected nonempty string literal union"
  );
  const values = parts.map((part) => {
    requireShape(
      ts.isLiteralTypeNode(part) && ts.isStringLiteral(part.literal),
      sourceId,
      "expected only string literals"
    );
    requireShape(
      /^[\x20-\x7e]+$/u.test(part.literal.text),
      sourceId,
      "unsupported string literal encoding"
    );
    return part.literal.text;
  });
  requireShape(
    new Set(values).size === values.length,
    sourceId,
    "duplicate string literal"
  );
  return values;
}

// extract a concrete exported string-union declaration
function exportedStringUnion(declaration, name) {
  const sourceId = `${SOURCE}#${name}`;
  requireShape(
    ts.isTypeAliasDeclaration(declaration) &&
      !declaration.typeParameters?.length,
    sourceId,
    "expected concrete type alias"
  );
  return stringUnion(declaration.type, sourceId);
}

// render one exact literal enum with stable source ordering
function renderStringEnum(name, values) {
  const sourceId = `${SOURCE}#${name}`;
  const variants = values.map((value) => ({
    name: rustVariant(value, sourceId),
    value,
  }));
  requireShape(
    new Set(variants.map(({ name: variant }) => variant)).size ===
      variants.length,
    sourceId,
    "multiple literals map to one Rust variant"
  );
  return [
    "#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]",
    `pub enum ${name} {`,
    ...variants.map(({ name: variant }) => `    ${variant},`),
    "}",
    "",
    `impl ${name} {`,
    "    /// return the canonical TypeScript literal.",
    "    pub const fn as_str(self) -> &'static str {",
    "        match self {",
    ...variants.map(
      ({ name: variant, value }) =>
        `            Self::${variant} => ${JSON.stringify(value)},`
    ),
    "        }",
    "    }",
    "}",
  ];
}

// extract interface fields and preserve source order and optionality
function interfaceFields(declaration) {
  const sourceId = `${SOURCE}#PublicApiOperation`;
  requireShape(
    ts.isInterfaceDeclaration(declaration) &&
      !declaration.heritageClauses?.length &&
      !declaration.typeParameters?.length &&
      declaration.members.length > 0,
    sourceId,
    "expected concrete nonempty interface"
  );
  const fields = declaration.members.map((member) => {
    requireShape(
      ts.isPropertySignature(member) &&
        ts.isIdentifier(member.name) &&
        member.type &&
        !member.modifiers?.length,
      sourceId,
      "expected only named typed properties"
    );
    return {
      name: member.name.text,
      optional: Boolean(member.questionToken),
      type: member.type,
    };
  });
  requireShape(
    new Set(fields.map(({ name }) => name)).size === fields.length,
    sourceId,
    "duplicate property"
  );
  return fields;
}

// prove one named type reference resolves to one exact declaration
function requireExactReference(authority, node, name, declaration, sourceId) {
  requireShape(
    ts.isTypeReferenceNode(node) &&
      ts.isIdentifier(node.typeName) &&
      node.typeName.text === name &&
      !node.typeArguments?.length,
    sourceId,
    `expected ${name} type reference`
  );
  let symbol = authority.checker.getSymbolAtLocation(node.typeName);
  // resolve imported aliases before comparing exact declarations
  if (symbol?.flags & ts.SymbolFlags.Alias) {
    symbol = authority.checker.getAliasedSymbol(symbol);
  }
  requireShape(
    symbol?.declarations?.length === 1 &&
      symbol.declarations[0] === declaration,
    sourceId,
    `does not resolve to direct ${name} authority`
  );
}

// validate the direct recursive shared JSON declarations without widening
function validateJsonContract(authority) {
  const exports = moduleExports(authority, authority.jsonSource, JSON_SOURCE);
  requireShape(
    [...exports.keys()].sort().join("\0") ===
      ["JsonObject", "JsonScalar", "JsonValue"].sort().join("\0"),
    JSON_SOURCE,
    "expected exact direct JSON exports"
  );
  const scalar = typeDeclaration(
    authority.jsonSource,
    "JsonScalar",
    JSON_SOURCE
  );
  const value = typeDeclaration(authority.jsonSource, "JsonValue", JSON_SOURCE);
  const object = typeDeclaration(
    authority.jsonSource,
    "JsonObject",
    JSON_SOURCE
  );
  requireShape(
    ts.isTypeAliasDeclaration(scalar) &&
      !scalar.typeParameters?.length &&
      ts.isUnionTypeNode(scalar.type) &&
      scalar.type.types.length === 4 &&
      scalar.type.types[0].kind === ts.SyntaxKind.BooleanKeyword &&
      ts.isLiteralTypeNode(scalar.type.types[1]) &&
      scalar.type.types[1].literal.kind === ts.SyntaxKind.NullKeyword &&
      scalar.type.types[2].kind === ts.SyntaxKind.NumberKeyword &&
      scalar.type.types[3].kind === ts.SyntaxKind.StringKeyword,
    `${JSON_SOURCE}#JsonScalar`,
    "expected boolean | null | number | string"
  );
  requireShape(
    ts.isTypeAliasDeclaration(value) &&
      !value.typeParameters?.length &&
      ts.isUnionTypeNode(value.type) &&
      value.type.types.length === 3,
    `${JSON_SOURCE}#JsonValue`,
    "expected JsonScalar | JsonValue[] | JsonObject"
  );
  requireExactReference(
    authority,
    value.type.types[0],
    "JsonScalar",
    scalar,
    `${JSON_SOURCE}#JsonValue`
  );
  requireShape(
    ts.isArrayTypeNode(value.type.types[1]),
    `${JSON_SOURCE}#JsonValue`,
    "expected recursive JsonValue array"
  );
  requireExactReference(
    authority,
    value.type.types[1].elementType,
    "JsonValue",
    value,
    `${JSON_SOURCE}#JsonValue`
  );
  requireExactReference(
    authority,
    value.type.types[2],
    "JsonObject",
    object,
    `${JSON_SOURCE}#JsonValue`
  );
  requireShape(
    ts.isInterfaceDeclaration(object) &&
      !object.heritageClauses?.length &&
      !object.typeParameters?.length &&
      object.members.length === 1 &&
      ts.isIndexSignatureDeclaration(object.members[0]) &&
      !object.members[0].modifiers?.length &&
      object.members[0].parameters.length === 1 &&
      ts.isIdentifier(object.members[0].parameters[0].name) &&
      object.members[0].parameters[0].type?.kind ===
        ts.SyntaxKind.StringKeyword &&
      !object.members[0].parameters[0].modifiers?.length &&
      !object.members[0].parameters[0].questionToken &&
      !object.members[0].parameters[0].dotDotDotToken &&
      !object.members[0].parameters[0].initializer &&
      object.members[0].type,
    `${JSON_SOURCE}#JsonObject`,
    "expected one mutable string index signature"
  );
  requireExactReference(
    authority,
    object.members[0].type,
    "JsonValue",
    value,
    `${JSON_SOURCE}#JsonObject`
  );
  return { object, scalar, value };
}

// prove all structured metadata uses the exact direct shared JsonObject authority
function validateJsonObjectAuthority(authority, fields, jsonDeclarations) {
  // check required field identity even when no rows use the field
  for (const name of JSON_FIELDS) {
    const field = fields.find((candidate) => candidate.name === name);
    const sourceId = `${SOURCE}#PublicApiOperation.${name}`;
    requireShape(field, sourceId, `missing ${name} field`);
    requireExactReference(
      authority,
      field.type,
      "JsonObject",
      jsonDeclarations.object,
      sourceId
    );
  }
}

// derive helper enum names for interface-local literal unions
function inlineEnumName(fieldName) {
  const names = new Map([
    ["featureGate", "PublicApiFeatureGate"],
    ["method", "PublicApiMethod"],
    ["responseClass", "PublicApiResponseClass"],
  ]);
  const name = names.get(fieldName);
  requireShape(
    name,
    `${SOURCE}#PublicApiOperation.${fieldName}`,
    "unsupported inline literal union"
  );
  return name;
}

// map one interface type to a concrete non-opaque Rust carrier
function rustFieldType(field, exportedUnions) {
  const sourceId = `${SOURCE}#PublicApiOperation.${field.name}`;
  let rust;
  // map only exact supported interface field domains
  if (field.type.kind === ts.SyntaxKind.BooleanKeyword) {
    rust = "bool";
  } else if (field.type.kind === ts.SyntaxKind.StringKeyword) {
    rust = "&'static str";
  } else if (
    field.name === "errorStatuses" &&
    ts.isTypeOperatorNode(field.type) &&
    field.type.operator === ts.SyntaxKind.ReadonlyKeyword &&
    ts.isArrayTypeNode(field.type.type) &&
    field.type.type.elementType.kind === ts.SyntaxKind.NumberKeyword
  ) {
    rust = "&'static [u16]";
  } else if (
    ts.isTypeReferenceNode(field.type) &&
    ts.isIdentifier(field.type.typeName) &&
    !field.type.typeArguments?.length &&
    exportedUnions.has(field.type.typeName.text)
  ) {
    rust = field.type.typeName.text;
  } else if (
    ts.isTypeReferenceNode(field.type) &&
    ts.isIdentifier(field.type.typeName) &&
    !field.type.typeArguments?.length &&
    field.type.typeName.text === "JsonObject"
  ) {
    rust = "PublicApiJsonObject";
  } else if (
    ts.isUnionTypeNode(field.type) ||
    (ts.isLiteralTypeNode(field.type) && ts.isStringLiteral(field.type.literal))
  ) {
    stringUnion(field.type, sourceId);
    rust = inlineEnumName(field.name);
  } else {
    throw new GenerationError(`${sourceId}: unsupported interface field type`);
  }
  return field.optional ? `Option<${rust}>` : rust;
}

// render the source-owned public operation interface
function renderOperationInterface(fields, exportedUnions) {
  const sourceId = `${SOURCE}#PublicApiOperation`;
  const rendered = fields.map((field) => ({
    name: rustField(field.name, sourceId),
    type: rustFieldType(field, exportedUnions),
  }));
  requireShape(
    new Set(rendered.map(({ name }) => name)).size === rendered.length,
    sourceId,
    "multiple properties map to one Rust field"
  );
  return [
    "#[derive(Clone, Copy, Debug, PartialEq)]",
    "pub struct PublicApiOperation {",
    ...rendered.map(({ name, type }) => `    pub ${name}: ${type},`),
    "}",
  ];
}

// return one static object property name
function propertyName(node, sourceId) {
  requireShape(
    ts.isIdentifier(node) || ts.isStringLiteral(node),
    sourceId,
    "computed property names are unsupported"
  );
  return node.text;
}

// evaluate one closed JSON-compatible literal without running source code
function literalValue(node, sourceId, checker) {
  const value = unwrapExpression(node);
  // read the reviewed schema initializer without executing an imported module
  if (
    /^shared\/contracts\/publicApiOperations\.ts#publicApiOperations\[\d+\]\.(?:request|response)Schema$/u.test(
      sourceId
    )
  ) {
    const initializer = accountEmailVerificationSchemaInitializer(
      checker,
      value
    );
    // keep other references subject to literal validation
    if (initializer) return literalValue(initializer, sourceId, checker);
  }
  // read string literals without coercion
  if (ts.isStringLiteral(value) || ts.isNoSubstitutionTemplateLiteral(value)) {
    return value.text;
  }
  // read finite numeric literals without coercion
  if (ts.isNumericLiteral(value)) {
    const number = Number(value.text);
    requireShape(
      Number.isFinite(number),
      sourceId,
      "non-finite number is unsupported"
    );
    return number;
  }
  // read finite negative numeric literals without execution
  if (
    ts.isPrefixUnaryExpression(value) &&
    value.operator === ts.SyntaxKind.MinusToken &&
    ts.isNumericLiteral(value.operand)
  ) {
    return -Number(value.operand.text);
  }
  // read keyword literals without coercion
  if (value.kind === ts.SyntaxKind.TrueKeyword) return true;
  if (value.kind === ts.SyntaxKind.FalseKeyword) return false;
  if (value.kind === ts.SyntaxKind.NullKeyword) return null;
  // read literal arrays recursively
  if (ts.isArrayLiteralExpression(value)) {
    return value.elements.map((element, index) =>
      literalValue(element, `${sourceId}[${index}]`, checker)
    );
  }
  // read literal objects recursively
  if (ts.isObjectLiteralExpression(value)) {
    const object = {};
    // evaluate only direct property assignments
    for (const member of value.properties) {
      requireShape(
        ts.isPropertyAssignment(member),
        sourceId,
        "spreads, methods, and shorthand properties are unsupported"
      );
      const name = propertyName(member.name, sourceId);
      requireShape(
        !Object.hasOwn(object, name),
        sourceId,
        `duplicate property ${name}`
      );
      object[name] = literalValue(
        member.initializer,
        `${sourceId}.${name}`,
        checker
      );
    }
    return object;
  }
  throw new GenerationError(
    `${sourceId}: unsupported ${ts.SyntaxKind[value.kind]} literal`
  );
}

// validate one value against an exact literal domain
function requireLiteral(value, allowed, sourceId) {
  requireShape(
    typeof value === "string" && allowed.includes(value),
    sourceId,
    `expected one of ${allowed.join(", ")}`
  );
  return value;
}

// read all source operation facts from the canonical literal array
function readOperations(declaration, fields, literalDomains, checker) {
  const sourceId = `${SOURCE}#publicApiOperations`;
  const array = unwrapExpression(declaration.initializer);
  requireShape(
    ts.isArrayLiteralExpression(array),
    sourceId,
    "expected closed literal array"
  );
  const required = new Set(
    fields.filter(({ optional }) => !optional).map(({ name }) => name)
  );
  const allowed = new Set(fields.map(({ name }) => name));
  const operations = array.elements.map((element, index) => {
    const rowId = `${sourceId}[${index}]`;
    const operation = literalValue(element, rowId, checker);
    requireShape(
      operation && !Array.isArray(operation) && typeof operation === "object",
      rowId,
      "expected operation object"
    );
    const keys = Object.keys(operation);
    requireShape(
      keys.every((key) => allowed.has(key)) &&
        [...required].every((key) => Object.hasOwn(operation, key)),
      rowId,
      "operation fields differ from PublicApiOperation"
    );
    requireLiteral(operation.auth, literalDomains.get("auth"), `${rowId}.auth`);
    requireLiteral(
      operation.cache,
      literalDomains.get("cache"),
      `${rowId}.cache`
    );
    requireLiteral(
      operation.method,
      literalDomains.get("method"),
      `${rowId}.method`
    );
    requireLiteral(operation.rate, literalDomains.get("rate"), `${rowId}.rate`);
    requireLiteral(
      operation.responseClass,
      literalDomains.get("responseClass"),
      `${rowId}.responseClass`
    );
    // validate an optional feature gate only when present
    if (operation.featureGate !== undefined) {
      requireLiteral(
        operation.featureGate,
        literalDomains.get("featureGate"),
        `${rowId}.featureGate`
      );
    }
    requireShape(
      ["advertiseInLlms", "documentInDataSources", "includeInOpenApi"].every(
        (name) => typeof operation[name] === "boolean"
      ) &&
        ["freshness", "operationId", "path", "summary"].every(
          (name) => typeof operation[name] === "string"
        ),
      rowId,
      "primitive operation field type mismatch"
    );
    // enforce the exact runtime domains for optional metadata
    for (const key of JSON_FIELDS) {
      const object = operation[key];
      requireShape(
        object === undefined ||
          (object && !Array.isArray(object) && typeof object === "object"),
        `${rowId}.${key}`,
        "expected JSON object"
      );
    }
    const statuses = operation.errorStatuses;
    requireShape(
      statuses === undefined ||
        (Array.isArray(statuses) &&
          statuses.every(
            (status) =>
              Number.isInteger(status) && status >= 400 && status <= 599
          ) &&
          new Set(statuses).size === statuses.length),
      `${rowId}.errorStatuses`,
      "expected unique HTTP error status integers"
    );
    return operation;
  });
  const identities = new Set();
  const operationIds = new Set();
  // reject ambiguous operation facts
  for (const operation of operations) {
    const identity = `${operation.method} ${operation.path}`;
    requireShape(
      !identities.has(identity) && !operationIds.has(operation.operationId),
      sourceId,
      "duplicate method/path identity or operationId"
    );
    identities.add(identity);
    operationIds.add(operation.operationId);
  }
  return operations;
}

// prove one exported filter is the reviewed source-derived collection
function validateFilter(authority, declaration, binding, publicDeclaration) {
  const sourceId = `${SOURCE}#${binding.name}`;
  const call = unwrapExpression(declaration.initializer);
  requireShape(
    ts.isCallExpression(call) &&
      ts.isPropertyAccessExpression(call.expression) &&
      call.expression.name.text === "filter" &&
      ts.isIdentifier(call.expression.expression) &&
      call.expression.expression.text === "publicApiOperations" &&
      call.arguments.length === 1 &&
      ts.isArrowFunction(call.arguments[0]),
    sourceId,
    "expected direct publicApiOperations.filter arrow"
  );
  const receiver = authority.checker.getSymbolAtLocation(
    call.expression.expression
  );
  requireShape(
    receiver?.declarations?.includes(publicDeclaration),
    sourceId,
    "filter receiver is not canonical publicApiOperations"
  );
  const arrow = call.arguments[0];
  requireShape(
    arrow.parameters.length === 1 &&
      ts.isObjectBindingPattern(arrow.parameters[0].name) &&
      arrow.parameters[0].name.elements.length === 1 &&
      ts.isIdentifier(arrow.parameters[0].name.elements[0].name) &&
      arrow.parameters[0].name.elements[0].name.text === binding.flag &&
      ts.isIdentifier(arrow.body) &&
      arrow.body.text === binding.flag,
    sourceId,
    `expected exact ${binding.flag} truthy filter`
  );
}

// encode one safe Rust string literal
function rustString(value, sourceId) {
  requireShape(
    typeof value === "string" &&
      [...value].every((character) => character.charCodeAt(0) >= 0x20),
    sourceId,
    "unsupported Rust string control byte"
  );
  return JSON.stringify(value).replace(
    /\\u([0-9a-fA-F]{4})/gu,
    (_match, digits) => `\\u{${digits}}`
  );
}

// render recursive JSON as a typed static value rather than an opaque string
function renderJsonValue(value, sourceId) {
  // preserve JSON null as its own typed variant
  if (value === null) return "PublicApiJsonValue::Null";
  // preserve JSON strings as borrowed static facts
  if (typeof value === "string") {
    return `PublicApiJsonValue::String(${rustString(value, sourceId)})`;
  }
  // preserve JSON numbers without string coercion
  if (typeof value === "number") {
    return `PublicApiJsonValue::Number(${Number.isInteger(value) ? `${value}.0` : value})`;
  }
  // preserve JSON booleans as typed facts
  if (typeof value === "boolean") {
    return `PublicApiJsonValue::Boolean(${value})`;
  }
  // preserve JSON arrays recursively
  if (Array.isArray(value)) {
    return `PublicApiJsonValue::Array(&[${value
      .map((item, index) => renderJsonValue(item, `${sourceId}[${index}]`))
      .join(", ")}])`;
  }
  return `PublicApiJsonValue::Object(${renderJsonObject(value, sourceId)})`;
}

// render one exact JSON object with stable source property order
function renderJsonObject(value, sourceId) {
  const fields = Object.entries(value).map(
    ([name, item]) =>
      `PublicApiJsonField { key: ${rustString(name, sourceId)}, value: ${renderJsonValue(item, `${sourceId}.${name}`)} }`
  );
  return `PublicApiJsonObject { fields: &[${fields.join(", ")}] }`;
}

// map one exact source literal to its generated enum variant
function enumValue(typeName, value, sourceId) {
  return `${typeName}::${rustVariant(value, sourceId)}`;
}

// render one source operation into the canonical typed fact table
function renderOperation(operation, index, inlineTypes) {
  const sourceId = `${SOURCE}#publicApiOperations[${index}]`;
  const featureGate =
    operation.featureGate === undefined
      ? "None"
      : `Some(${enumValue(inlineTypes.get("featureGate"), operation.featureGate, sourceId)})`;
  // preserve typed JSON metadata by its canonical field name
  const jsonFields = JSON_FIELDS.map(
    (key) =>
      `        ${rustField(key, sourceId)}: ${operation[key] === undefined ? "None" : `Some(${renderJsonObject(operation[key], `${sourceId}.${key}`)})`},`
  );
  return [
    "    PublicApiOperation {",
    `        advertise_in_llms: ${operation.advertiseInLlms},`,
    `        auth: ${enumValue("PublicApiAuthClass", operation.auth, sourceId)},`,
    `        cache: ${enumValue("PublicApiCacheClass", operation.cache, sourceId)},`,
    `        document_in_data_sources: ${operation.documentInDataSources},`,
    `        feature_gate: ${featureGate},`,
    `        freshness: ${rustString(operation.freshness, sourceId)},`,
    `        include_in_open_api: ${operation.includeInOpenApi},`,
    `        method: ${enumValue(inlineTypes.get("method"), operation.method, sourceId)},`,
    `        operation_id: ${rustString(operation.operationId, sourceId)},`,
    `        path: ${rustString(operation.path, sourceId)},`,
    `        rate: ${enumValue("PublicApiRateClass", operation.rate, sourceId)},`,
    ...jsonFields,
    `        response_class: ${enumValue(inlineTypes.get("responseClass"), operation.responseClass, sourceId)},`,
    `        error_statuses: ${operation.errorStatuses === undefined ? "None" : `Some(&[${operation.errorStatuses.join(", ")}])`},`,
    `        summary: ${rustString(operation.summary, sourceId)},`,
    "    },",
  ];
}

// normalize generated Rust with the repository toolchain formatter
function formatRustSource(source) {
  const result = spawnSync(
    "rustfmt",
    ["--edition", "2024", "--emit", "stdout"],
    { encoding: "utf8", input: source, maxBuffer: 4 * 1024 * 1024 }
  );
  requireShape(
    !result.error && result.status === 0,
    OUTPUT,
    result.error?.message ?? result.stderr.trim()
  );
  return result.stdout;
}

// read one compiler-validated authority for the Rust table and its alias
export function readPublicApiOperationsAuthority({ root, readFile }) {
  const authority = compilerAuthority(root, readFile);
  const jsonDeclarations = validateJsonContract(authority);
  const exports = moduleExports(authority);
  const expectedExports = [
    ...TYPE_BINDINGS.map(({ name }) => name),
    ...COLLECTION_BINDINGS.map(({ name }) => name),
    "publicApiOperations",
  ].sort();
  requireShape(
    [...exports.keys()].sort().join("\0") === expectedExports.join("\0"),
    SOURCE,
    `expected exact exports ${expectedExports.join(", ")}`
  );
  const declarations = new Map(
    TYPE_BINDINGS.map(({ name }) => [
      name,
      typeDeclaration(authority.source, name),
    ])
  );
  const exportedUnions = new Map(
    TYPE_BINDINGS.filter(({ kind }) => kind === "string-union").map(
      ({ name }) => [name, exportedStringUnion(declarations.get(name), name)]
    )
  );
  const fields = interfaceFields(declarations.get("PublicApiOperation"));
  validateJsonObjectAuthority(authority, fields, jsonDeclarations);
  const inlineTypes = new Map();
  const literalDomains = new Map([
    ["auth", exportedUnions.get("PublicApiAuthClass")],
    ["cache", exportedUnions.get("PublicApiCacheClass")],
    ["rate", exportedUnions.get("PublicApiRateClass")],
  ]);
  // bind every interface-local literal union to one generated helper enum
  for (const field of fields.filter(
    ({ type }) =>
      ts.isUnionTypeNode(type) ||
      (ts.isLiteralTypeNode(type) && ts.isStringLiteral(type.literal))
  )) {
    const name = inlineEnumName(field.name);
    const values = stringUnion(
      field.type,
      `${SOURCE}#PublicApiOperation.${field.name}`
    );
    inlineTypes.set(field.name, name);
    literalDomains.set(field.name, values);
  }
  const publicDeclaration = valueDeclaration(
    authority.source,
    "publicApiOperations"
  );
  const operations = readOperations(
    publicDeclaration,
    fields,
    literalDomains,
    authority.checker
  );
  const collections = new Map();
  // validate and derive each executable filter without executing it
  for (const binding of COLLECTION_BINDINGS) {
    const declaration = valueDeclaration(authority.source, binding.name);
    validateFilter(authority, declaration, binding, publicDeclaration);
    collections.set(
      binding.name,
      operations
        .map((operation, index) => ({ index, operation }))
        .filter(({ operation }) => operation[binding.flag])
        .map(({ index }) => index)
    );
  }
  return {
    authority,
    collections,
    exportedUnions,
    fields,
    inlineTypes,
    literalDomains,
    operations,
  };
}

// generate deterministic typed Rust from compiler-proven source facts
export function generatePublicApiOperationsContractSource({
  root = ROOT,
  readFile = (filename) => fs.readFileSync(filename, "utf8"),
} = {}) {
  const {
    authority,
    collections,
    exportedUnions,
    fields,
    inlineTypes,
    literalDomains,
    operations,
  } = readPublicApiOperationsAuthority({ root, readFile });
  const lines = [
    "// @generated by rust/tools/generate-public-api-operations-contract.mjs; do not edit.",
    "",
    `pub const PUBLIC_API_OPERATIONS_SOURCE_SHA256: &str = ${rustString(sha256(authority.text), SOURCE)};`,
    `pub const PUBLIC_API_JSON_SOURCE_SHA256: &str = ${rustString(sha256(authority.jsonText), JSON_SOURCE)};`,
    `pub const PUBLIC_API_SCHEMA_SOURCE_SHA256: &str = ${rustString(sha256(authority.schemaText), SCHEMA_SOURCE)};`,
    "",
    "#[derive(Clone, Copy, Debug, PartialEq)]",
    "pub struct PublicApiJsonObject {",
    "    pub fields: &'static [PublicApiJsonField],",
    "}",
    "",
    "#[derive(Clone, Copy, Debug, PartialEq)]",
    "pub struct PublicApiJsonField {",
    "    pub key: &'static str,",
    "    pub value: PublicApiJsonValue,",
    "}",
    "",
    "#[derive(Clone, Copy, Debug, PartialEq)]",
    "pub enum PublicApiJsonValue {",
    "    Array(&'static [PublicApiJsonValue]),",
    "    Boolean(bool),",
    "    Null,",
    "    Number(f64),",
    "    Object(PublicApiJsonObject),",
    "    String(&'static str),",
    "}",
    "",
  ];
  // emit exported source unions before dependent operation fields
  for (const { name, kind } of TYPE_BINDINGS) {
    // skip the interface until every dependent enum exists
    if (kind !== "string-union") continue;
    lines.push(
      `// Source binding: ${SOURCE}#${name}`,
      ...renderStringEnum(name, exportedUnions.get(name)),
      ""
    );
  }
  // emit each interface-local literal domain as a concrete helper enum
  for (const [fieldName, name] of inlineTypes) {
    lines.push(...renderStringEnum(name, literalDomains.get(fieldName)), "");
  }
  lines.push(
    `// Source binding: ${SOURCE}#PublicApiOperation`,
    ...renderOperationInterface(fields, new Set(exportedUnions.keys())),
    "",
    `// Source binding: ${SOURCE}#publicApiOperations`,
    `pub const PUBLIC_API_OPERATIONS: [PublicApiOperation; ${operations.length}] = [`,
    ...operations.flatMap((operation, index) =>
      renderOperation(operation, index, inlineTypes)
    ),
    "];",
    ""
  );
  // expose each exact filtered collection by reusing the canonical fact table
  for (const binding of COLLECTION_BINDINGS) {
    const indices = collections.get(binding.name);
    lines.push(
      `// Source binding: ${SOURCE}#${binding.name}`,
      `pub const ${binding.rustSymbol}: [PublicApiOperation; ${indices.length}] = [`,
      ...indices.map((index) => `    PUBLIC_API_OPERATIONS[${index}],`),
      "];",
      ""
    );
  }
  lines.push(
    "#[cfg(test)]",
    '#[path = "generated_public_api_operations_tests.rs"]',
    "mod tests;",
    ""
  );
  return formatRustSource(lines.join("\n"));
}

// compare or atomically regenerate only the owned Rust output
function main(args) {
  const mode = args[0] ?? "--check";
  requireShape(
    args.length <= 1 && ["--check", "--stdout", "--write"].includes(mode),
    "generate-public-api-operations-contract",
    "usage: [--check|--stdout|--write]"
  );
  const source = generatePublicApiOperationsContractSource();
  const destination = path.join(ROOT, OUTPUT);
  // stream source without mutating repository state
  if (mode === "--stdout") {
    process.stdout.write(source);
    return;
  }
  // compare by default and write atomically only when requested
  if (mode === "--check") {
    requireShape(
      fs.readFileSync(destination, "utf8") === source,
      OUTPUT,
      "generated output is stale"
    );
  } else {
    const temporary = `${destination}.${process.pid}.tmp`;
    fs.writeFileSync(temporary, source, { flag: "wx" });
    fs.renameSync(temporary, destination);
  }
  process.stdout.write(
    `public API operations contract ${mode === "--check" ? "is current" : "generated"}\n`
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
