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
  "../../.."
);
const DEFAULT_SOURCE = path.join(REPOSITORY_ROOT, "shared/contracts/ota.ts");
const DEFAULT_OUTPUT = path.join(
  REPOSITORY_ROOT,
  "rust/src/api/ota_manifest_generated.rs"
);

const INTERFACES = {
  OtaAvailableUpdate: {
    checksum: { optional: false, type: "OtaSha256Checksum" },
    error: { optional: true, type: "never" },
    message: { optional: true, type: "string" },
    url: { optional: false, type: "OtaImmutableBundleUrl" },
    version: { optional: false, type: "OtaSemverVersion" },
  },
  OtaNoUpdate: {
    checksum: { optional: true, type: "never" },
    error: { optional: false, type: '"no_new_version_available"' },
    kind: { optional: false, type: '"up_to_date"' },
    message: { optional: false, type: "string" },
    url: { optional: true, type: "never" },
    version: { optional: true, type: "never" },
  },
  OtaRelease: {
    channel: { optional: false, type: "OtaChannel" },
    checksum: { optional: false, type: "OtaSha256Checksum" },
    url: { optional: false, type: "OtaImmutableBundleUrl" },
    version: { optional: false, type: "OtaSemverVersion" },
  },
  OtaUpdateRequest: {
    app_id: { optional: false, type: "string" },
    custom_id: { optional: true, type: "string" },
    device_id: { optional: false, type: "string" },
    is_emulator: { optional: false, type: "boolean" },
    is_prod: { optional: false, type: "boolean" },
    platform: { optional: false, type: "OtaPlatform" },
    plugin_version: { optional: false, type: "string" },
    version_build: { optional: false, type: "string" },
    version_code: { optional: false, type: "string" },
    version_name: {
      optional: false,
      type: '"builtin" | OtaAppVersion | OtaSemverVersion',
    },
    version_os: { optional: false, type: "string" },
  },
};
const ENV_KEY_TUPLES = new Map([
  ["OTA_CLIENT_ENV_KEYS", ["VITE_OTA_CHANNEL", "VITE_OTA_MANIFEST_URL"]],
  ["OTA_SERVER_ENV_KEYS", ["OTA_DEFAULT_CHANNEL", "OTA_RELEASES_BUCKET"]],
  ["OTA_PUBLISH_ENV_KEYS", ["OTA_CHANNEL", "OTA_RELEASE_VERSION"]],
  ["OTA_INFRA_ENV_KEYS", ["OTA_BUCKET_NAME", "OTA_DISTRIBUTION_DOMAIN"]],
]);
const EXPECTED_EXPORTS = [
  "OTA_CHANNELS",
  "OtaChannel",
  "OtaPlatform",
  "OtaAppVersion",
  "OtaSemverVersion",
  "OtaSha256Checksum",
  "OtaImmutableBundleUrl",
  "OtaUpdateRequest",
  "OtaAvailableUpdate",
  "OtaNoUpdate",
  "OtaUpdateManifest",
  "OtaRelease",
  ...ENV_KEY_TUPLES.keys(),
  "OtaClientEnvKey",
  "OtaClientEnvironment",
  "OtaClientConfig",
];

// report one fail-closed OTA contract error
class OtaManifestGenerationError extends Error {
  constructor(message) {
    super(message);
    this.name = "OtaManifestGenerationError";
  }
}

// hash canonical source or validated schema bytes
function sha256(value) {
  return crypto.createHash("sha256").update(value).digest("hex");
}

// normalize source type syntax without weakening it
function typeText(node) {
  return node.getText().replace(/\s+/g, " ").trim();
}

// convert one canonical environment key to a rust variant name
function rustTypeName(value) {
  const pieces = value.split(/[^A-Za-z0-9]+/).filter(Boolean);
  // reject literals that cannot name a rust variant
  if (pieces.length === 0) {
    throw new OtaManifestGenerationError(
      `cannot derive rust name from ${value}`
    );
  }
  return pieces
    .map((piece) => {
      const lower = piece.toLowerCase();
      return `${lower[0].toUpperCase()}${lower.slice(1)}`;
    })
    .join("");
}

