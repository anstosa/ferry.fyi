#!/usr/bin/env node

import crypto from "node:crypto";
import { spawnSync } from "node:child_process";
import fs from "node:fs";
import path from "node:path";
import process from "node:process";
import { fileURLToPath, pathToFileURL } from "node:url";
import ts from "typescript";

const ROOT = path.resolve(
  path.dirname(fileURLToPath(import.meta.url)),
  "../.."
);
const DEFAULT_SOURCE = path.join(ROOT, "shared/contracts/ssrRenderer.ts");
const DEFAULT_PROTOCOL_SOURCE = path.join(
  ROOT,
  "server/ssr/renderer/protocol.ts"
);
const DEFAULT_OPERATIONS_SOURCE = path.join(
  ROOT,
  "shared/contracts/backendOperations.ts"
);
const DEFAULT_OUTPUT = path.join(
  ROOT,
  "rust/src/ssr/generated_renderer_contract.rs"
);
const DATA_OUTPUT = path.join(ROOT, "rust/src/ssr/generated_renderer_data.rs");
const EXPECTED_EXPORTS = [
  "PUBLIC_SSR_RENDERER_ARTIFACT_VERSION",
  "PublicSsrRenderDocumentInput",
  "PublicSsrRenderDocumentResult",
  "PublicSsrRendererArtifact",
];
const INPUT_SCHEMA = [
  ["renderedAt", "number"],
  ["requestUrl", "string"],
  ["seoBaseUrl", "string"],
  ["seoHost", "string"],
  ["seoPathname", "string"],
  ["snapshot", "validated-snapshot-json"],
  ["template", "string"],
];
const RESULT_SCHEMA = [
  ["html", "string"],
  ["mode", "snapshot"],
];
const READY_SCHEMA = [
  ["artifactVersion", "number"],
  ["buildIdentity", "string"],
  ["kind", "ready"],
  ["operationManifestVersion", "string"],
  ["protocolVersion", "protocol-version"],
];

// report one fail-closed renderer contract error
class SsrRendererGenerationError extends Error {
  constructor(message) {
    super(message);
    this.name = "SsrRendererGenerationError";
  }
}

// hash canonical source or compiler-validated schema bytes
function sha256(value) {
  return crypto.createHash("sha256").update(value).digest("hex");
}

// parse one canonical TypeScript source without executing its imports
function parseSource(sourcePath, label) {
  const source = fs.readFileSync(sourcePath, "utf8");
  const sourceFile = ts.createSourceFile(
    sourcePath,
    source,
    ts.ScriptTarget.ES2022,
    true,
    ts.ScriptKind.TS
  );
  // syntax-invalid canonical input cannot define a wire contract
  if (sourceFile.parseDiagnostics.length > 0) {
    throw new SsrRendererGenerationError(
      `typescript parser rejected ${label}: ${sourceFile.parseDiagnostics
        .map((item) => ts.flattenDiagnosticMessageText(item.messageText, "\n"))
        .join("\n")}`
    );
  }
  return { source, sourceFile };
}

// find one exported top-level declaration without structural fallback
function topLevelDeclaration(sourceFile, name, predicate, kind) {
  const matches = [];
  // inspect only direct statements so nested and merged declarations cannot qualify
  for (const statement of sourceFile.statements) {
    // variable statements may hold the selected exported constant
    if (ts.isVariableStatement(statement)) {
      // each declaration is classified separately even inside one statement
      for (const declaration of statement.declarationList.declarations) {
        // record only the exact selected identifier
        if (
          ts.isIdentifier(declaration.name) &&
          declaration.name.text === name
        ) {
          matches.push({ declaration, statement });
        }
      }
      // interfaces and other named declarations are direct statements
    } else if (
      "name" in statement &&
      statement.name &&
      ts.isIdentifier(statement.name) &&
      statement.name.text === name
    ) {
      matches.push({ declaration: statement, statement });
    }
  }
  const [match] = matches;
  const exported = match?.statement.modifiers?.some(
    (modifier) => modifier.kind === ts.SyntaxKind.ExportKeyword
  );
  // require one exact exported declaration of the reviewed kind
  if (
    matches.length !== 1 ||
    !match ||
    !exported ||
    !predicate(match.declaration)
  ) {
    throw new SsrRendererGenerationError(
      `${name}: expected one exported ${kind}`
    );
  }
  return match.declaration;
}

