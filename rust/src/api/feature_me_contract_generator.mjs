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
  "server/lib/leaderboardFlags.ts"
);
const DEFAULT_OUTPUT = path.join(
  REPOSITORY_ROOT,
  "rust/src/api/feature_me_generated.rs"
);
const FUNCTION_NAME = "getFeatureFlagsForSubject";

// report one fail-closed response schema error
class FeatureMeGenerationError extends Error {
  constructor(message) {
    super(message);
    this.name = "FeatureMeGenerationError";
  }
}

// hash canonical source or compiler schema bytes
function sha256(value) {
  return crypto.createHash("sha256").update(value).digest("hex");
}

// locate the exact exported subject-aware decision function
function findFunctionDeclaration(sourceFile) {
  for (const statement of sourceFile.statements) {
    // admit only the current exported const declaration
    if (!ts.isVariableStatement(statement)) continue;
    for (const declaration of statement.declarationList.declarations) {
      // preserve the exact canonical symbol name
      if (
        ts.isIdentifier(declaration.name) &&
        declaration.name.text === FUNCTION_NAME
      ) {
        return declaration;
      }
    }
  }
  throw new FeatureMeGenerationError(`missing canonical ${FUNCTION_NAME}`);
}

// compile and validate the inferred canonical response type
function buildSchema(sourcePath) {
  const sourceRoot = path.dirname(path.dirname(path.dirname(sourcePath)));
  const program = ts.createProgram([sourcePath], {
    baseUrl: sourceRoot,
    ignoreDeprecations: "6.0",
    module: ts.ModuleKind.ESNext,
    moduleResolution: ts.ModuleResolutionKind.Bundler,
    noEmit: true,
    paths: {
      "shared/*": ["shared/*"],
      "~/*": ["server/*"],
    },
    skipLibCheck: true,
    strict: true,
    target: ts.ScriptTarget.ES2022,
    typeRoots: [path.join(REPOSITORY_ROOT, "node_modules/@types")],
    types: ["node"],
  });
  const diagnostics = ts.getPreEmitDiagnostics(program);
  // reject compiler-invalid canonical input
  if (diagnostics.length > 0) {
    throw new FeatureMeGenerationError(
      `typescript compiler rejected feature response:\n${diagnostics
        .map((diagnostic) =>
          ts.flattenDiagnosticMessageText(diagnostic.messageText, "\n")
        )
        .join("\n")}`
    );
  }
  const sourceFile = program.getSourceFile(sourcePath);
  // require the exact compiler root
  if (!sourceFile) {
    throw new FeatureMeGenerationError("compiler did not load feature source");
  }
  const declaration = findFunctionDeclaration(sourceFile);
  const checker = program.getTypeChecker();
  const symbol = checker.getSymbolAtLocation(declaration.name);
  // reject a declaration the compiler cannot bind
  if (!symbol) {
    throw new FeatureMeGenerationError(
      `compiler did not bind ${FUNCTION_NAME}`
    );
  }
  const functionType = checker.getTypeOfSymbolAtLocation(symbol, declaration);
  const signatures = checker.getSignaturesOfType(
    functionType,
    ts.SignatureKind.Call
  );
  // require one non-overloaded canonical call signature
  if (signatures.length !== 1) {
    throw new FeatureMeGenerationError(
      `${FUNCTION_NAME}: expected one call signature`
    );
  }
  const responseType = checker.getAwaitedType(
    checker.getReturnTypeOfSignature(signatures[0])
  );
  // require a concrete awaited response
  if (!responseType) {
    throw new FeatureMeGenerationError(
      `${FUNCTION_NAME}: response is not awaitable`
    );
  }
  const properties = checker.getPropertiesOfType(responseType);
  const expected = [
    "automaticLeaderboardCheckinsEnabled",
    "leaderboardsEnabled",
  ];
  const actual = properties.map(({ name }) => name).sort();
  // reject newly reachable or missing public response fields
  if (actual.join(",") !== [...expected].sort().join(",")) {
    throw new FeatureMeGenerationError(
      `${FUNCTION_NAME}: expected fields ${[...expected].sort().join(",")}; received ${actual.join(",")}`
    );
  }
  const schema = {};
  // validate every inferred property through the compiler
  for (const name of expected) {
    const property = properties.find((candidate) => candidate.name === name);
    const type = checker.getTypeOfSymbolAtLocation(property, declaration);
    const optional = (property.flags & ts.SymbolFlags.Optional) !== 0;
    const typeText = checker.typeToString(type, declaration);
    // preserve required boolean wire fields
    if (optional || typeText !== "boolean") {
      throw new FeatureMeGenerationError(
        `${FUNCTION_NAME}.${name}: expected required boolean; received ${optional ? "optional " : ""}${typeText}`
      );
    }
    schema[name] = { optional, type: typeText };
  }
  return schema;
}

// render the compiler-validated feature response
function renderSchema(schema, sourceHash) {
  return `// @generated by rust/src/api/feature_me_contract_generator.mjs; do not edit.

pub const FEATURE_ME_SCHEMA_SHA256: &str = ${JSON.stringify(sha256(JSON.stringify(schema)))};
pub const FEATURE_ME_SOURCE_SHA256: &str = ${JSON.stringify(sourceHash)};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct FeatureMeFlags {
    pub automatic_leaderboard_checkins_enabled: bool,
    pub leaderboards_enabled: bool,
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
    throw new FeatureMeGenerationError(
      `rustfmt failed: ${result.error.message}`
    );
  }
  // reject invalid emitted Rust
  if (result.status !== 0) {
    throw new FeatureMeGenerationError(
      `rustfmt rejected generated feature response: ${result.stderr.trim()}`
    );
  }
  return result.stdout;
}

// generate the canonical subject-aware feature response
export function generateFeatureMeContractSource({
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
  throw new FeatureMeGenerationError(
    "usage: node rust/src/api/feature_me_contract_generator.mjs [--check|--stdout|--write]"
  );
}

// execute one generator command
function main(argv) {
  const mode = parseMode(argv);
  const source = generateFeatureMeContractSource();
  // print without mutation
  if (mode === "stdout") {
    process.stdout.write(source);
    return;
  }
  // write atomically inside the owned API directory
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
    throw new FeatureMeGenerationError(
      "generated feature response is stale; run with --write"
    );
  }
  process.stdout.write("generated feature response is current\n");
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
    process.stderr.write(`feature-me-contract: ${message}\n`);
    process.exitCode = 1;
  }
}
