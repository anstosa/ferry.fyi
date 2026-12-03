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
  "shared/contracts/leaderboards.ts"
);
const DEFAULT_OUTPUT = path.join(
  REPOSITORY_ROOT,
  "rust/src/contract/generated_native_checkin_policy.rs"
);
const DEFAULT_NATIVE_CONTROLLER = path.join(
  REPOSITORY_ROOT,
  "server/controllers/api/leaderboardAutomaticNative.ts"
);
const DEFAULT_RECEIPTS = path.join(
  REPOSITORY_ROOT,
  "server/services/leaderboardAutomaticCandidateReceipts.ts"
);
const DEFAULT_TERMINAL_PROOF = path.join(
  REPOSITORY_ROOT,
  "server/services/leaderboardAutomaticTerminalProof.ts"
);
const DEFAULT_TERMINALS = path.join(
  REPOSITORY_ROOT,
  "shared/data/terminals.json"
);
const MAX_SAFE_INTEGER = 9_007_199_254_740_991n;
const UINT32_MAX = 4_294_967_295n;
const AUTOMATIC_CONTRACT_EXPORTS = [
  "AUTOMATIC_CHECKIN_SCHEMA_VERSION",
  "AUTOMATIC_CHECKIN_CAPABILITY_VERSION",
  "AUTOMATIC_CHECKIN_MAX_BODY_BYTES",
  "AUTOMATIC_CHECKIN_CANDIDATE_RETENTION_MS",
  "AUTOMATIC_CHECKIN_NATIVE_SCOPES",
  "AutomaticCheckinNativeScope",
  "AutomaticEnrollmentPlatform",
  "AutomaticEnrollmentCapabilityV1",
  "AutomaticEnrollmentBootstrapRequestV1",
  "AutomaticNativeEndpointUrlsV1",
  "AutomaticEnrollmentCredentialV1",
  "AutomaticEnrollmentDeviceV1",
  "AutomaticEnrollmentDevicesV1",
  "AutomaticEnrollmentDisableResultV1",
  "AutomaticEnrollmentDisableRequestV1",
  "AutomaticEnrollmentIdentityRequestV1",
  "AutomaticEnrollmentIdentityBindingV1",
  "AutomaticEnrollmentIdentityCheckV1",
  "AutomaticEnrollmentCleanupStageV1",
  "AutomaticEnrollmentCleanupCheckV1",
  "AutomaticEnrollmentCleanupClearV1",
  "AutomaticEnrollmentHealthUpdateV1",
  "AutomaticEnrollmentHealthResultV1",
  "AutomaticEnrollmentRotationRequestV1",
  "AutomaticNativePolicyStatusV1",
  "AutomaticNativeRevokeResultV1",
  "AUTOMATIC_CHECKIN_OUTCOMES",
  "AutomaticCheckinOutcome",
  "AUTOMATIC_CHECKIN_AGGREGATE_OUTCOMES",
  "AutomaticCheckinAggregateOutcome",
  "AUTOMATIC_CHECKIN_PERMISSION_HEALTH",
  "AutomaticCheckinPermissionHealth",
  "AUTOMATIC_CHECKIN_MONITOR_HEALTH",
  "AutomaticCheckinMonitorHealth",
  "AUTOMATIC_CHECKIN_CREDENTIAL_EXPIRY_BUCKETS",
  "AutomaticCheckinCredentialExpiryBucket",
  "AutomaticTerminalCheckinCandidateV1",
  "AutomaticVesselCheckinCandidateV1",
  "AutomaticCheckinCandidateV1",
  "AutomaticCheckinResponseV1",
  "AutomaticEnrollmentStatusV1",
  "AutomaticEnrollmentPermissionResultV1",
  "AutomaticEnrollmentSettingsResultV1",
  "AutomaticTerminalRegionV1",
  "AutomaticNativeConfigV1",
];
const FOREGROUND_CONTRACT_ROOTS = [
  "ForegroundTerminalCheckInRequest",
  "ForegroundTerminalCheckInResult",
  "ForegroundTerminalPresenceResult",
  "LeaderboardCheckInStatus",
  "LeaderboardPreferences",
  "LeaderboardPreferencesUpdate",
  "VesselCheckInRequest",
  "VesselCheckInResult",
];
const GENERATED_CONTRACT_ROOTS = [
  ...FOREGROUND_CONTRACT_ROOTS,
  "AutomaticEnrollmentPlatform",
  "AutomaticEnrollmentCapabilityV1",
  "AutomaticEnrollmentBootstrapRequestV1",
  "AutomaticNativeEndpointUrlsV1",
  "AutomaticEnrollmentCredentialV1",
  "AutomaticEnrollmentDeviceV1",
  "AutomaticEnrollmentDevicesV1",
  "AutomaticEnrollmentDisableResultV1",
  "AutomaticEnrollmentDisableRequestV1",
  "AutomaticEnrollmentIdentityRequestV1",
  "AutomaticEnrollmentIdentityBindingV1",
  "AutomaticEnrollmentIdentityCheckV1",
  "AutomaticEnrollmentCleanupStageV1",
  "AutomaticEnrollmentCleanupCheckV1",
  "AutomaticEnrollmentCleanupClearV1",
  "AutomaticEnrollmentHealthUpdateV1",
  "AutomaticEnrollmentHealthResultV1",
  "AutomaticEnrollmentRotationRequestV1",
  "AutomaticNativePolicyStatusV1",
  "AutomaticNativeRevokeResultV1",
  "AutomaticTerminalCheckinCandidateV1",
  "AutomaticVesselCheckinCandidateV1",
  "AutomaticCheckinCandidateV1",
  "AutomaticCheckinResponseV1",
  "AutomaticEnrollmentStatusV1",
  "AutomaticEnrollmentPermissionResultV1",
  "AutomaticEnrollmentSettingsResultV1",
  "AutomaticTerminalRegionV1",
  "AutomaticNativeConfigV1",
];
const EQUATABLE_GENERATED_STRUCTS = new Set([
  "ForegroundTerminalCheckInResult",
  "ForegroundTerminalPresenceResult",
  "LeaderboardCheckInStatus",
  "LeaderboardPreferences",
  "LeaderboardPreferencesUpdate",
  "VesselCheckInResult",
]);
const REDACTED_DEBUG_FIELDS = new Map([
  ["AutomaticEnrollmentBootstrapRequestV1", ["installationNonce"]],
  ["AutomaticEnrollmentCredentialV1", ["bearerToken"]],
  ["AutomaticEnrollmentHealthUpdateV1", ["installationNonce"]],
  ["AutomaticEnrollmentRotationRequestV1", ["installationNonce"]],
]);

// report one stable generation failure
export class NativeCheckinPolicyGenerationError extends Error {
  constructor(message) {
    super(message);
    this.name = "NativeCheckinPolicyGenerationError";
  }
}

// remove syntax wrappers that preserve runtime values
function unwrapExpression(node) {
  let current = node;
  // unwrap every admitted transparent expression
  while (
    ts.isAsExpression(current) ||
    ts.isSatisfiesExpression(current) ||
    ts.isParenthesizedExpression(current) ||
    ts.isTypeAssertionExpression(current)
  ) {
    current = current.expression;
  }
  return current;
}

// remove syntax wrappers that preserve type identity
function unwrapType(node) {
  let current = node;
  // unwrap every admitted transparent type
  while (ts.isParenthesizedTypeNode(current)) {
    current = current.type;
  }
  return current;
}

