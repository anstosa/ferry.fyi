#!/usr/bin/env node

import crypto from "node:crypto";
import fs from "node:fs";
import path from "node:path";
import process from "node:process";
import { fileURLToPath, pathToFileURL } from "node:url";
import ts from "typescript";

const ROOT = path.resolve(
  path.dirname(fileURLToPath(import.meta.url)),
  "../.."
);
const ROUTING_SOURCE = "shared/contracts/ssrRouting.ts";
const SNAPSHOT_SOURCE = "shared/contracts/ssr.ts";
const OUTPUT = "rust/src/contract/generated_ssr_routing.rs";

const CANONICAL_BINDINGS = Object.freeze([
  { name: "PublicSsrRouteKind", kind: "string-union" },
  { name: "PublicSsrRouteId", kind: "string-union" },
  { name: "PublicSsrQueryName", kind: "string-union" },
  { name: "PublicSsrSourceKey", kind: "string-union" },
  { name: "PublicSsrIndexabilityPolicy", kind: "string-union" },
  { name: "PublicSsrLoader", kind: "string-union" },
  { name: "PublicSsrPlaceholder", kind: "string-union" },
  { name: "PublicSsrRefresh", kind: "string-union" },
  { name: "PublicSsrView", kind: "string-union" },
  { name: "PublicSsrRouteParams", kind: "partial-record" },
  { name: "PublicSsrRouteDefinition", kind: "interface" },
]);

const SNAPSHOT_ALIASES = Object.freeze([
  "PublicSsrRouteDefinition",
  "PublicSsrRouteId",
  "PublicSsrRouteParams",
  "PublicSsrSourceKey",
]);

// expose exact source-to-symbol ownership to the coverage registry
export const SSR_ROUTING_BINDINGS = Object.freeze([
  ...CANONICAL_BINDINGS.map(({ name, kind }) => ({
    path: ROUTING_SOURCE,
    name,
    rustSymbol: name,
    kind,
  })),
  ...SNAPSHOT_ALIASES.map((name) => ({
    path: SNAPSHOT_SOURCE,
    name,
    rustSymbol: name,
    kind: "canonical-reexport",
    canonicalPath: ROUTING_SOURCE,
  })),
]);

// hash the exact compiler inputs used for generated identity
function sha256(value) {
  return crypto.createHash("sha256").update(value).digest("hex");
}

// reject source shapes that cannot be represented without semantic erosion
function requireShape(condition, sourceId, detail) {
  // fail closed on unsupported source authority
  if (!condition) {
    throw new Error(`${sourceId}: ${detail}`);
  }
}

// recognize only declarations explicitly exported by the canonical module
function exported(statement) {
  return (
    statement.modifiers?.some(
      (modifier) => modifier.kind === ts.SyntaxKind.ExportKeyword
    ) ?? false
  );
}

