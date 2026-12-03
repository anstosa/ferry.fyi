#!/usr/bin/env node

import crypto from "node:crypto";
import { spawnSync } from "node:child_process";
import fs from "node:fs";
import path from "node:path";
import process from "node:process";
import { fileURLToPath } from "node:url";

import ts from "typescript";

const ROOT = path.resolve(
  path.dirname(fileURLToPath(import.meta.url)),
  "../.."
);
const CONTRACT_PATH = path.join(ROOT, "shared/contracts/tickets.ts");
const LIB_PATH = path.join(ROOT, "shared/lib/tickets.ts");
const OUTPUT_PATH = path.join(ROOT, "rust/src/contract/generated_tickets.rs");
const CONTRACT_EXPORTS = new Set([
  "ReservationAccount",
  "Ticket",
  "TICKET_LOOKUP_USER_AGENT_PROFILES",
  "TicketCodeFormat",
  "TicketLookupAdminSettings",
  "TicketLookupUserAgentProfileId",
  "TicketStorage",
]);
const LIB_DATA_EXPORTS = new Set([
  "DisplayTicketInfo",
  "SavedTicketReference",
  "TicketProductKind",
]);
const LIB_CALLABLE_EXPORTS = new Set([
  "expandTicketText",
  "getSavedTicketCode",
  "getSavedTicketLookupId",
  "getTicketDisplayInfo",
  "getTicketLookupId",
  "getTicketProductKind",
  "getWave2GoTicketLookupUrl",
  "parseSavedTicketCode",
  "parseTicketText",
]);

// identify one fail-closed generation error
export class TicketContractGenerationError extends Error {
  // preserve one stable error class for mutation tests
  constructor(message) {
    super(message);
    this.name = "TicketContractGenerationError";
  }
}

// hash exact source or normalized semantic bytes
function sha256(value) {
  return crypto.createHash("sha256").update(value).digest("hex");
}

// normalize source type spelling without weakening its structure
function sourceType(node, sourceFile) {
  return node.getText(sourceFile).replaceAll(/\s+/g, "");
}

// return one static declaration or property name
function nodeName(node, label) {
  // accept only source-stable identifier and string spellings
  if (ts.isIdentifier(node) || ts.isStringLiteral(node)) {
    return node.text;
  }
  throw new TicketContractGenerationError(
    `${label}: computed name is unsupported`
  );
}

// require an explicit exported declaration
function requireExport(node, label) {
  // reject declarations that no longer cross the shared boundary
  if (
    !node.modifiers?.some((item) => item.kind === ts.SyntaxKind.ExportKeyword)
  ) {
    throw new TicketContractGenerationError(`${label}: must be exported`);
  }
}

// collect top-level named data declarations and exported functions
function collect(sourceFile) {
  const interfaces = new Map();
  const aliases = new Map();
  const variables = new Map();
  const functions = new Set();
  // inspect every top-level declaration once
  for (const statement of sourceFile.statements) {
    let target;
    // classify interface declarations
    if (ts.isInterfaceDeclaration(statement)) {
      target = interfaces;
    } else if (ts.isTypeAliasDeclaration(statement)) {
      target = aliases;
    } else if (ts.isFunctionDeclaration(statement)) {
      // retain exported callable names outside the generated-data set
      if (
        statement.name &&
        statement.modifiers?.some(
          (item) => item.kind === ts.SyntaxKind.ExportKeyword
        )
      ) {
        functions.add(statement.name.text);
      }
      continue;
    } else if (ts.isVariableStatement(statement)) {
      // retain each simple variable binding with its export owner
      for (const declaration of statement.declarationList.declarations) {
        // ignore private destructuring outside the classified contract
        if (!ts.isIdentifier(declaration.name)) {
          continue;
        }
        if (variables.has(declaration.name.text)) {
          throw new TicketContractGenerationError(
            `${declaration.name.text}: duplicate variable declaration`
          );
        }
        variables.set(declaration.name.text, { declaration, statement });
      }
      continue;
    } else {
      continue;
    }
    const name = statement.name.text;
    // reject declaration merging and shadowed data ownership
    if (target.has(name)) {
      throw new TicketContractGenerationError(
        `${name}: duplicate data declaration`
      );
    }
    target.set(name, statement);
  }
  return { aliases, functions, interfaces, variables };
}

