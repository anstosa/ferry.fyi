"use strict";

// compile canonical SSR schema without evaluating its runtime module

const crypto = require("node:crypto");
const fs = require("node:fs");
const path = require("node:path");
const { spawnSync } = require("node:child_process");
const ts = require("typescript");

const ROOT = path.resolve(__dirname, "../../..");
const DEFAULT_SOURCE = path.join(ROOT, "shared/contracts/ssr.ts");
const DEFAULT_OUTPUT = path.join(ROOT, "rust/src/ssr/snapshot_schema_projection.rs");
const DEFAULT_TYPES_OUTPUT = path.join(ROOT, "rust/src/ssr/generated_snapshot_contract.rs");
const RUSTFMT = "/home/linuxbrew/.linuxbrew/Cellar/rust/1.97.1/bin/rustfmt";
const EXPECTED_SCHEMA_SHA256 = "f11b72a795cdd3c9ad5710ace083b4c093efed5e99e6f2a9ada038e78cddd0d3";
const LOCAL_EXPORTS = new Map([
  ["PUBLIC_SSR_EMPTY_DATA", "const"], ["PUBLIC_SSR_FORBIDDEN_KEYS", "const"],
  ["PUBLIC_SSR_SNAPSHOT_VERSION", "const"], ["PublicSsrAd", "interface"],
  ["PublicSsrAddress", "interface"], ["PublicSsrAlertGuidance", "interface"],
  ["PublicSsrAnnouncement", "interface"], ["PublicSsrEditorial", "interface"],
  ["PublicSsrEmptyPayloadMap", "interface"], ["PublicSsrFarePayload", "type-alias"],
  ["PublicSsrFeatures", "interface"], ["PublicSsrLeaderboard", "interface"],
  ["PublicSsrLeaderboardIndex", "interface"], ["PublicSsrLoaderOnlyOutcome", "type-alias"],
  ["PublicSsrMetadata", "interface"], ["PublicSsrNotices", "interface"],
  ["PublicSsrPayloadMap", "interface"], ["PublicSsrRoute", "type-alias"],
  ["PublicSsrRoutePayload", "interface"], ["PublicSsrRouteSourceMap", "type-alias"],
  ["PublicSsrSnapshot", "type-alias"], ["PublicSsrSourceOutcome", "type-alias"],
  ["PublicSsrSourcesFor", "type-alias"], ["PublicSsrTerminal", "interface"],
  ["PublicSsrTerminalIdentity", "interface"], ["PublicSsrTerminalLocation", "interface"],
  ["PublicSsrTerminalSummary", "interface"], ["PublicSsrTicketGuidance", "interface"],
  ["PublicSsrTransientUnavailableReason", "type-alias"],
  ["PublicSsrUnavailableReason", "type-alias"], ["PublicSsrVessel", "type-alias"],
]);
const ROUTING_REEXPORTS = new Set([
  "PublicSsrRouteDefinition", "PublicSsrRouteId", "PublicSsrRouteParams", "PublicSsrSourceKey",
]);
const RUST_TARGETS = new Map([
  ["AdCampaignCreative", "crate::contract::generated_ads::AdCampaignCreative"],
  ["Bulletin", "crate::contract::Bulletin"], ["Camera", "crate::contract::Camera"],
  ["FareCurrentCatalogResponse", "crate::contract::FareCurrentCatalogResponse"],
  ["FareNoFareResponse", "crate::contract::FareNoFareResponse"],
  ["GetScheduleResponse", "crate::contract::Schedule + timestamp: TsNumber"],
  ["Leaderboard", "crate::contract::Leaderboard"],
  ["LeaderboardPeriod", "crate::contract::LeaderboardPeriod"],
  ["LeaderboardRank", "crate::contract::LeaderboardRank"], ["MapPoint", "crate::contract::MapPoint"],
  ["PublicSsrCameraFrameStatusEnvelope", "crate::contract::PublicSsrCameraFrameStatusEnvelope"],
  ["Route", "crate::contract::Route"], ["TerminalInfo", "crate::contract::TerminalInfo"],
  ["Vessel", "crate::contract::Vessel"], ["WaitTime", "crate::contract::WaitTime"],
  ["WSFStatus", "crate::contract::WsfStatus"],
  ["PublicSsrRouteId", "super::route_match::RouteDefinition.id"],
  ["PublicSsrRouteParams", "super::route_match::OwnedRouteParams"],
  ["PublicSsrSourceKey", "super::route_match::PublicSsrSourceKey"],
]);
const BUILTINS = new Set([
  "Array", "Exclude", "Extract", "Id", "K", "Partial", "Pick", "Readonly", "Record", "Source", "const",
]);
const EFFECTIVE_ALIAS_ROOTS = new Set([
  "PublicSsrFarePayload", "PublicSsrRoute", "PublicSsrSourceOutcome", "PublicSsrVessel",
]);

// report one grounded projection failure
class SsrSnapshotProjectionError extends Error {
  constructor(message) { super(message); this.name = "SsrSnapshotProjectionError"; }
}

// hash canonical source or normalized schema bytes
function sha256(value) { return crypto.createHash("sha256").update(value).digest("hex"); }

// collapse only insignificant typescript whitespace
function normalizeType(node, source) { return node.getText(source).replace(/\s+/gu, " ").trim(); }

// remove transparent runtime syntax without execution
function unwrapExpression(node) {
  let current = node;
  // unwrap every admitted transparent expression
  while (ts.isAsExpression(current) || ts.isSatisfiesExpression(current) ||
    ts.isParenthesizedExpression(current) || ts.isTypeAssertionExpression(current)) {
    current = current.expression;
  }
  return current;
}

// quote one reviewed printable Rust string
function rustString(value) {
  // generated schema tokens remain printable and reviewable
  if (!/^[\x20-\x7e]*$/u.test(value)) throw new SsrSnapshotProjectionError(`non-ASCII schema value: ${value}`);
  return JSON.stringify(value);
}

// convert one canonical camel-case field to a Rust field
function rustFieldName(value) {
  return value.replace(/([a-z0-9])([A-Z])/gu, "$1_$2").toLowerCase();
}

// convert one canonical source key to its existing Rust enum variant
function rustVariantName(value) {
  return value
    .split(/[^A-Za-z0-9]+/u)
    .filter(Boolean)
    .map((word) => word[0].toUpperCase() + word.slice(1))
    .join("");
}