// read one immutable numeric protocol version without widening
function protocolVersion(node) {
  const initializer = node.initializer;
  const literal = ts.isAsExpression(initializer)
    ? initializer.expression
    : undefined;
  // protocol changes require deliberate generator and supervisor review
  if (
    !(node.parent.flags & ts.NodeFlags.Const) ||
    !ts.isAsExpression(initializer) ||
    !ts.isTypeReferenceNode(initializer.type) ||
    !ts.isIdentifier(initializer.type.typeName) ||
    initializer.type.typeName.text !== "const" ||
    initializer.type.typeArguments?.length ||
    !literal ||
    !ts.isNumericLiteral(literal) ||
    literal.text !== "1"
  ) {
    throw new SsrRendererGenerationError(
      "SSR_RENDERER_PROTOCOL_VERSION: expected 1 as const"
    );
  }
  return 1;
}

// classify one exact startup-ready property in canonical source order
function readyPropertyKind(property, expectedName, expectedKind) {
  // ready fields remain required identifier properties
  if (
    !ts.isIdentifier(property.name) ||
    property.name.text !== expectedName ||
    property.questionToken ||
    property.modifiers?.length ||
    property.initializer
  ) {
    throw new SsrRendererGenerationError(
      `${expectedName}: expected one required ready property`
    );
  }
  const type = property.type;
  const matches =
    (expectedKind === "number" && type?.kind === ts.SyntaxKind.NumberKeyword) ||
    (expectedKind === "string" && type?.kind === ts.SyntaxKind.StringKeyword) ||
    (expectedKind === "ready" &&
      type &&
      ts.isLiteralTypeNode(type) &&
      ts.isStringLiteral(type.literal) &&
      type.literal.text === "ready") ||
    (expectedKind === "protocol-version" &&
      type &&
      ts.isTypeQueryNode(type) &&
      ts.isIdentifier(type.exprName) &&
      type.exprName.text === "SSR_RENDERER_PROTOCOL_VERSION");
  // no structural or alias-based substitute can change the ready wire schema
  if (!matches) {
    throw new SsrRendererGenerationError(
      `${expectedName}: expected exact ${expectedKind} ready field type`
    );
  }
  return [expectedName, expectedKind];
}

// validate the complete ready envelope and preserve JSON emission order
function readyEnvelope(node) {
  // inheritance, generics, and methods would make the handshake ambiguous
  if (
    node.typeParameters?.length ||
    node.heritageClauses?.length ||
    node.members.length !== READY_SCHEMA.length ||
    !node.members.every(ts.isPropertySignature)
  ) {
    throw new SsrRendererGenerationError(
      `SsrRendererReadyEnvelope: expected exactly ${READY_SCHEMA.length} data fields`
    );
  }
  return node.members.map((property, index) =>
    readyPropertyKind(property, READY_SCHEMA[index][0], READY_SCHEMA[index][1])
  );
}

// read the canonical content-addressed backend operation manifest version
function operationManifestVersion(node) {
  const initializer = node.initializer;
  // only the exact reviewed p2 semantic-hash form can bind readiness
  if (
    !(node.parent.flags & ts.NodeFlags.Const) ||
    !initializer ||
    !ts.isStringLiteral(initializer) ||
    !/^p2-[a-f0-9]{64}$/.test(initializer.text)
  ) {
    throw new SsrRendererGenerationError(
      "BACKEND_OPERATIONS_MANIFEST_VERSION: expected p2 semantic hash"
    );
  }
  return initializer.text;
}

// prove one type reference resolves to the exact selected declaration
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

// require every merged Promise declaration to come from compiler default libraries
function isDefaultLibraryPromise(node, checker, program) {
  if (!ts.isIdentifier(node) || node.text !== "Promise") {
    return false;
  }
  const symbol = checker.getSymbolAtLocation(node);
  const declarations = symbol?.declarations ?? [];
  // local aliases, interfaces, classes, or global augmentations must not shadow the built-in
  if (symbol?.getName() !== "Promise" || declarations.length === 0) {
    return false;
  }
  return declarations.every((declaration) =>
    program.isSourceFileDefaultLibrary(declaration.getSourceFile())
  );
}

