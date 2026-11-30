#!/usr/bin/env node

import crypto from "node:crypto";
import fs from "node:fs";
import path from "node:path";
import process from "node:process";
import { fileURLToPath } from "node:url";

import ts from "typescript";

const REPOSITORY_ROOT = path.resolve(
  path.dirname(fileURLToPath(import.meta.url)),
  "../.."
);
const DEFAULT_SEO_PATH = path.join(REPOSITORY_ROOT, "shared/lib/seo.ts");
const DEFAULT_JSON_PATH = path.join(
  REPOSITORY_ROOT,
  "shared/contracts/json.ts"
);
const DEFAULT_OUTPUT_PATH = path.join(
  REPOSITORY_ROOT,
  "rust/src/contract/generated_seo.rs"
);
const DATA_EXPORTS = [
  "SEO_APP_NAME",
  "SEO_CONTENT_LAST_MODIFIED",
  "SEO_DEFAULT_DESCRIPTION",
  "SEO_DEFAULT_TITLE",
  "SEO_DESCRIPTION_EDITORIAL_REVIEW_LENGTH",
  "SEO_DESCRIPTION_FAILURE_LENGTH",
  "SEO_DESCRIPTION_LONG_REVIEW_NOTES",
  "SEO_DESCRIPTION_SHORT_RATIONALES",
  "SEO_DESCRIPTION_TARGET_MAX_LENGTH",
  "SEO_DESCRIPTION_TARGET_MIN_LENGTH",
  "SEO_HOW_MANY_BOATS_BASE_URL",
  "SEO_HOW_MANY_BOATS_HOST",
  "SEO_INDEXABLE_PATHS",
  "SEO_INDEXABLE_ROUTE_VIEWS",
  "SEO_ROUTE_VIEWS",
  "SeoDescriptionAuditEntry",
  "SeoDescriptionAuditResult",
  "SeoDescriptionAuditReviews",
  "SeoMetadata",
  "SeoProfile",
  "SeoTerminal",
  "SeoView",
];
const EXECUTABLE_EXPORTS = [
  "auditIndexableSeoDescriptions",
  "getDatedSeoTitle",
  "getHowManyBoatsSeoMetadata",
  "getLeaderboardsSeoMetadata",
  "getNotFoundSeoMetadata",
  "getRouteSeoMetadata",
  "getSeoMetadata",
  "getSeoProfile",
  "getSeoSchema",
  "getSeoUrl",
  "getTerminalLeaderboardSeoMetadata",
  "getTerminalSeoMetadata",
  "getVesselLeaderboardSeoMetadata",
];
const NON_TRANSPORT_EXPORTS = ["SeoRouteTerminal"];
const STRING_CONSTANTS = [
  "SEO_APP_NAME",
  "SEO_DEFAULT_DESCRIPTION",
  "SEO_DEFAULT_TITLE",
  "SEO_CONTENT_LAST_MODIFIED",
  "SEO_HOW_MANY_BOATS_BASE_URL",
  "SEO_HOW_MANY_BOATS_HOST",
];
const NUMBER_CONSTANTS = [
  "SEO_DESCRIPTION_FAILURE_LENGTH",
  "SEO_DESCRIPTION_TARGET_MIN_LENGTH",
  "SEO_DESCRIPTION_TARGET_MAX_LENGTH",
  "SEO_DESCRIPTION_EDITORIAL_REVIEW_LENGTH",
];
const REVIEW_MAP_CONSTANTS = [
  "SEO_DESCRIPTION_SHORT_RATIONALES",
  "SEO_DESCRIPTION_LONG_REVIEW_NOTES",
];
const EXPECTED_INTERFACE_FIELDS = new Map([
  [
    "SeoTerminal",
    [
      ["name", false, "string"],
      ["slug", false, "string"],
    ],
  ],
  [
    "SeoMetadata",
    [
      ["canonicalPath", false, "string"],
      ["description", false, "string"],
      ["robots", false, '"index,follow" | "noindex,follow"'],
      ["schema", false, "JsonObject"],
      ["title", false, "string"],
    ],
  ],
  [
    "SeoProfile",
    [
      ["baseUrl", true, "string"],
      ["metadata", false, "SeoMetadata"],
    ],
  ],
  [
    "SeoDescriptionAuditEntry",
    [
      ["canonicalPath", false, "string"],
      ["description", false, "string"],
    ],
  ],
  [
    "SeoDescriptionAuditResult",
    [
      ["reviewedLongUrls", false, "string[]"],
      ["shortRationaleUrls", false, "string[]"],
      ["targetUrls", false, "string[]"],
    ],
  ],
  [
    "SeoDescriptionAuditReviews",
    [
      ["longReviewNotes", true, "Readonly<Record<string, string>>"],
      ["shortRationales", true, "Readonly<Record<string, string>>"],
    ],
  ],
]);

// report one grounded source-contract failure
export class SeoContractGenerationError extends Error {
  constructor(message) {
    super(message);
    this.name = "SeoContractGenerationError";
  }
}

