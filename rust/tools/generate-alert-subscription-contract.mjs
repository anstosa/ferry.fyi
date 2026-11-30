#!/usr/bin/env node

import crypto from "node:crypto";
import { spawnSync } from "node:child_process";
import fs from "node:fs";
import path from "node:path";
import process from "node:process";
import { fileURLToPath } from "node:url";

import ts from "typescript";

const REPOSITORY_ROOT = path.resolve(
  path.dirname(fileURLToPath(import.meta.url)),
  "../.."
);
const DEFAULT_SOURCE = path.join(
  REPOSITORY_ROOT,
  "shared/lib/alertSubscriptions.ts"
);
const DEFAULT_USER_SOURCE = path.join(
  REPOSITORY_ROOT,
  "shared/contracts/user.ts"
);
const DEFAULT_OUTPUT = path.join(
  REPOSITORY_ROOT,
  "rust/src/contract/generated_alert_subscriptions.rs"
);
const DATA_EXPORT_TYPES = new Map([
  ["WEEKDAY_DAYS", "number[]"],
  ["WEEKEND_DAYS", "number[]"],
  ["EVERY_DAY_DAYS", "number[]"],
  ["ONE_TIME_SAILING_ALERT_CHANNELS", "AlertSubscriptionChannel[]"],
  ["ALERT_SUBSCRIPTION_CHANNELS", "AlertSubscriptionChannelOption[]"],
  ["ALERT_SUBSCRIPTION_CHANNEL_IDS", "AlertSubscriptionChannel[]"],
]);

// identify one grounded generation failure
export class AlertSubscriptionGenerationError extends Error {
  // retain a stable error class for mutation tests and callers
  constructor(message) {
    super(message);
    this.name = "AlertSubscriptionGenerationError";
  }
}

// hash exact canonical or semantic bytes
function sha256(value) {
  return crypto.createHash("sha256").update(value).digest("hex");
}

// return one static property or binding name
function propertyName(node, label) {
  // admit only source-stable property spellings
  if (ts.isIdentifier(node) || ts.isStringLiteral(node)) {
    return node.text;
  }
  throw new AlertSubscriptionGenerationError(
    `${label}: computed property is unsupported`
  );
}

// return one compiler type without truncating aliases
function compilerType(checker, node) {
  return checker.typeToString(
    checker.getTypeAtLocation(node),
    node,
    ts.TypeFormatFlags.NoTruncation
  );
}

// require an exported declaration
function requireExport(node, label) {
  // reject declarations that no longer cross the shared boundary
  if (
    !node.modifiers?.some(
      (modifier) => modifier.kind === ts.SyntaxKind.ExportKeyword
    )
  ) {
    throw new AlertSubscriptionGenerationError(`${label}: must be exported`);
  }
}

// collect named top-level declarations without accepting destructuring
function collectDeclarations(sourceFile) {
  const interfaces = new Map();
  const aliases = new Map();
  const variables = new Map();
  // inspect each top-level contract declaration once
  for (const statement of sourceFile.statements) {
    // retain interface schema declarations
    if (ts.isInterfaceDeclaration(statement)) {
      // reject declaration merging in the inspected source
      if (interfaces.has(statement.name.text)) {
        throw new AlertSubscriptionGenerationError(
          `${statement.name.text}: duplicate interface declaration`
        );
      }
      interfaces.set(statement.name.text, statement);
      continue;
    }
    // retain canonical union declarations
    if (ts.isTypeAliasDeclaration(statement)) {
      // reject ambiguous alias ownership
      if (aliases.has(statement.name.text)) {
        throw new AlertSubscriptionGenerationError(
          `${statement.name.text}: duplicate type alias declaration`
        );
      }
      aliases.set(statement.name.text, statement);
      continue;
    }
    // ignore non-variable runtime declarations
    if (!ts.isVariableStatement(statement)) {
      continue;
    }
    // inspect every declaration in the statement
    for (const declaration of statement.declarationList.declarations) {
      // reject ambiguity only for the classified shared data statement
      if (!ts.isIdentifier(declaration.name)) {
        continue;
      }
      // reject ambiguous classified runtime ownership
      if (variables.has(declaration.name.text)) {
        throw new AlertSubscriptionGenerationError(
          `${declaration.name.text}: duplicate variable declaration`
        );
      }
      variables.set(declaration.name.text, { declaration, statement });
    }
  }
  return { aliases, interfaces, variables };
}