// collect exact direct exports without executing the canonical module
function directExports(sourceFile, checker) {
  const module = checker.getSymbolAtLocation(sourceFile);
  // require the canonical source to remain a compiler module
  if (!module) {
    throw new SsrRendererGenerationError(
      "missing compiler SSR renderer module"
    );
  }
  const exports = new Map();
  // reject merged and re-exported declarations
  for (const symbol of checker.getExportsOfModule(module)) {
    const declarations = symbol.declarations ?? [];
    const [node] = declarations;
    // every classified export must be one local declaration
    if (declarations.length !== 1 || node?.getSourceFile() !== sourceFile) {
      throw new SsrRendererGenerationError(
        `SSR renderer contract: unsupported export ${symbol.getName()}`
      );
    }
    exports.set(symbol.getName(), node);
  }
  const actual = [...exports.keys()].sort().join(",");
  const expected = [...EXPECTED_EXPORTS].sort().join(",");
  // new or missing exports require an explicit classification
  if (actual !== expected) {
    throw new SsrRendererGenerationError(
      `SSR renderer contract: expected exports ${expected}; received ${actual}`
    );
  }
  return exports;
}

// require one exact exported declaration kind
function requiredExport(exports, name, predicate, kind) {
  const node = exports.get(name);
  // fail when a selected root changes kind or visibility
  if (!node || !predicate(node)) {
    throw new SsrRendererGenerationError(
      `${name}: expected one exported ${kind}`
    );
  }
  return node;
}

// read artifact version without conflating it with transport protocol version
function artifactVersion(node) {
  const initializer = node.initializer;
  const literal = ts.isAsExpression(initializer)
    ? initializer.expression
    : undefined;
  // require the exact immutable reviewed artifact value
  if (
    !(node.parent.flags & ts.NodeFlags.Const) ||
    !ts.isAsExpression(initializer) ||
    !ts.isTypeReferenceNode(initializer.type) ||
    !ts.isIdentifier(initializer.type.typeName) ||
    initializer.type.typeName.text !== "const" ||
    initializer.type.typeArguments?.length ||
    !literal ||
    !ts.isNumericLiteral(literal) ||
    literal.text !== "1"
  ) {
    throw new SsrRendererGenerationError(
      "PUBLIC_SSR_RENDERER_ARTIFACT_VERSION: expected 1 as const"
    );
  }
  return 1;
}

// classify one exact interface property type without structural widening
function propertyKind(property, expectedName, expectedKind) {
  // fields must remain required identifier properties
  if (
    !ts.isIdentifier(property.name) ||
    property.name.text !== expectedName ||
    property.questionToken ||
    property.modifiers?.length ||
    property.initializer
  ) {
    throw new SsrRendererGenerationError(
      `${expectedName}: expected one required interface property`
    );
  }
  const type = property.type;
  const matches =
    (expectedKind === "number" && type?.kind === ts.SyntaxKind.NumberKeyword) ||
    (expectedKind === "string" && type?.kind === ts.SyntaxKind.StringKeyword) ||
    (expectedKind === "validated-snapshot-json" &&
      type?.kind === ts.SyntaxKind.UnknownKeyword) ||
    (expectedKind === "snapshot" &&
      type &&
      ts.isLiteralTypeNode(type) &&
      ts.isStringLiteral(type.literal) &&
      type.literal.text === "snapshot");
  // unknown snapshot is classified as requiring the existing validated boundary
  if (!matches) {
    throw new SsrRendererGenerationError(
      `${expectedName}: expected exact ${expectedKind} field type`
    );
  }
  return [expectedName, expectedKind];
}

// validate one complete interface and preserve source field order
function exactDataInterface(node, name, expected) {
  // inheritance, generics, and non-property members change the wire schema
  if (
    node.typeParameters?.length ||
    node.heritageClauses?.length ||
    node.members.length !== expected.length ||
    !node.members.every(ts.isPropertySignature)
  ) {
    throw new SsrRendererGenerationError(
      `${name}: expected exactly ${expected.length} data fields`
    );
  }
  return node.members.map((property, index) =>
    propertyKind(property, expected[index][0], expected[index][1])
  );
}