// create one strict compiler program with in-memory canonical mutations
function createCompiler(contractText, libText) {
  const options = {
    allowJs: false,
    module: ts.ModuleKind.ESNext,
    moduleResolution: ts.ModuleResolutionKind.Bundler,
    noEmit: true,
    resolveJsonModule: true,
    skipLibCheck: true,
    strict: true,
    target: ts.ScriptTarget.ES2022,
  };
  const host = ts.createCompilerHost(options);
  const original = host.getSourceFile.bind(host);
  // replace only the two canonical ticket sources under mutation
  host.getSourceFile = (fileName, languageVersion, onError, fresh) => {
    const resolved = path.resolve(fileName);
    // install the contract mutation at its canonical module identity
    if (resolved === path.resolve(CONTRACT_PATH)) {
      return ts.createSourceFile(
        fileName,
        contractText,
        languageVersion,
        true,
        ts.ScriptKind.TS
      );
    }
    // install the shared library mutation at its canonical module identity
    if (resolved === path.resolve(LIB_PATH)) {
      return ts.createSourceFile(
        fileName,
        libText,
        languageVersion,
        true,
        ts.ScriptKind.TS
      );
    }
    return original(fileName, languageVersion, onError, fresh);
  };
  const program = ts.createProgram([CONTRACT_PATH, LIB_PATH], options, host);
  const diagnostics = ts.getPreEmitDiagnostics(program);
  // reject any mutation that breaks the canonical compiler graph
  if (diagnostics.length > 0) {
    const message = ts.flattenDiagnosticMessageText(
      diagnostics[0].messageText,
      "\n"
    );
    throw new TicketContractGenerationError(
      `typescript compiler rejected ticket contracts: ${message}`
    );
  }
  return {
    checker: program.getTypeChecker(),
    contractFile: program.getSourceFile(CONTRACT_PATH),
    libFile: program.getSourceFile(LIB_PATH),
  };
}

// require one exact closed interface schema
function requireInterface(
  declarations,
  sourceFile,
  name,
  fields,
  heritage = []
) {
  const node = declarations.interfaces.get(name);
  // reject missing or wrong declaration kinds
  if (!node) {
    throw new TicketContractGenerationError(
      `${name}: expected interface declaration`
    );
  }
  requireExport(node, name);
  const actualHeritage = (node.heritageClauses ?? []).flatMap((clause) =>
    clause.types.map((type) => sourceType(type, sourceFile))
  );
  // preserve Partial inheritance and reject hidden bases
  if (JSON.stringify(actualHeritage) !== JSON.stringify(heritage)) {
    throw new TicketContractGenerationError(
      `${name}: expected heritage ${heritage.join(",") || "none"}`
    );
  }
  const actual = new Map();
  // inspect every declared field without admitting methods or indexes
  for (const member of node.members) {
    // keep the generated data contract property-only
    if (!ts.isPropertySignature(member) || !member.type) {
      throw new TicketContractGenerationError(
        `${name}: only typed properties are supported`
      );
    }
    const field = nodeName(member.name, name);
    // reject duplicate property declarations
    if (actual.has(field)) {
      throw new TicketContractGenerationError(
        `${name}.${field}: duplicate property`
      );
    }
    actual.set(field, {
      optional: member.questionToken !== undefined,
      readonly:
        member.modifiers?.some(
          (item) => item.kind === ts.SyntaxKind.ReadonlyKeyword
        ) ?? false,
      type: sourceType(member.type, sourceFile),
    });
  }
  // reject missing, additional, reordered-insensitive schema drift
  if (actual.size !== Object.keys(fields).length) {
    throw new TicketContractGenerationError(`${name}: unexpected field count`);
  }
  // validate every exact canonical field contract
  for (const [field, expected] of Object.entries(fields)) {
    const observed = actual.get(field);
    // fail closed on field, optionality, readonly, or type drift
    if (!observed || JSON.stringify(observed) !== JSON.stringify(expected)) {
      throw new TicketContractGenerationError(
        `${name}.${field}: expected ${JSON.stringify(expected)}`
      );
    }
  }
  return {
    fields: [...actual].map(([field, definition]) => ({
      field,
      ...definition,
    })),
    heritage: actualHeritage,
  };
}