// resolve one compiler-checked source module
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
  // reject compiler-invalid canonical input before inspecting declarations
  if (diagnostics.length > 0) {
    throw new NativeCheckinPolicyGenerationError(
      `typescript compiler rejected native check-in policy:\n${diagnostics
        .map((diagnostic) =>
          ts.flattenDiagnosticMessageText(diagnostic.messageText, "\n")
        )
        .join("\n")}`
    );
  }
  const source = program.getSourceFile(sourcePath);
  // require the exact requested compiler root
  if (!source) {
    throw new NativeCheckinPolicyGenerationError(
      "compiler did not load native check-in policy source"
    );
  }
  const checker = program.getTypeChecker();
  const moduleSymbol = checker.getSymbolAtLocation(source);
  // require a module symbol so exports cannot be inferred from text
  if (!moduleSymbol) {
    throw new NativeCheckinPolicyGenerationError(
      "native check-in policy source is not a compiler module"
    );
  }
  const exports = new Map(
    checker
      .getExportsOfModule(moduleSymbol)
      .map((symbol) => [symbol.getName(), symbol])
  );
  return { checker, exports, source };
}

// require one exact local exported declaration kind
function requiredDeclaration(exports, source, name, predicate, kind) {
  const symbol = exports.get(name);
  const declarations = symbol?.declarations ?? [];
  // reject missing, merged, re-exported, or kind-changed declarations
  if (
    declarations.length !== 1 ||
    declarations[0].getSourceFile() !== source ||
    !predicate(declarations[0])
  ) {
    throw new NativeCheckinPolicyGenerationError(
      `${name}: expected one local exported ${kind}`
    );
  }
  return declarations[0];
}

// require one selected exported constant declaration
function requiredValue(exports, source, name) {
  return requiredDeclaration(
    exports,
    source,
    name,
    ts.isVariableDeclaration,
    "constant"
  );
}

// require one selected exported type alias declaration
function requiredAlias(exports, source, name) {
  return requiredDeclaration(
    exports,
    source,
    name,
    ts.isTypeAliasDeclaration,
    "type alias"
  );
}

// evaluate one integer-only constant expression without running source code
function evaluateInteger(node, label) {
  const expression = unwrapExpression(node);
  // accept exact decimal integer literals
  if (ts.isNumericLiteral(expression) && /^\d+$/.test(expression.text)) {
    return BigInt(expression.text);
  }
  // accept explicit unary signs on admitted integer expressions
  if (ts.isPrefixUnaryExpression(expression)) {
    const operand = evaluateInteger(expression.operand, label);
    // preserve the only two numeric unary operators
    if (expression.operator === ts.SyntaxKind.PlusToken) {
      return operand;
    }
    if (expression.operator === ts.SyntaxKind.MinusToken) {
      return -operand;
    }
    throw new NativeCheckinPolicyGenerationError(
      `${label}: unsupported unary integer expression`
    );
  }
  // accept exact arithmetic used by canonical duration declarations
  if (ts.isBinaryExpression(expression)) {
    const left = evaluateInteger(expression.left, label);
    const right = evaluateInteger(expression.right, label);
    switch (expression.operatorToken.kind) {
      case ts.SyntaxKind.PlusToken:
        return left + right;
      case ts.SyntaxKind.MinusToken:
        return left - right;
      case ts.SyntaxKind.AsteriskToken:
        return left * right;
      case ts.SyntaxKind.SlashToken:
        // reject fractional division instead of truncating source behavior
        if (right === 0n || left % right !== 0n) {
          throw new NativeCheckinPolicyGenerationError(
            `${label}: division is zero or nonintegral`
          );
        }
        return left / right;
      default:
        throw new NativeCheckinPolicyGenerationError(
          `${label}: unsupported binary integer expression`
        );
    }
  }
  throw new NativeCheckinPolicyGenerationError(
    `${label}: unsupported integer expression`
  );
}

// read one nonnegative JavaScript-safe integer declaration
function integerConstant(checker, declaration, label) {
  // require compiler-confirmed number semantics before AST evaluation
  const type = checker.getTypeAtLocation(declaration.name);
  if (!(type.flags & (ts.TypeFlags.Number | ts.TypeFlags.NumberLiteral))) {
    throw new NativeCheckinPolicyGenerationError(
      `${label}: expected a compiler number type`
    );
  }
  if (!declaration.initializer) {
    throw new NativeCheckinPolicyGenerationError(
      `${label}: missing initializer`
    );
  }
  const value = evaluateInteger(declaration.initializer, label);
  // keep emitted Rust values within the canonical JavaScript integer domain
  if (value < 0n || value > MAX_SAFE_INTEGER) {
    throw new NativeCheckinPolicyGenerationError(
      `${label}: integer is outside the nonnegative JavaScript-safe range`
    );
  }
  return value;
}

// parse one source file without importing or executing its application module
function parseSource(raw, sourcePath) {
  const source = ts.createSourceFile(
    sourcePath,
    raw.toString("utf8"),
    ts.ScriptTarget.ESNext,
    true,
    ts.ScriptKind.TS
  );
  // reject malformed syntax before inspecting top-level declarations
  if (source.parseDiagnostics.length > 0) {
    throw new NativeCheckinPolicyGenerationError(
      `${sourcePath}: typescript parser rejected native policy source`
    );
  }
  return source;
}

// read one unique top-level const through the TypeScript AST only
function topLevelIntegerConstant(source, name, maximum) {
  const declarations = [];
  // inspect only direct source-file variable statements
  for (const statement of source.statements) {
    if (!ts.isVariableStatement(statement)) {
      continue;
    }
    // retain every same-named top-level declaration so duplicates fail closed
    for (const declaration of statement.declarationList.declarations) {
      if (ts.isIdentifier(declaration.name) && declaration.name.text === name) {
        declarations.push({ declaration, statement });
      }
    }
  }
  // require exactly one direct declaration and the const declaration-list flag
  if (
    declarations.length !== 1 ||
    !(declarations[0].statement.declarationList.flags & ts.NodeFlags.Const)
  ) {
    throw new NativeCheckinPolicyGenerationError(
      `${name}: expected one top-level numeric const declaration`
    );
  }
  const { declaration } = declarations[0];
  // a declaration without an initializer cannot define a generated policy value
  if (!declaration.initializer) {
    throw new NativeCheckinPolicyGenerationError(
      `${name}: missing initializer`
    );
  }
  const value = evaluateInteger(declaration.initializer, name);
  // preserve both the JavaScript-safe source domain and selected Rust width
  if (value < 0n || value > MAX_SAFE_INTEGER || value > maximum) {
    throw new NativeCheckinPolicyGenerationError(
      `${name}: integer is outside the selected Rust range`
    );
  }
  return value;
}

