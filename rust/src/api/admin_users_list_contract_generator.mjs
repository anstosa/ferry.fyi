#!/usr/bin/env node

import crypto from "node:crypto";
import { spawnSync } from "node:child_process";
import fs from "node:fs";
import path from "node:path";
import process from "node:process";
import { fileURLToPath, pathToFileURL } from "node:url";

import ts from "typescript";

import { generateAdminContractSource } from "../../tools/generate-schedule-contract.mjs";

const REPOSITORY_ROOT = path.resolve(
  path.dirname(fileURLToPath(import.meta.url)),
  "../../.."
);
const DEFAULT_SOURCE = path.join(REPOSITORY_ROOT, "shared/contracts/admin.ts");
const DEFAULT_OUTPUT = path.join(
  REPOSITORY_ROOT,
  "rust/src/api/admin_users_list_generated.rs"
);
const DEFAULT_CANONICAL_OUTPUT = path.join(
  REPOSITORY_ROOT,
  "rust/src/contract/generated_admin.rs"
);

const INTERFACES = {
  AdminUserList: {
    items: { optional: false, type: "AdminUserListItem[]" },
    page: { optional: false, type: "number" },
    pageSize: { optional: false, type: "number" },
    total: { optional: false, type: "number" },
  },
  AdminUserListItem: {
    email: { optional: true, type: "string" },
    subject: { optional: false, type: "string" },
  },
};

// report one fail-closed admin directory contract error
class AdminUsersListGenerationError extends Error {
  constructor(message) {
    super(message);
    this.name = "AdminUsersListGenerationError";
  }
}

// hash canonical source or validated schema bytes
function sha256(value) {
  return crypto.createHash("sha256").update(value).digest("hex");
}

// locate and validate one exact interface field map
function interfaceSchema(sourceFile, name, expected) {
  const matches = sourceFile.statements.filter(
    (statement) =>
      ts.isInterfaceDeclaration(statement) && statement.name.text === name
  );
  // reject missing or merged declarations
  if (matches.length !== 1) {
    throw new AdminUsersListGenerationError(
      `${name}: expected one interface declaration`
    );
  }
  const fields = new Map();
  // classify every interface member
  for (const member of matches[0].members) {
    // reject methods, computed names, and untyped members
    if (
      !ts.isPropertySignature(member) ||
      !member.type ||
      !ts.isIdentifier(member.name)
    ) {
      throw new AdminUsersListGenerationError(`${name}: unsupported member`);
    }
    fields.set(member.name.text, {
      optional: member.questionToken !== undefined,
      type: member.type.getText().replace(/\s+/g, " ").trim(),
    });
  }
  const actualNames = [...fields.keys()].sort();
  const expectedNames = Object.keys(expected).sort();
  // reject privileged response widening or omission
  if (actualNames.join(",") !== expectedNames.join(",")) {
    throw new AdminUsersListGenerationError(
      `${name}: expected fields ${expectedNames.join(",")}; received ${actualNames.join(",")}`
    );
  }
  // preserve exact optionality and canonical field types
  for (const [field, descriptor] of Object.entries(expected)) {
    const actual = fields.get(field);
    // reject optionality or type drift
    if (
      actual.optional !== descriptor.optional ||
      actual.type !== descriptor.type
    ) {
      throw new AdminUsersListGenerationError(
        `${name}.${field}: expected ${descriptor.optional ? "optional " : "required "}${descriptor.type}; received ${actual.optional ? "optional " : "required "}${actual.type}`
      );
    }
  }
  return Object.fromEntries([...fields].sort());
}

// compile and validate only the owner directory projection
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
    throw new AdminUsersListGenerationError(
      `typescript compiler rejected admin contract:\n${diagnostics
        .map((diagnostic) =>
          ts.flattenDiagnosticMessageText(diagnostic.messageText, "\n")
        )
        .join("\n")}`
    );
  }
  const sourceFile = program.getSourceFile(sourcePath);
  // require the exact compiler root
  if (!sourceFile) {
    throw new AdminUsersListGenerationError(
      "compiler did not load admin source"
    );
  }
  return Object.fromEntries(
    Object.entries(INTERFACES).map(([name, expected]) => [
      name,
      interfaceSchema(sourceFile, name, expected),
    ])
  );
}

// render list-only provenance and canonical compatibility reexports
function renderSchema(schema, sourceHash) {
  return `// @generated compatibility surface; canonical types are in rust/src/contract/generated_admin.rs.

pub const ADMIN_USERS_LIST_SCHEMA_SHA256: &str = ${JSON.stringify(sha256(JSON.stringify(schema)))};
pub const ADMIN_USERS_LIST_SOURCE_SHA256: &str = ${JSON.stringify(sourceHash)};

pub use crate::contract::generated_admin::{AdminUserList, AdminUserListItem};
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
    throw new AdminUsersListGenerationError(
      `rustfmt failed: ${result.error.message}`
    );
  }
  // reject invalid emitted Rust
  if (result.status !== 0) {
    throw new AdminUsersListGenerationError(
      `rustfmt rejected generated admin directory: ${result.stderr.trim()}`
    );
  }
  return result.stdout;
}

// generate a checked compatibility surface over the canonical admin graph
export function generateAdminUsersListContractSource({
  sourcePath = DEFAULT_SOURCE,
  canonicalOutputPath = DEFAULT_CANONICAL_OUTPUT,
} = {}) {
  const resolvedSourcePath = path.resolve(sourcePath);
  const resolvedCanonicalOutputPath = path.resolve(canonicalOutputPath);
  const source = fs.readFileSync(resolvedSourcePath);
  const canonical = generateAdminContractSource({
    adminPath: resolvedSourcePath,
  });
  // reject a stale canonical graph before emitting compatibility reexports
  if (
    !fs.existsSync(resolvedCanonicalOutputPath) ||
    fs.readFileSync(resolvedCanonicalOutputPath, "utf8") !== canonical
  ) {
    throw new AdminUsersListGenerationError(
      "canonical admin contract is stale; run rust/tools/generate-admin-contract.mjs --write"
    );
  }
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
  throw new AdminUsersListGenerationError(
    "usage: node rust/src/api/admin_users_list_contract_generator.mjs [--check|--stdout|--write]"
  );
}

// execute one generator command
function main(argv) {
  const mode = parseMode(argv);
  const source = generateAdminUsersListContractSource();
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
    throw new AdminUsersListGenerationError(
      "generated admin users list contract is stale; run with --write"
    );
  }
  process.stdout.write("generated admin users list contract is current\n");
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
    process.stderr.write(`admin-users-list-contract: ${message}\n`);
    process.exitCode = 1;
  }
}