// extract one exact string-literal union
function requireStringUnion(declarations, sourceFile, name, expected) {
  const node = declarations.aliases.get(name);
  // reject missing or wrong declaration kinds
  if (!node || !ts.isUnionTypeNode(node.type)) {
    throw new TicketContractGenerationError(
      `${name}: expected string literal union`
    );
  }
  requireExport(node, name);
  const values = node.type.types.map((type, index) => {
    // accept only exact string literal members
    if (!ts.isLiteralTypeNode(type) || !ts.isStringLiteral(type.literal)) {
      throw new TicketContractGenerationError(
        `${name}[${index}]: expected string literal`
      );
    }
    return type.literal.text;
  });
  // bind exact source order and values
  if (JSON.stringify(values) !== JSON.stringify(expected)) {
    throw new TicketContractGenerationError(`${name}: unexpected literals`);
  }
  return values;
}

// read one required object string property
function objectString(row, name, label) {
  const property = row.properties.find(
    (item) =>
      ts.isPropertyAssignment(item) && nodeName(item.name, label) === name
  );
  // reject missing, shorthand, spread, or computed runtime values
  if (
    !property ||
    !ts.isPropertyAssignment(property) ||
    !ts.isStringLiteral(property.initializer)
  ) {
    throw new TicketContractGenerationError(
      `${label}.${name}: expected string literal`
    );
  }
  return property.initializer.text;
}

// extract the exact const-asserted user-agent profile table
function requireProfiles(declarations) {
  const owner = declarations.variables.get("TICKET_LOOKUP_USER_AGENT_PROFILES");
  // reject missing or private registry ownership
  if (!owner) {
    throw new TicketContractGenerationError(
      "TICKET_LOOKUP_USER_AGENT_PROFILES: missing"
    );
  }
  requireExport(owner.statement, "TICKET_LOOKUP_USER_AGENT_PROFILES");
  const assertion = owner.declaration.initializer;
  // require the source's exact `as const` ownership boundary
  if (
    !assertion ||
    !ts.isAsExpression(assertion) ||
    !ts.isTypeReferenceNode(assertion.type) ||
    !ts.isIdentifier(assertion.type.typeName) ||
    assertion.type.typeName.text !== "const" ||
    !ts.isArrayLiteralExpression(assertion.expression)
  ) {
    throw new TicketContractGenerationError(
      "TICKET_LOOKUP_USER_AGENT_PROFILES: expected array as const"
    );
  }
  const profiles = assertion.expression.elements.map((element, index) => {
    // reject spreads and computed registry rows
    if (!ts.isObjectLiteralExpression(element)) {
      throw new TicketContractGenerationError(
        `TICKET_LOOKUP_USER_AGENT_PROFILES[${index}]: expected object literal`
      );
    }
    // require exactly the three canonical properties
    if (element.properties.length !== 3) {
      throw new TicketContractGenerationError(
        `TICKET_LOOKUP_USER_AGENT_PROFILES[${index}]: unexpected field count`
      );
    }
    return {
      id: objectString(
        element,
        "id",
        `TICKET_LOOKUP_USER_AGENT_PROFILES[${index}]`
      ),
      label: objectString(
        element,
        "label",
        `TICKET_LOOKUP_USER_AGENT_PROFILES[${index}]`
      ),
      userAgent: objectString(
        element,
        "userAgent",
        `TICKET_LOOKUP_USER_AGENT_PROFILES[${index}]`
      ),
    };
  });
  const expected = [
    [
      "identified-contact",
      "Ferry FYI with contact",
      "FerryFYI/1.0 (+https://ferry.fyi; dev@ferry.fyi)",
    ],
    [
      "identified-product",
      "Ferry FYI with product URL",
      "FerryFYI/1.0 (+https://ferry.fyi)",
    ],
    ["identified-minimal", "Ferry FYI minimal", "FerryFYI/1.0"],
  ];
  // preserve exact row order and all wire-facing strings
  if (
    JSON.stringify(
      profiles.map((item) => [item.id, item.label, item.userAgent])
    ) !== JSON.stringify(expected)
  ) {
    throw new TicketContractGenerationError(
      "TICKET_LOOKUP_USER_AGENT_PROFILES: canonical rows changed"
    );
  }
  return profiles;
}