// create a type-checked program with optional in-memory mutation fixtures
function createCompiler(sourceText, userSourceText) {
  const options = {
    module: ts.ModuleKind.ESNext,
    moduleResolution: ts.ModuleResolutionKind.Bundler,
    noEmit: true,
    skipLibCheck: true,
    strict: true,
    target: ts.ScriptTarget.ES2022,
  };
  const host = ts.createCompilerHost(options);
  const originalGetSourceFile = host.getSourceFile.bind(host);
  // substitute only the two canonical authorities under mutation test
  host.getSourceFile = (
    fileName,
    languageVersion,
    onError,
    shouldCreateNewSourceFile
  ) => {
    const resolved = path.resolve(fileName);
    // supply the shared helper mutation at its canonical module identity
    if (resolved === path.resolve(DEFAULT_SOURCE)) {
      return ts.createSourceFile(
        fileName,
        sourceText,
        languageVersion,
        true,
        ts.ScriptKind.TS
      );
    }
    // supply the channel union mutation at its canonical module identity
    if (resolved === path.resolve(DEFAULT_USER_SOURCE)) {
      return ts.createSourceFile(
        fileName,
        userSourceText,
        languageVersion,
        true,
        ts.ScriptKind.TS
      );
    }
    return originalGetSourceFile(
      fileName,
      languageVersion,
      onError,
      shouldCreateNewSourceFile
    );
  };
  const program = ts.createProgram(
    [DEFAULT_SOURCE, DEFAULT_USER_SOURCE],
    options,
    host
  );
  const diagnostics = ts.getPreEmitDiagnostics(program);
  // reject compiler-invalid authority before reading any values
  if (diagnostics.length > 0) {
    throw new AlertSubscriptionGenerationError(
      `typescript compiler rejected alert subscription contracts:\n${diagnostics
        .map((diagnostic) =>
          ts.flattenDiagnosticMessageText(diagnostic.messageText, "\n")
        )
        .join("\n")}`
    );
  }
  const sourceFile = program.getSourceFile(DEFAULT_SOURCE);
  const userSourceFile = program.getSourceFile(DEFAULT_USER_SOURCE);
  // require both exact compiler roots
  if (!sourceFile || !userSourceFile) {
    throw new AlertSubscriptionGenerationError(
      "typescript compiler did not load both alert subscription authorities"
    );
  }
  return { checker: program.getTypeChecker(), sourceFile, userSourceFile };
}

// require the shared helper to import the canonical channel type directly
function validateCanonicalImport(sourceFile) {
  const matches = [];
  // inspect every import without accepting namespace indirection
  for (const statement of sourceFile.statements) {
    // ignore unrelated declarations and default-only imports
    if (
      !ts.isImportDeclaration(statement) ||
      statement.moduleSpecifier.text !== "../contracts/user" ||
      !statement.importClause?.namedBindings ||
      !ts.isNamedImports(statement.importClause.namedBindings)
    ) {
      continue;
    }
    // inspect the canonical named imports
    for (const element of statement.importClause.namedBindings.elements) {
      // retain only an exact unaliased channel import
      if (
        element.name.text === "AlertSubscriptionChannel" &&
        (element.propertyName?.text ?? element.name.text) ===
          "AlertSubscriptionChannel"
      ) {
        matches.push({ element, statement });
      }
    }
  }
  // reject missing or ambiguous type authority
  if (matches.length !== 1) {
    throw new AlertSubscriptionGenerationError(
      `AlertSubscriptionChannel: expected one canonical import; received ${matches.length}`
    );
  }
  const [{ element, statement }] = matches;
  // require compile-time-only authority rather than a runtime dependency
  if (!statement.importClause.isTypeOnly && !element.isTypeOnly) {
    throw new AlertSubscriptionGenerationError(
      "AlertSubscriptionChannel: canonical import must be type-only"
    );
  }
}

