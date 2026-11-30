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
  "../.."
);
const DEFAULT_SOURCE = path.join(
  REPOSITORY_ROOT,
  "shared/lib/observability.ts"
);
const DEFAULT_OUTPUT = path.join(
  REPOSITORY_ROOT,
  "rust/src/contract/generated_observability.rs"
);
const EXPECTED_EXPORTS = new Set([
  "AvailabilityInput",
  "AvailabilityResult",
  "OBSERVABILITY_SCHEMA_VERSION",
  "OperationLagInput",
  "OperationLagOutcome",
  "OperationLagResult",
  "SourceAgeResult",
  "calculateAvailability",
  "calculateOperationLag",
  "calculateSourceAge",
  "percentile",
  "rate",
]);

// identify one closed contract-generation failure
export class ObservabilityContractGenerationError extends Error {
  // retain a stable error class for mutation tests
  constructor(message) {
    super(message);
    this.name = "ObservabilityContractGenerationError";
  }
}

// hash exact canonical or semantic bytes
function sha256(value) {
  return crypto.createHash("sha256").update(value).digest("hex");
}

// compare one actual compiler descriptor with its reviewed shape
function expectDescriptor(actual, expected, label) {
  // reject every omission, addition and order-changing shape mutation
  if (JSON.stringify(actual) !== JSON.stringify(expected)) {
    throw new ObservabilityContractGenerationError(
      `${label}: expected ${JSON.stringify(expected)}; received ${JSON.stringify(actual)}`
    );
  }
}

// resolve the exact compiler module without executing application source
function createCompiler(sourcePath) {
  const options = {
    module: ts.ModuleKind.ESNext,
    moduleResolution: ts.ModuleResolutionKind.Bundler,
    noEmit: true,
    skipLibCheck: true,
    strict: true,
    target: ts.ScriptTarget.ES2022,
  };
  const program = ts.createProgram([sourcePath], options);
  const diagnostics = ts.getPreEmitDiagnostics(program);
  // stop before describing compiler-invalid source
  if (diagnostics.length > 0) {
    throw new ObservabilityContractGenerationError(
      `typescript compiler rejected observability source:\n${diagnostics
        .map((diagnostic) =>
          ts.flattenDiagnosticMessageText(diagnostic.messageText, "\n")
        )
        .join("\n")}`
    );
  }
  const source = program.getSourceFile(sourcePath);
  // require the exact requested compiler root
  if (!source) {
    throw new ObservabilityContractGenerationError(
      "compiler did not load observability source"
    );
  }
  const checker = program.getTypeChecker();
  const moduleSymbol = checker.getSymbolAtLocation(source);
  // reject scripts and inferred text scans
  if (!moduleSymbol) {
    throw new ObservabilityContractGenerationError(
      "observability source is not a compiler module"
    );
  }
  const exports = new Map(
    checker
      .getExportsOfModule(moduleSymbol)
      .map((symbol) => [symbol.getName(), symbol])
  );
  const actualExports = [...exports.keys()].sort();
  const expectedExports = [...EXPECTED_EXPORTS].sort();
  // require explicit classification for every current or future export
  if (JSON.stringify(actualExports) !== JSON.stringify(expectedExports)) {
    const unclassified = actualExports.filter(
      (name) => !EXPECTED_EXPORTS.has(name)
    );
    const missing = expectedExports.filter((name) => !exports.has(name));
    throw new ObservabilityContractGenerationError(
      [
        unclassified.length > 0
          ? `unclassified export ${unclassified.join(", ")}`
          : "",
        missing.length > 0
          ? `required export ${missing.join(", ")} is missing`
          : "",
      ]
        .filter(Boolean)
        .join("; ")
    );
  }
  return { checker, exports, source };
}

// require one local unmerged exported declaration
function requiredDeclaration(exports, source, name, predicate, kind) {
  const symbol = exports.get(name);
  const declarations = symbol?.declarations ?? [];
  // reject re-exports, merges and kind changes
  if (
    declarations.length !== 1 ||
    declarations[0].getSourceFile() !== source ||
    !predicate(declarations[0])
  ) {
    throw new ObservabilityContractGenerationError(
      `${name}: expected one local exported ${kind}`
    );
  }
  return declarations[0];
}