// hash one canonical byte sequence
function sha256(value) {
  return crypto.createHash("sha256").update(value).digest("hex");
}

// compare one declaration type without trivia differences
function normalizedTypeText(typeNode, sourceFile) {
  return typeNode
    .getText(sourceFile)
    .replace(/\s+/g, " ")
    .replace(/\s*([<>,|])\s*/g, "$1")
    .replace(/\s*\[\s*\]/g, "[]")
    .trim();
}

// normalize one expected type through the same punctuation rules
function normalizedExpectedType(value) {
  return value
    .replace(/\s+/g, " ")
    .replace(/\s*([<>,|])\s*/g, "$1")
    .replace(/\s*\[\s*\]/g, "[]")
    .trim();
}

// identify whether one declaration carries the export modifier
function isExported(node) {
  return Boolean(
    node.modifiers?.some(
      (modifier) => modifier.kind === ts.SyntaxKind.ExportKeyword
    )
  );
}

// return one stable identifier name
function identifierName(node, label) {
  // reject binding patterns and computed identities
  if (!ts.isIdentifier(node)) {
    throw new SeoContractGenerationError(`${label}: expected an identifier`);
  }
  return node.text;
}

// return one stable interface property name
function propertyName(node, label) {
  // accept only noncomputed source keys
  if (ts.isIdentifier(node) || ts.isStringLiteral(node)) {
    return node.text;
  }
  throw new SeoContractGenerationError(
    `${label}: computed property is unsupported`
  );
}

// remove type-only expression wrappers without evaluating code
function unwrapLiteralExpression(node) {
  let current = node;
  // unwrap only syntax that cannot execute application behavior
  while (
    ts.isParenthesizedExpression(current) ||
    ts.isAsExpression(current) ||
    ts.isSatisfiesExpression(current)
  ) {
    current = current.expression;
  }
  return current;
}

// return one literal string without executing the source module
function literalString(node, label) {
  const current = unwrapLiteralExpression(node);
  // require a direct literal rather than constant folding expressions
  if (
    !ts.isStringLiteral(current) &&
    !ts.isNoSubstitutionTemplateLiteral(current)
  ) {
    throw new SeoContractGenerationError(`${label}: expected a string literal`);
  }
  return current.text;
}

// return one finite safe integer literal without evaluating expressions
function literalNumber(node, label) {
  const current = unwrapLiteralExpression(node);
  // retain the canonical JavaScript integer domain exactly
  if (!ts.isNumericLiteral(current)) {
    throw new SeoContractGenerationError(
      `${label}: expected a numeric literal`
    );
  }
  const value = Number(current.text);
  // reject values Rust cannot represent with an exact TS integer spelling
  if (!Number.isSafeInteger(value) || value < 0) {
    throw new SeoContractGenerationError(
      `${label}: expected a nonnegative safe integer literal`
    );
  }
  return value;
}

// return one literal string array in canonical source order
function literalStringArray(node, label) {
  const current = unwrapLiteralExpression(node);
  // prohibit spreads and executable array expressions
  if (!ts.isArrayLiteralExpression(current)) {
    throw new SeoContractGenerationError(`${label}: expected a literal array`);
  }
  return current.elements.map((element, index) =>
    literalString(element, `${label}[${index}]`)
  );
}

// return one literal string map in canonical source order
function literalStringMap(node, label) {
  const current = unwrapLiteralExpression(node);
  // prohibit spreads methods accessors and computed fields
  if (!ts.isObjectLiteralExpression(current)) {
    throw new SeoContractGenerationError(`${label}: expected a literal object`);
  }
  const entries = [];
  // retain every direct canonical property exactly once
  for (const property of current.properties) {
    // accept only inert property assignments
    if (!ts.isPropertyAssignment(property)) {
      throw new SeoContractGenerationError(
        `${label}: only literal property assignments are supported`
      );
    }
    const key = propertyName(property.name, label);
    // reject duplicate wire keys even if JavaScript would overwrite them
    if (entries.some(([existing]) => existing === key)) {
      throw new SeoContractGenerationError(`${label}: duplicate key ${key}`);
    }
    entries.push([key, literalString(property.initializer, `${label}.${key}`)]);
  }
  return entries;
}

// escape one JavaScript string as one valid Rust string literal
function rustString(value) {
  let output = '"';
  // escape every scalar without relying on JSON escape compatibility
  for (const character of value) {
    const codePoint = character.codePointAt(0);
    // use the shortest stable Rust escape for common characters
    if (character === '"') output += '\\"';
    else if (character === "\\") output += "\\\\";
    else if (character === "\n") output += "\\n";
    else if (character === "\r") output += "\\r";
    else if (character === "\t") output += "\\t";
    else if (codePoint < 0x20 || codePoint === 0x7f) {
      output += `\\u{${codePoint.toString(16)}}`;
    } else output += character;
  }
  return `${output}"`;
}

