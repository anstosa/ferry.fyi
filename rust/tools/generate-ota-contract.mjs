#!/usr/bin/env node

import crypto from "node:crypto";
import fs from "node:fs";
import path from "node:path";
import process from "node:process";
import { fileURLToPath } from "node:url";

import ts from "typescript";

const ROOT = path.resolve(
  path.dirname(fileURLToPath(import.meta.url)),
  "../.."
);
const DEFAULT_CONTRACT = path.join(ROOT, "shared/contracts/ota.ts");
const DEFAULT_LIBRARY = path.join(ROOT, "shared/lib/ota.ts");
const DEFAULT_OUTPUT = path.join(ROOT, "rust/src/contract/generated_ota.rs");
const CONTRACT_EXPORTS = [
  "OTA_CHANNELS",
  "OTA_CLIENT_ENV_KEYS",
  "OTA_INFRA_ENV_KEYS",
  "OTA_PUBLISH_ENV_KEYS",
  "OTA_SERVER_ENV_KEYS",
  "OtaAppVersion",
  "OtaAvailableUpdate",
  "OtaChannel",
  "OtaClientConfig",
  "OtaClientEnvironment",
  "OtaClientEnvKey",
  "OtaImmutableBundleUrl",
  "OtaNoUpdate",
  "OtaPlatform",
  "OtaRelease",
  "OtaSemverVersion",
  "OtaSha256Checksum",
  "OtaUpdateManifest",
  "OtaUpdateRequest",
];
const LIBRARY_EXPORTS = [
  "OTA_APP_VERSION_PATTERN_SOURCE",
  "getOtaClientConfig",
  "isOtaAppVersion",
  "isOtaChannel",
];

// identify one closed generator failure for mutation tests
export class OtaContractGenerationError extends Error {
  // retain a stable error class without changing the diagnostic
  constructor(message) {
    super(message);
    this.name = "OtaContractGenerationError";
  }
}

// hash exact source or semantic bytes
function sha256(value) {
  return crypto.createHash("sha256").update(value).digest("hex");
}

// normalize only syntax trivia while retaining the exact type grammar
function syntax(node, source) {
  return node.getText(source).replace(/\s+/gu, " ").trim();
}

// reject a changed descriptor without weakening the expected shape
function expectExact(actual, expected, label) {
  // compare serialized data so ordering and optionality remain significant
  if (JSON.stringify(actual) !== JSON.stringify(expected)) {
    throw new OtaContractGenerationError(
      `${label}: expected ${JSON.stringify(expected)}; received ${JSON.stringify(actual)}`
    );
  }
}

// load both canonical modules through one strict TypeScript program
function compile(contractPath, libraryPath) {
  const program = ts.createProgram([contractPath, libraryPath], {
    module: ts.ModuleKind.ESNext,
    moduleResolution: ts.ModuleResolutionKind.Bundler,
    noEmit: true,
    skipLibCheck: true,
    strict: true,
    target: ts.ScriptTarget.ES2022,
  });
  const diagnostics = ts.getPreEmitDiagnostics(program);
  // refuse compiler-invalid contracts before inspecting declarations
  if (diagnostics.length > 0) {
    throw new OtaContractGenerationError(
      `typescript compiler rejected OTA sources:\n${diagnostics
        .map((diagnostic) =>
          ts.flattenDiagnosticMessageText(diagnostic.messageText, "\n")
        )
        .join("\n")}`
    );
  }
  const checker = program.getTypeChecker();
  const contract = program.getSourceFile(contractPath);
  const library = program.getSourceFile(libraryPath);
  // require both exact compiler roots rather than falling back to text parsing
  if (!contract || !library) {
    throw new OtaContractGenerationError(
      "compiler did not load both OTA sources"
    );
  }
  return { checker, contract, library };
}

// resolve a module's complete direct export graph
function exportsFor(checker, source, expected, label) {
  const symbol = checker.getSymbolAtLocation(source);
  // reject scripts because their declarations are not contract exports
  if (!symbol) {
    throw new OtaContractGenerationError(`${label}: source is not a module`);
  }
  const exports = new Map(
    checker.getExportsOfModule(symbol).map((entry) => [entry.getName(), entry])
  );
  expectExact(
    [...exports.keys()].sort(),
    [...expected].sort(),
    `${label} exports`
  );
  return exports;
}

