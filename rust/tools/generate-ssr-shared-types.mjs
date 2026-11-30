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
const AD_SOURCE = "shared/lib/ssrAdPlacement.ts";
const QUERY_SOURCE = "shared/lib/ssrQueryPolicy.ts";
const ROUTE_SOURCE = "shared/lib/ssrRouteMatch.ts";
const OUTPUT = "rust/src/contract/generated_ssr_shared_types.rs";

// select the six remaining data-only SSR shared declarations
export const SSR_SHARED_TYPE_BINDINGS = Object.freeze([
  {
    path: AD_SOURCE,
    name: "PublicSsrAdPlacementBinding",
    rustSymbol: "PublicSsrAdPlacementBinding",
  },
  {
    path: AD_SOURCE,
    name: "PublicSsrAdRouteIdentity",
    rustSymbol: "PublicSsrAdRouteIdentity",
  },
  {
    path: AD_SOURCE,
    name: "PublicSsrAdRouteSeed",
    rustSymbol: "PublicSsrAdRouteSeed",
  },
  {
    path: AD_SOURCE,
    name: "PublicSsrAdServingBinding",
    rustSymbol: "PublicSsrAdServingBinding",
  },
  {
    path: QUERY_SOURCE,
    name: "NormalizedPublicQuery",
    rustSymbol: "NormalizedPublicQuery",
  },
  {
    path: ROUTE_SOURCE,
    name: "PublicSsrHostProfile",
    rustSymbol: "PublicSsrHostProfile",
  },
  {
    path: ROUTE_SOURCE,
    name: "PublicSsrRouteMatch",
    rustSymbol: "PublicSsrRouteMatch",
  },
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

// build one compiler authority while overriding only the three owned sources
function compilerAuthority(root, readFile) {
  const sourcePaths = [AD_SOURCE, QUERY_SOURCE, ROUTE_SOURCE].map((source) =>
    path.join(root, source)
  );
  const texts = new Map(
    sourcePaths.map((sourcePath) => [sourcePath, readFile(sourcePath)])
  );
  const options = {
    allowSyntheticDefaultImports: true,
    module: ts.ModuleKind.ESNext,
    moduleResolution: ts.ModuleResolutionKind.Bundler,
    noEmit: true,
    resolveJsonModule: true,
    skipLibCheck: true,
    strict: true,
    target: ts.ScriptTarget.ES2022,
  };
  const host = ts.createCompilerHost(options, true);
  const defaultReadFile = host.readFile.bind(host);
  // serve mutation bytes only for exact canonical sources
  host.readFile = (filename) =>
    texts.get(path.resolve(filename)) ?? defaultReadFile(filename);
  const program = ts.createProgram({ host, options, rootNames: sourcePaths });
  const sources = new Map(
    [AD_SOURCE, QUERY_SOURCE, ROUTE_SOURCE].map((source, index) => [
      source,
      program.getSourceFile(sourcePaths[index]),
    ])
  );
  // require each selected source root
  for (const [source, file] of sources) {
    requireShape(file, source, "compiler did not load source");
  }
  const selectedPaths = new Set(sourcePaths);
  const diagnostics = ts
    .getPreEmitDiagnostics(program)
    .filter((diagnostic) => selectedPaths.has(diagnostic.file?.fileName));
  requireShape(
    diagnostics.length === 0,
    "SSR shared types",
    diagnostics
      .map((diagnostic) =>
        ts.flattenDiagnosticMessageText(diagnostic.messageText, "\n")
      )
      .join("; ")
  );
  return { checker: program.getTypeChecker(), program, sources, texts };
}

// obtain one unique direct exported interface or type alias
function declaration(authority, binding) {
  const source = authority.sources.get(binding.path);
  const matches = [];
  // inspect every top-level statement without executing shared code
  for (const statement of source.statements) {
    // retain one matching direct exported type declaration
    if (
      exported(statement) &&
      (ts.isTypeAliasDeclaration(statement) ||
        ts.isInterfaceDeclaration(statement)) &&
      statement.name.text === binding.name
    ) {
      matches.push(statement);
    }
  }
  requireShape(
    matches.length === 1,
    `${binding.path}#${binding.name}`,
    "expected exactly one direct exported type declaration"
  );
  return matches[0];
}

// convert one source token into a stable Rust variant identifier
function rustVariant(value, sourceId) {
  const variant = value
    .split(/[^A-Za-z0-9]+/u)
    .filter(Boolean)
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

// resolve one named type through imported aliases to its canonical declaration
function resolvedDeclaration(authority, typeName, sourceId) {
  let symbol = authority.checker.getSymbolAtLocation(typeName);
  // resolve an imported alias through the compiler
  if (symbol?.flags & ts.SymbolFlags.Alias) {
    symbol = authority.checker.getAliasedSymbol(symbol);
  }
  requireShape(
    symbol?.declarations?.length === 1,
    sourceId,
    "expected one canonical named type declaration"
  );
  return symbol.declarations[0];
}

// prove one named type resolves to the selected canonical source and declaration
function requireNamedAuthority(authority, node, name, sourcePath, sourceId) {
  requireShape(
    ts.isTypeReferenceNode(node) &&
      ts.isIdentifier(node.typeName) &&
      node.typeName.text === name &&
      !node.typeArguments?.length,
    sourceId,
    `expected ${name} type reference`
  );
  const target = resolvedDeclaration(authority, node.typeName, sourceId);
  requireShape(
    target.getSourceFile().fileName.endsWith(sourcePath) &&
      "name" in target &&
      ts.isIdentifier(target.name) &&
      target.name.text === name,
    sourceId,
    `does not resolve to ${sourcePath}#${name}`
  );
}

// prove one generic resolves to the exact TypeScript default-library alias
function requireDefaultLibraryType(
  authority,
  node,
  name,
  argumentCount,
  sourceId
) {
  requireShape(
    ts.isTypeReferenceNode(node) &&
      ts.isIdentifier(node.typeName) &&
      node.typeName.text === name &&
      node.typeArguments?.length === argumentCount,
    sourceId,
    `expected ${name} with ${argumentCount} type arguments`
  );
  const symbol = authority.checker.getSymbolAtLocation(node.typeName);
  requireShape(
    symbol?.declarations?.length === 1 &&
      ts.isTypeAliasDeclaration(symbol.declarations[0]) &&
      symbol.declarations[0].name.text === name &&
      authority.program.isSourceFileDefaultLibrary(
        symbol.declarations[0].getSourceFile()
      ),
    sourceId,
    `expected TypeScript default-library ${name}`
  );
}

// recursively collect inherited and direct interface properties in object order
function interfaceFields(authority, declaration, sourceId, seen = new Set()) {
  requireShape(
    ts.isInterfaceDeclaration(declaration) &&
      !declaration.typeParameters?.length &&
      !seen.has(declaration),
    sourceId,
    "expected concrete acyclic interface"
  );
  seen.add(declaration);
  const fields = [];
  const heritage = declaration.heritageClauses ?? [];
  requireShape(
    heritage.length <= 1 &&
      heritage.every((clause) => clause.token === ts.SyntaxKind.ExtendsKeyword),
    sourceId,
    "unsupported interface heritage"
  );
  // flatten every compiler-resolved base interface before direct properties
  for (const clause of heritage) {
    // flatten each named base from the single extends clause
    for (const type of clause.types) {
      requireShape(
        ts.isIdentifier(type.expression) && !type.typeArguments?.length,
        sourceId,
        "expected unqualified interface base"
      );
      const base = resolvedDeclaration(authority, type.expression, sourceId);
      fields.push(...interfaceFields(authority, base, sourceId, seen));
    }
  }
  // retain every direct named typed property
  for (const member of declaration.members) {
    requireShape(
      ts.isPropertySignature(member) &&
        ts.isIdentifier(member.name) &&
        member.type &&
        !member.questionToken,
      sourceId,
      "expected required named property"
    );
    fields.push({ name: member.name.text, type: member.type });
  }
  requireShape(
    new Set(fields.map(({ name }) => name)).size === fields.length,
    sourceId,
    "duplicate inherited or direct property"
  );
  return fields;
}

// map one exact shared field type to its generated Rust carrier
function rustType(authority, node, sourceId) {
  // map only exact supported SSR shared field domains
  if (node.kind === ts.SyntaxKind.StringKeyword) return "String";
  if (
    ts.isUnionTypeNode(node) &&
    node.types.length === 2 &&
    node.types.some(
      (part) =>
        ts.isLiteralTypeNode(part) &&
        part.literal.kind === ts.SyntaxKind.NullKeyword
    )
  ) {
    const value = node.types.find(
      (part) =>
        !(
          ts.isLiteralTypeNode(part) &&
          part.literal.kind === ts.SyntaxKind.NullKeyword
        )
    );
    return `Option<${rustType(authority, value, sourceId)}>`;
  }
  if (
    ts.isTypeOperatorNode(node) &&
    node.operator === ts.SyntaxKind.ReadonlyKeyword &&
    ts.isArrayTypeNode(node.type) &&
    node.type.elementType.kind === ts.SyntaxKind.StringKeyword
  ) {
    return "Vec<String>";
  }
  if (
    ts.isTypeReferenceNode(node) &&
    ts.isIdentifier(node.typeName) &&
    node.typeName.text === "Readonly" &&
    node.typeArguments?.length === 1
  ) {
    requireDefaultLibraryType(authority, node, "Readonly", 1, sourceId);
    const record = node.typeArguments[0];
    requireDefaultLibraryType(authority, record, "Record", 2, sourceId);
    requireShape(
      record.typeArguments.every(
        (argument) => argument.kind === ts.SyntaxKind.StringKeyword
      ),
      sourceId,
      "expected Readonly<Record<string, string>>"
    );
    return "BTreeMap<String, String>";
  }
  if (ts.isTypeReferenceNode(node) && ts.isIdentifier(node.typeName)) {
    const named = node.typeName.text;
    const allowed = new Map([
      ["AdCampaignCreative", "shared/contracts/ads.ts"],
      ["PublicSsrAdRouteIdentity", AD_SOURCE],
      ["NormalizedPublicQuery", QUERY_SOURCE],
      ["PublicSsrRouteDefinition", "shared/contracts/ssrRouting.ts"],
      ["PublicSsrRouteId", "shared/contracts/ssrRouting.ts"],
      ["PublicSsrRouteParams", "shared/contracts/ssrRouting.ts"],
    ]);
    const sourcePath = allowed.get(named);
    requireShape(sourcePath, sourceId, `unsupported named type ${named}`);
    requireNamedAuthority(authority, node, named, sourcePath, sourceId);
    return named;
  }
  throw new GenerationError(`${sourceId}: unsupported shared SSR field type`);
}

// render one exact interface with flattened inherited fields
function renderInterface(authority, declaration, binding) {
  const sourceId = `${binding.path}#${binding.name}`;
  const fields = interfaceFields(authority, declaration, sourceId);
  const rendered = fields.map(({ name, type }) => ({
    name: rustField(name, sourceId),
    type: rustType(authority, type, `${sourceId}.${name}`),
  }));
  requireShape(
    new Set(rendered.map(({ name }) => name)).size === rendered.length,
    sourceId,
    "multiple properties map to one Rust field"
  );
  return [
    "#[derive(Clone, Debug, PartialEq)]",
    `pub struct ${binding.name} {`,
    ...rendered.map(({ name, type }) => `    pub ${name}: ${type},`),
    "}",
  ];
}

// render one exact string literal union
function renderHostProfile(declaration, binding) {
  const sourceId = `${binding.path}#${binding.name}`;
  requireShape(
    ts.isTypeAliasDeclaration(declaration) &&
      !declaration.typeParameters?.length &&
      ts.isUnionTypeNode(declaration.type) &&
      declaration.type.types.length > 0,
    sourceId,
    "expected nonempty string literal union"
  );
  const values = declaration.type.types.map((part) => {
    requireShape(
      ts.isLiteralTypeNode(part) && ts.isStringLiteral(part.literal),
      sourceId,
      "expected only string literals"
    );
    return part.literal.text;
  });
  const variants = values.map((value) => ({
    name: rustVariant(value, sourceId),
    value,
  }));
  requireShape(
    new Set(values).size === values.length &&
      new Set(variants.map(({ name }) => name)).size === variants.length,
    sourceId,
    "duplicate literal or Rust variant"
  );
  return [
    "#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]",
    `pub enum ${binding.name} {`,
    ...variants.map(({ name }) => `    ${name},`),
    "}",
    "",
    `impl ${binding.name} {`,
    "    /// return the canonical TypeScript literal.",
    "    pub const fn as_str(self) -> &'static str {",
    "        match self {",
    ...variants.map(
      ({ name, value }) =>
        `            Self::${name} => ${JSON.stringify(value)},`
    ),
    "        }",
    "    }",
    "}",
  ];
}

// normalize generated Rust with the repository toolchain formatter
function formatRustSource(source) {
  const result = spawnSync(
    "rustfmt",
    ["--edition", "2024", "--emit", "stdout"],
    { encoding: "utf8", input: source, maxBuffer: 2 * 1024 * 1024 }
  );
  requireShape(
    !result.error && result.status === 0,
    OUTPUT,
    result.error?.message ?? result.stderr.trim()
  );
  return result.stdout;
}

// generate deterministic Rust from the six compiler-proven declarations
export function generateSsrSharedTypesSource({
  root = ROOT,
  readFile = (filename) => fs.readFileSync(filename, "utf8"),
} = {}) {
  const authority = compilerAuthority(root, readFile);
  const declarations = new Map(
    SSR_SHARED_TYPE_BINDINGS.map((binding) => [
      `${binding.path}#${binding.name}`,
      declaration(authority, binding),
    ])
  );
  const lines = [
    "// @generated by rust/tools/generate-ssr-shared-types.mjs; do not edit.",
    "",
    "extern crate alloc;",
    "use alloc::{collections::BTreeMap, string::String, vec::Vec};",
    "use super::generated_ads::AdCampaignCreative;",
    "use super::generated_ssr_routing::{PublicSsrRouteDefinition, PublicSsrRouteId, PublicSsrRouteParams};",
    "",
    `pub const SSR_AD_PLACEMENT_SOURCE_SHA256: &str = "${sha256(authority.texts.get(path.join(root, AD_SOURCE)))}";`,
    `pub const SSR_QUERY_POLICY_SOURCE_SHA256: &str = "${sha256(authority.texts.get(path.join(root, QUERY_SOURCE)))}";`,
    `pub const SSR_ROUTE_MATCH_SOURCE_SHA256: &str = "${sha256(authority.texts.get(path.join(root, ROUTE_SOURCE)))}";`,
    "",
  ];
  // emit each selected source type exactly once
  for (const binding of SSR_SHARED_TYPE_BINDINGS) {
    const sourceId = `${binding.path}#${binding.name}`;
    const sourceDeclaration = declarations.get(sourceId);
    lines.push(`// Source binding: ${sourceId}`);
    // select the literal union or interface renderer
    if (binding.name === "PublicSsrHostProfile") {
      lines.push(...renderHostProfile(sourceDeclaration, binding));
    } else {
      lines.push(...renderInterface(authority, sourceDeclaration, binding));
    }
    lines.push("");
  }
  lines.push(
    "#[cfg(test)]",
    '#[path = "generated_ssr_shared_types_tests.rs"]',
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
    "generate-ssr-shared-types",
    "usage: [--check|--stdout|--write]"
  );
  const source = generateSsrSharedTypesSource();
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
    `SSR shared types ${mode === "--check" ? "are current" : "generated"}\n`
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