// convert one string literal to one collision-checked Rust enum variant
function rustVariant(value, label) {
  const words = value.split(/[^A-Za-z0-9]+/).filter(Boolean);
  // require one representable Rust identity
  if (words.length === 0) {
    throw new SeoContractGenerationError(
      `${label}: cannot form a Rust enum variant from ${JSON.stringify(value)}`
    );
  }
  const variant = words
    .map((word) => `${word[0].toUpperCase()}${word.slice(1)}`)
    .join("");
  // ensure the generated identity starts with an alphabetic character
  if (!/^[A-Za-z][A-Za-z0-9]*$/.test(variant)) {
    throw new SeoContractGenerationError(
      `${label}: unsupported Rust enum variant ${variant}`
    );
  }
  return variant;
}

// collect direct declarations and reject duplicate local identities
function collectDeclarations(sourceFile) {
  const declarations = new Map();
  // inspect declarations without importing or executing the application
  for (const statement of sourceFile.statements) {
    // collect named interfaces and aliases
    if (
      ts.isInterfaceDeclaration(statement) ||
      ts.isTypeAliasDeclaration(statement)
    ) {
      const name = statement.name.text;
      // refuse merged or duplicate source declarations
      if (declarations.has(name)) {
        throw new SeoContractGenerationError(`duplicate declaration ${name}`);
      }
      declarations.set(name, statement);
      continue;
    }
    // collect every direct variable declaration separately
    if (ts.isVariableStatement(statement)) {
      // visit canonical declarations in source order
      for (const declaration of statement.declarationList.declarations) {
        const name = identifierName(declaration.name, "variable declaration");
        // refuse duplicate source bindings
        if (declarations.has(name)) {
          throw new SeoContractGenerationError(`duplicate declaration ${name}`);
        }
        declarations.set(name, { declaration, statement });
      }
    }
  }
  return declarations;
}

// require one exact exported interface field graph
function validateInterface(name, declaration, sourceFile) {
  // require an interface rather than a structurally equivalent alias
  if (
    !declaration ||
    !ts.isInterfaceDeclaration(declaration) ||
    !isExported(declaration)
  ) {
    throw new SeoContractGenerationError(
      `${name}: required exported interface is missing`
    );
  }
  // these transport interfaces must remain standalone
  if (declaration.heritageClauses?.length) {
    throw new SeoContractGenerationError(`${name}: inheritance is unsupported`);
  }
  const expected = EXPECTED_INTERFACE_FIELDS.get(name);
  // reject added removed or reordered wire fields
  if (declaration.members.length !== expected.length) {
    throw new SeoContractGenerationError(
      `${name}: expected exact fields ${expected.map(([field]) => field).join(", ")}`
    );
  }
  // validate each source field including optional and readonly state
  for (let index = 0; index < expected.length; index += 1) {
    const member = declaration.members[index];
    const [expectedName, expectedOptional, expectedType] = expected[index];
    // require plain property signatures only
    if (!ts.isPropertySignature(member) || !member.type) {
      throw new SeoContractGenerationError(
        `${name}.${expectedName}: expected a typed property signature`
      );
    }
    const actualName = propertyName(member.name, `${name}.${expectedName}`);
    const actualType = normalizedTypeText(member.type, sourceFile);
    const readonly = member.modifiers?.some(
      (modifier) => modifier.kind === ts.SyntaxKind.ReadonlyKeyword
    );
    // preserve the exact field identity order
    if (actualName !== expectedName) {
      throw new SeoContractGenerationError(
        `${name}: expected exact fields ${expected.map(([field]) => field).join(", ")}`
      );
    }
    // preserve required versus optional separately from nullability
    if (Boolean(member.questionToken) !== expectedOptional) {
      throw new SeoContractGenerationError(
        `${name}.${expectedName}: optional marker drift`
      );
    }
    // these canonical owned payload fields are not declaration-readonly
    if (readonly) {
      throw new SeoContractGenerationError(
        `${name}.${expectedName}: unexpected readonly modifier`
      );
    }
    // preserve exact arrays references unions null and primitive types
    if (actualType !== normalizedExpectedType(expectedType)) {
      throw new SeoContractGenerationError(
        `${name}.${expectedName}: expected exact type ${expectedType}`
      );
    }
  }
}

// validate the one explicit non-transport SEO interface
function validateRouteTerminal(declaration, sourceFile) {
  // keep the cardinality-only unknown exception explicit and isolated
  if (
    !declaration ||
    !ts.isInterfaceDeclaration(declaration) ||
    !isExported(declaration) ||
    declaration.heritageClauses?.length !== 1 ||
    declaration.heritageClauses[0].token !== ts.SyntaxKind.ExtendsKeyword ||
    declaration.heritageClauses[0].types.length !== 1 ||
    declaration.heritageClauses[0].types[0].expression.getText(sourceFile) !==
      "SeoTerminal" ||
    declaration.members.length !== 1
  ) {
    throw new SeoContractGenerationError(
      "SeoRouteTerminal: expected exact non-transport inheritance from SeoTerminal"
    );
  }
  const member = declaration.members[0];
  // preserve the exact readonly unknown array exception
  if (
    !ts.isPropertySignature(member) ||
    propertyName(member.name, "SeoRouteTerminal.mates") !== "mates" ||
    Boolean(member.questionToken) ||
    member.modifiers?.some(
      (modifier) => modifier.kind === ts.SyntaxKind.ReadonlyKeyword
    ) ||
    !member.type ||
    normalizedTypeText(member.type, sourceFile) !== "readonly unknown[]"
  ) {
    throw new SeoContractGenerationError(
      "SeoRouteTerminal.mates: expected exact readonly unknown[] cardinality exception"
    );
  }
}

