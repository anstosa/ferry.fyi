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
const OUTPUT = "rust/src/contract/generated_shared_composites.rs";
const SOURCE_PATHS = Object.freeze([
  "shared/api/schedules.ts",
  "shared/contracts/schedules.ts",
  "shared/contracts/json.ts",
  "shared/data/boardingRules.ts",
  "shared/lib/fareCollectionPolicy.ts",
  "shared/lib/seo.ts",
  "shared/lib/ssrCachePolicy.ts",
  "shared/lib/ssrSailingDay.ts",
]);
const RUSTFMT = "/home/linuxbrew/.linuxbrew/Cellar/rust/1.97.1/bin/rustfmt";

// Reject unsupported or changed shapes rather than silently dropping fields.
function requireShape(condition, label) {
  // Stop before emitting a broader or weaker Rust contract.
  if (!condition) throw new Error(`shared composite: ${label}`);
}

// Normalize one compiler path for exact source-owner comparisons.
function canonicalPath(filename) {
  return path.resolve(filename);
}

// Build one strict compiler program over every direct and resolved source authority.
function compileSources(root, readFile) {
  const rootNames = SOURCE_PATHS.map((filename) => path.join(root, filename));
  const options = {
    allowSyntheticDefaultImports: true,
    baseUrl: root,
    ignoreDeprecations: "6.0",
    module: ts.ModuleKind.ESNext,
    moduleResolution: ts.ModuleResolutionKind.Bundler,
    noEmit: true,
    resolveJsonModule: true,
    skipLibCheck: true,
    strict: true,
    target: ts.ScriptTarget.ES2022,
  };
  const host = ts.createCompilerHost(options, true);
  // Route every compiler read through the caller so mutation tests cover imports too.
  host.readFile = (filename) => {
    try {
      return readFile(filename);
    } catch {
      return undefined;
    }
  };
  const program = ts.createProgram({ host, options, rootNames });
  const diagnostics = ts.getPreEmitDiagnostics(program);
  // A generator may never accept compiler-invalid shadowing or unresolved aliases.
  if (diagnostics.length > 0) {
    const messages = diagnostics.map((diagnostic) =>
      ts.flattenDiagnosticMessageText(diagnostic.messageText, "\n")
    );
    throw new Error(
      `shared composite: TypeScript diagnostics:\n${messages.join("\n")}`
    );
  }
  const sources = new Map();
  // Require every declared authority to be loaded as the exact compiler source.
  for (const [index, filename] of SOURCE_PATHS.entries()) {
    const source = program.getSourceFile(rootNames[index]);
    requireShape(source, `compiler source: ${filename}`);
    sources.set(filename, source);
  }
  return { checker: program.getTypeChecker(), sources };
}

// Read one exact exported symbol from a compiler source module.
function exportSymbol(checker, source, name) {
  const moduleSymbol = checker.getSymbolAtLocation(source);
  requireShape(moduleSymbol, `module symbol: ${source.fileName}`);
  const matches = checker
    .getExportsOfModule(moduleSymbol)
    .filter((symbol) => symbol.name === name);
  requireShape(matches.length === 1, `export: ${name}`);
  return matches[0];
}

// Resolve aliases and require one exact canonical declaration owner.
function resolvedDeclaration(
  checker,
  symbol,
  expectedPath,
  expectedName,
  predicate
) {
  const resolved =
    symbol.flags & ts.SymbolFlags.Alias
      ? checker.getAliasedSymbol(symbol)
      : symbol;
  const matches = (resolved.declarations ?? []).filter(
    (node) =>
      canonicalPath(node.getSourceFile().fileName) ===
        canonicalPath(expectedPath) &&
      ts.isIdentifier(node.name) &&
      node.name.text === expectedName &&
      predicate(node)
  );
  requireShape(
    matches.length === 1,
    `resolved declaration: ${expectedPath}#${expectedName}`
  );
  return matches[0];
}

// Require one direct declaration rather than an imported or reexported alias.
function directDeclaration(checker, source, name, predicate) {
  const symbol = exportSymbol(checker, source, name);
  requireShape(
    !(symbol.flags & ts.SymbolFlags.Alias),
    `direct export: ${name}`
  );
  return resolvedDeclaration(checker, symbol, source.fileName, name, predicate);
}

// Recognize only a variable declared by an immutable const statement.
function isConstVariable(node) {
  return (
    ts.isVariableDeclaration(node) &&
    ts.isVariableDeclarationList(node.parent) &&
    Boolean(node.parent.flags & ts.NodeFlags.Const)
  );
}