// validate the Node-only artifact callable without projecting Rust execution
function validateArtifact(
  node,
  versionDeclaration,
  input,
  result,
  checker,
  program
) {
  // artifact surface remains exactly version plus callable
  if (
    node.typeParameters?.length ||
    node.heritageClauses?.length ||
    node.members.length !== 2
  ) {
    throw new SsrRendererGenerationError(
      "PublicSsrRendererArtifact: expected exact version and callable members"
    );
  }
  const [version, callable] = node.members;
  const versionType = ts.isPropertySignature(version)
    ? version.type
    : undefined;
  const versionDeclarations =
    versionType &&
    ts.isTypeQueryNode(versionType) &&
    ts.isIdentifier(versionType.exprName)
      ? checker.getSymbolAtLocation(versionType.exprName)?.declarations
      : undefined;
  // artifact version must reference the exact artifact constant
  if (
    !ts.isPropertySignature(version) ||
    !ts.isIdentifier(version.name) ||
    version.name.text !== "artifactVersion" ||
    version.questionToken ||
    !versionType ||
    !ts.isTypeQueryNode(versionType) ||
    versionDeclarations?.length !== 1 ||
    versionDeclarations[0] !== versionDeclaration
  ) {
    throw new SsrRendererGenerationError(
      "PublicSsrRendererArtifact.artifactVersion: expected exact artifact version type"
    );
  }
  const [parameter] = ts.isMethodSignature(callable) ? callable.parameters : [];
  const returnType = ts.isMethodSignature(callable) ? callable.type : undefined;
  const promiseResult =
    returnType &&
    ts.isTypeReferenceNode(returnType) &&
    ts.isIdentifier(returnType.typeName) &&
    returnType.typeName.text === "Promise" &&
    returnType.typeArguments?.length === 1
      ? returnType.typeArguments[0]
      : undefined;
  const defaultLibraryPromise =
    returnType &&
    ts.isTypeReferenceNode(returnType) &&
    isDefaultLibraryPromise(returnType.typeName, checker, program);
  // a same-spelled local generic is not the asynchronous built-in callable contract
  if (promiseResult && !defaultLibraryPromise) {
    throw new SsrRendererGenerationError(
      "PublicSsrRendererArtifact.renderPublicSsrDocument: expected compiler default-library Promise"
    );
  }
  // callable stays Node-only and bound to exact input/result declarations
  if (
    !ts.isMethodSignature(callable) ||
    !ts.isIdentifier(callable.name) ||
    callable.name.text !== "renderPublicSsrDocument" ||
    callable.questionToken ||
    callable.typeParameters?.length ||
    callable.parameters.length !== 1 ||
    !parameter ||
    !ts.isIdentifier(parameter.name) ||
    parameter.name.text !== "input" ||
    parameter.questionToken ||
    parameter.dotDotDotToken ||
    parameter.initializer ||
    !parameter.type ||
    !referencesDeclaration(parameter.type, input, checker) ||
    !defaultLibraryPromise ||
    !promiseResult ||
    !referencesDeclaration(promiseResult, result, checker)
  ) {
    throw new SsrRendererGenerationError(
      "PublicSsrRendererArtifact.renderPublicSsrDocument: expected exact Node-only callable"
    );
  }
}

// classify the startup protocol and canonical operation-manifest identity
function buildReadySchema(protocolSourcePath, operationsSourcePath) {
  const protocol = parseSource(protocolSourcePath, "SSR renderer protocol");
  const operations = parseSource(
    operationsSourcePath,
    "backend operations contract"
  );
  const version = topLevelDeclaration(
    protocol.sourceFile,
    "SSR_RENDERER_PROTOCOL_VERSION",
    ts.isVariableDeclaration,
    "const"
  );
  const ready = topLevelDeclaration(
    protocol.sourceFile,
    "SsrRendererReadyEnvelope",
    ts.isInterfaceDeclaration,
    "interface"
  );
  const manifest = topLevelDeclaration(
    operations.sourceFile,
    "BACKEND_OPERATIONS_MANIFEST_VERSION",
    ts.isVariableDeclaration,
    "const"
  );
  return {
    fields: readyEnvelope(ready),
    operationManifestVersion: operationManifestVersion(manifest),
    protocolVersion: protocolVersion(version),
  };
}