// extract the exact exported canonical channel union
function extractChannelValues(userSourceFile) {
  const declarations = collectDeclarations(userSourceFile);
  const declaration = declarations.aliases.get("AlertSubscriptionChannel");
  // reject missing or generic channel authority
  if (!declaration || (declaration.typeParameters?.length ?? 0) !== 0) {
    throw new AlertSubscriptionGenerationError(
      "AlertSubscriptionChannel: expected one non-generic type alias"
    );
  }
  requireExport(declaration, "AlertSubscriptionChannel");
  const members = ts.isUnionTypeNode(declaration.type)
    ? declaration.type.types
    : [declaration.type];
  const values = members.map((member, index) => {
    // reject widening and non-string channel members
    if (!ts.isLiteralTypeNode(member) || !ts.isStringLiteral(member.literal)) {
      throw new AlertSubscriptionGenerationError(
        `AlertSubscriptionChannel[${index}]: expected string literal`
      );
    }
    return member.literal.text;
  });
  // reject empty, duplicate, or unrepresentable channel unions
  if (values.length === 0 || new Set(values).size !== values.length) {
    throw new AlertSubscriptionGenerationError(
      "AlertSubscriptionChannel: values must be nonempty and unique"
    );
  }
  return values;
}

// validate the exact channel option interface fields and compiler types
function validateOptionInterface(sourceFile, checker, interfaces) {
  const declaration = interfaces.get("AlertSubscriptionChannelOption");
  // reject a missing, generic, or inherited data row
  if (
    !declaration ||
    (declaration.typeParameters?.length ?? 0) !== 0 ||
    (declaration.heritageClauses?.length ?? 0) !== 0
  ) {
    throw new AlertSubscriptionGenerationError(
      "AlertSubscriptionChannelOption: expected one plain interface"
    );
  }
  requireExport(declaration, "AlertSubscriptionChannelOption");
  const expected = new Map([
    ["description", "string"],
    ["id", "AlertSubscriptionChannel"],
    ["label", "string"],
  ]);
  const actual = new Map();
  // inspect every field without accepting methods or index signatures
  for (const member of declaration.members) {
    // require one ordinary required mutable property
    if (
      !ts.isPropertySignature(member) ||
      !member.type ||
      member.questionToken ||
      member.modifiers?.some(
        (modifier) => modifier.kind === ts.SyntaxKind.ReadonlyKeyword
      )
    ) {
      throw new AlertSubscriptionGenerationError(
        "AlertSubscriptionChannelOption: only required mutable properties are supported"
      );
    }
    const name = propertyName(member.name, "AlertSubscriptionChannelOption");
    actual.set(name, compilerType(checker, member.type));
  }
  // reject every field addition, omission, reorder, or type change
  if (JSON.stringify([...actual]) !== JSON.stringify([...expected])) {
    throw new AlertSubscriptionGenerationError(
      `AlertSubscriptionChannelOption: expected fields ${JSON.stringify([...expected])}; received ${JSON.stringify([...actual])}`
    );
  }
  // keep sourceFile in the signature so diagnostics name the inspected root
  if (declaration.getSourceFile() !== sourceFile) {
    throw new AlertSubscriptionGenerationError(
      "AlertSubscriptionChannelOption: declaration authority drifted"
    );
  }
}