// validate and return one exact string literal union
function readStringLiteralUnion(typeNode, label) {
  // require a direct union rather than an alias or widened string
  if (!ts.isUnionTypeNode(typeNode)) {
    throw new SeoContractGenerationError(
      `${label}: expected a string literal union`
    );
  }
  const values = typeNode.types.map((member, index) => {
    // prohibit aliases primitives and nonstring union members
    if (!ts.isLiteralTypeNode(member) || !ts.isStringLiteral(member.literal)) {
      throw new SeoContractGenerationError(
        `${label}[${index}]: expected a string literal union member`
      );
    }
    return member.literal.text;
  });
  // reject duplicate semantic variants
  if (new Set(values).size !== values.length) {
    throw new SeoContractGenerationError(
      `${label}: duplicate string literal union member`
    );
  }
  const variants = values.map((value) => rustVariant(value, label));
  // reject distinct wire literals that collapse to one Rust identity
  if (new Set(variants).size !== variants.length) {
    throw new SeoContractGenerationError(`${label}: Rust variant collision`);
  }
  return values;
}

// validate and return the exact SeoView string union
function readSeoView(declaration) {
  // require one exported type alias before reading its literals
  if (
    !declaration ||
    !ts.isTypeAliasDeclaration(declaration) ||
    !isExported(declaration)
  ) {
    throw new SeoContractGenerationError(
      "SeoView: expected an exported string literal union"
    );
  }
  return readStringLiteralUnion(declaration.type, "SeoView");
}

// require one canonical exported const declaration
function requireConst(name, entry) {
  // distinguish missing declarations from the wrong declaration kind
  if (
    !entry ||
    !entry.declaration ||
    !ts.isVariableStatement(entry.statement)
  ) {
    throw new SeoContractGenerationError(`${name}: required export is missing`);
  }
  // preserve export const and require one initializer
  if (
    !isExported(entry.statement) ||
    !(entry.statement.declarationList.flags & ts.NodeFlags.Const) ||
    !entry.declaration.initializer
  ) {
    throw new SeoContractGenerationError(
      `${name}: expected an exported const initializer`
    );
  }
  return entry.declaration;
}

// require one exact direct Readonly Record annotation
function validateReviewMapType(name, declaration, sourceFile) {
  const actual = declaration.type
    ? normalizedTypeText(declaration.type, sourceFile)
    : undefined;
  // preserve source readonly ownership rather than inferring it from values
  if (actual !== "Readonly<Record<string,string>>") {
    throw new SeoContractGenerationError(
      `${name}: expected exact type Readonly<Record<string, string>>`
    );
  }
}

// require one readonly SeoView array annotation
function validateRouteViewsType(declaration, sourceFile) {
  const actual = declaration.type
    ? normalizedTypeText(declaration.type, sourceFile)
    : undefined;
  // reject mutable arrays and alternate aliases
  if (actual !== "readonly SeoView[]") {
    throw new SeoContractGenerationError(
      "SEO_ROUTE_VIEWS: expected exact type readonly SeoView[]"
    );
  }
}

// require the exact as-const satisfies exclusion declaration shape
function validateIndexableRouteViewsType(declaration, sourceFile) {
  const initializer = declaration.initializer;
  // preserve both tuple literal inference and the terminal exclusion proof
  if (
    !ts.isSatisfiesExpression(initializer) ||
    !ts.isAsExpression(initializer.expression) ||
    initializer.expression.type.getText(sourceFile) !== "const" ||
    normalizedTypeText(initializer.type, sourceFile) !==
      'readonly Exclude<SeoView,"terminal">[]'
  ) {
    throw new SeoContractGenerationError(
      'SEO_INDEXABLE_ROUTE_VIEWS: expected exact `as const satisfies readonly Exclude<SeoView, "terminal">[]` declaration'
    );
  }
}

// require the exact as-const path tuple declaration shape
function validateIndexablePathsType(declaration, sourceFile) {
  const initializer = declaration.initializer;
  // preserve readonly tuple inference without an invented annotation
  if (
    declaration.type ||
    !ts.isAsExpression(initializer) ||
    initializer.type.getText(sourceFile) !== "const"
  ) {
    throw new SeoContractGenerationError(
      "SEO_INDEXABLE_PATHS: expected an exact `as const` literal array"
    );
  }
}

