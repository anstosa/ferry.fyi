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
const DEFAULT_SCHEDULE_SOURCE = path.join(
  REPOSITORY_ROOT,
  "shared/contracts/schedules.ts"
);
const DEFAULT_VESSEL_SOURCE = path.join(
  REPOSITORY_ROOT,
  "shared/contracts/vessels.ts"
);
const DEFAULT_CAMERA_SOURCE = path.join(
  REPOSITORY_ROOT,
  "shared/contracts/cameras.ts"
);
const DEFAULT_CAMERA_FRAME_SOURCE = path.join(
  REPOSITORY_ROOT,
  "shared/contracts/cameraFrames.ts"
);
const DEFAULT_CAMERA_DETECTION_SOURCE = path.join(
  REPOSITORY_ROOT,
  "shared/contracts/cameraDetection.ts"
);
const DEFAULT_TERMINAL_SOURCE = path.join(
  REPOSITORY_ROOT,
  "shared/contracts/terminals.ts"
);
const DEFAULT_ROUTE_SOURCE = path.join(
  REPOSITORY_ROOT,
  "shared/contracts/routes.ts"
);
const DEFAULT_BULLETIN_SOURCE = path.join(
  REPOSITORY_ROOT,
  "shared/contracts/bulletins.ts"
);
const DEFAULT_TERMINAL_LOCATION_SOURCE = path.join(
  REPOSITORY_ROOT,
  "shared/contracts/terminalLocations.ts"
);
const DEFAULT_FARE_SOURCE = path.join(
  REPOSITORY_ROOT,
  "shared/contracts/fares.ts"
);
const DEFAULT_LEADERBOARD_SOURCE = path.join(
  REPOSITORY_ROOT,
  "shared/contracts/leaderboards.ts"
);
const DEFAULT_OUTPUT = path.join(
  REPOSITORY_ROOT,
  "rust/src/contract/generated_schedule.rs"
);
const ALLOWED_INTERFACE_BASES = new Map([
  ["CameraLineDetectionStatus", "CameraLineDetectionResult"],
  ["CameraLineVehicleDetection", "VehicleDetection"],
  ["FareQuoteRequest", "FareTripRequest"],
]);
const TERMINAL_LOCATION_INTERFACE_BASES = new Map([
  ["AdminTerminalLocation", "TerminalLocationPoints"],
]);
const ALLOWED_RECORD_ALIASES = new Set([
  "CameraFrameStatusResponse",
  "CameraLineDetectionResponse",
]);
const ALLOWED_TUPLE_ALIASES = new Set(["CameraDetectionPoint"]);
const CAMERA_FRAME_DATA_EXPORTS = [
  "CameraFrameStatus",
  "CameraFrameStatusResponse",
  "CameraFrameStatusEnvelope",
  "PublicSsrCameraFrameStatus",
  "PublicSsrCameraFrameStatusEnvelope",
];
const CAMERA_DETECTION_DATA_EXPORTS = [
  "CameraDetectionAreaType",
  "CameraDetectionExclusionType",
  "CameraDetectionPoint",
  "CameraDetectionArea",
  "CameraDetectionCameraConfig",
  "CameraDetectionAreasConfig",
  "VehicleDetectionBox",
  "VehicleDetection",
  "CameraLineDetectionDisposition",
  "CameraLineVehicleDetection",
  "CameraAreaOccupancyState",
  "CameraAreaOccupancy",
  "CameraLineDetectionResult",
  "CameraLineDetectionStatus",
  "CameraLineDetectionResponse",
];
const CAMERA_EXACT_INTERFACE_FIELDS = new Map([
  [
    "PublicSsrCameraFrameStatus",
    [
      "cameraId",
      "checkedAt",
      "frameToken",
      "frameUpdatedAt",
      "imageUrl",
      "isStale",
      "status",
    ],
  ],
  ["PublicSsrCameraFrameStatusEnvelope", ["frames", "sourceUpdatedAt"]],
]);
const CAMERA_EXACT_LITERAL_VALUES = new Map([
  [
    "CameraDetectionAreaType",
    ["queue_lane", "holding_lane", "holding_lot", "ferry_slip"],
  ],
  [
    "CameraDetectionExclusionType",
    [
      "intersection_break",
      "driveway_break",
      "crosswalk_break",
      "parking_exclusion",
      "opposing_lane_exclusion",
      "other_exclusion",
    ],
  ],
  ["CameraLineDetectionDisposition", ["included", "excluded", "outside"]],
  [
    "CameraAreaOccupancyState",
    ["empty", "minority_full", "majority_full", "full"],
  ],
  ["PublicSsrCameraFrameStatus.status", ["available", "unavailable"]],
  ["CameraDetectionAreasConfig.coordinateSpace", ["normalized-image"]],
  ["CameraDetectionAreasConfig.origin", ["top-left"]],
]);
const CAMERA_EXACT_LITERAL_ALIAS_UNIONS = new Map([
  [
    "CameraDetectionArea.type",
    {
      aliases: ["CameraDetectionAreaType", "CameraDetectionExclusionType"],
      rustName: "CameraAreaOccupancyType",
    },
  ],
  [
    "CameraAreaOccupancy.type",
    {
      aliases: ["CameraDetectionAreaType", "CameraDetectionExclusionType"],
      rustName: "CameraAreaOccupancyType",
    },
  ],
]);
const CAMERA_EXACT_NUMBER_LITERALS = new Map([
  ["CameraDetectionAreasConfig.schemaVersion", 2],
]);
const CAMERA_EXACT_STRING_TUPLES = new Map([
  ["CameraDetectionAreasConfig.pointFormat", ["x", "y"]],
]);
const RUST_KEYWORDS = new Set(["box", "type"]);
const SCHEDULE_ROOTS = [
  "Schedule",
  "VesselSnapshot",
  "Terminal",
  "TerminalPoint",
  "FareCurrentCatalogResponse",
  "FareCurrentQuoteResponse",
  "FareNoFareResponse",
  "FareStaleQuoteResponse",
  "FareUnavailableResponse",
  "CameraFrameStatusEnvelope",
  "Leaderboard",
  "CameraLineDetectionResponse",
];
const TERMINAL_LOCATION_DATA_ROOTS = [
  "TerminalLocationPoints",
  "AdminTerminalLocation",
  "AdminTerminalLocationsResponse",
];
const TERMINAL_LOCATION_EXPORTED_INTERFACES = [
  "TerminalPoint",
  ...TERMINAL_LOCATION_DATA_ROOTS,
];

// report one grounded schema error
class ScheduleGenerationError extends Error {
  constructor(message) {
    super(message);
    this.name = "ScheduleGenerationError";
  }
}

// hash canonical source or schema bytes
function sha256(value) {
  return crypto.createHash("sha256").update(value).digest("hex");
}

// return one static property name
function propertyName(node, label) {
  // accept only stable identifier and string keys
  if (ts.isIdentifier(node) || ts.isStringLiteral(node)) {
    return node.text;
  }
  throw new ScheduleGenerationError(
    `${label}: computed property is unsupported`
  );
}

// return one unqualified type reference name
function typeReferenceName(node, label) {
  // reject qualified library or namespace types
  if (!ts.isIdentifier(node.typeName)) {
    throw new ScheduleGenerationError(
      `${label}: qualified type reference is unsupported`
    );
  }
  return node.typeName.text;
}

// convert one typescript name to rust snake case
function rustFieldName(value) {
  const name = value
    .replace(/([a-z0-9])([A-Z])/g, "$1_$2")
    .replace(/[^A-Za-z0-9]+/g, "_")
    .toLowerCase();
  // preserve an exact wire field whose normalized spelling is reserved in rust
  return RUST_KEYWORDS.has(name) ? `r#${name}` : name;
}

// convert one literal or field path to a rust type name
function rustTypeName(value) {
  const pieces = value
    .replace(/([a-z0-9])([A-Z])/g, "$1 $2")
    .split(/[^A-Za-z0-9]+/)
    .filter(Boolean);
  // require one meaningful name
  if (pieces.length === 0) {
    throw new ScheduleGenerationError(`cannot derive rust name from ${value}`);
  }
  return pieces
    .map((piece) => `${piece[0].toUpperCase()}${piece.slice(1)}`)
    .join("");
}

// encode one rust string literal
function rustString(value) {
  return JSON.stringify(value).replace(
    /\\u([0-9a-fA-F]{4})/g,
    (_match, digits) => `\\u{${digits}}`
  );
}

// identify the null member used by typescript union syntax
function isNullType(node) {
  return (
    node.kind === ts.SyntaxKind.NullKeyword ||
    (ts.isLiteralTypeNode(node) &&
      node.literal.kind === ts.SyntaxKind.NullKeyword)
  );
}

// collect declarations from the admitted compiler roots
function collectDeclarations(sourceFiles) {
  const declarations = new Map();
  // inspect every root statement
  for (const sourceFile of sourceFiles) {
    for (const statement of sourceFile.statements) {
      if (
        !ts.isInterfaceDeclaration(statement) &&
        !ts.isTypeAliasDeclaration(statement) &&
        !ts.isEnumDeclaration(statement)
      ) {
        continue;
      }
      const name = statement.name.text;
      // reject ambiguous type names across roots
      if (declarations.has(name)) {
        throw new ScheduleGenerationError(`duplicate type declaration ${name}`);
      }
      declarations.set(name, statement);
    }
  }
  return declarations;
}