// create one strict compiler program for the canonical graph
function createCompiler(sourcePath) {
  const compilerRoot = path.resolve(path.dirname(sourcePath), "../..");
  const program = ts.createProgram([sourcePath], {
    baseUrl: compilerRoot, ignoreDeprecations: "6.0",
    module: ts.ModuleKind.ESNext, moduleResolution: ts.ModuleResolutionKind.Bundler,
    noEmit: true, skipLibCheck: true, strict: true, target: ts.ScriptTarget.ES2022,
  });
  const diagnostics = ts.getPreEmitDiagnostics(program);
  // reject compiler-invalid canonical input before inspection
  if (diagnostics.length > 0) throw new SsrSnapshotProjectionError(
    `typescript compiler rejected SSR snapshot contract:\n${diagnostics.map((item) =>
      ts.flattenDiagnosticMessageText(item.messageText, "\n")).join("\n")}`);
  const source = program.getSourceFile(sourcePath);
  // require the exact requested compiler root
  if (!source) throw new SsrSnapshotProjectionError("compiler did not load SSR snapshot contract source");
  const checker = program.getTypeChecker();
  const moduleSymbol = checker.getSymbolAtLocation(source);
  // require module ownership for export classification
  if (!moduleSymbol) throw new SsrSnapshotProjectionError("SSR snapshot contract is not a compiler module");
  return { checker, program, source, exports: new Map(checker.getExportsOfModule(moduleSymbol)
    .map((symbol) => [symbol.getName(), symbol])) };
}

// validate the exact 31 local roots and four routing reexports
function validateExports(compiler) {
  const expected = new Set([...LOCAL_EXPORTS.keys(), ...ROUTING_REEXPORTS]);
  const actual = new Set(compiler.exports.keys());
  // require every export to retain a reviewed owner
  if (expected.size !== actual.size || [...expected].some((name) => !actual.has(name))) {
    throw new SsrSnapshotProjectionError(`SSR exports drifted; received ${[...actual].sort().join(",")}`);
  }
  // classify every locally owned root
  for (const [name, kind] of LOCAL_EXPORTS) {
    const declarations = compiler.exports.get(name)?.declarations ?? [];
    const node = declarations[0];
    const matches = (kind === "const" && ts.isVariableDeclaration(node)) ||
      (kind === "interface" && ts.isInterfaceDeclaration(node)) ||
      (kind === "type-alias" && ts.isTypeAliasDeclaration(node));
    // reject merged, moved, or kind-changed roots
    if (declarations.length !== 1 || node?.getSourceFile() !== compiler.source || !matches) {
      throw new SsrSnapshotProjectionError(`${name}: expected one local ${kind}`);
    }
  }
  const routingPath = path.resolve(path.dirname(compiler.source.fileName), "ssrRouting.ts");
  // preserve the dedicated routing owner
  for (const name of ROUTING_REEXPORTS) {
    const symbol = compiler.exports.get(name);
    const declaration = symbol?.declarations ?? [];
    const target = symbol && compiler.checker.getAliasedSymbol(symbol);
    const targetDeclarations = target?.declarations ?? [];
    // copied routing declarations would create parallel literal ownership
    if (declaration.length !== 1 || !ts.isExportSpecifier(declaration[0]) ||
      targetDeclarations.length !== 1 ||
      path.resolve(targetDeclarations[0].getSourceFile().fileName) !== routingPath) {
      throw new SsrSnapshotProjectionError(`${name}: expected one ssrRouting.ts reexport`);
    }
  }
}

// return one classified local declaration
function localDeclaration(compiler, name) { return compiler.exports.get(name).declarations[0]; }

// return one compiler-resolved type expression
function typeExpression(compiler, symbol, location) {
  const type = compiler.checker.getTypeOfSymbolAtLocation(symbol, location);
  return compiler.checker.typeToString(type, location,
    ts.TypeFormatFlags.NoTruncation | ts.TypeFormatFlags.UseAliasDefinedOutsideCurrentScope);
}

// classify nullable versus exact-null types
function nullability(type) {
  // exact null must not collapse into nullable option semantics
  if (type.flags & ts.TypeFlags.Null) return "null-only";
  const members = type.isUnion() ? type.types : [type];
  return members.some((member) => member.flags & ts.TypeFlags.Null) ? "nullable" : "non-null";
}

// collect one effective object field set from compiler types
function effectiveFields(compiler, name) {
  const symbol = compiler.exports.get(name);
  const type = compiler.checker.getDeclaredTypeOfSymbol(symbol);
  const context = localDeclaration(compiler, name);
  return compiler.checker.getPropertiesOfType(type).map((property) => {
    const declaration = property.valueDeclaration ?? property.declarations?.[0];
    // every schema field needs a compiler location
    if (!declaration) throw new SsrSnapshotProjectionError(`${name}.${property.getName()}: missing declaration`);
    const fieldType = compiler.checker.getTypeOfSymbolAtLocation(property, declaration);
    return {
      name: property.getName(), nullability: nullability(fieldType), owner: name,
      optional: Boolean(property.flags & ts.SymbolFlags.Optional),
      type: typeExpression(compiler, property, declaration),
    };
  });
}

// return one discriminated union branch label when present
function branchLabel(node, source) {
  let current = node;
  // unwrap branch parentheses before reading discriminants
  while (ts.isParenthesizedTypeNode(current)) current = current.type;
  // only object branches can expose a literal outcome
  if (!ts.isTypeLiteralNode(current)) return undefined;
  const outcome = current.members.find((member) => ts.isPropertySignature(member) &&
    ts.isIdentifier(member.name) && member.name.text === "outcome");
  // literal outcomes create stable nested owner paths
  if (outcome?.type && ts.isLiteralTypeNode(outcome.type) && ts.isStringLiteral(outcome.type.literal)) {
    return outcome.type.literal.text;
  }
  return undefined;
}