// validate the imported recursive JSON domain independently
function validateJsonContract(sourceFile) {
  const declarations = collectDeclarations(sourceFile);
  const scalar = declarations.get("JsonScalar");
  const value = declarations.get("JsonValue");
  const object = declarations.get("JsonObject");
  // preserve the exact scalar union including required null
  if (
    !scalar ||
    !ts.isTypeAliasDeclaration(scalar) ||
    !isExported(scalar) ||
    normalizedTypeText(scalar.type, sourceFile) !== "boolean|null|number|string"
  ) {
    throw new SeoContractGenerationError(
      "JsonScalar: expected exact boolean | null | number | string union"
    );
  }
  // preserve recursive arrays and objects without widening unknown values
  if (
    !value ||
    !ts.isTypeAliasDeclaration(value) ||
    !isExported(value) ||
    normalizedTypeText(value.type, sourceFile) !==
      "JsonScalar|JsonValue[]|JsonObject"
  ) {
    throw new SeoContractGenerationError(
      "JsonValue: expected exact JsonScalar | JsonValue[] | JsonObject union"
    );
  }
  // preserve the open string-keyed recursive object boundary
  if (
    !object ||
    !ts.isInterfaceDeclaration(object) ||
    !isExported(object) ||
    object.members.length !== 1 ||
    !ts.isIndexSignatureDeclaration(object.members[0]) ||
    object.members[0].parameters.length !== 1 ||
    object.members[0].parameters[0].name.getText(sourceFile) !== "key" ||
    !object.members[0].parameters[0].type ||
    normalizedTypeText(object.members[0].parameters[0].type, sourceFile) !==
      "string" ||
    !object.members[0].type ||
    normalizedTypeText(object.members[0].type, sourceFile) !== "JsonValue"
  ) {
    throw new SeoContractGenerationError(
      "JsonObject: expected exact string index signature to JsonValue"
    );
  }
}

// create a compiler program without loading or executing application modules
function createContractProgram(seoPath, jsonPath) {
  const program = ts.createProgram({
    rootNames: [seoPath, jsonPath],
    options: {
      module: ts.ModuleKind.NodeNext,
      moduleResolution: ts.ModuleResolutionKind.NodeNext,
      noEmit: true,
      skipLibCheck: true,
      strict: true,
      target: ts.ScriptTarget.ES2022,
    },
  });
  const seoSourceFile = program.getSourceFile(seoPath);
  const jsonSourceFile = program.getSourceFile(jsonPath);
  // fail if compiler path normalization lost either authority
  if (!seoSourceFile || !jsonSourceFile) {
    throw new SeoContractGenerationError(
      "TypeScript compiler could not load both canonical sources"
    );
  }
  const authorityPaths = new Set([
    path.resolve(seoPath),
    path.resolve(jsonPath),
  ]);
  const diagnostics = ts
    .getPreEmitDiagnostics(program)
    .filter(
      (diagnostic) =>
        !diagnostic.file ||
        authorityPaths.has(path.resolve(diagnostic.file.fileName))
    );
  // reject any compiler-visible source or type failure
  if (diagnostics.length > 0) {
    const message = ts.formatDiagnosticsWithColorAndContext(diagnostics, {
      getCanonicalFileName: (fileName) => fileName,
      getCurrentDirectory: () => REPOSITORY_ROOT,
      getNewLine: () => "\n",
    });
    throw new SeoContractGenerationError(
      `TypeScript compiler rejected the SEO contract:\n${message}`
    );
  }
  return { jsonSourceFile, program, seoSourceFile };
}

// verify compiler export resolution and the exact JsonObject import authority
function validateCompilerGraph(program, seoSourceFile, jsonSourceFile) {
  const checker = program.getTypeChecker();
  const moduleSymbol = checker.getSymbolAtLocation(seoSourceFile);
  // require the compiler to resolve the source as one module
  if (!moduleSymbol) {
    throw new SeoContractGenerationError(
      "TypeScript compiler could not resolve the SEO module"
    );
  }
  const exportedNames = checker
    .getExportsOfModule(moduleSymbol)
    .map((symbol) => symbol.getName())
    .sort();
  const expectedNames = [
    ...DATA_EXPORTS,
    ...EXECUTABLE_EXPORTS,
    ...NON_TRANSPORT_EXPORTS,
  ].sort();
  // fail unknown data executable or type exports closed
  if (
    exportedNames.length !== expectedNames.length ||
    exportedNames.some((name, index) => name !== expectedNames[index])
  ) {
    const unknown = exportedNames.filter(
      (name) => !expectedNames.includes(name)
    );
    const missing = expectedNames.filter(
      (name) => !exportedNames.includes(name)
    );
    throw new SeoContractGenerationError(
      `unclassified export graph; unknown=[${unknown.join(", ")}], missing=[${missing.join(", ")}]`
    );
  }
  const jsonImport = seoSourceFile.statements.find(
    (statement) =>
      ts.isImportDeclaration(statement) &&
      statement.moduleSpecifier.text === "../contracts/json"
  );
  // require one type-only named import rather than a local lookalike
  if (
    !jsonImport ||
    !ts.isImportDeclaration(jsonImport) ||
    !jsonImport.importClause?.isTypeOnly ||
    !jsonImport.importClause.namedBindings ||
    !ts.isNamedImports(jsonImport.importClause.namedBindings) ||
    jsonImport.importClause.namedBindings.elements.length !== 1 ||
    jsonImport.importClause.namedBindings.elements[0].name.text !==
      "JsonObject" ||
    jsonImport.importClause.namedBindings.elements[0].propertyName
  ) {
    throw new SeoContractGenerationError(
      "JsonObject: expected exact type-only import from ../contracts/json"
    );
  }
  const importSymbol = checker.getSymbolAtLocation(
    jsonImport.importClause.namedBindings.elements[0].name
  );
  const target = importSymbol && checker.getAliasedSymbol(importSymbol);
  const declaration = target?.declarations?.[0];
  // require the imported symbol to originate in the supplied JSON authority
  if (
    !declaration ||
    path.resolve(declaration.getSourceFile().fileName) !==
      path.resolve(jsonSourceFile.fileName) ||
    declaration.name?.getText(jsonSourceFile) !== "JsonObject"
  ) {
    throw new SeoContractGenerationError(
      "JsonObject: compiler import did not resolve to the canonical JSON contract"
    );
  }
}

