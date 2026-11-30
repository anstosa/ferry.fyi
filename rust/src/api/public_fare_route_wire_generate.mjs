#!/usr/bin/env node
// Generate fare response field order from the current TypeScript constructors.

import { createHash } from "node:crypto";
import { readFileSync, writeFileSync } from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";

import ts from "typescript";

const HERE = path.dirname(fileURLToPath(import.meta.url));
const ROOT = path.resolve(HERE, "../../..");
const OUTPUT = path.join(HERE, "public_fare_route_wire_generated.rs");
const SOURCES = {
  controller: "server/controllers/api/fares.ts",
  defaults: "shared/lib/fareDefaults.ts",
  policy: "server/lib/httpApiPolicy.ts",
  provider: "server/lib/wsf/fares.ts",
  service: "server/services/public/fares.ts",
};

const SPECS = [
  [
    "TRIP_REQUEST_FIELDS",
    "controller",
    ["arrivingTerminalId", "departingTerminalId", "roundTrip", "tripDate"],
  ],
  [
    "CURRENT_CATALOG_FIELDS",
    "controller",
    ["catalog", "defaultRates", "state"],
  ],
  [
    "NO_FARE_RESPONSE_FIELDS",
    "controller",
    ["defaultRates", "noFare", "state"],
  ],
  ["CURRENT_QUOTE_FIELDS", "controller", ["quote", "state"]],
  [
    "STALE_QUOTE_FIELDS",
    "controller",
    ["calculatorUrl", "quote", "staleAt", "state"],
  ],
  ["UNAVAILABLE_FIELDS", "controller", ["calculatorUrl", "reason", "state"]],
  ["DEFAULT_RATE_FIELDS", "defaults", ["amount", "freshness", "state"]],
  ["DEFAULT_RATE_COMPARISON_FIELDS", "defaults", ["oneWay", "roundTrip"]],
  ["DEFAULT_RATES_FIELDS", "service", ["passenger", "standardVehicle"]],
  ["NORMAL_ENVELOPE_FIELDS", "policy", ["wsfStatus", "body"]],
  ["ERROR_ENVELOPE_FIELDS", "policy", ["body", "wsfStatus"]],
  [
    "FRESHNESS_FIELDS",
    "provider",
    [
      "fetchedAt",
      "policyVersion",
      "sourceCacheFlushDate",
      "validFrom",
      "validThrough",
    ],
  ],
  [
    "LINE_ITEM_FIELDS",
    "provider",
    ["amount", "category", "directionIndependent", "id", "label"],
  ],
  ["LINE_ITEM_SELECTION_FIELDS", "provider", ["fareLineItemId", "quantity"]],
  [
    "TOTAL_FIELDS",
    "provider",
    ["amount", "briefDescription", "description", "type"],
  ],
  [
    "CATALOG_FIELDS",
    "provider",
    ["collectionDescription", "fares", "freshness", "kind", "request"],
  ],
  [
    "NO_FARE_FIELDS",
    "provider",
    ["freshness", "kind", "message", "request", "sourceUrl"],
  ],
  ["QUOTE_FIELDS", "provider", ["freshness", "kind", "request", "totals"]],
];

// Read one static property name while rejecting computed source fields.
function propertyName(node) {
  // identifiers and string literals both become ordinary JSON keys.
  if (ts.isIdentifier(node) || ts.isStringLiteral(node)) {
    return node.text;
  }
  return undefined;
}