// require one exported type alias
function requiredAlias(exports, source, name) {
  return requiredDeclaration(
    exports,
    source,
    name,
    ts.isTypeAliasDeclaration,
    "type alias"
  );
}

// require one exported interface
function requiredInterface(exports, source, name) {
  return requiredDeclaration(
    exports,
    source,
    name,
    ts.isInterfaceDeclaration,
    "interface"
  );
}

// require one direct exported const declaration
function requiredConst(exports, source, name) {
  const declaration = requiredDeclaration(
    exports,
    source,
    name,
    ts.isVariableDeclaration,
    "constant"
  );
  const list = declaration.parent;
  const statement = list.parent;
  const exported = statement.modifiers?.some(
    (modifier) => modifier.kind === ts.SyntaxKind.ExportKeyword
  );
  // reject let, var and indirect export bindings
  if (!(list.flags & ts.NodeFlags.Const) || !exported) {
    throw new ObservabilityContractGenerationError(
      `${name}: expected one direct exported const`
    );
  }
  return declaration;
}

// describe one property signature without erasing optional or readonly state
function describeProperty(member, label) {
  // admit only named property signatures
  if (
    !ts.isPropertySignature(member) ||
    !member.type ||
    (!ts.isIdentifier(member.name) && !ts.isStringLiteral(member.name))
  ) {
    throw new ObservabilityContractGenerationError(
      `${label}: expected a named typed property`
    );
  }
  return {
    name: member.name.text,
    optional: Boolean(member.questionToken),
    readonly: Boolean(
      member.modifiers?.some(
        (modifier) => modifier.kind === ts.SyntaxKind.ReadonlyKeyword
      )
    ),
    type: describeType(member.type, `${label}.${member.name.text}`),
  };
}

// describe the deliberately closed contract-type grammar
function describeType(node, label) {
  // unwrap parentheses while retaining all semantic type operators
  if (ts.isParenthesizedTypeNode(node)) {
    return describeType(node.type, label);
  }
  // retain primitive types exactly
  if (node.kind === ts.SyntaxKind.NumberKeyword) return { kind: "number" };
  if (node.kind === ts.SyntaxKind.StringKeyword) return { kind: "string" };
  if (node.kind === ts.SyntaxKind.BooleanKeyword) return { kind: "boolean" };
  if (node.kind === ts.SyntaxKind.UndefinedKeyword)
    return { kind: "undefined" };
  // retain null and string literal members
  if (ts.isLiteralTypeNode(node)) {
    // distinguish null from string tokens
    if (node.literal.kind === ts.SyntaxKind.NullKeyword) {
      return { kind: "null" };
    }
    // allow only exact string literals
    if (ts.isStringLiteral(node.literal)) {
      return { kind: "literal", value: node.literal.text };
    }
  }
  // retain source union order so generated reviews see reordered contracts
  if (ts.isUnionTypeNode(node)) {
    return {
      kind: "union",
      types: node.types.map((member, index) =>
        describeType(member, `${label}[${index}]`)
      ),
    };
  }
  // retain exact named references without resolving aliases away
  if (
    ts.isTypeReferenceNode(node) &&
    ts.isIdentifier(node.typeName) &&
    !node.typeArguments
  ) {
    return { kind: "reference", name: node.typeName.text };
  }
  // retain the readonly array distinction used by percentile
  if (
    ts.isTypeOperatorNode(node) &&
    node.operator === ts.SyntaxKind.ReadonlyKeyword &&
    ts.isArrayTypeNode(node.type)
  ) {
    return {
      kind: "readonly-array",
      item: describeType(node.type.elementType, `${label}[]`),
    };
  }
  // retain every inline object member in source order
  if (ts.isTypeLiteralNode(node)) {
    return {
      kind: "object",
      fields: node.members.map((member, index) =>
        describeProperty(member, `${label}[${index}]`)
      ),
    };
  }
  throw new ObservabilityContractGenerationError(
    `${label}: unsupported ${ts.SyntaxKind[node.kind]}`
  );
}