// classify every expected executable export without inspecting runtime bodies
function validateExecutableExports(declarations) {
  // confirm each classified value remains an exported const function
  for (const name of EXECUTABLE_EXPORTS) {
    const declaration = requireConst(name, declarations.get(name));
    // reject reclassification from executable to generated literal data
    if (!ts.isArrowFunction(declaration.initializer)) {
      throw new SeoContractGenerationError(
        `${name}: classified executable must remain an arrow function`
      );
    }
  }
}

// read and validate the complete canonical data model
function readCanonicalModel(seoSourceFile, jsonSourceFile, program) {
  const declarations = collectDeclarations(seoSourceFile);
  validateCompilerGraph(program, seoSourceFile, jsonSourceFile);
  validateJsonContract(jsonSourceFile);
  // validate every exact generated interface field graph
  for (const name of EXPECTED_INTERFACE_FIELDS.keys()) {
    validateInterface(name, declarations.get(name), seoSourceFile);
  }
  validateRouteTerminal(declarations.get("SeoRouteTerminal"), seoSourceFile);
  validateExecutableExports(declarations);
  const seoViews = readSeoView(declarations.get("SeoView"));
  const seoMetadata = declarations.get("SeoMetadata");
  const seoRobots = readStringLiteralUnion(
    seoMetadata.members[2].type,
    "SeoMetadata.robots"
  );
  const strings = {};
  // derive direct string constants without application evaluation
  for (const name of STRING_CONSTANTS) {
    const declaration = requireConst(name, declarations.get(name));
    // inferred literal constants must remain unannotated
    if (declaration.type) {
      throw new SeoContractGenerationError(
        `${name}: expected an inferred string literal const`
      );
    }
    strings[name] = literalString(declaration.initializer, name);
  }
  const numbers = {};
  // derive direct numeric constants without constant folding
  for (const name of NUMBER_CONSTANTS) {
    const declaration = requireConst(name, declarations.get(name));
    // inferred literal constants must remain unannotated
    if (declaration.type) {
      throw new SeoContractGenerationError(
        `${name}: expected an inferred numeric literal const`
      );
    }
    numbers[name] = literalNumber(declaration.initializer, name);
  }
  const reviewMaps = {};
  // derive readonly editorial maps from inert property assignments
  for (const name of REVIEW_MAP_CONSTANTS) {
    const declaration = requireConst(name, declarations.get(name));
    validateReviewMapType(name, declaration, seoSourceFile);
    reviewMaps[name] = literalStringMap(declaration.initializer, name);
  }
  const routeViewsDeclaration = requireConst(
    "SEO_ROUTE_VIEWS",
    declarations.get("SEO_ROUTE_VIEWS")
  );
  validateRouteViewsType(routeViewsDeclaration, seoSourceFile);
  const routeViews = literalStringArray(
    routeViewsDeclaration.initializer,
    "SEO_ROUTE_VIEWS"
  );
  const indexableRouteViewsDeclaration = requireConst(
    "SEO_INDEXABLE_ROUTE_VIEWS",
    declarations.get("SEO_INDEXABLE_ROUTE_VIEWS")
  );
  validateIndexableRouteViewsType(
    indexableRouteViewsDeclaration,
    seoSourceFile
  );
  const indexableRouteViews = literalStringArray(
    indexableRouteViewsDeclaration.initializer,
    "SEO_INDEXABLE_ROUTE_VIEWS"
  );
  const indexablePathsDeclaration = requireConst(
    "SEO_INDEXABLE_PATHS",
    declarations.get("SEO_INDEXABLE_PATHS")
  );
  validateIndexablePathsType(indexablePathsDeclaration, seoSourceFile);
  const indexablePaths = literalStringArray(
    indexablePathsDeclaration.initializer,
    "SEO_INDEXABLE_PATHS"
  );
  const seoViewSet = new Set(seoViews);
  // retain compiler checking while making generated variant lookup total
  for (const [name, values] of [
    ["SEO_ROUTE_VIEWS", routeViews],
    ["SEO_INDEXABLE_ROUTE_VIEWS", indexableRouteViews],
  ]) {
    // reject a generator/compiler disagreement explicitly
    for (const value of values) {
      if (!seoViewSet.has(value)) {
        throw new SeoContractGenerationError(
          `${name}: ${JSON.stringify(value)} is not a SeoView literal`
        );
      }
    }
  }
  // preserve the explicit terminal exclusion independently of library types
  if (indexableRouteViews.includes("terminal")) {
    throw new SeoContractGenerationError(
      'SEO_INDEXABLE_ROUTE_VIEWS: terminal must remain excluded by Exclude<SeoView, "terminal">'
    );
  }
  return {
    indexablePaths,
    indexableRouteViews,
    numbers,
    reviewMaps,
    routeViews,
    seoRobots,
    seoViews,
    strings,
  };
}