// create a compiler-checked contract program
function createCompiler(sourcePaths, extraOptions = {}) {
  const options = {
    module: ts.ModuleKind.ESNext,
    moduleResolution: ts.ModuleResolutionKind.Bundler,
    noEmit: true,
    strict: true,
    target: ts.ScriptTarget.ES2022,
    ...extraOptions,
  };
  const program = ts.createProgram(sourcePaths, options);
  const diagnostics = ts.getPreEmitDiagnostics(program);
  // reject every compiler diagnostic in the reachable roots
  if (diagnostics.length > 0) {
    throw new ScheduleGenerationError(
      `typescript compiler rejected schedule contracts:\n${diagnostics
        .map((diagnostic) =>
          ts.flattenDiagnosticMessageText(diagnostic.messageText, "\n")
        )
        .join("\n")}`
    );
  }
  const sourceFiles = sourcePaths.map((sourcePath) =>
    program.getSourceFile(sourcePath)
  );
  // require all canonical roots
  if (sourceFiles.some((sourceFile) => sourceFile === undefined)) {
    throw new ScheduleGenerationError(
      "compiler did not load all schedule roots"
    );
  }
  return {
    checker: program.getTypeChecker(),
    isDefaultLibrary: (sourceFile) =>
      program.isSourceFileDefaultLibrary(sourceFile),
    sourceFiles,
  };
}

