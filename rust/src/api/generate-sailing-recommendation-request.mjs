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
const DEFAULT_SOURCE = path.join(
  REPOSITORY_ROOT,
  "shared/contracts/sailingRecommendations.ts"
);
const DEFAULT_OUTPUT = path.join(
  REPOSITORY_ROOT,
  "rust/src/api/generated_sailing_recommendation_request.rs"
);
const EXPECTED_EXPORTS = [
  "TravelMode",
  "RecommendationOrigin",
  "SailingRecommendationRequest",
  "RecommendationFailureReason",
  "FillTimingCapacity",
  "RecommendedSailing",
  "TravelUncertainty",
  "SailingAssessment",
  "SailingSkipReason",
  "RecommendationOutcome",
  "BufferOutcomeBand",
  "SailingRecommendationResponse",
];
const EXPECTED_INTERFACE_FIELDS = new Map([
  [
    "FillTimingCapacity",
    [
      "anchorAgeSeconds",
      "anchorAt",
      "confidence",
      "fillAt",
      "fillRange",
      "modelVersion",
      "observedSpacesAtAnchor",
      "predictedSpacesAtArrival",
      "priorKind",
      "projection",
      "state",
    ],
  ],
  [
    "RecommendedSailing",
    [
      "sailingId",
      "capacity",
      "meetsOperatorAdvice",
      "operatorAdviceSeconds",
      "operatorCutoffSeconds",
      "projectedDepartureAt",
      "scheduledDepartureAt",
      "timingAssessment",
      "vesselName",
    ],
  ],
  [
    "TravelUncertainty",
    ["earliestArrivalAt", "latestArrivalAt", "modelVersion", "widthSeconds"],
  ],
  [
    "SailingAssessment",
    ["sailingId", "eligibilityReason", "chance", "spacesAtArrivalRange"],
  ],
  ["RecommendationOutcome", ["reason", "result", "sailing", "skipped"]],
  [
    "BufferOutcomeBand",
    ["maximumBufferMinutes", "minimumBufferMinutes", "outcome"],
  ],
  [
    "SailingRecommendationResponse",
    [
      "arrivalAt",
      "attribution",
      "bufferOutcomeBands",
      "capacityWatermark",
      "durationSeconds",
      "mode",
      "outcome",
      "partialMatch",
      "recommendationAsOf",
      "revision",
      "routeRequestedAt",
      "source",
      "sailingAssessments",
      "staticDurationSeconds",
      "trafficAware",
      "trafficDelaySeconds",
      "trafficLevel",
      "travelUncertainty",
      "validUntil",
      "warnings",
    ],
  ],
]);
const EXPECTED_OPTIONAL_FIELDS = new Map([
  ["FillTimingCapacity", ["projection"]],
  ["RecommendedSailing", ["sailingId"]],
  ["TravelUncertainty", []],
  ["SailingAssessment", []],
  ["RecommendationOutcome", ["reason"]],
  ["BufferOutcomeBand", []],
  ["FillTimingCapacity.fillRange", []],
  ["FillTimingCapacity.projection", []],
  ["FillTimingCapacity.projection.rate", []],
  ["SailingAssessment.chance", ["forecastFullProbability"]],
  ["SailingAssessment.chance.depletionRateRange", []],
  ["SailingAssessment.spacesAtArrivalRange", []],
  ["RecommendationOutcome.skipped[]", []],
  [
    "SailingRecommendationResponse",
    [
      "sailingAssessments",
      "staticDurationSeconds",
      "trafficDelaySeconds",
      "trafficLevel",
      "travelUncertainty",
    ],
  ],
]);
const EXPECTED_INLINE_FIELDS = new Map([
  ["FillTimingCapacity.fillRange", ["earliest", "latest"]],
  ["FillTimingCapacity.projection", ["rate", "totalSpaces"]],
  ["FillTimingCapacity.projection.rate", ["maximum", "minimum", "mostLikely"]],
  [
    "SailingAssessment.chance",
    [
      "basis",
      "capacityProbability",
      "depletionRateRange",
      "forecastFullProbability",
      "modelVersion",
      "probabilities",
      "timingProbabilities",
    ],
  ],
  [
    "SailingAssessment.chance.depletionRateRange",
    ["minimum", "mostLikely", "maximum"],
  ],
  ["SailingAssessment.spacesAtArrivalRange", ["minimum", "maximum"]],
  ["RecommendationOutcome.skipped[]", ["departureAt", "reason"]],
]);
const EXPECTED_LITERAL_ENUMS = new Map([
  ["FillTimingCapacity.confidence", ["low", "medium"]],
  ["FillTimingCapacity.modelVersion", ["fill-linear-v1"]],
  [
    "FillTimingCapacity.priorKind",
    ["departure-point", "zero-prior", "live-only"],
  ],
  [
    "FillTimingCapacity.state",
    [
      "available",
      "already-full",
      "predicted-full-by-now",
      "not-expected-before-departure",
      "unavailable",
    ],
  ],
  ["RecommendedSailing.timingAssessment", ["normal", "tight"]],
  ["TravelUncertainty.modelVersion", ["triangular-travel-v1"]],
  [
    "SailingAssessment.eligibilityReason",
    ["cancelled", "departed", "mode-ineligible"],
  ],
  ["SailingAssessment.chance.basis", ["timing-and-capacity", "timing-only"]],
  ["SailingAssessment.chance.modelVersion", ["joint-triangular-v1"]],
  [
    "RecommendationOutcome.result",
    [
      "recommended",
      "timing-only",
      "no-catchable-sailing",
      "routing-unavailable",
      "schedule-unavailable",
    ],
  ],
  ["SailingRecommendationResponse.attribution", ["Google Maps"]],
  ["SailingRecommendationResponse.source", ["google-routes"]],
  [
    "SailingRecommendationResponse.trafficLevel",
    ["light", "moderate", "heavy"],
  ],
]);
const EXPECTED_ALIAS_ENUMS = new Map([
  [
    "RecommendationFailureReason",
    [
      "configuration-unavailable",
      "provider-quota-unavailable",
      "provider-timeout",
      "provider-unavailable",
      "no-route",
      "origin-needs-correction",
      "ferry-route-recursion",
      "invalid-request",
      "stale-result",
      "schedule-unavailable",
    ],
  ],
  [
    "SailingSkipReason",
    [
      "cancelled",
      "departed",
      "mode-ineligible",
      "too-late",
      "drive-up-full",
      "capacity-unavailable",
    ],
  ],
]);
const EXPECTED_RUST_RESPONSE_FIELDS = new Map([
  [
    "BufferOutcomeBand",
    {
      maximumBufferMinutes: "f64",
      minimumBufferMinutes: "f64",
      outcome: "RecommendationOutcome",
    },
  ],
  [
    "FillTimingCapacity",
    {
      anchorAgeSeconds: "Option<f64>",
      anchorAt: "Option<f64>",
      confidence: "FillTimingCapacityConfidence",
      fillAt: "Option<f64>",
      fillRange: "Option<FillTimingCapacityFillRange>",
      modelVersion: "FillTimingCapacityModelVersion",
      observedSpacesAtAnchor: "Option<f64>",
      predictedSpacesAtArrival: "Option<f64>",
      priorKind: "Option<FillTimingCapacityPriorKind>",
      projection: "Option<FillTimingCapacityProjection>",
      state: "FillTimingCapacityState",
    },
  ],
  [
    "FillTimingCapacityFillRange",
    { earliest: "Option<f64>", latest: "Option<f64>" },
  ],
  [
    "FillTimingCapacityProjection",
    { rate: "FillTimingCapacityProjectionRate", totalSpaces: "f64" },
  ],
  [
    "FillTimingCapacityProjectionRate",
    { maximum: "f64", minimum: "f64", mostLikely: "f64" },
  ],
  [
    "RecommendationOutcome",
    {
      reason: "Option<RecommendationFailureReason>",
      result: "RecommendationOutcomeResult",
      sailing: "Option<RecommendedSailing>",
      skipped: "Vec<RecommendationOutcomeSkipped>",
    },
  ],
  [
    "RecommendationOutcomeSkipped",
    { departureAt: "f64", reason: "SailingSkipReason" },
  ],
  [
    "RecommendedSailing",
    {
      sailingId: "Option<String>",
      capacity: "Option<FillTimingCapacity>",
      meetsOperatorAdvice: "bool",
      operatorAdviceSeconds: "f64",
      operatorCutoffSeconds: "f64",
      projectedDepartureAt: "f64",
      scheduledDepartureAt: "f64",
      timingAssessment: "RecommendedSailingTimingAssessment",
      vesselName: "String",
    },
  ],
  [
    "SailingAssessment",
    {
      sailingId: "String",
      capacity: "Option<FillTimingCapacity>",
      meetsOperatorAdvice: "bool",
      operatorAdviceSeconds: "f64",
      operatorCutoffSeconds: "f64",
      projectedDepartureAt: "f64",
      scheduledDepartureAt: "f64",
      timingAssessment: "RecommendedSailingTimingAssessment",
      vesselName: "String",
      eligibilityReason: "Option<SailingAssessmentEligibilityReason>",
      chance: "SailingAssessmentChance",
      spacesAtArrivalRange: "Option<SailingAssessmentSpacesAtArrivalRange>",
    },
  ],
  [
    "SailingAssessmentChance",
    {
      basis: "SailingAssessmentChanceBasis",
      capacityProbability: "Option<f64>",
      depletionRateRange: "Option<SailingAssessmentChanceDepletionRateRange>",
      forecastFullProbability: "Option<f64>",
      modelVersion: "SailingAssessmentChanceModelVersion",
      probabilities: "Vec<Option<f64>>",
      timingProbabilities: "Vec<f64>",
    },
  ],
  [
    "SailingAssessmentChanceDepletionRateRange",
    { minimum: "f64", mostLikely: "f64", maximum: "f64" },
  ],
  ["SailingAssessmentSpacesAtArrivalRange", { minimum: "f64", maximum: "f64" }],
  [
    "SailingRecommendationResponse",
    {
      arrivalAt: "Option<f64>",
      attribution: "SailingRecommendationResponseAttribution",
      bufferOutcomeBands: "Vec<BufferOutcomeBand>",
      capacityWatermark: "Option<f64>",
      durationSeconds: "Option<f64>",
      mode: "TravelMode",
      outcome: "RecommendationOutcome",
      partialMatch: "bool",
      recommendationAsOf: "f64",
      revision: "Option<String>",
      routeRequestedAt: "f64",
      source: "SailingRecommendationResponseSource",
      sailingAssessments: "Option<Vec<SailingAssessment>>",
      staticDurationSeconds: "Option<Option<f64>>",
      trafficAware: "Option<bool>",
      trafficDelaySeconds: "Option<Option<f64>>",
      trafficLevel: "Option<Option<SailingRecommendationResponseTrafficLevel>>",
      travelUncertainty: "Option<Option<TravelUncertainty>>",
      validUntil: "f64",
      warnings: "Vec<String>",
    },
  ],
  [
    "TravelUncertainty",
    {
      earliestArrivalAt: "f64",
      latestArrivalAt: "f64",
      modelVersion: "TravelUncertaintyModelVersion",
      widthSeconds: "f64",
    },
  ],
]);

