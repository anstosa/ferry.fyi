#!/usr/bin/env node

import crypto from "node:crypto";
import { spawnSync } from "node:child_process";
import fs from "node:fs";
import path from "node:path";
import process from "node:process";
import { fileURLToPath } from "node:url";

import ts from "typescript";

const ROOT = path.resolve(
  path.dirname(fileURLToPath(import.meta.url)),
  "../.."
);
const INVENTORY_PATH = "docs/backend-inventory/shared-contract-inventory.json";
const OUTPUT_PATH = "rust/src/contract/generated_temporal.rs";
const BINDINGS = Object.freeze([
  {
    construct: "LuxonDateTime",
    name: "AlertRuleMatchInput",
    path: "shared/lib/alertSubscriptions.ts",
    policy: "luxon-zoned-datetime",
    targetDomain: "LuxonZonedDateTime",
  },
  {
    construct: "LuxonDateTime",
    name: "SailingAlertRuleInput",
    path: "shared/lib/alertSubscriptions.ts",
    policy: "luxon-zoned-datetime",
    targetDomain: "LuxonZonedDateTime",
  },
  {
    construct: "LuxonDateTime",
    name: "ProjectedTiming",
    path: "shared/lib/projectedTiming.ts",
    policy: "luxon-zoned-datetime",
    targetDomain: "LuxonZonedDateTime",
  },
  {
    construct: "Date",
    name: "SsrRefreshWindow",
    path: "shared/lib/ssrRefreshWindow.ts",
    policy: "javascript-date-instant",
    targetDomain: "JavaScriptDateInstant",
  },
]);
const NAMED_TYPE_MAPPINGS = new Map([
  [
    "AlertSubscriptionChannel",
    {
      declarationKind: ts.isTypeAliasDeclaration,
      owner: "shared/contracts/user.ts",
      rustType: "AlertSubscriptionChannel",
    },
  ],
  [
    "DateTime",
    {
      declarationKind: ts.isClassDeclaration,
      owner: "node_modules/@types/luxon/src/datetime.d.ts",
      rustType: "LuxonZonedDateTime",
    },
  ],
]);

// report one stable source-generation failure
export class TemporalContractGenerationError extends Error {
  // retain a distinct class for drift tests
  constructor(message) {
    super(message);
    this.name = "TemporalContractGenerationError";
  }
}

// hash exact source or descriptor bytes
const sha256 = (value) =>
  crypto.createHash("sha256").update(value).digest("hex");

// convert one TypeScript identifier to a Rust field
function rustFieldName(value) {
  return value.replace(/([a-z0-9])([A-Z])/gu, "$1_$2").toLowerCase();
}

// convert one source label to a Rust type fragment
function rustTypeName(value) {
  const words = value
    .replace(/([a-z0-9])([A-Z])/gu, "$1 $2")
    .split(/[^A-Za-z0-9]+/u)
    .filter(Boolean);
  // reject names without one static identifier fragment
  if (words.length === 0) {
    throw new TemporalContractGenerationError(
      `cannot derive Rust type name from ${value}`
    );
  }
  const name = words
    .map((word) => `${word[0].toUpperCase()}${word.slice(1)}`)
    .join("");
  // prefix source literals that cannot begin a Rust identifier
  return /^\d/u.test(name) ? `Value${name}` : name;
}

// encode one reviewed source literal as Rust
function rustString(value) {
  // keep generated mapping evidence printable and reviewable
  if (!value.isWellFormed()) {
    throw new TemporalContractGenerationError("ill-formed source string");
  }
  return JSON.stringify(value);
}