// build the reachable schedule schema
function buildSchema(
  sourceFiles,
  checker,
  {
    roots = SCHEDULE_ROOTS,
    exactInterfaceFields = new Map(),
    exactLiteralAliasUnions = new Map(),
    exactLiteralValues = new Map(),
    exactNumberLiterals = new Map(),
    exactStringTuples = new Map(),
    interfaceBases = ALLOWED_INTERFACE_BASES,
    tupleEnums = new Map(),
    namedNumberTuples = new Map(),
    omittedIntersections = new Map(),
    taggedUnions = new Map(),
    isDefaultLibrary,
  } = {}
) {
  const declarations = collectDeclarations(sourceFiles);
  const aliases = new Map();
  const interfaces = new Map();
  const enums = new Map();
  const numberLiterals = new Map();
  const stringTuples = new Map();
  const tagged = new Map();
  const inlineNodes = new Map();
  const visiting = new Set();

  // register one literal enum
  function registerEnum(name, values, label) {
    const expected = exactLiteralValues.get(label);
    // preserve reviewed literal families without admitting a widened wire value
    if (expected && JSON.stringify(expected) !== JSON.stringify(values)) {
      throw new ScheduleGenerationError(
        `${label}: expected exact literals ${expected.join(", ")}`
      );
    }
    const prior = enums.get(name);
    // require stable repeated declarations
    if (prior && JSON.stringify(prior) !== JSON.stringify(values)) {
      throw new ScheduleGenerationError(`${label}: conflicting enum ${name}`);
    }
    // a field-derived enum cannot shadow a canonical alias or object
    if (
      interfaces.has(name) ||
      aliases.has(name) ||
      (declarations.has(name) && name !== label)
    ) {
      throw new ScheduleGenerationError(
        `${label}: colliding Rust enum ${name}`
      );
    }
    // don't emit multiple rust variants that normalize to the same name
    if (new Set(values.map(rustTypeName)).size !== values.length) {
      throw new ScheduleGenerationError(
        `${label}: duplicate Rust enum variant`
      );
    }
    enums.set(name, values);
    return { kind: "reference", name };
  }

  // register one exact marker type without colliding with another schema node
  function registerExactMarker(collection, name, value, label) {
    const prior = collection.get(name);
    // require repeated uses of a marker to carry the same exact value
    if (prior && JSON.stringify(prior) !== JSON.stringify(value)) {
      throw new ScheduleGenerationError(`${label}: conflicting exact marker`);
    }
    // keep generated marker names distinct from canonical declarations and objects
    if (
      declarations.has(name) ||
      aliases.has(name) ||
      enums.has(name) ||
      interfaces.has(name) ||
      (collection !== numberLiterals && numberLiterals.has(name)) ||
      (collection !== stringTuples && stringTuples.has(name))
    ) {
      throw new ScheduleGenerationError(
        `${label}: colliding exact marker ${name}`
      );
    }
    collection.set(name, value);
    return { kind: "reference", name };
  }

  // flatten only one explicitly reviewed union of local literal aliases
  function parseExactLiteralAliasUnion(node, context, rule) {
    // require the same two family references in their canonical order
    if (
      !ts.isUnionTypeNode(node) ||
      node.types.length !== rule.aliases.length
    ) {
      throw new ScheduleGenerationError(
        `${context}: expected exact literal alias union ${rule.aliases.join(" | ")}`
      );
    }
    const values = [];
    // prove every family reference resolves to its admitted local declaration
    for (const [index, member] of node.types.entries()) {
      const expectedName = rule.aliases[index];
      if (
        !ts.isTypeReferenceNode(member) ||
        member.typeArguments?.length ||
        !ts.isIdentifier(member.typeName) ||
        member.typeName.text !== expectedName ||
        checker.getSymbolAtLocation(member.typeName)?.declarations?.length !==
          1 ||
        checker.getSymbolAtLocation(member.typeName)?.declarations?.[0] !==
          declarations.get(expectedName)
      ) {
        throw new ScheduleGenerationError(
          `${context}: expected exact literal alias union ${rule.aliases.join(" | ")}`
        );
      }
      ensureDeclaration(expectedName, context);
      const family = enums.get(expectedName);
      // require each canonical family to remain a closed literal enum
      if (!family) {
        throw new ScheduleGenerationError(
          `${context}: ${expectedName} must be a literal enum`
        );
      }
      values.push(...family);
    }
    return registerEnum(rule.rustName, values, context);
  }

  // parse one closed type node
  function parseType(node, context, indirect = false) {
    // materialize only explicitly configured Omit-plus-object intersections
    if (omittedIntersections.has(context)) {
      return parseOmittedIntersection(
        node,
        context,
        omittedIntersections.get(context)
      );
    }
    // map typescript primitives explicitly
    if (node.kind === ts.SyntaxKind.StringKeyword) return { kind: "string" };
    if (node.kind === ts.SyntaxKind.NumberKeyword) return { kind: "number" };
    if (node.kind === ts.SyntaxKind.BooleanKeyword) return { kind: "boolean" };
    // map homogeneous arrays
    if (ts.isArrayTypeNode(node)) {
      return {
        item: parseType(node.elementType, `${context}[]`, true),
        kind: "array",
      };
    }
    // map the reviewed fixed camera point tuple without widening its arity
    if (ts.isTupleTypeNode(node)) {
      const expected = exactStringTuples.get(context);
      // project one fixed string tuple as an exact marker rather than an open array
      if (expected) {
        const actual = node.elements.map((element) =>
          ts.isLiteralTypeNode(element) && ts.isStringLiteral(element.literal)
            ? element.literal.text
            : undefined
        );
        if (JSON.stringify(actual) !== JSON.stringify(expected)) {
          throw new ScheduleGenerationError(
            `${context}: expected exact string tuple [${expected.join(", ")}]`
          );
        }
        return registerExactMarker(
          stringTuples,
          rustTypeName(context),
          expected,
          context
        );
      }
      if (
        node.elements.length !== 2 ||
        node.elements.some(
          (element) => element.kind !== ts.SyntaxKind.NumberKeyword
        )
      ) {
        throw new ScheduleGenerationError(
          `${context}: tuple must be exactly [number, number]`
        );
      }
      return { item: { kind: "number" }, kind: "tuple", length: 2 };
    }
    // map references only through admitted declarations
    if (ts.isTypeReferenceNode(node)) {
      const sourceName = typeReferenceName(node, context);
      // map the one canonical string-keyed record shape explicitly
      if (sourceName === "Record") {
        const [keyType, valueType] = node.typeArguments ?? [];
        const declaration = checker.getSymbolAtLocation(
          node.typeName
        )?.declarations;
        // preserve only javascript object string keys
        if (
          node.typeArguments?.length !== 2 ||
          keyType.kind !== ts.SyntaxKind.StringKeyword ||
          declaration?.length !== 1 ||
          !isDefaultLibrary?.(declaration[0].getSourceFile())
        ) {
          throw new ScheduleGenerationError(
            `${context}: Record must be Record<string, Value>`
          );
        }
        return {
          kind: "record",
          value: parseType(valueType, `${context}{}`, true),
        };
      }
      // reject generic utility types
      if (node.typeArguments?.length) {
        throw new ScheduleGenerationError(
          `${context}: generic ${sourceName} is unsupported`
        );
      }
      const sourceSymbol = checker.getSymbolAtLocation(node.typeName);
      // require one compiler-resolved symbol
      if (!sourceSymbol) {
        throw new ScheduleGenerationError(
          `${context}: unresolved type ${sourceName}`
        );
      }
      const targetSymbol =
        sourceSymbol.flags & ts.SymbolFlags.Alias
          ? checker.getAliasedSymbol(sourceSymbol)
          : sourceSymbol;
      const targetDeclarations = targetSymbol.declarations ?? [];
      // reject merged or out-of-provenance type references
      if (targetDeclarations.length !== 1) {
        throw new ScheduleGenerationError(
          `${context}: type ${sourceName} must resolve to one admitted declaration`
        );
      }
      const [targetDeclaration] = targetDeclarations;
      const targetName =
        (ts.isInterfaceDeclaration(targetDeclaration) ||
          ts.isTypeAliasDeclaration(targetDeclaration) ||
          ts.isEnumDeclaration(targetDeclaration)) &&
        targetDeclaration.name.text;
      // require the compiler target to be one exact admitted root declaration
      if (!targetName || declarations.get(targetName) !== targetDeclaration) {
        throw new ScheduleGenerationError(
          `${context}: type ${sourceName} resolves outside admitted schedule roots`
        );
      }
      // admit recursive references only through an allocating container
      if (visiting.has(targetName)) {
        if (!indirect) {
          throw new ScheduleGenerationError(
            `${context}: recursive type ${targetName} requires an array or record`
          );
        }
        return { kind: "reference", name: targetName };
      }
      ensureDeclaration(targetName, context);
      return { kind: "reference", name: targetName };
    }
    // map inline closed objects to deterministic named structs
    if (ts.isTypeLiteralNode(node)) {
      const name = rustTypeName(context);
      ensureInlineInterface(name, node, context);
      return { kind: "reference", name };
    }
    // map nullable and literal unions
    if (ts.isUnionTypeNode(node)) {
      const exactAliasUnion = exactLiteralAliasUnions.get(context);
      // keep reviewed camera area families separate and complete
      if (exactAliasUnion) {
        return parseExactLiteralAliasUnion(node, context, exactAliasUnion);
      }
      const nonNull = node.types.filter((member) => !isNullType(member));
      const hasNull = nonNull.length !== node.types.length;
      // preserve required null separately from absence
      if (hasNull && nonNull.length === 1) {
        return {
          inner: parseType(nonNull[0], context, indirect),
          kind: "nullable",
        };
      }
      const literals = node.types.filter(
        (member) =>
          ts.isLiteralTypeNode(member) && ts.isStringLiteral(member.literal)
      );
      // map closed string literal unions
      if (!hasNull && literals.length === node.types.length) {
        const values = literals.map((member) => member.literal.text);
        return registerEnum(rustTypeName(context), values, context);
      }
      const referencedLiterals = [];
      // flatten only closed admitted string-literal aliases in a union
      for (const member of node.types) {
        if (!ts.isTypeReferenceNode(member)) {
          referencedLiterals.length = 0;
          break;
        }
        typeReferenceName(member, context);
        const symbol = checker.getSymbolAtLocation(member.typeName);
        const resolved =
          symbol &&
          (symbol.flags & ts.SymbolFlags.Alias
            ? checker.getAliasedSymbol(symbol)
            : symbol);
        const [memberDeclaration] = resolved?.declarations ?? [];
        if (
          !memberDeclaration ||
          resolved.declarations.length !== 1 ||
          declarations.get(memberDeclaration.name?.text) !==
            memberDeclaration ||
          !ts.isTypeAliasDeclaration(memberDeclaration) ||
          !ts.isUnionTypeNode(memberDeclaration.type) ||
          !memberDeclaration.type.types.every(
            (nested) =>
              ts.isLiteralTypeNode(nested) && ts.isStringLiteral(nested.literal)
          )
        ) {
          referencedLiterals.length = 0;
          break;
        }
        referencedLiterals.push(
          ...memberDeclaration.type.types.map((nested) => nested.literal.text)
        );
      }
      // retain the exact combined wire literals under the field-derived enum
      if (referencedLiterals.length > 0) {
        return registerEnum(rustTypeName(context), referencedLiterals, context);
      }
      throw new ScheduleGenerationError(
        `${context}: unsupported union ${node.getText()}`
      );
    }
    // map one direct string literal
    if (ts.isLiteralTypeNode(node) && ts.isStringLiteral(node.literal)) {
      return registerEnum(rustTypeName(context), [node.literal.text], context);
    }
    // preserve one reviewed numeric discriminant as an exact marker type
    if (ts.isLiteralTypeNode(node) && ts.isNumericLiteral(node.literal)) {
      const expected = exactNumberLiterals.get(context);
      if (node.literal.getText() !== String(expected)) {
        throw new ScheduleGenerationError(
          `${context}: expected exact numeric literal ${expected}`
        );
      }
      return registerExactMarker(
        numberLiterals,
        rustTypeName(context),
        expected,
        context
      );
    }
    throw new ScheduleGenerationError(
      `${context}: unsupported ${ts.SyntaxKind[node.kind]} ${node.getText()}`
    );
  }

  // flatten a reviewed intersection without silently dropping inherited fields
  function parseOmittedIntersection(node, label, rule) {
    const [omission, extra] = ts.isIntersectionTypeNode(node) ? node.types : [];
    if (
      node.types?.length !== 2 ||
      !omission ||
      !extra ||
      !ts.isTypeReferenceNode(omission) ||
      typeReferenceName(omission, label) !== "Omit" ||
      !ts.isTypeLiteralNode(extra)
    ) {
      throw new ScheduleGenerationError(
        `${label}: expected exact Omit plus object`
      );
    }
    const [target, omitKey] = omission.typeArguments ?? [];
    const builtin = checker.getSymbolAtLocation(
      omission.typeName
    )?.declarations;
    const targetNode = declarations.get(rule.base);
    // preserve compiler provenance of the utility and the omitted base declaration
    if (
      builtin?.length !== 1 ||
      !isDefaultLibrary?.(builtin[0].getSourceFile()) ||
      omission.typeArguments?.length !== 2 ||
      !target ||
      !ts.isTypeReferenceNode(target) ||
      target.typeArguments?.length ||
      checker.getSymbolAtLocation(target.typeName)?.declarations?.[0] !==
        targetNode ||
      !targetNode ||
      !ts.isInterfaceDeclaration(targetNode) ||
      !omitKey ||
      !ts.isLiteralTypeNode(omitKey) ||
      !ts.isStringLiteral(omitKey.literal) ||
      omitKey.literal.text !== rule.field
    ) {
      throw new ScheduleGenerationError(
        `${label}: Omit must remove ${rule.base}.${rule.field}`
      );
    }
    const name = rustTypeName(label);
    const inherited = interfaceFields(targetNode, rule.base);
    const retained = inherited.filter((field) => field.name !== rule.field);
    if (
      retained.length + 1 !== inherited.length ||
      interfaces.has(name) ||
      aliases.has(name) ||
      enums.has(name) ||
      declarations.has(name)
    ) {
      throw new ScheduleGenerationError(
        `${label}: missing omitted key or colliding Rust type`
      );
    }
    const fields = [...retained, ...interfaceFields(extra, name)];
    if (
      new Set(fields.map((field) => rustFieldName(field.name))).size !==
      fields.length
    ) {
      throw new ScheduleGenerationError(
        `${label}: conflicting intersection fields`
      );
    }
    interfaces.set(name, { fields });
    return { kind: "reference", name };
  }

  // read a typed exported indexed alias backed by an immutable literal tuple
  function parseTupleEnum(declaration, name, valueName) {
    const indexed = declaration.type;
    const query =
      ts.isIndexedAccessTypeNode(indexed) &&
      ts.isParenthesizedTypeNode(indexed.objectType)
        ? indexed.objectType.type
        : undefined;
    if (
      !query ||
      !ts.isTypeQueryNode(query) ||
      !ts.isIdentifier(query.exprName) ||
      query.exprName.text !== valueName ||
      indexed.indexType.kind !== ts.SyntaxKind.NumberKeyword
    ) {
      throw new ScheduleGenerationError(
        `${name}: expected (typeof ${valueName})[number]`
      );
    }
    const located = checker.getSymbolAtLocation(query.exprName)?.declarations;
    const item = located?.[0];
    const init =
      item && ts.isVariableDeclaration(item) ? item.initializer : undefined;
    // preserve exact literal order without executing the Typescript value
    if (
      located?.length !== 1 ||
      item.getSourceFile() !== declaration.getSourceFile() ||
      !(item.parent.flags & ts.NodeFlags.Const) ||
      !init ||
      !ts.isAsExpression(init) ||
      init.type.getText() !== "const" ||
      !ts.isArrayLiteralExpression(init.expression) ||
      !init.expression.elements.length ||
      !init.expression.elements.every(ts.isStringLiteral)
    ) {
      throw new ScheduleGenerationError(
        `${name}: ${valueName} must be an as-const string tuple`
      );
    }
    registerEnum(
      name,
      init.expression.elements.map((element) => element.text),
      name
    );
  }

  // read one interface's complete property list
  function interfaceFields(declaration, name, omittedField) {
    // reject generics that would otherwise erase fields
    if (declaration.typeParameters?.length) {
      throw new ScheduleGenerationError(
        `${name}: interface inheritance and generics are unsupported`
      );
    }
    const fields = [];
    const names = new Set();
    const rustNames = new Set();
    const expectedBase = interfaceBases.get(name);
    const heritage = declaration.heritageClauses ?? [];
    // flatten only the reviewed canonical quote-request inheritance edge
    if (expectedBase) {
      const [clause] = heritage;
      const [base] = clause?.types ?? [];
      if (
        heritage.length !== 1 ||
        clause.token !== ts.SyntaxKind.ExtendsKeyword ||
        clause.types.length !== 1 ||
        !ts.isIdentifier(base.expression) ||
        base.expression.text !== expectedBase ||
        base.typeArguments?.length
      ) {
        throw new ScheduleGenerationError(
          `${name}: expected exact inheritance from ${expectedBase}`
        );
      }
      const baseDeclaration = declarations.get(expectedBase);
      if (!baseDeclaration || !ts.isInterfaceDeclaration(baseDeclaration)) {
        throw new ScheduleGenerationError(
          `${name}: inherited interface ${expectedBase} is not admitted`
        );
      }
      // retain inherited properties before the derived declaration's own fields
      for (const field of interfaceFields(baseDeclaration, expectedBase)) {
        names.add(field.name);
        rustNames.add(rustFieldName(field.name));
        fields.push(field);
      }
    } else if (heritage.length) {
      throw new ScheduleGenerationError(
        `${name}: interface inheritance and generics are unsupported`
      );
    }
    // inspect every member without omission
    for (const member of declaration.members) {
      if (
        !ts.isPropertySignature(member) ||
        !member.type ||
        member.modifiers?.length ||
        member.initializer
      ) {
        throw new ScheduleGenerationError(
          `${name}: methods, modifiers, initializers, and untyped members are unsupported`
        );
      }
      const fieldName = propertyName(member.name, name);
      // reject duplicate wire keys
      if (names.has(fieldName)) {
        throw new ScheduleGenerationError(
          `${name}: duplicate field ${fieldName}`
        );
      }
      if (rustNames.has(rustFieldName(fieldName))) {
        throw new ScheduleGenerationError(
          `${name}: colliding Rust field ${fieldName}`
        );
      }
      names.add(fieldName);
      rustNames.add(rustFieldName(fieldName));
      // the tagged enum stores its discriminant in the variant itself
      if (fieldName === omittedField) continue;
      fields.push({
        name: fieldName,
        optional: member.questionToken !== undefined,
        type: parseType(member.type, `${name}.${fieldName}`),
      });
    }
    const expectedFields = exactInterfaceFields.get(name);
    // prohibit transport error details or other unreviewed SSR frame fields
    if (
      expectedFields &&
      JSON.stringify(fields.map((field) => field.name)) !==
        JSON.stringify(expectedFields)
    ) {
      throw new ScheduleGenerationError(
        `${name}: expected exact fields ${expectedFields.join(", ")}`
      );
    }
    return fields;
  }

  // admit only closed literal tag expressions and the reviewed built-in exclusion
  function admittedTagExpression(node, state) {
    // a literal or union of literals never resolves through an external module
    const literalSet = (value) =>
      (ts.isUnionTypeNode(value) ? value.types : [value]).every(
        (part) => ts.isLiteralTypeNode(part) && ts.isStringLiteral(part.literal)
      );
    // prove the full local tag enum by declaration identity, not by its spelling
    const localState = (value) =>
      ts.isTypeReferenceNode(value) &&
      !value.typeArguments?.length &&
      checker.getSymbolAtLocation(value.typeName)?.declarations?.[0] ===
        declarations.get(state);
    if (literalSet(node) || localState(node)) return true;
    if (
      !ts.isTypeReferenceNode(node) ||
      !ts.isIdentifier(node.typeName) ||
      node.typeName.text !== "Exclude" ||
      node.typeArguments?.length !== 2
    )
      return false;
    const utility = checker.getSymbolAtLocation(node.typeName)?.declarations;
    const [base, removed] = node.typeArguments;
    return (
      utility?.length === 1 &&
      isDefaultLibrary?.(utility[0].getSourceFile()) &&
      localState(base) &&
      literalSet(removed)
    );
  }

  // split compiler-resolved discriminant unions without widening any variant
  function parseTaggedUnion(declaration, name, { key, state }) {
    if (
      !ts.isTypeAliasDeclaration(declaration) ||
      declaration.typeParameters?.length ||
      !ts.isUnionTypeNode(declaration.type)
    ) {
      throw new ScheduleGenerationError(
        `${name}: expected a tagged object union`
      );
    }
    ensureDeclaration(state, name);
    const stateValues = enums.get(state);
    if (!stateValues) {
      throw new ScheduleGenerationError(
        `${name}: ${state} must be a literal enum`
      );
    }
    const variants = new Map();
    // retain each branch payload for precisely the tags resolved by TypeScript
    for (const branch of declaration.type.types) {
      if (!ts.isTypeLiteralNode(branch)) {
        throw new ScheduleGenerationError(
          `${name}: expected a tagged object branch`
        );
      }
      const tags = branch.members.filter(
        (member) =>
          ts.isPropertySignature(member) &&
          propertyName(member.name, name) === key
      );
      const [tag] = tags;
      if (tags.length !== 1 || !tag.type || tag.questionToken) {
        throw new ScheduleGenerationError(
          `${name}: expected one required ${key} tag`
        );
      }
      if (!admittedTagExpression(tag.type, state)) {
        throw new ScheduleGenerationError(
          `${name}: ${key} must resolve to canonical ${state} literals from a local declaration or built-in Exclude`
        );
      }
      const type = checker.getTypeFromTypeNode(tag.type);
      const types = type.isUnion() ? type.types : [type];
      const values = [];
      for (const member of types) {
        if (!member.isStringLiteral() || !stateValues.includes(member.value)) {
          throw new ScheduleGenerationError(
            `${name}: ${key} must resolve to canonical ${state} literals`
          );
        }
        if (variants.has(member.value)) {
          throw new ScheduleGenerationError(
            `${name}: overlapping tag ${member.value}`
          );
        }
        values.push(member.value);
      }
      // use the sorted tag set to keep inline payload names independent of branch order
      const suffix = [...values].sort().map(rustTypeName).join("");
      const fields = interfaceFields(branch, `${name}.By${suffix}`, key);
      for (const value of values) variants.set(value, fields);
    }
    if (variants.size !== stateValues.length) {
      throw new ScheduleGenerationError(`${name}: unhandled ${state} literal`);
    }
    return {
      state,
      variants: stateValues.map((value) => ({
        value,
        fields: variants.get(value),
      })),
    };
  }

  // keep the exact position and meaning of each explicitly reviewed numeric slot
  function parseNamedNumberTuple(declaration, name, labels) {
    const tuple = ts.isTypeAliasDeclaration(declaration) && declaration.type;
    if (
      !tuple ||
      declaration.typeParameters?.length ||
      !ts.isTupleTypeNode(tuple) ||
      tuple.elements.length !== labels.length ||
      tuple.elements.some(
        (member, index) =>
          !ts.isNamedTupleMember(member) ||
          member.name.text !== labels[index] ||
          member.type.kind !== ts.SyntaxKind.NumberKeyword ||
          member.questionToken ||
          member.dotDotDotToken
      )
    ) {
      throw new ScheduleGenerationError(
        `${name}: expected exact numeric slots [${labels.join(", ")}]`
      );
    }
    return {
      item: { kind: "number" },
      kind: "tuple",
      labels,
      length: labels.length,
    };
  }

  // register one inline interface
  function ensureInlineInterface(name, declaration, context) {
    // allow reuse of the same source node, not two names that merely normalize alike
    if (inlineNodes.get(name) === declaration) return;
    if (
      declarations.has(name) ||
      interfaces.has(name) ||
      aliases.has(name) ||
      enums.has(name)
    ) {
      throw new ScheduleGenerationError(
        `${context}: colliding Rust type ${name}`
      );
    }
    if (visiting.has(name)) {
      throw new ScheduleGenerationError(`${context}: recursive inline object`);
    }
    visiting.add(name);
    interfaces.set(name, {
      fields: interfaceFields(declaration, name),
    });
    inlineNodes.set(name, declaration);
    visiting.delete(name);
  }

  // register one named interface or literal alias
  function ensureDeclaration(name, context) {
    // preserve already completed nodes
    if (
      aliases.has(name) ||
      interfaces.has(name) ||
      enums.has(name) ||
      tagged.has(name)
    )
      return;
    if (visiting.has(name)) {
      throw new ScheduleGenerationError(`${context}: recursive type ${name}`);
    }
    const declaration = declarations.get(name);
    // reject dependencies outside the admitted roots
    if (!declaration) {
      throw new ScheduleGenerationError(`${context}: unresolved type ${name}`);
    }
    visiting.add(name);
    // reject generic aliases before any literal or container projection
    if (
      ts.isTypeAliasDeclaration(declaration) &&
      declaration.typeParameters?.length
    ) {
      throw new ScheduleGenerationError(`${name}: generics are unsupported`);
    }
    // project an explicitly admitted discriminated union into sealed variants
    if (taggedUnions.has(name)) {
      tagged.set(
        name,
        parseTaggedUnion(declaration, name, taggedUnions.get(name))
      );
      visiting.delete(name);
      return;
    }
    // do not accept an interface, open array, or reordered labels for this alias
    if (namedNumberTuples.has(name)) {
      aliases.set(
        name,
        parseNamedNumberTuple(declaration, name, namedNumberTuples.get(name))
      );
      visiting.delete(name);
      return;
    }
    // read named interfaces
    if (ts.isInterfaceDeclaration(declaration)) {
      interfaces.set(name, {
        fields: interfaceFields(declaration, name),
      });
      visiting.delete(name);
      return;
    }
    // require typescript enums to remain string-valued and closed
    if (ts.isEnumDeclaration(declaration)) {
      const values = declaration.members.map((member) => {
        // reject computed or numeric enum members
        if (!member.initializer || !ts.isStringLiteral(member.initializer)) {
          throw new ScheduleGenerationError(
            `${name}: enum members must have string literal values`
          );
        }
        return member.initializer.text;
      });
      registerEnum(name, values, name);
      visiting.delete(name);
      return;
    }
    // a reviewed indexed enum is emitted directly from its compiler-bound tuple
    if (tupleEnums.has(name)) {
      parseTupleEnum(declaration, name, tupleEnums.get(name));
      visiting.delete(name);
      return;
    }
    // retain template-literal string aliases without inventing a wire wrapper
    if (ts.isTemplateLiteralTypeNode(declaration.type)) {
      aliases.set(name, { kind: "string" });
      visiting.delete(name);
      return;
    }
    // retain only the reviewed public camera response record alias
    if (ALLOWED_RECORD_ALIASES.has(name)) {
      const descriptor = parseType(declaration.type, name);
      if (descriptor.kind !== "record") {
        throw new ScheduleGenerationError(
          `${name}: expected exact string-keyed record alias`
        );
      }
      aliases.set(name, descriptor);
      visiting.delete(name);
      return;
    }
    // retain the reviewed fixed camera point tuple alias
    if (ALLOWED_TUPLE_ALIASES.has(name)) {
      const descriptor = parseType(declaration.type, name);
      if (descriptor.kind !== "tuple" || descriptor.length !== 2) {
        throw new ScheduleGenerationError(
          `${name}: expected exact two-number tuple alias`
        );
      }
      aliases.set(name, descriptor);
      visiting.delete(name);
      return;
    }
    // require aliases to remain closed literal enums
    const descriptor = parseType(declaration.type, name);
    if (descriptor.kind !== "reference" || descriptor.name !== name) {
      throw new ScheduleGenerationError(
        `${name}: aliases must be closed string literal unions`
      );
    }
    visiting.delete(name);
  }

  // cover each selected export and every compiler-resolved reachable declaration
  for (const root of roots) ensureDeclaration(root, root);
  return {
    aliases: Object.fromEntries(
      [...aliases.entries()].sort(([a], [b]) => a.localeCompare(b))
    ),
    enums: Object.fromEntries(
      [...enums.entries()].sort(([a], [b]) => a.localeCompare(b))
    ),
    interfaces: Object.fromEntries(
      [...interfaces.entries()].sort(([a], [b]) => a.localeCompare(b))
    ),
    ...(numberLiterals.size
      ? {
          numberLiterals: Object.fromEntries(
            [...numberLiterals.entries()].sort(([a], [b]) => a.localeCompare(b))
          ),
        }
      : {}),
    roots: [...roots].sort(),
    ...(stringTuples.size
      ? {
          stringTuples: Object.fromEntries(
            [...stringTuples.entries()].sort(([a], [b]) => a.localeCompare(b))
          ),
        }
      : {}),
    // preserve existing schema identities when no tagged model was requested
    ...(tagged.size ? { tagged: Object.fromEntries(tagged) } : {}),
  };
}