// require one unmerged local declaration of the expected syntax kind
function declaration(exports, source, name, predicate, label) {
  const declarations = exports.get(name)?.declarations ?? [];
  // reject re-exports, declaration merging and kind substitutions
  if (
    declarations.length !== 1 ||
    declarations[0].getSourceFile() !== source ||
    !predicate(declarations[0])
  ) {
    throw new OtaContractGenerationError(
      `${name}: expected one local ${label}`
    );
  }
  return declarations[0];
}

// require one direct exported immutable binding
function exportedConst(exports, source, name) {
  const value = declaration(
    exports,
    source,
    name,
    ts.isVariableDeclaration,
    "constant"
  );
  const list = value.parent;
  const statement = list.parent;
  const exported = statement.modifiers?.some(
    (modifier) => modifier.kind === ts.SyntaxKind.ExportKeyword
  );
  // reject let, var and indirect export aliases
  if (!(list.flags & ts.NodeFlags.Const) || !exported || !value.initializer) {
    throw new OtaContractGenerationError(
      `${name}: expected direct exported const`
    );
  }
  return value;
}

// read one exact readonly string tuple and preserve source ordering
function stringTuple(exports, source, name) {
  const value = exportedConst(exports, source, name);
  const initializer = value.initializer;
  const constAssertion =
    ts.isAsExpression(initializer) &&
    ts.isTypeReferenceNode(initializer.type) &&
    ts.isIdentifier(initializer.type.typeName) &&
    initializer.type.typeName.text === "const";
  // require the canonical `as const` ownership rather than a widened array
  if (
    !constAssertion ||
    !ts.isArrayLiteralExpression(initializer.expression) ||
    initializer.expression.elements.some((entry) => !ts.isStringLiteral(entry))
  ) {
    throw new OtaContractGenerationError(
      `${name}: expected an as-const string tuple`
    );
  }
  return initializer.expression.elements.map((entry) => entry.text);
}