// compile and validate the complete renderer artifact contract
function buildSchema(sourcePath, protocolSourcePath, operationsSourcePath) {
  const program = ts.createProgram([sourcePath], {
    module: ts.ModuleKind.ESNext,
    moduleResolution: ts.ModuleResolutionKind.Bundler,
    noEmit: true,
    strict: true,
    target: ts.ScriptTarget.ES2022,
  });
  const diagnostics = ts.getPreEmitDiagnostics(program);
  // reject compiler-invalid source before AST classification
  if (diagnostics.length > 0) {
    throw new SsrRendererGenerationError(
      `typescript compiler rejected SSR renderer contract:\n${diagnostics
        .map((item) => ts.flattenDiagnosticMessageText(item.messageText, "\n"))
        .join("\n")}`
    );
  }
  const sourceFile = program.getSourceFile(sourcePath);
  // require the exact compiler root
  if (!sourceFile) {
    throw new SsrRendererGenerationError(
      "compiler did not load SSR renderer source"
    );
  }
  const checker = program.getTypeChecker();
  const exports = directExports(sourceFile, checker);
  const version = requiredExport(
    exports,
    "PUBLIC_SSR_RENDERER_ARTIFACT_VERSION",
    ts.isVariableDeclaration,
    "const"
  );
  const input = requiredExport(
    exports,
    "PublicSsrRenderDocumentInput",
    ts.isInterfaceDeclaration,
    "interface"
  );
  const result = requiredExport(
    exports,
    "PublicSsrRenderDocumentResult",
    ts.isInterfaceDeclaration,
    "interface"
  );
  const artifact = requiredExport(
    exports,
    "PublicSsrRendererArtifact",
    ts.isInterfaceDeclaration,
    "interface"
  );
  const schema = {
    artifactVersion: artifactVersion(version),
    callable: "renderPublicSsrDocument: Node-only callable",
    input: exactDataInterface(
      input,
      "PublicSsrRenderDocumentInput",
      INPUT_SCHEMA
    ),
    result: exactDataInterface(
      result,
      "PublicSsrRenderDocumentResult",
      RESULT_SCHEMA
    ),
    ready: buildReadySchema(protocolSourcePath, operationsSourcePath),
    snapshotBoundary:
      "snapshot: unknown requires existing OwnedValidatedSnapshot validation boundary",
  };
  validateArtifact(artifact, version, input, result, checker, program);
  return schema;
}

// convert one compiler classification to a closed Rust variant
function rustKind(kind) {
  const variants = {
    number: "Number",
    snapshot: "SnapshotMode",
    string: "String",
    "validated-snapshot-json": "ValidatedSnapshotJson",
  };
  const variant = variants[kind];
  // each classification requires one reviewed Rust representation
  if (!variant) {
    throw new SsrRendererGenerationError(
      `unsupported renderer field kind ${kind}`
    );
  }
  return `SsrRendererFieldKind::${variant}`;
}

// derive the exact ordered object fragments from seven validated fields
function requestFragments(input) {
  const fragments = input.map(([name], index) =>
    index === 0 ? `{"${name}":` : `,"${name}":`
  );
  fragments.push("}");
  return fragments;
}

// derive exact ready JSON fragments around the two explicit startup identities
function readyFragments(schema) {
  return [
    `{"artifactVersion":${schema.artifactVersion},"buildIdentity":"`,
    `","kind":"ready","operationManifestVersion":"`,
    `","protocolVersion":${schema.ready.protocolVersion}}`,
  ];
}

