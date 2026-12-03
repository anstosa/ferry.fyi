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
const CLOCK = "shared/lib/leaderboardAutomaticClock.ts";
const VALIDATION = "shared/lib/leaderboardAutomaticContracts.ts";
const CANDIDATE = "shared/contracts/leaderboards.ts";
const OUTPUT = "rust/src/contract/generated_automatic_utility.rs";

// reject unexpected compiler structure at the actual declaration boundary
function requireShape(ok, detail) {
  if (!ok) throw new Error(`automatic utility: ${detail}`);
}

// compiler-resolve the selected source using the same local dependency graph
function compiler(root, readFile) {
  const options = {
    noEmit: true,
    target: ts.ScriptTarget.ES2022,
    module: ts.ModuleKind.ESNext,
    moduleResolution: ts.ModuleResolutionKind.Bundler,
    strict: true,
    skipLibCheck: true,
    types: [],
  };
  const host = ts.createCompilerHost(options);
  const original = host.readFile.bind(host);
  // override only the three admitted source inputs for bounded drift tests
  host.readFile = (filename) => {
    const relative = path.relative(root, filename);
    return [CLOCK, VALIDATION, CANDIDATE].includes(relative)
      ? readFile(filename)
      : original(filename);
  };
  const getSourceFile = host.getSourceFile.bind(host);
  host.getSourceFile = (
    filename,
    languageVersion,
    onError,
    shouldCreateNewSourceFile
  ) => {
    const relative = path.relative(root, filename);
    if ([CLOCK, VALIDATION, CANDIDATE].includes(relative))
      return ts.createSourceFile(
        filename,
        readFile(filename),
        languageVersion,
        true
      );
    return getSourceFile(
      filename,
      languageVersion,
      onError,
      shouldCreateNewSourceFile
    );
  };
  const program = ts.createProgram(
    [CLOCK, VALIDATION, CANDIDATE].map((source) => path.join(root, source)),
    options,
    host
  );
  const diagnostics = ts.getPreEmitDiagnostics(program);
  requireShape(
    !diagnostics.length,
    diagnostics
      .map((item) => ts.flattenDiagnosticMessageText(item.messageText, "\n"))
      .join("\n")
  );
  return { program, checker: program.getTypeChecker() };
}

// return the actual exported declaration, not an alias or merged declaration
function direct(source, checker, name, kind) {
  const module = checker.getSymbolAtLocation(source);
  requireShape(module, "missing compiler module");
  const declaration =
    checker
      .getExportsOfModule(module)
      .find((symbol) => symbol.getName() === name)?.declarations ?? [];
  requireShape(
    declaration.length === 1 &&
      declaration[0].getSourceFile() === source &&
      kind(declaration[0]),
    `declaration ${name}`
  );
  return declaration[0];
}

// prove any named reference resolves to the exact canonical declaration
function reference(node, checker, target) {
  if (
    !ts.isTypeReferenceNode(node) ||
    !ts.isIdentifier(node.typeName) ||
    node.typeArguments?.length
  )
    return false;
  const symbol = checker.getSymbolAtLocation(node.typeName);
  const resolved =
    symbol &&
    (symbol.flags & ts.SymbolFlags.Alias
      ? checker.getAliasedSymbol(symbol)
      : symbol);
  return (
    resolved?.declarations?.length === 1 && resolved.declarations[0] === target
  );
}

// retain each reviewed required interface field and its canonical type
function interfaceFields(node, rules) {
  requireShape(
    !node.heritageClauses?.length &&
      !node.typeParameters?.length &&
      node.members.length === rules.length,
    `interface ${node.name.text}`
  );
  for (const [index, [name, type]] of rules.entries()) {
    const member = node.members[index];
    requireShape(
      ts.isPropertySignature(member) &&
        ts.isIdentifier(member.name) &&
        member.name.text === name &&
        !member.questionToken &&
        !member.modifiers?.length &&
        member.type &&
        type(member.type),
      `field ${node.name.text}.${name}`
    );
  }
}