// read one readonly tuple of unique nonempty string literals
function stringTuple(checker, declaration, label) {
  if (!declaration.initializer) {
    throw new NativeCheckinPolicyGenerationError(
      `${label}: missing initializer`
    );
  }
  const expression = unwrapExpression(declaration.initializer);
  // reject computed, spread, or runtime-built policy tables
  if (!ts.isArrayLiteralExpression(expression)) {
    throw new NativeCheckinPolicyGenerationError(
      `${label}: expected one literal readonly tuple`
    );
  }
  const values = expression.elements.map((element) => {
    // require direct source literals rather than evaluated expressions
    if (!ts.isStringLiteral(element) || element.text.length === 0) {
      throw new NativeCheckinPolicyGenerationError(
        `${label}: expected only nonempty string literals`
      );
    }
    return element.text;
  });
  // reject duplicate wire cases before Rust identifier generation
  if (new Set(values).size !== values.length) {
    throw new NativeCheckinPolicyGenerationError(
      `${label}: duplicate string literal`
    );
  }
  const type = checker.getTypeAtLocation(declaration.name);
  // require `as const` tuple semantics instead of a widened string array
  if (!checker.isTupleType(type) || !type.target.readonly) {
    throw new NativeCheckinPolicyGenerationError(
      `${label}: expected compiler readonly tuple type`
    );
  }
  return values;
}

// require an alias to remain the exact indexed type of its canonical tuple
function assertIndexedTupleAlias(
  checker,
  alias,
  tupleName,
  tupleValues,
  label
) {
  const type = unwrapType(alias.type);
  const objectType = ts.isIndexedAccessTypeNode(type)
    ? unwrapType(type.objectType)
    : undefined;
  const queryName =
    objectType &&
    ts.isTypeQueryNode(objectType) &&
    ts.isIdentifier(objectType.exprName)
      ? objectType.exprName.text
      : undefined;
  // reject a copied union that could drift independently from the runtime tuple
  if (
    !ts.isIndexedAccessTypeNode(type) ||
    queryName !== tupleName ||
    type.indexType.kind !== ts.SyntaxKind.NumberKeyword
  ) {
    throw new NativeCheckinPolicyGenerationError(
      `${label}: expected exact (typeof ${tupleName})[number] alias`
    );
  }
  const resolved = checker.getTypeAtLocation(alias.name);
  const members = resolved.isUnion() ? resolved.types : [resolved];
  const resolvedValues = members.map((member) => {
    // every compiler-resolved alias member must remain a string literal
    if (!(member.flags & ts.TypeFlags.StringLiteral)) {
      throw new NativeCheckinPolicyGenerationError(
        `${label}: alias widened beyond literal tuple members`
      );
    }
    return member.value;
  });
  // compare membership independently of compiler union display order
  if (
    resolvedValues.length !== tupleValues.length ||
    resolvedValues.some((value) => !tupleValues.includes(value))
  ) {
    throw new NativeCheckinPolicyGenerationError(
      `${label}: alias members differ from ${tupleName}`
    );
  }
}

// encode one Rust string literal
function rustString(value) {
  return JSON.stringify(value).replace(
    /\\u([0-9a-fA-F]{4})/g,
    (_match, digits) => `\\u{${digits}}`
  );
}

// convert one wire token sequence into a Rust enum variant
function rustVariant(value, label, stripPrefix = "") {
  const stripped =
    stripPrefix && value.startsWith(stripPrefix)
      ? value.slice(stripPrefix.length)
      : value;
  const words = stripped.split(/[^A-Za-z0-9]+/u).filter(Boolean);
  // reject a literal that cannot produce a stable Rust identifier
  if (words.length === 0) {
    throw new NativeCheckinPolicyGenerationError(
      `${label}: literal has no Rust identifier characters`
    );
  }
  const variant = words
    .map((word) => {
      // normalize acronym-like wire tokens before rust casing
      const normalized = /^[A-Z\d]+$/u.test(word) ? word.toLowerCase() : word;
      return `${normalized[0].toUpperCase()}${normalized.slice(1)}`;
    })
    .join("");
  return /^\d/u.test(variant) ? `Value${variant}` : variant;
}

// render one enum, exact wire conversion, and ordered canonical table
function renderEnum({ name, constantName, values, stripPrefix = "" }) {
  const cases = values.map((value) => ({
    value,
    variant: rustVariant(value, name, stripPrefix),
  }));
  // reject distinct wire literals that collapse onto one Rust variant
  if (new Set(cases.map(({ variant }) => variant)).size !== cases.length) {
    throw new NativeCheckinPolicyGenerationError(
      `${name}: wire literals collide as Rust variants`
    );
  }
  const variants = cases.map(({ variant }) => `    ${variant},`).join("\n");
  const strings = cases
    .map(
      ({ value, variant }) =>
        `            Self::${variant} => ${rustString(value)},`
    )
    .join("\n");
  const parsing = cases
    .map(
      ({ value, variant }) =>
        `            ${rustString(value)} => Some(Self::${variant}),`
    )
    .join("\n");
  const ordered = cases
    .map(({ variant }) => `    ${name}::${variant},`)
    .join("\n");
  return `#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub enum ${name} {
${variants}
}

impl ${name} {
    /// return the canonical typescript literal
    pub const fn as_str(self) -> &'static str {
        match self {
${strings}
        }
    }

    /// parse one exact canonical typescript literal
    pub fn parse(value: &str) -> Option<Self> {
        match value {
${parsing}
            _ => None,
        }
    }
}

pub const ${constantName}: [${name}; ${cases.length}] = [
${ordered}
];`;
}

// convert one typescript contract name or field path into a rust type name
function contractTypeName(value) {
  const words = value.split(/[^A-Za-z0-9]+/u).filter(Boolean);
  // reject names that would silently disappear during normalization
  if (words.length === 0) {
    throw new NativeCheckinPolicyGenerationError(
      `${value}: cannot produce a Rust type name`
    );
  }
  return words
    .map((word) => `${word[0].toUpperCase()}${word.slice(1)}`)
    .join("");
}

// convert one canonical camel-case field into a stable rust field name
function contractFieldName(value) {
  const normalized = value
    .replace(/([a-z0-9])([A-Z])/g, "$1_$2")
    .replace(/[^A-Za-z0-9_]/gu, "_")
    .toLowerCase();
  // reject fields that cannot be represented as ordinary rust identifiers
  if (!/^[a-z_][a-z0-9_]*$/u.test(normalized)) {
    throw new NativeCheckinPolicyGenerationError(
      `${value}: cannot produce a Rust field name`
    );
  }
  return normalized;
}

// require the complete reviewed automatic-contract export set
function assertAutomaticContractExportClosure(exports) {
  const actual = [...exports.keys()]
    .filter(
      (name) =>
        name.startsWith("Automatic") || name.startsWith("AUTOMATIC_CHECKIN_")
    )
    .sort();
  const expected = [...AUTOMATIC_CONTRACT_EXPORTS].sort();
  // refuse an omitted, renamed, or newly unreviewed automatic contract export
  if (JSON.stringify(actual) !== JSON.stringify(expected)) {
    throw new NativeCheckinPolicyGenerationError(
      "automatic check-in contract export set changed without generator review"
    );
  }
}

// require every reviewed foreground contract to remain one local export
function assertForegroundContractRoots(exports, source) {
  // verify each named root through compiler-owned export identity
  for (const name of FOREGROUND_CONTRACT_ROOTS) {
    requiredDeclaration(
      exports,
      source,
      name,
      (declaration) =>
        ts.isInterfaceDeclaration(declaration) ||
        ts.isTypeAliasDeclaration(declaration),
      "interface or type alias"
    );
  }
}