// require the computed profile-ID alias to remain derived from the registry
function requireProfileAlias(declarations, sourceFile) {
  const node = declarations.aliases.get("TicketLookupUserAgentProfileId");
  // reject missing or handwritten profile identity unions
  if (!node) {
    throw new TicketContractGenerationError(
      "TicketLookupUserAgentProfileId: missing"
    );
  }
  requireExport(node, "TicketLookupUserAgentProfileId");
  const exact = sourceType(node.type, sourceFile);
  // bind the exact typeof/indexed-access derivation
  if (exact !== '(typeofTICKET_LOOKUP_USER_AGENT_PROFILES)[number]["id"]') {
    throw new TicketContractGenerationError(
      "TicketLookupUserAgentProfileId: expected exact computed registry ID projection"
    );
  }
  return exact;
}

// require the admin settings nested readonly profile schema
function requireAdminSettings(declarations, sourceFile) {
  const node = declarations.interfaces.get("TicketLookupAdminSettings");
  // reject missing or wrong top-level declaration kinds
  if (!node) {
    throw new TicketContractGenerationError(
      "TicketLookupAdminSettings: expected interface declaration"
    );
  }
  requireExport(node, "TicketLookupAdminSettings");
  const members = new Map(
    node.members.map((member) => [
      nodeName(member.name, "TicketLookupAdminSettings"),
      member,
    ])
  );
  // require exactly the three canonical settings fields
  if (
    members.size !== 3 ||
    !["cacheTtlSeconds", "selectedUserAgentProfile", "userAgentProfiles"].every(
      (name) => members.has(name)
    )
  ) {
    throw new TicketContractGenerationError(
      "TicketLookupAdminSettings: unexpected fields"
    );
  }
  // retain exact scalar settings types
  if (
    sourceType(members.get("cacheTtlSeconds").type, sourceFile) !== "number" ||
    sourceType(members.get("selectedUserAgentProfile").type, sourceFile) !==
      "TicketLookupUserAgentProfileId"
  ) {
    throw new TicketContractGenerationError(
      "TicketLookupAdminSettings: scalar type drift"
    );
  }
  const profiles = members.get("userAgentProfiles").type;
  // require readonly inline object arrays, not widened or aliased substitutes
  if (
    !ts.isTypeOperatorNode(profiles) ||
    profiles.operator !== ts.SyntaxKind.ReadonlyKeyword ||
    !ts.isArrayTypeNode(profiles.type) ||
    !ts.isTypeLiteralNode(profiles.type.elementType)
  ) {
    throw new TicketContractGenerationError(
      "TicketLookupAdminSettings.userAgentProfiles: expected readonly inline object array"
    );
  }
  const shape = new Map();
  // inspect each exact nested registry field
  for (const member of profiles.type.elementType.members) {
    // admit required mutable typed properties only
    if (
      !ts.isPropertySignature(member) ||
      !member.type ||
      member.questionToken ||
      member.modifiers?.length
    ) {
      throw new TicketContractGenerationError(
        "TicketLookupAdminSettings.userAgentProfiles: invalid nested property"
      );
    }
    shape.set(
      nodeName(member.name, "TicketLookupAdminSettings.userAgentProfiles"),
      sourceType(member.type, sourceFile)
    );
  }
  // bind the full nested profile schema
  if (
    JSON.stringify([...shape]) !==
    JSON.stringify([
      ["id", "TicketLookupUserAgentProfileId"],
      ["label", "string"],
      ["userAgent", "string"],
    ])
  ) {
    throw new TicketContractGenerationError(
      "TicketLookupAdminSettings.userAgentProfiles: nested schema drift"
    );
  }
  return {
    fields: [
      {
        field: "cacheTtlSeconds",
        optional: false,
        readonly: false,
        type: "number",
      },
      {
        field: "selectedUserAgentProfile",
        optional: false,
        readonly: false,
        type: "TicketLookupUserAgentProfileId",
      },
      {
        field: "userAgentProfiles",
        optional: false,
        readonly: true,
        type: "inline-profile[]",
      },
    ],
    nestedProfileFields: [...shape].map(([field, type]) => ({ field, type })),
  };
}