// require one classified exported const with its exact compiler and source type
function requireDataDeclaration(variables, checker, name, explicitType) {
  const entry = variables.get(name);
  // reject a missing or uninitialized data export
  if (!entry?.declaration.initializer) {
    throw new AlertSubscriptionGenerationError(`${name}: missing initializer`);
  }
  requireExport(entry.statement, name);
  // reject let or var mutability
  if (!(entry.statement.declarationList.flags & ts.NodeFlags.Const)) {
    throw new AlertSubscriptionGenerationError(`${name}: must be const`);
  }
  const actualType = compilerType(checker, entry.declaration.name);
  const expectedType = DATA_EXPORT_TYPES.get(name);
  // reject compiler type widening or narrowing
  if (actualType !== expectedType) {
    throw new AlertSubscriptionGenerationError(
      `${name}: expected compiler type ${expectedType}; received ${actualType}`
    );
  }
  const actualExplicit = entry.declaration.type?.getText() ?? null;
  // preserve which contracts are explicitly typed and which are inferred
  if (actualExplicit !== explicitType) {
    throw new AlertSubscriptionGenerationError(
      `${name}: expected source type ${explicitType ?? "<inferred>"}; received ${actualExplicit ?? "<inferred>"}`
    );
  }
  return entry.declaration.initializer;
}

// unwrap compile-time-only expression wrappers
function unwrapExpression(node) {
  let current = node;
  // remove only wrappers that do not compute a runtime value
  while (
    ts.isAsExpression(current) ||
    ts.isSatisfiesExpression(current) ||
    ts.isParenthesizedExpression(current)
  ) {
    current = current.expression;
  }
  return current;
}

// require one direct literal array without spreads or holes
function literalArray(initializer, label) {
  const value = unwrapExpression(initializer);
  // reject aliases, calls, and copied arrays
  if (!ts.isArrayLiteralExpression(value)) {
    throw new AlertSubscriptionGenerationError(
      `${label}: expected literal array`
    );
  }
  // reject every non-value element
  for (const [index, element] of value.elements.entries()) {
    // fail closed on spread and omitted elements
    if (ts.isSpreadElement(element) || ts.isOmittedExpression(element)) {
      throw new AlertSubscriptionGenerationError(
        `${label}[${index}]: spreads and holes are unsupported`
      );
    }
  }
  return value;
}

// extract one direct finite numeric array
function numericArray(initializer, label) {
  const array = literalArray(initializer, label);
  return array.elements.map((element, index) => {
    const value = unwrapExpression(element);
    // reject computed and non-finite day values
    if (!ts.isNumericLiteral(value) || !Number.isFinite(Number(value.text))) {
      throw new AlertSubscriptionGenerationError(
        `${label}[${index}]: expected finite numeric literal`
      );
    }
    return Number(value.text);
  });
}

// extract one direct string literal array
function stringArray(initializer, label) {
  const array = literalArray(initializer, label);
  return array.elements.map((element, index) => {
    const value = unwrapExpression(element);
    // reject computed channel identities
    if (!ts.isStringLiteral(value)) {
      throw new AlertSubscriptionGenerationError(
        `${label}[${index}]: expected string literal`
      );
    }
    return value.text;
  });
}

// extract exact option rows with no extra or computed fields
function optionArray(initializer) {
  const array = literalArray(initializer, "ALERT_SUBSCRIPTION_CHANNELS");
  return array.elements.map((element, index) => {
    const label = `ALERT_SUBSCRIPTION_CHANNELS[${index}]`;
    const value = unwrapExpression(element);
    // reject aliases and constructed option rows
    if (!ts.isObjectLiteralExpression(value)) {
      throw new AlertSubscriptionGenerationError(
        `${label}: expected object literal`
      );
    }
    const fields = new Map();
    // inspect every direct row field once
    for (const property of value.properties) {
      // reject spreads, methods, getters, setters, and shorthand
      if (!ts.isPropertyAssignment(property)) {
        throw new AlertSubscriptionGenerationError(
          `${label}: ${ts.SyntaxKind[property.kind]} is unsupported`
        );
      }
      const name = propertyName(property.name, label);
      // reject JavaScript last-write-wins ambiguity
      if (fields.has(name)) {
        throw new AlertSubscriptionGenerationError(
          `${label}: duplicate property ${name}`
        );
      }
      const field = unwrapExpression(property.initializer);
      // keep all generated text grounded in literal source bytes
      if (!ts.isStringLiteral(field)) {
        throw new AlertSubscriptionGenerationError(
          `${label}.${name}: expected string literal`
        );
      }
      fields.set(name, field.text);
    }
    const expected = ["description", "id", "label"];
    // reject field addition, omission, or reorder
    if (JSON.stringify([...fields.keys()]) !== JSON.stringify(expected)) {
      throw new AlertSubscriptionGenerationError(
        `${label}: expected fields ${expected.join(", ")}; received ${[...fields.keys()].join(", ")}`
      );
    }
    return Object.fromEntries(fields);
  });
}