// create a strict compiler over canonical or mutation source bytes
function createCompiler(root, sourceTexts) {
  const absoluteOverrides = new Map(
    Object.entries(sourceTexts).map(([relativePath, text]) => [
      path.resolve(root, relativePath),
      text,
    ])
  );
  const rootNames = [...new Set(BINDINGS.map((binding) => binding.path))].map(
    (relativePath) => path.resolve(root, relativePath)
  );
  const options = {
    baseUrl: root,
    ignoreDeprecations: "6.0",
    module: ts.ModuleKind.ESNext,
    moduleResolution: ts.ModuleResolutionKind.Bundler,
    noEmit: true,
    skipLibCheck: true,
    strict: true,
    target: ts.ScriptTarget.ES2022,
  };
  const host = ts.createCompilerHost(options, true);
  const readFile = host.readFile.bind(host);
  const fileExists = host.fileExists.bind(host);
  const getSourceFile = host.getSourceFile.bind(host);
  // expose mutation bytes to module resolution
  host.fileExists = (filename) =>
    absoluteOverrides.has(path.resolve(filename)) || fileExists(filename);
  // read exact mutation bytes without changing repository files
  host.readFile = (filename) =>
    absoluteOverrides.get(path.resolve(filename)) ?? readFile(filename);
  // compile overridden sources through the real TypeScript parser
  host.getSourceFile = (filename, languageVersion, onError, shouldCreate) => {
    const override = absoluteOverrides.get(path.resolve(filename));
    // create the compiler node from exact override bytes
    if (override !== undefined) {
      return ts.createSourceFile(
        filename,
        override,
        languageVersion,
        true,
        ts.ScriptKind.TS
      );
    }
    return getSourceFile(filename, languageVersion, onError, shouldCreate);
  };
  const program = ts.createProgram(rootNames, options, host);
  const diagnostics = ts.getPreEmitDiagnostics(program);
  // reject compiler-invalid contract graphs before extraction
  if (diagnostics.length > 0) {
    throw new TemporalContractGenerationError(
      `TypeScript compiler rejected temporal contracts:\n${diagnostics
        .map((diagnostic) =>
          ts.flattenDiagnosticMessageText(diagnostic.messageText, "\n")
        )
        .join("\n")}`
    );
  }
  return { absoluteOverrides, checker: program.getTypeChecker(), program };
}

// read canonical bytes or one mutation override
function sourceText(root, compiler, relativePath) {
  const absolutePath = path.resolve(root, relativePath);
  return (
    compiler.absoluteOverrides.get(absolutePath) ??
    fs.readFileSync(absolutePath, "utf8")
  );
}

// require one exact exported interface declaration
function exportedInterface(program, root, binding) {
  const absolutePath = path.resolve(root, binding.path);
  const source = program.getSourceFile(absolutePath);
  // require the compiler to retain the selected source root
  if (!source) {
    throw new TemporalContractGenerationError(
      `${binding.path}#${binding.name}: source not loaded`
    );
  }
  const matches = source.statements.filter(
    (statement) =>
      ts.isInterfaceDeclaration(statement) &&
      statement.name.text === binding.name &&
      statement.modifiers?.some(
        (modifier) => modifier.kind === ts.SyntaxKind.ExportKeyword
      )
  );
  // reject renamed, merged, moved, or non-interface authorities
  if (matches.length !== 1) {
    throw new TemporalContractGenerationError(
      `${binding.path}#${binding.name}: expected one exported interface`
    );
  }
  return { declaration: matches[0], source };
}