// render one Rust SeoView slice in canonical source order
function renderSeoViewSlice(name, values) {
  const rows = values
    .map((value) => `    SeoView::${rustVariant(value, name)},`)
    .join("\n");
  return `pub const ${name}: &[SeoView] = &[\n${rows}\n];`;
}

// render one Rust string slice in canonical source order
function renderStringSlice(name, values) {
  const rows = values.map((value) => `    ${rustString(value)},`).join("\n");
  return `pub const ${name}: &[&str] = &[\n${rows}\n];`;
}

// render one Rust editorial key-value slice in canonical source order
function renderReviewMap(name, entries) {
  const rows = entries
    .map(([key, value]) => `    (${rustString(key)}, ${rustString(value)}),`)
    .join("\n");
  return entries.length === 0
    ? `pub const ${name}: &[(&str, &str)] = &[];`
    : `pub const ${name}: &[(&str, &str)] = &[\n${rows}\n];`;
}

// render exact bidirectional wire conversion for one Rust enum
function renderWireImpl(typeName, values, label) {
  const asStringRows = values
    .map(
      (value) =>
        `            Self::${rustVariant(value, label)} => ${rustString(value)},`
    )
    .join("\n");
  const fromWireRows = values
    .map(
      (value) =>
        `            ${rustString(value)} => Some(Self::${rustVariant(value, label)}),`
    )
    .join("\n");
  return `impl ${typeName} {
    /// return the exact canonical wire literal
    pub const fn as_str(self) -> &'static str {
        match self {
${asStringRows}
        }
    }

    /// parse one exact canonical wire literal
    pub fn from_wire(value: &str) -> Option<Self> {
        match value {
${fromWireRows}
            _ => None,
        }
    }
}`;
}