// render one schema descriptor as rust
function renderType(descriptor) {
  switch (descriptor.kind) {
    case "array":
      return `Vec<${renderType(descriptor.item)}>`;
    case "boolean":
      return "bool";
    case "nullable":
      return `Option<${renderType(descriptor.inner)}>`;
    case "number":
      return "TsNumber";
    case "reference":
      return descriptor.name;
    case "record":
      return `BTreeMap<String, ${renderType(descriptor.value)}>`;
    case "string":
      return "String";
    case "tuple":
      return `[${renderType(descriptor.item)}; ${descriptor.length}]`;
    default:
      throw new ScheduleGenerationError(
        `renderer received unsupported descriptor ${descriptor.kind}`
      );
  }
}

// render one literal enum
function renderEnum(name, values) {
  const variants = values
    .map((value) => `    ${rustTypeName(value)},`)
    .join("\n");
  const asStrings = values
    .map(
      (value) =>
        `            Self::${rustTypeName(value)} => ${rustString(value)},`
    )
    .join("\n");
  const parses = values
    .map(
      (value) =>
        `            ${rustString(value)} => Some(Self::${rustTypeName(value)}),`
    )
    .join("\n");
  return `#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub enum ${name} {
${variants}
}

impl ${name} {
    /// return the canonical typescript literal
    pub const fn as_str(self) -> &'static str {
        match self {
${asStrings}
        }
    }

    /// parse one exact canonical typescript literal
    pub fn parse(value: &str) -> Option<Self> {
        match value {
${parses}
            _ => None,
        }
    }
}`;
}