// read the aggregate tuple that begins with one exact canonical tuple spread
function aggregateStringTuple(
  checker,
  declaration,
  baseName,
  baseValues,
  label
) {
  if (!declaration.initializer) {
    throw new NativeCheckinPolicyGenerationError(
      `${label}: missing initializer`
    );
  }
  const expression = unwrapExpression(declaration.initializer);
  const [spread, ...literalElements] = ts.isArrayLiteralExpression(expression)
    ? expression.elements
    : [];
  // require the reviewed base spread followed only by direct string literals
  if (
    !ts.isSpreadElement(spread) ||
    !ts.isIdentifier(spread.expression) ||
    spread.expression.text !== baseName ||
    literalElements.length === 0 ||
    !literalElements.every(
      (element) => ts.isStringLiteral(element) && element.text.length > 0
    )
  ) {
    throw new NativeCheckinPolicyGenerationError(
      `${label}: expected ${baseName} spread followed by string literals`
    );
  }
  const values = [
    ...baseValues,
    ...literalElements.map((element) => element.text),
  ];
  // preserve tuple immutability, uniqueness, and compiler-resolved membership
  const type = checker.getTypeAtLocation(declaration.name);
  if (
    !checker.isTupleType(type) ||
    !type.target.readonly ||
    new Set(values).size !== values.length
  ) {
    throw new NativeCheckinPolicyGenerationError(
      `${label}: expected one unique compiler readonly tuple`
    );
  }
  return values;
}

