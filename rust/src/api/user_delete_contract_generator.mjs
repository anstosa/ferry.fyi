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
const DEFAULT_SOURCE = path.join(REPOSITORY_ROOT, "shared/contracts/user.ts");
const DEFAULT_OUTPUT = path.join(
  REPOSITORY_ROOT,
  "rust/src/api/user_delete_generated.rs"
);

// report one closed account deletion contract error
class UserDeleteGenerationError extends Error {
  constructor(message) {
    super(message);
    this.name = "UserDeleteGenerationError";
  }
}

// hash canonical source or schema bytes
function sha256(value) {
  return crypto.createHash("sha256").update(value).digest("hex");
}

// locate one uniquely named interface
function findInterface(sourceFile, name) {
  const matches = sourceFile.statements.filter(
    (statement) =>
      ts.isInterfaceDeclaration(statement) && statement.name.text === name
  );
  // reject missing or merged interfaces
  if (matches.length !== 1) {
    throw new UserDeleteGenerationError(
      `${name}: expected one interface declaration`
    );
  }
  return matches[0];
}

// validate one exact interface property map
function validateInterface(sourceFile, name, expected) {
  const declaration = findInterface(sourceFile, name);
  const fields = new Map();
  // classify every interface member
  for (const member of declaration.members) {
    // reject methods, computed fields, and untyped members
    if (
      !ts.isPropertySignature(member) ||
      !member.type ||
      !ts.isIdentifier(member.name)
    ) {
      throw new UserDeleteGenerationError(`${name}: unsupported member`);
    }
    fields.set(member.name.text, {
      optional: member.questionToken !== undefined,
      type: member.type.getText().replace(/\s+/g, " ").trim(),
    });
  }
  const actualNames = [...fields.keys()].sort();
  const expectedNames = Object.keys(expected).sort();
  // reject public request or result widening
  if (actualNames.join(",") !== expectedNames.join(",")) {
    throw new UserDeleteGenerationError(
      `${name}: expected fields ${expectedNames.join(",")}; received ${actualNames.join(",")}`
    );
  }
  // preserve field optionality and exact wire type
  for (const [field, descriptor] of Object.entries(expected)) {
    const actual = fields.get(field);
    if (
      actual.optional !== descriptor.optional ||
      actual.type !== descriptor.type
    ) {
      throw new UserDeleteGenerationError(
        `${name}.${field}: expected ${descriptor.optional ? "optional " : "required "}${descriptor.type}; received ${actual.optional ? "optional " : "required "}${actual.type}`
      );
    }
  }
  return Object.fromEntries([...fields.entries()].sort());
}

// validate the exact destructive confirmation constant
function confirmationLiteral(sourceFile) {
  for (const statement of sourceFile.statements) {
    // admit only the current exported constant declaration
    if (!ts.isVariableStatement(statement)) continue;
    for (const declaration of statement.declarationList.declarations) {
      // preserve the exact canonical symbol and literal initializer
      if (
        ts.isIdentifier(declaration.name) &&
        declaration.name.text === "ACCOUNT_DELETION_CONFIRMATION" &&
        declaration.initializer &&
        ts.isStringLiteral(declaration.initializer)
      ) {
        return declaration.initializer.text;
      }
    }
  }
  throw new UserDeleteGenerationError(
    "missing literal ACCOUNT_DELETION_CONFIRMATION"
  );
}

// compile and validate the canonical deletion request and result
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
    throw new UserDeleteGenerationError(
      `typescript compiler rejected user deletion contract:\n${diagnostics
        .map((diagnostic) =>
          ts.flattenDiagnosticMessageText(diagnostic.messageText, "\n")
        )
        .join("\n")}`
    );
  }
  const sourceFile = program.getSourceFile(sourcePath);
  // require the exact compiler root
  if (!sourceFile) {
    throw new UserDeleteGenerationError("compiler did not load user source");
  }
  return {
    confirmation: confirmationLiteral(sourceFile),
    payload: validateInterface(sourceFile, "AccountDeletionPayload", {
      confirmation: { optional: false, type: "string" },
      continuingBillingAcknowledged: { optional: true, type: "boolean" },
    }),
    result: validateInterface(sourceFile, "AccountDeletionResult", {
      status: { optional: false, type: '"complete"' },
    }),
  };
}

// render the compiler-validated deletion contract
function renderSchema(schema, sourceHash) {
  return `// @generated by rust/src/api/user_delete_contract_generator.mjs; do not edit.

extern crate alloc;

use alloc::string::String;

pub use crate::contract::generated_user::{
    ACCOUNT_DELETION_CONFIRMATION, AccountDeletionResult, AccountDeletionStatus,
};

pub const USER_DELETE_SCHEMA_SHA256: &str = ${JSON.stringify(sha256(JSON.stringify(schema)))};
pub const USER_DELETE_SOURCE_SHA256: &str = ${JSON.stringify(sourceHash)};
/// JSON-admission projection; explicit undefined cannot appear on the wire.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct AccountDeletionPayload {
    pub confirmation: String,
    pub continuing_billing_acknowledged: Option<bool>,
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
    throw new UserDeleteGenerationError(
      `rustfmt failed: ${result.error.message}`
    );
  }
  // reject invalid emitted Rust
  if (result.status !== 0) {
    throw new UserDeleteGenerationError(
      `rustfmt rejected generated deletion contract: ${result.stderr.trim()}`
    );
  }
  return result.stdout;
}

// generate the canonical account deletion contract
export function generateUserDeleteContractSource({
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
  throw new UserDeleteGenerationError(
    "usage: node rust/src/api/user_delete_contract_generator.mjs [--check|--stdout|--write]"
  );
}

// execute one generator command
function main(argv) {
  const mode = parseMode(argv);
  const source = generateUserDeleteContractSource();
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
    throw new UserDeleteGenerationError(
      "generated user deletion contract is stale; run with --write"
    );
  }
  process.stdout.write("generated user deletion contract is current\n");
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
    process.stderr.write(`user-delete-contract: ${message}\n`);
    process.exitCode = 1;
  }
}