// render one exact numeric literal as a closed contract marker
function renderNumberLiteral(name, value) {
  return `#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub struct ${name};

impl ${name} {
    /// return the exact canonical typescript numeric literal
    pub const VALUE: TsNumber = ${value}.0;
}`;
}

// render one exact string tuple as a closed contract marker
function renderStringTuple(name, values) {
  return `#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub struct ${name};

impl ${name} {
    /// return the exact canonical typescript tuple
    pub const VALUE: [&'static str; ${values.length}] = [${values
      .map(rustString)
      .join(", ")}];
}`;
}

// render one closed interface
function renderInterface(name, definition) {
  const fields = definition.fields
    .map((field) => {
      const base = renderType(field.type);
      const rustType = field.optional ? `Option<${base}>` : base;
      return `    pub ${rustFieldName(field.name)}: ${rustType},`;
    })
    .join("\n");
  return `#[derive(Clone, Debug, PartialEq)]
pub struct ${name} {
${fields}
}`;
}

// normalize generated rust through the installed pinned formatter
function formatRust(source) {
  const result = spawnSync(
    "rustfmt",
    ["--edition", "2024", "--emit", "stdout"],
    { encoding: "utf8", input: source, maxBuffer: 4 * 1024 * 1024 }
  );
  // reject formatter execution failure
  if (result.error) {
    throw new ScheduleGenerationError(
      `rustfmt failed: ${result.error.message}`
    );
  }
  // reject invalid emitted rust
  if (result.status !== 0) {
    throw new ScheduleGenerationError(
      `rustfmt rejected generated schedule: ${result.stderr.trim()}`
    );
  }
  return result.stdout;
}

// render shared schema sections once for each dependency-free output family
function renderSchemaSections(schema) {
  const aliases = Object.entries(schema.aliases)
    .map(
      ([name, descriptor]) =>
        `${descriptor.labels ? `/// canonical wire order: ${descriptor.labels.join(", ")}\n` : ""}pub type ${name} = ${renderType(descriptor)};`
    )
    .join("\n\n");
  const enums = Object.entries(schema.enums)
    .map(([name, values]) => renderEnum(name, values))
    .join("\n\n");
  const exacts = [
    ...Object.entries(schema.numberLiterals ?? {}).map(([name, value]) =>
      renderNumberLiteral(name, value)
    ),
    ...Object.entries(schema.stringTuples ?? {}).map(([name, values]) =>
      renderStringTuple(name, values)
    ),
  ].join("\n\n");
  const interfaces = Object.entries(schema.interfaces)
    .map(([name, definition]) => renderInterface(name, definition))
    .join("\n\n");
  return { aliases, enums, exacts, interfaces };
}

// discover every data export, requiring explicit handling for each runtime value
function contractExports(source, checker, label, valueKinds) {
  const module = checker.getSymbolAtLocation(source);
  if (!module)
    throw new ScheduleGenerationError(`${label}: missing compiler module`);
  const values = new Map();
  const roots = [];
  // do not auto-ignore a future value, callable, alias, or mixed export
  for (const symbol of checker.getExportsOfModule(module)) {
    const name = symbol.getName();
    const [definition] = symbol.declarations ?? [];
    if (
      symbol.declarations?.length !== 1 ||
      definition.getSourceFile() !== source
    ) {
      throw new ScheduleGenerationError(
        `${label}: nonlocal or merged export ${name}`
      );
    }
    if (valueKinds.has(name) && ts.isVariableDeclaration(definition)) {
      const signatures = checker
        .getTypeOfSymbolAtLocation(symbol, definition)
        .getCallSignatures();
      if (valueKinds.get(name) !== signatures.length > 0) {
        throw new ScheduleGenerationError(
          `${label}: value kind changed for ${name}`
        );
      }
      values.set(name, definition);
    } else if (
      ts.isInterfaceDeclaration(definition) ||
      ts.isTypeAliasDeclaration(definition) ||
      ts.isEnumDeclaration(definition)
    ) {
      roots.push(name);
    } else {
      throw new ScheduleGenerationError(
        `${label}: unclassified export ${name}`
      );
    }
  }
  if (values.size !== valueKinds.size) {
    throw new ScheduleGenerationError(`${label}: a reviewed value is missing`);
  }
  return { roots, values };
}

// require one module to expose exactly the reviewed local data declarations
function exactDataExports(source, checker, label, expectedNames) {
  const { roots } = contractExports(source, checker, label, new Map());
  const expected = new Set(expectedNames);
  const unexpected = roots.filter((name) => !expected.has(name));
  const present = new Set(roots);
  const missing = expectedNames.filter((name) => !present.has(name));
  // reject new or missing exports instead of silently broadening the generated root set
  if (unexpected.length || missing.length) {
    throw new ScheduleGenerationError(
      `${label}: unexpected data exports [${unexpected.join(", ")}], missing data exports [${missing.join(", ")}]`
    );
  }
  return expectedNames;
}