// require the exact ordered channel-id projection expression
function validateIdProjection(initializer) {
  const value = unwrapExpression(initializer);
  // require ALERT_SUBSCRIPTION_CHANNELS.map with no optional chain
  if (
    !ts.isCallExpression(value) ||
    value.questionDotToken ||
    !ts.isPropertyAccessExpression(value.expression) ||
    value.expression.questionDotToken ||
    !ts.isIdentifier(value.expression.expression) ||
    value.expression.expression.text !== "ALERT_SUBSCRIPTION_CHANNELS" ||
    value.expression.name.text !== "map" ||
    value.arguments.length !== 1
  ) {
    throw new AlertSubscriptionGenerationError(
      "ALERT_SUBSCRIPTION_CHANNEL_IDS: expected exact ALERT_SUBSCRIPTION_CHANNELS.map projection"
    );
  }
  const callback = value.arguments[0];
  // require one synchronous non-generic arrow callback
  if (
    !ts.isArrowFunction(callback) ||
    callback.modifiers?.length ||
    callback.typeParameters?.length ||
    callback.type ||
    callback.parameters.length !== 1
  ) {
    throw new AlertSubscriptionGenerationError(
      "ALERT_SUBSCRIPTION_CHANNEL_IDS: expected one plain arrow callback"
    );
  }
  const parameter = callback.parameters[0];
  // require exactly the source object binding ({ id })
  if (
    !ts.isObjectBindingPattern(parameter.name) ||
    parameter.name.elements.length !== 1 ||
    parameter.dotDotDotToken ||
    parameter.initializer ||
    parameter.type ||
    parameter.questionToken
  ) {
    throw new AlertSubscriptionGenerationError(
      "ALERT_SUBSCRIPTION_CHANNEL_IDS: expected exact ({ id }) binding"
    );
  }
  const binding = parameter.name.elements[0];
  // reject renaming, defaults, rest, and non-identifier bindings
  if (
    binding.propertyName ||
    binding.initializer ||
    binding.dotDotDotToken ||
    !ts.isIdentifier(binding.name) ||
    binding.name.text !== "id"
  ) {
    throw new AlertSubscriptionGenerationError(
      "ALERT_SUBSCRIPTION_CHANNEL_IDS: expected exact id binding"
    );
  }
  // require the direct id return rather than a transformed value
  if (!ts.isIdentifier(callback.body) || callback.body.text !== "id") {
    throw new AlertSubscriptionGenerationError(
      "ALERT_SUBSCRIPTION_CHANNEL_IDS: callback must return id directly"
    );
  }
}

// require unique values while preserving canonical order
function requireUnique(values, label) {
  // reject duplicate identities or days
  if (new Set(values).size !== values.length) {
    throw new AlertSubscriptionGenerationError(`${label}: duplicate values`);
  }
}