// report one grounded request-schema error
class RequestGenerationError extends Error {
  constructor(message) {
    super(message);
    this.name = "RequestGenerationError";
  }
}

// hash canonical source or schema bytes
function sha256(value) {
  return crypto.createHash("sha256").update(value).digest("hex");
}

// encode one rust string literal
function rustString(value) {
  return JSON.stringify(value);
}

// convert one literal to a rust variant
function rustTypeName(value) {
  return value
    .split(/[^A-Za-z0-9]+/)
    .filter(Boolean)
    .map((piece) => `${piece[0].toUpperCase()}${piece.slice(1)}`)
    .join("");
}

// return one stable property identifier
function propertyName(member, owner) {
  // accept only plain identifier property signatures in the reviewed request graph
  if (
    ts.isPropertySignature(member) &&
    ts.isIdentifier(member.name) &&
    !member.modifiers?.length &&
    !member.initializer
  ) {
    return member.name.text;
  }
  throw new RequestGenerationError(
    `${owner}: expected plain identifier property signatures`
  );
}

// require one exact property set
function requirePropertySet(actual, expected, owner) {
  const actualNames = [...actual].sort().join(",");
  const expectedNames = [...expected].sort().join(",");
  // fail closed on optional, missing, or newly reachable request fields
  if (actualNames !== expectedNames) {
    throw new RequestGenerationError(
      `${owner}: expected fields ${expectedNames}; received ${actualNames}`
    );
  }
}