// require selected local interfaces to remain direct exports
function requireExportedInterfaces(source, checker, label, roots) {
  const module = checker.getSymbolAtLocation(source);
  // require the canonical source to remain a compiler module
  if (!module) {
    throw new ScheduleGenerationError(`${label}: missing compiler module`);
  }
  const exported = new Map(
    checker
      .getExportsOfModule(module)
      .map((symbol) => [symbol.getName(), symbol])
  );
  // validate only the explicitly linked roots without classifying other exports
  for (const name of roots) {
    const symbol = exported.get(name);
    const [declaration] = symbol?.declarations ?? [];
    // require one local interface declaration with direct export provenance
    if (
      symbol?.declarations?.length !== 1 ||
      !declaration ||
      declaration.getSourceFile() !== source ||
      !ts.isInterfaceDeclaration(declaration)
    ) {
      throw new ScheduleGenerationError(
        `${label}: missing exact exported interface ${name}`
      );
    }
  }
}

// read one exported enum-member array without executing typescript
function exactEnumMemberArray(source, checker, label, enumName, valueName) {
  const module = checker.getSymbolAtLocation(source);
  // require the canonical source to remain a compiler module
  if (!module) {
    throw new ScheduleGenerationError(`${label}: missing compiler module`);
  }
  const exported = new Map(
    checker
      .getExportsOfModule(module)
      .map((symbol) => [symbol.getName(), symbol])
  );
  const enumDeclarations = exported.get(enumName)?.declarations ?? [];
  const valueDeclarations = exported.get(valueName)?.declarations ?? [];
  const enumDeclaration = enumDeclarations[0];
  const valueDeclaration = valueDeclarations[0];
  // require one direct enum and one direct const declaration
  if (
    enumDeclarations.length !== 1 ||
    valueDeclarations.length !== 1 ||
    !enumDeclaration ||
    !valueDeclaration ||
    enumDeclaration.getSourceFile() !== source ||
    valueDeclaration.getSourceFile() !== source ||
    !ts.isEnumDeclaration(enumDeclaration) ||
    !ts.isVariableDeclaration(valueDeclaration) ||
    !(valueDeclaration.parent.flags & ts.NodeFlags.Const) ||
    !valueDeclaration.initializer ||
    !ts.isArrayLiteralExpression(valueDeclaration.initializer)
  ) {
    throw new ScheduleGenerationError(
      `${label}: ${valueName} must be one exported const ${enumName} array`
    );
  }
  const members = new Map();
  // retain exact enum member spellings and wire values
  for (const member of enumDeclaration.members) {
    const name = propertyName(member.name, `${label}.${enumName}`);
    // reject computed or numeric enum values
    if (!member.initializer || !ts.isStringLiteral(member.initializer)) {
      throw new ScheduleGenerationError(
        `${enumName}: enum members must have string literal values`
      );
    }
    members.set(name, { declaration: member, value: member.initializer.text });
  }
  const ordered = [];
  // bind every array entry to its exact enum declaration
  for (const [
    index,
    element,
  ] of valueDeclaration.initializer.elements.entries()) {
    if (
      !ts.isPropertyAccessExpression(element) ||
      !ts.isIdentifier(element.expression) ||
      element.expression.text !== enumName
    ) {
      throw new ScheduleGenerationError(
        `${label}: ${valueName}[${index}] must reference ${enumName}`
      );
    }
    const member = members.get(element.name.text);
    const declarations =
      checker.getSymbolAtLocation(element.name)?.declarations ?? [];
    // reject aliases, foreign members, and ambiguous compiler bindings
    if (
      !member ||
      declarations.length !== 1 ||
      declarations[0] !== member.declaration
    ) {
      throw new ScheduleGenerationError(
        `${label}: ${valueName}[${index}] is not an exact ${enumName} member`
      );
    }
    ordered.push(member.value);
  }
  // require every closed enum value exactly once
  if (
    ordered.length !== members.size ||
    new Set(ordered).size !== members.size
  ) {
    throw new ScheduleGenerationError(
      `${label}: ${valueName} must contain every ${enumName} member exactly once`
    );
  }
  return ordered;
}

// emit the full ad wire type graph without running application or provider code
export function generateAdContractSource({
  adPath = path.join(REPOSITORY_ROOT, "shared/contracts/ads.ts"),
} = {}) {
  const resolved = path.resolve(adPath);
  const { checker, sourceFiles, isDefaultLibrary } = createCompiler(
    [resolved],
    {
      resolveJsonModule: true,
    }
  );
  const [ads] = sourceFiles;
  const { roots } = contractExports(
    ads,
    checker,
    "ads",
    new Map([
      ["AD_SLOT_IDS", false],
      ["getAdPlacementKey", true],
      ["parseAdPlacementKey", true],
    ])
  );
  // the canonical slot type must remain a public export
  if (!roots.includes("AdSlotId")) {
    throw new ScheduleGenerationError("ads: a reviewed slot type is missing");
  }
  const schema = buildSchema(sourceFiles, checker, {
    roots,
    isDefaultLibrary,
    interfaceBases: new Map([["AdReportShareCreated", "AdReportShareSummary"]]),
    tupleEnums: new Map([["AdSlotId", "AD_SLOT_IDS"]]),
    omittedIntersections: new Map([
      [
        "AdCampaignReport.totals",
        { base: "AdDailyMetrics", field: "businessDate" },
      ],
    ]),
  });
  // the output prelude and prelude constructors are not free schema names
  const reserved = new Set([
    "alloc",
    "String",
    "Vec",
    "BTreeMap",
    "TsNumber",
    "Option",
    "Some",
    "None",
    "AD_SLOT_IDS",
    "AD_SCHEMA_SHA256",
    "AD_SOURCE_SHA256",
  ]);
  for (const group of [schema.aliases, schema.enums, schema.interfaces]) {
    for (const name of Object.keys(group)) {
      if (reserved.has(name)) {
        throw new ScheduleGenerationError(
          `ads: reserved Rust output name ${name}`
        );
      }
    }
  }
  const { aliases, enums, interfaces } = renderSchemaSections(schema);
  const slots = schema.enums.AdSlotId;
  if (!slots || !schema.interfaces.AdCampaignReportTotals) {
    throw new ScheduleGenerationError(
      "ads: reviewed tuple or totals projection missing"
    );
  }
  const uses = /\bBTreeMap</.test(aliases + interfaces)
    ? "collections::BTreeMap, string::String, vec::Vec"
    : "string::String, vec::Vec";
  return formatRust(`// @generated by rust/tools/generate-ad-contract.mjs; do not edit.

extern crate alloc;
use alloc::{${uses}};

pub const AD_SCHEMA_SHA256: &str = ${rustString(sha256(JSON.stringify(schema)))};
pub const AD_SOURCE_SHA256: &str = ${rustString(sha256(fs.readFileSync(resolved)))};

/// exact typescript number semantics before wire validation
pub type TsNumber = f64;

/// canonical slot order from the Typescript tuple
pub const AD_SLOT_IDS: &[AdSlotId] = &[${slots.map((slot) => `AdSlotId::${rustTypeName(slot)}`).join(", ")}];

${aliases}

${enums}

${interfaces}
`);
}

// render a sealed variant and expose its canonical discriminant
function renderTaggedUnion(name, { state, variants }) {
  const cases = variants.map(({ value, fields }) => {
    const variant = rustTypeName(value);
    // payload-free variants cannot carry an email or any other data
    if (!fields.length) return `    ${variant},`;
    const payload = fields.map((field) => {
      const base = renderType(field.type);
      return `        ${rustFieldName(field.name)}: ${field.optional ? `Option<${base}>` : base},`;
    });
    return `    ${variant} {\n${payload.join("\n")}\n    },`;
  });
  const states = variants.map(({ value, fields }) => {
    const variant = rustTypeName(value);
    return `            Self::${variant}${fields.length ? " { .. }" : ""} => ${state}::${variant},`;
  });
  return `#[derive(Clone, Debug, PartialEq)]
pub enum ${name} {
${cases.join("\n")}
}

impl ${name} {
    /// return the canonical typescript discriminant
    pub const fn state(&self) -> ${state} {
        match self {
${states.join("\n")}
        }
    }
}`;
}