// Describe exact fields, optionality, modifiers and the nullable type domain.
function fields(checker, node, expected, heritageTarget = undefined) {
  requireShape(
    ts.isInterfaceDeclaration(node) && !node.typeParameters?.length,
    `interface: ${node.name.text}`
  );
  // Resolve inheritance to its exact declaration instead of trusting source text.
  if (heritageTarget) {
    requireShape(
      node.heritageClauses?.length === 1 &&
        node.heritageClauses[0].token === ts.SyntaxKind.ExtendsKeyword &&
        node.heritageClauses[0].types.length === 1,
      `interface heritage: ${node.name.text}`
    );
    const heritage = node.heritageClauses[0].types[0];
    const symbol = checker.getSymbolAtLocation(heritage.expression);
    requireShape(symbol, `heritage symbol: ${node.name.text}`);
    resolvedDeclaration(
      checker,
      symbol,
      heritageTarget.path,
      heritageTarget.name,
      ts.isInterfaceDeclaration
    );
  } else {
    requireShape(
      !node.heritageClauses?.length,
      `interface heritage: ${node.name.text}`
    );
  }
  const actual = node.members.map((member) => {
    requireShape(
      ts.isPropertySignature(member) &&
        ts.isIdentifier(member.name) &&
        member.type &&
        !member.modifiers?.length,
      `property: ${node.name.text}`
    );
    return [
      member.name.text,
      Boolean(member.questionToken),
      member.type.getText().replace(/\s+/gu, ""),
    ];
  });
  requireShape(
    JSON.stringify(actual) === JSON.stringify(expected),
    `fields: ${node.name.text}`
  );
  return actual;
}

// Require a field's named type to resolve to one exact imported declaration.
function resolvedFieldType(checker, node, fieldName, target) {
  const members = node.members.filter(
    (member) =>
      ts.isPropertySignature(member) &&
      ts.isIdentifier(member.name) &&
      member.name.text === fieldName
  );
  requireShape(members.length === 1, `field reference: ${fieldName}`);
  const type = members[0].type;
  requireShape(
    type &&
      ts.isTypeReferenceNode(type) &&
      ts.isIdentifier(type.typeName) &&
      !type.typeArguments?.length,
    `named field type: ${fieldName}`
  );
  const symbol = checker.getSymbolAtLocation(type.typeName);
  requireShape(symbol, `field type symbol: ${fieldName}`);
  resolvedDeclaration(
    checker,
    symbol,
    target.path,
    target.name,
    target.predicate
  );
}

// Preserve a direct reexport only when the compiler resolves its canonical constant.
function sailingDayAlias(checker, source, name, targetPath, rustType) {
  const symbol = exportSymbol(checker, source, name);
  requireShape(symbol.flags & ts.SymbolFlags.Alias, `reexport alias: ${name}`);
  const exportSpecifiers = (symbol.declarations ?? []).filter(
    (node) =>
      ts.isExportSpecifier(node) &&
      !node.isTypeOnly &&
      !node.propertyName &&
      node.getSourceFile() === source
  );
  requireShape(exportSpecifiers.length === 1, `direct reexport: ${name}`);
  const declaration = resolvedDeclaration(
    checker,
    symbol,
    targetPath,
    name,
    isConstVariable
  );
  const type = checker.getTypeAtLocation(declaration);
  // Preserve the primitive literal domain that the existing scalar generator owns.
  if (rustType === "u8") {
    requireShape(
      type.flags & ts.TypeFlags.NumberLiteral,
      `number alias: ${name}`
    );
  } else {
    requireShape(
      type.flags & ts.TypeFlags.StringLiteral,
      `string alias: ${name}`
    );
  }
  return `pub const ${name}: ${rustType} = super::generated_shared_scalars::${name};`;
}

// Compute a nonnegative integer product from literal AST nodes.
function integer(node) {
  // Admit only a nonnegative safe numeric literal.
  if (ts.isNumericLiteral(node)) {
    const result = Number(node.text);
    requireShape(
      Number.isSafeInteger(result) && result >= 0,
      "integer literal"
    );
    return result;
  }
  requireShape(
    ts.isBinaryExpression(node) &&
      node.operatorToken.kind === ts.SyntaxKind.AsteriskToken,
    "integer expression"
  );
  const result = integer(node.left) * integer(node.right);
  requireShape(Number.isSafeInteger(result), "integer product");
  return result;
}

// Convert a canonical source path to one collision-resistant Rust receipt name.
function sourceReceiptName(filename) {
  return filename
    .replace(/\.ts$/u, "")
    .replace(/([a-z0-9])([A-Z])/gu, "$1_$2")
    .replaceAll("/", "_")
    .toUpperCase();
}