// collect direct compiler-bound exports from the canonical file
function directExports(sourceFile, checker) {
  const module = checker.getSymbolAtLocation(sourceFile);
  // require the canonical source to remain a module
  if (!module) {
    throw new OtaManifestGenerationError("missing compiler OTA module");
  }
  const exports = new Map();
  // retain only local single-declaration export provenance
  for (const symbol of checker.getExportsOfModule(module)) {
    const [node] = symbol.declarations ?? [];
    // reject merged or re-exported canonical declarations
    if (
      symbol.declarations?.length !== 1 ||
      !node ||
      node.getSourceFile() !== sourceFile
    ) {
      throw new OtaManifestGenerationError(
        `OTA contract: unsupported export ${symbol.getName()}`
      );
    }
    exports.set(symbol.getName(), node);
  }
  const actual = [...exports.keys()].sort().join(",");
  // fail closed when this canonical file gains an unclassified direct export
  if (actual !== [...EXPECTED_EXPORTS].sort().join(",")) {
    throw new OtaManifestGenerationError(
      `OTA contract: expected exports ${[...EXPECTED_EXPORTS].sort().join(",")}; received ${actual}`
    );
  }
  return exports;
}

// require one exact exported declaration kind
function requiredExport(exports, name, predicate, kind) {
  const node = exports.get(name);
  // fail when a selected root changes declaration kind or visibility
  if (!node || !predicate(node)) {
    throw new OtaManifestGenerationError(
      `${name}: expected one exported ${kind}`
    );
  }
  return node;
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

// read one exact readonly string tuple without executing typescript
function readonlyStringTuple(node, name, expected) {
  const initializer = node.initializer;
  const tuple =
    initializer && ts.isAsExpression(initializer)
      ? initializer.expression
      : undefined;
  // require one const declaration sealed by an as-const assertion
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
    throw new OtaManifestGenerationError(
      `${name}: expected one readonly string tuple`
    );
  }
  const values = tuple.elements.map((element) => element.text);
  // preserve the exact reviewed values and order
  if (values.join(",") !== expected.join(",")) {
    throw new OtaManifestGenerationError(
      `${name}: expected ${expected.join(",")}; received ${values.join(",")}`
    );
  }
  return values;
}

// validate the exact client-key tuple indexed alias
function validateClientEnvKey(aliasNode, clientKeys, checker) {
  const indexed = aliasNode.type;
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
  // require (typeof exact client tuple)[number] without widening
  if (
    aliasNode.typeParameters?.length ||
    !ts.isIndexedAccessTypeNode(indexed) ||
    indexed.indexType.kind !== ts.SyntaxKind.NumberKeyword ||
    !query ||
    !ts.isTypeQueryNode(query) ||
    !ts.isIdentifier(query.exprName) ||
    query.exprName.text !== "OTA_CLIENT_ENV_KEYS" ||
    declarations?.length !== 1 ||
    declarations[0] !== clientKeys
  ) {
    throw new OtaManifestGenerationError(
      "OtaClientEnvKey: expected (typeof OTA_CLIENT_ENV_KEYS)[number]"
    );
  }
}

// validate real Partial<Record<Key, string or undefined>> provenance
function validateClientEnvironment(node, keyAlias, checker, program) {
  const partial = node.type;
  const [record] = ts.isTypeReferenceNode(partial)
    ? (partial.typeArguments ?? [])
    : [];
  const [key, value] =
    record && ts.isTypeReferenceNode(record)
      ? (record.typeArguments ?? [])
      : [];
  const partialDeclarations =
    ts.isTypeReferenceNode(partial) && ts.isIdentifier(partial.typeName)
      ? checker.getSymbolAtLocation(partial.typeName)?.declarations
      : undefined;
  const recordDeclarations =
    record && ts.isTypeReferenceNode(record) && ts.isIdentifier(record.typeName)
      ? checker.getSymbolAtLocation(record.typeName)?.declarations
      : undefined;
  const valueParts = value && ts.isUnionTypeNode(value) ? value.types : [];
  // require the exact default-library utility graph and undefined value member
  if (
    node.typeParameters?.length ||
    !ts.isTypeReferenceNode(partial) ||
    !ts.isIdentifier(partial.typeName) ||
    partial.typeName.text !== "Partial" ||
    partial.typeArguments?.length !== 1 ||
    partialDeclarations?.length !== 1 ||
    !program.isSourceFileDefaultLibrary(
      partialDeclarations[0].getSourceFile()
    ) ||
    !record ||
    !ts.isTypeReferenceNode(record) ||
    !ts.isIdentifier(record.typeName) ||
    record.typeName.text !== "Record" ||
    record.typeArguments?.length !== 2 ||
    recordDeclarations?.length !== 1 ||
    !program.isSourceFileDefaultLibrary(
      recordDeclarations[0].getSourceFile()
    ) ||
    !key ||
    !referencesDeclaration(key, keyAlias, checker) ||
    valueParts.length !== 2 ||
    !valueParts.some((part) => part.kind === ts.SyntaxKind.StringKeyword) ||
    !valueParts.some((part) => part.kind === ts.SyntaxKind.UndefinedKeyword)
  ) {
    throw new OtaManifestGenerationError(
      "OtaClientEnvironment: expected exact default-library Partial<Record<OtaClientEnvKey, string | undefined>>"
    );
  }
}

