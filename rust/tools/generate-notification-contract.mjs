// Generate the dependency-free Rust notification data contract.
import { createHash } from "node:crypto";
import { spawnSync } from "node:child_process";
import fs from "node:fs";
import path from "node:path";
import process from "node:process";
import { fileURLToPath } from "node:url";

import ts from "typescript";

const sourcePath = "shared/contracts/notifications.ts";
const outputPath = "rust/src/contract/generated_notifications.rs";
const root = fileURLToPath(new URL("../..", import.meta.url));

// bound the supported schema to the reviewed notification exports
export const NOTIFICATION_DATA_NAMES = [
  "NOTIFICATION_ACCOUNT_DEVICE_LIMIT",
  "NOTIFICATION_ACCOUNT_IDLE_MS",
  "NOTIFICATION_ANONYMOUS_IDLE_MS",
  "NOTIFICATION_CAPABILITY_HEADER",
  "NOTIFICATION_MAX_BODY_BYTES",
  "NOTIFICATION_PATHS",
  "NOTIFICATION_PROOF_LIFETIME_MS",
  "NOTIFICATION_REGISTRATION_PROOF_TYPE",
  "NOTIFICATION_TARGET_MAX_LENGTH",
  "NOTIFICATION_TRIP_MAX_LIFETIME_MS",
  "NotificationBindingRequest",
  "NotificationChallengeRequest",
  "NotificationChallengeResponse",
  "NotificationConfirmRequest",
  "NotificationCrossingPhase",
  "NotificationErrorResponse",
  "NotificationInstallationResponse",
  "NotificationPlatform",
  "NotificationProofFailureResponse",
  "NotificationReadyInstallation",
  "NotificationRefreshRequest",
  "NotificationRequestError",
  "NotificationTargetKind",
  "NotificationTokenRevisionRequest",
  "NotificationTripHint",
  "NotificationTripRequest",
  "NotificationTripResponse",
  "NotificationTripState",
  "NotificationTripStopRequest"
];

const notificationParents = new Map([
  ["NotificationRefreshRequest", "NotificationTokenRevisionRequest"],
  ["NotificationTripRequest", "NotificationTripHint"],
  ["NotificationProofFailureResponse", "NotificationErrorResponse"]
]);

// fail closed on syntax outside the notification schema
function requireShape(condition, label) {
  // keep diagnostics tied to a declaration
  if (!condition)
    throw new Error(label + ": unsupported notification contract shape");
}

// map reviewed JSON key names to rust field names
function snake(name) {
  return name.replace(/[A-Z]/gu, (character) => "_" + character.toLowerCase());
}

// map literal wire values to rust variant names
function variant(value) {
  requireShape(/^[a-z][a-z0-9]*(?:[-_][a-z0-9]+)*$/u.test(value), value);
  return value.replace(
    /(^|[-_])([a-z0-9])/gu,
    (_match, _separator, character) => character.toUpperCase()
  );
}

// escape printable ascii literals for rust
function quote(value) {
  requireShape(typeof value === "string" && /^[ -~]*$/u.test(value), "literal");
  return JSON.stringify(value);
}

// read only plain named property fields
function property(member) {
  requireShape(
    ts.isPropertySignature(member) &&
      ts.isIdentifier(member.name) &&
      member.type,
    "property"
  );
  return member.name.text;
}

// read one string literal type
function literal(type) {
  requireShape(
    ts.isLiteralTypeNode(type) && ts.isStringLiteral(type.literal),
    "literal type"
  );
  return type.literal.text;
}