// collect nested anonymous fields from one syntax type
function collectNestedFields(node, owner, source, output) {
  let current = node;
  // unwrap parenthesized syntax before descent
  while (ts.isParenthesizedTypeNode(current)) current = current.type;
  // descend through union branches with discriminant labels
  if (ts.isUnionTypeNode(current)) {
    // retain every union branch independently
    for (const member of current.types) {
      const label = branchLabel(member, source);
      collectNestedFields(member, label ? `${owner}.${label}` : owner, source, output);
    }
    return;
  }
  // arrays may own anonymous element objects
  if (ts.isArrayTypeNode(current)) {
    collectNestedFields(current.elementType, `${owner}[]`, source, output);
    return;
  }
  // readonly wrappers may own records or arrays
  if (ts.isTypeOperatorNode(current)) {
    collectNestedFields(current.type, owner, source, output);
    return;
  }
  // mapped types own their value shape
  if (ts.isMappedTypeNode(current) && current.type) {
    collectNestedFields(current.type, `${owner}[${current.typeParameter.name.text}]`, source, output);
    return;
  }
  // conditional branches carry distinct payload objects
  if (ts.isConditionalTypeNode(current)) {
    const label = branchLabel(current.trueType, source);
    collectNestedFields(current.trueType, label ? `${owner}.${label}` : owner, source, output);
    collectNestedFields(current.falseType, owner, source, output);
    return;
  }
  // indexed types expose their mapped object operand
  if (ts.isIndexedAccessTypeNode(current)) {
    collectNestedFields(current.objectType, owner, source, output);
    return;
  }
  // only anonymous type literals contribute nested fields
  if (!ts.isTypeLiteralNode(current)) return;
  // record every static property and recurse into its value
  for (const member of current.members) {
    // methods and indexes are unsupported in local SSR payload objects
    if (!ts.isPropertySignature(member) || !member.type ||
      !(ts.isIdentifier(member.name) || ts.isStringLiteral(member.name))) {
      throw new SsrSnapshotProjectionError(`${owner}: unsupported anonymous type member`);
    }
    const fieldOwner = owner;
    const name = member.name.text;
    const text = normalizeType(member.type, source);
    output.push({ name, nullability: text === "null" ? "null-only" :
      /(^|[ |])null($|[ |])/u.test(text) ? "nullable" : "non-null",
      optional: Boolean(member.questionToken), owner: fieldOwner, type: text });
    collectNestedFields(member.type, `${fieldOwner}.${name}`, source, output);
  }
}

// collect all referenced named types from canonical syntax
function referencedTypeNames(source) {
  const names = new Set();
  // inspect each syntax node exactly once
  function visit(node) {
    // unqualified references alone cross the generated Rust boundary
    if (ts.isTypeReferenceNode(node) && ts.isIdentifier(node.typeName)) names.add(node.typeName.text);
    ts.forEachChild(node, visit);
  }
  visit(source);
  return names;
}

// validate every imported domain reference has one existing Rust owner
function externalTargets(compiler) {
  const localNames = new Set(LOCAL_EXPORTS.keys());
  const names = referencedTypeNames(compiler.source);
  const targets = [];
  // classify every nonlocal named reference
  for (const name of names) {
    // builtins and local recursion never cross the ownership boundary
    if (BUILTINS.has(name) || localNames.has(name)) continue;
    const target = RUST_TARGETS.get(name);
    // new imported domains require an explicit reuse decision
    if (!target) throw new SsrSnapshotProjectionError(`${name}: missing existing Rust type target`);
    targets.push([name, target]);
  }
  return targets.sort(([left], [right]) => left.localeCompare(right));
}

// return one aliased routing literal union
function routingLiterals(compiler, name) {
  const alias = compiler.exports.get(name);
  const target = compiler.checker.getAliasedSymbol(alias);
  const type = compiler.checker.getDeclaredTypeOfSymbol(target);
  const members = type.isUnion() ? type.types : [type];
  return members.map((member) => {
    // routing owners must remain finite string unions
    if (!(member.flags & ts.TypeFlags.StringLiteral)) {
      throw new SsrSnapshotProjectionError(`${name}: expected a closed string union`);
    }
    return member.value;
  });
}

// read one source-key union without executing values
function sourceValues(node, label) {
  // never denotes a route with no sources
  if (node.kind === ts.SyntaxKind.NeverKeyword) return [];
  const members = ts.isUnionTypeNode(node) ? node.types : [node];
  return members.map((member) => {
    // source maps permit only direct string literals
    if (!ts.isLiteralTypeNode(member) || !ts.isStringLiteral(member.literal)) {
      throw new SsrSnapshotProjectionError(`${label}: expected source literals or never`);
    }
    return member.literal.text;
  });
}

// validate route payload mapping while leaving literals to route_match
function routeSourceSchema(compiler) {
  const declaration = localDeclaration(compiler, "PublicSsrRouteSourceMap");
  // the canonical map must stay finite and explicit
  if (!ts.isTypeLiteralNode(declaration.type)) {
    throw new SsrSnapshotProjectionError("PublicSsrRouteSourceMap: expected type literal");
  }
  const routeIds = routingLiterals(compiler, "PublicSsrRouteId");
  const sourceKeys = new Set(routingLiterals(compiler, "PublicSsrSourceKey"));
  const entries = [];
  // validate every route entry in canonical order
  for (const member of declaration.type.members) {
    // route entries must be required static properties
    if (!ts.isPropertySignature(member) || member.questionToken || !member.type ||
      !(ts.isIdentifier(member.name) || ts.isStringLiteral(member.name))) {
      throw new SsrSnapshotProjectionError("PublicSsrRouteSourceMap: unsupported member");
    }
    const routeId = member.name.text;
    const sources = sourceValues(member.type, `PublicSsrRouteSourceMap.${routeId}`);
    // references outside the source owner are forbidden
    if (sources.some((source) => !sourceKeys.has(source)) || new Set(sources).size !== sources.length) {
      throw new SsrSnapshotProjectionError(`PublicSsrRouteSourceMap.${routeId}: invalid source set`);
    }
    entries.push([routeId, sources]);
  }
  // require the routing-owned route-id set without copying its order
  const entryIds = new Set(entries.map(([routeId]) => routeId));
  if (entries.length !== routeIds.length || entryIds.size !== entries.length ||
    routeIds.some((routeId) => !entryIds.has(routeId))) {
    throw new SsrSnapshotProjectionError("route-source keys must exactly cover PublicSsrRouteId");
  }
  return entries;
}

// return one initialized exported const
function constVariable(compiler, name) {
  const node = localDeclaration(compiler, name);
  // constants must remain initialized const declarations
  if (!(node.parent.flags & ts.NodeFlags.Const) || !node.initializer) {
    throw new SsrSnapshotProjectionError(`${name}: expected initialized const`);
  }
  return node;
}

