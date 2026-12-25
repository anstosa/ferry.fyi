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
const DEFAULT_USER_SOURCE = path.join(
  REPOSITORY_ROOT,
  "shared/contracts/user.ts"
);
const DEFAULT_SUPPORTER_SOURCE = path.join(
  REPOSITORY_ROOT,
  "shared/contracts/supporter.ts"
);
const DEFAULT_JSON_SOURCE = path.join(
  REPOSITORY_ROOT,
  "shared/contracts/json.ts"
);
const DEFAULT_OUTPUT = path.join(
  REPOSITORY_ROOT,
  "rust/src/api/user_read_generated.rs"
);

// report one closed user contract error
class UserReadGenerationError extends Error {
  constructor(message) {
    super(message);
    this.name = "UserReadGenerationError";
  }
}

// hash canonical source or validated schema bytes
function sha256(value) {
  return crypto.createHash("sha256").update(value).digest("hex");
}

// normalize source type text without erasing syntax
function normalizedTypeText(node) {
  return node.getText().replace(/\s+/g, " ").trim();
}

// collect one uniquely named declaration from admitted roots
function declaration(sourceFiles, name, predicate) {
  const matches = sourceFiles.flatMap((sourceFile) =>
    sourceFile.statements.filter(
      (statement) => predicate(statement) && statement.name?.text === name
    )
  );
  // reject missing, merged, or non-exported contract declarations
  if (matches.length !== 1) {
    throw new UserReadGenerationError(
      `${name}: expected one admitted declaration`
    );
  }
  if (
    !matches[0].modifiers?.some(
      (modifier) => modifier.kind === ts.SyntaxKind.ExportKeyword
    )
  ) {
    throw new UserReadGenerationError(
      `${name}: canonical declaration must remain exported`
    );
  }
  return matches[0];
}

// validate one closed string literal alias
function literalAlias(sourceFiles, name, expected) {
  const node = declaration(sourceFiles, name, ts.isTypeAliasDeclaration);
  // require an exact literal union
  if (!ts.isUnionTypeNode(node.type)) {
    throw new UserReadGenerationError(`${name}: expected a literal union`);
  }
  const values = node.type.types.map((member) => {
    // reject widened alias members
    if (!ts.isLiteralTypeNode(member) || !ts.isStringLiteral(member.literal)) {
      throw new UserReadGenerationError(`${name}: expected string literals`);
    }
    return member.literal.text;
  });
  // reject missing, reordered, or new literals
  if (values.join(",") !== expected.join(",")) {
    throw new UserReadGenerationError(
      `${name}: expected ${expected.join(",")}; received ${values.join(",")}`
    );
  }
  return values;
}

// return one interface's named property signatures
function interfaceProperties(sourceFiles, name) {
  const node = declaration(sourceFiles, name, ts.isInterfaceDeclaration);
  // the reviewed projection cannot omit inherited or generic properties
  if (node.heritageClauses?.length || node.typeParameters?.length) {
    throw new UserReadGenerationError(
      `${name}: unexpected heritage or generics`
    );
  }
  const properties = new Map();
  let indexSignature;
  // classify every interface member
  for (const member of node.members) {
    // preserve the reviewed CurrentUser string index signature
    if (ts.isIndexSignatureDeclaration(member)) {
      if (
        indexSignature ||
        member.parameters.length !== 1 ||
        member.parameters[0].type?.kind !== ts.SyntaxKind.StringKeyword ||
        !member.type
      ) {
        throw new UserReadGenerationError(
          `${name}: expected a single string index signature`
        );
      }
      indexSignature = normalizedTypeText(member.type);
      continue;
    }
    // reject methods, computed fields, and untyped members
    if (
      !ts.isPropertySignature(member) ||
      !member.type ||
      !ts.isIdentifier(member.name)
    ) {
      throw new UserReadGenerationError(`${name}: unsupported member`);
    }
    properties.set(member.name.text, {
      optional: member.questionToken !== undefined,
      type: normalizedTypeText(member.type),
    });
  }
  return { indexSignature, properties };
}