// validate one inventory review and declaration fingerprint
function validateInventoryBinding(inventory, binding, declaration, source) {
  const id = `${binding.path}#${binding.name}`;
  const rows = inventory.bindings.filter((item) => item.id === id);
  // require one canonical inventory identity
  if (rows.length !== 1) {
    throw new TemporalContractGenerationError(
      `${id}: expected one inventory row`
    );
  }
  const row = rows[0];
  // require the approved semantic classification
  if (row.review?.classification !== "explicit-semantic-library-mapping") {
    throw new TemporalContractGenerationError(
      `${id}: expected explicit-semantic-library-mapping review`
    );
  }
  const mappings = row.review.semanticMappings ?? [];
  // require the one approved construct policy and target domain
  if (
    mappings.length !== 1 ||
    mappings[0].construct !== binding.construct ||
    mappings[0].direction !== "data" ||
    mappings[0].policy !== binding.policy ||
    mappings[0].targetDomain !== binding.targetDomain ||
    !mappings[0].symbolEvidence?.includes(id)
  ) {
    throw new TemporalContractGenerationError(
      `${id}: semantic mapping review drifted`
    );
  }
  const position = source.getLineAndCharacterOfPosition(
    declaration.getStart(source)
  );
  const expectedTuple = [
    binding.path,
    "InterfaceDeclaration",
    binding.name,
    position.line + 1,
    position.character + 1,
    sha256(declaration.getText(source)),
  ];
  // require byte-level declaration identity from the canonical inventory
  if (
    JSON.stringify(row.canonicalDeclarations) !==
      JSON.stringify([expectedTuple]) ||
    JSON.stringify(row.bindingDeclarations) !== JSON.stringify([expectedTuple])
  ) {
    throw new TemporalContractGenerationError(
      `${id}: inventory declaration fingerprint drifted`
    );
  }
  return {
    construct: binding.construct,
    id,
    policy: binding.policy,
    targetDomain: binding.targetDomain,
  };
}

// read one static interface field name
function propertyName(member, owner) {
  // admit only ordinary identifier fields
  if (ts.isIdentifier(member.name)) {
    return member.name.text;
  }
  throw new TemporalContractGenerationError(
    `${owner}: computed or quoted fields are unsupported`
  );
}

// register one literal union as a strongly typed Rust enum
function literalUnion(node, owner, property, enums) {
  const values = node.types.map((member) => {
    // admit string literal alternatives only
    if (!ts.isLiteralTypeNode(member) || !ts.isStringLiteral(member.literal)) {
      throw new TemporalContractGenerationError(
        `${owner}.${property}: unsupported non-string union member`
      );
    }
    return member.literal.text;
  });
  // reject duplicate literals before Rust variant projection
  if (new Set(values).size !== values.length) {
    throw new TemporalContractGenerationError(
      `${owner}.${property}: duplicate literal union member`
    );
  }
  const typeName = `${owner}${rustTypeName(property)}`;
  const variants = values.map((value) => ({
    name: rustTypeName(value),
    value,
  }));
  // reject Rust-normalized variant collisions
  if (
    new Set(variants.map((variant) => variant.name)).size !== variants.length
  ) {
    throw new TemporalContractGenerationError(
      `${owner}.${property}: Rust variant collision`
    );
  }
  enums.set(typeName, variants);
  return typeName;
}

// resolve an imported alias to its declaration authority
function resolvedTypeSymbol(checker, node, owner, property) {
  const symbol = checker.getSymbolAtLocation(node.typeName);
  // reject unresolved identifiers before applying any semantic mapping
  if (!symbol) {
    throw new TemporalContractGenerationError(
      `${owner}.${property}: unresolved type ${node.getText()}`
    );
  }
  // only compiler alias symbols may cross an import boundary
  return symbol.flags & ts.SymbolFlags.Alias
    ? checker.getAliasedSymbol(symbol)
    : symbol;
}

// require the global JavaScript Date interface from TypeScript's default libraries
function requireCanonicalDate(program, checker, node, owner, property) {
  const symbol = resolvedTypeSymbol(checker, node, owner, property);
  const declarations = symbol.declarations ?? [];
  const canonicalDeclaration = (declaration) =>
    (ts.isInterfaceDeclaration(declaration) &&
      declaration.name.text === "Date") ||
    (ts.isVariableDeclaration(declaration) &&
      ts.isIdentifier(declaration.name) &&
      declaration.name.text === "Date");
  // reject local shadows, aliases, and nonstandard Date declarations
  if (
    symbol.getName() !== "Date" ||
    declarations.length === 0 ||
    !declarations.some(ts.isInterfaceDeclaration) ||
    declarations.some(
      (declaration) =>
        !canonicalDeclaration(declaration) ||
        !program.isSourceFileDefaultLibrary(declaration.getSourceFile())
    )
  ) {
    throw new TemporalContractGenerationError(
      `${owner}.${property}: Date must resolve to the global JavaScript Date interface`
    );
  }
  return "JavaScriptDateInstant";
}