// read the exact literal snapshot version
function snapshotVersion(compiler) {
  const node = constVariable(compiler, "PUBLIC_SSR_SNAPSHOT_VERSION");
  const value = unwrapExpression(node.initializer);
  // preserve literal as-const versioning
  if (!ts.isAsExpression(node.initializer) || normalizeType(node.initializer.type, compiler.source) !== "const" ||
    !ts.isNumericLiteral(value) || !/^\d+$/u.test(value.text)) {
    throw new SsrSnapshotProjectionError("PUBLIC_SSR_SNAPSHOT_VERSION: expected integer as const");
  }
  return value.text;
}

// read the forbidden-key tuple without runtime imports
function forbiddenKeys(compiler) {
  const node = constVariable(compiler, "PUBLIC_SSR_FORBIDDEN_KEYS");
  const value = unwrapExpression(node.initializer);
  // require one literal readonly tuple
  if (!ts.isAsExpression(node.initializer) || normalizeType(node.initializer.type, compiler.source) !== "const" ||
    !ts.isArrayLiteralExpression(value)) {
    throw new SsrSnapshotProjectionError("PUBLIC_SSR_FORBIDDEN_KEYS: expected tuple as const");
  }
  const keys = value.elements.map((element) => {
    // computed keys would execute untrusted module code
    if (!ts.isStringLiteral(element)) throw new SsrSnapshotProjectionError("forbidden keys must be literals");
    rustString(element.text);
    return element.text;
  });
  // duplicates are schema drift rather than harmless redundancy
  if (new Set(keys).size !== keys.length) throw new SsrSnapshotProjectionError("duplicate forbidden key");
  return keys;
}

// evaluate one data-only literal expression
function dataLiteral(node, label) {
  const value = unwrapExpression(node);
  // map primitives without evaluation
  if (ts.isStringLiteral(value)) return value.text;
  if (value.kind === ts.SyntaxKind.TrueKeyword) return true;
  if (value.kind === ts.SyntaxKind.FalseKeyword) return false;
  if (value.kind === ts.SyntaxKind.NullKeyword) return null;
  // recurse through finite arrays
  if (ts.isArrayLiteralExpression(value)) return value.elements.map((item, index) =>
    dataLiteral(item, `${label}[${index}]`));
  // recurse through static object assignments
  if (ts.isObjectLiteralExpression(value)) {
    const result = {};
    // reject spreads, methods, and computed values
    for (const property of value.properties) {
      if (!ts.isPropertyAssignment(property) ||
        !(ts.isIdentifier(property.name) || ts.isStringLiteral(property.name))) {
        throw new SsrSnapshotProjectionError(`${label}: expected data-only object`);
      }
      result[property.name.text] = dataLiteral(property.initializer, `${label}.${property.name.text}`);
    }
    return result;
  }
  throw new SsrSnapshotProjectionError(`${label}: unsupported runtime expression`);
}

// collect closed string unions from nested syntax
function collectLiteralUnions(node, owner, source, output) {
  let current = node;
  // ignore transparent parentheses
  while (ts.isParenthesizedTypeNode(current)) current = current.type;
  // capture a complete closed literal union once
  if (ts.isUnionTypeNode(current) && current.types.every((member) =>
    ts.isLiteralTypeNode(member) && ts.isStringLiteral(member.literal))) {
    output.push([owner, current.types.map((member) => member.literal.text)]);
    return;
  }
  // inspect child types for nested anonymous unions
  ts.forEachChild(current, (child) => {
    if (ts.isTypeNode(child)) collectLiteralUnions(child, owner, source, output);
  });
}

// build one deterministic full local SSR schema closure
function buildSchema(sourcePath) {
  const compiler = createCompiler(sourcePath);
  validateExports(compiler);
  const fields = [];
  const literals = [];
  const exports = [];
  // extract every one of the 31 local roots
  for (const [name, kind] of LOCAL_EXPORTS) {
    const declaration = localDeclaration(compiler, name);
    const expression = name === "PublicSsrRouteSourceMap"
      ? "delegated to super::route_match::RouteDefinition.required_sources"
      : ts.isTypeAliasDeclaration(declaration)
        ? normalizeType(declaration.type, compiler.source)
        : name;
    exports.push({ expression, kind, name });
    // compiler effective properties preserve Pick, extends, mapped, and indexed resolution
    if (kind === "interface" || EFFECTIVE_ALIAS_ROOTS.has(name)) {
      fields.push(...effectiveFields(compiler, name));
    }
    // syntax descent preserves anonymous nested objects and conditional branches
    if (ts.isInterfaceDeclaration(declaration)) {
      // inspect each directly declared property shape
      for (const member of declaration.members) {
        if (ts.isPropertySignature(member) && member.type &&
          (ts.isIdentifier(member.name) || ts.isStringLiteral(member.name))) {
          collectNestedFields(member.type, `${name}.${member.name.text}`, compiler.source, fields);
          collectLiteralUnions(member.type, `${name}.${member.name.text}`, compiler.source, literals);
        }
      }
    } else if (ts.isTypeAliasDeclaration(declaration) && name !== "PublicSsrRouteSourceMap") {
      collectNestedFields(declaration.type, name, compiler.source, fields);
      collectLiteralUnions(declaration.type, name, compiler.source, literals);
    }
  }
  const fieldKeys = new Set();
  const uniqueFields = fields.filter((field) => {
    const key = JSON.stringify(field);
    // identical compiler and syntax discoveries collapse deterministically
    if (fieldKeys.has(key)) return false;
    fieldKeys.add(key);
    return true;
  });
  const literalKeys = new Set();
  const uniqueLiterals = literals.flatMap(([owner, values]) => values.map((value) => [owner, value]))
    .filter((literal) => {
      const key = JSON.stringify(literal);
      // repeated syntax paths retain one literal mapping
      if (literalKeys.has(key)) return false;
      literalKeys.add(key);
      return true;
    });
  const routes = routeSourceSchema(compiler);
  const sourceKeys = routingLiterals(compiler, "PublicSsrSourceKey");
  const payloadFields = uniqueFields
    .filter((field) => field.owner === "PublicSsrPayloadMap")
    .map((field) => field.name);
  const payloadFieldSet = new Set(payloadFields);
  // every payload field must bind one existing source enum variant
  if (payloadFields.length !== sourceKeys.length ||
    payloadFieldSet.size !== payloadFields.length ||
    sourceKeys.some((source) => !payloadFieldSet.has(source))) {
    throw new SsrSnapshotProjectionError(
      "PublicSsrPayloadMap fields must exactly follow PublicSsrSourceKey"
    );
  }
  const sourceFields = payloadFields.map((name) => ({
    name,
    rustField: rustFieldName(name),
    rustVariant: rustVariantName(name),
  }));
  const schema = {
    emptyData: dataLiteral(constVariable(compiler, "PUBLIC_SSR_EMPTY_DATA").initializer,
      "PUBLIC_SSR_EMPTY_DATA"),
    exports, externalTargets: externalTargets(compiler), fields: uniqueFields,
    forbiddenKeys: forbiddenKeys(compiler), literals: uniqueLiterals,
    routeEntryCount: routes.length,
    routeRelationCount: routes.reduce((count, [, sources]) => count + sources.length, 0),
    routeSchemaHash: sha256(JSON.stringify(routes)), snapshotVersion: snapshotVersion(compiler),
    sourceFields,
  };
  // hardcoded DTO mappings cannot silently bless a changed canonical shape
  const schemaHash = sha256(JSON.stringify(schema));
  if (schemaHash !== EXPECTED_SCHEMA_SHA256) {
    throw new SsrSnapshotProjectionError(
      `SSR snapshot schema drifted (${schemaHash}); update the reviewed Rust mapping`
    );
  }
  return schema;
}