// require one interface to retain every reviewed field
function validateInterface(sourceFiles, name, expected, expectedIndex) {
  const { indexSignature, properties } = interfaceProperties(sourceFiles, name);
  const actualNames = [...properties.keys()].sort();
  const expectedNames = Object.keys(expected).sort();
  // reject public field widening or omission
  if (actualNames.join(",") !== expectedNames.join(",")) {
    throw new UserReadGenerationError(
      `${name}: expected fields ${expectedNames.join(",")}; received ${actualNames.join(",")}`
    );
  }
  // preserve each field's optionality and exact source type
  for (const [field, descriptor] of Object.entries(expected)) {
    const actual = properties.get(field);
    if (
      actual.optional !== descriptor.optional ||
      actual.type !== descriptor.type
    ) {
      throw new UserReadGenerationError(
        `${name}.${field}: expected ${descriptor.optional ? "optional " : "required "}${descriptor.type}; received ${actual.optional ? "optional " : "required "}${actual.type}`
      );
    }
  }
  // retain or reject the reviewed index signature explicitly
  if (indexSignature !== expectedIndex) {
    throw new UserReadGenerationError(
      `${name}: unexpected index signature ${indexSignature ?? "none"}`
    );
  }
  return Object.fromEntries([...properties.entries()].sort());
}

// resolve only a single unqualified compiler-bound type declaration
function referenceDeclaration(checker, node) {
  if (
    !node ||
    !ts.isTypeReferenceNode(node) ||
    !ts.isIdentifier(node.typeName)
  ) {
    return undefined;
  }
  const origin = checker.getSymbolAtLocation(node.typeName);
  // import aliases must be proven against their final declarations
  const target =
    origin && origin.flags & ts.SymbolFlags.Alias
      ? checker.getAliasedSymbol(origin)
      : origin;
  const declarations = target?.declarations;
  return declarations?.length === 1 ? declarations[0] : undefined;
}

// certify the exact algebra emitted by the Rust recursive JSON model
function validateJsonGraph(jsonFile, checker) {
  const scalar = declaration(
    [jsonFile],
    "JsonScalar",
    ts.isTypeAliasDeclaration
  );
  const value = declaration([jsonFile], "JsonValue", ts.isTypeAliasDeclaration);
  const object = declaration(
    [jsonFile],
    "JsonObject",
    ts.isInterfaceDeclaration
  );
  const scalarKinds = new Set(
    ts.isUnionTypeNode(scalar.type)
      ? scalar.type.types.map((part) =>
          ts.isLiteralTypeNode(part) ? part.literal.kind : part.kind
        )
      : []
  );
  // require the four unboxed JSON scalar branches without any widening
  if (
    scalar.typeParameters?.length ||
    !ts.isUnionTypeNode(scalar.type) ||
    scalar.type.types.length !== 4 ||
    [
      ts.SyntaxKind.BooleanKeyword,
      ts.SyntaxKind.NullKeyword,
      ts.SyntaxKind.NumberKeyword,
      ts.SyntaxKind.StringKeyword,
    ].some((kind) => !scalarKinds.has(kind))
  ) {
    throw new UserReadGenerationError(
      "JsonScalar: expected boolean, null, number and string"
    );
  }
  // resolve recursive array and object edges rather than comparing type name text
  const branches = ts.isUnionTypeNode(value.type) ? value.type.types : [];
  if (
    value.typeParameters?.length ||
    branches.length !== 3 ||
    !branches.some((part) => referenceDeclaration(checker, part) === scalar) ||
    !branches.some((part) => referenceDeclaration(checker, part) === object) ||
    !branches.some(
      (part) =>
        ts.isArrayTypeNode(part) &&
        referenceDeclaration(checker, part.elementType) === value
    )
  ) {
    throw new UserReadGenerationError(
      "JsonValue: expected JsonScalar, JsonValue[] and JsonObject"
    );
  }
  const [member] = object.members;
  // the map admits arbitrary string keys but never a wider value type
  if (
    object.typeParameters?.length ||
    object.heritageClauses?.length ||
    object.members.length !== 1 ||
    !ts.isIndexSignatureDeclaration(member) ||
    member.parameters.length !== 1 ||
    member.parameters[0].type?.kind !== ts.SyntaxKind.StringKeyword ||
    referenceDeclaration(checker, member.type) !== value
  ) {
    throw new UserReadGenerationError(
      "JsonObject: expected one string index to JsonValue"
    );
  }
  return { scalar, value, object };
}