// discover and render the canonical automatic enrollment wire family
function buildAutomaticContractSchema({ checker, exports, source, tuples }) {
  assertAutomaticContractExportClosure(exports);
  assertForegroundContractRoots(exports, source);
  const declarations = new Map();
  const interfaces = new Map();
  const enums = new Map(tuples);
  const visiting = new Set();
  const exactNumbers = new Map([
    ["AUTOMATIC_CHECKIN_SCHEMA_VERSION", "AutomaticCheckinSchemaVersion"],
    [
      "AUTOMATIC_CHECKIN_CAPABILITY_VERSION",
      "AutomaticCheckinCapabilityVersion",
    ],
  ]);

  // retain every local named declaration for compiler-identity resolution
  for (const statement of source.statements) {
    if (
      (ts.isInterfaceDeclaration(statement) ||
        ts.isTypeAliasDeclaration(statement)) &&
      statement.name
    ) {
      if (declarations.has(statement.name.text)) {
        throw new NativeCheckinPolicyGenerationError(
          `${statement.name.text}: duplicate local contract declaration`
        );
      }
      declarations.set(statement.name.text, statement);
    }
  }

  // register one closed literal enum without accepting colliding rust variants
  function registerEnum(name, values, context) {
    const prior = enums.get(name);
    // permit compiler references to the same already-reviewed enum only
    if (prior) {
      if (JSON.stringify(prior) !== JSON.stringify(values)) {
        throw new NativeCheckinPolicyGenerationError(
          `${context}: conflicting enum ${name}`
        );
      }
      return { kind: "reference", name };
    }
    if (values.length === 0 || new Set(values).size !== values.length) {
      throw new NativeCheckinPolicyGenerationError(
        `${context}: enum values must be nonempty and unique`
      );
    }
    const variants = values.map((value) => rustVariant(value, name));
    if (new Set(variants).size !== variants.length) {
      throw new NativeCheckinPolicyGenerationError(
        `${context}: enum values collide as Rust variants`
      );
    }
    enums.set(name, values);
    return { kind: "reference", name };
  }

  // resolve one local reference through compiler declaration identity
  function referencedName(node, context) {
    if (!ts.isIdentifier(node.typeName) || node.typeArguments?.length) {
      throw new NativeCheckinPolicyGenerationError(
        `${context}: generic or qualified type references are unsupported`
      );
    }
    const name = node.typeName.text;
    const symbol = checker.getSymbolAtLocation(node.typeName);
    const target =
      symbol && symbol.flags & ts.SymbolFlags.Alias
        ? checker.getAliasedSymbol(symbol)
        : symbol;
    const [declaration] = target?.declarations ?? [];
    // require one declaration from this exact canonical source
    if (
      target?.declarations?.length !== 1 ||
      declaration?.getSourceFile() !== source ||
      declarations.get(name) !== declaration
    ) {
      throw new NativeCheckinPolicyGenerationError(
        `${context}: ${name} does not resolve to one local contract declaration`
      );
    }
    return name;
  }

  // read one property key without accepting computed or quoted variants
  function propertyName(node, context) {
    if (!ts.isIdentifier(node)) {
      throw new NativeCheckinPolicyGenerationError(
        `${context}: contract fields must use identifier names`
      );
    }
    return node.text;
  }

  // parse one supported contract type without widening its source shape
  function parseType(node, context) {
    const type = unwrapType(node);
    // preserve the three primitive wire domains
    if (type.kind === ts.SyntaxKind.StringKeyword) return { kind: "string" };
    if (type.kind === ts.SyntaxKind.NumberKeyword) return { kind: "number" };
    if (type.kind === ts.SyntaxKind.BooleanKeyword) return { kind: "boolean" };
    // preserve array ownership and element identity
    if (ts.isArrayTypeNode(type)) {
      return {
        item: parseType(type.elementType, `${context}[]`),
        kind: "array",
      };
    }
    // bind exact schema and capability versions to closed marker types
    if (ts.isTypeQueryNode(type) && ts.isIdentifier(type.exprName)) {
      const marker = exactNumbers.get(type.exprName.text);
      const symbol = checker.getSymbolAtLocation(type.exprName);
      const declaration = symbol?.declarations?.[0];
      if (
        !marker ||
        symbol?.declarations?.length !== 1 ||
        declaration?.getSourceFile() !== source ||
        !ts.isVariableDeclaration(declaration)
      ) {
        throw new NativeCheckinPolicyGenerationError(
          `${context}: unsupported typeof contract marker`
        );
      }
      return { kind: "reference", name: marker };
    }
    // retain exact true-only response fields as a closed marker
    if (
      ts.isLiteralTypeNode(type) &&
      type.literal.kind === ts.SyntaxKind.TrueKeyword
    ) {
      return { kind: "reference", name: "CanonicalTrue" };
    }
    // create a closed enum for direct string literal unions and singleton tags
    if (ts.isLiteralTypeNode(type) && ts.isStringLiteral(type.literal)) {
      return registerEnum(
        contractTypeName(context),
        [type.literal.text],
        context
      );
    }
    if (ts.isUnionTypeNode(type)) {
      const nonNull = type.types.filter(
        (member) =>
          !(
            ts.isLiteralTypeNode(member) &&
            member.literal.kind === ts.SyntaxKind.NullKeyword
          )
      );
      // keep required null separate from optional property absence
      if (nonNull.length === 1 && nonNull.length !== type.types.length) {
        return { inner: parseType(nonNull[0], context), kind: "nullable" };
      }
      const literals = type.types.filter(
        (member) =>
          ts.isLiteralTypeNode(member) && ts.isStringLiteral(member.literal)
      );
      if (literals.length === type.types.length) {
        return registerEnum(
          contractTypeName(context),
          literals.map((member) => member.literal.text),
          context
        );
      }
      throw new NativeCheckinPolicyGenerationError(
        `${context}: unsupported union ${type.getText()}`
      );
    }
    // resolve a health indexed access to its exact canonical property type
    if (ts.isIndexedAccessTypeNode(type)) {
      const objectName =
        ts.isTypeReferenceNode(type.objectType) &&
        referencedName(type.objectType, context);
      const key =
        ts.isLiteralTypeNode(type.indexType) &&
        ts.isStringLiteral(type.indexType.literal) &&
        type.indexType.literal.text;
      const object = objectName && declarations.get(objectName);
      const member =
        object &&
        ts.isInterfaceDeclaration(object) &&
        object.members.find(
          (candidate) =>
            ts.isPropertySignature(candidate) &&
            ts.isIdentifier(candidate.name) &&
            candidate.name.text === key
        );
      if (
        objectName !== "AutomaticEnrollmentDeviceV1" ||
        key !== "health" ||
        !member ||
        !ts.isPropertySignature(member) ||
        !member.type
      ) {
        throw new NativeCheckinPolicyGenerationError(
          `${context}: unsupported indexed contract type`
        );
      }
      return parseType(member.type, `${objectName}.${key}`);
    }
    // resolve every reference through an explicitly admitted local declaration
    if (ts.isTypeReferenceNode(type)) {
      const name = referencedName(type, context);
      ensureDeclaration(name, context);
      return { kind: "reference", name };
    }
    // give inline objects stable names derived from their owning field
    if (ts.isTypeLiteralNode(type)) {
      const name = contractTypeName(context);
      ensureInterface(name, type, context);
      return { kind: "reference", name };
    }
    throw new NativeCheckinPolicyGenerationError(
      `${context}: unsupported contract type ${type.getText()}`
    );
  }

  // read one interface or inline type literal without dropping members
  function interfaceFields(declaration, name) {
    if (
      declaration.typeParameters?.length ||
      declaration.heritageClauses?.length
    ) {
      throw new NativeCheckinPolicyGenerationError(
        `${name}: interface inheritance and generics are unsupported`
      );
    }
    const fields = [];
    const sourceNames = new Set();
    const rustNames = new Set();
    // preserve every property exactly once and reject methods or modifiers
    for (const member of declaration.members) {
      if (
        !ts.isPropertySignature(member) ||
        !member.type ||
        member.modifiers?.length ||
        member.initializer
      ) {
        throw new NativeCheckinPolicyGenerationError(
          `${name}: expected only typed property signatures`
        );
      }
      const fieldName = propertyName(member.name, name);
      const rustName = contractFieldName(fieldName);
      if (sourceNames.has(fieldName) || rustNames.has(rustName)) {
        throw new NativeCheckinPolicyGenerationError(
          `${name}: duplicate or colliding field ${fieldName}`
        );
      }
      sourceNames.add(fieldName);
      rustNames.add(rustName);
      fields.push({
        name: fieldName,
        optional: member.questionToken !== undefined,
        type: parseType(member.type, `${name}.${fieldName}`),
      });
    }
    return fields;
  }

  // register one named or inline struct exactly once
  function ensureInterface(name, declaration, context) {
    const prior = interfaces.get(name);
    // allow repeated references to the same completed canonical shape
    if (prior) return;
    if (visiting.has(name) || enums.has(name)) {
      throw new NativeCheckinPolicyGenerationError(
        `${context}: recursive or colliding contract ${name}`
      );
    }
    visiting.add(name);
    interfaces.set(name, { fields: interfaceFields(declaration, name) });
    visiting.delete(name);
  }

  // flatten the reviewed candidate base intersection without hiding its tag
  function ensureCandidateAlias(name, declaration) {
    const [base, extension] = ts.isIntersectionTypeNode(declaration.type)
      ? declaration.type.types
      : [];
    if (
      declaration.type.types?.length !== 2 ||
      !base ||
      !ts.isTypeReferenceNode(base) ||
      referencedName(base, name) !== "AutomaticCheckinCandidateBaseV1" ||
      !extension ||
      !ts.isTypeLiteralNode(extension)
    ) {
      throw new NativeCheckinPolicyGenerationError(
        `${name}: expected canonical candidate base intersection`
      );
    }
    const baseDeclaration = declarations.get("AutomaticCheckinCandidateBaseV1");
    if (!baseDeclaration || !ts.isInterfaceDeclaration(baseDeclaration)) {
      throw new NativeCheckinPolicyGenerationError(
        `${name}: missing canonical candidate base`
      );
    }
    const fields = [
      ...interfaceFields(baseDeclaration, "AutomaticCheckinCandidateBaseV1"),
      ...interfaceFields(extension, name),
    ];
    const expectedKind =
      name === "AutomaticTerminalCheckinCandidateV1" ? "terminal" : "vessel";
    const kindMember = extension.members.find(
      (member) =>
        ts.isPropertySignature(member) &&
        ts.isIdentifier(member.name) &&
        member.name.text === "kind"
    );
    // keep the external candidate tag aligned with the sealed union variant
    if (
      !kindMember ||
      !ts.isPropertySignature(kindMember) ||
      !kindMember.type ||
      !ts.isLiteralTypeNode(kindMember.type) ||
      !ts.isStringLiteral(kindMember.type.literal) ||
      kindMember.type.literal.text !== expectedKind
    ) {
      throw new NativeCheckinPolicyGenerationError(
        `${name}: expected exact ${expectedKind} candidate tag`
      );
    }
    if (new Set(fields.map((field) => field.name)).size !== fields.length) {
      throw new NativeCheckinPolicyGenerationError(
        `${name}: candidate intersection fields overlap`
      );
    }
    interfaces.set(name, { fields });
  }

  // flatten the exact partial preference intersection into optional wire fields
  function ensurePreferencesUpdateAlias(name, declaration) {
    const [partial, extension] = ts.isIntersectionTypeNode(declaration.type)
      ? declaration.type.types
      : [];
    const partialSymbol =
      partial &&
      ts.isTypeReferenceNode(partial) &&
      ts.isIdentifier(partial.typeName) &&
      checker.getSymbolAtLocation(partial.typeName);
    const [partialDeclaration] = partialSymbol?.declarations ?? [];
    const [preferenceReference] = partial?.typeArguments ?? [];
    // reject any replacement for the built-in partial intersection
    if (
      declaration.type.types?.length !== 2 ||
      !partial ||
      !ts.isTypeReferenceNode(partial) ||
      !ts.isIdentifier(partial.typeName) ||
      partial.typeName.text !== "Partial" ||
      partialSymbol?.declarations?.length !== 1 ||
      !partialDeclaration ||
      !ts.isTypeAliasDeclaration(partialDeclaration) ||
      !partialDeclaration.getSourceFile().isDeclarationFile ||
      !preferenceReference ||
      !ts.isTypeReferenceNode(preferenceReference) ||
      referencedName(preferenceReference, name) !== "LeaderboardPreferences" ||
      !extension ||
      !ts.isTypeLiteralNode(extension)
    ) {
      throw new NativeCheckinPolicyGenerationError(
        `${name}: expected built-in Partial<LeaderboardPreferences> intersection`
      );
    }
    const preferences = declarations.get("LeaderboardPreferences");
    // require the exact interface that supplies the partial field order
    if (!preferences || !ts.isInterfaceDeclaration(preferences)) {
      throw new NativeCheckinPolicyGenerationError(
        `${name}: missing canonical LeaderboardPreferences interface`
      );
    }
    const fields = [
      ...interfaceFields(preferences, "LeaderboardPreferences").map(
        (field) => ({ ...field, optional: true })
      ),
      ...interfaceFields(extension, name),
    ];
    // retain optionality and prevent overlapping extension properties
    if (
      fields.some((field) => !field.optional) ||
      new Set(fields.map((field) => field.name)).size !== fields.length
    ) {
      throw new NativeCheckinPolicyGenerationError(
        `${name}: expected distinct optional update fields`
      );
    }
    interfaces.set(name, { fields });
  }

  // resolve one explicitly reviewed root and every reachable local declaration
  function ensureDeclaration(name, context) {
    if (interfaces.has(name) || enums.has(name)) return;
    if (visiting.has(name)) {
      throw new NativeCheckinPolicyGenerationError(
        `${context}: recursive contract ${name}`
      );
    }
    const declaration = declarations.get(name);
    if (!declaration) {
      throw new NativeCheckinPolicyGenerationError(
        `${context}: missing local contract ${name}`
      );
    }
    visiting.add(name);
    // project ordinary interfaces directly
    if (ts.isInterfaceDeclaration(declaration)) {
      interfaces.set(name, { fields: interfaceFields(declaration, name) });
      visiting.delete(name);
      return;
    }
    if (
      !ts.isTypeAliasDeclaration(declaration) ||
      declaration.typeParameters?.length
    ) {
      throw new NativeCheckinPolicyGenerationError(
        `${name}: expected one nongeneric interface or alias`
      );
    }
    // project the two candidate intersections as complete structs
    if (
      name === "AutomaticTerminalCheckinCandidateV1" ||
      name === "AutomaticVesselCheckinCandidateV1"
    ) {
      visiting.delete(name);
      ensureCandidateAlias(name, declaration);
      return;
    }
    // project the reviewed preference partial without widening its intersection
    if (name === "LeaderboardPreferencesUpdate") {
      visiting.delete(name);
      ensurePreferencesUpdateAlias(name, declaration);
      return;
    }
    // seal the candidate union around its two exact canonical aliases
    if (name === "AutomaticCheckinCandidateV1") {
      const members = ts.isUnionTypeNode(declaration.type)
        ? declaration.type.types
        : [];
      const memberNames = members.map((member) =>
        ts.isTypeReferenceNode(member)
          ? referencedName(member, name)
          : undefined
      );
      if (
        JSON.stringify(memberNames) !==
        JSON.stringify([
          "AutomaticTerminalCheckinCandidateV1",
          "AutomaticVesselCheckinCandidateV1",
        ])
      ) {
        throw new NativeCheckinPolicyGenerationError(
          `${name}: expected exact terminal and vessel candidate union`
        );
      }
      memberNames.forEach((member) => ensureDeclaration(member, name));
      interfaces.set(name, { taggedCandidates: memberNames });
      visiting.delete(name);
      return;
    }
    const descriptor = parseType(declaration.type, name);
    if (descriptor.kind !== "reference" || descriptor.name !== name) {
      throw new NativeCheckinPolicyGenerationError(
        `${name}: alias must remain one closed literal enum`
      );
    }
    visiting.delete(name);
  }

  GENERATED_CONTRACT_ROOTS.forEach((name) => ensureDeclaration(name, name));
  return { enums, interfaces };
}