// validate the exact required client configuration interface
function validateClientConfig(node, channelAlias, checker) {
  // reject inheritance and generics that could add implicit fields
  if (node.typeParameters?.length || node.heritageClauses?.length) {
    throw new OtaManifestGenerationError(
      "OtaClientConfig: inheritance and generics are unsupported"
    );
  }
  const fields = new Map();
  // admit only the two required typed properties
  for (const member of node.members) {
    if (
      !ts.isPropertySignature(member) ||
      !member.type ||
      member.questionToken ||
      !ts.isIdentifier(member.name)
    ) {
      throw new OtaManifestGenerationError(
        "OtaClientConfig: unsupported member"
      );
    }
    // reject repeated fields instead of accepting the last declaration
    if (fields.has(member.name.text)) {
      throw new OtaManifestGenerationError(
        `OtaClientConfig: duplicate field ${member.name.text}`
      );
    }
    fields.set(member.name.text, member);
  }
  const actual = [...fields.keys()].sort().join(",");
  // require the complete current configuration shape
  if (actual !== "channel,manifestUrl") {
    throw new OtaManifestGenerationError(
      `OtaClientConfig: expected fields channel,manifestUrl; received ${actual}`
    );
  }
  // require the exact channel alias and manifest URL string
  if (
    !referencesDeclaration(fields.get("channel").type, channelAlias, checker) ||
    fields.get("manifestUrl").type.kind !== ts.SyntaxKind.StringKeyword
  ) {
    throw new OtaManifestGenerationError(
      "OtaClientConfig: unsupported field type"
    );
  }
}

// locate one uniquely named declaration
function declaration(sourceFile, name, predicate) {
  const matches = sourceFile.statements.filter(
    (statement) => predicate(statement) && statement.name?.text === name
  );
  // reject missing or merged canonical declarations
  if (matches.length !== 1) {
    throw new OtaManifestGenerationError(`${name}: expected one declaration`);
  }
  return matches[0];
}

// validate the ordered OTA channel tuple through its direct export
function otaChannels(exports) {
  return readonlyStringTuple(
    requiredExport(exports, "OTA_CHANNELS", ts.isVariableDeclaration, "const"),
    "OTA_CHANNELS",
    ["development", "staging", "production"]
  );
}

// validate one exact type alias source shape
function alias(sourceFile, name, expected) {
  const node = declaration(sourceFile, name, ts.isTypeAliasDeclaration);
  const actual = typeText(node.type);
  // reject wire alias drift
  if (actual !== expected) {
    throw new OtaManifestGenerationError(
      `${name}: expected ${expected}; received ${actual}`
    );
  }
  return actual;
}

// validate one exact interface field map
function interfaceSchema(sourceFile, name, expected) {
  const node = declaration(sourceFile, name, ts.isInterfaceDeclaration);
  const fields = new Map();
  // classify every interface member
  for (const member of node.members) {
    // reject methods, computed names, and untyped members
    if (
      !ts.isPropertySignature(member) ||
      !member.type ||
      !ts.isIdentifier(member.name)
    ) {
      throw new OtaManifestGenerationError(`${name}: unsupported member`);
    }
    fields.set(member.name.text, {
      optional: member.questionToken !== undefined,
      type: typeText(member.type),
    });
  }
  const actualNames = [...fields.keys()].sort();
  const expectedNames = Object.keys(expected).sort();
  // reject public field widening or omission
  if (actualNames.join(",") !== expectedNames.join(",")) {
    throw new OtaManifestGenerationError(
      `${name}: expected fields ${expectedNames.join(",")}; received ${actualNames.join(",")}`
    );
  }
  // preserve exact optionality and field types
  for (const [field, descriptor] of Object.entries(expected)) {
    const actual = fields.get(field);
    // reject optionality or type drift
    if (
      actual.optional !== descriptor.optional ||
      actual.type !== descriptor.type
    ) {
      throw new OtaManifestGenerationError(
        `${name}.${field}: expected ${descriptor.optional ? "optional " : "required "}${descriptor.type}; received ${actual.optional ? "optional " : "required "}${actual.type}`
      );
    }
  }
  return Object.fromEntries([...fields].sort());
}

