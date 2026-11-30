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
const DEFAULT_SOURCE = path.join(REPOSITORY_ROOT, "shared/contracts/user.ts");
const DEFAULT_OUTPUT = path.join(
  REPOSITORY_ROOT,
  "rust/src/contract/generated_user.rs"
);
const CLASSIFIED_EXPORTS = [
  "ACCOUNT_DELETION_CONFIRMATION",
  "AccountDeletionPayload",
  "AccountDeletionResult",
  "AlertRule",
  "AlertSubscriptionChannel",
  "AlertSubscriptions",
  "AppMetadata",
  "CurrentUser",
  "UserMetadata",
  "UserUpdatePayload",
];
const INTERFACES = new Map([
  [
    "AlertRule",
    [
      ["channels", false, "AlertSubscriptionChannel[]"],
      ["date", true, "string"],
      ["daysOfWeek", false, "number[]"],
      ["enabled", true, "boolean"],
      ["endTime", false, "string"],
      ["id", false, "string"],
      ["nickname", true, "string"],
      ["routeKey", false, "string"],
      ["startTime", false, "string"],
      ["terminalIds", false, "string[]"],
    ],
  ],
  [
    "AppMetadata",
    [
      ["alertRules", true, "AlertRule[]"],
      ["alertSubscriptions", true, "AlertSubscriptions"],
      ["tickets", true, "string[]"],
      ["subscribedTerminals", true, "string[]"],
      ["fcmToken", true, "string|null"],
    ],
  ],
  [
    "CurrentUser",
    [
      ["app_metadata", true, "AppMetadata"],
      ["favoriteRouteIds", true, "string[]"],
      ["supporter", true, "SupporterSummary"],
      ["user_id", true, "string"],
      ["user_metadata", true, "UserMetadata"],
    ],
  ],
  [
    "UserUpdatePayload",
    [
      ["app_metadata", true, "AppMetadata"],
      ["favoriteRouteIds", true, "string[]"],
    ],
  ],
  [
    "AccountDeletionPayload",
    [
      ["confirmation", false, "string"],
      ["continuingBillingAcknowledged", true, "boolean"],
    ],
  ],
  ["AccountDeletionResult", [["status", false, '"complete"']]],
]);

// identify one source-backed generation refusal
export class UserContractGenerationError extends Error {
  // retain a stable class for CLI and mutation-test diagnostics
  constructor(message) {
    super(message);
    this.name = "UserContractGenerationError";
  }
}

// hash exact source or semantic bytes
function sha256(value) {
  return crypto.createHash("sha256").update(value).digest("hex");
}

// normalize source type spelling without weakening its syntax
function typeText(node, sourceFile) {
  return node.getText(sourceFile).replace(/\s+/g, "");
}

// require one ordinary exported declaration
function requireExport(node, label) {
  // reject declarations that stop crossing the shared boundary
  if (
    !node.modifiers?.some(
      (modifier) => modifier.kind === ts.SyntaxKind.ExportKeyword
    )
  ) {
    throw new UserContractGenerationError(`${label}: must be exported`);
  }
}