// render one projected contract type
function renderContractType(descriptor) {
  switch (descriptor.kind) {
    case "array":
      return `Vec<${renderContractType(descriptor.item)}>`;
    case "boolean":
      return "bool";
    case "nullable":
      return `NullableValue<${renderContractType(descriptor.inner)}>`;
    case "number":
      return "NativeContractNumber";
    case "reference":
      return descriptor.name;
    case "string":
      return "String";
    default:
      throw new NativeCheckinPolicyGenerationError(
        `unsupported rendered contract type ${descriptor.kind}`
      );
  }
}

// render all newly generated automatic wire types
function renderAutomaticContractSchema(
  schema,
  schemaVersion,
  capabilityVersion
) {
  const canonicalTupleNames = new Map([
    [
      "AutomaticCheckinAggregateOutcome",
      "AUTOMATIC_CHECKIN_AGGREGATE_OUTCOMES",
    ],
    ["AutomaticCheckinPermissionHealth", "AUTOMATIC_CHECKIN_PERMISSION_HEALTH"],
    ["AutomaticCheckinMonitorHealth", "AUTOMATIC_CHECKIN_MONITOR_HEALTH"],
  ]);
  const enumSource = [...schema.enums.entries()]
    .filter(
      ([name]) =>
        ![
          "AutomaticCheckinNativeScope",
          "AutomaticCheckinOutcome",
          "AutomaticCheckinCredentialExpiryBucket",
        ].includes(name)
    )
    .sort(([left], [right]) => left.localeCompare(right))
    .map(([name, values]) => {
      const fallback = `${contractFieldName(name).toUpperCase()}_VALUES`;
      return renderEnum({
        name,
        constantName: canonicalTupleNames.get(name) ?? fallback,
        values,
      });
    })
    .join("\n\n");
  const interfaceSource = [...schema.interfaces.entries()]
    .sort(([left], [right]) => left.localeCompare(right))
    .map(([name, definition]) => {
      // retain the candidate discriminant as a sealed enum
      if (definition.taggedCandidates) {
        return `#[derive(Clone, Debug, PartialEq)]
pub enum ${name} {
    Terminal(AutomaticTerminalCheckinCandidateV1),
    Vessel(AutomaticVesselCheckinCandidateV1),
}`;
      }
      const fields = definition.fields
        .map((field) => {
          const base = renderContractType(field.type);
          const rendered = field.optional ? `OptionalProperty<${base}>` : base;
          return `    pub ${contractFieldName(field.name)}: ${rendered},`;
        })
        .join("\n");
      const redacted = new Set(REDACTED_DEBUG_FIELDS.get(name) ?? []);
      const derives = redacted.size
        ? "Clone, PartialEq"
        : `Clone, Debug, ${EQUATABLE_GENERATED_STRUCTS.has(name) ? "Eq, " : ""}PartialEq`;
      const debugFields = definition.fields
        .map((field) => {
          const rustName = contractFieldName(field.name);
          const value = redacted.has(field.name)
            ? '&"<redacted>"'
            : `&self.${rustName}`;
          return `            .field(${rustString(rustName)}, ${value})`;
        })
        .join("\n");
      const debugImpl = redacted.size
        ? `

impl core::fmt::Debug for ${name} {
    /// redact canonical credentials while retaining non-sensitive wire diagnostics
    fn fmt(&self, formatter: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        formatter
            .debug_struct(${rustString(name)})
${debugFields}
            .finish()
    }
}`
        : "";
      return `#[derive(${derives})]
pub struct ${name} {
${fields}
}${debugImpl}`;
    })
    .join("\n\n");
  return `pub type NativeContractNumber = f64;

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum OptionalProperty<T> {
    Missing,
    Value(T),
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum NullableValue<T> {
    Null,
    Value(T),
}

#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub struct CanonicalTrue;

impl CanonicalTrue {
    /// return the exact canonical typescript boolean literal
    pub const VALUE: bool = true;
}

#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub struct AutomaticCheckinSchemaVersion;

impl AutomaticCheckinSchemaVersion {
    /// return the exact canonical typescript numeric literal
    pub const VALUE: u32 = ${schemaVersion};
}

#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub struct AutomaticCheckinCapabilityVersion;

impl AutomaticCheckinCapabilityVersion {
    /// return the exact canonical typescript numeric literal
    pub const VALUE: u32 = ${capabilityVersion};
}

${enumSource}

${interfaceSource}`;
}

// group decimal digits for readable stable Rust constants
function rustInteger(value) {
  return value.toString().replace(/\B(?=(\d{3})+(?!\d))/g, "_");
}