// render one Rust string array body
function stringMembers(values) { return values.map((value) => `    ${rustString(value)},`).join("\n"); }

// render actual Rust equivalents for the locally owned SSR graph
function renderDtoRust() {
  return `#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub enum PublicSsrUnavailableReason { NotPublished, NotSupported, SourceUnavailable }

#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub enum PublicSsrTransientUnavailableReason { Refreshing, Warming }

#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub enum PublicSsrLoaderOnlyOutcome { NotApplicable, TransientFailure }

#[derive(Clone, Debug, PartialEq)]
pub struct PublicSsrTerminalIdentity {
    pub abbreviation: String,
    pub id: String,
    pub name: String,
}

#[derive(Clone, Debug, PartialEq)]
pub struct PublicSsrAddress {
    pub city: Option<String>,
    pub line1: Option<String>,
    pub line2: Option<String>,
    pub state: Option<String>,
    pub zip: Option<String>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct PublicSsrTerminalLocation {
    pub address: Option<PublicSsrAddress>,
    pub latitude: crate::contract::TsNumber,
    pub link: Option<String>,
    pub longitude: crate::contract::TsNumber,
}

#[derive(Clone, Debug, PartialEq)]
pub struct PublicSsrTerminalSummary {
    pub abbreviation: String,
    pub id: String,
    pub name: String,
    pub location: PublicSsrTerminalLocation,
}

pub type PublicSsrRoute = crate::contract::Route;

#[derive(Clone, Debug, PartialEq)]
pub struct PublicSsrTerminal {
    pub abbreviation: String,
    pub id: String,
    pub name: String,
    pub bulletins: Vec<crate::contract::Bulletin>,
    pub cameras: Vec<crate::contract::Camera>,
    pub has_elevator: bool,
    pub has_food: bool,
    pub has_overhead_loading: bool,
    pub has_restroom: bool,
    pub has_waiting_room: bool,
    pub info: crate::contract::TerminalInfo,
    pub location: PublicSsrTerminalLocation,
    pub mates: Vec<PublicSsrTerminalIdentity>,
    pub popularity: crate::contract::TsNumber,
    pub routes: std::collections::BTreeMap<String, PublicSsrRoute>,
    pub terminal_url: Option<String>,
    pub vessel_watch_url: Option<String>,
    pub wait_times: Vec<crate::contract::WaitTime>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct PublicSsrRoutePayload { pub mate: PublicSsrTerminal, pub terminal: PublicSsrTerminal }

#[derive(Clone, Debug, PartialEq)]
pub struct PublicSsrVessel {
    pub abbreviation: String,
    pub id: String,
    pub name: String,
    pub in_maintenance: bool,
    pub in_service: bool,
    pub location: Option<crate::contract::MapPoint>,
    pub heading: Option<crate::contract::TsNumber>,
    pub speed: crate::contract::TsNumber,
    pub is_at_dock: Option<bool>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct PublicSsrAnnouncement { pub body: String, pub id: String, pub title: String }

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct PublicSsrFeatures { pub leaderboards_enabled: bool }

#[derive(Clone, Debug, PartialEq)]
pub struct PublicSsrMaintenance { pub enabled: bool, pub message: String }

#[derive(Clone, Debug, PartialEq)]
pub struct PublicSsrNotices {
    pub announcements: Vec<PublicSsrAnnouncement>,
    pub maintenance: PublicSsrMaintenance,
}

#[derive(Clone, Debug, PartialEq)]
pub struct PublicSsrRelease { pub published_at: Option<String>, pub version: String }

#[derive(Clone, Debug, PartialEq)]
pub struct PublicSsrEditorial { pub content_revision: String, pub release: PublicSsrRelease }

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum PublicSsrBarcodeScannerCapability { Available, Unavailable }

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum PublicSsrHydrationCapability { AfterHydration }

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct PublicSsrTicketCapabilities {
    pub barcode_scanner: PublicSsrBarcodeScannerCapability,
    pub saved_tickets: PublicSsrHydrationCapability,
    pub ticket_lookup: PublicSsrHydrationCapability,
}

#[derive(Clone, Debug, PartialEq)]
pub struct PublicSsrTicketCopy { pub body: String, pub title: String }

#[derive(Clone, Debug, PartialEq)]
pub struct PublicSsrTicketGuidance {
    pub capabilities: PublicSsrTicketCapabilities,
    pub guidance: PublicSsrTicketCopy,
}

#[derive(Clone, Debug, PartialEq)]
pub struct PublicSsrAlertGuidance { pub body: String, pub title: String }

#[derive(Clone, Debug, PartialEq)]
pub struct PublicSsrAd {
    pub creative: Option<crate::contract::generated_ads::AdCampaignCreative>,
    pub placement_key: String,
}
`;
}

