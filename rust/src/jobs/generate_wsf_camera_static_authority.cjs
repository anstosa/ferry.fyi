#!/usr/bin/env node
"use strict";

const crypto = require("node:crypto");
const fs = require("node:fs");
const path = require("node:path");

const ROOT = path.resolve(__dirname, "../../..");
const JSON_PATH = path.join(ROOT, "shared/data/cameras.json");
const CAMERA_MODEL_PATH = path.join(ROOT, "server/models/Camera.ts");
const UPDATE_CAMERAS_PATH = path.join(ROOT, "server/lib/wsf/updateCameras.ts");
const OUTPUT_PATH = path.join(
  __dirname,
  "wsf_camera_static_catalog.generated.rs"
);
const ALLOWED_FIELDS = new Set([
  "carCapacity",
  "carsToBoat",
  "id",
  "image",
  "isActive",
  "location",
  "orderFromTerminal",
  "owner",
  "terminalId",
  "title",
]);

// hash exact source bytes for deterministic provenance evidence
function sha256(bytes) {
  return crypto.createHash("sha256").update(bytes).digest("hex");
}

// fail closed when the TypeScript ownership semantics move away from this generator
function validateTypeScriptSemantics(cameraModel, updateCameras) {
  const savePattern =
    /Object\.assign\(this,\s*CAMERA_DATA_OVERRIDES\[index\]\)/;
  const configuredPattern =
    /values\(cameras as Record<string, Partial<Camera>>\)[\s\S]*String\(id\)\.substr\(0, 4\) === "fyi"/;
  // require the exact save-time override owner
  if (!savePattern.test(cameraModel)) {
    throw new Error("Camera.save override semantics changed");
  }
  // require the exact configured-row selection owner
  if (!configuredPattern.test(updateCameras)) {
    throw new Error("updateCameras configured selection semantics changed");
  }
}

// encode one UTF-8 JavaScript string as a valid Rust string literal
function rustString(value) {
  const escaped = Array.from(value, (character) => {
    const code = character.codePointAt(0);
    // escape Rust quote syntax explicitly
    if (character === '"') return '\\"';
    // escape Rust backslash syntax explicitly
    if (character === "\\") return "\\\\";
    // escape line feeds explicitly
    if (character === "\n") return "\\n";
    // escape carriage returns explicitly
    if (character === "\r") return "\\r";
    // escape tabs explicitly
    if (character === "\t") return "\\t";
    // escape remaining ASCII controls explicitly
    if (code < 0x20 || code === 0x7f) {
      return `\\u{${code.toString(16)}}`;
    }
    return character;
  }).join("");
  return `"${escaped}"`;
}

// require one source integer that Rust and JavaScript represent identically
function rustInteger(value, pathLabel) {
  // reject coercion, fractions, and unsafe JavaScript integer text
  if (!Number.isSafeInteger(value)) {
    throw new Error(`${pathLabel} must be a safe integer`);
  }
  return String(value);
}

// emit one finite binary64 literal without integer type ambiguity
function rustFloat(value, pathLabel) {
  // reject non-source JSON numeric states defensively
  if (typeof value !== "number" || !Number.isFinite(value)) {
    throw new Error(`${pathLabel} must be a finite number`);
  }
  // preserve negative zero and give integral values an f64 suffix shape
  if (Object.is(value, -0)) return "-0.0";
  return Number.isInteger(value) ? `${value}.0` : String(value);
}

// return absent or project one explicitly present source property
function projectField(row, name, projector) {
  // preserve source property presence independently of its value
  if (!Object.hasOwn(row, name)) {
    return "WsfCameraStaticField::Absent";
  }
  return `WsfCameraStaticField::Value(${projector(row[name], name)})`;
}

// project an integer-or-null Camera field
function optionalInteger(value, name) {
  // retain explicit JSON null separately from absence
  if (value === null) return "None";
  return `Some(${rustInteger(value, name)})`;
}