// normalize generated Rust through the installed pinned formatter
function formatRust(source) {
  const result = spawnSync(
    process.env.RUSTFMT ?? "rustfmt",
    ["--edition", "2024", "--emit", "stdout"],
    { encoding: "utf8", input: source, maxBuffer: 1024 * 1024 }
  );
  // reject formatter execution failure
  if (result.error) {
    throw new NativeCheckinPolicyGenerationError(
      `rustfmt failed: ${result.error.message}`
    );
  }
  // reject invalid generated Rust
  if (result.status !== 0) {
    throw new NativeCheckinPolicyGenerationError(
      `rustfmt rejected native check-in policy: ${result.stderr.trim()}`
    );
  }
  return result.stdout;
}

// project exactly the canonical runtime terminal object keys
function readTerminalIds(raw) {
  const parsed = JSON.parse(raw.toString("utf8"));
  // reject arrays, null and non-object terminal manifests
  if (!parsed || typeof parsed !== "object" || Array.isArray(parsed)) {
    throw new NativeCheckinPolicyGenerationError(
      "expected a canonical terminal object"
    );
  }
  const ids = Object.keys(parsed);
  // validate the existing positive uint32 terminal identifier domain
  if (
    ids.length === 0 ||
    ids.some((key) => !/^[1-9]\d*$/u.test(key) || Number(key) > 0xffff_ffff)
  ) {
    throw new NativeCheckinPolicyGenerationError(
      "invalid canonical terminal identifier"
    );
  }
  return ids;
}

// generate the dependency-free native check-in policy projection
export function generateNativeCheckinPolicySource({
  leaderboardsPath = DEFAULT_SOURCE,
  nativeControllerPath = DEFAULT_NATIVE_CONTROLLER,
  receiptsPath = DEFAULT_RECEIPTS,
  terminalProofPath = DEFAULT_TERMINAL_PROOF,
  terminalsPath = DEFAULT_TERMINALS,
} = {}) {
  const resolved = path.resolve(leaderboardsPath);
  const raw = fs.readFileSync(resolved);
  const nativeControllerRaw = fs.readFileSync(
    path.resolve(nativeControllerPath)
  );
  const receiptsRaw = fs.readFileSync(path.resolve(receiptsPath));
  const terminalProofRaw = fs.readFileSync(path.resolve(terminalProofPath));
  const terminalRaw = fs.readFileSync(path.resolve(terminalsPath));
  const terminalIds = readTerminalIds(terminalRaw);
  const nativeControllerSource = parseSource(
    nativeControllerRaw,
    path.resolve(nativeControllerPath)
  );
  const receiptsSource = parseSource(receiptsRaw, path.resolve(receiptsPath));
  const terminalProofSource = parseSource(
    terminalProofRaw,
    path.resolve(terminalProofPath)
  );
  const fleetContextMaxAgeMs = topLevelIntegerConstant(
    nativeControllerSource,
    "AUTOMATIC_NATIVE_FLEET_CONTEXT_MAX_AGE_MS",
    MAX_SAFE_INTEGER
  );
  const maximumPendingCandidates = topLevelIntegerConstant(
    nativeControllerSource,
    "AUTOMATIC_NATIVE_MAX_PENDING_CANDIDATES",
    UINT32_MAX
  );
  const receiptFutureToleranceMs = topLevelIntegerConstant(
    receiptsSource,
    "AUTOMATIC_RECEIPT_FUTURE_TOLERANCE_MS",
    MAX_SAFE_INTEGER
  );
  const receiptProvisionalTransportMs = topLevelIntegerConstant(
    receiptsSource,
    "AUTOMATIC_RECEIPT_PROVISIONAL_TRANSPORT_MS",
    MAX_SAFE_INTEGER
  );
  const receiptProvisionalClockMs = topLevelIntegerConstant(
    receiptsSource,
    "AUTOMATIC_RECEIPT_PROVISIONAL_CLOCK_MS",
    MAX_SAFE_INTEGER
  );
  const terminalMaxLocationAccuracyMillimeters = topLevelIntegerConstant(
    terminalProofSource,
    "AUTOMATIC_TERMINAL_MAX_LOCATION_ACCURACY_MILLIMETERS",
    UINT32_MAX
  );
  const { checker, exports, source } = createCompiler(resolved);
  const schemaVersion = integerConstant(
    checker,
    requiredValue(exports, source, "AUTOMATIC_CHECKIN_SCHEMA_VERSION"),
    "AUTOMATIC_CHECKIN_SCHEMA_VERSION"
  );
  const capabilityVersion = integerConstant(
    checker,
    requiredValue(exports, source, "AUTOMATIC_CHECKIN_CAPABILITY_VERSION"),
    "AUTOMATIC_CHECKIN_CAPABILITY_VERSION"
  );
  const maximumBodyBytes = integerConstant(
    checker,
    requiredValue(exports, source, "AUTOMATIC_CHECKIN_MAX_BODY_BYTES"),
    "AUTOMATIC_CHECKIN_MAX_BODY_BYTES"
  );
  const candidateRetentionMs = integerConstant(
    checker,
    requiredValue(exports, source, "AUTOMATIC_CHECKIN_CANDIDATE_RETENTION_MS"),
    "AUTOMATIC_CHECKIN_CANDIDATE_RETENTION_MS"
  );
  const scopes = stringTuple(
    checker,
    requiredValue(exports, source, "AUTOMATIC_CHECKIN_NATIVE_SCOPES"),
    "AUTOMATIC_CHECKIN_NATIVE_SCOPES"
  );
  const outcomes = stringTuple(
    checker,
    requiredValue(exports, source, "AUTOMATIC_CHECKIN_OUTCOMES"),
    "AUTOMATIC_CHECKIN_OUTCOMES"
  );
  const expiryBuckets = stringTuple(
    checker,
    requiredValue(
      exports,
      source,
      "AUTOMATIC_CHECKIN_CREDENTIAL_EXPIRY_BUCKETS"
    ),
    "AUTOMATIC_CHECKIN_CREDENTIAL_EXPIRY_BUCKETS"
  );
  const aggregateOutcomes = aggregateStringTuple(
    checker,
    requiredValue(exports, source, "AUTOMATIC_CHECKIN_AGGREGATE_OUTCOMES"),
    "AUTOMATIC_CHECKIN_OUTCOMES",
    outcomes,
    "AUTOMATIC_CHECKIN_AGGREGATE_OUTCOMES"
  );
  const permissionHealth = stringTuple(
    checker,
    requiredValue(exports, source, "AUTOMATIC_CHECKIN_PERMISSION_HEALTH"),
    "AUTOMATIC_CHECKIN_PERMISSION_HEALTH"
  );
  const monitorHealth = stringTuple(
    checker,
    requiredValue(exports, source, "AUTOMATIC_CHECKIN_MONITOR_HEALTH"),
    "AUTOMATIC_CHECKIN_MONITOR_HEALTH"
  );
  assertIndexedTupleAlias(
    checker,
    requiredAlias(exports, source, "AutomaticCheckinNativeScope"),
    "AUTOMATIC_CHECKIN_NATIVE_SCOPES",
    scopes,
    "AutomaticCheckinNativeScope"
  );
  assertIndexedTupleAlias(
    checker,
    requiredAlias(exports, source, "AutomaticCheckinOutcome"),
    "AUTOMATIC_CHECKIN_OUTCOMES",
    outcomes,
    "AutomaticCheckinOutcome"
  );
  assertIndexedTupleAlias(
    checker,
    requiredAlias(exports, source, "AutomaticCheckinCredentialExpiryBucket"),
    "AUTOMATIC_CHECKIN_CREDENTIAL_EXPIRY_BUCKETS",
    expiryBuckets,
    "AutomaticCheckinCredentialExpiryBucket"
  );
  assertIndexedTupleAlias(
    checker,
    requiredAlias(exports, source, "AutomaticCheckinAggregateOutcome"),
    "AUTOMATIC_CHECKIN_AGGREGATE_OUTCOMES",
    aggregateOutcomes,
    "AutomaticCheckinAggregateOutcome"
  );
  assertIndexedTupleAlias(
    checker,
    requiredAlias(exports, source, "AutomaticCheckinPermissionHealth"),
    "AUTOMATIC_CHECKIN_PERMISSION_HEALTH",
    permissionHealth,
    "AutomaticCheckinPermissionHealth"
  );
  assertIndexedTupleAlias(
    checker,
    requiredAlias(exports, source, "AutomaticCheckinMonitorHealth"),
    "AUTOMATIC_CHECKIN_MONITOR_HEALTH",
    monitorHealth,
    "AutomaticCheckinMonitorHealth"
  );
  const contractSchema = buildAutomaticContractSchema({
    checker,
    exports,
    source,
    tuples: [
      ["AutomaticCheckinNativeScope", scopes],
      ["AutomaticCheckinOutcome", outcomes],
      ["AutomaticCheckinAggregateOutcome", aggregateOutcomes],
      ["AutomaticCheckinPermissionHealth", permissionHealth],
      ["AutomaticCheckinMonitorHealth", monitorHealth],
      ["AutomaticCheckinCredentialExpiryBucket", expiryBuckets],
    ],
  });
  const sourceSha256 = crypto.createHash("sha256").update(raw).digest("hex");
  const nativeControllerSha256 = crypto
    .createHash("sha256")
    .update(nativeControllerRaw)
    .digest("hex");
  const receiptsSha256 = crypto
    .createHash("sha256")
    .update(receiptsRaw)
    .digest("hex");
  const terminalProofSha256 = crypto
    .createHash("sha256")
    .update(terminalProofRaw)
    .digest("hex");
  const terminalsSha256 = crypto
    .createHash("sha256")
    .update(terminalRaw)
    .digest("hex");
  const scopeSource = renderEnum({
    name: "AutomaticCheckinNativeScope",
    constantName: "AUTOMATIC_CHECKIN_NATIVE_SCOPES",
    values: scopes,
    stripPrefix: "automatic-checkins:",
  });
  const outcomeSource = renderEnum({
    name: "AutomaticCheckinOutcome",
    constantName: "AUTOMATIC_CHECKIN_OUTCOMES",
    values: outcomes,
  });
  const expirySource = renderEnum({
    name: "AutomaticCheckinCredentialExpiryBucket",
    constantName: "AUTOMATIC_CHECKIN_CREDENTIAL_EXPIRY_BUCKETS",
    values: expiryBuckets,
  });
  const contractSource = renderAutomaticContractSchema(
    contractSchema,
    schemaVersion,
    capabilityVersion
  );
  return formatRust(`// @generated by rust/tools/generate-native-checkin-policy.mjs; do not edit.
//! Canonical dependency-free native and foreground check-in declarations.

pub const NATIVE_CHECKIN_POLICY_SOURCE_SHA256: &str = ${rustString(sourceSha256)};
pub const NATIVE_CHECKIN_CONTROLLER_SOURCE_SHA256: &str = ${rustString(nativeControllerSha256)};
pub const NATIVE_CHECKIN_RECEIPTS_SOURCE_SHA256: &str = ${rustString(receiptsSha256)};
pub const NATIVE_CHECKIN_TERMINAL_PROOF_SOURCE_SHA256: &str = ${rustString(terminalProofSha256)};
pub const NATIVE_CHECKIN_TERMINALS_SOURCE_SHA256: &str = ${rustString(terminalsSha256)};
pub const AUTOMATIC_CHECKIN_SCHEMA_VERSION: u32 = ${rustInteger(schemaVersion)};
pub const AUTOMATIC_CHECKIN_CAPABILITY_VERSION: u32 = ${rustInteger(capabilityVersion)};
pub const AUTOMATIC_CHECKIN_MAX_BODY_BYTES: usize = ${rustInteger(maximumBodyBytes)};
pub const AUTOMATIC_CHECKIN_CANDIDATE_RETENTION_MS: u64 = ${rustInteger(candidateRetentionMs)};
pub const AUTOMATIC_NATIVE_FLEET_CONTEXT_MAX_AGE_MS: u64 = ${rustInteger(fleetContextMaxAgeMs)};
pub const AUTOMATIC_NATIVE_MAX_PENDING_CANDIDATES: u32 = ${rustInteger(maximumPendingCandidates)};
pub const AUTOMATIC_RECEIPT_FUTURE_TOLERANCE_MS: u64 = ${rustInteger(receiptFutureToleranceMs)};
pub const AUTOMATIC_RECEIPT_PROVISIONAL_TRANSPORT_MS: u64 = ${rustInteger(receiptProvisionalTransportMs)};
pub const AUTOMATIC_RECEIPT_PROVISIONAL_CLOCK_MS: u64 = ${rustInteger(receiptProvisionalClockMs)};
pub const AUTOMATIC_TERMINAL_MAX_LOCATION_ACCURACY_MILLIMETERS: u32 = ${rustInteger(terminalMaxLocationAccuracyMillimeters)};
pub const AUTOMATIC_CHECKIN_TERMINAL_IDS: [&str; ${terminalIds.length}] = [${terminalIds.map(rustString).join(", ")}];

${scopeSource}

${outcomeSource}

${expirySource}

${contractSource}
`);
}