// require only the classified data exports from each authority
function requireClosedExports(contract, library) {
  const contractNames = [
    ...[...contract.interfaces.keys()].filter((name) =>
      contract.interfaces
        .get(name)
        .modifiers?.some((item) => item.kind === ts.SyntaxKind.ExportKeyword)
    ),
    ...[...contract.aliases.keys()].filter((name) =>
      contract.aliases
        .get(name)
        .modifiers?.some((item) => item.kind === ts.SyntaxKind.ExportKeyword)
    ),
    ...[...contract.variables]
      .filter(([, owner]) =>
        owner.statement.modifiers?.some(
          (item) => item.kind === ts.SyntaxKind.ExportKeyword
        )
      )
      .map(([name]) => name),
  ];
  // reject new unclassified contract data exports
  if (
    contractNames.length !== CONTRACT_EXPORTS.size ||
    !contractNames.every((name) => CONTRACT_EXPORTS.has(name))
  ) {
    throw new TicketContractGenerationError(
      `contracts/tickets.ts: unclassified data exports ${contractNames.join(",")}`
    );
  }
  const libraryNames = [
    ...[...library.interfaces.keys()].filter((name) =>
      library.interfaces
        .get(name)
        .modifiers?.some((item) => item.kind === ts.SyntaxKind.ExportKeyword)
    ),
    ...[...library.aliases.keys()].filter((name) =>
      library.aliases
        .get(name)
        .modifiers?.some((item) => item.kind === ts.SyntaxKind.ExportKeyword)
    ),
  ];
  // reject new unclassified shared-library data exports while leaving callables manual
  if (
    libraryNames.length !== LIB_DATA_EXPORTS.size ||
    !libraryNames.every((name) => LIB_DATA_EXPORTS.has(name))
  ) {
    throw new TicketContractGenerationError(
      `lib/tickets.ts: unclassified data exports ${libraryNames.join(",")}`
    );
  }
  const callableNames = [];
  // classify every exported variable as an existing callable or reject it as unreviewed data
  for (const [name, owner] of library.variables) {
    // ignore private implementation constants
    if (
      !owner.statement.modifiers?.some(
        (item) => item.kind === ts.SyntaxKind.ExportKeyword
      )
    ) {
      continue;
    }
    // preserve only the reviewed arrow-function callable boundary
    if (
      !LIB_CALLABLE_EXPORTS.has(name) ||
      !owner.declaration.initializer ||
      !ts.isArrowFunction(owner.declaration.initializer)
    ) {
      throw new TicketContractGenerationError(
        `lib/tickets.ts: unclassified exported variable ${name}`
      );
    }
    callableNames.push(name);
  }
  // reject removed callable declarations because that can hide a data/callable reclassification
  if (
    callableNames.length !== LIB_CALLABLE_EXPORTS.size ||
    !callableNames.every((name) => LIB_CALLABLE_EXPORTS.has(name))
  ) {
    throw new TicketContractGenerationError(
      `lib/tickets.ts: changed callable export set ${callableNames.join(",")}`
    );
  }
}