// describe one closed interface declaration
function describeInterface(declaration, label) {
  // interfaces must not gain inheritance, generics or declaration modifiers
  if (
    declaration.typeParameters ||
    declaration.heritageClauses ||
    declaration.modifiers?.some(
      (modifier) => modifier.kind !== ts.SyntaxKind.ExportKeyword
    )
  ) {
    throw new ObservabilityContractGenerationError(
      `${label}: expected a direct non-generic interface`
    );
  }
  return {
    kind: "object",
    fields: declaration.members.map((member, index) =>
      describeProperty(member, `${label}[${index}]`)
    ),
  };
}

// describe one destructured parameter and its defaults
function describeBinding(name, label) {
  // retain direct identifier parameters
  if (ts.isIdentifier(name)) {
    return { kind: "identifier", name: name.text };
  }
  // reject arrays, rest elements and property renames
  if (!ts.isObjectBindingPattern(name)) {
    throw new ObservabilityContractGenerationError(
      `${label}: expected an identifier or object binding`
    );
  }
  return {
    kind: "object-binding",
    fields: name.elements.map((element, index) => {
      // preserve one direct property name and exact numeric default
      if (
        element.dotDotDotToken ||
        element.propertyName ||
        !ts.isIdentifier(element.name)
      ) {
        throw new ObservabilityContractGenerationError(
          `${label}[${index}]: unsupported binding element`
        );
      }
      let defaultValue = null;
      // admit only the canonical zero defaults
      if (element.initializer) {
        if (
          !ts.isNumericLiteral(element.initializer) ||
          element.initializer.text !== "0"
        ) {
          throw new ObservabilityContractGenerationError(
            `${label}.${element.name.text}: expected a zero default`
          );
        }
        defaultValue = 0;
      }
      return { name: element.name.text, default: defaultValue };
    }),
  };
}

// describe one exported arrow-function contract
function describeCallable(declaration, label) {
  // reject inferred or non-arrow callable exports
  if (
    !declaration.initializer ||
    !ts.isArrowFunction(declaration.initializer)
  ) {
    throw new ObservabilityContractGenerationError(
      `${label}: expected one exported arrow function`
    );
  }
  const arrow = declaration.initializer;
  // require an explicit source return annotation
  if (!arrow.type) {
    throw new ObservabilityContractGenerationError(
      `${label}: expected an explicit return type`
    );
  }
  return {
    parameters: arrow.parameters.map((parameter, index) => {
      // reject optional, rest, defaulted whole parameters and inferred types
      if (
        parameter.dotDotDotToken ||
        parameter.questionToken ||
        parameter.initializer ||
        !parameter.type
      ) {
        throw new ObservabilityContractGenerationError(
          `${label}[${index}]: expected one required typed parameter`
        );
      }
      return {
        binding: describeBinding(parameter.name, `${label}[${index}]`),
        type: describeType(parameter.type, `${label}[${index}]`),
      };
    }),
    returnType: describeType(arrow.type, `${label}.return`),
  };
}

const NUMBER = Object.freeze({ kind: "number" });
const STRING = Object.freeze({ kind: "string" });
const BOOLEAN = Object.freeze({ kind: "boolean" });
const NULL = Object.freeze({ kind: "null" });
const UNDEFINED = Object.freeze({ kind: "undefined" });

// construct one reviewed property descriptor
function field(name, type, { optional = false, readonly = false } = {}) {
  return { name, optional, readonly, type };
}