// require one reviewed named type to resolve to its exact canonical owner
function requireCanonicalNamedType(program, checker, node, owner, property) {
  const mapping = NAMED_TYPE_MAPPINGS.get(node.typeName.text);
  // reject names without a reviewed source-to-Rust mapping
  if (!mapping || node.typeArguments?.length) {
    throw new TemporalContractGenerationError(
      `${owner}.${property}: unsupported type ${node.getText()}`
    );
  }
  const symbol = resolvedTypeSymbol(checker, node, owner, property);
  const declarations = symbol.declarations ?? [];
  const expectedOwner = path.resolve(ROOT, mapping.owner);
  const expectedSource = program.getSourceFile(expectedOwner);
  const moduleSymbol = expectedSource
    ? checker.getSymbolAtLocation(expectedSource)
    : undefined;
  const exportedSymbol = moduleSymbol
    ? checker
        .getExportsOfModule(moduleSymbol)
        .find((candidate) => candidate.getName() === node.typeName.text)
    : undefined;
  const exportedAuthority =
    exportedSymbol && exportedSymbol.flags & ts.SymbolFlags.Alias
      ? checker.getAliasedSymbol(exportedSymbol)
      : exportedSymbol;
  // require one direct canonical declaration, never a same-name shadow or redirect
  if (
    symbol.getName() !== node.typeName.text ||
    declarations.length !== 1 ||
    !mapping.declarationKind(declarations[0]) ||
    path.resolve(declarations[0].getSourceFile().fileName) !== expectedOwner ||
    exportedAuthority !== symbol
  ) {
    throw new TemporalContractGenerationError(
      `${owner}.${property}: ${node.typeName.text} must resolve to ${mapping.owner}#${node.typeName.text}`
    );
  }
  return mapping.rustType;
}

// map one closed TypeScript field type to its reviewed Rust domain
function rustType(node, owner, property, enums, program, checker) {
  // preserve primitive scalar domains
  if (node.kind === ts.SyntaxKind.StringKeyword) return "String";
  if (node.kind === ts.SyntaxKind.NumberKeyword) return "f64";
  if (node.kind === ts.SyntaxKind.BooleanKeyword) return "bool";
  // preserve arrays without widening their element type
  if (ts.isArrayTypeNode(node)) {
    return `Vec<${rustType(node.elementType, owner, property, enums, program, checker)}>`;
  }
  // synthesize exact literal enums
  if (ts.isUnionTypeNode(node)) {
    return literalUnion(node, owner, property, enums);
  }
  // resolve only reviewed named constructs
  if (ts.isTypeReferenceNode(node) && ts.isIdentifier(node.typeName)) {
    // Date has merged declarations across TypeScript's default libraries
    if (node.typeName.text === "Date" && !node.typeArguments?.length) {
      return requireCanonicalDate(program, checker, node, owner, property);
    }
    return requireCanonicalNamedType(program, checker, node, owner, property);
  }
  throw new TemporalContractGenerationError(
    `${owner}.${property}: unsupported type ${node.getText()}`
  );
}

// extract one exact interface field schema
function interfaceSchema(declaration, source, enums, program, checker) {
  const fields = declaration.members.map((member) => {
    // reject methods, indexes, and missing field annotations
    if (!ts.isPropertySignature(member) || !member.type) {
      throw new TemporalContractGenerationError(
        `${declaration.name.text}: unsupported non-property member`
      );
    }
    const name = propertyName(member, declaration.name.text);
    const mapped = rustType(
      member.type,
      declaration.name.text,
      name,
      enums,
      program,
      checker
    );
    return {
      name,
      optional: Boolean(member.questionToken),
      rustName: rustFieldName(name),
      rustType: mapped,
      sourceType: member.type.getText(source),
    };
  });
  // reject duplicate source or Rust field identities
  if (
    new Set(fields.map((field) => field.name)).size !== fields.length ||
    new Set(fields.map((field) => field.rustName)).size !== fields.length
  ) {
    throw new TemporalContractGenerationError(
      `${declaration.name.text}: duplicate field identity`
    );
  }
  return { fields, name: declaration.name.text };
}