// render allocation-free membership over every compiler-extracted payload source
function renderSourceBinding(schema) {
  const arms = schema.sourceFields
    .map(({ rustField, rustVariant }) =>
      `            super::route_match::PublicSsrSourceKey::${rustVariant} => self.${rustField}.is_some(),`)
    .join("\n");
  const count = schema.sourceFields
    .map(({ rustField }) => `self.${rustField}.is_some() as usize`)
    .join(" + ");
  return `impl PublicSsrSourcesFor {
    /// return whether one routing-owned source has an outcome
    pub fn has_source(&self, source: super::route_match::PublicSsrSourceKey) -> bool {
        match source {
${arms}
        }
    }

    /// count present outcomes without allocating a source collection
    pub fn present_source_count(&self) -> usize {
        ${count}
    }

    /// require exactly the routing owner's unique source membership
    pub fn has_exact_route_sources(
        &self,
        route: &super::route_match::RouteDefinition,
    ) -> bool {
        // compare cardinality before scanning source identities
        if route.required_sources.len() != self.present_source_count() {
            return false;
        }
        let mut index = 0;
        // scan the borrowed route slice without allocation
        while index < route.required_sources.len() {
            let source = route.required_sources[index];
            // reject missing outcomes and duplicate route entries
            if !self.has_source(source) || route.required_sources[..index].contains(&source) {
                return false;
            }
            index += 1;
        }
        true
    }
}`;
}

// render actual payload, outcome, and snapshot equivalents
function renderPayloadRust(schema) {
  return `#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub enum PublicSsrLeaderboardEntityKind { System, Terminal, Vessel }

#[derive(Clone, Debug, PartialEq)]
pub struct PublicSsrLeaderboardEntity {
    pub id: String,
    pub kind: PublicSsrLeaderboardEntityKind,
    pub label: String,
}

#[derive(Clone, Debug, PartialEq)]
pub struct PublicSsrLeaderboard {
    pub entity: PublicSsrLeaderboardEntity,
    pub entity_id: String,
    pub period: crate::contract::LeaderboardPeriod,
    pub ranks: Vec<crate::contract::LeaderboardRank>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct PublicSsrLeaderboardIndex {
    pub default_period: crate::contract::LeaderboardPeriod,
    pub entities: Vec<PublicSsrLeaderboardEntity>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct PublicSsrScheduleResponse {
    pub schedule: crate::contract::Schedule,
    pub timestamp: crate::contract::TsNumber,
}

#[derive(Clone, Debug, PartialEq)]
pub enum PublicSsrFarePayload {
    Current(crate::contract::FareCurrentCatalogResponse),
    NoFare(crate::contract::FareNoFareResponse),
}

#[derive(Clone, Debug, PartialEq)]
pub struct PublicSsrPayloadMap {
    pub ad: PublicSsrAd,
    pub terminals: Vec<PublicSsrTerminalSummary>,
    pub features: PublicSsrFeatures,
    pub editorial: PublicSsrEditorial,
    pub ticket_guidance: PublicSsrTicketGuidance,
    pub notices: PublicSsrNotices,
    pub route: PublicSsrRoutePayload,
    pub schedule: PublicSsrScheduleResponse,
    pub next_schedule: PublicSsrScheduleResponse,
    pub wsf: crate::contract::WsfStatus,
    pub bulletins: Vec<crate::contract::Bulletin>,
    pub camera_frames: crate::contract::PublicSsrCameraFrameStatusEnvelope,
    pub fares: PublicSsrFarePayload,
    pub vessels: Vec<PublicSsrVessel>,
    pub alert_guidance: PublicSsrAlertGuidance,
    pub leaderboard_index: PublicSsrLeaderboardIndex,
    pub leaderboard: PublicSsrLeaderboard,
}

#[derive(Clone, Debug, PartialEq)]
pub struct PublicSsrEmptyPayloadMap {
    pub bulletins: Vec<crate::contract::Bulletin>,
    pub camera_frames: crate::contract::PublicSsrCameraFrameStatusEnvelope,
    pub leaderboard: PublicSsrLeaderboard,
    pub leaderboard_index: PublicSsrLeaderboardIndex,
    pub notices: PublicSsrNotices,
    pub terminals: Vec<PublicSsrTerminalSummary>,
    pub vessels: Vec<PublicSsrVessel>,
}

// construct canonical empty values without adding fallback behavior
pub static PUBLIC_SSR_EMPTY_DATA: std::sync::LazyLock<PublicSsrEmptyPayloadMap> =
    std::sync::LazyLock::new(|| PublicSsrEmptyPayloadMap {
        bulletins: Vec::new(),
        camera_frames: crate::contract::PublicSsrCameraFrameStatusEnvelope {
            frames: std::collections::BTreeMap::new(),
            source_updated_at: None,
        },
        leaderboard: PublicSsrLeaderboard {
            entity: PublicSsrLeaderboardEntity {
                id: String::new(),
                kind: PublicSsrLeaderboardEntityKind::System,
                label: String::new(),
            },
            entity_id: String::new(),
            period: crate::contract::LeaderboardPeriod::All,
            ranks: Vec::new(),
        },
        leaderboard_index: PublicSsrLeaderboardIndex {
            default_period: crate::contract::LeaderboardPeriod::All,
            entities: Vec::new(),
        },
        notices: PublicSsrNotices {
            announcements: Vec::new(),
            maintenance: PublicSsrMaintenance { enabled: false, message: String::new() },
        },
        terminals: Vec::new(),
        vessels: Vec::new(),
    });

#[derive(Clone, Debug, PartialEq)]
pub enum PublicSsrNever {}

#[derive(Clone, Debug, PartialEq)]
pub enum PublicSsrSourceOutcome<T, E = PublicSsrNever, R = PublicSsrNever> {
    Value { observed_at: String, source_updated_at: Option<String>, value: T },
    Empty { observed_at: String, source_updated_at: Option<String>, value: E },
    AuthoritativelyUnavailable {
        observed_at: String,
        source_updated_at: Option<String>,
        reason: PublicSsrUnavailableReason,
    },
    TransientlyUnavailable {
        observed_at: String,
        source_updated_at: (),
        reason: R,
    },
    StaleUsable { observed_at: String, source_updated_at: String, value: T },
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct PublicSsrSourcesFor {
    pub ad: Option<PublicSsrSourceOutcome<PublicSsrAd>>,
    pub terminals: Option<PublicSsrSourceOutcome<Vec<PublicSsrTerminalSummary>, Vec<PublicSsrTerminalSummary>>>,
    pub features: Option<PublicSsrSourceOutcome<PublicSsrFeatures>>,
    pub editorial: Option<PublicSsrSourceOutcome<PublicSsrEditorial>>,
    pub ticket_guidance: Option<PublicSsrSourceOutcome<PublicSsrTicketGuidance>>,
    pub notices: Option<PublicSsrSourceOutcome<PublicSsrNotices, PublicSsrNotices>>,
    pub route: Option<PublicSsrSourceOutcome<PublicSsrRoutePayload>>,
    pub schedule: Option<PublicSsrSourceOutcome<PublicSsrScheduleResponse, PublicSsrNever, PublicSsrTransientUnavailableReason>>,
    pub next_schedule: Option<PublicSsrSourceOutcome<PublicSsrScheduleResponse, PublicSsrNever, PublicSsrTransientUnavailableReason>>,
    pub wsf: Option<PublicSsrSourceOutcome<crate::contract::WsfStatus>>,
    pub bulletins: Option<PublicSsrSourceOutcome<Vec<crate::contract::Bulletin>, Vec<crate::contract::Bulletin>>>,
    pub camera_frames: Option<PublicSsrSourceOutcome<crate::contract::PublicSsrCameraFrameStatusEnvelope, crate::contract::PublicSsrCameraFrameStatusEnvelope>>,
    pub fares: Option<PublicSsrSourceOutcome<PublicSsrFarePayload>>,
    pub vessels: Option<PublicSsrSourceOutcome<Vec<PublicSsrVessel>, Vec<PublicSsrVessel>, PublicSsrTransientUnavailableReason>>,
    pub alert_guidance: Option<PublicSsrSourceOutcome<PublicSsrAlertGuidance>>,
    pub leaderboard_index: Option<PublicSsrSourceOutcome<PublicSsrLeaderboardIndex, PublicSsrLeaderboardIndex>>,
    pub leaderboard: Option<PublicSsrSourceOutcome<PublicSsrLeaderboard, PublicSsrLeaderboard>>,
}

${renderSourceBinding(schema)}

#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub enum PublicSsrRobots { IndexFollow, NoindexFollow }

#[derive(Clone, Debug, PartialEq)]
pub struct PublicSsrMetadata {
    pub canonical_path: String,
    pub description: String,
    pub robots: PublicSsrRobots,
    pub title: String,
}

#[derive(Clone, Debug, PartialEq)]
pub struct PublicSsrNormalizedUrl {
    pub path: String,
    pub query: std::collections::BTreeMap<String, String>,
}

#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub enum PublicSsrSnapshotIndexability { Indexable, Noindex }

#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub struct PublicSsrSnapshotVersion;

impl PublicSsrSnapshotVersion {
    /// return the exact compiler-extracted snapshot version literal
    pub const VALUE: u64 = ${schema.snapshotVersion};
}

#[derive(Clone, Debug, PartialEq)]
pub struct PublicSsrSnapshot {
    pub canonical_host: String,
    pub canonical_path: String,
    pub host_profile: super::document_cache::HostProfile,
    pub indexability: PublicSsrSnapshotIndexability,
    pub metadata: PublicSsrMetadata,
    pub normalized_url: PublicSsrNormalizedUrl,
    pub rendered_at: String,
    pub route_id: String,
    pub route_params: super::route_match::OwnedRouteParams,
    pub sources: PublicSsrSourcesFor,
    pub version: PublicSsrSnapshotVersion,
}

impl PublicSsrSnapshot {
    /// validate route identity and exact compiler-derived source membership
    pub fn has_exact_route_binding(
        &self,
        route: &super::route_match::RouteDefinition,
    ) -> bool {
        self.route_id == route.id && self.sources.has_exact_route_sources(route)
    }
}
`;
}