const EXPECTED_TYPES = Object.freeze({
  SourceAgeResult: {
    kind: "union",
    types: [
      {
        kind: "object",
        fields: [
          field("ageMs", NUMBER),
          field("outcome", { kind: "literal", value: "valid" }),
        ],
      },
      {
        kind: "object",
        fields: [
          field("ageMs", NULL),
          field("outcome", {
            kind: "union",
            types: [
              { kind: "literal", value: "future" },
              { kind: "literal", value: "invalid" },
              { kind: "literal", value: "unavailable" },
            ],
          }),
        ],
      },
    ],
  },
  OperationLagOutcome: {
    kind: "union",
    types: [
      "failed",
      "never-run",
      "overdue",
      "running",
      "stale",
      "succeeded",
    ].map((value) => ({ kind: "literal", value })),
  },
  OperationLagInput: {
    kind: "object",
    fields: [
      field("cadenceMs", NUMBER),
      field("endedAt", { kind: "union", types: [STRING, NULL] }),
      field("leaseExpiresAt", { kind: "union", types: [STRING, NULL] }),
      field("startedAt", { kind: "union", types: [STRING, NULL] }),
      field("status", {
        kind: "union",
        types: ["failed", "idle", "running", "succeeded"].map((value) => ({
          kind: "literal",
          value,
        })),
      }),
    ],
  },
  OperationLagResult: {
    kind: "object",
    fields: [
      field("lagMs", { kind: "union", types: [NUMBER, NULL] }),
      field("outcome", { kind: "reference", name: "OperationLagOutcome" }),
      field(
        "reason",
        {
          kind: "union",
          types: ["expired-lease", "invalid-status-time", "missing-lease"].map(
            (value) => ({ kind: "literal", value })
          ),
        },
        { optional: true }
      ),
    ],
  },
  AvailabilityInput: {
    kind: "object",
    fields: [
      field("evidencedMonitorOutageAttempts", NUMBER, { optional: true }),
      field("observedAttempts", NUMBER),
      field("plannedMaintenanceAttempts", NUMBER, { optional: true }),
      field("scheduledAttempts", NUMBER),
      field("successfulAttempts", NUMBER),
    ],
  },
  AvailabilityResult: {
    kind: "object",
    fields: [
      field("availability", { kind: "union", types: [NUMBER, NULL] }),
      field("coverage", { kind: "union", types: [NUMBER, NULL] }),
      field("denominator", NUMBER),
      field("missingAttempts", NUMBER),
      field("reportable", BOOLEAN),
      field("successfulAttempts", NUMBER),
    ],
  },
});

const EXPECTED_CALLABLES = Object.freeze({
  percentile: {
    parameters: [
      {
        binding: { kind: "identifier", name: "values" },
        type: { kind: "readonly-array", item: NUMBER },
      },
      {
        binding: { kind: "identifier", name: "quantile" },
        type: NUMBER,
      },
    ],
    returnType: { kind: "union", types: [NUMBER, NULL] },
  },
  rate: {
    parameters: [
      {
        binding: { kind: "identifier", name: "numerator" },
        type: NUMBER,
      },
      {
        binding: { kind: "identifier", name: "denominator" },
        type: NUMBER,
      },
    ],
    returnType: { kind: "union", types: [NUMBER, NULL] },
  },
  calculateAvailability: {
    parameters: [
      {
        binding: {
          kind: "object-binding",
          fields: [
            { name: "evidencedMonitorOutageAttempts", default: 0 },
            { name: "observedAttempts", default: null },
            { name: "plannedMaintenanceAttempts", default: 0 },
            { name: "scheduledAttempts", default: null },
            { name: "successfulAttempts", default: null },
          ],
        },
        type: { kind: "reference", name: "AvailabilityInput" },
      },
    ],
    returnType: { kind: "reference", name: "AvailabilityResult" },
  },
  calculateSourceAge: {
    parameters: [
      {
        binding: {
          kind: "object-binding",
          fields: [
            { name: "retrievedAt", default: null },
            { name: "sourceTimestamp", default: null },
          ],
        },
        type: {
          kind: "object",
          fields: [
            field("retrievedAt", STRING),
            field("sourceTimestamp", {
              kind: "union",
              types: [STRING, NULL, UNDEFINED],
            }),
          ],
        },
      },
    ],
    returnType: { kind: "reference", name: "SourceAgeResult" },
  },
  calculateOperationLag: {
    parameters: [
      {
        binding: { kind: "identifier", name: "input" },
        type: { kind: "reference", name: "OperationLagInput" },
      },
      {
        binding: { kind: "identifier", name: "now" },
        type: STRING,
      },
    ],
    returnType: { kind: "reference", name: "OperationLagResult" },
  },
});

