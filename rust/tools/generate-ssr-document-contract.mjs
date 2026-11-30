#!/usr/bin/env node

import crypto from "node:crypto";
import { spawnSync } from "node:child_process";
import fs from "node:fs";
import path from "node:path";
import process from "node:process";
import { fileURLToPath, pathToFileURL } from "node:url";

import ts from "typescript";

const REPOSITORY_ROOT = path.resolve(
  path.dirname(fileURLToPath(import.meta.url)),
  "../.."
);
const DEFAULT_SOURCE = path.join(
  REPOSITORY_ROOT,
  "shared/contracts/ssrDocument.ts"
);
const DEFAULT_OUTPUT = path.join(
  REPOSITORY_ROOT,
  "rust/src/ssr/generated_document_contract.rs"
);
const EXPECTED_EXPORTS = [
  "PUBLIC_SSR_DOCUMENT_MODE_ATTRIBUTE",
  "PUBLIC_SSR_SNAPSHOT_SCRIPT_ID",
  "PUBLIC_SSR_DOCUMENT_MODES",
  "PublicSsrDocumentMode",
  "isPublicSsrDocumentMode",
];
const EXPECTED_MODES = [
  "snapshot",
  "private",
  "callback",
  "disabled",
  "failure",
];

// report one fail-closed document contract error
class SsrDocumentGenerationError extends Error {
  constructor(message) {
    super(message);
    this.name = "SsrDocumentGenerationError";
  }
}

// hash canonical source or validated schema bytes
function sha256(value) {
  return crypto.createHash("sha256").update(value).digest("hex");
}

// convert one canonical mode to a rust variant name
function rustTypeName(value) {
  const pieces = value.split(/[^A-Za-z0-9]+/).filter(Boolean);
  // reject literals that cannot name a rust variant
  if (pieces.length === 0) {
    throw new SsrDocumentGenerationError(
      `cannot derive rust name from ${value}`
    );
  }
  return pieces
    .map((piece) => `${piece[0].toUpperCase()}${piece.slice(1)}`)
    .join("");
}

// collect exact direct exports without executing the source module
function directExports(sourceFile, checker) {
  const module = checker.getSymbolAtLocation(sourceFile);
  // require the canonical source to remain a compiler module
  if (!module) {
    throw new SsrDocumentGenerationError(
      "missing compiler SSR document module"
    );
  }
  const exports = new Map();
  // retain each local single-declaration export and its compiler symbol
  for (const symbol of checker.getExportsOfModule(module)) {
    const [node] = symbol.declarations ?? [];
    // reject merged or re-exported canonical declarations
    if (
      symbol.declarations?.length !== 1 ||
      !node ||
      node.getSourceFile() !== sourceFile
    ) {
      throw new SsrDocumentGenerationError(
        `SSR document contract: unsupported export ${symbol.getName()}`
      );
    }
    exports.set(symbol.getName(), { node, symbol });
  }
  const actual = [...exports.keys()].sort().join(",");
  // fail closed when this canonical file gains an unclassified export
  if (actual !== [...EXPECTED_EXPORTS].sort().join(",")) {
    throw new SsrDocumentGenerationError(
      `SSR document contract: expected exports ${[...EXPECTED_EXPORTS].sort().join(",")}; received ${actual}`
    );
  }
  return exports;
}

// require one exact exported declaration kind
function requiredExport(exports, name, predicate, kind) {
  const entry = exports.get(name);
  // fail when a selected root changes kind or visibility
  if (!entry || !predicate(entry.node)) {
    throw new SsrDocumentGenerationError(
      `${name}: expected one exported ${kind}`
    );
  }
  return entry;
}

// validate one public string constant and its DOM-safe lexical class
function stringConstant(entry, name, expected, safePattern) {
  const { node } = entry;
  const value = node.initializer;
  // require one immutable direct string literal
  if (
    !(node.parent.flags & ts.NodeFlags.Const) ||
    !value ||
    !ts.isStringLiteral(value)
  ) {
    throw new SsrDocumentGenerationError(
      `${name}: expected one const string literal`
    );
  }
  // reject quotes, whitespace, markup, or other unsafe DOM lexical bytes
  if (!safePattern.test(value.text)) {
    throw new SsrDocumentGenerationError(`${name}: unsafe DOM lexical value`);
  }
  // retain the reviewed public protocol spelling
  if (value.text !== expected) {
    throw new SsrDocumentGenerationError(
      `${name}: expected ${expected}; received ${value.text}`
    );
  }
  return value.text;
}