// extract and validate the two canonical ticket data authorities
function extractContract(contractText, libText) {
  const { contractFile, libFile } = createCompiler(contractText, libText);
  // guard unexpected compiler host failures explicitly
  if (!contractFile || !libFile) {
    throw new TicketContractGenerationError(
      "ticket compiler sources unavailable"
    );
  }
  const contract = collect(contractFile);
  const library = collect(libFile);
  requireClosedExports(contract, library);
  const ticket = requireInterface(contract, contractFile, "Ticket", {
    description: { optional: false, readonly: false, type: "string" },
    expirationDate: { optional: true, readonly: false, type: "number" },
    id: { optional: false, readonly: false, type: "string" },
    name: { optional: false, readonly: false, type: "string" },
    plu: { optional: false, readonly: false, type: "string" },
    price: { optional: false, readonly: false, type: "string" },
    sourceUpdatedAt: { optional: true, readonly: false, type: "number|null" },
    status: { optional: false, readonly: false, type: "string" },
    usesRemaining: { optional: false, readonly: false, type: "number" },
  });
  const codeFormats = requireStringUnion(
    contract,
    contractFile,
    "TicketCodeFormat",
    ["barcode", "qr"]
  );
  const ticketStorage = requireInterface(
    contract,
    contractFile,
    "TicketStorage",
    {
      addedAt: { optional: true, readonly: false, type: "number" },
      codeFormat: { optional: true, readonly: false, type: "TicketCodeFormat" },
      id: { optional: false, readonly: false, type: "string" },
      nickname: { optional: true, readonly: false, type: "string" },
      sourceUpdatedAt: { optional: true, readonly: false, type: "number|null" },
      type: { optional: false, readonly: false, type: '"ticket"' },
    },
    ["Partial<Ticket>"]
  );
  const reservationAccount = requireInterface(
    contract,
    contractFile,
    "ReservationAccount",
    {
      codeFormat: { optional: true, readonly: false, type: "TicketCodeFormat" },
      id: { optional: false, readonly: false, type: "string" },
      nickname: { optional: true, readonly: false, type: "string" },
      type: { optional: false, readonly: false, type: '"reservation"' },
    }
  );
  const profiles = requireProfiles(contract);
  const profileAlias = requireProfileAlias(contract, contractFile);
  const adminSettings = requireAdminSettings(contract, contractFile);
  const displayTicketInfo = requireInterface(
    library,
    libFile,
    "DisplayTicketInfo",
    {
      routeName: { optional: true, readonly: false, type: "string" },
      subtitle: { optional: true, readonly: false, type: "string" },
      title: { optional: false, readonly: false, type: "string" },
    }
  );
  const productKinds = requireStringUnion(
    library,
    libFile,
    "TicketProductKind",
    ["multi-ride", "single-ride", "unknown"]
  );
  const savedTicketReference = requireInterface(
    library,
    libFile,
    "SavedTicketReference",
    {
      code: { optional: false, readonly: false, type: "string" },
      codeFormat: {
        optional: false,
        readonly: false,
        type: "TicketCodeFormat",
      },
    }
  );
  return {
    codeFormats,
    declarations: [
      { kind: "interface", name: "Ticket", ...ticket },
      { kind: "union", name: "TicketCodeFormat", values: codeFormats },
      { kind: "interface", name: "TicketStorage", ...ticketStorage },
      { kind: "interface", name: "ReservationAccount", ...reservationAccount },
      {
        constAssertion: true,
        kind: "const-array",
        name: "TICKET_LOOKUP_USER_AGENT_PROFILES",
        readonly: true,
        rows: profiles,
      },
      {
        kind: "computed-alias",
        name: "TicketLookupUserAgentProfileId",
        sourceType: profileAlias,
      },
      {
        kind: "interface",
        name: "TicketLookupAdminSettings",
        ...adminSettings,
      },
      { kind: "interface", name: "DisplayTicketInfo", ...displayTicketInfo },
      { kind: "union", name: "TicketProductKind", values: productKinds },
      {
        kind: "interface",
        name: "SavedTicketReference",
        ...savedTicketReference,
      },
    ],
    productKinds,
    profiles,
  };
}

// quote one exact Rust string literal
function rustString(value) {
  return JSON.stringify(value)
    .replaceAll("\\u2028", "\\u{2028}")
    .replaceAll("\\u2029", "\\u{2029}");
}

// convert one hyphenated wire value to a stable Rust variant
function rustVariant(value) {
  return value
    .split("-")
    .map((part) => part[0].toUpperCase() + part.slice(1))
    .join("");
}