// render the complete schema metadata and generated data types
function renderRust(schema, sourceHash) {
  const exportRows = schema.exports.map(({ expression, kind, name }) =>
    `    PublicSsrSchemaExport { name: ${rustString(name)}, kind: PublicSsrSchemaExportKind::${
      kind === "const" ? "Const" : kind === "interface" ? "Interface" : "TypeAlias"}, type_expression: ${rustString(expression)} },`).join("\n");
  const fieldRows = schema.fields.map((field) =>
    `    PublicSsrSchemaField { owner: ${rustString(field.owner)}, name: ${rustString(field.name)}, type_expression: ${rustString(field.type)}, optional: ${field.optional}, nullability: PublicSsrSchemaNullability::${field.nullability === "nullable" ? "Nullable" : field.nullability === "null-only" ? "NullOnly" : "NonNull"} },`).join("\n");
  const literalRows = schema.literals.map(([owner, value]) =>
    `    PublicSsrSchemaLiteral { owner: ${rustString(owner)}, value: ${rustString(value)} },`).join("\n");
  const targetRows = schema.externalTargets.map(([name, target]) =>
    `    PublicSsrExternalType { typescript_name: ${rustString(name)}, rust_target: ${rustString(target)} },`).join("\n");
  // project the exact mandatory outer field slots consumed by the byte-oriented validator
  const requiredFields = (owner, prefix) => {
    const fields = schema.fields.filter((field) => field.owner === owner);
    if (!fields.length || fields.length > 16 || fields.some((field) => field.optional || field.nullability !== "non-null")) {
      throw new SsrSnapshotProjectionError(`${owner}: unsupported required field mask`);
    }
    return `pub const ${prefix}_FIELD_NAMES: [&str; ${fields.length}] = [\n${stringMembers(fields.map((field) => field.name))}\n];\npub const ${prefix}_REQUIRED_MASK: u16 = ${(1 << fields.length) - 1};`;
  };
  const outerFields = requiredFields("PublicSsrSnapshot[Id]", "PUBLIC_SSR_SNAPSHOT");
  const metadataFields = requiredFields("PublicSsrMetadata", "PUBLIC_SSR_METADATA");
  return `// @generated by rust/src/ssr/generate_snapshot_schema_projection.cjs; do not edit.

pub const PUBLIC_SSR_CONTRACT_SOURCE_SHA256: &str = ${rustString(sourceHash)};
pub const PUBLIC_SSR_CONTRACT_SCHEMA_SHA256: &str = ${rustString(sha256(JSON.stringify(schema)))};
pub const PUBLIC_SSR_ROUTE_SOURCE_SCHEMA_SHA256: &str = ${rustString(schema.routeSchemaHash)};
pub const PUBLIC_SSR_ROUTE_SOURCE_ENTRY_COUNT: usize = ${schema.routeEntryCount};
pub const PUBLIC_SSR_ROUTE_SOURCE_RELATION_COUNT: usize = ${schema.routeRelationCount};
pub const PUBLIC_SSR_SNAPSHOT_VERSION: u64 = ${schema.snapshotVersion};
pub const PUBLIC_SSR_EMPTY_DATA_JSON: &str = ${rustString(JSON.stringify(schema.emptyData))};
pub const PUBLIC_SSR_FORBIDDEN_KEYS: &[&str] = &[
${stringMembers(schema.forbiddenKeys)}
];

${outerFields}
${metadataFields}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum PublicSsrSchemaExportKind { Const, Interface, TypeAlias }

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum PublicSsrSchemaNullability { NonNull, Nullable, NullOnly }

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct PublicSsrSchemaExport {
    pub name: &'static str,
    pub kind: PublicSsrSchemaExportKind,
    pub type_expression: &'static str,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct PublicSsrSchemaField {
    pub owner: &'static str,
    pub name: &'static str,
    pub type_expression: &'static str,
    pub optional: bool,
    pub nullability: PublicSsrSchemaNullability,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct PublicSsrSchemaLiteral { pub owner: &'static str, pub value: &'static str }

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct PublicSsrExternalType { pub typescript_name: &'static str, pub rust_target: &'static str }

pub const PUBLIC_SSR_SCHEMA_EXPORTS: &[PublicSsrSchemaExport] = &[
${exportRows}
];

pub const PUBLIC_SSR_SCHEMA_FIELDS: &[PublicSsrSchemaField] = &[
${fieldRows}
];

pub const PUBLIC_SSR_SCHEMA_LITERALS: &[PublicSsrSchemaLiteral] = &[
${literalRows}
];

pub const PUBLIC_SSR_EXTERNAL_TYPES: &[PublicSsrExternalType] = &[
${targetRows}
];

`;
}