// require the emitted map and imported user metadata to use canonical providers
function validateUserAliases(
  userFile,
  checker,
  program,
  jsonObject,
  alertChannel
) {
  const metadata = declaration(
    [userFile],
    "UserMetadata",
    ts.isTypeAliasDeclaration
  );
  const subscriptions = declaration(
    [userFile],
    "AlertSubscriptions",
    ts.isTypeAliasDeclaration
  );
  if (
    metadata.typeParameters?.length ||
    referenceDeclaration(checker, metadata.type) !== jsonObject
  ) {
    throw new UserReadGenerationError(
      "UserMetadata: expected canonical JsonObject"
    );
  }
  const record = referenceDeclaration(checker, subscriptions.type);
  const args = ts.isTypeReferenceNode(subscriptions.type)
    ? subscriptions.type.typeArguments
    : undefined;
  const [key, item] = args ?? [];
  if (
    subscriptions.typeParameters?.length ||
    record?.name?.text !== "Record" ||
    !program.isSourceFileDefaultLibrary(record.getSourceFile()) ||
    args?.length !== 2 ||
    key.kind !== ts.SyntaxKind.StringKeyword ||
    !ts.isArrayTypeNode(item) ||
    referenceDeclaration(checker, item.elementType) !== alertChannel
  ) {
    throw new UserReadGenerationError(
      "AlertSubscriptions: expected built-in Record<string, AlertSubscriptionChannel[]>"
    );
  }
  return { metadata, subscriptions };
}

// reject same-spelled type references that resolve outside the validated graph
function validateReferenceOrigins(checker, nodes, targets) {
  // walk property types, array members, and the declared open index union
  function visit(node) {
    if (ts.isTypeReferenceNode(node)) {
      const name = ts.isIdentifier(node.typeName) ? node.typeName.text : "";
      if (
        !targets.has(name) ||
        referenceDeclaration(checker, node) !== targets.get(name)
      ) {
        throw new UserReadGenerationError(
          `unadmitted user reference ${node.getText()}`
        );
      }
    }
    ts.forEachChild(node, visit);
  }
  for (const node of nodes) visit(node);
}