// render one exact closed Rust enum and wire mappings
function renderEnum(name, values) {
  const variants = values.map((value) => [value, rustVariant(value)]);
  // reject distinct wire values that collapse to one Rust variant
  if (
    new Set(variants.map(([, variant]) => variant)).size !== variants.length
  ) {
    throw new TicketContractGenerationError(`${name}: Rust variant collision`);
  }
  return `#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub enum ${name} {
${variants.map(([, variant]) => `    ${variant},`).join("\n")}
}

impl ${name} {
    /// Return the exact canonical TypeScript wire literal.
    pub const fn as_str(self) -> &'static str {
        match self {
${variants.map(([value, variant]) => `            Self::${variant} => ${rustString(value)},`).join("\n")}
        }
    }

    /// Parse one exact and case-sensitive canonical wire literal.
    pub fn from_wire(value: &str) -> Option<Self> {
        match value {
${variants.map(([value, variant]) => `            ${rustString(value)} => Some(Self::${variant}),`).join("\n")}
            _ => None,
        }
    }
}`;
}

// format generated Rust with the pinned local formatter
function formatRust(source) {
  const result = spawnSync(
    process.env.RUSTFMT ??
      "/home/linuxbrew/.linuxbrew/Cellar/rust/1.97.1/bin/rustfmt",
    ["--edition", "2024"],
    {
      encoding: "utf8",
      input: source,
      timeout: 120_000,
    }
  );
  // surface formatter failure rather than writing invalid generated output
  if (result.status !== 0) {
    throw new TicketContractGenerationError(`rustfmt failed: ${result.stderr}`);
  }
  return result.stdout;
}

// render the dependency-free Rust data contract
function renderContract(contract, contractHash, libHash) {
  const schemaHash = sha256(JSON.stringify(contract));
  const profileVariants = new Map(
    contract.profiles.map(({ id }) => [id, rustVariant(id)])
  );
  return `// @generated by rust/tools/generate-ticket-contract.mjs; do not edit.

extern crate alloc;

use alloc::{string::String, vec::Vec};

pub const TICKET_CONTRACT_SOURCE_SHA256: &str = ${rustString(contractHash)};
pub const TICKET_SOURCE_SHA256: &str = TICKET_CONTRACT_SOURCE_SHA256;
pub const TICKET_LIBRARY_SOURCE_SHA256: &str = ${rustString(libHash)};
pub const TICKET_SCHEMA_SHA256: &str = ${rustString(schemaHash)};
pub const TICKET_GENERATED_DATA_DECLARATION_COUNT: usize = ${contract.declarations.length};

${renderEnum("TicketCodeFormat", contract.codeFormats)}

#[allow(clippy::enum_variant_names)] // preserve exact variants derived from canonical wire literals
${renderEnum(
  "TicketLookupUserAgentProfileId",
  contract.profiles.map(({ id }) => id)
)}

${renderEnum("TicketProductKind", contract.productKinds)}

${renderEnum("TicketStorageType", ["ticket"])}

${renderEnum("ReservationAccountType", ["reservation"])}

/// Preserve the complete Wave2Go ticket response contract.
#[derive(Clone, Debug, PartialEq)]
pub struct Ticket {
    pub description: String,
    pub expiration_date: Option<f64>,
    pub id: String,
    pub name: String,
    pub plu: String,
    pub price: String,
    pub status: String,
    pub uses_remaining: f64,
    pub source_updated_at: Option<Option<f64>>,
}

/// Preserve Partial<Ticket> plus the required saved-ticket fields.
#[derive(Clone, Debug, PartialEq)]
pub struct TicketStorage {
    pub r#type: TicketStorageType,
    pub id: String,
    pub description: Option<String>,
    pub expiration_date: Option<f64>,
    pub name: Option<String>,
    pub plu: Option<String>,
    pub price: Option<String>,
    pub status: Option<String>,
    pub uses_remaining: Option<f64>,
    pub added_at: Option<f64>,
    pub nickname: Option<String>,
    pub code_format: Option<TicketCodeFormat>,
    pub source_updated_at: Option<Option<f64>>,
}

/// Preserve the reservation account discriminant and optional presentation fields.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ReservationAccount {
    pub r#type: ReservationAccountType,
    pub nickname: Option<String>,
    pub id: String,
    pub code_format: Option<TicketCodeFormat>,
}

/// Preserve one canonical ticket lookup user-agent profile.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct TicketLookupUserAgentProfileRecord {
    pub id: TicketLookupUserAgentProfileId,
    pub label: &'static str,
    pub user_agent: &'static str,
}

pub const TICKET_LOOKUP_USER_AGENT_PROFILES: &[TicketLookupUserAgentProfileRecord] = &[
${contract.profiles
  .map(
    ({ id, label, userAgent }) => `    TicketLookupUserAgentProfileRecord {
        id: TicketLookupUserAgentProfileId::${profileVariants.get(id)},
        label: ${rustString(label)},
        user_agent: ${rustString(userAgent)},
    },`
  )
  .join("\n")}
];

/// Preserve one runtime-owned profile row from the admin settings response.
#[derive(Clone, Debug, PartialEq)]
pub struct TicketLookupUserAgentProfile {
    pub id: TicketLookupUserAgentProfileId,
    pub label: String,
    pub user_agent: String,
}

/// Preserve admin-selected profile identity and readonly registry order.
#[derive(Clone, Debug, PartialEq)]
pub struct TicketLookupAdminSettings {
    pub cache_ttl_seconds: f64,
    pub selected_user_agent_profile: TicketLookupUserAgentProfileId,
    user_agent_profiles: Vec<TicketLookupUserAgentProfile>,
}

impl TicketLookupAdminSettings {
    /// Construct settings while retaining the source readonly profile collection boundary.
    pub fn new(
        cache_ttl_seconds: f64,
        selected_user_agent_profile: TicketLookupUserAgentProfileId,
        user_agent_profiles: Vec<TicketLookupUserAgentProfile>,
    ) -> Self {
        Self {
            cache_ttl_seconds,
            selected_user_agent_profile,
            user_agent_profiles,
        }
    }

    /// Borrow the ordered readonly profile collection.
    pub fn user_agent_profiles(&self) -> &[TicketLookupUserAgentProfile] {
        &self.user_agent_profiles
    }
}

/// Preserve the shared ticket display projection.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct DisplayTicketInfo {
    pub route_name: Option<String>,
    pub subtitle: Option<String>,
    pub title: String,
}

/// Preserve one saved ticket code and its exact format.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct SavedTicketReference {
    pub code: String,
    pub code_format: TicketCodeFormat,
}
`;
}