// Format generated Rust through the pinned existing formatter.
function formatRust(lines) {
  const formatted = spawnSync(
    RUSTFMT,
    ["--edition", "2024", "--emit", "stdout"],
    { encoding: "utf8", input: lines.join("\n") }
  );
  requireShape(
    !formatted.error && formatted.status === 0,
    "rustfmt rejected generated source"
  );
  return formatted.stdout;
}

// Derive seven non-duplicated shared bindings from compiler-resolved TypeScript.
export function generateSharedCompositeContractSource({
  root = ROOT,
  readFile = (filename) => fs.readFileSync(filename, "utf8"),
} = {}) {
  const { checker, sources } = compileSources(root, readFile);
  const lines = [
    "// @generated by rust/tools/generate-shared-composite-contract.mjs; do not edit.",
    "",
  ];
  // Pin every direct and imported/reexported canonical authority.
  for (const filename of SOURCE_PATHS) {
    const text = readFile(path.join(root, filename));
    const hash = crypto.createHash("sha256").update(text).digest("hex");
    lines.push(
      `pub const ${sourceReceiptName(filename)}_SHA256: &str = "${hash}";`
    );
  }
  lines.push("");

  const scheduleApi = sources.get("shared/api/schedules.ts");
  const scheduleResponse = directDeclaration(
    checker,
    scheduleApi,
    "GetScheduleResponse",
    ts.isInterfaceDeclaration
  );
  fields(checker, scheduleResponse, [
    ["schedule", false, "Schedule"],
    ["timestamp", false, "number"],
  ]);
  resolvedFieldType(checker, scheduleResponse, "schedule", {
    name: "Schedule",
    path: path.join(root, "shared/contracts/schedules.ts"),
    predicate: ts.isInterfaceDeclaration,
  });
  lines.push(
    "// Source binding: shared/api/schedules.ts#GetScheduleResponse",
    "#[derive(Clone, Debug, PartialEq)]",
    "pub struct GetScheduleResponse {",
    "    pub schedule: super::Schedule,",
    "    pub timestamp: f64,",
    "}",
    ""
  );

  const json = sources.get("shared/contracts/json.ts");
  const scalar = directDeclaration(
    checker,
    json,
    "JsonScalar",
    ts.isTypeAliasDeclaration
  );
  requireShape(
    !scalar.typeParameters?.length &&
      ts.isUnionTypeNode(scalar.type) &&
      scalar.type.types.map((item) => item.getText()).join("|") ===
        "boolean|null|number|string",
    "JsonScalar union"
  );
  lines.push(
    "// Source binding: shared/contracts/json.ts#JsonScalar",
    "#[derive(Clone, Debug, PartialEq)]",
    "pub enum JsonScalar {",
    "    Boolean(bool),",
    "    Null,",
    "    Number(f64),",
    "    String(String),",
    "}",
    ""
  );

  const boarding = sources.get("shared/data/boardingRules.ts");
  const cutoff = directDeclaration(
    checker,
    boarding,
    "BOARDING_CUTOFF_SECONDS",
    isConstVariable
  ).initializer;
  requireShape(cutoff, "boarding cutoff initializer");
  lines.push(
    "// Source binding: shared/data/boardingRules.ts#BOARDING_CUTOFF_SECONDS",
    `pub const BOARDING_CUTOFF_SECONDS: f64 = ${integer(cutoff)}.0;`,
    ""
  );

  const policies = sources.get("shared/lib/fareCollectionPolicy.ts");
  const policy = directDeclaration(
    checker,
    policies,
    "FareCollectionPolicy",
    ts.isInterfaceDeclaration
  );
  const policyFields = fields(checker, policy, [
    ["arrivingTerminalId", false, "string"],
    ["departingTerminalId", false, "string"],
    ["fareCollected", false, "boolean"],
    ["noFareMessage", true, "string"],
    ["noFareSourceUrl", true, "string"],
    ["policyVersion", false, "string"],
    ["reviewedAt", false, "string"],
    ["reviewedBy", false, "string"],
    ["reviewedForCacheFlushGeneration", false, "string|null"],
    ["roundTrip", false, "boolean"],
    ["sourceUrl", false, "string"],
  ]);
  lines.push(
    "// Source binding: shared/lib/fareCollectionPolicy.ts#FareCollectionPolicy",
    "#[derive(Clone, Debug, Eq, PartialEq)]",
    "pub struct FareCollectionPolicy {"
  );
  // Preserve optional keys separately from required nullable values.
  for (const [name, optional, type] of policyFields) {
    const fieldName = name
      .replace(/([a-z0-9])([A-Z])/gu, "$1_$2")
      .toLowerCase();
    // Document optional source keys at their generated representation.
    if (optional) lines.push("    /// optional source key");
    // Document the distinct required-but-nullable representation.
    if (type === "string|null")
      lines.push("    /// required source key with a nullable value");
    const rustType =
      type === "boolean"
        ? "bool"
        : type === "string|null" || optional
          ? "Option<String>"
          : "String";
    lines.push(`    pub ${fieldName}: ${rustType},`);
  }
  lines.push("}", "");

  const seo = sources.get("shared/lib/seo.ts");
  const seoTerminal = directDeclaration(
    checker,
    seo,
    "SeoTerminal",
    ts.isInterfaceDeclaration
  );
  fields(checker, seoTerminal, [
    ["name", false, "string"],
    ["slug", false, "string"],
  ]);
  const routeTerminal = directDeclaration(
    checker,
    seo,
    "SeoRouteTerminal",
    ts.isInterfaceDeclaration
  );
  fields(checker, routeTerminal, [["mates", false, "readonlyunknown[]"]], {
    name: "SeoTerminal",
    path: seo.fileName,
  });
  lines.push(
    "// Source binding: shared/lib/seo.ts#SeoRouteTerminal",
    "/// Nontransport collection cardinality only, never the unknown members.",
    "#[derive(Clone, Debug, Eq, PartialEq)]",
    "pub struct SeoRouteTerminal {",
    "    pub terminal: super::generated_seo::SeoTerminal,",
    "    pub mates_count: usize,",
    "}",
    ""
  );

  const sailing = sources.get("shared/lib/ssrSailingDay.ts");
  const cachePath = path.join(root, "shared/lib/ssrCachePolicy.ts");
  lines.push(
    "// Source binding: shared/lib/ssrSailingDay.ts#SAILING_DAY_BOUNDARY_HOUR",
    sailingDayAlias(
      checker,
      sailing,
      "SAILING_DAY_BOUNDARY_HOUR",
      cachePath,
      "u8"
    ),
    "// Source binding: shared/lib/ssrSailingDay.ts#SAILING_DAY_ZONE",
    sailingDayAlias(checker, sailing, "SAILING_DAY_ZONE", cachePath, "&str"),
    "",
    "#[cfg(test)]",
    '#[path = "generated_shared_composites_tests.rs"]',
    "mod tests;",
    ""
  );
  return formatRust(lines);
}