// read the exact readonly mode tuple without executing typescript
function documentModes(entry) {
  const { node } = entry;
  const initializer = node.initializer;
  const tuple =
    initializer && ts.isAsExpression(initializer)
      ? initializer.expression
      : undefined;
  // require one const declaration sealed by an exact as-const assertion
  if (
    !(node.parent.flags & ts.NodeFlags.Const) ||
    !initializer ||
    !ts.isAsExpression(initializer) ||
    !ts.isTypeReferenceNode(initializer.type) ||
    !ts.isIdentifier(initializer.type.typeName) ||
    initializer.type.typeName.text !== "const" ||
    initializer.type.typeArguments?.length ||
    !tuple ||
    !ts.isArrayLiteralExpression(tuple) ||
    !tuple.elements.every(ts.isStringLiteral)
  ) {
    throw new SsrDocumentGenerationError(
      "PUBLIC_SSR_DOCUMENT_MODES: expected one readonly string tuple"
    );
  }
  const values = tuple.elements.map((element) => element.text);
  // preserve exact completeness, snapshot position, and marker order
  if (values.join(",") !== EXPECTED_MODES.join(",")) {
    throw new SsrDocumentGenerationError(
      `PUBLIC_SSR_DOCUMENT_MODES: expected ${EXPECTED_MODES.join(",")}; received ${values.join(",")}`
    );
  }
  return values;
}

// prove one type reference resolves to the selected declaration
function referencesDeclaration(node, expected, checker) {
  if (
    !ts.isTypeReferenceNode(node) ||
    node.typeArguments?.length ||
    !ts.isIdentifier(node.typeName)
  ) {
    return false;
  }
  const declarations = checker.getSymbolAtLocation(node.typeName)?.declarations;
  return declarations?.length === 1 && declarations[0] === expected;
}

// validate the exact tuple-indexed public mode alias
function validateModeAlias(alias, tuple, checker) {
  const indexed = alias.type;
  const parenthesized = ts.isIndexedAccessTypeNode(indexed)
    ? indexed.objectType
    : undefined;
  const query =
    parenthesized && ts.isParenthesizedTypeNode(parenthesized)
      ? parenthesized.type
      : undefined;
  const declarations =
    query && ts.isTypeQueryNode(query) && ts.isIdentifier(query.exprName)
      ? checker.getSymbolAtLocation(query.exprName)?.declarations
      : undefined;
  // require (typeof exact mode tuple)[number] without widening
  if (
    alias.typeParameters?.length ||
    !ts.isIndexedAccessTypeNode(indexed) ||
    indexed.indexType.kind !== ts.SyntaxKind.NumberKeyword ||
    !query ||
    !ts.isTypeQueryNode(query) ||
    !ts.isIdentifier(query.exprName) ||
    query.exprName.text !== "PUBLIC_SSR_DOCUMENT_MODES" ||
    declarations?.length !== 1 ||
    declarations[0] !== tuple
  ) {
    throw new SsrDocumentGenerationError(
      "PublicSsrDocumentMode: expected (typeof PUBLIC_SSR_DOCUMENT_MODES)[number]"
    );
  }
}

// classify the existing node-only type guard without invoking it
function validateModeCallable(entry, modeAlias, checker) {
  const { node, symbol } = entry;
  const callable = node.initializer;
  const [parameter] = callable?.parameters ?? [];
  const predicate = callable?.type;
  const signatures = checker
    .getTypeOfSymbolAtLocation(symbol, node)
    .getCallSignatures();
  // require the exact const arrow type-guard boundary
  if (
    !(node.parent.flags & ts.NodeFlags.Const) ||
    !callable ||
    !ts.isArrowFunction(callable) ||
    callable.typeParameters?.length ||
    callable.parameters.length !== 1 ||
    !parameter ||
    !ts.isIdentifier(parameter.name) ||
    parameter.name.text !== "value" ||
    parameter.questionToken ||
    parameter.dotDotDotToken ||
    parameter.initializer ||
    parameter.type?.kind !== ts.SyntaxKind.UnknownKeyword ||
    !predicate ||
    !ts.isTypePredicateNode(predicate) ||
    !ts.isIdentifier(predicate.parameterName) ||
    predicate.parameterName.text !== "value" ||
    !predicate.type ||
    !referencesDeclaration(predicate.type, modeAlias, checker) ||
    signatures.length !== 1
  ) {
    throw new SsrDocumentGenerationError(
      "isPublicSsrDocumentMode: expected one const Node-only PublicSsrDocumentMode type guard"
    );
  }
}