// validate and extract all classified shared data
function extractContract(sourceText, userSourceText) {
  const { checker, sourceFile, userSourceFile } = createCompiler(
    sourceText,
    userSourceText
  );
  validateCanonicalImport(sourceFile);
  const channelValues = extractChannelValues(userSourceFile);
  const { interfaces, variables } = collectDeclarations(sourceFile);
  validateOptionInterface(sourceFile, checker, interfaces);
  const weekdayDays = numericArray(
    requireDataDeclaration(variables, checker, "WEEKDAY_DAYS", null),
    "WEEKDAY_DAYS"
  );
  const weekendDays = numericArray(
    requireDataDeclaration(variables, checker, "WEEKEND_DAYS", null),
    "WEEKEND_DAYS"
  );
  const everyDayDays = numericArray(
    requireDataDeclaration(variables, checker, "EVERY_DAY_DAYS", null),
    "EVERY_DAY_DAYS"
  );
  const oneTimeChannels = stringArray(
    requireDataDeclaration(
      variables,
      checker,
      "ONE_TIME_SAILING_ALERT_CHANNELS",
      "AlertSubscriptionChannel[]"
    ),
    "ONE_TIME_SAILING_ALERT_CHANNELS"
  );
  const channelOptions = optionArray(
    requireDataDeclaration(
      variables,
      checker,
      "ALERT_SUBSCRIPTION_CHANNELS",
      "AlertSubscriptionChannelOption[]"
    )
  );
  const idProjection = requireDataDeclaration(
    variables,
    checker,
    "ALERT_SUBSCRIPTION_CHANNEL_IDS",
    null
  );
  validateIdProjection(idProjection);
  const channelIds = channelOptions.map(({ id }) => id);
  requireUnique(channelValues, "AlertSubscriptionChannel");
  requireUnique(channelIds, "ALERT_SUBSCRIPTION_CHANNEL_IDS");
  requireUnique(oneTimeChannels, "ONE_TIME_SAILING_ALERT_CHANNELS");
  requireUnique(weekdayDays, "WEEKDAY_DAYS");
  requireUnique(weekendDays, "WEEKEND_DAYS");
  requireUnique(everyDayDays, "EVERY_DAY_DAYS");
  // require all day collections to remain ordered integers in the ISO range
  for (const [label, values] of [
    ["WEEKDAY_DAYS", weekdayDays],
    ["WEEKEND_DAYS", weekendDays],
    ["EVERY_DAY_DAYS", everyDayDays],
  ]) {
    // reject fractions, invalid weekdays, and unstable ordering
    if (
      values.some(
        (value) => !Number.isInteger(value) || value < 1 || value > 7
      ) ||
      values.some((value, index) => index > 0 && values[index - 1] >= value)
    ) {
      throw new AlertSubscriptionGenerationError(
        `${label}: expected unique ascending ISO weekday integers`
      );
    }
  }
  // require everyday to remain the exact weekday/weekend concatenation
  if (
    JSON.stringify(everyDayDays) !==
    JSON.stringify([...weekdayDays, ...weekendDays])
  ) {
    throw new AlertSubscriptionGenerationError(
      "EVERY_DAY_DAYS: must equal WEEKDAY_DAYS followed by WEEKEND_DAYS"
    );
  }
  const unionSet = new Set(channelValues);
  // require registry IDs to cover the canonical union exactly
  if (
    channelIds.length !== channelValues.length ||
    channelIds.some((id) => !unionSet.has(id))
  ) {
    throw new AlertSubscriptionGenerationError(
      "ALERT_SUBSCRIPTION_CHANNEL_IDS: must cover AlertSubscriptionChannel exactly"
    );
  }
  // require every one-time channel to come from the canonical union
  if (oneTimeChannels.some((id) => !unionSet.has(id))) {
    throw new AlertSubscriptionGenerationError(
      "ONE_TIME_SAILING_ALERT_CHANNELS: contains an unknown channel"
    );
  }
  // reject empty user-facing copy rather than emitting unusable metadata
  if (
    channelOptions.some(
      ({ description, label }) => description.length === 0 || label.length === 0
    )
  ) {
    throw new AlertSubscriptionGenerationError(
      "ALERT_SUBSCRIPTION_CHANNELS: descriptions and labels must be nonempty"
    );
  }
  return {
    channelIds,
    channelOptions,
    channelValues,
    everyDayDays,
    oneTimeChannels,
    weekdayDays,
    weekendDays,
  };
}

// encode one Rust string literal
function rustString(value) {
  return JSON.stringify(value).replace(
    /\\u([0-9a-fA-F]{4})/g,
    (_match, digits) => `\\u{${digits}}`
  );
}