// construct one compiler program while overriding only the two owned sources
function compilerAuthority(root, readFile) {
  const routingPath = path.join(root, ROUTING_SOURCE);
  const snapshotPath = path.join(root, SNAPSHOT_SOURCE);
  const sourceTexts = new Map([
    [routingPath, readFile(routingPath)],
    [snapshotPath, readFile(snapshotPath)],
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
  // serve mutations only for exact authoritative inputs
  host.readFile = (filename) =>
    sourceTexts.get(path.resolve(filename)) ?? defaultReadFile(filename);
  const program = ts.createProgram({
    host,
    options,
    rootNames: [routingPath, snapshotPath],
  });
  const routing = program.getSourceFile(routingPath);
  const snapshot = program.getSourceFile(snapshotPath);
  requireShape(routing, ROUTING_SOURCE, "compiler did not load source");
  requireShape(snapshot, SNAPSHOT_SOURCE, "compiler did not load source");
  const ownedFiles = new Set([routingPath, snapshotPath]);
  const diagnostics = ts
    .getPreEmitDiagnostics(program)
    .filter((diagnostic) => ownedFiles.has(diagnostic.file?.fileName));
  requireShape(
    diagnostics.length === 0,
    "SSR routing compiler authority",
    diagnostics
      .map((diagnostic) =>
        ts.flattenDiagnosticMessageText(diagnostic.messageText, "\n")
      )
      .join("; ")
  );
  return {
    checker: program.getTypeChecker(),
    program,
    routing,
    routingText: sourceTexts.get(routingPath),
    snapshot,
    snapshotText: sourceTexts.get(snapshotPath),
  };
}

// obtain one unique direct exported type declaration
function directDeclaration(source, name) {
  const matches = [];
  // inspect every top-level statement without executing shared code
  for (const statement of source.statements) {
    // retain one matching direct declaration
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
    `${ROUTING_SOURCE}#${name}`,
    "expected exactly one direct exported type declaration"
  );
  return matches[0];
}

// enumerate the compiler's public symbols for one source module
function moduleExports(checker, source, sourcePath) {
  const symbol = checker.getSymbolAtLocation(source) ?? source.symbol;
  requireShape(symbol, sourcePath, "compiler did not create module symbol");
  return new Map(
    checker.getExportsOfModule(symbol).map((item) => [item.name, item])
  );
}

// prove the canonical source exports exactly the eleven selected data types
function canonicalDeclarations(authority) {
  const exports = moduleExports(
    authority.checker,
    authority.routing,
    ROUTING_SOURCE
  );
  const expected = CANONICAL_BINDINGS.map(({ name }) => name).sort();
  const actual = [...exports.keys()].sort();
  requireShape(
    actual.join("\0") === expected.join("\0"),
    ROUTING_SOURCE,
    `expected exact exports ${expected.join(", ")}`
  );
  return new Map(
    CANONICAL_BINDINGS.map(({ name }) => [
      name,
      directDeclaration(authority.routing, name),
    ])
  );
}

// locate the direct named re-export that establishes snapshot alias authority
function directReexport(source, name) {
  const matches = [];
  // inspect only direct exports from the canonical routing module
  for (const statement of source.statements) {
    // skip exports from any other authority
    if (
      !ts.isExportDeclaration(statement) ||
      !statement.exportClause ||
      !ts.isNamedExports(statement.exportClause) ||
      !statement.moduleSpecifier ||
      !ts.isStringLiteral(statement.moduleSpecifier) ||
      statement.moduleSpecifier.text !== "./ssrRouting"
    ) {
      continue;
    }
    // inspect every named specifier in the explicit re-export
    for (const element of statement.exportClause.elements) {
      // retain one exact public alias
      if (element.name.text === name) {
        matches.push(element);
      }
    }
  }
  requireShape(
    matches.length === 1,
    `${SNAPSHOT_SOURCE}#${name}`,
    "expected one direct ./ssrRouting re-export"
  );
  return matches[0];
}

// prove four snapshot exports resolve to the same canonical compiler symbols
function validateSnapshotAliases(authority, declarations) {
  const exports = moduleExports(
    authority.checker,
    authority.snapshot,
    SNAPSHOT_SOURCE
  );
  // bind each alias through the checker rather than matching names alone
  for (const name of SNAPSHOT_ALIASES) {
    directReexport(authority.snapshot, name);
    const alias = exports.get(name);
    requireShape(
      alias && (alias.flags & ts.SymbolFlags.Alias) !== 0,
      `${SNAPSHOT_SOURCE}#${name}`,
      "expected compiler alias symbol"
    );
    const canonical = authority.checker.getAliasedSymbol(alias);
    requireShape(
      canonical.declarations?.includes(declarations.get(name)),
      `${SNAPSHOT_SOURCE}#${name}`,
      `does not resolve to ${ROUTING_SOURCE}#${name}`
    );
  }
}

// convert one closed source literal into a stable Rust variant identifier
function rustVariant(value, sourceId) {
  const words = value
    .replace(/([a-z0-9])([A-Z])/g, "$1 $2")
    .split(/[^A-Za-z0-9]+/u)
    .filter(Boolean);
  const variant = words
    .map((word) => word[0].toUpperCase() + word.slice(1))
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

// extract an exact nonempty string-literal union without widening
function stringUnion(declaration, sourceId) {
  requireShape(
    ts.isTypeAliasDeclaration(declaration) &&
      !declaration.typeParameters?.length &&
      ts.isUnionTypeNode(declaration.type) &&
      declaration.type.types.length > 0,
    sourceId,
    "expected a concrete nonempty union"
  );
  const values = declaration.type.types.map((part) => {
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

// render a Rust enum that retains every source literal and its order
function renderStringUnion(declaration, name) {
  const sourceId = `${ROUTING_SOURCE}#${name}`;
  const values = stringUnion(declaration, sourceId);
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
  // match rustfmt's compact representation for short associated arrays
  const allVariants =
    variants.length <= 3
      ? [
          `    pub const ALL: [Self; ${variants.length}] = [${variants
            .map(({ name: variant }) => `Self::${variant}`)
            .join(", ")}];`,
        ]
      : [
          `    pub const ALL: [Self; ${variants.length}] = [`,
          ...variants.map(({ name: variant }) => `        Self::${variant},`),
          "    ];",
        ];
  return [
    "#[derive(Clone, Copy, Debug, Eq, Hash, Ord, PartialEq, PartialOrd)]",
    `pub enum ${name} {`,
    ...variants.map(({ name: variant }) => `    ${variant},`),
    "}",
    "",
    `impl ${name} {`,
    `    /// list every canonical TypeScript literal in source order.`,
    ...allVariants,
    "",
    "    /// return the canonical TypeScript literal.",
    "    pub const fn as_str(self) -> &'static str {",
    "        match self {",
    ...variants.map(
      ({ name: variant, value }) =>
        `            Self::${variant} => ${JSON.stringify(value)},`
    ),
    "        }",
    "    }",
    "",
    "    /// parse one exact canonical TypeScript literal.",
    "    pub const fn parse_exact(value: &str) -> Option<Self> {",
    "        match value.as_bytes() {",
    ...variants.map(
      ({ name: variant, value }) =>
        `            b${JSON.stringify(value)} => Some(Self::${variant}),`
    ),
    "            _ => None,",
    "        }",
    "    }",
    "}",
  ];
}

// recognize one exact unqualified generic type reference
function typeReference(node, name, argumentCount) {
  return (
    ts.isTypeReferenceNode(node) &&
    ts.isIdentifier(node.typeName) &&
    node.typeName.text === name &&
    (node.typeArguments?.length ?? 0) === argumentCount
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
    typeReference(node, name, argumentCount),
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

// prove one named field resolves to its exact canonical routing declaration
function requireCanonicalReference(
  authority,
  node,
  name,
  declarations,
  sourceId
) {
  requireShape(
    ts.isTypeReferenceNode(node) &&
      ts.isIdentifier(node.typeName) &&
      node.typeName.text === name &&
      !node.typeArguments?.length,
    sourceId,
    `expected canonical ${name} reference`
  );
  let symbol = authority.checker.getSymbolAtLocation(node.typeName);
  // resolve imported aliases before comparing declarations
  if (symbol?.flags & ts.SymbolFlags.Alias) {
    symbol = authority.checker.getAliasedSymbol(symbol);
  }
  requireShape(
    symbol?.declarations?.includes(declarations.get(name)),
    sourceId,
    `does not resolve to ${ROUTING_SOURCE}#${name}`
  );
}

// extract Partial<Record<string-literal union, string>> without erasing keys
function partialRecordKeys(authority, declaration, name) {
  const sourceId = `${ROUTING_SOURCE}#${name}`;
  requireShape(
    ts.isTypeAliasDeclaration(declaration) &&
      !declaration.typeParameters?.length,
    sourceId,
    "expected Partial<Record<literal union, string>>"
  );
  requireDefaultLibraryType(
    authority,
    declaration.type,
    "Partial",
    1,
    sourceId
  );
  const record = declaration.type.typeArguments[0];
  requireDefaultLibraryType(authority, record, "Record", 2, sourceId);
  const [keys, value] = record.typeArguments;
  requireShape(
    ts.isUnionTypeNode(keys) && value.kind === ts.SyntaxKind.StringKeyword,
    sourceId,
    "expected string-valued literal-key record"
  );
  const values = keys.types.map((part) => {
    requireShape(
      ts.isLiteralTypeNode(part) && ts.isStringLiteral(part.literal),
      sourceId,
      "expected only string literal record keys"
    );
    return part.literal.text;
  });
  requireShape(
    values.length > 0 && new Set(values).size === values.length,
    sourceId,
    "expected unique record keys"
  );
  return values;
}

// render every Partial record key as an independent typed optional field
function renderPartialRecord(authority, declaration, name) {
  const sourceId = `${ROUTING_SOURCE}#${name}`;
  const keys = partialRecordKeys(authority, declaration, name);
  const fields = keys.map((key) => rustField(key, sourceId));
  requireShape(
    new Set(fields).size === fields.length,
    sourceId,
    "multiple record keys map to one Rust field"
  );
  return [
    "#[derive(Clone, Debug, Default, Eq, PartialEq)]",
    `pub struct ${name} {`,
    ...fields.map((field) => `    pub ${field}: Option<String>,`),
    "}",
  ];
}

// map one explicit TypeScript field type into its lossless Rust carrier
function rustType(
  authority,
  declarations,
  node,
  optional,
  sourceId,
  enumNames
) {
  let rust;
  // map only explicitly supported lossless field domains
  if (node.kind === ts.SyntaxKind.StringKeyword) {
    rust = "String";
  } else if (node.kind === ts.SyntaxKind.BooleanKeyword) {
    rust = "bool";
  } else if (
    ts.isTypeReferenceNode(node) &&
    ts.isIdentifier(node.typeName) &&
    !node.typeArguments?.length &&
    enumNames.has(node.typeName.text)
  ) {
    requireCanonicalReference(
      authority,
      node,
      node.typeName.text,
      declarations,
      sourceId
    );
    rust = node.typeName.text;
  } else if (
    ts.isTypeOperatorNode(node) &&
    node.operator === ts.SyntaxKind.ReadonlyKeyword &&
    ts.isArrayTypeNode(node.type) &&
    ts.isTypeReferenceNode(node.type.elementType) &&
    ts.isIdentifier(node.type.elementType.typeName) &&
    !node.type.elementType.typeArguments?.length &&
    enumNames.has(node.type.elementType.typeName.text)
  ) {
    requireCanonicalReference(
      authority,
      node.type.elementType,
      node.type.elementType.typeName.text,
      declarations,
      sourceId
    );
    rust = `Vec<${node.type.elementType.typeName.text}>`;
  } else {
    throw new Error(`${sourceId}: unsupported route-definition field type`);
  }
  return optional ? `Option<${rust}>` : rust;
}

// render interface requiredness and optionality directly from property signatures
function renderRouteDefinition(
  authority,
  declarations,
  declaration,
  name,
  enumNames
) {
  const sourceId = `${ROUTING_SOURCE}#${name}`;
  requireShape(
    ts.isInterfaceDeclaration(declaration) &&
      !declaration.heritageClauses?.length &&
      !declaration.typeParameters?.length &&
      declaration.members.length > 0,
    sourceId,
    "expected one concrete nonempty interface"
  );
  const fields = declaration.members.map((member) => {
    requireShape(
      ts.isPropertySignature(member) &&
        ts.isIdentifier(member.name) &&
        member.type,
      sourceId,
      "expected only named property signatures"
    );
    const sourceName = member.name.text;
    return {
      name: rustField(sourceName, sourceId),
      sourceName,
      type: rustType(
        authority,
        declarations,
        member.type,
        Boolean(member.questionToken),
        sourceId,
        enumNames
      ),
    };
  });
  requireShape(
    new Set(fields.map(({ sourceName }) => sourceName)).size ===
      fields.length &&
      new Set(fields.map(({ name: field }) => field)).size === fields.length,
    sourceId,
    "duplicate or ambiguous interface field"
  );
  return [
    "#[derive(Clone, Debug, Eq, PartialEq)]",
    `pub struct ${name} {`,
    ...fields.map(({ name: field, type }) => `    pub ${field}: ${type},`),
    "}",
  ];
}

// generate deterministic Rust only from compiler-proven source declarations
export function generateSsrRoutingContractSource({
  root = ROOT,
  readFile = (filename) => fs.readFileSync(filename, "utf8"),
} = {}) {
  const authority = compilerAuthority(root, readFile);
  const declarations = canonicalDeclarations(authority);
  validateSnapshotAliases(authority, declarations);
  const enumNames = new Set(
    CANONICAL_BINDINGS.filter(({ kind }) => kind === "string-union").map(
      ({ name }) => name
    )
  );
  const lines = [
    "// @generated by rust/tools/generate-ssr-routing-contract.mjs; do not edit.",
    "",
    "extern crate alloc;",
    "use alloc::{string::String, vec::Vec};",
    "",
    "pub const SSR_ROUTING_SOURCE_SHA256: &str =",
    `    "${sha256(authority.routingText)}";`,
    "",
    "pub const SSR_SNAPSHOT_SOURCE_SHA256: &str =",
    `    "${sha256(authority.snapshotText)}";`,
    "",
  ];
  // emit each canonical declaration once from its exact AST shape
  for (const { name, kind } of CANONICAL_BINDINGS) {
    const declaration = declarations.get(name);
    lines.push(`// Source binding: ${ROUTING_SOURCE}#${name}`);
    // select the renderer for the compiler-proven declaration kind
    if (kind === "string-union") {
      lines.push(...renderStringUnion(declaration, name));
    } else if (kind === "partial-record") {
      lines.push(...renderPartialRecord(authority, declaration, name));
    } else {
      lines.push(
        ...renderRouteDefinition(
          authority,
          declarations,
          declaration,
          name,
          enumNames
        )
      );
    }
    lines.push("");
  }
  // bind snapshot aliases to the declarations above without duplicating types
  for (const name of SNAPSHOT_ALIASES) {
    lines.push(
      `// Source binding: ${SNAPSHOT_SOURCE}#${name}`,
      `// Canonical source: ${ROUTING_SOURCE}#${name}`
    );
  }
  lines.push(
    "",
    "#[cfg(test)]",
    '#[path = "generated_ssr_routing_tests.rs"]',
    "mod tests;",
    ""
  );
  return lines.join("\n");
}

// compare or atomically regenerate only the owned Rust output
function main(args) {
  const mode = args[0] ?? "--check";
  requireShape(
    args.length === 1 || args.length === 0,
    "generate-ssr-routing-contract",
    "usage: [--check|--stdout|--write]"
  );
  requireShape(
    ["--check", "--stdout", "--write"].includes(mode),
    "generate-ssr-routing-contract",
    "usage: [--check|--stdout|--write]"
  );
  const source = generateSsrRoutingContractSource();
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
    `SSR routing contract ${mode === "--check" ? "is current" : "generated"}\n`
  );
}

// keep imports side-effect free for focused generator tests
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