// compile and validate the route-reachable OTA graph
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
    throw new OtaManifestGenerationError(
      `typescript compiler rejected OTA contract:\n${diagnostics
        .map((diagnostic) =>
          ts.flattenDiagnosticMessageText(diagnostic.messageText, "\n")
        )
        .join("\n")}`
    );
  }
  const sourceFile = program.getSourceFile(sourcePath);
  // require the exact compiler root
  if (!sourceFile) {
    throw new OtaManifestGenerationError("compiler did not load OTA source");
  }
  const checker = program.getTypeChecker();
  const exports = directExports(sourceFile, checker);
  const environmentKeys = {};
  // validate every ordered environment-key tuple independently
  for (const [name, expected] of ENV_KEY_TUPLES) {
    environmentKeys[name] = readonlyStringTuple(
      requiredExport(exports, name, ts.isVariableDeclaration, "const"),
      name,
      expected
    );
  }
  const clientKeys = requiredExport(
    exports,
    "OTA_CLIENT_ENV_KEYS",
    ts.isVariableDeclaration,
    "const"
  );
  const clientKeyAlias = requiredExport(
    exports,
    "OtaClientEnvKey",
    ts.isTypeAliasDeclaration,
    "type alias"
  );
  const clientEnvironment = requiredExport(
    exports,
    "OtaClientEnvironment",
    ts.isTypeAliasDeclaration,
    "type alias"
  );
  const clientConfig = requiredExport(
    exports,
    "OtaClientConfig",
    ts.isInterfaceDeclaration,
    "interface"
  );
  const channelAlias = requiredExport(
    exports,
    "OtaChannel",
    ts.isTypeAliasDeclaration,
    "type alias"
  );
  validateClientEnvKey(clientKeyAlias, clientKeys, checker);
  validateClientEnvironment(
    clientEnvironment,
    clientKeyAlias,
    checker,
    program
  );
  validateClientConfig(clientConfig, channelAlias, checker);
  return {
    aliases: {
      OtaAppVersion: alias(
        sourceFile,
        "OtaAppVersion",
        "`${number}.${number}`"
      ),
      OtaChannel: alias(
        sourceFile,
        "OtaChannel",
        "(typeof OTA_CHANNELS)[number]"
      ),
      OtaImmutableBundleUrl: alias(
        sourceFile,
        "OtaImmutableBundleUrl",
        "string"
      ),
      OtaPlatform: alias(sourceFile, "OtaPlatform", '"android" | "ios"'),
      OtaSemverVersion: alias(
        sourceFile,
        "OtaSemverVersion",
        "| `${number}.${number}.${number}` | `${number}.${number}.${number}-${string}` | `${number}.${number}.${number}+${string}` | `${number}.${number}.${number}-${string}+${string}`"
      ),
      OtaSha256Checksum: alias(sourceFile, "OtaSha256Checksum", "string"),
      OtaUpdateManifest: alias(
        sourceFile,
        "OtaUpdateManifest",
        "OtaAvailableUpdate | OtaNoUpdate"
      ),
    },
    channels: otaChannels(exports),
    clientConfig: {
      channel: "OtaChannel",
      manifestUrl: "string",
    },
    clientEnvironment: {
      key: "OtaClientEnvKey",
      missing: "map absence",
      presentUndefined: "None",
      value: "string | undefined",
    },
    environmentKeys,
    interfaces: Object.fromEntries(
      Object.entries(INTERFACES).map(([name, expected]) => [
        name,
        interfaceSchema(sourceFile, name, expected),
      ])
    ),
  };
}