// compile the exact canonical module with an optional in-memory mutation
function createCompiler(sourceText) {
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
  // substitute only the canonical user contract under test
  host.getSourceFile = (
    fileName,
    languageVersion,
    onError,
    shouldCreateNewSourceFile
  ) => {
    // preserve the canonical module identity for import resolution
    if (path.resolve(fileName) === path.resolve(DEFAULT_SOURCE)) {
      return ts.createSourceFile(
        fileName,
        sourceText,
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
  const program = ts.createProgram([DEFAULT_SOURCE], options, host);
  const diagnostics = ts.getPreEmitDiagnostics(program);
  // reject mutations that no longer type-check as a shared contract
  if (diagnostics.length > 0) {
    throw new UserContractGenerationError(
      `typescript compiler rejected user contract: ${ts.flattenDiagnosticMessageText(diagnostics[0].messageText, " ")}`
    );
  }
  const sourceFile = program.getSourceFile(DEFAULT_SOURCE);
  // fail closed if the compiler did not bind the canonical file
  if (sourceFile === undefined) {
    throw new UserContractGenerationError(
      "canonical user contract was not loaded"
    );
  }
  return { checker: program.getTypeChecker(), sourceFile };
}

// validate exact type-only imports for shared nominal authorities
function validateImports(sourceFile) {
  const observed = new Map();
  // inspect each import once and reject namespace/default widening
  for (const statement of sourceFile.statements) {
    if (!ts.isImportDeclaration(statement)) {
      continue;
    }
    const clause = statement.importClause;
    if (
      clause === undefined ||
      !clause.isTypeOnly ||
      clause.name !== undefined ||
      clause.namedBindings === undefined ||
      !ts.isNamedImports(clause.namedBindings) ||
      !ts.isStringLiteral(statement.moduleSpecifier)
    ) {
      throw new UserContractGenerationError(
        "imports: expected named type-only imports"
      );
    }
    const names = clause.namedBindings.elements.map((element) => {
      // aliases obscure the canonical declaration identity and are not admitted
      if (element.propertyName !== undefined) {
        throw new UserContractGenerationError(
          `${statement.moduleSpecifier.text}: aliased type imports are unsupported`
        );
      }
      return element.name.text;
    });
    observed.set(statement.moduleSpecifier.text, names.sort());
  }
  const expected = new Map([
    ["./json", ["JsonObject", "JsonValue"]],
    ["./supporter", ["SupporterSummary"]],
  ]);
  // compare every required module and imported identity
  if (observed.size !== expected.size) {
    throw new UserContractGenerationError("imports: unexpected module count");
  }
  for (const [moduleName, names] of expected) {
    if (JSON.stringify(observed.get(moduleName)) !== JSON.stringify(names)) {
      throw new UserContractGenerationError(
        `${moduleName}: expected canonical type imports ${names.join(", ")}`
      );
    }
  }
}

// collect exactly the classified top-level exported declarations
function collectDeclarations(sourceFile) {
  const declarations = new Map();
  // inspect every top-level source statement once
  for (const statement of sourceFile.statements) {
    let name;
    if (
      ts.isInterfaceDeclaration(statement) ||
      ts.isTypeAliasDeclaration(statement)
    ) {
      name = statement.name.text;
    } else if (ts.isVariableStatement(statement)) {
      // only one ordinary identifier is allowed in the classified constant statement
      if (
        statement.declarationList.declarations.length !== 1 ||
        !ts.isIdentifier(statement.declarationList.declarations[0].name)
      ) {
        throw new UserContractGenerationError(
          "variables: destructuring or grouped declarations are unsupported"
        );
      }
      name = statement.declarationList.declarations[0].name.text;
    } else {
      continue;
    }
    requireExport(statement, name);
    // reject declaration merging or shadowed classified identities
    if (declarations.has(name)) {
      throw new UserContractGenerationError(`${name}: duplicate declaration`);
    }
    declarations.set(name, statement);
  }
  const names = [...declarations.keys()].sort();
  const expected = [...CLASSIFIED_EXPORTS].sort();
  // fail when an export is added, removed, or silently ignored
  if (JSON.stringify(names) !== JSON.stringify(expected)) {
    throw new UserContractGenerationError(
      `exports: expected exactly ${expected.join(", ")}; received ${names.join(", ")}`
    );
  }
  return declarations;
}

// return one plain property name without computed syntax
function propertyName(node, label) {
  // allow only stable identifier or quoted names
  if (ts.isIdentifier(node) || ts.isStringLiteral(node)) {
    return node.text;
  }
  throw new UserContractGenerationError(
    `${label}: computed property unsupported`
  );
}

// report whether one signature carries the TypeScript readonly modifier
function isReadonly(node) {
  return (
    node.modifiers?.some(
      (modifier) => modifier.kind === ts.SyntaxKind.ReadonlyKeyword
    ) ?? false
  );
}

// validate an exact interface property sequence and optionality
function validateInterface(node, expected, sourceFile) {
  if (!ts.isInterfaceDeclaration(node)) {
    throw new UserContractGenerationError(
      `${node.name?.text}: expected interface`
    );
  }
  if (node.heritageClauses !== undefined || node.typeParameters !== undefined) {
    throw new UserContractGenerationError(
      `${node.name.text}: inheritance and generics are unsupported`
    );
  }
  const properties = node.members.filter(ts.isPropertySignature);
  // retain exact property cardinality and reject methods/call signatures
  const expectedMemberCount =
    node.name.text === "CurrentUser" ? expected.length + 1 : expected.length;
  if (
    properties.length !== expected.length ||
    node.members.length !== expectedMemberCount
  ) {
    throw new UserContractGenerationError(
      `${node.name.text}: unexpected member count`
    );
  }
  // compare each source field in canonical order
  properties.forEach((property, index) => {
    const [name, optional, type] = expected[index];
    const observedName = propertyName(
      property.name,
      `${node.name.text}[${index}]`
    );
    if (
      observedName !== name ||
      (property.questionToken !== undefined) !== optional ||
      isReadonly(property) ||
      property.type === undefined ||
      typeText(property.type, sourceFile) !== type
    ) {
      throw new UserContractGenerationError(
        `${node.name.text}.${name}: expected mutable ${optional ? "optional " : ""}${type}`
      );
    }
  });
}

// validate CurrentUser's explicit string index signature separately
function validateCurrentUserIndex(node, sourceFile) {
  const indexes = node.members.filter(ts.isIndexSignatureDeclaration);
  if (
    indexes.length !== 1 ||
    node.members.length !== INTERFACES.get("CurrentUser").length + 1
  ) {
    throw new UserContractGenerationError(
      "CurrentUser: expected one index signature and five properties"
    );
  }
  const index = indexes[0];
  if (
    index.parameters.length !== 1 ||
    isReadonly(index) ||
    !ts.isIdentifier(index.parameters[0].name) ||
    index.parameters[0].name.text !== "key" ||
    index.parameters[0].type === undefined ||
    typeText(index.parameters[0].type, sourceFile) !== "string" ||
    index.type === undefined ||
    typeText(index.type, sourceFile) !==
      "AppMetadata|JsonValue|string[]|SupporterSummary|undefined"
  ) {
    throw new UserContractGenerationError(
      "CurrentUser: unexpected dynamic property signature"
    );
  }
}

// validate closed aliases, literals, and the deletion constant
function validateAliasesAndConstant(declarations, sourceFile) {
  const channel = declarations.get("AlertSubscriptionChannel");
  if (
    !ts.isTypeAliasDeclaration(channel) ||
    !ts.isUnionTypeNode(channel.type)
  ) {
    throw new UserContractGenerationError(
      "AlertSubscriptionChannel: expected string union"
    );
  }
  const literals = channel.type.types.map((member, index) => {
    if (!ts.isLiteralTypeNode(member) || !ts.isStringLiteral(member.literal)) {
      throw new UserContractGenerationError(
        `AlertSubscriptionChannel[${index}]: expected string literal`
      );
    }
    return member.literal.text;
  });
  const expectedChannels = [
    "cancellations",
    "delays",
    "sailing-updates",
    "service-alerts",
    "wait-times",
  ];
  if (JSON.stringify(literals) !== JSON.stringify(expectedChannels)) {
    throw new UserContractGenerationError(
      "AlertSubscriptionChannel: canonical literals changed"
    );
  }
  const alertSubscriptions = declarations.get("AlertSubscriptions");
  const userMetadata = declarations.get("UserMetadata");
  if (
    !ts.isTypeAliasDeclaration(alertSubscriptions) ||
    typeText(alertSubscriptions.type, sourceFile) !==
      "Record<string,AlertSubscriptionChannel[]>"
  ) {
    throw new UserContractGenerationError(
      "AlertSubscriptions: expected Record<string, AlertSubscriptionChannel[]>"
    );
  }
  if (
    !ts.isTypeAliasDeclaration(userMetadata) ||
    typeText(userMetadata.type, sourceFile) !== "JsonObject"
  ) {
    throw new UserContractGenerationError(
      "UserMetadata: expected canonical JsonObject alias"
    );
  }
  const statement = declarations.get("ACCOUNT_DELETION_CONFIRMATION");
  if (!ts.isVariableStatement(statement)) {
    throw new UserContractGenerationError(
      "ACCOUNT_DELETION_CONFIRMATION: expected const statement"
    );
  }
  const declaration = statement.declarationList.declarations[0];
  if (
    (statement.declarationList.flags & ts.NodeFlags.Const) === 0 ||
    declaration.initializer === undefined ||
    !ts.isStringLiteral(declaration.initializer) ||
    declaration.initializer.text !== "DELETE" ||
    declaration.type !== undefined
  ) {
    throw new UserContractGenerationError(
      'ACCOUNT_DELETION_CONFIRMATION: expected inferred const "DELETE"'
    );
  }
  return literals;
}

// extract a complete closed semantic model from the canonical source
function extractContract(sourceText) {
  const { checker, sourceFile } = createCompiler(sourceText);
  validateImports(sourceFile);
  const declarations = collectDeclarations(sourceFile);
  // bind every declaration to the compiler rather than source text alone
  for (const [name, declaration] of declarations) {
    if (checker.getTypeAtLocation(declaration) === undefined) {
      throw new UserContractGenerationError(`${name}: compiler type missing`);
    }
  }
  // validate each fixed interface contract
  for (const [name, fields] of INTERFACES) {
    const declaration = declarations.get(name);
    validateInterface(declaration, fields, sourceFile);
    // CurrentUser also owns a required dynamic property surface
    if (name === "CurrentUser") {
      validateCurrentUserIndex(declaration, sourceFile);
    }
  }
  const channels = validateAliasesAndConstant(declarations, sourceFile);
  return {
    channels,
    exports: CLASSIFIED_EXPORTS,
    interfaces: Object.fromEntries(INTERFACES),
  };
}

// run rustfmt over generated bytes using only lifecycle-bounded tmpfs
function formatRust(source) {
  const scratch = fs.mkdtempSync(
    path.join("/dev/shm", "ferry-generated-user-contract-")
  );
  try {
    const file = path.join(scratch, "generated_user.rs");
    fs.writeFileSync(file, source);
    const result = spawnSync(
      process.env.RUSTFMT ??
        "/home/linuxbrew/.linuxbrew/Cellar/rust/1.97.1/bin/rustfmt",
      ["--edition=2024", file],
      { encoding: "utf8", timeout: 120_000 }
    );
    // surface formatting failure rather than accepting unstable output
    if (result.status !== 0) {
      throw new UserContractGenerationError(
        `rustfmt failed: ${result.stdout}${result.stderr}`
      );
    }
    return fs.readFileSync(file, "utf8");
  } finally {
    fs.rmSync(scratch, { recursive: true });
  }
}

// render the exact Rust ownership mapping for canonical user contracts
function renderContract(sourceHash, semanticHash) {
  return `// @generated by rust/tools/generate-user-contract.mjs; do not edit.

use std::collections::BTreeMap;

pub use crate::contract::generated_alert_subscriptions::AlertSubscriptionChannel;
pub use crate::contract::generated_seo::{JsonObject, JsonValue};
pub use crate::contract::generated_supporter::SupporterSummary;

pub const USER_CONTRACT_SOURCE_SHA256: &str = "${sourceHash}";
pub const USER_CONTRACT_SEMANTIC_SHA256: &str = "${semanticHash}";
pub const USER_CONTRACT_GENERATED_EXPORT_COUNT: usize = 10;
pub const ACCOUNT_DELETION_CONFIRMATION: &str = "DELETE";

/// Preserve all three JavaScript states of an optional property.
#[derive(Clone, Debug, PartialEq)]
pub enum OptionalProperty<T> {
    Absent,
    Undefined,
    Value(T),
}

/// Preserve the route alert subscription record without constraining route keys.
pub type AlertSubscriptions = BTreeMap<String, Vec<AlertSubscriptionChannel>>;

/// Preserve one typed alert rule including optional property presence.
#[derive(Clone, Debug, PartialEq)]
pub struct AlertRule {
    pub channels: Vec<AlertSubscriptionChannel>,
    pub date: OptionalProperty<String>,
    pub days_of_week: Vec<f64>,
    pub enabled: OptionalProperty<bool>,
    pub end_time: String,
    pub id: String,
    pub nickname: OptionalProperty<String>,
    pub route_key: String,
    pub start_time: String,
    pub terminal_ids: Vec<String>,
}

/// Preserve application metadata, including nullable FCM values and undefined fields.
#[derive(Clone, Debug, PartialEq)]
pub struct AppMetadata {
    pub alert_rules: OptionalProperty<Vec<AlertRule>>,
    pub alert_subscriptions: OptionalProperty<AlertSubscriptions>,
    pub tickets: OptionalProperty<Vec<String>>,
    pub subscribed_terminals: OptionalProperty<Vec<String>>,
    pub fcm_token: OptionalProperty<Option<String>>,
}

/// Reuse the canonical recursive JSON object rather than creating a nominal copy.
pub type UserMetadata = JsonObject;

/// Retain every alternative admitted by CurrentUser's string index signature.
#[derive(Clone, Debug, PartialEq)]
pub enum CurrentUserValue {
    AppMetadata(AppMetadata),
    Json(JsonValue),
    StringArray(Vec<String>),
    Supporter(SupporterSummary),
    Undefined,
}

/// Preserve known user fields and every otherwise unknown enumerable property.
#[derive(Clone, Debug, PartialEq)]
pub struct CurrentUser {
    pub app_metadata: OptionalProperty<AppMetadata>,
    pub favorite_route_ids: OptionalProperty<Vec<String>>,
    pub supporter: OptionalProperty<SupporterSummary>,
    pub user_id: OptionalProperty<String>,
    pub user_metadata: OptionalProperty<UserMetadata>,
    additional_properties: BTreeMap<String, CurrentUserValue>,
}

/// Identify a canonical field that cannot be duplicated in the dynamic property map.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum CurrentUserAdditionalPropertyError {
    AppMetadata,
    FavoriteRouteIds,
    Supporter,
    UserId,
    UserMetadata,
}

impl CurrentUser {
    /// Construct one user with an empty validated dynamic property map.
    pub fn new(
        app_metadata: OptionalProperty<AppMetadata>,
        favorite_route_ids: OptionalProperty<Vec<String>>,
        supporter: OptionalProperty<SupporterSummary>,
        user_id: OptionalProperty<String>,
        user_metadata: OptionalProperty<UserMetadata>,
    ) -> Self {
        Self {
            app_metadata,
            favorite_route_ids,
            supporter,
            user_id,
            user_metadata,
            additional_properties: BTreeMap::new(),
        }
    }

    /// Insert or replace one unknown enumerable property without shadowing known fields.
    pub fn insert_additional_property(
        &mut self,
        key: String,
        value: CurrentUserValue,
    ) -> Result<Option<CurrentUserValue>, CurrentUserAdditionalPropertyError> {
        // reject each source-declared field before mutating dynamic state
        if let Some(error) = current_user_known_property(&key) {
            return Err(error);
        }
        Ok(self.additional_properties.insert(key, value))
    }

    /// Borrow all validated unknown enumerable properties.
    pub const fn additional_properties(&self) -> &BTreeMap<String, CurrentUserValue> {
        &self.additional_properties
    }
}

/// Classify the five exact source-declared CurrentUser property names.
fn current_user_known_property(key: &str) -> Option<CurrentUserAdditionalPropertyError> {
    match key {
        "app_metadata" => Some(CurrentUserAdditionalPropertyError::AppMetadata),
        "favoriteRouteIds" => Some(CurrentUserAdditionalPropertyError::FavoriteRouteIds),
        "supporter" => Some(CurrentUserAdditionalPropertyError::Supporter),
        "user_id" => Some(CurrentUserAdditionalPropertyError::UserId),
        "user_metadata" => Some(CurrentUserAdditionalPropertyError::UserMetadata),
        _ => None,
    }
}

/// Preserve the exact mutable user update surface.
#[derive(Clone, Debug, PartialEq)]
pub struct UserUpdatePayload {
    pub app_metadata: OptionalProperty<AppMetadata>,
    pub favorite_route_ids: OptionalProperty<Vec<String>>,
}

/// Preserve account-deletion acknowledgement presence independently of false.
#[derive(Clone, Debug, PartialEq)]
pub struct AccountDeletionPayload {
    pub confirmation: String,
    pub continuing_billing_acknowledged: OptionalProperty<bool>,
}

/// Preserve the only successful deletion status literal.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum AccountDeletionStatus {
    Complete,
}

impl AccountDeletionStatus {
    /// Return the exact TypeScript wire literal.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Complete => "complete",
        }
    }

    /// Parse only the exact TypeScript wire literal.
    pub fn from_wire(input: &str) -> Option<Self> {
        match input {
            "complete" => Some(Self::Complete),
            _ => None,
        }
    }
}

/// Preserve the typed account-deletion completion envelope.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct AccountDeletionResult {
    pub status: AccountDeletionStatus,
}
`;
}

// generate Rust from the canonical TypeScript source or one mutation fixture
export function generateUserContract({ sourceText } = {}) {
  const canonical = sourceText ?? fs.readFileSync(DEFAULT_SOURCE, "utf8");
  const contract = extractContract(canonical);
  return formatRust(
    renderContract(
      sha256(Buffer.from(canonical)),
      sha256(JSON.stringify(contract))
    )
  );
}

// execute one explicit drift check, stdout render, or atomic write
function main(args) {
  const mode = args[0] ?? "--check";
  // reject ambiguous or unsupported commands
  if (args.length > 1 || !["--check", "--stdout", "--write"].includes(mode)) {
    throw new UserContractGenerationError(
      "usage: generate-user-contract.mjs [--check|--stdout|--write]"
    );
  }
  const source = generateUserContract();
  // print without repository mutation
  if (mode === "--stdout") {
    process.stdout.write(source);
    return;
  }
  // refuse absent or stale generated state
  if (mode === "--check") {
    if (
      !fs.existsSync(DEFAULT_OUTPUT) ||
      fs.readFileSync(DEFAULT_OUTPUT, "utf8") !== source
    ) {
      throw new UserContractGenerationError(
        "user contract is stale; run generate-user-contract.mjs --write"
      );
    }
  } else {
    const temporary = `${DEFAULT_OUTPUT}.${process.pid}.tmp`;
    fs.writeFileSync(temporary, source, { flag: "wx" });
    fs.renameSync(temporary, DEFAULT_OUTPUT);
  }
  process.stdout.write(
    `Rust user contract ${mode === "--check" ? "is current" : `wrote ${path.basename(DEFAULT_OUTPUT)}`}\n`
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
    process.stderr.write(`generate-user-contract: ${message}\n`);
    process.exitCode = 1;
  }
}
