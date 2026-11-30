#!/usr/bin/env node
// Generate supporter response field order from the current TypeScript constructors.

import { createHash } from "node:crypto";
import { readFileSync, writeFileSync } from "node:fs";
import path from "node:path";
import { fileURLToPath, pathToFileURL } from "node:url";

import ts from "typescript";

const HERE = path.dirname(fileURLToPath(import.meta.url));
const ROOT = path.resolve(HERE, "../../..");
const OUTPUT = path.join(HERE, "supporter_status_route_wire_generated.rs");
const SOURCES = {
  controller: "server/controllers/api/supporter.ts",
  policy: "server/lib/httpApiPolicy.ts",
  supporter: "server/lib/supporter.ts",
};
const SPECS = [
  [
    "STATUS_FIELDS",
    "supporter",
    [
      "active",
      "activeUntil",
      "adsEnabled",
      "appUserId",
      "checkoutAvailability",
      "degradedCode",
      "lastReconciledAt",
      "lastVerifiedAt",
      "lifecycleState",
      "resolved",
      "revision",
      "sources",
      "supporterBadgeVisible",
    ],
  ],
  ["CHECKOUT_AVAILABILITY_FIELDS", "supporter", ["android", "ios", "web"]],
  [
    "SOURCE_FIELDS",
    "supporter",
    [
      "activeUntil",
      "lifecycleState",
      "planInterval",
      "productIdentifier",
      "store",
      "willRenew",
    ],
  ],
  ["RECONCILE_FIELDS", "controller", ["status", "verification"]],
  ["NORMAL_ENVELOPE_FIELDS", "policy", ["wsfStatus", "body"], true],
  ["ERROR_ENVELOPE_FIELDS", "policy", ["body", "wsfStatus"], true],
];

// Read one static property name while rejecting computed fields.
export function propertyName(node) {
  // Identifiers and string literals both create ordinary JSON keys.
  if (ts.isIdentifier(node) || ts.isStringLiteral(node)) {
    return node.text;
  }
  return undefined;
}

// Retain direct object-literal insertion order including conditional spreads.
export function fieldsFromObject(node) {
  const fields = [];
  // Inspect every direct constructor property exactly once.
  for (const property of node.properties) {
    // Assignments and shorthand declarations each add one enumerable key.
    if (
      ts.isPropertyAssignment(property) ||
      ts.isShorthandPropertyAssignment(property)
    ) {
      const name = propertyName(property.name);
      // Computed fields cannot belong to the reviewed fixed response constructors.
      if (name === undefined) {
        return undefined;
      }
      fields.push(name);
      continue;
    }
    // Conditional spreads contribute only nested object-literal keys.
    if (ts.isSpreadAssignment(property)) {
      const nested = [];
      // Preserve lexical order within the spread expression.
      function visit(expression) {
        // Only object literals can add reviewed fixed response properties.
        if (ts.isObjectLiteralExpression(expression)) {
          const names = fieldsFromObject(expression);
          // Ignore unrelated computed-key objects while traversing a condition.
          if (names !== undefined) {
            nested.push(...names);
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

// Collect every static object constructor without executing application code.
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
  // Traverse each syntax node once.
  function visit(node) {
    // JSON insertion order is established by object literal constructors.
    if (ts.isObjectLiteralExpression(node)) {
      const fields = fieldsFromObject(node);
      // Skip unrelated computed or method-bearing objects.
      if (fields !== undefined) {
        orders.push(fields);
      }
    }
    ts.forEachChild(node, visit);
  }
  visit(tree);
  return { orders, source };
}

// Select one reviewed field set while detecting order drift and ambiguity.
export function selectOrder(orders, expected, label, preferExpected = false) {
  const expectedSet = [...expected].sort().join("\0");
  const matches = orders.filter(
    // Set identity detects order-only changes without matching unrelated objects.
    (order) => [...order].sort().join("\0") === expectedSet
  );
  // Missing source constructors invalidate the checked-in wire table.
  if (matches.length === 0) {
    throw new Error(`missing supporter constructor for ${label}`);
  }
  const distinct = [...new Set(matches.map((order) => order.join("\0")))];
  // Opposite-order envelope constructors are selected by their reviewed sequence.
  if (preferExpected && distinct.includes(expected.join("\0"))) {
    return [...expected];
  }
  // Repeated equivalent constructors remain one unambiguous source order.
  if (distinct.length !== 1) {
    throw new Error(
      `ambiguous supporter constructor order for ${label}: ${distinct.join(" | ")}`
    );
  }
  return distinct[0].split("\0");
}

// Render one immutable Rust field-order slice.
function rustSlice(name, fields) {
  const values = fields.map((field) => JSON.stringify(field)).join(", ");
  return `pub const ${name}: &[&str] = &[${values}];`;
}

// Generate or verify the exact Rust table from current source bytes.
export function main(arguments_ = process.argv.slice(2)) {
  const loaded = Object.fromEntries(
    Object.entries(SOURCES).map(([name, relativePath]) => [
      name,
      objectOrders(relativePath),
    ])
  );
  const digest = createHash("sha256");
  // Bind the generated table to every reviewed path and source byte.
  for (const [name, relativePath] of Object.entries(SOURCES)) {
    digest.update(`${name}\0${relativePath}\0`);
    digest.update(loaded[name].source);
  }
  const generated = [
    "// @generated by supporter_status_route_wire_generate.mjs; do not edit.",
    `pub const SUPPORTER_STATUS_WIRE_SOURCE_SHA256: &str = ${JSON.stringify(digest.digest("hex"))};`,
    ...SPECS.map(([name, source, expected, preferExpected]) =>
      rustSlice(
        name,
        selectOrder(loaded[source].orders, expected, name, preferExpected)
      )
    ),
    "",
  ].join("\n");
  // Check mode proves freshness without mutating the working tree.
  if (arguments_.includes("--check")) {
    // Changed bytes indicate source or generator drift.
    if (readFileSync(OUTPUT, "utf8") !== generated) {
      throw new Error("supporter status wire generated table is stale");
    }
    return;
  }
  writeFileSync(OUTPUT, generated);
}

// Run generation only for direct command-line invocation.
if (import.meta.url === pathToFileURL(process.argv[1]).href) {
  main();
}
