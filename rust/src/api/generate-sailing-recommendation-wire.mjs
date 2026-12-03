#!/usr/bin/env node

import crypto from "node:crypto";
import fs from "node:fs";
import path from "node:path";
import process from "node:process";
import { fileURLToPath } from "node:url";

import ts from "typescript";

const ROOT = path.resolve(
  path.dirname(fileURLToPath(import.meta.url)),
  "../../.."
);
const CONTRACT = path.join(ROOT, "shared/contracts/sailingRecommendations.ts");
const OUTPUT = path.join(
  ROOT,
  "rust/src/api/generated_sailing_recommendation_wire_schema.rs"
);
const AUTHORITIES = [
  "shared/contracts/sailingRecommendations.ts",
  "shared/lib/sailingRecommendationResponse.ts",
  "server/lib/fillTiming.ts",
  "server/lib/sailingChance.ts",
  "server/lib/sailingRecommendations.ts",
  "server/services/public/sailingRecommendations.ts",
];
const INTERFACES = [
  "FillTimingCapacity",
  "RecommendedSailing",
  "TravelUncertainty",
  "SailingAssessment",
  "RecommendationOutcome",
  "BufferOutcomeBand",
  "SailingRecommendationResponse",
];

// return a stable rust string literal
function rustString(value) {
  return JSON.stringify(value);
}

// normalize parentheses without evaluating source
function unwrap(expression) {
  let current = expression;
  // peel only syntax-transparent parentheses
  while (ts.isParenthesizedExpression(current)) {
    current = current.expression;
  }
  return current;
}

// read one statically named object key
function propertyName(name) {
  // accept only keys whose insertion order is statically visible
  if (ts.isIdentifier(name) || ts.isStringLiteral(name)) {
    return name.text;
  }
  throw new Error("unsupported computed constructor property");
}

// preserve direct fields and spread expressions in source order
function rawObjectShape(object, source) {
  return object.properties.map((property) => {
    // retain spreads for explicit resolution by the owning constructor
    if (ts.isSpreadAssignment(property)) {
      return `...${property.expression.getText(source)}`;
    }
    // shorthand and assigned fields share the same insertion key
    if (
      ts.isPropertyAssignment(property) ||
      ts.isShorthandPropertyAssignment(property)
    ) {
      return propertyName(property.name);
    }
    throw new Error("unsupported constructor member");
  });
}

// parse one authority with the TypeScript compiler
function parseAuthority(relative, text) {
  return ts.createSourceFile(
    path.join(ROOT, relative),
    text,
    ts.ScriptTarget.Latest,
    true,
    ts.ScriptKind.TS
  );
}

// visit every descendant exactly once
function descendants(root) {
  const nodes = [];
  // retain lexical traversal order
  function visit(node) {
    nodes.push(node);
    ts.forEachChild(node, visit);
  }
  visit(root);
  return nodes;
}

// locate one named variable's object initializer
function namedObject(source, name) {
  const matches = descendants(source)
    .filter(ts.isVariableDeclaration)
    .filter((node) => ts.isIdentifier(node.name) && node.name.text === name)
    .map((node) => (node.initializer ? unwrap(node.initializer) : undefined))
    .filter((node) => node && ts.isObjectLiteralExpression(node));
  // ambiguity means source ownership changed
  if (matches.length !== 1) {
    throw new Error(`${name}: expected one object initializer`);
  }
  return matches[0];
}

// find constructor objects by their direct property shape
function shapedObjects(source, expected) {
  return descendants(source)
    .filter(ts.isObjectLiteralExpression)
    .filter(
      (object) =>
        JSON.stringify(rawObjectShape(object, source)) ===
        JSON.stringify(expected)
    );
}

// require at least one exact compiler-parsed source shape
function requireShape(source, expected, label) {
  // duplicated branches may intentionally have the same public order
  if (shapedObjects(source, expected).length === 0) {
    throw new Error(`${label}: source constructor order changed`);
  }
  return expected;
}

// require one object prefix followed by one known function spread
function requireSpreadShape(source, prefix, spreadPrefix, label) {
  const matches = descendants(source)
    .filter(ts.isObjectLiteralExpression)
    .map((object) => rawObjectShape(object, source))
    .filter(
      (shape) =>
        shape.length === prefix.length + 1 &&
        prefix.every((field, index) => shape[index] === field) &&
        shape.at(-1).startsWith(spreadPrefix)
    );
  // a changed or ambiguous construction must be reviewed explicitly
  if (matches.length !== 1) {
    throw new Error(`${label}: expected one source constructor`);
  }
}

// apply JavaScript object-spread overwrite ordering
function insertionOrder(...groups) {
  const fields = [];
  // process spread groups in evaluation order
  for (const group of groups) {
    // overwriting a key retains its original insertion position
    for (const field of group) {
      // preserve the first insertion position
      if (!fields.includes(field)) {
        fields.push(field);
      }
    }
  }
  return fields;
}