// render immutable schema and fragments for direct Rust inclusion
function renderSchema(schema, sourceHash, protocolSourceHash) {
  const fields = (values) =>
    values
      .map(
        ([name, kind]) =>
          `    SsrRendererField { name: ${JSON.stringify(name)}, kind: ${rustKind(kind)} },`
      )
      .join("\n");
  const fragments = requestFragments(schema.input)
    .map((value) => `    b${JSON.stringify(value)},`)
    .join("\n");
  const ready = readyFragments(schema)
    .map((value) => `    b${JSON.stringify(value)},`)
    .join("\n");
  return `// @generated by rust/tools/generate-ssr-renderer-contract.mjs; do not edit.

pub const SSR_RENDERER_CONTRACT_SOURCE_SHA256: &str = ${JSON.stringify(sourceHash)};
pub const SSR_RENDERER_PROTOCOL_SOURCE_SHA256: &str = ${JSON.stringify(protocolSourceHash)};
pub const SSR_RENDERER_CONTRACT_SCHEMA_SHA256: &str = ${JSON.stringify(sha256(JSON.stringify(schema)))};
pub const PUBLIC_SSR_RENDERER_ARTIFACT_VERSION: u16 = ${schema.artifactVersion};
pub const SSR_RENDERER_PROTOCOL_VERSION: u16 = ${schema.ready.protocolVersion};
pub const PUBLIC_SSR_RENDER_DOCUMENT_MODE: &str = "snapshot";
pub const PUBLIC_SSR_RENDERER_CALLABLE_CLASSIFICATION: &str = ${JSON.stringify(schema.callable)};
pub const PUBLIC_SSR_RENDERER_SNAPSHOT_BOUNDARY: &str = ${JSON.stringify(schema.snapshotBoundary)};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum SsrRendererFieldKind { Number, String, ValidatedSnapshotJson, SnapshotMode }

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct SsrRendererField { pub name: &'static str, pub kind: SsrRendererFieldKind }

pub const PUBLIC_SSR_RENDER_INPUT_FIELDS: [SsrRendererField; 7] = [
${fields(schema.input)}
];

pub const PUBLIC_SSR_RENDER_RESULT_FIELDS: [SsrRendererField; 2] = [
${fields(schema.result)}
];

pub const PUBLIC_SSR_RENDER_INPUT_JSON_FRAGMENTS: [&[u8]; 8] = [
${fragments}
];

pub const SSR_RENDERER_READY_JSON_FRAGMENTS: [&[u8]; 3] = [
${ready}
];
`;
}

// materialize actual data types from the validated compiler schema
function renderDataSchema(schema, sourceHash) {
  const types = {
    number: "f64",
    string: "String",
    "validated-snapshot-json": "UnvalidatedJson<PublicSsrSnapshot>",
    snapshot: "PublicSsrRenderMode",
  };
  // every source property must retain a closed Rust type
  const fields = (entries) =>
    entries
      .map(([name, kind]) => {
        if (!types[kind])
          throw new SsrRendererGenerationError(`unsupported data type ${kind}`);
        const field = name.replace(/([a-z0-9])([A-Z])/g, "$1_$2").toLowerCase();
        return `    pub ${field}: ${types[kind]},`;
      })
      .join("\n");
  return `// @generated by rust/tools/generate-ssr-renderer-contract.mjs; do not edit.

use std::{fmt, marker::PhantomData};
use super::{generated_snapshot_contract::PublicSsrSnapshot, snapshot_json::{OwnedValidatedSnapshot, SnapshotJsonError}};

pub const SSR_RENDERER_DATA_SOURCE_SHA256: &str = "${sourceHash}";

/// Untrusted JSON identified by its eventual domain, without conferring validation.
#[derive(Clone, PartialEq)]
pub struct UnvalidatedJson<T> {
    bytes: Vec<u8>,
    domain: PhantomData<fn() -> T>,
}

impl<T> fmt::Debug for UnvalidatedJson<T> {
    /// do not include untrusted payload bytes in diagnostics
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.debug_struct("UnvalidatedJson").field("byte_count", &self.bytes.len()).finish()
    }
}

impl<T> UnvalidatedJson<T> {
    /// retain the original untrusted bytes
    pub fn from_bytes(bytes: Vec<u8>) -> Self {
        Self { bytes, domain: PhantomData }
    }
}

impl UnvalidatedJson<PublicSsrSnapshot> {
    /// transfer ownership through the existing exact-snapshot validator
    pub fn validate(self) -> Result<OwnedValidatedSnapshot, SnapshotJsonError> {
        OwnedValidatedSnapshot::from_json(self.bytes)
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum PublicSsrRenderMode {
    Snapshot,
}

impl PublicSsrRenderMode {
    /// return the sole canonical result mode
    pub const fn as_str(self) -> &'static str {
        "snapshot"
    }
}

// Source binding: shared/contracts/ssrRenderer.ts#PublicSsrRenderDocumentInput
/// Typed renderer data boundary; the validated fast path serializes directly.
#[derive(Clone, Debug, PartialEq)]
pub struct PublicSsrRenderDocumentInput {
${fields(schema.input)}
}

// Source binding: shared/contracts/ssrRenderer.ts#PublicSsrRenderDocumentResult
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct PublicSsrRenderDocumentResult {
${fields(schema.result)}
}

#[cfg(test)]
#[path = "generated_renderer_data_tests.rs"]
mod tests;
`;
}