// derive one collision-checked Rust enum variant
function rustVariant(value) {
  const pieces = value.split(/[^A-Za-z0-9]+/).filter(Boolean);
  // reject identities that cannot name a Rust variant
  if (pieces.length === 0 || pieces.some((piece) => /^\d/.test(piece))) {
    throw new AlertSubscriptionGenerationError(
      `AlertSubscriptionChannel: cannot derive Rust variant from ${value}`
    );
  }
  return pieces
    .map((piece) => `${piece[0].toUpperCase()}${piece.slice(1)}`)
    .join("");
}

// encode one ordered numeric Rust array
function rustNumbers(values) {
  return values.map((value) => `${value}.0`).join(", ");
}

// normalize generated Rust through the pinned formatter
function formatRust(source) {
  const result = spawnSync(
    "/home/linuxbrew/.linuxbrew/Cellar/rust/1.97.1/bin/rustfmt",
    ["--edition", "2024", "--emit", "stdout"],
    { encoding: "utf8", input: source }
  );
  // reject formatter launch failure
  if (result.error) {
    throw new AlertSubscriptionGenerationError(
      `rustfmt failed: ${result.error.message}`
    );
  }
  // reject invalid generated Rust
  if (result.status !== 0) {
    throw new AlertSubscriptionGenerationError(
      `rustfmt rejected generated alert subscriptions: ${result.stderr.trim()}`
    );
  }
  return result.stdout;
}

// render the dependency-free generated Rust contract
function renderContract(contract, sourceHash, userSourceHash) {
  const variants = new Map(
    contract.channelValues.map((value) => [value, rustVariant(value)])
  );
  // reject distinct source spellings that normalize to one Rust name
  if (new Set(variants.values()).size !== variants.size) {
    throw new AlertSubscriptionGenerationError(
      "AlertSubscriptionChannel: Rust variant collision"
    );
  }
  const enumVariants = contract.channelValues
    .map((value) => `    ${variants.get(value)},`)
    .join("\n");
  const wireMatches = contract.channelValues
    .map(
      (value) =>
        `            Self::${variants.get(value)} => ${rustString(value)},`
    )
    .join("\n");
  const optionRows = contract.channelOptions
    .map(
      ({ description, id, label }) => `    AlertSubscriptionChannelOption {
        description: ${rustString(description)},
        id: AlertSubscriptionChannel::${variants.get(id)},
        label: ${rustString(label)},
    },`
    )
    .join("\n");
  const labelMatches = contract.channelOptions
    .map(
      ({ id }, index) =>
        `            Self::${variants.get(id)} => ALERT_SUBSCRIPTION_CHANNELS[${index}].label,`
    )
    .join("\n");
  const idRows = contract.channelIds
    .map((id) => `    AlertSubscriptionChannel::${variants.get(id)},`)
    .join("\n");
  const oneTimeRows = contract.oneTimeChannels
    .map((id) => `    AlertSubscriptionChannel::${variants.get(id)},`)
    .join("\n");
  const schemaHash = sha256(JSON.stringify(contract));
  return `// @generated by rust/tools/generate-alert-subscription-contract.mjs; do not edit.

pub const ALERT_SUBSCRIPTIONS_SOURCE_SHA256: &str = ${rustString(sourceHash)};
pub const ALERT_SUBSCRIPTIONS_USER_SOURCE_SHA256: &str = ${rustString(userSourceHash)};
pub const ALERT_SUBSCRIPTIONS_SCHEMA_SHA256: &str = ${rustString(schemaHash)};

/// Keep the canonical shared alert channel union closed.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub enum AlertSubscriptionChannel {
${enumVariants}
}

impl AlertSubscriptionChannel {
    /// Return the exact TypeScript wire literal.
    pub const fn as_str(self) -> &'static str {
        match self {
${wireMatches}
        }
    }

    /// Parse one exact TypeScript wire literal.
    pub fn from_wire(input: &str) -> Option<Self> {
        ALERT_SUBSCRIPTION_CHANNEL_IDS
            .into_iter()
            .find(|channel| channel.as_str() == input)
    }

    /// Return the exact user-facing label from the shared channel registry.
    pub const fn label(self) -> &'static str {
        match self {
${labelMatches}
        }
    }
}

/// Preserve one typed shared channel registry row.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct AlertSubscriptionChannelOption {
    pub description: &'static str,
    pub id: AlertSubscriptionChannel,
    pub label: &'static str,
}

pub const ALERT_SUBSCRIPTION_CHANNELS: [AlertSubscriptionChannelOption; ${contract.channelOptions.length}] = [
${optionRows}
];

pub const ALERT_SUBSCRIPTION_CHANNEL_IDS: [AlertSubscriptionChannel; ${contract.channelIds.length}] = [
${idRows}
];

pub const ONE_TIME_SAILING_ALERT_CHANNELS: [AlertSubscriptionChannel; ${contract.oneTimeChannels.length}] = [
${oneTimeRows}
];

pub const WEEKDAY_DAYS: [f64; ${contract.weekdayDays.length}] = [${rustNumbers(contract.weekdayDays)}];
pub const WEEKEND_DAYS: [f64; ${contract.weekendDays.length}] = [${rustNumbers(contract.weekendDays)}];
pub const EVERY_DAY_DAYS: [f64; ${contract.everyDayDays.length}] = [${rustNumbers(contract.everyDayDays)}];
`;
}