// Parse one explicit fail-closed generator mode.
export function parseMode(args) {
  // No arguments verify checked-in bytes rather than accepting them.
  if (args.length === 0) return "check";
  requireShape(
    args.length === 1 && ["--check", "--stdout", "--write"].includes(args[0]),
    "usage: generate-shared-composite-contract.mjs [--check|--stdout|--write]"
  );
  return args[0].slice(2);
}

// Replace the owned output atomically and remove any failed temporary write.
function writeAtomically(outputPath, source) {
  const temporary = `${outputPath}.${process.pid}.tmp`;
  try {
    fs.writeFileSync(temporary, source, { flag: "wx" });
    fs.renameSync(temporary, outputPath);
  } finally {
    // A successful rename removes the temporary path; failure cleanup remains bounded.
    if (fs.existsSync(temporary)) fs.rmSync(temporary);
  }
}

// Check, print or explicitly regenerate only the assigned output.
function main(args) {
  const mode = parseMode(args);
  const generated = generateSharedCompositeContractSource();
  const outputPath = path.join(ROOT, OUTPUT);
  // Stdout is a mutation-free generator integration surface.
  if (mode === "stdout") {
    process.stdout.write(generated);
    return;
  }
  // Repository mutation is available only through the explicit write mode.
  if (mode === "write") {
    writeAtomically(outputPath, generated);
    process.stdout.write(`wrote ${OUTPUT}\n`);
    return;
  }
  requireShape(
    fs.existsSync(outputPath) &&
      fs.readFileSync(outputPath, "utf8") === generated,
    "generated output is stale; run with --write"
  );
  process.stdout.write(`verified ${OUTPUT}\n`);
}

const isEntrypoint =
  process.argv[1] !== undefined &&
  pathToFileURL(path.resolve(process.argv[1])).href === import.meta.url;
// Run the CLI only for direct invocation, never test imports.
if (isEntrypoint) {
  try {
    main(process.argv.slice(2));
  } catch (error) {
    const message = error instanceof Error ? error.message : String(error);
    process.stderr.write(`generate-shared-composite-contract: ${message}\n`);
    process.exitCode = 1;
  }
}