// render the generated DTO graph separately from the live validator include
function renderTypesRust(schema, sourceHash) {
  return `// @generated by rust/src/ssr/generate_snapshot_schema_projection.cjs; do not edit.

pub const PUBLIC_SSR_TYPES_SOURCE_SHA256: &str = ${rustString(sourceHash)};
pub const PUBLIC_SSR_TYPES_SCHEMA_SHA256: &str = ${rustString(sha256(JSON.stringify(schema)))};

${renderDtoRust()}

${renderPayloadRust(schema)}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct PublicSsrRouteSourceMap;

impl PublicSsrRouteSourceMap {
    /// reuse the generated routing owner instead of copying route literals
    pub const fn sources(
        route: &'static super::route_match::RouteDefinition,
    ) -> &'static [super::route_match::PublicSsrSourceKey] {
        route.required_sources
    }
}
`;
}

// normalize generated Rust through the pinned formatter
function formatRust(source) {
  const result = spawnSync(RUSTFMT, ["--edition", "2024", "--emit", "stdout"],
    { encoding: "utf8", input: source });
  // surface formatter startup failures
  if (result.error) throw new SsrSnapshotProjectionError(`rustfmt failed: ${result.error.message}`);
  // reject generated Rust that cannot be parsed
  if (result.status !== 0) throw new SsrSnapshotProjectionError(
    `rustfmt rejected generated SSR projection: ${result.stderr.trim()}`);
  return result.stdout;
}

// generate both compiler-bound Rust outputs from one validated schema
function generateSnapshotOutputs({ sourcePath = DEFAULT_SOURCE } = {}) {
  const resolved = path.resolve(sourcePath);
  const schema = buildSchema(resolved);
  const sourceHash = sha256(fs.readFileSync(resolved));
  return {
    projection: formatRust(renderRust(schema, sourceHash)),
    types: formatRust(renderTypesRust(schema, sourceHash)),
  };
}

// generate the compiler-bound schema projection
function generateSnapshotSchemaProjectionSource(options = {}) {
  return generateSnapshotOutputs(options).projection;
}

// generate actual owned DTOs against existing owners
function generateSnapshotContractTypesSource({ sourcePath = DEFAULT_SOURCE } = {}) {
  return generateSnapshotOutputs({ sourcePath }).types;
}

// parse one deterministic command mode
function parseMode(argv) {
  // preserve the prior default write behavior
  if (argv.length === 0) return "write";
  // accept only reviewed modes
  if (argv.length === 1 && ["--check", "--stdout", "--write"].includes(argv[0])) {
    return argv[0].slice(2);
  }
  throw new SsrSnapshotProjectionError(
    "usage: generate_snapshot_schema_projection.cjs [--check|--stdout|--write]"
  );
}

// execute without importing the canonical module
function main(argv) {
  const mode = parseMode(argv);
  const { projection: output, types: typesOutput } = generateSnapshotOutputs();
  // stdout is nonmutating
  if (mode === "stdout") { process.stdout.write(output); process.stdout.write(typesOutput); return; }
  // exact byte comparison makes source drift fail closed
  if (mode === "check") {
    if (!fs.existsSync(DEFAULT_OUTPUT) || fs.readFileSync(DEFAULT_OUTPUT, "utf8") !== output ||
      !fs.existsSync(DEFAULT_TYPES_OUTPUT) || fs.readFileSync(DEFAULT_TYPES_OUTPUT, "utf8") !== typesOutput) {
      throw new SsrSnapshotProjectionError("Rust SSR snapshot projections are stale; run with --write");
    }
    process.stdout.write("Rust SSR snapshot schema projection is current\n");
    return;
  }
  const temporary = `${DEFAULT_OUTPUT}.${process.pid}.tmp`;
  const typesTemporary = `${DEFAULT_TYPES_OUTPUT}.${process.pid}.tmp`;
  fs.writeFileSync(temporary, output);
  fs.writeFileSync(typesTemporary, typesOutput);
  fs.renameSync(temporary, DEFAULT_OUTPUT);
  fs.renameSync(typesTemporary, DEFAULT_TYPES_OUTPUT);
  process.stdout.write(`wrote ${path.relative(ROOT, DEFAULT_OUTPUT)} and ${path.relative(ROOT, DEFAULT_TYPES_OUTPUT)}\n`);
}

module.exports = {
  SsrSnapshotProjectionError,
  generateSnapshotContractTypesSource,
  generateSnapshotSchemaProjectionSource,
};
const loadedByRegister = module.parent?.filename === path.join(ROOT, "scripts/register-esbuild.js");
// run directly or through the retained wrapper
if (require.main === module || loadedByRegister) {
  try { main(process.argv.slice(loadedByRegister ? 3 : 2)); }
  catch (error) {
    process.stderr.write(`generate-snapshot-schema-projection: ${error instanceof Error ? error.message : String(error)}\n`);
    process.exitCode = 1;
  }
}