// normalize generated Rust through the pinned formatter
function formatRust(source) {
  const result = spawnSync(
    "/home/linuxbrew/.linuxbrew/Cellar/rust/1.97.1/bin/rustfmt",
    ["--edition", "2024", "--emit", "stdout"],
    { encoding: "utf8", input: source }
  );
  // surface formatter startup failures
  if (result.error) {
    throw new SsrRendererGenerationError(
      `rustfmt failed: ${result.error.message}`
    );
  }
  // never emit Rust rejected by the pinned formatter
  if (result.status !== 0) {
    throw new SsrRendererGenerationError(
      `rustfmt rejected generated SSR renderer contract: ${result.stderr.trim()}`
    );
  }
  return result.stdout;
}

// generate canonical renderer schema and request fragments
export function generateSsrRendererContractSource({
  operationsSourcePath = DEFAULT_OPERATIONS_SOURCE,
  protocolSourcePath = DEFAULT_PROTOCOL_SOURCE,
  sourcePath = DEFAULT_SOURCE,
} = {}) {
  const resolved = path.resolve(sourcePath);
  const resolvedProtocol = path.resolve(protocolSourcePath);
  const resolvedOperations = path.resolve(operationsSourcePath);
  return formatRust(
    renderSchema(
      buildSchema(resolved, resolvedProtocol, resolvedOperations),
      sha256(fs.readFileSync(resolved)),
      sha256(fs.readFileSync(resolvedProtocol))
    )
  );
}

// derive materialized data from the same compiler-validated authority
export function generateSsrRendererDataSource({
  operationsSourcePath = DEFAULT_OPERATIONS_SOURCE,
  protocolSourcePath = DEFAULT_PROTOCOL_SOURCE,
  sourcePath = DEFAULT_SOURCE,
} = {}) {
  const resolved = path.resolve(sourcePath);
  return formatRust(
    renderDataSchema(
      buildSchema(
        resolved,
        path.resolve(protocolSourcePath),
        path.resolve(operationsSourcePath)
      ),
      sha256(fs.readFileSync(resolved))
    )
  );
}

// parse one narrow deterministic generator mode
function parseMode(argv) {
  // default invocation verifies checked-in output
  if (argv.length === 0) return "check";
  // accept exactly one reviewed output mode
  if (
    argv.length === 1 &&
    [
      "--check",
      "--stdout",
      "--write",
      "--data-check",
      "--data-stdout",
      "--data-write",
    ].includes(argv[0])
  ) {
    return argv[0].slice(2);
  }
  throw new SsrRendererGenerationError(
    "usage: node rust/tools/generate-ssr-renderer-contract.mjs [--check|--stdout|--write|--data-check|--data-stdout|--data-write]"
  );
}

// execute without importing or evaluating the TypeScript module
function main(argv) {
  const requestedMode = parseMode(argv);
  const data = requestedMode.startsWith("data-");
  const mode = data ? requestedMode.slice(5) : requestedMode;
  const outputPath = data ? DATA_OUTPUT : DEFAULT_OUTPUT;
  const source = data
    ? generateSsrRendererDataSource()
    : generateSsrRendererContractSource();
  // stdout mode performs no repository mutation
  if (mode === "stdout") {
    process.stdout.write(source);
    return;
  }
  // write atomically only to the assigned generated path
  if (mode === "write") {
    const temporary = `${outputPath}.${process.pid}.tmp`;
    fs.writeFileSync(temporary, source);
    fs.renameSync(temporary, outputPath);
    process.stdout.write(`wrote ${path.relative(ROOT, outputPath)}\n`);
    return;
  }
  // stale generated output fails with one exact recovery command
  if (
    !fs.existsSync(outputPath) ||
    fs.readFileSync(outputPath, "utf8") !== source
  ) {
    throw new SsrRendererGenerationError(
      `generated SSR renderer contract is stale; run with --${data ? "data-" : ""}write`
    );
  }
  process.stdout.write("generated SSR renderer contract is current\n");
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
    process.stderr.write(`generate-ssr-renderer-contract: ${message}\n`);
    process.exitCode = 1;
  }
}