// read one exact positive as-const schema version
function schemaVersion(checker, declaration) {
  const initializer = declaration.initializer;
  const exactAsConst =
    initializer &&
    ts.isAsExpression(initializer) &&
    ts.isTypeReferenceNode(initializer.type) &&
    ts.isIdentifier(initializer.type.typeName) &&
    initializer.type.typeName.text === "const" &&
    ts.isNumericLiteral(initializer.expression);
  // reject widened or computed schema versions
  if (!exactAsConst) {
    throw new ObservabilityContractGenerationError(
      "OBSERVABILITY_SCHEMA_VERSION: expected one numeric literal as const"
    );
  }
  const value = Number(initializer.expression.text);
  const type = checker.getTypeAtLocation(declaration.name);
  // require the compiler to retain the same positive safe integer literal
  if (
    !Number.isSafeInteger(value) ||
    value <= 0 ||
    !(type.flags & ts.TypeFlags.NumberLiteral) ||
    type.value !== value
  ) {
    throw new ObservabilityContractGenerationError(
      "OBSERVABILITY_SCHEMA_VERSION: expected a positive compiler number literal"
    );
  }
  return value;
}

// return one literal union's exact values
function literalValues(descriptor, label) {
  // require a union of unique string literals
  if (
    descriptor.kind !== "union" ||
    descriptor.types.some((member) => member.kind !== "literal")
  ) {
    throw new ObservabilityContractGenerationError(
      `${label}: expected a string-literal union`
    );
  }
  const values = descriptor.types.map((member) => member.value);
  // reject aliases whose cases would be ambiguous
  if (new Set(values).size !== values.length) {
    throw new ObservabilityContractGenerationError(
      `${label}: duplicate string literal`
    );
  }
  return values;
}

// convert one wire literal into a stable rust variant
function rustVariant(value, label) {
  const words = value.split(/[^A-Za-z0-9]+/u).filter(Boolean);
  // reject literals without a stable identifier
  if (words.length === 0) {
    throw new ObservabilityContractGenerationError(
      `${label}: literal has no rust identifier characters`
    );
  }
  const variant = words
    .map((word) => `${word[0].toUpperCase()}${word.slice(1)}`)
    .join("");
  return /^\d/u.test(variant) ? `Value${variant}` : variant;
}

// render one exact string-literal enum
function renderEnum(name, values) {
  const cases = values.map((value) => ({
    value,
    variant: rustVariant(value, name),
  }));
  // reject distinct wire values that collapse to one rust name
  if (new Set(cases.map(({ variant }) => variant)).size !== cases.length) {
    throw new ObservabilityContractGenerationError(
      `${name}: wire literals collide as rust variants`
    );
  }
  const variants = cases.map(({ variant }) => `    ${variant},`).join("\n");
  const asStrings = cases
    .map(
      ({ value, variant }) =>
        `            Self::${variant} => ${JSON.stringify(value)},`
    )
    .join("\n");
  const parses = cases
    .map(
      ({ value, variant }) =>
        `            ${JSON.stringify(value)} => Some(Self::${variant}),`
    )
    .join("\n");
  return `#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub enum ${name} {
${variants}
}

impl ${name} {
    /// Return the exact canonical TypeScript literal.
    pub const fn as_str(self) -> &'static str {
        match self {
${asStrings}
        }
    }

    /// Parse one exact canonical TypeScript literal.
    pub fn parse(value: &str) -> Option<Self> {
        match value {
${parses}
            _ => None,
        }
    }
}`;
}

