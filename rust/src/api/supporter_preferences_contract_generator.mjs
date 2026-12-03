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
const DEFAULT_SOURCE = path.join(
  REPOSITORY_ROOT,
  "shared/contracts/supporter.ts"
);
const DEFAULT_OUTPUT = path.join(
  REPOSITORY_ROOT,
  "rust/src/api/supporter_preferences_generated.rs"
);

const ENUMS = {
  SupporterLifecycleState: [
    "active",
    "billing-issue",
    "cancelled-active",
    "expired",
    "grace",
    "none",
    "refunded",
    "revoked",
    "unknown-inactive",
  ],
  SupporterPlanInterval: ["month", "unknown", "year"],
  SupporterStore: ["app_store", "play_store", "rc_billing", "unknown"],
};

const INTERFACES = {
  SupporterCheckoutAvailability: {
    android: { optional: false, type: "boolean" },
    ios: { optional: false, type: "boolean" },
    web: { optional: false, type: "boolean" },
  },
  SupporterSource: {
    activeUntil: { optional: false, type: "string | null" },
    lifecycleState: { optional: false, type: "SupporterLifecycleState" },
    planInterval: { optional: false, type: "SupporterPlanInterval" },
    productIdentifier: { optional: false, type: "string" },
    store: { optional: false, type: "SupporterStore" },
    willRenew: { optional: false, type: "boolean" },
  },
  SupporterStatus: {
    appUserId: { optional: false, type: "string" },
    checkoutAvailability: {
      optional: false,
      type: "SupporterCheckoutAvailability",
    },
    degradedCode: { optional: false, type: "string | null" },
    lastReconciledAt: { optional: false, type: "string | null" },
    lastVerifiedAt: { optional: false, type: "string | null" },
    sources: { optional: false, type: "SupporterSource[]" },
    supporterBadgeVisible: { optional: false, type: "boolean" },
  },
  SupporterSummary: {
    active: { optional: false, type: "boolean" },
    activeUntil: { optional: false, type: "string | null" },
    adsEnabled: { optional: false, type: "boolean" },
    lifecycleState: { optional: false, type: "SupporterLifecycleState" },
    resolved: { optional: false, type: "boolean" },
    revision: { optional: false, type: "string" },
  },
};

// report one fail-closed canonical contract error
class SupporterPreferencesGenerationError extends Error {
  constructor(message) {
    super(message);
    this.name = "SupporterPreferencesGenerationError";
  }
}

// hash canonical source or validated schema bytes
function sha256(value) {
  return crypto.createHash("sha256").update(value).digest("hex");
}

// locate one uniquely named type alias
function findTypeAlias(sourceFile, name) {
  const matches = sourceFile.statements.filter(
    (statement) =>
      ts.isTypeAliasDeclaration(statement) && statement.name.text === name
  );
  // reject missing or duplicate declarations
  if (matches.length !== 1) {
    throw new SupporterPreferencesGenerationError(
      `${name}: expected one type alias declaration`
    );
  }
  return matches[0];
}

// locate one uniquely named interface
function findInterface(sourceFile, name) {
  const matches = sourceFile.statements.filter(
    (statement) =>
      ts.isInterfaceDeclaration(statement) && statement.name.text === name
  );
  // reject missing or merged declarations
  if (matches.length !== 1) {
    throw new SupporterPreferencesGenerationError(
      `${name}: expected one interface declaration`
    );
  }
  return matches[0];
}

// validate one exact string-literal union
function validateEnum(sourceFile, name, expected) {
  const declaration = findTypeAlias(sourceFile, name);
  // require the canonical literal union shape
  if (!ts.isUnionTypeNode(declaration.type)) {
    throw new SupporterPreferencesGenerationError(
      `${name}: expected string literal union`
    );
  }
  const literals = declaration.type.types.map((node) => {
    // reject non-string union members
    if (!ts.isLiteralTypeNode(node) || !ts.isStringLiteral(node.literal)) {
      throw new SupporterPreferencesGenerationError(
        `${name}: expected only string literals`
      );
    }
    return node.literal.text;
  });
  // preserve every exact public literal
  if (literals.join(",") !== expected.join(",")) {
    throw new SupporterPreferencesGenerationError(
      `${name}: expected literals ${expected.join(",")}; received ${literals.join(",")}`
    );
  }
  return literals;
}

