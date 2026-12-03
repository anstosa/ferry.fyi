#!/usr/bin/env node
"use strict";

const fs = require("node:fs");
const path = require("node:path");
const crypto = require("node:crypto");
const assert = require("node:assert/strict");

const ROOT = path.resolve(__dirname, "../../..");
const DATA = path.join(ROOT, "shared/data/wsf-core.json");
const CONTRACT = path.join(ROOT, "shared/contracts/routes.ts");
const UPDATE = path.join(ROOT, "server/lib/wsf/updateRoutes.ts");
const OUTPUT = path.join(__dirname, "wsf_route_static_catalog.generated.rs");
const OVERRIDDEN = [
  "id",
  "abbreviation",
  "description",
  "crossingTime",
  "terminalIds",
];
const STATIC = [
  "date",
  "averageVehicleCapacity",
  "galleyHours",
  "normalVehicleCapacity",
  "normalVehicleMaxCapacity",
];
const RULE = ["vesselPosition", "days", "startTime", "endTime"];

// hash exact generation inputs rather than depending on ambient runtime state
const sha256 = (bytes) =>
  crypto.createHash("sha256").update(bytes).digest("hex");

// require plain object fields before encoding one exact TypeScript partial
function assertFields(value, allowed, label) {
  // reject unexpected schema or null instead of silently dropping source properties
  if (
    !value ||
    typeof value !== "object" ||
    Array.isArray(value) ||
    Object.keys(value).some((key) => !allowed.includes(key))
  ) {
    throw new Error(`${label} has unsupported fields`);
  }
}

// escape source strings with Rust's Unicode scalar notation
function rustString(value, label) {
  // reject unexpected nonstrings and lone UTF-16 surrogate code units
  if (typeof value !== "string" || !value.isWellFormed())
    throw new Error(`${label} must be a Unicode string`);
  return (
    '"' +
    Array.from(value, (character) => {
      if (character === '"' || character === "\\") return "\\" + character;
      const code = character.codePointAt(0);
      // use Rust scalar escapes for every control character
      if (code < 32 || code === 127) return `\\u{${code.toString(16)}}`;
      return character;
    }).join("") +
    '"'
  );
}

// emit a typed binary64 literal for the original finite JavaScript number
function rustFloat(value, label) {
  if (typeof value !== "number" || !Number.isFinite(value))
    throw new Error(`${label} must be finite`);
  if (Object.is(value, -0)) return "-0.0";
  const text = String(value);
  return /[.e]/i.test(text) ? text : text + ".0";
}

// encode one optional source field without substituting a default for absence
function rustOptional(value, key, encode) {
  return Object.hasOwn(value, key)
    ? `Some(${encode(value[key], key)})`
    : "None";
}

// retain source galley-rule ordering and exact number/string fields
function rustRules(rules, label) {
  if (!Array.isArray(rules)) throw new Error(`${label} must be an array`);
  if (!rules.length) return "&[]";
  const single = rules.length === 1;
  const indent = single ? "            " : "                ";
  const lines = rules.map((rule, index) => {
    const name = `${label}[${index}]`;
    assertFields(rule, RULE, name);
    if (
      !RULE.every((key) => Object.hasOwn(rule, key)) ||
      !Array.isArray(rule.days)
    )
      throw new Error(`${name} is incomplete`);
    return [
      `${single ? "" : indent}WsfRouteStaticGalleyRule {`,
      `${indent}    vessel_position: ${rustFloat(rule.vesselPosition, name)},`,
      `${indent}    days: &[${rule.days.map((day) => rustFloat(day, name)).join(", ")}],`,
      `${indent}    start_time: ${rustString(rule.startTime, name)},`,
      `${indent}    end_time: ${rustString(rule.endTime, name)},`,
      `${indent}}${single ? "" : ","}`,
    ].join("\n");
  });
  return single
    ? "&[" + lines[0] + "]"
    : "&[\n" + lines.join("\n") + "\n            ]";
}

// verify the actual TypeScript spread/override owners before generating the held projection
function sourceInputs() {
  const data = fs.readFileSync(DATA);
  const contract = fs.readFileSync(CONTRACT);
  const update = fs.readFileSync(UPDATE);
  const code = update.toString("utf8");
  const lookup = code.match(
    /const getStaticRouteData = \(routeId: string\): Partial<RouteClass> => \{([\s\S]*?)\n\};/
  );
  const merge =
    /const data = \{\s*\.\.\.getStaticRouteData\(routeId\),\s*id: routeId,\s*abbreviation: routeData\.RouteAbbrev,\s*description: routeData\.Description,\s*crossingTime: Number\(routeData\.CrossingTime\),\s*\};/;
  // require both actual assignment paths and their original static import
  if (
    !lookup ||
    !merge.test(code) ||
    !code.includes("const staticRoutes = wsfCore.routes") ||
    !code.includes("terminalIds: [departingId, arrivingId]") ||
    !code.includes("...route.terminalIds, departingId, arrivingId")
  ) {
    throw new Error("updateRoutePair static ownership changed");
  }
  const type = contract.toString("utf8");
  // fail closed when the shared original contract fields change shape
  for (const key of [...OVERRIDDEN, ...STATIC, ...RULE]) {
    if (!new RegExp(`\\b${key}\\??:\\s*`).test(type))
      throw new Error(`shared Route contract lost ${key}`);
  }
  const routes = JSON.parse(data).routes;
  const actualLookup = new Function("staticRoutes", "routeId", lookup[1]);
  return { routes, actualLookup, hashes: [data, contract, update].map(sha256) };
}

