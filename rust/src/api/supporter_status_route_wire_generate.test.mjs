#!/usr/bin/env node
// Exercise the supporter wire generator's order and ambiguity guards.

import assert from "node:assert/strict";

import ts from "typescript";

import {
  fieldsFromObject,
  selectOrder,
} from "./supporter_status_route_wire_generate.mjs";

// Parse one expression through the same TypeScript AST shape as production sources.
function objectFrom(expression) {
  const tree = ts.createSourceFile(
    "fixture.ts",
    `const value = ${expression};`,
    ts.ScriptTarget.Latest,
    true
  );
  const statement = tree.statements[0];
  assert.ok(ts.isVariableStatement(statement));
  const initializer = statement.declarationList.declarations[0].initializer;
  assert.ok(initializer && ts.isObjectLiteralExpression(initializer));
  return initializer;
}

assert.deepEqual(
  fieldsFromObject(objectFrom("{ first: 1, second, third: 3 }")),
  ["first", "second", "third"]
);
assert.deepEqual(
  fieldsFromObject(
    objectFrom("{ first: 1, ...(enabled ? { second: 2 } : {}) }")
  ),
  ["first", "second"]
);
assert.deepEqual(
  selectOrder(
    [
      ["active", "revision"],
      ["active", "revision"],
    ],
    ["revision", "active"],
    "fixture"
  ),
  ["active", "revision"]
);
assert.throws(
  () =>
    selectOrder(
      [
        ["active", "revision"],
        ["revision", "active"],
      ],
      ["active", "revision"],
      "fixture"
    ),
  /ambiguous supporter constructor order/
);