// project a required present string field
function requiredString(value, name) {
  // reject null and non-string source values instead of inventing coercion
  if (typeof value !== "string") {
    throw new Error(`${name} must be a string when present`);
  }
  return rustString(value);
}

// project one required present boolean field
function requiredBoolean(value, name) {
  // reject source truthiness coercion
  if (typeof value !== "boolean") {
    throw new Error(`${name} must be boolean`);
  }
  return String(value);
}

// project one complete static image object
function image(value, name) {
  // reject nullable or partial nested data at generation time
  if (value === null || typeof value !== "object" || Array.isArray(value)) {
    throw new Error(`${name} must be an object when present`);
  }
  const keys = Object.keys(value).sort();
  // accept only the installed CameraImage contract fields
  if (keys.join(",") !== "height,url,width") {
    throw new Error(`${name} must contain only height, url, and width`);
  }
  return `WsfCameraStaticImage { height: ${rustFloat(value.height, `${name}.height`)}, url: ${requiredString(value.url, `${name}.url`)}, width: ${rustFloat(value.width, `${name}.width`)} }`;
}

// project one complete static map point
function location(value, name) {
  // reject nullable or partial nested data at generation time
  if (value === null || typeof value !== "object" || Array.isArray(value)) {
    throw new Error(`${name} must be an object when present`);
  }
  const keys = Object.keys(value).sort();
  // accept only the installed MapPoint contract fields
  if (keys.join(",") !== "latitude,longitude") {
    throw new Error(`${name} must contain only latitude and longitude`);
  }
  return `WsfCameraStaticLocation { latitude: ${rustFloat(value.latitude, `${name}.latitude`)}, longitude: ${rustFloat(value.longitude, `${name}.longitude`)} }`;
}

// project an explicit null or complete static owner object
function owner(value, name) {
  // preserve source null as the Camera owner null value
  if (value === null) return "None";
  // reject non-object owner values
  if (typeof value !== "object" || Array.isArray(value)) {
    throw new Error(`${name} must be an object or null when present`);
  }
  const keys = Object.keys(value).sort();
  // accept the source owner contract without inventing extra properties
  if (keys.join(",") !== "name,url") {
    throw new Error(`${name} must contain only name and url`);
  }
  const url =
    value.url === null
      ? "None"
      : `Some(${requiredString(value.url, `${name}.url`)})`;
  return `Some(WsfCameraStaticOwner { name: ${requiredString(value.name, `${name}.name`)}, url: ${url} })`;
}

// validate and emit one exact source entry
function renderEntry(key, row) {
  // reject arrays, null, and primitive rows
  if (row === null || typeof row !== "object" || Array.isArray(row)) {
    throw new Error(`camera ${key} must be an object`);
  }
  const unknown = Object.keys(row).filter((name) => !ALLOWED_FIELDS.has(name));
  // fail closed if the TypeScript static shape gains an unreviewed field
  if (unknown.length !== 0) {
    throw new Error(
      `camera ${key} has unsupported fields: ${unknown.join(",")}`
    );
  }
  // the held cache authority cannot mutate stable model identity
  if (Object.hasOwn(row, "id")) {
    requiredString(row.id, `${key}.id`);
    // require source identity to equal the static object key
    if (row.id !== key) {
      throw new Error(`camera ${key} id must equal its source key`);
    }
  }
  return [
    "    WsfCameraStaticEntry {",
    `        key: ${rustString(key)},`,
    `        car_capacity: ${projectField(row, "carCapacity", optionalInteger)},`,
    `        cars_to_boat: ${projectField(row, "carsToBoat", optionalInteger)},`,
    `        image: ${projectField(row, "image", image)},`,
    `        is_active: ${projectField(row, "isActive", requiredBoolean)},`,
    `        location: ${projectField(row, "location", location)},`,
    `        order_from_terminal: ${projectField(row, "orderFromTerminal", rustInteger)},`,
    `        owner: ${projectField(row, "owner", owner)},`,
    `        terminal_id: ${projectField(row, "terminalId", requiredString)},`,
    `        title: ${projectField(row, "title", requiredString)},`,
    "    },",
  ].join("\n");
}