// derive each non-interface key order from its actual constructor source
export function collectSourceOrders(authorityTexts) {
  const sources = Object.fromEntries(
    AUTHORITIES.map((relative) => [
      relative,
      parseAuthority(relative, authorityTexts[relative]),
    ])
  );
  const response = sources["shared/lib/sailingRecommendationResponse.ts"];
  const fill = sources["server/lib/fillTiming.ts"];
  const chance = sources["server/lib/sailingChance.ts"];
  const recommendations = sources["server/lib/sailingRecommendations.ts"];
  const service = sources["server/services/public/sailingRecommendations.ts"];
  const unavailableCapacity = requireShape(
    fill,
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
      "state",
    ],
    "unavailable fill capacity"
  );
  const fillBase = rawObjectShape(namedObject(fill, "base"), fill);
  const availableTail = [
    "confidence",
    "fillAt",
    "fillRange",
    "predictedSpacesAtArrival",
    "priorKind",
    "...(projection ? { projection } : {})",
    "state",
  ];
  requireShape(
    fill,
    ["...base", ...availableTail.slice(1)],
    "already-full fill capacity"
  );
  requireShape(fill, ["...base", ...availableTail], "available fill capacity");
  const projection = requireShape(
    fill,
    ["rate", "totalSpaces"],
    "capacity projection"
  );
  const projectionRate = requireShape(
    fill,
    ["maximum", "minimum", "mostLikely"],
    "capacity projection rate"
  );
  const outcome = requireShape(
    recommendations,
    ["result", "sailing", "skipped"],
    "computed outcome"
  );
  const recommendedSailing = requireShape(
    recommendations,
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
    "recommended sailing"
  );
  const band = requireShape(
    recommendations,
    ["maximumBufferMinutes", "minimumBufferMinutes", "outcome"],
    "buffer outcome band"
  );
  const assessmentPrefix = [
    "sailingId",
    "capacity",
    "eligibilityReason",
    "meetsOperatorAdvice",
    "operatorAdviceSeconds",
    "operatorCutoffSeconds",
    "projectedDepartureAt",
    "scheduledDepartureAt",
    "timingAssessment",
    "vesselName",
  ];
  requireSpreadShape(
    recommendations,
    assessmentPrefix,
    "...estimateSailingChance(",
    "sailing assessment"
  );
  const chanceFields = [
    "basis",
    "capacityProbability",
    "depletionRateRange",
    "modelVersion",
    "probabilities",
    "timingProbabilities",
  ];
  requireShape(chance, chanceFields, "sailing chance");
  const forecastChanceFields = [
    "basis",
    "capacityProbability",
    "depletionRateRange",
    "forecastFullProbability",
    "modelVersion",
    "probabilities",
    "timingProbabilities",
  ];
  requireShape(chance, forecastChanceFields, "forecast sailing chance");
  const depletionRange = requireShape(
    chance,
    ["maximum", "minimum", "mostLikely"],
    "depletion rate range"
  );
  const spacesRange = requireShape(
    chance,
    ["maximum", "minimum"],
    "spaces at arrival range"
  );
  const responseFields = [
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
  ];
  requireShape(response, responseFields, "unavailable recommendation response");
  requireShape(service, responseFields, "available recommendation response");
  return {
    AvailableFillTimingCapacity: insertionOrder(
      fillBase,
      availableTail.map((field) =>
        field === "...(projection ? { projection } : {})" ? "projection" : field
      )
    ),
    BufferOutcomeBandSource: band,
    CapacityProjection: projection,
    CapacityProjectionRate: projectionRate,
    ComputedRecommendationOutcome: outcome,
    ForecastSailingChance: forecastChanceFields,
    RecommendedSailingSource: recommendedSailing,
    SailingAssessmentSource: [
      ...assessmentPrefix,
      "chance",
      "spacesAtArrivalRange",
    ],
    SailingChance: chanceFields,
    SailingDepletionRateRange: depletionRange,
    SailingRecommendationResponseSource: responseFields,
    SailingSpacesAtArrivalRange: spacesRange,
    UnavailableFillTimingCapacity: unavailableCapacity,
  };
}

// collect compiler-parsed interface fields including inherited members
export function collectWireSchema(sourceText) {
  const source = ts.createSourceFile(
    CONTRACT,
    sourceText,
    ts.ScriptTarget.Latest,
    true,
    ts.ScriptKind.TS
  );
  const declarations = new Map();
  // retain only local interface declarations from the canonical contract
  for (const statement of source.statements) {
    // other declarations do not participate in object field order
    if (ts.isInterfaceDeclaration(statement)) {
      declarations.set(statement.name.text, statement);
    }
  }
  const resolving = new Set();
  // expand local interface inheritance in declaration order
  function fieldsFor(name) {
    const declaration = declarations.get(name);
    // missing or recursive interfaces cannot produce a complete writer
    if (!declaration || resolving.has(name)) {
      throw new Error(`missing or cyclic wire interface: ${name}`);
    }
    resolving.add(name);
    const fields = [];
    // inherited keys are inserted before locally declared additions
    for (const heritage of declaration.heritageClauses ?? []) {
      // every local parent contributes in source order
      for (const type of heritage.types) {
        // nonlocal or computed heritage is intentionally unsupported
        if (!ts.isIdentifier(type.expression)) {
          throw new Error(`${name}: unsupported interface heritage`);
        }
        fields.push(...fieldsFor(type.expression.text));
      }
    }
    // retain declared field type and optionality for drift detection
    for (const member of declaration.members) {
      // methods and index signatures cannot be serialized as fixed keys
      if (!ts.isPropertySignature(member) || !member.type || !member.name) {
        throw new Error(`${name}: unsupported non-property member`);
      }
      // computed keys cannot define a stable JSON contract
      if (!ts.isIdentifier(member.name) && !ts.isStringLiteral(member.name)) {
        throw new Error(`${name}: unsupported computed property`);
      }
      const field = {
        name: member.name.text,
        optional: Boolean(member.questionToken),
        type: member.type.getText(source),
      };
      const inherited = fields.findIndex((entry) => entry.name === field.name);
      // derived interfaces replace an inherited declaration without changing key order
      if (inherited >= 0) {
        fields[inherited] = field;
      } else {
        fields.push(field);
      }
    }
    resolving.delete(name);
    return fields;
  }
  return Object.fromEntries(INTERFACES.map((name) => [name, fieldsFor(name)]));
}