// compile and validate the reachable current-user graph
function buildSchema({ jsonPath, supporterPath, userPath }) {
  const program = ts.createProgram([jsonPath, supporterPath, userPath], {
    module: ts.ModuleKind.ESNext,
    moduleResolution: ts.ModuleResolutionKind.Bundler,
    noEmit: true,
    strict: true,
    target: ts.ScriptTarget.ES2022,
  });
  const diagnostics = ts.getPreEmitDiagnostics(program);
  // reject compiler-invalid canonical input
  if (diagnostics.length > 0) {
    throw new UserReadGenerationError(
      `typescript compiler rejected user contracts:\n${diagnostics
        .map((diagnostic) =>
          ts.flattenDiagnosticMessageText(diagnostic.messageText, "\n")
        )
        .join("\n")}`
    );
  }
  const sourceFiles = [jsonPath, supporterPath, userPath].map((sourcePath) =>
    program.getSourceFile(sourcePath)
  );
  // require every exact compiler root
  if (sourceFiles.some((sourceFile) => sourceFile === undefined)) {
    throw new UserReadGenerationError("compiler did not load all user roots");
  }
  const [jsonFile, supporterFile, userFile] = sourceFiles;
  const checker = program.getTypeChecker();
  const { object, value } = validateJsonGraph(jsonFile, checker);
  const alertChannel = declaration(
    [userFile],
    "AlertSubscriptionChannel",
    ts.isTypeAliasDeclaration
  );
  const { metadata, subscriptions } = validateUserAliases(
    userFile,
    checker,
    program,
    object,
    alertChannel
  );
  const alertChannels = literalAlias(sourceFiles, "AlertSubscriptionChannel", [
    "cancellations",
    "delays",
    "sailing-updates",
    "service-alerts",
    "wait-times",
  ]);
  const lifecycleStates = literalAlias(sourceFiles, "SupporterLifecycleState", [
    "active",
    "billing-issue",
    "cancelled-active",
    "expired",
    "grace",
    "none",
    "refunded",
    "revoked",
    "unknown-inactive",
  ]);
  const alertRule = validateInterface(
    sourceFiles,
    "AlertRule",
    {
      channels: { optional: false, type: "AlertSubscriptionChannel[]" },
      date: { optional: true, type: "string" },
      daysOfWeek: { optional: false, type: "number[]" },
      enabled: { optional: true, type: "boolean" },
      endTime: { optional: false, type: "string" },
      id: { optional: false, type: "string" },
      nickname: { optional: true, type: "string" },
      routeKey: { optional: false, type: "string" },
      startTime: { optional: false, type: "string" },
      terminalIds: { optional: false, type: "string[]" },
    },
    undefined
  );
  const appMetadata = validateInterface(
    sourceFiles,
    "AppMetadata",
    {
      alertRules: { optional: true, type: "AlertRule[]" },
      alertSubscriptions: { optional: true, type: "AlertSubscriptions" },
      emailImportedTickets: { optional: true, type: "string[]" },
      fcmToken: { optional: true, type: "string | null" },
      subscribedTerminals: { optional: true, type: "string[]" },
      tickets: { optional: true, type: "string[]" },
    },
    undefined
  );
  const supporterSummary = validateInterface(
    sourceFiles,
    "SupporterSummary",
    {
      active: { optional: false, type: "boolean" },
      activeUntil: { optional: false, type: "string | null" },
      adsEnabled: { optional: false, type: "boolean" },
      lifecycleState: {
        optional: false,
        type: "SupporterLifecycleState",
      },
      resolved: { optional: false, type: "boolean" },
      revision: { optional: false, type: "string" },
    },
    undefined
  );
  const currentUser = validateInterface(
    sourceFiles,
    "CurrentUser",
    {
      app_metadata: { optional: true, type: "AppMetadata" },
      favoriteRouteIds: { optional: true, type: "string[]" },
      supporter: { optional: true, type: "SupporterSummary" },
      user_id: { optional: true, type: "string" },
      user_metadata: { optional: true, type: "UserMetadata" },
    },
    "AppMetadata | JsonValue | string[] | SupporterSummary | undefined"
  );
  const nodes = [
    declaration([userFile], "AlertRule", ts.isInterfaceDeclaration),
    declaration([userFile], "AppMetadata", ts.isInterfaceDeclaration),
    declaration([userFile], "CurrentUser", ts.isInterfaceDeclaration),
    declaration([supporterFile], "SupporterSummary", ts.isInterfaceDeclaration),
  ];
  validateReferenceOrigins(
    checker,
    nodes,
    new Map([
      ...nodes.map((node) => [node.name.text, node]),
      ["AlertSubscriptionChannel", alertChannel],
      ["AlertSubscriptions", subscriptions],
      ["JsonValue", value],
      [
        "SupporterLifecycleState",
        declaration(
          [supporterFile],
          "SupporterLifecycleState",
          ts.isTypeAliasDeclaration
        ),
      ],
      ["UserMetadata", metadata],
    ])
  );
  return {
    alertChannels,
    alertRule,
    alertSubscriptions: "Record<string, AlertSubscriptionChannel[]>",
    appMetadata,
    currentUser,
    jsonGraph: [
      "JsonScalar:boolean|null|number|string",
      "JsonValue:JsonScalar|JsonValue[]|JsonObject",
      "JsonObject:string->JsonValue",
    ],
    lifecycleStates,
    supporterSummary,
  };
}