// format generated rust through the installed toolchain
function formatRust(source) {
  const result = spawnSync(
    "rustfmt",
    ["--edition", "2024", "--emit", "stdout"],
    { encoding: "utf8", input: source, maxBuffer: 1024 * 1024 }
  );
  // surface formatter launch failures
  if (result.error) {
    throw new ObservabilityContractGenerationError(
      `rustfmt failed: ${result.error.message}`
    );
  }
  // reject invalid generated rust
  if (result.status !== 0) {
    throw new ObservabilityContractGenerationError(
      `rustfmt rejected generated observability contract: ${result.stderr.trim()}`
    );
  }
  return result.stdout;
}

// compile the actual observability contract into dependency-free rust
export function generateObservabilityContractSource({
  sourcePath = DEFAULT_SOURCE,
} = {}) {
  const resolvedSource = path.resolve(sourcePath);
  const raw = fs.readFileSync(resolvedSource);
  const { checker, exports, source } = createCompiler(resolvedSource);
  const version = schemaVersion(
    checker,
    requiredConst(exports, source, "OBSERVABILITY_SCHEMA_VERSION")
  );
  const aliases = {
    SourceAgeResult: describeType(
      requiredAlias(exports, source, "SourceAgeResult").type,
      "SourceAgeResult"
    ),
    OperationLagOutcome: describeType(
      requiredAlias(exports, source, "OperationLagOutcome").type,
      "OperationLagOutcome"
    ),
  };
  const interfaces = Object.fromEntries(
    [
      "OperationLagInput",
      "OperationLagResult",
      "AvailabilityInput",
      "AvailabilityResult",
    ].map((name) => [
      name,
      describeInterface(requiredInterface(exports, source, name), name),
    ])
  );
  const callables = Object.fromEntries(
    Object.keys(EXPECTED_CALLABLES).map((name) => [
      name,
      describeCallable(requiredConst(exports, source, name), name),
    ])
  );
  // validate all seven data exports against the reviewed closed grammar
  for (const [name, descriptor] of Object.entries({
    ...aliases,
    ...interfaces,
  })) {
    expectDescriptor(descriptor, EXPECTED_TYPES[name], name);
  }
  // validate readonly, nullish and named callable contacts exactly
  for (const [name, descriptor] of Object.entries(callables)) {
    expectDescriptor(descriptor, EXPECTED_CALLABLES[name], name);
  }

  const operationOutcomes = literalValues(
    aliases.OperationLagOutcome,
    "OperationLagOutcome"
  );
  const operationStatuses = literalValues(
    interfaces.OperationLagInput.fields.find(({ name }) => name === "status")
      .type,
    "OperationLagInput.status"
  );
  const operationReasons = literalValues(
    interfaces.OperationLagResult.fields.find(({ name }) => name === "reason")
      .type,
    "OperationLagResult.reason"
  );
  const sourceUnavailableOutcomes = literalValues(
    aliases.SourceAgeResult.types[1].fields.find(
      ({ name }) => name === "outcome"
    ).type,
    "SourceAgeResult.outcome"
  );
  const semantic = JSON.stringify({
    version,
    aliases,
    interfaces,
    callables,
  });
  const sections = [
    renderEnum("SourceAgeUnavailableOutcome", sourceUnavailableOutcomes),
    renderEnum("OperationLagOutcome", operationOutcomes),
    renderEnum("OperationLagStatus", operationStatuses),
    renderEnum("OperationLagReason", operationReasons),
  ].join("\n\n");

  return formatRust(`// @generated by rust/tools/generate-observability-contract.mjs; do not edit.

extern crate alloc;
use alloc::string::String;

pub const OBSERVABILITY_SCHEMA_VERSION: u32 = ${version};
pub const OBSERVABILITY_SCHEMA_SHA256: &str = "${sha256(semantic)}";
pub const OBSERVABILITY_SOURCE_SHA256: &str = "${sha256(raw)}";

/// Preserve TypeScript number semantics before source validation.
pub type TsNumber = f64;

${sections}

#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub enum SourceAgeOutcome {
    Valid,
    Future,
    Invalid,
    Unavailable,
}

impl SourceAgeOutcome {
    /// Return the exact canonical TypeScript literal.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Valid => "valid",
            Self::Future => "future",
            Self::Invalid => "invalid",
            Self::Unavailable => "unavailable",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum SourceAgeResult {
    Valid { age_ms: TsNumber },
    Null { outcome: SourceAgeUnavailableOutcome },
}

impl SourceAgeResult {
    /// Return the required ageMs field with null represented by None.
    pub const fn age_ms(self) -> Option<TsNumber> {
        match self {
            Self::Valid { age_ms } => Some(age_ms),
            Self::Null { .. } => None,
        }
    }

    /// Return the exact discriminant shared by both source union branches.
    pub const fn outcome(self) -> SourceAgeOutcome {
        match self {
            Self::Valid { .. } => SourceAgeOutcome::Valid,
            Self::Null { outcome: SourceAgeUnavailableOutcome::Future } => SourceAgeOutcome::Future,
            Self::Null { outcome: SourceAgeUnavailableOutcome::Invalid } => SourceAgeOutcome::Invalid,
            Self::Null { outcome: SourceAgeUnavailableOutcome::Unavailable } => SourceAgeOutcome::Unavailable,
        }
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum SourceTimestamp {
    String(String),
    Null,
    Undefined,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct SourceAgeInput {
    pub retrieved_at: String,
    pub source_timestamp: SourceTimestamp,
}

#[derive(Clone, Debug, PartialEq)]
pub struct OperationLagInput {
    pub cadence_ms: TsNumber,
    pub ended_at: Option<String>,
    pub lease_expires_at: Option<String>,
    pub started_at: Option<String>,
    pub status: OperationLagStatus,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct OperationLagResult {
    pub lag_ms: Option<TsNumber>,
    pub outcome: OperationLagOutcome,
    pub reason: Option<OperationLagReason>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct AvailabilityInput {
    pub evidenced_monitor_outage_attempts: Option<TsNumber>,
    pub observed_attempts: TsNumber,
    pub planned_maintenance_attempts: Option<TsNumber>,
    pub scheduled_attempts: TsNumber,
    pub successful_attempts: TsNumber,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct AvailabilityResult {
    pub availability: Option<TsNumber>,
    pub coverage: Option<TsNumber>,
    pub denominator: TsNumber,
    pub missing_attempts: TsNumber,
    pub reportable: bool,
    pub successful_attempts: TsNumber,
}
`);
}