// generate Rust from the two canonical TypeScript authorities
export function generateAlertSubscriptionContract({
  sourceText,
  userSourceText,
} = {}) {
  const canonical = sourceText ?? fs.readFileSync(DEFAULT_SOURCE, "utf8");
  const canonicalUser =
    userSourceText ?? fs.readFileSync(DEFAULT_USER_SOURCE, "utf8");
  const contract = extractContract(canonical, canonicalUser);
  return formatRust(
    renderContract(
      contract,
      sha256(Buffer.from(canonical)),
      sha256(Buffer.from(canonicalUser))
    )
  );
}

// execute the explicit check, stdout, or atomic write command
function main(args) {
  const mode = args[0] ?? "--check";
  // reject ambiguous or unsupported commands
  if (args.length > 1 || !["--check", "--stdout", "--write"].includes(mode)) {
    throw new AlertSubscriptionGenerationError(
      "usage: generate-alert-subscription-contract.mjs [--check|--stdout|--write]"
    );
  }
  const source = generateAlertSubscriptionContract();
  // print generated source without repository mutation
  if (mode === "--stdout") {
    process.stdout.write(source);
    return;
  }
  // compare exact generated state without rewriting it
  if (mode === "--check") {
    // reject absent or stale output
    if (
      !fs.existsSync(DEFAULT_OUTPUT) ||
      fs.readFileSync(DEFAULT_OUTPUT, "utf8") !== source
    ) {
      throw new AlertSubscriptionGenerationError(
        "alert subscription contract is stale; run generate-alert-subscription-contract.mjs --write"
      );
    }
  } else {
    const temporary = `${DEFAULT_OUTPUT}.${process.pid}.tmp`;
    fs.writeFileSync(temporary, source, { flag: "wx" });
    fs.renameSync(temporary, DEFAULT_OUTPUT);
  }
  process.stdout.write(
    `Rust alert subscription contract ${mode === "--check" ? "is current" : `wrote ${path.basename(DEFAULT_OUTPUT)}`}\n`
  );
}

const isDirect =
  process.argv[1] !== undefined &&
  path.resolve(process.argv[1]) === fileURLToPath(import.meta.url);
// run CLI behavior only for direct execution
if (isDirect) {
  try {
    main(process.argv.slice(2));
  } catch (error) {
    const message = error instanceof Error ? error.message : String(error);
    process.stderr.write(`generate-alert-subscription-contract: ${message}\n`);
    process.exitCode = 1;
  }
}