// parse a closed string-literal union alias
function literalUnion(declaration, owner) {
  // reject generics that can hide a wider compile-time surface
  if (declaration.typeParameters?.length) {
    throw new RequestGenerationError(`${owner}: generics are unsupported`);
  }
  const members = ts.isUnionTypeNode(declaration.type)
    ? declaration.type.types
    : [declaration.type];
  return members.map((member) => {
    // require every wire value to remain a string literal
    if (!ts.isLiteralTypeNode(member) || !ts.isStringLiteral(member.literal)) {
      throw new RequestGenerationError(
        `${owner}: expected a closed string literal union`
      );
    }
    return member.literal.text;
  });
}

// require one exact primitive or reference spelling
function requireType(member, expected, owner) {
  const actual = member.type?.getText();
  // reject optional or changed request field types
  if (member.questionToken || actual !== expected) {
    throw new RequestGenerationError(
      `${owner}: expected required ${expected}; received ${actual ?? "missing"}`
    );
  }
}

// parse the reviewed discriminated recommendation origin union
function parseOrigins(declaration) {
  // reject generic aliases before traversing their visible variants
  if (declaration.typeParameters?.length) {
    throw new RequestGenerationError(
      "RecommendationOrigin: generics are unsupported"
    );
  }
  // require the union to retain one object per admitted origin kind
  if (!ts.isUnionTypeNode(declaration.type)) {
    throw new RequestGenerationError(
      "RecommendationOrigin: expected a discriminated union"
    );
  }
  const origins = new Map();
  // inspect every admitted object variant
  for (const variant of declaration.type.types) {
    if (!ts.isTypeLiteralNode(variant)) {
      throw new RequestGenerationError(
        "RecommendationOrigin: variants must be object literals"
      );
    }
    const members = new Map(
      variant.members.map((member) => [
        propertyName(member, "RecommendationOrigin"),
        member,
      ])
    );
    const kind = members.get("kind");
    // require one literal discriminant
    if (
      !kind ||
      kind.questionToken ||
      !kind.type ||
      !ts.isLiteralTypeNode(kind.type) ||
      !ts.isStringLiteral(kind.type.literal)
    ) {
      throw new RequestGenerationError(
        "RecommendationOrigin.kind: expected one required string literal"
      );
    }
    const value = kind.type.literal.text;
    // reject duplicate origin variants
    if (origins.has(value)) {
      throw new RequestGenerationError(
        `RecommendationOrigin: duplicate ${value} variant`
      );
    }
    if (value === "coordinates") {
      requirePropertySet(
        members.keys(),
        ["kind", "latitude", "longitude"],
        "RecommendationOrigin.coordinates"
      );
      requireType(
        members.get("latitude"),
        "number",
        "RecommendationOrigin.coordinates.latitude"
      );
      requireType(
        members.get("longitude"),
        "number",
        "RecommendationOrigin.coordinates.longitude"
      );
    } else if (value === "address") {
      requirePropertySet(
        members.keys(),
        ["address", "kind"],
        "RecommendationOrigin.address"
      );
      requireType(
        members.get("address"),
        "string",
        "RecommendationOrigin.address.address"
      );
    } else if (value === "place") {
      requirePropertySet(
        members.keys(),
        ["kind", "placeId"],
        "RecommendationOrigin.place"
      );
      requireType(
        members.get("placeId"),
        "string",
        "RecommendationOrigin.place.placeId"
      );
    } else {
      throw new RequestGenerationError(
        `RecommendationOrigin: unsupported ${value} variant`
      );
    }
    origins.set(value, [...members.keys()].sort());
  }
  requirePropertySet(
    origins.keys(),
    ["address", "coordinates", "place"],
    "RecommendationOrigin"
  );
  return Object.fromEntries([...origins.entries()].sort());
}