// render the deterministic Rust contract from validated compiler data
function renderRust(model, sourceHash, jsonHash) {
  const semanticPayload = JSON.stringify({
    dataExports: DATA_EXPORTS,
    jsonMapping: {
      JsonObject: "BTreeMap<String, JsonValue>",
      JsonValue:
        "Boolean(bool)|Null|Number(f64)|String(String)|Array(Vec<JsonValue>)|Object(JsonObject)",
    },
    model,
    version: 2,
  });
  const semanticHash = sha256(semanticPayload);
  const viewVariants = model.seoViews
    .map((value) => `    ${rustVariant(value, "SeoView")},`)
    .join("\n");
  const robotVariants = model.seoRobots
    .map((value) => `    ${rustVariant(value, "SeoMetadata.robots")},`)
    .join("\n");
  const viewWireImpl = renderWireImpl("SeoView", model.seoViews, "SeoView");
  const robotWireImpl = renderWireImpl(
    "SeoMetadataRobots",
    model.seoRobots,
    "SeoMetadata.robots"
  );
  const stringConstants = STRING_CONSTANTS.map(
    (name) => `pub const ${name}: &str = ${rustString(model.strings[name])};`
  ).join("\n");
  const numberConstants = NUMBER_CONSTANTS.map(
    (name) => `pub const ${name}: f64 = ${model.numbers[name]}.0;`
  ).join("\n");
  return `// @generated by rust/tools/generate-seo-contract.mjs; do not edit.\n\nuse std::collections::BTreeMap;\n\npub const SEO_SOURCE_SHA256: &str =\n    ${rustString(sourceHash)};\npub const JSON_CONTRACT_SOURCE_SHA256: &str =\n    ${rustString(jsonHash)};\npub const SEO_CONTRACT_SEMANTIC_SHA256: &str =\n    ${rustString(semanticHash)};\npub const SEO_GENERATED_DATA_EXPORT_COUNT: usize = ${DATA_EXPORTS.length};\n\n/// recursive JSON object imported by SeoMetadata.schema\npub type JsonObject = BTreeMap<String, JsonValue>;\n\n/// recursive JSON value from shared/contracts/json.ts\n#[derive(Clone, Debug, PartialEq)]\npub enum JsonValue {\n    Boolean(bool),\n    Null,\n    Number(f64),\n    String(String),\n    Array(Vec<JsonValue>),\n    Object(JsonObject),\n}\n\n/// terminal identity accepted by SEO metadata builders\n#[derive(Clone, Debug, Eq, PartialEq)]\npub struct SeoTerminal {\n    pub name: String,\n    pub slug: String,\n}\n\n/// canonical SEO route view literals\n#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]\npub enum SeoView {\n${viewVariants}\n}\n\n${viewWireImpl}\n\n/// canonical robots values carried by SEO metadata\n#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]\npub enum SeoMetadataRobots {\n${robotVariants}\n}\n\n${robotWireImpl}\n\n/// canonical page metadata contract\n#[derive(Clone, Debug, PartialEq)]\npub struct SeoMetadata {\n    pub canonical_path: String,\n    pub description: String,\n    pub robots: SeoMetadataRobots,\n    pub schema: JsonObject,\n    pub title: String,\n}\n\n/// host-specific SEO profile\n#[derive(Clone, Debug, PartialEq)]\npub struct SeoProfile {\n    pub base_url: Option<String>,\n    pub metadata: SeoMetadata,\n}\n\n/// one canonical URL and generated description pair\n#[derive(Clone, Debug, Eq, PartialEq)]\npub struct SeoDescriptionAuditEntry {\n    pub canonical_path: String,\n    pub description: String,\n}\n\n/// categorized output from the description audit\n#[derive(Clone, Debug, Eq, PartialEq)]\npub struct SeoDescriptionAuditResult {\n    pub reviewed_long_urls: Vec<String>,\n    pub short_rationale_urls: Vec<String>,\n    pub target_urls: Vec<String>,\n}\n\n/// optional checked-in review maps for the description audit\n#[derive(Clone, Debug, Eq, PartialEq)]\npub struct SeoDescriptionAuditReviews {\n    pub long_review_notes: Option<BTreeMap<String, String>>,\n    pub short_rationales: Option<BTreeMap<String, String>>,\n}\n\n${stringConstants}\n${numberConstants}\n${renderReviewMap("SEO_DESCRIPTION_SHORT_RATIONALES", model.reviewMaps.SEO_DESCRIPTION_SHORT_RATIONALES)}\n${renderReviewMap("SEO_DESCRIPTION_LONG_REVIEW_NOTES", model.reviewMaps.SEO_DESCRIPTION_LONG_REVIEW_NOTES)}\n${renderSeoViewSlice("SEO_ROUTE_VIEWS", model.routeViews)}\n${renderSeoViewSlice("SEO_INDEXABLE_ROUTE_VIEWS", model.indexableRouteViews)}\n${renderStringSlice("SEO_INDEXABLE_PATHS", model.indexablePaths)}\n`;
}

// generate Rust from explicit canonical source paths
export function generateSeoContractSource(options = {}) {
  const seoPath = path.resolve(options.seoPath ?? DEFAULT_SEO_PATH);
  const jsonPath = path.resolve(options.jsonPath ?? DEFAULT_JSON_PATH);
  const seoSource = fs.readFileSync(seoPath, "utf8");
  const jsonSource = fs.readFileSync(jsonPath, "utf8");
  const { jsonSourceFile, program, seoSourceFile } = createContractProgram(
    seoPath,
    jsonPath
  );
  const model = readCanonicalModel(seoSourceFile, jsonSourceFile, program);
  return renderRust(model, sha256(seoSource), sha256(jsonSource));
}

// compare write or print the generated contract
function main(args) {
  const mode = args[0] ?? "--check";
  // reject ambiguous commands before touching generated state
  if (args.length > 1 || !["--check", "--stdout", "--write"].includes(mode)) {
    throw new SeoContractGenerationError(
      "usage: generate-seo-contract.mjs [--check|--stdout|--write]"
    );
  }
  const source = generateSeoContractSource();
  // provide inert output without repository mutation
  if (mode === "--stdout") {
    process.stdout.write(source);
    return;
  }
  // refuse stale checked-in output in normal validation mode
  if (mode === "--check") {
    if (
      !fs.existsSync(DEFAULT_OUTPUT_PATH) ||
      fs.readFileSync(DEFAULT_OUTPUT_PATH, "utf8") !== source
    ) {
      throw new SeoContractGenerationError(
        "SEO contract output is stale; run generate-seo-contract.mjs --write"
      );
    }
  } else {
    const temporary = `${DEFAULT_OUTPUT_PATH}.${process.pid}.tmp`;
    fs.writeFileSync(temporary, source, { flag: "wx" });
    fs.renameSync(temporary, DEFAULT_OUTPUT_PATH);
  }
  process.stdout.write(
    `Rust SEO contract ${mode === "--check" ? "is current" : `wrote ${path.basename(DEFAULT_OUTPUT_PATH)}`}\n`
  );
}

// run the CLI only for the invoked module
if (
  process.argv[1] &&
  path.resolve(process.argv[1]) === fileURLToPath(import.meta.url)
) {
  try {
    main(process.argv.slice(2));
  } catch (error) {
    process.stderr.write(`generate-seo-contract: ${error.message}\n`);
    process.exitCode = 1;
  }
}