// render the compiler-validated OTA wire graph
function renderSchema(schema, sourceHash) {
  const environmentConstants = Object.entries(schema.environmentKeys)
    .map(
      ([name, values]) =>
        `pub const ${name}: &[&str] = &[${values.map(JSON.stringify).join(", ")}];`
    )
    .join("\n");
  const clientKeyVariants = schema.environmentKeys.OTA_CLIENT_ENV_KEYS.map(
    (value) => `    ${rustTypeName(value)},`
  ).join("\n");
  const clientKeyStrings = schema.environmentKeys.OTA_CLIENT_ENV_KEYS.map(
    (value) =>
      `            Self::${rustTypeName(value)} => ${JSON.stringify(value)},`
  ).join("\n");
  return `// @generated by rust/src/api/ota_manifest_contract_generator.mjs; do not edit.

#![allow(dead_code)] // isolated api consumers expose disjoint generated contract slices

extern crate alloc;

use alloc::{collections::BTreeMap, string::String};

pub const OTA_MANIFEST_SCHEMA_SHA256: &str = ${JSON.stringify(sha256(JSON.stringify(schema)))};
pub const OTA_MANIFEST_SOURCE_SHA256: &str = ${JSON.stringify(sourceHash)};

${environmentConstants}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum OtaChannel {
    Development,
    Staging,
    Production,
}

impl OtaChannel {
    /// return the exact typescript wire literal
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Development => "development",
            Self::Staging => "staging",
            Self::Production => "production",
        }
    }
}

#[allow(clippy::enum_variant_names)] // preserve exact environment-key-derived variants
#[derive(Clone, Copy, Debug, Eq, Hash, Ord, PartialEq, PartialOrd)]
pub enum OtaClientEnvKey {
${clientKeyVariants}
}

impl OtaClientEnvKey {
    /// return the exact typescript wire literal
    pub const fn as_str(self) -> &'static str {
        match self {
${clientKeyStrings}
        }
    }
}

/// map absence is missing while a present None is typescript undefined, not JSON null
pub type OtaClientEnvironment = BTreeMap<OtaClientEnvKey, Option<String>>;

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct OtaClientConfig {
    pub channel: OtaChannel,
    pub manifest_url: String,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum OtaPlatform {
    Android,
    Ios,
}

impl OtaPlatform {
    /// return the exact typescript wire literal
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Android => "android",
            Self::Ios => "ios",
        }
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct OtaUpdateRequest {
    pub app_id: String,
    pub custom_id: Option<String>,
    pub device_id: String,
    pub is_emulator: bool,
    pub is_prod: bool,
    pub platform: OtaPlatform,
    pub plugin_version: String,
    pub version_build: String,
    pub version_code: String,
    pub version_name: String,
    pub version_os: String,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct OtaAvailableUpdate {
    pub checksum: String,
    pub message: Option<String>,
    pub url: String,
    pub version: String,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct OtaNoUpdate {
    pub error: &'static str,
    pub kind: &'static str,
    pub message: &'static str,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum OtaUpdateManifest {
    Available(OtaAvailableUpdate),
    NoUpdate(OtaNoUpdate),
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct OtaRelease {
    pub channel: OtaChannel,
    pub checksum: String,
    pub url: String,
    pub version: String,
}
`;
}

// normalize generated Rust through the pinned formatter
function formatRust(source) {
  const result = spawnSync(
    "/home/linuxbrew/.linuxbrew/Cellar/rust/1.97.1/bin/rustfmt",
    ["--edition", "2024", "--emit", "stdout"],
    { encoding: "utf8", input: source }
  );
  // reject formatter execution failure
  if (result.error) {
    throw new OtaManifestGenerationError(
      `rustfmt failed: ${result.error.message}`
    );
  }
  // reject invalid emitted Rust
  if (result.status !== 0) {
    throw new OtaManifestGenerationError(
      `rustfmt rejected generated OTA contract: ${result.stderr.trim()}`
    );
  }
  return result.stdout;
}

// generate the canonical OTA request, response, and release graph
export function generateOtaManifestContractSource({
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
  throw new OtaManifestGenerationError(
    "usage: node rust/src/api/ota_manifest_contract_generator.mjs [--check|--stdout|--write]"
  );
}

// execute one generator command
function main(argv) {
  const mode = parseMode(argv);
  const source = generateOtaManifestContractSource();
  // print without mutation
  if (mode === "stdout") {
    process.stdout.write(source);
    return;
  }
  // write atomically inside the owned api directory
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
    throw new OtaManifestGenerationError(
      "generated OTA manifest contract is stale; run with --write"
    );
  }
  process.stdout.write("generated OTA manifest contract is current\n");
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
    process.stderr.write(`ota-manifest-contract: ${message}\n`);
    process.exitCode = 1;
  }
}