// validate one exact interface field map and inheritance edge
function validateInterface(sourceFile, name, expected) {
  const declaration = findInterface(sourceFile, name);
  const expectedBase = name === "SupporterStatus" ? "SupporterSummary" : null;
  const bases =
    declaration.heritageClauses?.flatMap((clause) =>
      clause.types.map((type) => type.expression.getText())
    ) ?? [];
  // reject inheritance drift and newly reachable base fields
  if (bases.join(",") !== (expectedBase ?? "")) {
    throw new SupporterPreferencesGenerationError(
      `${name}: expected base ${expectedBase ?? "none"}; received ${bases.join(",") || "none"}`
    );
  }
  const fields = new Map();
  // classify every directly declared member
  for (const member of declaration.members) {
    // reject methods, computed names, and untyped fields
    if (
      !ts.isPropertySignature(member) ||
      !member.type ||
      !ts.isIdentifier(member.name)
    ) {
      throw new SupporterPreferencesGenerationError(
        `${name}: unsupported member`
      );
    }
    fields.set(member.name.text, {
      optional: member.questionToken !== undefined,
      type: member.type.getText().replace(/\s+/g, " ").trim(),
    });
  }
  const actualNames = [...fields.keys()].sort();
  const expectedNames = Object.keys(expected).sort();
  // reject public response widening or omission
  if (actualNames.join(",") !== expectedNames.join(",")) {
    throw new SupporterPreferencesGenerationError(
      `${name}: expected fields ${expectedNames.join(",")}; received ${actualNames.join(",")}`
    );
  }
  // preserve every field's exact optionality and wire type
  for (const [field, descriptor] of Object.entries(expected)) {
    const actual = fields.get(field);
    // reject optionality or type drift
    if (
      actual.optional !== descriptor.optional ||
      actual.type !== descriptor.type
    ) {
      throw new SupporterPreferencesGenerationError(
        `${name}.${field}: expected ${descriptor.optional ? "optional " : "required "}${descriptor.type}; received ${actual.optional ? "optional " : "required "}${actual.type}`
      );
    }
  }
  return { base: expectedBase, fields: Object.fromEntries([...fields].sort()) };
}

// compile and validate the complete reachable supporter status graph
function buildSchema(sourcePath) {
  const program = ts.createProgram([sourcePath], {
    module: ts.ModuleKind.ESNext,
    moduleResolution: ts.ModuleResolutionKind.Bundler,
    noEmit: true,
    strict: true,
    target: ts.ScriptTarget.ES2022,
  });
  const diagnostics = ts.getPreEmitDiagnostics(program);
  // reject compiler-invalid canonical input
  if (diagnostics.length > 0) {
    throw new SupporterPreferencesGenerationError(
      `typescript compiler rejected supporter contract:\n${diagnostics
        .map((diagnostic) =>
          ts.flattenDiagnosticMessageText(diagnostic.messageText, "\n")
        )
        .join("\n")}`
    );
  }
  const sourceFile = program.getSourceFile(sourcePath);
  // require the exact compiler root
  if (!sourceFile) {
    throw new SupporterPreferencesGenerationError(
      "compiler did not load supporter source"
    );
  }
  return {
    enums: Object.fromEntries(
      Object.entries(ENUMS).map(([name, expected]) => [
        name,
        validateEnum(sourceFile, name, expected),
      ])
    ),
    interfaces: Object.fromEntries(
      Object.entries(INTERFACES).map(([name, expected]) => [
        name,
        validateInterface(sourceFile, name, expected),
      ])
    ),
  };
}

// emit only the preference-specific proof and reuse the canonical generated status graph
function renderSchema(schema, sourceHash) {
  return `// @generated by rust/src/api/supporter_preferences_contract_generator.mjs; do not edit.

pub const SUPPORTER_PREFERENCES_SCHEMA_SHA256: &str = ${JSON.stringify(sha256(JSON.stringify(schema)))};
pub const SUPPORTER_PREFERENCES_SOURCE_SHA256: &str = ${JSON.stringify(sourceHash)};

pub use crate::contract::generated_supporter::{
    SupporterCheckoutAvailability, SupporterLifecycleState, SupporterPlanInterval, SupporterSource,
    SupporterStatus, SupporterStore, SupporterSummary,
};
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
    throw new SupporterPreferencesGenerationError(
      `rustfmt failed: ${result.error.message}`
    );
  }
  // reject invalid emitted Rust
  if (result.status !== 0) {
    throw new SupporterPreferencesGenerationError(
      `rustfmt rejected generated supporter contract: ${result.stderr.trim()}`
    );
  }
  return result.stdout;
}

// generate the canonical supporter preference response contract
export function generateSupporterPreferencesContractSource({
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
  throw new SupporterPreferencesGenerationError(
    "usage: node rust/src/api/supporter_preferences_contract_generator.mjs [--check|--stdout|--write]"
  );
}

// execute one generator command
function main(argv) {
  const mode = parseMode(argv);
  const source = generateSupporterPreferencesContractSource();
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
    throw new SupporterPreferencesGenerationError(
      "generated supporter preferences contract is stale; run with --write"
    );
  }
  process.stdout.write("generated supporter preferences contract is current\n");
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
    process.stderr.write(`supporter-preferences-contract: ${message}\n`);
    process.exitCode = 1;
  }
}