// render one source literal enum with exact wire spellings
function renderEnum(name, variants) {
  const rows = variants.map((variant) => `    ${variant.name},`).join("\n");
  const wireRows = variants
    .map(
      (variant) =>
        `            Self::${variant.name} => ${rustString(variant.value)},`
    )
    .join("\n");
  const parseRows = variants
    .map(
      (variant) =>
        `            ${rustString(variant.value)} => Some(Self::${variant.name}),`
    )
    .join("\n");
  return `/// exact TypeScript literal domain for its owning temporal field
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub enum ${name} {
${rows}
}

impl ${name} {
    /// return the exact TypeScript wire spelling
    pub const fn as_str(self) -> &'static str {
        match self {
${wireRows}
        }
    }

    /// parse only an exact TypeScript wire spelling
    pub fn parse(value: &str) -> Option<Self> {
        match value {
${parseRows}
            _ => None,
        }
    }
}`;
}

// render one source-owned Rust interface
function renderInterface(schema, binding) {
  const fields = schema.fields
    .map(
      (field) =>
        `    pub ${field.rustName}: ${field.optional ? `Option<${field.rustType}>` : field.rustType},`
    )
    .join("\n");
  return `// Source binding: ${binding.path}#${binding.name}
/// compiler-generated temporal contract from the canonical TypeScript interface
#[derive(Clone, Debug, PartialEq)]
pub struct ${schema.name} {
${fields}
}`;
}

// normalize generated Rust through the installed formatter
function formatRust(source) {
  const result = spawnSync(
    "rustfmt",
    ["--edition", "2024", "--emit", "stdout"],
    { encoding: "utf8", input: source }
  );
  // surface formatter startup failures
  if (result.error) {
    throw new TemporalContractGenerationError(
      `rustfmt failed: ${result.error.message}`
    );
  }
  // reject invalid generated Rust
  if (result.status !== 0) {
    throw new TemporalContractGenerationError(
      `rustfmt rejected generated temporal contract: ${result.stderr.trim()}`
    );
  }
  return result.stdout;
}