// convert one type name to its rust constant spelling
function constantName(name) {
  return `${name.replace(/([a-z0-9])([A-Z])/gu, "$1_$2").toUpperCase()}_FIELDS`;
}

// generate the field authority consumed by the scalar writer
export function generateWireSchema(sourceText, authorityTexts) {
  const schema = collectWireSchema(sourceText);
  const sourceOrders = collectSourceOrders(authorityTexts);
  const schemaJson = JSON.stringify({ schema, sourceOrders });
  const schemaHash = crypto
    .createHash("sha256")
    .update(schemaJson)
    .digest("hex");
  const lines = [
    "// @generated by rust/src/api/generate-sailing-recommendation-wire.mjs; do not edit.",
    "",
    "pub const SAILING_RECOMMENDATION_WIRE_SCHEMA_SHA256: &str =",
    `    ${rustString(schemaHash)};`,
  ];
  // pin every constructor authority next to the generated writer plan
  for (const relative of AUTHORITIES) {
    const hash = crypto
      .createHash("sha256")
      .update(authorityTexts[relative])
      .digest("hex");
    const name = relative
      .replace(/[^a-zA-Z0-9]+/gu, "_")
      .replace(/^_|_$/gu, "")
      .toUpperCase();
    lines.push(`pub const ${name}_SHA256: &str =`);
    lines.push(`    ${rustString(hash)};`);
  }
  lines.push("");
  // emit interface declaration order for presence and spelling
  for (const [name, fields] of Object.entries(schema)) {
    lines.push("#[rustfmt::skip]");
    lines.push(`pub const ${constantName(name)}: &[&str] = &[`);
    lines.push(...fields.map((field) => `    ${rustString(field.name)},`));
    lines.push("];");
  }
  lines.push("");
  // emit actual constructor insertion order for byte serialization
  for (const [name, fields] of Object.entries(sourceOrders)) {
    lines.push("#[rustfmt::skip]");
    lines.push(`pub const ${constantName(name)}: &[&str] = &[`);
    lines.push(...fields.map((field) => `    ${rustString(field)},`));
    lines.push("];");
  }
  lines.push("");
  return lines.join("\n");
}

// load all exact constructor authorities before generating
function currentSource() {
  const authorityTexts = Object.fromEntries(
    AUTHORITIES.map((relative) => [
      relative,
      fs.readFileSync(path.join(ROOT, relative), "utf8"),
    ])
  );
  return generateWireSchema(authorityTexts[AUTHORITIES[0]], authorityTexts);
}

// compare, print, or atomically replace the generated source
function main(args) {
  const mode = args[0] ?? "--check";
  // reject ambiguous or mutating modes outside the documented surface
  if (args.length > 1 || !["--check", "--stdout", "--write"].includes(mode)) {
    throw new Error(
      "usage: generate-sailing-recommendation-wire.mjs [--check|--stdout|--write]"
    );
  }
  const generated = currentSource();
  // stdout supports review without mutating the generated artifact
  if (mode === "--stdout") {
    process.stdout.write(generated);
  } else if (mode === "--write") {
    const temporary = `${OUTPUT}.${process.pid}.tmp`;
    fs.writeFileSync(temporary, generated, { flag: "wx" });
    fs.renameSync(temporary, OUTPUT);
    process.stdout.write("wrote sailing recommendation wire schema\n");
  } else if (
    !fs.existsSync(OUTPUT) ||
    fs.readFileSync(OUTPUT, "utf8") !== generated
  ) {
    throw new Error(
      "sailing recommendation wire schema is stale; run with --write"
    );
  } else {
    process.stdout.write("sailing recommendation wire schema is current\n");
  }
}

// execute only when invoked as the generator entry point
if (process.argv[1] === fileURLToPath(import.meta.url)) {
  try {
    main(process.argv.slice(2));
  } catch (error) {
    process.stderr.write(
      `generate-sailing-recommendation-wire: ${error.message}\n`
    );
    process.exitCode = 1;
  }
}