// derive one zero-copy Rust table in JavaScript own-key order
function generate(inputs) {
  const rows = Object.entries(inputs.routes).map(([id, record]) => {
    assertFields(record, [...OVERRIDDEN, ...STATIC], id);
    if (
      record.id !== id ||
      typeof record.abbreviation !== "string" ||
      typeof record.description !== "string" ||
      typeof record.crossingTime !== "number" ||
      !Number.isFinite(record.crossingTime) ||
      !Array.isArray(record.terminalIds) ||
      record.terminalIds.some((terminalId) => typeof terminalId !== "string")
    )
      throw new Error(`invalid route source ${id}`);
    return [
      "    (",
      `        ${rustString(id, "id")},`,
      "        WsfRouteStaticMetadata {",
      `            date: ${rustOptional(record, "date", rustString)},`,
      `            average_vehicle_capacity: ${rustOptional(record, "averageVehicleCapacity", rustFloat)},`,
      `            galley_hours: ${rustOptional(record, "galleyHours", rustRules)},`,
      `            normal_vehicle_capacity: ${rustOptional(record, "normalVehicleCapacity", rustFloat)},`,
      `            normal_vehicle_max_capacity: ${rustOptional(record, "normalVehicleMaxCapacity", rustFloat)},`,
      "        },",
      "    ),",
    ].join("\n");
  });
  return [
    "// @generated by generate_wsf_route_static_authority.cjs; do not edit",
    `// source SHA-256: ${inputs.hashes.join(" ")}`,
    "const WSF_ROUTE_STATIC_ENTRIES: &[(&str, WsfRouteStaticMetadata)] = &[",
    ...rows,
    "];",
    "",
  ].join("\n");
}

// collect the actual source lookup and its surviving partial fields for every route
function oracle(inputs) {
  const keys = [...Object.keys(inputs.routes), "999999"];
  const observations = keys.map((key) => {
    const value = inputs.actualLookup(inputs.routes, key);
    return [
      key,
      ...STATIC.map((field) => {
        if (!Object.hasOwn(value, field)) return null;
        if (field === "galleyHours")
          return value[field].map((rule) => RULE.map((name) => rule[name]));
        return value[field];
      }),
    ];
  });
  process.stdout.write(
    JSON.stringify(["wsf-route-static", observations]) + "\n"
  );
}

// prove schema drift cannot silently turn a present field into absent metadata
function selfTest(inputs) {
  const [id, record] = Object.entries(inputs.routes).find(
    ([, row]) => row.galleyHours?.length
  );
  // reuse the actual source row while perturbing only the field under test
  const generateOne = (row) => generate({ ...inputs, routes: { [id]: row } });
  assert.throws(
    () => generateOne({ ...record, unexpected: 1 }),
    /unsupported fields/
  );
  assert.throws(
    () => generateOne({ ...record, galleyHours: null }),
    /must be an array/
  );
  assert.throws(
    () => generateOne({ ...record, date: null }),
    /must be a Unicode string/
  );
  assert.throws(
    () =>
      generateOne({
        ...record,
        galleyHours: [{ ...record.galleyHours[0], unexpected: 1 }],
      }),
    /unsupported fields/
  );
  assert.throws(
    () =>
      generateOne({
        ...record,
        galleyHours: [{ ...record.galleyHours[0], days: [null] }],
      }),
    /must be finite/
  );
  const { galleyHours, ...absent } = record;
  assert.ok(galleyHours.length > 0);
  assert.match(generateOne(absent), /galley_hours: None/);
  assert.match(
    generateOne({ ...record, galleyHours: [] }),
    /galley_hours: Some\(&\[\]\)/
  );
}

const inputs = sourceInputs();
const generated = generate(inputs);
const command = process.argv[2];
// support exact read-only verification as well as explicit held generation
if (command === "--check") {
  if (fs.readFileSync(OUTPUT, "utf8") !== generated)
    throw new Error("held route catalog changed");
} else if (command === "--emit-oracle") {
  oracle(inputs);
} else if (command === "--self-test") {
  selfTest(inputs);
} else if (command === "--write") {
  fs.writeFileSync(OUTPUT, generated);
} else {
  throw new Error("expected --check, --emit-oracle, --self-test, or --write");
}