// generate strongly typed Rust from reviewed TypeScript semantic mappings
export function generateTemporalContractSource({
  inventoryText,
  root = ROOT,
  sourceTexts = {},
} = {}) {
  const compiler = createCompiler(root, sourceTexts);
  const inventory = JSON.parse(
    inventoryText ?? fs.readFileSync(path.join(root, INVENTORY_PATH), "utf8")
  );
  const enums = new Map();
  const interfaces = [];
  const mappingEvidence = [];
  const sourceHashes = new Map();
  // extract every exact reviewed interface
  for (const binding of BINDINGS) {
    const extracted = exportedInterface(compiler.program, root, binding);
    mappingEvidence.push(
      validateInventoryBinding(
        inventory,
        binding,
        extracted.declaration,
        extracted.source
      )
    );
    interfaces.push({
      binding,
      schema: interfaceSchema(
        extracted.declaration,
        extracted.source,
        enums,
        compiler.program,
        compiler.checker
      ),
    });
    const text = sourceText(root, compiler, binding.path);
    sourceHashes.set(binding.path, sha256(text));
  }
  const hashConstants = [...sourceHashes]
    .sort(([left], [right]) => left.localeCompare(right, "en"))
    .map(([relativePath, hash]) => {
      const name = relativePath
        .replace(/^shared\/lib\//u, "")
        .replace(/\.ts$/u, "")
        .replace(/([a-z0-9])([A-Z])/gu, "$1_$2")
        .toUpperCase();
      return `pub const ${name}_SOURCE_SHA256: &str = ${rustString(hash)};`;
    })
    .join("\n");
  const enumSource = [...enums]
    .sort(([left], [right]) => left.localeCompare(right, "en"))
    .map(([name, variants]) => renderEnum(name, variants))
    .join("\n\n");
  const interfaceSource = interfaces
    .map(({ binding, schema }) => renderInterface(schema, binding))
    .join("\n\n");
  const mappingHash = sha256(JSON.stringify(mappingEvidence));
  return formatRust(`// @generated by rust/tools/generate-temporal-contract.mjs; do not edit.

use std::{string::String, vec::Vec};

pub use crate::contract::generated_alert_subscriptions::AlertSubscriptionChannel;

${hashConstants}
pub const TEMPORAL_SEMANTIC_MAPPING_SHA256: &str = ${rustString(mappingHash)};

/// explicit representation of one valid Luxon instant and its selected zone
#[derive(Clone, Debug, PartialEq)]
pub struct LuxonValidZonedDateTime {
    pub epoch_milliseconds: f64,
    pub utc_offset_minutes: f64,
    pub zone_name: String,
}

/// preserve valid and invalid Luxon DateTime states without ambient timezone lookup
#[derive(Clone, Debug, PartialEq)]
pub enum LuxonZonedDateTime {
    Invalid {
        explanation: Option<String>,
        reason: Option<String>,
    },
    Valid(LuxonValidZonedDateTime),
}

/// exact integral milliseconds of a valid JavaScript Date value
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct TimeClipMilliseconds(i64);

impl TimeClipMilliseconds {
    /// read the proven Date epoch value
    pub const fn get(self) -> i64 { self.0 }
}

/// preserve the JavaScript Date TimeClip instant or its invalid state
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum JavaScriptDateInstant {
    Invalid,
    ValidEpochMilliseconds(TimeClipMilliseconds),
}

impl JavaScriptDateInstant {
    /// project Date.getTime() without allowing an impossible valid instant
    pub fn from_date_value(value: f64) -> Self {
        if !value.is_finite() || value.abs() > 8_640_000_000_000_000.0 || value.fract() != 0.0 {
            return Self::Invalid;
        }
        Self::ValidEpochMilliseconds(TimeClipMilliseconds(value as i64))
    }

    /// return no epoch value for an invalid JavaScript Date
    pub const fn epoch_milliseconds(self) -> Option<i64> {
        match self {
            Self::Invalid => None,
            Self::ValidEpochMilliseconds(value) => Some(value.get()),
        }
    }
}

${enumSource}

${interfaceSource}

#[cfg(test)]
#[path = "generated_temporal_tests.rs"]
mod tests;
`);
}

// execute one explicit drift check, stdout render, or atomic write
function main(argumentsList) {
  const mode = argumentsList[0] ?? "--check";
  // reject ambiguous or unsupported commands
  if (
    argumentsList.length > 1 ||
    !["--check", "--stdout", "--write"].includes(mode)
  ) {
    throw new TemporalContractGenerationError(
      "usage: generate-temporal-contract.mjs [--check|--stdout|--write]"
    );
  }
  const outputFile = path.join(ROOT, OUTPUT_PATH);
  const source = generateTemporalContractSource();
  // print without repository mutation
  if (mode === "--stdout") {
    process.stdout.write(source);
    return;
  }
  // reject absent or stale generated state
  if (mode === "--check") {
    if (
      !fs.existsSync(outputFile) ||
      fs.readFileSync(outputFile, "utf8") !== source
    ) {
      throw new TemporalContractGenerationError(
        "temporal contract is stale; run generate-temporal-contract.mjs --write"
      );
    }
  } else {
    const temporary = `${outputFile}.${process.pid}.tmp`;
    fs.writeFileSync(temporary, source, { flag: "wx" });
    fs.renameSync(temporary, outputFile);
  }
  process.stdout.write(
    `Rust temporal contract ${mode === "--check" ? "is current" : "was written"}\n`
  );
}

const isDirect =
  process.argv[1] !== undefined &&
  path.resolve(process.argv[1]) === fileURLToPath(import.meta.url);
// run only as the requested generator cli
if (isDirect) {
  try {
    main(process.argv.slice(2));
  } catch (error) {
    const message = error instanceof Error ? error.message : String(error);
    process.stderr.write(`generate-temporal-contract: ${message}\n`);
    process.exitCode = 1;
  }
}