// compile and validate the complete SSR document contract
function buildSchema(sourcePath) {
  const program = ts.createProgram([sourcePath], {
    module: ts.ModuleKind.ESNext,
    moduleResolution: ts.ModuleResolutionKind.Bundler,
    noEmit: true,
    strict: true,
    target: ts.ScriptTarget.ES2022,
  });
  const diagnostics = ts.getPreEmitDiagnostics(program);
  // reject compiler-invalid canonical source
  if (diagnostics.length > 0) {
    throw new SsrDocumentGenerationError(
      `typescript compiler rejected SSR document contract:\n${diagnostics
        .map((diagnostic) =>
          ts.flattenDiagnosticMessageText(diagnostic.messageText, "\n")
        )
        .join("\n")}`
    );
  }
  const sourceFile = program.getSourceFile(sourcePath);
  // require the exact compiler root
  if (!sourceFile) {
    throw new SsrDocumentGenerationError(
      "compiler did not load SSR document source"
    );
  }
  const checker = program.getTypeChecker();
  const exports = directExports(sourceFile, checker);
  const attribute = stringConstant(
    requiredExport(
      exports,
      "PUBLIC_SSR_DOCUMENT_MODE_ATTRIBUTE",
      ts.isVariableDeclaration,
      "const"
    ),
    "PUBLIC_SSR_DOCUMENT_MODE_ATTRIBUTE",
    "data-ferry-fyi-render-mode",
    /^data-[a-z0-9]+(?:-[a-z0-9]+)*$/
  );
  const scriptId = stringConstant(
    requiredExport(
      exports,
      "PUBLIC_SSR_SNAPSHOT_SCRIPT_ID",
      ts.isVariableDeclaration,
      "const"
    ),
    "PUBLIC_SSR_SNAPSHOT_SCRIPT_ID",
    "ferry-fyi-public-ssr-snapshot",
    /^[A-Za-z][A-Za-z0-9_-]*$/
  );
  const tupleEntry = requiredExport(
    exports,
    "PUBLIC_SSR_DOCUMENT_MODES",
    ts.isVariableDeclaration,
    "const"
  );
  const tuple = tupleEntry.node;
  const modes = documentModes(tupleEntry);
  const alias = requiredExport(
    exports,
    "PublicSsrDocumentMode",
    ts.isTypeAliasDeclaration,
    "type alias"
  ).node;
  validateModeAlias(alias, tuple, checker);
  validateModeCallable(
    requiredExport(
      exports,
      "isPublicSsrDocumentMode",
      ts.isVariableDeclaration,
      "callable const"
    ),
    alias,
    checker
  );
  return {
    attribute,
    callable: "isPublicSsrDocumentMode: Node-only type guard",
    markerModes: modes.slice(1),
    modes,
    scriptId,
  };
}

// render one exact enum and its canonical literal mapping
function renderModeEnum(name, values) {
  const variants = values
    .map((value) => `    ${rustTypeName(value)},`)
    .join("\n");
  const strings = values
    .map(
      (value) =>
        `            Self::${rustTypeName(value)} => ${JSON.stringify(value)},`
    )
    .join("\n");
  return `#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ${name} {
${variants}
}

impl ${name} {
    /// return the canonical public mode spelling
    pub const fn as_str(self) -> &'static str {
        match self {
${strings}
        }
    }
}`;
}

// render one ordered fixed-size mode array
function renderModeArray(name, typeName, values) {
  const items = values
    .map((value) => `    ${typeName}::${rustTypeName(value)},`)
    .join("\n");
  return `pub const ${name}: [${typeName}; ${values.length}] = [
${items}
];`;
}