// render the validated current-user graph
function renderSchema(schema, sourceHash) {
  return `// @generated by rust/src/api/user_read_contract_generator.mjs; do not edit.

extern crate alloc;

use alloc::{collections::BTreeMap, string::String, vec::Vec};

pub use crate::contract::generated_alert_subscriptions::AlertSubscriptionChannel;
pub use crate::contract::generated_seo::{JsonObject, JsonValue};
pub use crate::contract::generated_supporter::{SupporterLifecycleState, SupporterSummary};

pub const USER_READ_SCHEMA_SHA256: &str = ${JSON.stringify(sha256(JSON.stringify(schema)))};
pub const USER_READ_SOURCE_SHA256: &str = ${JSON.stringify(sourceHash)};

pub type AlertSubscriptions = BTreeMap<String, Vec<AlertSubscriptionChannel>>;

#[derive(Clone, Debug, PartialEq)]
pub struct AlertRule {
    pub channels: Vec<AlertSubscriptionChannel>,
    pub date: Option<String>,
    pub days_of_week: Vec<f64>,
    pub enabled: Option<bool>,
    pub end_time: String,
    pub id: String,
    pub nickname: Option<String>,
    pub route_key: String,
    pub start_time: String,
    pub terminal_ids: Vec<String>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct AppMetadata {
    pub alert_rules: Option<Vec<AlertRule>>,
    pub alert_subscriptions: Option<AlertSubscriptions>,
    pub tickets: Option<Vec<String>>,
    pub email_imported_tickets: Option<Vec<String>>,
    pub subscribed_terminals: Option<Vec<String>>,
    pub fcm_token: Option<Option<String>>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct CurrentUser {
    pub app_metadata: Option<AppMetadata>,
    pub favorite_route_ids: Option<Vec<String>>,
    pub supporter: Option<SupporterSummary>,
    pub user_id: Option<String>,
    pub user_metadata: Option<JsonObject>,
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
    throw new UserReadGenerationError(
      `rustfmt failed: ${result.error.message}`
    );
  }
  // reject invalid emitted Rust
  if (result.status !== 0) {
    throw new UserReadGenerationError(
      `rustfmt rejected generated user contract: ${result.stderr.trim()}`
    );
  }
  return result.stdout;
}

// generate the canonical current-user contract
export function generateUserReadContractSource({
  jsonPath = DEFAULT_JSON_SOURCE,
  supporterPath = DEFAULT_SUPPORTER_SOURCE,
  userPath = DEFAULT_USER_SOURCE,
} = {}) {
  const paths = {
    jsonPath: path.resolve(jsonPath),
    supporterPath: path.resolve(supporterPath),
    userPath: path.resolve(userPath),
  };
  const sourceHash = sha256(
    [paths.jsonPath, paths.supporterPath, paths.userPath]
      .map((sourcePath) => fs.readFileSync(sourcePath))
      .join("\n")
  );
  return formatRust(renderSchema(buildSchema(paths), sourceHash));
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
  throw new UserReadGenerationError(
    "usage: node rust/src/api/user_read_contract_generator.mjs [--check|--stdout|--write]"
  );
}

// execute one generator command
function main(argv) {
  const mode = parseMode(argv);
  const source = generateUserReadContractSource();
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
    throw new UserReadGenerationError(
      "generated user read contract is stale; run with --write"
    );
  }
  process.stdout.write("generated user read contract is current\n");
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
    process.stderr.write(`user-read-contract: ${message}\n`);
    process.exitCode = 1;
  }
}