// compile one module whose only admitted data values are literal constants or tuples
function generateLiteralContractSource(
  source,
  {
    label,
    output,
    prefix,
    constantNames = [],
    callableNames = [],
    interfaceBases = new Map(),
    namedNumberTuples = new Map(),
    taggedUnions = new Map(),
    tupleEnums = new Map(),
  }
) {
  const resolved = path.resolve(source);
  const { checker, sourceFiles, isDefaultLibrary } = createCompiler([resolved]);
  const { roots, values } = contractExports(
    sourceFiles[0],
    checker,
    label,
    new Map([
      ...constantNames.map((name) => [name, false]),
      ...[...tupleEnums.values()].map(({ source }) => [source, false]),
      ...callableNames.map((name) => [name, true]),
    ])
  );
  const constants = Object.fromEntries(
    constantNames.map((name) => {
      const declaration = values.get(name);
      // accept only exact inline const strings rather than evaluating expressions
      if (
        !(declaration.parent.flags & ts.NodeFlags.Const) ||
        !declaration.initializer ||
        !ts.isStringLiteral(declaration.initializer) ||
        !checker.getTypeAtLocation(declaration).isStringLiteral()
      ) {
        throw new ScheduleGenerationError(
          `${label}: ${name} must be a const string literal`
        );
      }
      return [name, declaration.initializer.text];
    })
  );
  const requiredRoots = [
    ...[...taggedUnions].flatMap(([name, { state }]) => [name, state]),
    ...[...interfaceBases].flat(),
    ...namedNumberTuples.keys(),
    ...tupleEnums.keys(),
  ];
  // explicitly reviewed relationships must remain part of the exported graph
  for (const name of requiredRoots) {
    if (!roots.includes(name)) {
      throw new ScheduleGenerationError(
        `${label}: required export ${name} is missing`
      );
    }
  }
  const schema = buildSchema(sourceFiles, checker, {
    roots,
    isDefaultLibrary,
    interfaceBases,
    namedNumberTuples,
    taggedUnions,
    tupleEnums: new Map(
      [...tupleEnums].map(([name, { source }]) => [name, source])
    ),
  });
  const reserved = new Set([
    "alloc",
    "String",
    "Vec",
    "BTreeMap",
    "TsNumber",
    "Option",
    "Some",
    "None",
    `${prefix}_SCHEMA_SHA256`,
    `${prefix}_SOURCE_SHA256`,
    ...constantNames,
    ...[...tupleEnums.values()].map(({ outputName }) => outputName),
  ]);
  const tagged = Object.entries(schema.tagged ?? {});
  for (const group of [
    schema.aliases,
    schema.enums,
    schema.interfaces,
    schema.tagged ?? {},
  ]) {
    for (const name of Object.keys(group)) {
      if (reserved.has(name)) {
        throw new ScheduleGenerationError(
          `${label}: reserved Rust output name ${name}`
        );
      }
    }
  }
  const { aliases, enums, interfaces } = renderSchemaSections(schema);
  const body = [
    aliases,
    enums,
    interfaces,
    ...tagged.map(([name, definition]) => renderTaggedUnion(name, definition)),
  ]
    .filter(Boolean)
    .join("\n\n");
  // inspect rendered type expressions, never literal text, for alloc imports
  const fieldTypes = [
    ...Object.values(schema.aliases).map(renderType),
    ...Object.values(schema.interfaces).flatMap(({ fields }) =>
      fields.map(({ type }) => renderType(type))
    ),
    ...tagged.flatMap(([, { variants }]) =>
      variants.flatMap(({ fields }) =>
        fields.map(({ type }) => renderType(type))
      )
    ),
  ].join("\n");
  const imports = [
    [/\bBTreeMap</, "collections::BTreeMap"],
    [/\bString\b/, "string::String"],
    [/\bVec</, "vec::Vec"],
  ]
    .filter(([pattern]) => pattern.test(fieldTypes))
    .map(([, name]) => name);
  // generate the ordered data constant from the same admitted enum values
  const tuples = [...tupleEnums].map(([name, { outputName }]) => {
    const values = schema.enums[name];
    if (!values) {
      throw new ScheduleGenerationError(
        `${label}: tuple enum ${name} is missing`
      );
    }
    const entries = values.map((value) => `${name}::${rustTypeName(value)}`);
    return `pub const ${outputName}: &[${name}] = &[${entries.join(", ")}];`;
  });
  return formatRust(`// @generated by rust/tools/${output}; do not edit.

${imports.length ? `extern crate alloc;\nuse alloc::{${imports.join(", ")}};` : ""}

pub const ${prefix}_SCHEMA_SHA256: &str = ${rustString(sha256(JSON.stringify({ ...schema, constants })))};
pub const ${prefix}_SOURCE_SHA256: &str = ${rustString(sha256(fs.readFileSync(resolved)))};

/// exact typescript number semantics before wire validation
pub type TsNumber = f64;

${Object.entries(constants)
  .map(([name, value]) => `pub const ${name}: &str = ${rustString(value)};`)
  .join("\n")}
${tuples.join("\n")}

${body}
`);
}

// emit the canonical iOS wire models without evaluating the Auth0 integration
export function generateIosMigrationContractSource({
  iosPath = path.join(REPOSITORY_ROOT, "shared/contracts/iosMigration.ts"),
} = {}) {
  return generateLiteralContractSource(iosPath, {
    label: "iosMigration",
    output: "generate-ios-migration-contract.mjs",
    prefix: "IOS_MIGRATION",
    constantNames: ["AUTH0_DATABASE_CONNECTION", "AUTH0_GOOGLE_CONNECTION"],
    callableNames: ["isIosMigrationLinkRequest"],
    taggedUnions: new Map([
      ["IosMigrationStatus", { key: "state", state: "IosMigrationState" }],
    ]),
  });
}

// emit complete supporter wire models without evaluating provider or validation logic
export function generateSupporterContractSource({
  supporterPath = path.join(REPOSITORY_ROOT, "shared/contracts/supporter.ts"),
} = {}) {
  return generateLiteralContractSource(supporterPath, {
    label: "supporter",
    output: "generate-supporter-contract.mjs",
    prefix: "SUPPORTER",
    constantNames: [
      "SUPPORTER_ENTITLEMENT_IDENTIFIER",
      "SUPPORTER_OFFERING_IDENTIFIER",
    ],
    callableNames: ["isSupporterRevision", "getInactiveSupporterSummary"],
    interfaceBases: new Map([["SupporterStatus", "SupporterSummary"]]),
  });
}

// emit diagnostics wire shapes without loading image, filesystem, or provider code
export function generateCameraDiagnosticsContractSource({
  cameraDiagnosticsPath = path.join(
    REPOSITORY_ROOT,
    "shared/contracts/openaiCameraDiagnostics.ts"
  ),
} = {}) {
  return generateLiteralContractSource(cameraDiagnosticsPath, {
    label: "openaiCameraDiagnostics",
    output: "generate-camera-diagnostics-contract.mjs",
    prefix: "CAMERA_DIAGNOSTICS",
    interfaceBases: new Map([
      ["OpenaiDiagnosticRun", "OpenaiDiagnosticRunSummary"],
      ["OpenaiTrialReviewFrame", "OpenaiTrialReviewRequest"],
      ["OpenaiTrialReviewRequest", "OpenaiTrialReviewIdentity"],
    ]),
    namedNumberTuples: new Map([
      ["OpenaiCameraPixelBounds", ["left", "top", "right", "bottom"]],
      ["OpenaiCameraSourcePoint", ["x", "y"]],
    ]),
  });
}

// generate the exact privileged confirmation allowlist and owner-directory types
export function generateAdminContractSource({
  adminPath = path.join(REPOSITORY_ROOT, "shared/contracts/admin.ts"),
} = {}) {
  return generateLiteralContractSource(adminPath, {
    label: "admin",
    output: "generate-admin-contract.mjs",
    prefix: "ADMIN",
    tupleEnums: new Map([
      [
        "AdminConfirmationAction",
        {
          source: "adminConfirmationActions",
          outputName: "ADMIN_CONFIRMATION_ACTIONS",
        },
      ],
    ]),
  });
}