// generate Rust from the two canonical TypeScript ticket authorities
export function generateTicketContract({ contractText, libText } = {}) {
  const canonicalContract =
    contractText ?? fs.readFileSync(CONTRACT_PATH, "utf8");
  const canonicalLib = libText ?? fs.readFileSync(LIB_PATH, "utf8");
  const contract = extractContract(canonicalContract, canonicalLib);
  return formatRust(
    renderContract(contract, sha256(canonicalContract), sha256(canonicalLib))
  );
}

// execute explicit check, stdout, or atomic write modes
function main(args) {
  const mode = args[0] ?? "--check";
  // reject ambiguous or unsupported invocations
  if (args.length > 1 || !["--check", "--stdout", "--write"].includes(mode)) {
    throw new TicketContractGenerationError(
      "usage: generate-ticket-contract.mjs [--check|--stdout|--write]"
    );
  }
  const source = generateTicketContract();
  // emit without repository mutation
  if (mode === "--stdout") {
    process.stdout.write(source);
    return;
  }
  // compare exact output without rewriting it
  if (mode === "--check") {
    // reject absent or stale generated source
    if (
      !fs.existsSync(OUTPUT_PATH) ||
      fs.readFileSync(OUTPUT_PATH, "utf8") !== source
    ) {
      throw new TicketContractGenerationError(
        "ticket contract is stale; run generate-ticket-contract.mjs --write"
      );
    }
  } else {
    const temporary = `${OUTPUT_PATH}.${process.pid}.tmp`;
    fs.writeFileSync(temporary, source, { flag: "wx" });
    fs.renameSync(temporary, OUTPUT_PATH);
  }
  process.stdout.write(
    `Rust ticket contract ${mode === "--check" ? "is current" : `wrote ${path.basename(OUTPUT_PATH)}`}\n`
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
    process.stderr.write(`generate-ticket-contract: ${message}\n`);
    process.exitCode = 1;
  }
}