// read and validate the exported AST without executing it
function declarations(sourceText) {
  const options = { noEmit: true, skipLibCheck: true, strict: true, types: [] };
  const host = ts.createCompilerHost(options);
  const original = host.getSourceFile.bind(host);
  // replace only the canonical compiler input
  host.getSourceFile = (file, version, onError, fresh) =>
    file === sourcePath
      ? ts.createSourceFile(file, sourceText, version, true)
      : original(file, version, onError, fresh);
  const program = ts.createProgram([sourcePath], options, host);
  const source = program.getSourceFile(sourcePath);
  requireShape(
    source && ts.getPreEmitDiagnostics(program).length === 0,
    "invalid TypeScript schema"
  );
  const result = new Map();
  // admit only exported type declarations and constants
  for (const statement of source.statements) {
    requireShape(
      statement.modifiers?.some(
        ({ kind }) => kind === ts.SyntaxKind.ExportKeyword
      ),
      "export"
    );
    // record a named interface or type alias
    if (
      ts.isInterfaceDeclaration(statement) ||
      ts.isTypeAliasDeclaration(statement)
    ) {
      const name = statement.name.text;
      const parent = notificationParents.get(name);
      const clauses = statement.heritageClauses;
      const heritage = clauses?.[0]?.types[0];
      requireShape(
        !statement.typeParameters &&
          !result.has(name) &&
          (parent === undefined
            ? clauses === undefined
            : ts.isInterfaceDeclaration(statement) &&
              clauses?.length === 1 &&
              clauses[0].token === ts.SyntaxKind.ExtendsKeyword &&
              clauses[0].types.length === 1 &&
              heritage?.expression.getText() === parent &&
              !heritage.typeArguments),
        name
      );
      result.set(statement.name.text, statement);
      continue;
    }
    requireShape(
      ts.isVariableStatement(statement) &&
        statement.declarationList.flags & ts.NodeFlags.Const,
      "constant"
    );
    // reject multiple, uninitialized, or destructured declarations
    const [entry, extra] = statement.declarationList.declarations;
    requireShape(
      !extra &&
        ts.isIdentifier(entry.name) &&
        entry.initializer &&
        !result.has(entry.name.text),
      "constant"
    );
    result.set(entry.name.text, entry);
  }
  requireShape(
    result.size === NOTIFICATION_DATA_NAMES.length &&
      NOTIFICATION_DATA_NAMES.every((name) => result.has(name)),
    "exports"
  );
  return result;
}

// fold the supported numeric bounds and const references
function scalar(node, values) {
  // translate literal values without interpreting arbitrary code
  if (ts.isStringLiteral(node)) return node.text;
  // accept finite exact integer bounds
  if (ts.isNumericLiteral(node)) return Number(node.text);
  // resolve references to previously declared limits
  if (ts.isIdentifier(node) && typeof values.get(node.text) === "number")
    return values.get(node.text);
  // fold unit conversions in the shared constants
  if (
    ts.isBinaryExpression(node) &&
    node.operatorToken.kind === ts.SyntaxKind.AsteriskToken
  ) {
    return scalar(node.left, values) * scalar(node.right, values);
  }
  throw new Error("unsupported notification constant: " + node.getText());
}

// render canonical string enum wire conversions
function renderEnum(name, values) {
  const variants = values.map(variant);
  requireShape(new Set(variants).size === variants.length, name);
  return [
    "#[derive(Clone, Copy, Debug, Eq, PartialEq)]",
    "pub enum " + name + " { " + variants.join(", ") + " }",
    "impl " + name + " {",
    "/// return the exact shared wire value",
    "pub const fn as_str(self) -> &'static str { match self {",
    ...values.map(
      (value, index) => "Self::" + variants[index] + " => " + quote(value) + ","
    ),
    "} }",
    "/// recognize only a canonical wire value",
    "pub fn parse(value: &str) -> Option<Self> { match value {",
    ...values.map(
      (value, index) =>
        quote(value) + " => Some(Self::" + variants[index] + "),"
    ),
    "_ => None } }",
    "}"
  ].join("\n");
}