// derive literal unions without widening the accepted error/decision domains
function literalUnion(node, expected) {
  requireShape(
    !node.typeParameters?.length && ts.isUnionTypeNode(node.type),
    `union ${node.name.text}`
  );
  const strings = node.type.types.map((member) => {
    requireShape(
      ts.isLiteralTypeNode(member) && ts.isStringLiteral(member.literal),
      `literal ${node.name.text}`
    );
    return member.literal.text;
  });
  requireShape(
    JSON.stringify(strings) === JSON.stringify(expected),
    `changed literal union ${node.name.text}`
  );
  return strings;
}

// render one closed string union with exact wire spellings
function renderEnum(name, values) {
  const names = values.map((value) =>
    value
      .split("_")
      .map((part) => part[0].toUpperCase() + part.slice(1))
      .join("")
  );
  return [
    "#[derive(Clone, Copy, Debug, Eq, PartialEq)]",
    `pub enum ${name} {`,
    ...names.map((variant) => `    ${variant},`),
    "}",
    "",
    `impl ${name} {`,
    "    /// return the exact source literal",
    "    pub const fn as_str(self) -> &'static str {",
    "        match self {",
    ...names.map(
      (variant, index) => `            Self::${variant} => "${values[index]}",`
    ),
    "        }",
    "    }",
    "}",
    "",
  ];
}

// render a reviewed required-field carrier
function renderStruct(name, fields) {
  return [
    "#[derive(Clone, Debug, PartialEq)]",
    `pub struct ${name} {`,
    ...fields.map(
      ([field, type]) =>
        `    pub ${field.replace(/([a-z0-9])([A-Z])/g, "$1_$2").toLowerCase()}: ${type},`
    ),
    "}",
    "",
  ];
}