// render the compiler-validated document protocol
function renderSchema(schema, sourceHash) {
  return `// @generated by rust/tools/generate-ssr-document-contract.mjs; do not edit.

pub const SSR_DOCUMENT_SCHEMA_SHA256: &str = ${JSON.stringify(sha256(JSON.stringify(schema)))};
pub const SSR_DOCUMENT_SOURCE_SHA256: &str = ${JSON.stringify(sourceHash)};

pub const PUBLIC_SSR_DOCUMENT_MODE_ATTRIBUTE: &str = ${JSON.stringify(schema.attribute)};
pub const PUBLIC_SSR_SNAPSHOT_SCRIPT_ID: &str = ${JSON.stringify(schema.scriptId)};

${renderModeEnum("PublicSsrDocumentMode", schema.modes)}

${renderModeArray("PUBLIC_SSR_DOCUMENT_MODES", "PublicSsrDocumentMode", schema.modes)}

${renderModeEnum("PublicSsrMarkerMode", schema.markerModes)}

${renderModeArray("PUBLIC_SSR_MARKER_MODES", "PublicSsrMarkerMode", schema.markerModes)}
`;
}

// normalize generated rust through the installed pinned formatter
function formatRust(source) {
  const result = spawnSync(
    "/home/linuxbrew/.linuxbrew/Cellar/rust/1.97.1/bin/rustfmt",
    ["--edition", "2024", "--emit", "stdout"],
    { encoding: "utf8", input: source }
  );
  // reject formatter execution failure
  if (result.error) {
    throw new SsrDocumentGenerationError(
      `rustfmt failed: ${result.error.message}`
    );
  }
  // reject invalid generated rust
  if (result.status !== 0) {
    throw new SsrDocumentGenerationError(
      `rustfmt rejected generated SSR document contract: ${result.stderr.trim()}`
    );
  }
  return result.stdout;
}

// generate the canonical SSR document metadata and modes
export function generateSsrDocumentContractSource({
  sourcePath = DEFAULT_SOURCE,
} = {}) {
  const resolvedSourcePath = path.resolve(sourcePath);
  const source = fs.readFileSync(resolvedSourcePath);
  return formatRust(
    renderSchema(buildSchema(resolvedSourcePath), sha256(source))
  );
}

// parse the narrow command mode
function parseMode(argv) {
  // default to drift verification
  if (argv.length === 0) return "check";
  // accept one explicit mode
  if (
    argv.length === 1 &&
    ["--check", "--stdout", "--write"].includes(argv[0])
  ) {
    return argv[0].slice(2);
  }
  throw new SsrDocumentGenerationError(
    "usage: node rust/tools/generate-ssr-document-contract.mjs [--check|--stdout|--write]"
  );
}

// execute one generator command
function main(argv) {
  const mode = parseMode(argv);
  const source = generateSsrDocumentContractSource();
  // print without mutation
  if (mode === "stdout") {
    process.stdout.write(source);
    return;
  }
  // write atomically inside the owned SSR directory
  if (mode === "write") {
    const temporary = `${DEFAULT_OUTPUT}.${process.pid}.tmp`;
    fs.writeFileSync(temporary, source);
    fs.renameSync(temporary, DEFAULT_OUTPUT);
    process.stdout.write(
      `wrote ${path.relative(REPOSITORY_ROOT, DEFAULT_OUTPUT)}\n`
    );
    return;
  }
  // reject missing or stale generated output
  if (
    !fs.existsSync(DEFAULT_OUTPUT) ||
    fs.readFileSync(DEFAULT_OUTPUT, "utf8") !== source
  ) {
    throw new SsrDocumentGenerationError(
      "generated SSR document contract is stale; run with --write"
    );
  }
  process.stdout.write("generated SSR document contract is current\n");
}

const isEntrypoint =
  process.argv[1] !== undefined &&
  pathToFileURL(path.resolve(process.argv[1])).href === import.meta.url;
// execute only as a direct command
if (isEntrypoint) {
  try {
    main(process.argv.slice(2));
  } catch (error) {
    const message = error instanceof Error ? error.message : String(error);
    process.stderr.write(`generate-ssr-document-contract: ${message}\n`);
    process.exitCode = 1;
  }
}