// execute one explicit generation mode
function main(args) {
  const mode = args[0] ?? "--check";
  // reject ambiguous or mutating command shapes
  if (args.length > 1 || !["--check", "--stdout", "--write"].includes(mode)) {
    throw new NativeCheckinPolicyGenerationError(
      "usage: generate-native-checkin-policy.mjs [--check|--stdout|--write]"
    );
  }
  const generated = generateNativeCheckinPolicySource();
  // print without creating generated repository state
  if (mode === "--stdout") {
    process.stdout.write(generated);
    return;
  }
  // compare exact bytes unless explicit regeneration was requested
  if (mode === "--check") {
    if (
      !fs.existsSync(DEFAULT_OUTPUT) ||
      fs.readFileSync(DEFAULT_OUTPUT, "utf8") !== generated
    ) {
      throw new NativeCheckinPolicyGenerationError(
        "native check-in policy output is stale; run generate-native-checkin-policy.mjs --write"
      );
    }
  } else {
    const temporary = `${DEFAULT_OUTPUT}.${process.pid}.tmp`;
    fs.writeFileSync(temporary, generated, { flag: "wx" });
    fs.renameSync(temporary, DEFAULT_OUTPUT);
  }
  process.stdout.write(
    `Rust native check-in policy ${mode === "--check" ? "is current" : "was written"}\n`
  );
}

// run the CLI only for a direct invocation
if (
  process.argv[1] &&
  import.meta.url === pathToFileURL(path.resolve(process.argv[1])).href
) {
  try {
    main(process.argv.slice(2));
  } catch (error) {
    process.stderr.write(`generate-native-checkin-policy: ${error.message}\n`);
    process.exitCode = 1;
  }
}