// render the exact catalog and indexes from native JavaScript property ordering
function renderCatalog(jsonBytes, cameraModelBytes, updateCamerasBytes) {
  const cameraModel = cameraModelBytes.toString("utf8");
  const updateCameras = updateCamerasBytes.toString("utf8");
  validateTypeScriptSemantics(cameraModel, updateCameras);
  const data = JSON.parse(jsonBytes.toString("utf8"));
  const entries = Object.entries(data);
  const configuredIndexes = entries
    .map(([, row], index) => [row.id, index])
    .filter(([id]) => String(id).substr(0, 4) === "fyi")
    .map(([, index]) => index);
  const lookup = entries
    .map(([key], index) => [key, index])
    .sort(([left], [right]) => (left < right ? -1 : left > right ? 1 : 0));
  return [
    "// @generated by generate_wsf_camera_static_authority.cjs; do not edit.",
    "",
    "pub const WSF_CAMERA_STATIC_JSON_SHA256: &str =",
    `    ${rustString(sha256(jsonBytes))};`,
    "pub const WSF_CAMERA_STATIC_MODEL_SHA256: &str =",
    `    ${rustString(sha256(cameraModelBytes))};`,
    "pub const WSF_CAMERA_STATIC_REFRESH_SHA256: &str =",
    `    ${rustString(sha256(updateCamerasBytes))};`,
    "",
    "const WSF_CAMERA_STATIC_ENTRIES: &[WsfCameraStaticEntry] = &[",
    entries.map(([key, row]) => renderEntry(key, row)).join("\n"),
    "];",
    "",
    `const WSF_CAMERA_CONFIGURED_INDEXES: &[usize] = &[${configuredIndexes.join(", ")}];`,
    "",
    "const WSF_CAMERA_STATIC_LOOKUP: &[(&str, usize)] = &[",
    lookup
      .map(([key, index]) => `    (${rustString(key)}, ${index}),`)
      .join("\n"),
    "];",
    "",
  ].join("\n");
}

// load all canonical source bytes once for generation and oracle output
function loadSources() {
  const jsonBytes = fs.readFileSync(JSON_PATH);
  const cameraModelBytes = fs.readFileSync(CAMERA_MODEL_PATH);
  const updateCamerasBytes = fs.readFileSync(UPDATE_CAMERAS_PATH);
  return { jsonBytes, cameraModelBytes, updateCamerasBytes };
}

// execute one explicit deterministic generator mode
function main() {
  const mode = process.argv[2];
  const sources = loadSources();
  const rendered = renderCatalog(
    sources.jsonBytes,
    sources.cameraModelBytes,
    sources.updateCamerasBytes
  );
  // write only the one reviewed generated Rust artifact
  if (mode === "--write") {
    fs.writeFileSync(OUTPUT_PATH, rendered);
    return;
  }
  // compare exact bytes without mutating the workspace
  if (mode === "--check") {
    const current = fs.readFileSync(OUTPUT_PATH, "utf8");
    // reject any byte difference from the current canonical sources
    if (current !== rendered) {
      throw new Error("generated camera static catalog is stale");
    }
    return;
  }
  // expose a concise native-JavaScript ordering oracle for external checkers
  if (mode === "--emit-oracle") {
    const data = JSON.parse(sources.jsonBytes.toString("utf8"));
    const entries = Object.entries(data);
    process.stdout.write(
      `${JSON.stringify({
        schema: "ferry-wsf-camera-static-v1",
        sourceHash: sha256(sources.jsonBytes),
        entryCount: entries.length,
        orderedIds: entries.map(([key]) => key),
        configuredIds: entries
          .map(([, row]) => row.id)
          .filter((id) => String(id).substr(0, 4) === "fyi"),
      })}\n`
    );
    return;
  }
  throw new Error(
    "usage: generate_wsf_camera_static_authority.cjs --write|--check|--emit-oracle"
  );
}

main();