// generate the schema-scoped schedule contract
export function generateScheduleContractSource({
  bulletinPath = DEFAULT_BULLETIN_SOURCE,
  cameraDetectionPath = DEFAULT_CAMERA_DETECTION_SOURCE,
  cameraFramePath = DEFAULT_CAMERA_FRAME_SOURCE,
  cameraPath = DEFAULT_CAMERA_SOURCE,
  farePath = DEFAULT_FARE_SOURCE,
  leaderboardPath = DEFAULT_LEADERBOARD_SOURCE,
  routePath = DEFAULT_ROUTE_SOURCE,
  schedulePath = DEFAULT_SCHEDULE_SOURCE,
  terminalLocationPath = DEFAULT_TERMINAL_LOCATION_SOURCE,
  terminalPath = DEFAULT_TERMINAL_SOURCE,
  vesselPath = DEFAULT_VESSEL_SOURCE,
} = {}) {
  const resolvedBulletinPath = path.resolve(bulletinPath);
  const resolvedCameraDetectionPath = path.resolve(cameraDetectionPath);
  const resolvedCameraFramePath = path.resolve(cameraFramePath);
  const resolvedFarePath = path.resolve(farePath);
  const resolvedLeaderboardPath = path.resolve(leaderboardPath);
  const resolvedSchedulePath = path.resolve(schedulePath);
  const resolvedVesselPath = path.resolve(vesselPath);
  const resolvedCameraPath = path.resolve(cameraPath);
  const resolvedRoutePath = path.resolve(routePath);
  const resolvedTerminalPath = path.resolve(terminalPath);
  const resolvedTerminalLocationPath = path.resolve(terminalLocationPath);
  const sourcePaths = [
    resolvedSchedulePath,
    resolvedVesselPath,
    resolvedCameraPath,
    resolvedCameraFramePath,
    resolvedCameraDetectionPath,
    resolvedTerminalPath,
    resolvedRoutePath,
    resolvedBulletinPath,
    resolvedTerminalLocationPath,
    resolvedFarePath,
    resolvedLeaderboardPath,
  ];
  const { checker, sourceFiles, isDefaultLibrary } =
    createCompiler(sourcePaths);
  const cameraFrameRoots = exactDataExports(
    sourceFiles[sourcePaths.indexOf(resolvedCameraFramePath)],
    checker,
    "camera frames",
    CAMERA_FRAME_DATA_EXPORTS
  );
  const cameraDetectionRoots = exactDataExports(
    sourceFiles[sourcePaths.indexOf(resolvedCameraDetectionPath)],
    checker,
    "camera detection",
    CAMERA_DETECTION_DATA_EXPORTS
  );
  requireExportedInterfaces(
    sourceFiles[sourcePaths.indexOf(resolvedTerminalLocationPath)],
    checker,
    "terminal locations",
    TERMINAL_LOCATION_EXPORTED_INTERFACES
  );
  const bulletinSortedLevels = exactEnumMemberArray(
    sourceFiles[sourcePaths.indexOf(resolvedBulletinPath)],
    checker,
    "bulletins",
    "Level",
    "SortedLevels"
  );
  const schema = buildSchema(sourceFiles, checker, {
    // link only the reviewed terminal-location data exports into this output
    roots: [
      ...new Set([
        ...SCHEDULE_ROOTS,
        ...TERMINAL_LOCATION_DATA_ROOTS,
        ...cameraFrameRoots,
        ...cameraDetectionRoots,
      ]),
    ],
    exactInterfaceFields: CAMERA_EXACT_INTERFACE_FIELDS,
    exactLiteralAliasUnions: CAMERA_EXACT_LITERAL_ALIAS_UNIONS,
    exactLiteralValues: CAMERA_EXACT_LITERAL_VALUES,
    exactNumberLiterals: CAMERA_EXACT_NUMBER_LITERALS,
    exactStringTuples: CAMERA_EXACT_STRING_TUPLES,
    interfaceBases: new Map([
      ...ALLOWED_INTERFACE_BASES,
      ...TERMINAL_LOCATION_INTERFACE_BASES,
    ]),
    isDefaultLibrary,
  });
  const { aliases, enums, exacts, interfaces } = renderSchemaSections(schema);
  const fareUnions = exactFareReferenceUnions(
    sourceFiles[sourcePaths.indexOf(resolvedFarePath)],
    checker
  );
  const schemaHash = sha256(
    JSON.stringify({
      ...schema,
      sortedLevels: bulletinSortedLevels,
      fareUnions,
    })
  );
  const sortedLevels = bulletinSortedLevels
    .map((value) => `Level::${rustTypeName(value)}`)
    .join(", ");
  const source = `// @generated by rust/tools/generate-schedule-contract.mjs; do not edit.

extern crate alloc;

use alloc::{boxed::Box, collections::BTreeMap, string::String, vec::Vec};

/// exact typescript number semantics before wire validation
pub type TsNumber = f64;

pub const SCHEDULE_SCHEMA_SHA256: &str = ${rustString(schemaHash)};
pub const SCHEDULE_SOURCE_SHA256: &str = ${rustString(sha256(fs.readFileSync(resolvedSchedulePath)))};
pub const VESSEL_SOURCE_SHA256: &str = ${rustString(sha256(fs.readFileSync(resolvedVesselPath)))};
pub const CAMERA_SOURCE_SHA256: &str = ${rustString(sha256(fs.readFileSync(resolvedCameraPath)))};
pub const CAMERA_FRAME_SOURCE_SHA256: &str = ${rustString(sha256(fs.readFileSync(resolvedCameraFramePath)))};
pub const CAMERA_DETECTION_SOURCE_SHA256: &str = ${rustString(sha256(fs.readFileSync(resolvedCameraDetectionPath)))};
pub const TERMINAL_SOURCE_SHA256: &str = ${rustString(sha256(fs.readFileSync(resolvedTerminalPath)))};
pub const ROUTE_SOURCE_SHA256: &str = ${rustString(sha256(fs.readFileSync(resolvedRoutePath)))};
pub const BULLETIN_SOURCE_SHA256: &str = ${rustString(sha256(fs.readFileSync(resolvedBulletinPath)))};
pub const TERMINAL_LOCATION_SOURCE_SHA256: &str = ${rustString(sha256(fs.readFileSync(resolvedTerminalLocationPath)))};
pub const FARE_SOURCE_SHA256: &str = ${rustString(sha256(fs.readFileSync(resolvedFarePath)))};
pub const LEADERBOARD_SOURCE_SHA256: &str = ${rustString(sha256(fs.readFileSync(resolvedLeaderboardPath)))};

${aliases}

${enums}

pub const SORTED_LEVELS: &[Level] = &[${sortedLevels}];

${exacts}

${interfaces}

${renderFareReferenceUnions(fareUnions)}
`;
  return formatRust(source);
}

// derive named fare unions from compiler-resolved canonical interface references
function exactFareReferenceUnions(source, checker) {
  const module = checker.getSymbolAtLocation(source);
  if (!module)
    throw new ScheduleGenerationError("fares: missing compiler module");
  const exported = new Map(
    checker
      .getExportsOfModule(module)
      .map((symbol) => [symbol.getName(), symbol])
  );
  // preserve the existing domain variant names and heap ownership of cached results
  const rules = [
    [
      "FareCatalogResult",
      "kind",
      [
        ["Catalog", "FareCatalog", "catalog"],
        ["NoFare", "FareNoFare", "no-fare"],
      ],
    ],
    [
      "FareQuoteResult",
      "kind",
      [
        ["Quote", "FareQuote", "quote"],
        ["NoFare", "FareNoFare", "no-fare"],
      ],
    ],
    [
      "FareCatalogApiResponse",
      "state",
      [
        ["Current", "FareCurrentCatalogResponse", "current"],
        ["NoFare", "FareNoFareResponse", "no-fare"],
        ["Unavailable", "FareUnavailableResponse", "unavailable"],
      ],
    ],
    [
      "FareQuoteApiResponse",
      "state",
      [
        ["Current", "FareCurrentQuoteResponse", "current"],
        ["NoFare", "FareNoFareResponse", "no-fare"],
        ["Stale", "FareStaleQuoteResponse", "stale"],
        ["Unavailable", "FareUnavailableResponse", "unavailable"],
      ],
    ],
  ];
  // require one direct exported declaration, never a shadow or merged interface
  const direct = (name, predicate) => {
    const declarations = exported.get(name)?.declarations ?? [];
    if (
      declarations.length !== 1 ||
      declarations[0].getSourceFile() !== source ||
      !predicate(declarations[0])
    )
      throw new ScheduleGenerationError(`fares: missing canonical ${name}`);
    return declarations[0];
  };
  return rules.map(([name, key, variants]) => {
    const alias = direct(name, ts.isTypeAliasDeclaration);
    if (
      alias.typeParameters?.length ||
      !ts.isUnionTypeNode(alias.type) ||
      alias.type.types.length !== variants.length
    )
      throw new ScheduleGenerationError(`fares: changed union ${name}`);
    for (const [index, [, targetName, literal]] of variants.entries()) {
      const target = direct(targetName, ts.isInterfaceDeclaration);
      const reference = alias.type.types[index];
      const symbol =
        ts.isTypeReferenceNode(reference) &&
        ts.isIdentifier(reference.typeName) &&
        checker.getSymbolAtLocation(reference.typeName);
      if (
        !symbol ||
        reference.typeArguments?.length ||
        symbol.declarations?.length !== 1 ||
        symbol.declarations[0] !== target
      )
        throw new ScheduleGenerationError(
          `fares: changed union member ${name}[${index}]`
        );
      const tags = target.members.filter(
        (member) =>
          ts.isPropertySignature(member) &&
          propertyName(member.name, name) === key
      );
      const tag = tags[0];
      if (
        tags.length !== 1 ||
        tag.questionToken ||
        !tag.type ||
        !ts.isLiteralTypeNode(tag.type) ||
        !ts.isStringLiteral(tag.type.literal) ||
        tag.type.literal.text !== literal
      )
        throw new ScheduleGenerationError(
          `fares: changed discriminant ${targetName}.${key}`
        );
    }
    return {
      name,
      variants: variants.map(([variant, target]) => ({ variant, target })),
    };
  });
}

// materialize each exact source union using boxed payloads
function renderFareReferenceUnions(unions) {
  return unions
    .map(
      ({ name, variants }) =>
        `#[derive(Clone, Debug, PartialEq)]\npub enum ${name} {\n${variants.map(({ variant, target }) => `    ${variant}(Box<${target}>),`).join("\n")}\n}`
    )
    .join("\n\n");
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
  throw new ScheduleGenerationError(
    "usage: node rust/tools/generate-schedule-contract.mjs [--check|--stdout|--write]"
  );
}

// execute the schedule generator command
function main(argv) {
  const mode = parseMode(argv);
  const source = generateScheduleContractSource();
  // print without mutation
  if (mode === "stdout") {
    process.stdout.write(source);
    return;
  }
  // write atomically inside the owned contract directory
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
    throw new ScheduleGenerationError(
      "generated schedule contract is stale; run with --write"
    );
  }
  process.stdout.write("generated schedule contract is current\n");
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
    process.stderr.write(`generate-schedule-contract: ${message}\n`);
    process.exitCode = 1;
  }
}