// generate an exact output or refuse an unrecognized command
function main(args) {
  const mode = args[0] ?? "--check";
  // keep command behavior closed to reviewed modes
  if (args.length > 1 || !["--check", "--stdout", "--write"].includes(mode)) {
    throw new ObservabilityContractGenerationError(
      "usage: generate-observability-contract.mjs [--check|--stdout|--write]"
    );
  }
  const source = generateObservabilityContractSource();
  // present generated content without repository writes
  if (mode === "--stdout") {
    process.stdout.write(source);
    return;
  }
  // compare against the pinned generated copy unless explicitly regenerating
  if (mode === "--check") {
    if (
      !fs.existsSync(DEFAULT_OUTPUT) ||
      fs.readFileSync(DEFAULT_OUTPUT, "utf8") !== source
    ) {
      throw new ObservabilityContractGenerationError(
        "observability contract output is stale; run generate-observability-contract.mjs --write"
      );
    }
  } else {
    const temporary = `${DEFAULT_OUTPUT}.${process.pid}.tmp`;
    fs.writeFileSync(temporary, source, { flag: "wx" });
    fs.renameSync(temporary, DEFAULT_OUTPUT);
  }
  process.stdout.write(
    `Rust observability contract ${mode === "--check" ? "is current" : `wrote ${path.basename(DEFAULT_OUTPUT)}`}\n`
  );
}

const invokedPath = process.argv[1]
  ? pathToFileURL(path.resolve(process.argv[1])).href
  : "";
// execute only when invoked as the command-line generator
if (import.meta.url === invokedPath) {
  try {
    main(process.argv.slice(2));
  } catch (error) {
    process.stderr.write(`generate-observability-contract: ${error.message}\n`);
    process.exitCode = 1;
  }
}