// Retain object-literal insertion order, including conditional object spreads.
function fieldsFromObject(node) {
  const fields = [];
  // Inspect every direct source property once.
  for (const property of node.properties) {
    // Ordinary assignments and shorthand declarations add one key.
    if (
      ts.isPropertyAssignment(property) ||
      ts.isShorthandPropertyAssignment(property)
    ) {
      const name = propertyName(property.name);
      // Unrelated computed-key objects cannot match a canonical fare field set.
      if (name === undefined) {
        return undefined;
      }
      fields.push(name);
      continue;
    }
    // Conditional response spreads contribute only their nested object keys.
    if (ts.isSpreadAssignment(property)) {
      const nested = [];
      // Preserve lexical order across the spread expression.
      function visit(expression) {
        // Only object literals inside the spread can add enumerable response keys.
        if (ts.isObjectLiteralExpression(expression)) {
          const fields = fieldsFromObject(expression);
          // An unrelated computed-key spread cannot be a reviewed fare constructor.
          if (fields !== undefined) {
            nested.push(...fields);
          }
          return;
        }
        ts.forEachChild(expression, visit);
      }
      visit(property.expression);
      fields.push(...nested);
      continue;
    }
    return undefined;
  }
  return fields;
}

// Collect every object constructor in one exact source file.
function objectOrders(relativePath) {
  const filename = path.join(ROOT, relativePath);
  const source = readFileSync(filename, "utf8");
  const tree = ts.createSourceFile(
    filename,
    source,
    ts.ScriptTarget.Latest,
    true
  );
  const orders = [];
  // Traverse the syntax tree without executing application code.
  function visit(node) {
    // Object literal nodes are the only constructors relevant to JSON insertion order.
    if (ts.isObjectLiteralExpression(node)) {
      const fields = fieldsFromObject(node);
      // Skip unrelated method and computed-key object literals.
      if (fields !== undefined) {
        orders.push(fields);
      }
    }
    ts.forEachChild(node, visit);
  }
  visit(tree);
  return { orders, source };
}

// Select one stable order by its exact field set.
function selectOrder(orders, expected, label) {
  const expectedSet = [...expected].sort().join("\0");
  const matches = orders.filter(
    // Field-set identity lets this generator detect an order-only source change.
    (order) => [...order].sort().join("\0") === expectedSet
  );
  // The canonical constructor must remain present in its reviewed source.
  if (matches.length === 0) {
    throw new Error(`missing fare constructor for ${label}`);
  }
  const distinct = [...new Set(matches.map((order) => order.join("\0")))];
  // Opposite-order envelope constructors are selected by their reviewed sequence.
  if (distinct.includes(expected.join("\0"))) {
    return [...expected];
  }
  // Equivalent constructors may repeat, but any new ambiguity fails closed.
  if (distinct.length !== 1) {
    throw new Error(
      `ambiguous fare constructor order for ${label}: ${distinct.join(" | ")}`
    );
  }
  return distinct[0].split("\0");
}

// Render one Rust string slice without an intermediate schema package.
function rustSlice(name, fields) {
  const values = fields.map((field) => JSON.stringify(field)).join(", ");
  return `pub const ${name}: &[&str] = &[${values}];`;
}

// Generate or check the exact Rust table from current source bytes.
function main() {
  const loaded = Object.fromEntries(
    Object.entries(SOURCES).map(([name, relativePath]) => [
      name,
      objectOrders(relativePath),
    ])
  );
  const digest = createHash("sha256");
  // Bind the table to both source paths and source contents.
  for (const [name, relativePath] of Object.entries(SOURCES)) {
    digest.update(`${name}\0${relativePath}\0`);
    digest.update(loaded[name].source);
  }
  const lines = [
    "// @generated by public_fare_route_wire_generate.mjs; do not edit.",
    `pub const PUBLIC_FARE_WIRE_SOURCE_SHA256: &str = ${JSON.stringify(digest.digest("hex"))};`,
    ...SPECS.map(([name, source, expected]) =>
      rustSlice(name, selectOrder(loaded[source].orders, expected, name))
    ),
    "",
  ];
  const generated = lines.join("\n");
  // Check mode never mutates the working tree.
  if (process.argv.includes("--check")) {
    const current = readFileSync(OUTPUT, "utf8");
    // Changed bytes prove the checked-in table no longer matches source.
    if (current !== generated) {
      throw new Error("public fare wire generated table is stale");
    }
    return;
  }
  writeFileSync(OUTPUT, generated);
}

main();