// generate exact clock and JSON-validation types without running their logic
export function generateAutomaticUtilityContractSource({
  root = ROOT,
  readFile = (filename) => fs.readFileSync(filename, "utf8"),
} = {}) {
  const { program, checker } = compiler(root, readFile);
  const source = (relative) => program.getSourceFile(path.join(root, relative));
  const clock = source(CLOCK);
  const validation = source(VALIDATION);
  const candidate = direct(
    source(CANDIDATE),
    checker,
    "AutomaticCheckinCandidateV1",
    ts.isTypeAliasDeclaration
  );
  const lines = [
    "// @generated by rust/tools/generate-automatic-utility-contract.mjs; do not edit.",
    "",
    "use super::generated_native_checkin_policy::AutomaticCheckinCandidateV1;",
    "",
  ];
  for (const file of [CLOCK, VALIDATION, CANDIDATE]) {
    const text = readFile(path.join(root, file));
    const hash = crypto.createHash("sha256").update(text).digest("hex");
    const name = path
      .basename(file, ".ts")
      .replace(/([a-z0-9])([A-Z])/g, "$1_$2")
      .toUpperCase();
    lines.push(`pub const ${name}_SOURCE_SHA256: &str = "${hash}";`);
  }
  lines.push("");
  const primitive = (kind) => (node) => node.kind === kind;
  for (const [name, keys] of [
    [
      "AutomaticTrustedClockAnchorV1",
      ["bootId", "monotonicTimeMs", "serverTimeMs", "wallTimeMs"],
    ],
    [
      "AutomaticTrustedClockSampleV1",
      ["bootId", "monotonicTimeMs", "wallTimeMs"],
    ],
  ]) {
    const fields = keys.map((key) => [
      key,
      key === "bootId" ? "String" : "f64",
    ]);
    const rules = fields.map(([key, type]) => [
      key,
      primitive(
        type === "String"
          ? ts.SyntaxKind.StringKeyword
          : ts.SyntaxKind.NumberKeyword
      ),
    ]);
    interfaceFields(
      direct(clock, checker, name, ts.isInterfaceDeclaration),
      rules
    );
    lines.push(
      `// Source binding: ${CLOCK}#${name}`,
      ...renderStruct(name, fields)
    );
  }
  const decision = "AutomaticCandidateServerTimeDecisionV1";
  const decisionValues = literalUnion(
    direct(clock, checker, decision, ts.isTypeAliasDeclaration),
    ["admitted", "expired", "future_timestamp"]
  );
  lines.push(
    `// Source binding: ${CLOCK}#${decision}`,
    ...renderEnum(decision, decisionValues)
  );
  const capacity = "AutomaticQueueCapacityResultV1";
  const candidateArray = (node) =>
    ts.isArrayTypeNode(node) && reference(node.elementType, checker, candidate);
  interfaceFields(direct(clock, checker, capacity, ts.isInterfaceDeclaration), [
    ["dropped", candidateArray],
    ["retained", candidateArray],
  ]);
  lines.push(
    `// Source binding: ${CLOCK}#${capacity}`,
    ...renderStruct(capacity, [
      ["dropped", "Vec<AutomaticCheckinCandidateV1>"],
      ["retained", "Vec<AutomaticCheckinCandidateV1>"],
    ])
  );
  const error = "AutomaticCheckinCandidateJsonError";
  const errorNode = direct(
    validation,
    checker,
    error,
    ts.isTypeAliasDeclaration
  );
  const errorValues = literalUnion(errorNode, [
    "malformed_payload",
    "payload_too_large",
    "schema_invalid",
  ]);
  lines.push(
    `// Source binding: ${VALIDATION}#${error}`,
    ...renderEnum(error, errorValues)
  );
  const result = "AutomaticCheckinCandidateJsonResult";
  const resultNode = direct(
    validation,
    checker,
    result,
    ts.isTypeAliasDeclaration
  );
  requireShape(
    !resultNode.typeParameters?.length &&
      ts.isUnionTypeNode(resultNode.type) &&
      resultNode.type.types.length === 2,
    `union ${result}`
  );
  for (const [index, branch] of resultNode.type.types.entries()) {
    requireShape(
      ts.isTypeLiteralNode(branch) && branch.members.length === 2,
      `branch ${result}`
    );
    const [payload, tag] = branch.members;
    const [name, target, flag] =
      index === 0
        ? ["candidate", candidate, ts.SyntaxKind.TrueKeyword]
        : ["error", errorNode, ts.SyntaxKind.FalseKeyword];
    requireShape(
      ts.isPropertySignature(payload) &&
        ts.isIdentifier(payload.name) &&
        payload.name.text === name &&
        !payload.questionToken &&
        !payload.modifiers?.length &&
        payload.type &&
        reference(payload.type, checker, target),
      `payload ${result}.${name}`
    );
    requireShape(
      ts.isPropertySignature(tag) &&
        ts.isIdentifier(tag.name) &&
        tag.name.text === "ok" &&
        !tag.questionToken &&
        !tag.modifiers?.length &&
        tag.type &&
        ts.isLiteralTypeNode(tag.type) &&
        tag.type.literal.kind === flag,
      `discriminant ${result}`
    );
  }
  lines.push(
    `// Source binding: ${VALIDATION}#${result}`,
    "#[derive(Clone, Debug, PartialEq)]",
    `pub enum ${result} {`,
    "    Valid { candidate: AutomaticCheckinCandidateV1 },",
    "    Invalid { error: AutomaticCheckinCandidateJsonError },",
    "}",
    ""
  );
  lines.push(
    "#[cfg(test)]",
    '#[path = "generated_automatic_utility_tests.rs"]',
    "mod tests;",
    ""
  );
  const formatted = spawnSync(
    "/home/linuxbrew/.linuxbrew/Cellar/rust/1.97.1/bin/rustfmt",
    ["--edition", "2024", "--emit", "stdout"],
    { encoding: "utf8", input: lines.join("\n") }
  );
  requireShape(
    formatted.status === 0 && !formatted.error,
    "rustfmt rejected generated source"
  );
  return formatted.stdout;
}

// check by default; write only on explicit command
function main(args) {
  const mode = args[0] ?? "--check";
  requireShape(
    args.length <= 1 && ["--stdout", "--check", "--write"].includes(mode),
    "invalid mode"
  );
  const source = generateAutomaticUtilityContractSource();
  const output = path.join(ROOT, OUTPUT);
  if (mode === "--stdout") process.stdout.write(source);
  else if (mode === "--write") {
    const temp = `${output}.${process.pid}.tmp`;
    fs.writeFileSync(temp, source, { flag: "wx" });
    fs.renameSync(temp, output);
  } else
    requireShape(
      fs.readFileSync(output, "utf8") === source,
      "stale generated output"
    );
}

if (
  process.argv[1] &&
  import.meta.url === pathToFileURL(path.resolve(process.argv[1])).href
)
  main(process.argv.slice(2));