// resolve one primitive, named type, or literal field carrier
function fieldType(owner, member, schema, helpers) {
  const name = property(member);
  const { type } = member;
  let resolved;
  // use the existing revision and timestamp integer domains
  if (type.kind === ts.SyntaxKind.NumberKeyword)
    resolved = name.endsWith("Revision") ? "i32" : "u64";
  // translate scalar fields
  else if (type.kind === ts.SyntaxKind.StringKeyword) resolved = "String";
  else if (type.kind === ts.SyntaxKind.BooleanKeyword) resolved = "bool";
  // preserve reviewed named references
  else if (
    ts.isTypeReferenceNode(type) &&
    !type.typeArguments &&
    schema.has(type.typeName.getText())
  )
    resolved = type.typeName.getText();
  // retain closed literal fields as wire enums
  else {
    resolved = owner + name[0].toUpperCase() + name.slice(1);
    const values = ts.isUnionTypeNode(type)
      ? type.types.map(literal)
      : [literal(type)];
    helpers.push(renderEnum(resolved, values));
  }
  return (
    snake(name) +
    ": " +
    (member.questionToken ? "Option<" + resolved + ">" : resolved)
  );
}

// find the exact required status discriminator for a response branch
function discriminator(members) {
  const matches = members.filter((member) => property(member) === "status");
  requireShape(
    matches.length === 1 && !matches[0].questionToken,
    "response discriminator"
  );
  return literal(matches[0].type);
}

// render struct data and tagged response unions
function renderType(name, declaration, schema) {
  const helpers = [];
  const derive = "#[derive(Clone, Debug, Eq, PartialEq)]\n";
  // translate exact interface fields and literal statuses
  if (ts.isInterfaceDeclaration(declaration)) {
    const parentName = notificationParents.get(name);
    const parent = parentName && schema.get(parentName);
    const members = new Map();
    // inherit only the direct reviewed scalar fields
    if (parent) {
      requireShape(ts.isInterfaceDeclaration(parent), parentName);
      for (const member of parent.members) {
        members.set(property(member), member);
      }
    }
    // the compiler has already verified any field narrowing
    for (const member of declaration.members) {
      members.set(property(member), member);
    }
    const fields = [...members.values()].map(
      (member) => "pub " + fieldType(name, member, schema, helpers)
    );
    return [
      derive + "pub struct " + name + " { " + fields.join(", ") + " }",
      ...helpers
    ].join("\n");
  }
  requireShape(ts.isTypeAliasDeclaration(declaration), name);
  const branches = ts.isUnionTypeNode(declaration.type)
    ? declaration.type.types
    : [declaration.type];
  // emit a closed enum for literal vocabulary
  if (branches.every(ts.isLiteralTypeNode))
    return renderEnum(name, branches.map(literal));
  const variants = new Set();
  // derive variant names from the status of the original branch
  const rows = branches.map((branch) => {
    // preserve a named data branch as a typed variant payload
    if (ts.isTypeReferenceNode(branch) && !branch.typeArguments) {
      const referenced = branch.typeName.getText();
      const target = schema.get(referenced);
      requireShape(target && ts.isInterfaceDeclaration(target), referenced);
      const status = discriminator(target.members);
      const tag = variant(status);
      requireShape(!variants.has(tag), name);
      variants.add(tag);
      return {
        declaration: tag + "(" + referenced + ")",
        pattern: tag + "(_)",
        status
      };
    }
    requireShape(ts.isTypeLiteralNode(branch), name);
    const status = discriminator(branch.members);
    const tag = variant(status);
    requireShape(!variants.has(tag), name);
    variants.add(tag);
    const fields = branch.members
      .filter((member) => property(member) !== "status")
      .map((member) => fieldType(name + tag, member, schema, helpers));
    return {
      declaration:
        fields.length === 0 ? tag : tag + " { " + fields.join(", ") + " }",
      pattern: fields.length === 0 ? tag : tag + " { .. }",
      status
    };
  });
  return [
    derive +
      "pub enum " +
      name +
      " { " +
      rows.map(({ declaration }) => declaration).join(", ") +
      " }",
    "impl " + name + " {",
    "/// return the exact response discriminator",
    "pub const fn status(&self) -> &'static str { match self {",
    ...rows.map(
      ({ pattern, status }) => "Self::" + pattern + " => " + quote(status) + ","
    ),
    "} }",
    "}",
    ...helpers
  ].join("\n");
}