// require every canonical data export to remain local and classified
function validateExports(sourceFile, checker) {
  const module = checker.getSymbolAtLocation(sourceFile);
  // require the canonical source to remain a compiler module
  if (!module) {
    throw new RequestGenerationError(
      "missing compiler sailing recommendation module"
    );
  }
  const names = [];
  // retain only direct single-declaration exports
  for (const symbol of checker.getExportsOfModule(module)) {
    const [node] = symbol.declarations ?? [];
    // reject merged or re-exported canonical data roots
    if (
      symbol.declarations?.length !== 1 ||
      !node ||
      node.getSourceFile() !== sourceFile ||
      (!ts.isTypeAliasDeclaration(node) && !ts.isInterfaceDeclaration(node))
    ) {
      throw new RequestGenerationError(
        `sailing recommendation contract: unsupported export ${symbol.getName()}`
      );
    }
    names.push(symbol.getName());
  }
  // fail closed when the canonical file gains an unclassified export
  requirePropertySet(
    names,
    EXPECTED_EXPORTS,
    "sailing recommendation contract exports"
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

// build the complete response schema through compiler-bound references
function buildResponseSchema(declarations, checker) {
  const interfaces = new Map();
  const enums = new Map();
  const inlineNodes = new Map();
  const visiting = new Set();

  // register one reviewed literal enum without widening
  function registerEnum(name, values, context) {
    const expected =
      EXPECTED_LITERAL_ENUMS.get(context) ?? EXPECTED_ALIAS_ENUMS.get(name);
    // require every literal enum to have an explicit reviewed owner
    if (!expected || values.join(",") !== expected.join(",")) {
      throw new RequestGenerationError(
        `${context}: unsupported or widened literal enum ${values.join(",")}`
      );
    }
    const variants = values.map(rustTypeName);
    // reject duplicate literals and rust-normalized variants
    if (
      new Set(values).size !== values.length ||
      new Set(variants).size !== variants.length
    ) {
      throw new RequestGenerationError(`${context}: duplicate literal enum`);
    }
    const prior = enums.get(name);
    // require stable repeated enum registration
    if (prior && prior.join(",") !== values.join(",")) {
      throw new RequestGenerationError(`${context}: conflicting enum ${name}`);
    }
    enums.set(name, values);
    return { kind: "reference", name };
  }

  // parse one closed response type
  function parseType(node, context) {
    if (node.kind === ts.SyntaxKind.StringKeyword) return { kind: "string" };
    if (node.kind === ts.SyntaxKind.NumberKeyword) return { kind: "number" };
    if (node.kind === ts.SyntaxKind.BooleanKeyword) return { kind: "boolean" };
    // preserve parenthesized array element semantics
    if (ts.isParenthesizedTypeNode(node)) {
      return parseType(node.type, context);
    }
    // preserve homogeneous array order and nullable elements
    if (ts.isArrayTypeNode(node)) {
      return {
        item: parseType(node.elementType, `${context}[]`),
        kind: "array",
      };
    }
    // resolve named data only through the canonical compiler roots
    if (ts.isTypeReferenceNode(node)) {
      if (node.typeArguments?.length || !ts.isIdentifier(node.typeName)) {
        throw new RequestGenerationError(
          `${context}: generic or qualified references are unsupported`
        );
      }
      const name = node.typeName.text;
      const target = checker.getSymbolAtLocation(node.typeName)?.declarations;
      // require one exact canonical declaration identity
      if (target?.length !== 1 || declarations.get(name) !== target[0]) {
        throw new RequestGenerationError(
          `${context}: reference ${name} resolves outside canonical exports`
        );
      }
      // reuse the existing generated request enum without re-emitting it
      if (name !== "TravelMode") ensureDeclaration(name, context);
      return { kind: "reference", name };
    }
    // materialize nested response projections with deterministic names
    if (ts.isTypeLiteralNode(node)) {
      const name = rustTypeName(context);
      ensureInlineInterface(name, node, context);
      return { kind: "reference", name };
    }
    // preserve null separately from field absence
    if (ts.isUnionTypeNode(node)) {
      const nonNull = node.types.filter((member) => !isNullType(member));
      const hasNull = nonNull.length !== node.types.length;
      // retain one nullable non-literal data type
      if (hasNull && nonNull.length === 1) {
        return {
          inner: parseType(nonNull[0], context),
          kind: "nullable",
        };
      }
      const literals = nonNull.filter(
        (member) =>
          ts.isLiteralTypeNode(member) && ts.isStringLiteral(member.literal)
      );
      // retain reviewed literal sets with optional nullability
      if (literals.length === nonNull.length && literals.length > 0) {
        const descriptor = registerEnum(
          rustTypeName(context),
          literals.map((member) => member.literal.text),
          context
        );
        return hasNull ? { inner: descriptor, kind: "nullable" } : descriptor;
      }
      throw new RequestGenerationError(
        `${context}: unsupported union ${node.getText()}`
      );
    }
    // preserve one reviewed singleton literal as an enum
    if (ts.isLiteralTypeNode(node) && ts.isStringLiteral(node.literal)) {
      return registerEnum(rustTypeName(context), [node.literal.text], context);
    }
    throw new RequestGenerationError(
      `${context}: unsupported ${ts.SyntaxKind[node.kind]} ${node.getText()}`
    );
  }

  // read one exact interface or inline object field set
  function interfaceFields(declaration, name, expectedFields) {
    // reject generics that could erase or invent data fields
    if (declaration.typeParameters?.length) {
      throw new RequestGenerationError(`${name}: generics are unsupported`);
    }
    const fields = [];
    const positions = new Map();
    let inheritedOverride = false;
    const expectedBase =
      name === "SailingAssessment" ? "RecommendedSailing" : undefined;
    const heritage = declaration.heritageClauses ?? [];
    // flatten only the exact reviewed assessment inheritance edge
    if (expectedBase) {
      const [clause] = heritage;
      const [base] = clause?.types ?? [];
      const baseDeclaration = declarations.get(expectedBase);
      const resolved =
        base && ts.isIdentifier(base.expression)
          ? checker.getSymbolAtLocation(base.expression)?.declarations
          : undefined;
      if (
        heritage.length !== 1 ||
        clause.token !== ts.SyntaxKind.ExtendsKeyword ||
        clause.types.length !== 1 ||
        !ts.isIdentifier(base.expression) ||
        base.expression.text !== expectedBase ||
        base.typeArguments?.length ||
        resolved?.length !== 1 ||
        resolved[0] !== baseDeclaration ||
        !baseDeclaration ||
        !ts.isInterfaceDeclaration(baseDeclaration)
      ) {
        throw new RequestGenerationError(
          `${name}: expected exact inheritance from ${expectedBase}`
        );
      }
      // retain inherited fields before applying the one required override
      for (const field of interfaceFields(
        baseDeclaration,
        expectedBase,
        EXPECTED_INTERFACE_FIELDS.get(expectedBase)
      )) {
        positions.set(field.name, fields.length);
        fields.push(field);
      }
    } else if (heritage.length > 0) {
      throw new RequestGenerationError(`${name}: inheritance is unsupported`);
    }
    const ownNames = [];
    // inspect every explicitly declared data member
    for (const member of declaration.members) {
      if (
        !ts.isPropertySignature(member) ||
        !member.type ||
        !ts.isIdentifier(member.name)
      ) {
        throw new RequestGenerationError(`${name}: unsupported member`);
      }
      const fieldName = member.name.text;
      ownNames.push(fieldName);
      const field = {
        name: fieldName,
        optional: member.questionToken !== undefined,
        type: parseType(member.type, `${name}.${fieldName}`),
      };
      const inherited = positions.get(fieldName);
      // allow only required sailingId to override the optional inherited string
      if (inherited !== undefined) {
        const prior = fields[inherited];
        if (
          name !== "SailingAssessment" ||
          fieldName !== "sailingId" ||
          !prior.optional ||
          prior.type.kind !== "string" ||
          field.optional ||
          field.type.kind !== "string"
        ) {
          throw new RequestGenerationError(
            `${name}.${fieldName}: unsupported inherited override`
          );
        }
        fields[inherited] = field;
        inheritedOverride = true;
      } else {
        positions.set(fieldName, fields.length);
        fields.push(field);
      }
    }
    // require every reviewed own field and exact optionality
    if (expectedFields) {
      requirePropertySet(ownNames, expectedFields, name);
      const optional = ownNames.filter(
        (fieldName) =>
          declaration.members.find(
            (member) =>
              ts.isIdentifier(member.name) && member.name.text === fieldName
          ).questionToken !== undefined
      );
      requirePropertySet(
        optional,
        EXPECTED_OPTIONAL_FIELDS.get(name) ?? [],
        `${name} optional fields`
      );
    }
    // require the inherited sailingId override to remain explicit
    if (name === "SailingAssessment" && !inheritedOverride) {
      throw new RequestGenerationError(
        "SailingAssessment.sailingId: required inherited override is missing"
      );
    }
    return fields;
  }

  // register one nested inline response object
  function ensureInlineInterface(name, declaration, context) {
    // reuse only the identical source node
    if (inlineNodes.get(name) === declaration) return;
    if (declarations.has(name) || interfaces.has(name) || enums.has(name)) {
      throw new RequestGenerationError(
        `${context}: colliding generated type ${name}`
      );
    }
    interfaces.set(name, {
      fields: interfaceFields(
        declaration,
        context,
        EXPECTED_INLINE_FIELDS.get(context)
      ),
    });
    inlineNodes.set(name, declaration);
  }

  // register one canonical response declaration
  function ensureDeclaration(name, context) {
    if (interfaces.has(name) || enums.has(name)) return;
    if (visiting.has(name)) {
      throw new RequestGenerationError(`${context}: recursive type ${name}`);
    }
    const declaration = declarations.get(name);
    if (!declaration) {
      throw new RequestGenerationError(`${context}: unresolved type ${name}`);
    }
    visiting.add(name);
    if (ts.isInterfaceDeclaration(declaration)) {
      interfaces.set(name, {
        fields: interfaceFields(
          declaration,
          name,
          EXPECTED_INTERFACE_FIELDS.get(name)
        ),
      });
    } else if (ts.isTypeAliasDeclaration(declaration)) {
      const values = literalUnion(declaration, name);
      registerEnum(name, values, name);
    } else {
      throw new RequestGenerationError(`${context}: unsupported declaration`);
    }
    visiting.delete(name);
  }

  const roots = [
    "RecommendationFailureReason",
    "FillTimingCapacity",
    "RecommendedSailing",
    "TravelUncertainty",
    "SailingAssessment",
    "SailingSkipReason",
    "RecommendationOutcome",
    "BufferOutcomeBand",
    "SailingRecommendationResponse",
  ];
  // materialize every complete response root and reachable projection
  for (const root of roots) ensureDeclaration(root, root);
  // prevent an unreviewed nested projection from entering generated output
  if (interfaces.size !== EXPECTED_RUST_RESPONSE_FIELDS.size) {
    throw new RequestGenerationError(
      `response projection count: expected ${EXPECTED_RUST_RESPONSE_FIELDS.size}; received ${interfaces.size}`
    );
  }
  // require every flattened and nested rust field type to remain exact
  for (const [name, expected] of EXPECTED_RUST_RESPONSE_FIELDS) {
    const definition = interfaces.get(name);
    // reject a missing, renamed, widened, or narrowed generated projection
    if (!definition) {
      throw new RequestGenerationError(
        `${name}: missing reviewed rust response projection`
      );
    }
    const actual = new Map(
      definition.fields.map((field) => {
        const base = renderType(field.type);
        return [field.name, field.optional ? `Option<${base}>` : base];
      })
    );
    requirePropertySet(
      actual.keys(),
      Object.keys(expected),
      `${name} rust fields`
    );
    // compare every exact optional, nullable, array, float, and reference type
    for (const [field, expectedType] of Object.entries(expected)) {
      if (actual.get(field) !== expectedType) {
        throw new RequestGenerationError(
          `${name}.${field}: expected rust ${expectedType}; received ${actual.get(field)}`
        );
      }
    }
  }
  return {
    enums: Object.fromEntries(
      [...enums.entries()].sort(([left], [right]) => left.localeCompare(right))
    ),
    interfaces: Object.fromEntries(
      [...interfaces.entries()].sort(([left], [right]) =>
        left.localeCompare(right)
      )
    ),
    roots,
  };
}

// compile and validate the canonical request-only schema
function buildSchema(sourcePath) {
  const options = {
    module: ts.ModuleKind.ESNext,
    moduleResolution: ts.ModuleResolutionKind.Bundler,
    noEmit: true,
    strict: true,
    target: ts.ScriptTarget.ES2022,
  };
  const program = ts.createProgram([sourcePath], options);
  const diagnostics = ts.getPreEmitDiagnostics(program);
  // reject compiler-invalid canonical input
  if (diagnostics.length > 0) {
    throw new RequestGenerationError(
      `typescript compiler rejected recommendation contract:\n${diagnostics
        .map((diagnostic) =>
          ts.flattenDiagnosticMessageText(diagnostic.messageText, "\n")
        )
        .join("\n")}`
    );
  }
  const sourceFile = program.getSourceFile(sourcePath);
  // require the exact compiler root
  if (!sourceFile) {
    throw new RequestGenerationError("compiler did not load request source");
  }
  const checker = program.getTypeChecker();
  validateExports(sourceFile, checker);
  const declarations = new Map();
  // index only named aliases and interfaces from the canonical root
  for (const statement of sourceFile.statements) {
    if (
      ts.isTypeAliasDeclaration(statement) ||
      ts.isInterfaceDeclaration(statement)
    ) {
      declarations.set(statement.name.text, statement);
    }
  }
  const travelMode = declarations.get("TravelMode");
  const origin = declarations.get("RecommendationOrigin");
  const request = declarations.get("SailingRecommendationRequest");
  // require every request root declaration
  if (
    !travelMode ||
    !ts.isTypeAliasDeclaration(travelMode) ||
    !origin ||
    !ts.isTypeAliasDeclaration(origin) ||
    !request ||
    !ts.isInterfaceDeclaration(request)
  ) {
    throw new RequestGenerationError(
      "missing canonical sailing recommendation request declarations"
    );
  }
  // reject hidden inherited fields and generic request parameters
  if (request.typeParameters?.length || request.heritageClauses?.length) {
    throw new RequestGenerationError(
      "SailingRecommendationRequest: inheritance and generics are unsupported"
    );
  }
  const modes = literalUnion(travelMode, "TravelMode");
  requirePropertySet(
    modes,
    ["bicycle", "drive", "transit", "walk"],
    "TravelMode"
  );
  const requestMembers = new Map(
    request.members.map((member) => [
      propertyName(member, "SailingRecommendationRequest"),
      member,
    ])
  );
  requirePropertySet(
    requestMembers.keys(),
    [
      "arrivingTerminalId",
      "bufferMinutes",
      "departingTerminalId",
      "mode",
      "origin",
    ],
    "SailingRecommendationRequest"
  );
  requireType(
    requestMembers.get("arrivingTerminalId"),
    "string",
    "SailingRecommendationRequest.arrivingTerminalId"
  );
  requireType(
    requestMembers.get("bufferMinutes"),
    "number",
    "SailingRecommendationRequest.bufferMinutes"
  );
  requireType(
    requestMembers.get("departingTerminalId"),
    "string",
    "SailingRecommendationRequest.departingTerminalId"
  );
  requireType(
    requestMembers.get("mode"),
    "TravelMode",
    "SailingRecommendationRequest.mode"
  );
  requireType(
    requestMembers.get("origin"),
    "RecommendationOrigin",
    "SailingRecommendationRequest.origin"
  );
  return {
    modes: [...modes].sort(),
    origins: parseOrigins(origin),
    requestFields: [...requestMembers.keys()].sort(),
    response: buildResponseSchema(declarations, checker),
  };
}

// render one validated response descriptor as rust
function renderType(descriptor) {
  switch (descriptor.kind) {
    case "array":
      return `Vec<${renderType(descriptor.item)}>`;
    case "boolean":
      return "bool";
    case "nullable":
      return `Option<${renderType(descriptor.inner)}>`;
    case "number":
      return "f64";
    case "reference":
      return descriptor.name;
    case "string":
      return "String";
    default:
      throw new RequestGenerationError(
        `renderer received unsupported descriptor ${descriptor.kind}`
      );
  }
}

// render one closed response literal enum
function renderEnum(name, values) {
  const variants = values
    .map((value) => `    ${rustTypeName(value)},`)
    .join("\n");
  const strings = values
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
${strings}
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

// render one closed response data interface
function renderInterface(name, definition) {
  const fields = definition.fields
    .map((field) => {
      const base = renderType(field.type);
      const fieldType = field.optional ? `Option<${base}>` : base;
      const rustName = field.name
        .replace(/([a-z0-9])([A-Z])/g, "$1_$2")
        .toLowerCase();
      return `    pub ${rustName}: ${fieldType},`;
    })
    .join("\n");
  return `#[derive(Clone, Debug, PartialEq)]
pub struct ${name} {
${fields}
}`;
}

// render the compiler-validated request and response graph
function renderSchema(schema, sourceHash) {
  const variants = schema.modes
    .map((mode) => `    ${rustTypeName(mode)},`)
    .join("\n");
  const strings = schema.modes
    .map(
      (mode) =>
        `            Self::${rustTypeName(mode)} => ${rustString(mode)},`
    )
    .join("\n");
  const parses = schema.modes
    .map(
      (mode) =>
        `            ${rustString(mode)} => Some(Self::${rustTypeName(mode)}),`
    )
    .join("\n");
  const responseEnums = Object.entries(schema.response.enums)
    .map(([name, values]) => renderEnum(name, values))
    .join("\n\n");
  const responseInterfaces = Object.entries(schema.response.interfaces)
    .map(([name, definition]) => renderInterface(name, definition))
    .join("\n\n");
  return `// @generated by rust/src/api/generate-sailing-recommendation-request.mjs; do not edit.

#![allow(dead_code)] // the request route exposes only the generated request projection

extern crate alloc;

use alloc::{string::String, vec::Vec};

pub const SAILING_RECOMMENDATION_REQUEST_SCHEMA_SHA256: &str = ${rustString(sha256(JSON.stringify(schema)))};
pub const SAILING_RECOMMENDATION_REQUEST_SOURCE_SHA256: &str = ${rustString(sourceHash)};

#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub enum TravelMode {
${variants}
}

impl TravelMode {
    /// return the canonical typescript literal
    pub const fn as_str(self) -> &'static str {
        match self {
${strings}
        }
    }

    /// parse one exact canonical typescript literal
    pub fn parse(value: &str) -> Option<Self> {
        match value {
${parses}
            _ => None,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum RecommendationOrigin {
    Address { address: String },
    Coordinates { latitude: f64, longitude: f64 },
    Place { place_id: String },
}

#[derive(Clone, Debug, PartialEq)]
pub struct SailingRecommendationRequest {
    pub arriving_terminal_id: String,
    pub buffer_minutes: f64,
    pub departing_terminal_id: String,
    pub mode: TravelMode,
    pub origin: RecommendationOrigin,
}

${responseEnums}

${responseInterfaces}
`;
}

// normalize generated rust through the installed pinned formatter
function formatRust(source) {
  const result = spawnSync(
    "rustfmt",
    ["--edition", "2024", "--emit", "stdout"],
    { encoding: "utf8", input: source }
  );
  // reject formatter execution failure
  if (result.error) {
    throw new RequestGenerationError(`rustfmt failed: ${result.error.message}`);
  }
  // reject invalid emitted rust
  if (result.status !== 0) {
    throw new RequestGenerationError(
      `rustfmt rejected generated request: ${result.stderr.trim()}`
    );
  }
  return result.stdout;
}

// generate the canonical request-only contract
export function generateSailingRecommendationRequestSource({
  sourcePath = DEFAULT_SOURCE,
} = {}) {
  const resolvedSourcePath = path.resolve(sourcePath);
  const source = fs.readFileSync(resolvedSourcePath);
  const schema = buildSchema(resolvedSourcePath);
  return formatRust(renderSchema(schema, sha256(source)));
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
  throw new RequestGenerationError(
    "usage: node rust/src/api/generate-sailing-recommendation-request.mjs [--check|--stdout|--write]"
  );
}

// execute one generator command
function main(argv) {
  const mode = parseMode(argv);
  const source = generateSailingRecommendationRequestSource();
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
    throw new RequestGenerationError(
      "generated sailing recommendation request is stale; run with --write"
    );
  }
  process.stdout.write("generated sailing recommendation request is current\n");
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
    process.stderr.write(
      `generate-sailing-recommendation-request: ${message}\n`
    );
    process.exitCode = 1;
  }
}