// describe one interface without erasing required, optional or never fields
function interfaceShape(exports, source, name) {
  const node = declaration(
    exports,
    source,
    name,
    ts.isInterfaceDeclaration,
    "interface"
  );
  // disallow extension and generic changes in this closed wire contract
  if (node.heritageClauses || node.typeParameters) {
    throw new OtaContractGenerationError(`${name}: interface must stay direct`);
  }
  return node.members.map((member) => {
    // admit only explicitly typed named properties
    if (
      !ts.isPropertySignature(member) ||
      !member.type ||
      (!ts.isIdentifier(member.name) && !ts.isStringLiteral(member.name))
    ) {
      throw new OtaContractGenerationError(
        `${name}: expected only named typed properties`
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
      type: syntax(member.type, source),
    };
  });
}

// require one exact local type alias syntax
function aliasSyntax(exports, source, name) {
  const node = declaration(
    exports,
    source,
    name,
    ts.isTypeAliasDeclaration,
    "type alias"
  );
  // reject generic substitutions that could silently widen the wire type
  if (node.typeParameters) {
    throw new OtaContractGenerationError(`${name}: alias must not be generic`);
  }
  return syntax(node.type, source);
}

const INTERFACES = {
  OtaUpdateRequest: [
    ["app_id", false, false, "string"],
    ["custom_id", true, false, "string"],
    ["device_id", false, false, "string"],
    ["is_emulator", false, false, "boolean"],
    ["is_prod", false, false, "boolean"],
    ["platform", false, false, "OtaPlatform"],
    ["plugin_version", false, false, "string"],
    ["version_build", false, false, "string"],
    ["version_code", false, false, "string"],
    [
      "version_name",
      false,
      false,
      '"builtin" | OtaAppVersion | OtaSemverVersion',
    ],
    ["version_os", false, false, "string"],
  ],
  OtaAvailableUpdate: [
    ["checksum", false, false, "OtaSha256Checksum"],
    ["error", true, false, "never"],
    ["message", true, false, "string"],
    ["url", false, false, "OtaImmutableBundleUrl"],
    ["version", false, false, "OtaSemverVersion"],
  ],
  OtaNoUpdate: [
    ["checksum", true, false, "never"],
    ["error", false, false, '"no_new_version_available"'],
    ["kind", false, false, '"up_to_date"'],
    ["message", false, false, "string"],
    ["url", true, false, "never"],
    ["version", true, false, "never"],
  ],
  OtaRelease: [
    ["channel", false, false, "OtaChannel"],
    ["checksum", false, false, "OtaSha256Checksum"],
    ["url", false, false, "OtaImmutableBundleUrl"],
    ["version", false, false, "OtaSemverVersion"],
  ],
  OtaClientConfig: [
    ["channel", false, false, "OtaChannel"],
    ["manifestUrl", false, false, "string"],
  ],
};

const ALIASES = {
  OtaChannel: "(typeof OTA_CHANNELS)[number]",
  OtaPlatform: '"android" | "ios"',
  OtaAppVersion: "`${number}.${number}`",
  OtaSemverVersion:
    "| `${number}.${number}.${number}` | `${number}.${number}.${number}-${string}` | `${number}.${number}.${number}+${string}` | `${number}.${number}.${number}-${string}+${string}`",
  OtaSha256Checksum: "string",
  OtaImmutableBundleUrl: "string",
  OtaUpdateManifest: "OtaAvailableUpdate | OtaNoUpdate",
  OtaClientEnvKey: "(typeof OTA_CLIENT_ENV_KEYS)[number]",
  OtaClientEnvironment:
    "Partial< Record<OtaClientEnvKey, string | undefined> >",
};

// convert one compiler property descriptor to its compact reviewed tuple
function compactProperty(property) {
  return [property.name, property.optional, property.readonly, property.type];
}

// quote one ordinary source string as an ASCII-safe Rust literal
function rustString(value) {
  return JSON.stringify(value);
}

// map a canonical kebab or snake literal to one stable Rust variant
function rustVariant(value) {
  return value
    .split(/[-_]/u)
    .map((part) => {
      const normalized = part.toLowerCase();
      return `${normalized[0].toUpperCase()}${normalized.slice(1)}`;
    })
    .join("");
}

// emit a closed string enum with exact bidirectional wire mapping
function emitEnum(name, values) {
  const variants = values.map(rustVariant);
  return `#[derive(Clone, Copy, Debug, Eq, Hash, Ord, PartialEq, PartialOrd)]
pub enum ${name} {
${variants.map((variant) => `    ${variant},`).join("\n")}
}

impl ${name} {
    /// Return the exact canonical TypeScript wire literal.
    pub const fn as_str(self) -> &'static str {
        match self {
${variants.map((variant, index) => `            Self::${variant} => ${rustString(values[index])},`).join("\n")}
        }
    }

    /// Parse one exact case-sensitive TypeScript wire literal.
    pub fn from_wire(value: &str) -> Option<Self> {
        match value {
${variants.map((variant, index) => `            ${rustString(values[index])} => Some(Self::${variant}),`).join("\n")}
            _ => None,
        }
    }
}
`;
}

// render the complete generated Rust source from validated canonical data
function render(model) {
  const semantic = sha256(JSON.stringify(model.semanticDescriptor));
  return `// @generated by rust/tools/generate-ota-contract.mjs; do not edit.

use std::collections::BTreeMap;

pub const OTA_CONTRACT_SOURCE_SHA256: &str =
    ${rustString(model.contractHash)};
pub const OTA_LIBRARY_SOURCE_SHA256: &str =
    ${rustString(model.libraryHash)};
pub const OTA_CONTRACT_SEMANTIC_SHA256: &str =
    ${rustString(semantic)};
pub const OTA_GENERATED_DATA_EXPORT_COUNT: usize = 20;

${emitEnum("OtaChannel", model.channels)}
${emitEnum("OtaPlatform", ["android", "ios"])}
${emitEnum("OtaClientEnvKey", model.clientKeys)}
/// A canonical two-component native app version wire string.
#[derive(Clone, Debug, Eq, Hash, PartialEq)]
pub struct OtaAppVersion(String);

impl OtaAppVersion {
    /// Parse the exact canonical native-version grammar.
    pub fn from_wire(value: &str) -> Option<Self> {
        let mut parts = value.split('.');
        let major = parts.next()?;
        let minor = parts.next()?;
        // require exactly two canonical unsigned components
        if parts.next().is_some()
            || !is_canonical_ota_unsigned_integer(major)
            || !is_canonical_ota_unsigned_integer(minor)
        {
            return None;
        }
        Some(Self(value.to_owned()))
    }

    /// Borrow the validated canonical wire spelling.
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

/// A canonical three-component OTA semantic-version wire string.
#[derive(Clone, Debug, Eq, Hash, PartialEq)]
pub struct OtaSemverVersion(String);

impl OtaSemverVersion {
    /// Parse the route-compatible complete semantic-version grammar.
    pub fn from_wire(value: &str) -> Option<Self> {
        let suffix_index = value.find(['-', '+']).unwrap_or(value.len());
        let core = &value[..suffix_index];
        let core_parts = core.split('.').collect::<Vec<_>>();
        // require exactly three nonempty decimal components
        if core_parts.len() != 3
            || !core_parts
                .iter()
                .all(|part| !part.is_empty() && part.bytes().all(|byte| byte.is_ascii_digit()))
        {
            return None;
        }
        // accept a plain three-component version
        if suffix_index == value.len() {
            return Some(Self(value.to_owned()));
        }
        let marker = value.as_bytes()[suffix_index];
        let suffix = &value[suffix_index + 1..];
        // require a nonempty suffix after either marker
        if suffix.is_empty() {
            return None;
        }
        let valid = match marker {
            b'+' => valid_ota_semver_suffix(suffix),
            b'-' => {
                let mut parts = suffix.splitn(2, '+');
                let prerelease = parts.next().unwrap_or_default();
                let build = parts.next();
                valid_ota_semver_suffix(prerelease) && build.is_none_or(valid_ota_semver_suffix)
            }
            _ => false,
        };
        valid.then(|| Self(value.to_owned()))
    }

    /// Borrow the validated canonical wire spelling.
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

/// Validate one native-version integer without leading zeroes.
fn is_canonical_ota_unsigned_integer(value: &str) -> bool {
    value == "0"
        || (value.starts_with(|character: char| ('1'..='9').contains(&character))
            && value.bytes().all(|byte| byte.is_ascii_digit()))
}

/// Validate one route-compatible prerelease or build suffix.
fn valid_ota_semver_suffix(value: &str) -> bool {
    !value.is_empty()
        && value
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'-'))
}

/// A SHA-256 checksum wire string; source validation remains at the owning boundary.
pub type OtaSha256Checksum = String;

/// An immutable bundle URL wire string; URL validation remains at the owning boundary.
pub type OtaImmutableBundleUrl = String;

/// Preserve the request's builtin or version-shaped wire union without collapsing its branches.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum OtaVersionName {
    Builtin,
    App(OtaAppVersion),
    Semver(OtaSemverVersion),
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct OtaUpdateRequest {
    pub app_id: String,
    pub custom_id: Option<String>,
    pub device_id: String,
    pub is_emulator: bool,
    pub is_prod: bool,
    pub platform: OtaPlatform,
    pub plugin_version: String,
    pub version_build: String,
    pub version_code: String,
    pub version_name: OtaVersionName,
    pub version_os: String,
}

/// The successful manifest branch; optional-never fields are intentionally unrepresentable.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct OtaAvailableUpdate {
    pub checksum: OtaSha256Checksum,
    pub message: Option<String>,
    pub url: OtaImmutableBundleUrl,
    pub version: OtaSemverVersion,
}

#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub enum OtaNoUpdateError {
    NoNewVersionAvailable,
}

impl OtaNoUpdateError {
    /// Return the only canonical error discriminant.
    pub const fn as_str(self) -> &'static str {
        "no_new_version_available"
    }

    /// Parse the exact canonical error discriminant.
    pub fn from_wire(value: &str) -> Option<Self> {
        match value {
            "no_new_version_available" => Some(Self::NoNewVersionAvailable),
            _ => None,
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub enum OtaNoUpdateKind {
    UpToDate,
}

impl OtaNoUpdateKind {
    /// Return the only canonical no-update kind.
    pub const fn as_str(self) -> &'static str {
        "up_to_date"
    }

    /// Parse the exact canonical no-update kind.
    pub fn from_wire(value: &str) -> Option<Self> {
        match value {
            "up_to_date" => Some(Self::UpToDate),
            _ => None,
        }
    }
}

/// The no-update manifest branch; optional-never payload fields are unrepresentable.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct OtaNoUpdate {
    pub error: OtaNoUpdateError,
    pub kind: OtaNoUpdateKind,
    pub message: String,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum OtaUpdateManifest {
    Available(OtaAvailableUpdate),
    NoUpdate(OtaNoUpdate),
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct OtaRelease {
    pub channel: OtaChannel,
    pub checksum: OtaSha256Checksum,
    pub url: OtaImmutableBundleUrl,
    pub version: OtaSemverVersion,
}

/// Preserve missing keys separately from present TypeScript undefined values.
pub type OtaClientEnvironment = BTreeMap<OtaClientEnvKey, Option<String>>;

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct OtaClientConfig {
    pub channel: OtaChannel,
    pub manifest_url: String,
}

pub const OTA_CHANNELS: &[OtaChannel] = &[
${model.channels.map((value) => `    OtaChannel::${rustVariant(value)},`).join("\n")}
];
pub const OTA_CLIENT_ENV_KEYS: &[OtaClientEnvKey] = &[
${model.clientKeys.map((value) => `    OtaClientEnvKey::${rustVariant(value)},`).join("\n")}
];
pub const OTA_SERVER_ENV_KEYS: &[&str] = &[${model.serverKeys.map(rustString).join(", ")}];
pub const OTA_PUBLISH_ENV_KEYS: &[&str] = &[${model.publishKeys.map(rustString).join(", ")}];
pub const OTA_INFRA_ENV_KEYS: &[&str] = &[${model.infraKeys.map(rustString).join(", ")}];
pub const OTA_APP_VERSION_PATTERN_SOURCE: &str = ${rustString(model.appVersionPattern)};
`;
}

// validate all reviewed declarations and return source-derived generation data
function describe(contractPath, libraryPath) {
  const { checker, contract, library } = compile(contractPath, libraryPath);
  const contractExports = exportsFor(
    checker,
    contract,
    CONTRACT_EXPORTS,
    "OTA contract"
  );
  const libraryExports = exportsFor(
    checker,
    library,
    LIBRARY_EXPORTS,
    "OTA library"
  );
  const channels = stringTuple(contractExports, contract, "OTA_CHANNELS");
  const clientKeys = stringTuple(
    contractExports,
    contract,
    "OTA_CLIENT_ENV_KEYS"
  );
  const serverKeys = stringTuple(
    contractExports,
    contract,
    "OTA_SERVER_ENV_KEYS"
  );
  const publishKeys = stringTuple(
    contractExports,
    contract,
    "OTA_PUBLISH_ENV_KEYS"
  );
  const infraKeys = stringTuple(
    contractExports,
    contract,
    "OTA_INFRA_ENV_KEYS"
  );
  expectExact(
    channels,
    ["development", "staging", "production"],
    "OTA_CHANNELS"
  );
  expectExact(
    clientKeys,
    ["VITE_OTA_CHANNEL", "VITE_OTA_MANIFEST_URL"],
    "OTA_CLIENT_ENV_KEYS"
  );
  expectExact(
    serverKeys,
    ["OTA_DEFAULT_CHANNEL", "OTA_RELEASES_BUCKET"],
    "OTA_SERVER_ENV_KEYS"
  );
  expectExact(
    publishKeys,
    ["OTA_CHANNEL", "OTA_RELEASE_VERSION"],
    "OTA_PUBLISH_ENV_KEYS"
  );
  expectExact(
    infraKeys,
    ["OTA_BUCKET_NAME", "OTA_DISTRIBUTION_DOMAIN"],
    "OTA_INFRA_ENV_KEYS"
  );
  const interfaces = {};
  // check every interface field, source order, optional marker and exact type syntax
  for (const [name, expected] of Object.entries(INTERFACES)) {
    const descriptor = interfaceShape(contractExports, contract, name).map(
      compactProperty
    );
    expectExact(descriptor, expected, name);
    interfaces[name] = descriptor;
  }
  const aliases = {};
  // check every alias including indexed tuples, templates, unions and mapped types
  for (const [name, expected] of Object.entries(ALIASES)) {
    const descriptor = aliasSyntax(contractExports, contract, name);
    expectExact(descriptor, expected, name);
    aliases[name] = descriptor;
  }
  const pattern = exportedConst(
    libraryExports,
    library,
    "OTA_APP_VERSION_PATTERN_SOURCE"
  );
  // keep the pattern a direct string literal so generation never executes application code
  if (!ts.isStringLiteral(pattern.initializer)) {
    throw new OtaContractGenerationError(
      "OTA_APP_VERSION_PATTERN_SOURCE: expected direct string literal"
    );
  }
  expectExact(
    pattern.initializer.text,
    "(?:0|[1-9]\\d*)\\.(?:0|[1-9]\\d*)",
    "OTA_APP_VERSION_PATTERN_SOURCE"
  );
  const semanticDescriptor = {
    aliases,
    constants: {
      OTA_CHANNELS: channels,
      OTA_CLIENT_ENV_KEYS: clientKeys,
      OTA_INFRA_ENV_KEYS: infraKeys,
      OTA_PUBLISH_ENV_KEYS: publishKeys,
      OTA_SERVER_ENV_KEYS: serverKeys,
    },
    interfaces,
    library: {
      OTA_APP_VERSION_PATTERN_SOURCE: pattern.initializer.text,
    },
  };
  return {
    appVersionPattern: pattern.initializer.text,
    channels,
    clientKeys,
    contractHash: sha256(fs.readFileSync(contractPath)),
    infraKeys,
    libraryHash: sha256(fs.readFileSync(libraryPath)),
    publishKeys,
    semanticDescriptor,
    serverKeys,
  };
}

// return the complete normalized semantic descriptor for provenance checks
export function describeOtaContract(options = {}) {
  const contractPath = path.resolve(options.contractPath ?? DEFAULT_CONTRACT);
  const libraryPath = path.resolve(options.libraryPath ?? DEFAULT_LIBRARY);
  return describe(contractPath, libraryPath).semanticDescriptor;
}

// generate the canonical Rust output without evaluating application modules
export function generateOtaContractSource(options = {}) {
  const contractPath = path.resolve(options.contractPath ?? DEFAULT_CONTRACT);
  const libraryPath = path.resolve(options.libraryPath ?? DEFAULT_LIBRARY);
  return render(describe(contractPath, libraryPath));
}

// run one explicit generation mode and reject ambiguous arguments
function main(args) {
  const mode = args[0] ?? "--check";
  // admit only the three deterministic repository operations
  if (args.length > 1 || !["--check", "--stdout", "--write"].includes(mode)) {
    throw new OtaContractGenerationError(
      "usage: generate-ota-contract.mjs [--check|--stdout|--write]"
    );
  }
  const output = generateOtaContractSource();
  // print without mutating generated repository state
  if (mode === "--stdout") {
    process.stdout.write(output);
    return;
  }
  // compare exact generated bytes before accepting the checked-in artifact
  if (mode === "--check") {
    if (
      !fs.existsSync(DEFAULT_OUTPUT) ||
      fs.readFileSync(DEFAULT_OUTPUT, "utf8") !== output
    ) {
      throw new OtaContractGenerationError(
        "OTA contract output is stale; run generate-ota-contract.mjs --write"
      );
    }
  } else {
    const temporary = `${DEFAULT_OUTPUT}.${process.pid}.tmp`;
    fs.writeFileSync(temporary, output, { flag: "wx" });
    fs.renameSync(temporary, DEFAULT_OUTPUT);
  }
  process.stdout.write(
    `Rust OTA contract ${mode === "--check" ? "is current" : "written"}\n`
  );
}

// avoid running the CLI when mutation tests import the generator
if (process.argv[1] === fileURLToPath(import.meta.url)) {
  try {
    main(process.argv.slice(2));
  } catch (error) {
    process.stderr.write(`generate-ota-contract: ${error.message}\n`);
    process.exitCode = 1;
  }
}