// render literal constants and the fixed path object
function renderConstant(name, node, values) {
  // retain typed fields for the const object
  if (ts.isAsExpression(node) && node.type.getText() === "const") {
    requireShape(
      name === "NOTIFICATION_PATHS" &&
        ts.isObjectLiteralExpression(node.expression),
      name
    );
    const fields = node.expression.properties.map((entry) => {
      requireShape(
        ts.isPropertyAssignment(entry) &&
          ts.isIdentifier(entry.name) &&
          ts.isStringLiteral(entry.initializer),
        name
      );
      return [snake(entry.name.text), quote(entry.initializer.text)];
    });
    return [
      "pub const " +
        name +
        ": NotificationPaths = NotificationPaths { " +
        fields.map(([field, value]) => field + ": " + value).join(", ") +
        " };",
      "#[derive(Clone, Copy, Debug, Eq, PartialEq)]",
      "pub struct NotificationPaths { " +
        fields.map(([field]) => "pub " + field + ": &'static str").join(", ") +
        " }"
    ].join("\n");
  }
  const value = scalar(node, values);
  values.set(name, value);
  // emit string values without evaluating them
  if (typeof value === "string")
    return "pub const " + name + ": &str = " + quote(value) + ";";
  requireShape(Number.isSafeInteger(value) && value >= 0, name);
  return "pub const " + name + ": u64 = " + value + ";";
}

// render rust from the checked canonical source
export function generateNotificationContract(
  sourceText = fs.readFileSync(path.join(root, sourcePath), "utf8")
) {
  const schema = declarations(sourceText);
  const values = new Map();
  const fingerprint = createHash("sha256").update(sourceText).digest("hex");
  const sections = [...schema].map(([name, declaration]) => {
    const body = ts.isVariableDeclaration(declaration)
      ? renderConstant(name, declaration.initializer, values)
      : renderType(name, declaration, schema);
    return "// Source binding: " + sourcePath + "#" + name + "\n" + body;
  });
  const text =
    [
      "// @generated by rust/tools/generate-notification-contract.mjs; do not edit.",
      "pub const NOTIFICATION_SOURCE_SHA256: &str = " +
        quote(fingerprint) +
        ";",
      ...sections
    ].join("\n\n") + "\n";
  const formatted = spawnSync(
    "rustfmt",
    ["--edition", "2024", "--emit", "stdout"],
    { input: text, encoding: "utf8" }
  );
  requireShape(formatted.status === 0, "rustfmt");
  return formatted.stdout;
}

// write, check, or print the canonical output
function main(args) {
  const mode = args[0] ?? "--check";
  requireShape(
    args.length <= 1 && ["--check", "--stdout", "--write"].includes(mode),
    "command"
  );
  const output = generateNotificationContract();
  const target = path.join(root, outputPath);
  // stream output for the shared coverage registry
  if (mode === "--stdout") {
    process.stdout.write(output);
    return;
  }
  // write only on explicit regeneration
  if (mode === "--write") {
    const temporary = target + "." + process.pid + ".tmp";
    fs.writeFileSync(temporary, output, { flag: "wx" });
    fs.renameSync(temporary, target);
    // reject any stale generated bytes
  } else if (
    !fs.existsSync(target) ||
    fs.readFileSync(target, "utf8") !== output
  ) {
    throw new Error(
      "notification contract output is stale; run generate-notification-contract.mjs --write"
    );
  }
  process.stdout.write(
    "Rust notification contract " +
      (mode === "--check" ? "is current" : "generated") +
      "\n"
  );
}

// execute only when launched as a command
if (
  process.argv[1] &&
  path.resolve(process.argv[1]) === fileURLToPath(import.meta.url)
) {
  try {
    main(process.argv.slice(2));
  } catch (error) {
    process.stderr.write(error.message + "\n");
    process.exitCode = 1;
  }
}
