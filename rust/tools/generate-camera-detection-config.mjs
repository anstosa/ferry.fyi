#!/usr/bin/env node

import crypto from "node:crypto";
import { spawnSync } from "node:child_process";
import fs from "node:fs";
import path from "node:path";
import process from "node:process";
import { TextDecoder } from "node:util";
import { fileURLToPath, pathToFileURL } from "node:url";

const REPOSITORY_ROOT = path.resolve(
  path.dirname(fileURLToPath(import.meta.url)),
  "../.."
);
const DEFAULT_SOURCE = path.join(
  REPOSITORY_ROOT,
  "shared/data/camera-detection-areas.json"
);
const DEFAULT_TYPES = path.join(
  REPOSITORY_ROOT,
  "rust/src/contract/generated_schedule.rs"
);
const DEFAULT_OUTPUT = path.join(
  REPOSITORY_ROOT,
  "rust/src/contract/generated_camera_detection_config.rs"
);
const TOP_LEVEL_FIELDS = [
  "cameraIds",
  "cameras",
  "coordinateSpace",
  "origin",
  "pointFormat",
  "reviewedCameraIds",
  "schemaVersion",
  "source",
  "status",
];
const CAMERA_FIELDS = [
  "allowedAreas",
  "detectionEnabled",
  "displayName",
  "excludedAreaNotes",
  "excludedAreas",
  "frameSize",
  "imageUrl",
  "requiresDaylightReview",
  "reviewed",
  "terminal",
  "terminalId",
  "title",
];
const AREA_TYPES = new Map([
  ["queue_lane", "QueueLane"],
  ["holding_lane", "HoldingLane"],
  ["holding_lot", "HoldingLot"],
  ["ferry_slip", "FerrySlip"],
  ["intersection_break", "IntersectionBreak"],
  ["driveway_break", "DrivewayBreak"],
  ["crosswalk_break", "CrosswalkBreak"],
  ["parking_exclusion", "ParkingExclusion"],
  ["opposing_lane_exclusion", "OpposingLaneExclusion"],
  ["other_exclusion", "OtherExclusion"],
]);

// report one stable failure
export class CameraDetectionConfigGenerationError extends Error {
  constructor(message) {
    super(message);
    this.name = "CameraDetectionConfigGenerationError";
  }
}

// hash exact source bytes
function sha256(value) {
  return crypto.createHash("sha256").update(value).digest("hex");
}

// require a plain object
function plainObject(value, label) {
  if (value === null || typeof value !== "object" || Array.isArray(value)) {
    throw new CameraDetectionConfigGenerationError(`${label}: expected object`);
  }
  return value;
}

// compare one closed key set
function exactKeys(value, expected, label, optional = []) {
  const actual = Object.keys(plainObject(value, label)).sort();
  const allowed = [...expected, ...optional].sort();
  const required = expected.filter((key) => !actual.includes(key));
  const unknown = actual.filter((key) => !allowed.includes(key));
  // reject missing or unknown keys
  if (required.length > 0 || unknown.length > 0) {
    throw new CameraDetectionConfigGenerationError(
      `${label}: missing [${required.join(", ")}], unknown [${unknown.join(", ")}]`
    );
  }
}

// require one string
function stringValue(value, label) {
  if (typeof value !== "string") {
    throw new CameraDetectionConfigGenerationError(`${label}: expected string`);
  }
  // reject strings rust cannot represent
  if (!value.isWellFormed()) {
    throw new CameraDetectionConfigGenerationError(
      `${label}: unpaired unicode surrogate`
    );
  }
  return value;
}

// require one boolean
function booleanValue(value, label) {
  if (typeof value !== "boolean") {
    throw new CameraDetectionConfigGenerationError(
      `${label}: expected boolean`
    );
  }
  return value;
}

// require one finite number
function finiteNumber(value, label) {
  if (typeof value !== "number" || !Number.isFinite(value)) {
    throw new CameraDetectionConfigGenerationError(
      `${label}: expected finite number`
    );
  }
  return value;
}

// require one string array
function stringArray(value, label) {
  if (!Array.isArray(value)) {
    throw new CameraDetectionConfigGenerationError(
      `${label}: expected string array`
    );
  }
  // validate every string
  return value.map((entry, index) => stringValue(entry, `${label}[${index}]`));
}

// reject duplicate strings
function uniqueStrings(values, label) {
  const seen = new Set();
  // retain source order
  for (const value of values) {
    if (seen.has(value)) {
      throw new CameraDetectionConfigGenerationError(
        `${label}: duplicate ${value}`
      );
    }
    seen.add(value);
  }
}

// validate one polygon point
function validatePoint(value, label) {
  if (!Array.isArray(value) || value.length !== 2) {
    throw new CameraDetectionConfigGenerationError(`${label}: expected [x, y]`);
  }
  finiteNumber(value[0], `${label}[0]`);
  finiteNumber(value[1], `${label}[1]`);
  // preserve the authoritative normalized-image guard
  if (value[0] < 0 || value[0] > 1 || value[1] < 0 || value[1] > 1) {
    throw new CameraDetectionConfigGenerationError(
      `${label}: coordinates must be between zero and one`
    );
  }
}

// validate one area
function validateArea(value, label) {
  exactKeys(value, ["id", "label", "polygon", "type"], label);
  // preserve the provider header's raw object key order
  if (
    JSON.stringify(Object.keys(value)) !==
    JSON.stringify(["id", "type", "label", "polygon"])
  ) {
    throw new CameraDetectionConfigGenerationError(
      `${label}: expected raw key order id,type,label,polygon`
    );
  }
  const id = stringValue(value.id, `${label}.id`);
  const areaLabel = stringValue(value.label, `${label}.label`);
  // preserve the authoritative nonblank identity guard
  if (id.trim().length === 0 || areaLabel.trim().length === 0) {
    throw new CameraDetectionConfigGenerationError(
      `${label}: id and label must be nonblank`
    );
  }
  const areaType = stringValue(value.type, `${label}.type`);
  // reject widened area types
  if (!AREA_TYPES.has(areaType)) {
    throw new CameraDetectionConfigGenerationError(
      `${label}.type: unsupported ${areaType}`
    );
  }
  if (!Array.isArray(value.polygon)) {
    throw new CameraDetectionConfigGenerationError(
      `${label}.polygon: expected array`
    );
  }
  // keep geometry safe for ray crossing
  if (value.polygon.length < 3) {
    throw new CameraDetectionConfigGenerationError(
      `${label}.polygon: expected at least three points`
    );
  }
  // validate every source point
  value.polygon.forEach((point, index) =>
    validatePoint(point, `${label}.polygon[${index}]`)
  );
}

// validate one camera
function validateCamera(value, label) {
  exactKeys(
    value,
    CAMERA_FIELDS.filter((field) => field !== "detectionEnabled"),
    label,
    ["detectionEnabled"]
  );
  if (Object.hasOwn(value, "detectionEnabled")) {
    booleanValue(value.detectionEnabled, `${label}.detectionEnabled`);
  }
  for (const field of [
    "displayName",
    "imageUrl",
    "terminal",
    "terminalId",
    "title",
  ]) {
    stringValue(value[field], `${label}.${field}`);
  }
  booleanValue(value.requiresDaylightReview, `${label}.requiresDaylightReview`);
  booleanValue(value.reviewed, `${label}.reviewed`);
  stringArray(value.excludedAreaNotes, `${label}.excludedAreaNotes`);
  exactKeys(value.frameSize, ["height", "width"], `${label}.frameSize`);
  finiteNumber(value.frameSize.height, `${label}.frameSize.height`);
  finiteNumber(value.frameSize.width, `${label}.frameSize.width`);
  // preserve the authoritative positive-size guard
  if (value.frameSize.height <= 0 || value.frameSize.width <= 0) {
    throw new CameraDetectionConfigGenerationError(
      `${label}.frameSize: dimensions must be positive`
    );
  }
  for (const field of ["allowedAreas", "excludedAreas"]) {
    if (!Array.isArray(value[field])) {
      throw new CameraDetectionConfigGenerationError(
        `${label}.${field}: expected array`
      );
    }
    // validate every configured area
    value[field].forEach((area, index) =>
      validateArea(area, `${label}.${field}[${index}]`)
    );
  }
}

// validate the complete catalog
function validateCatalog(value) {
  exactKeys(value, TOP_LEVEL_FIELDS, "camera detection catalog");
  if (value.coordinateSpace !== "normalized-image") {
    throw new CameraDetectionConfigGenerationError(
      "coordinateSpace: expected normalized-image"
    );
  }
  if (value.origin !== "top-left") {
    throw new CameraDetectionConfigGenerationError("origin: expected top-left");
  }
  if (JSON.stringify(value.pointFormat) !== JSON.stringify(["x", "y"])) {
    throw new CameraDetectionConfigGenerationError(
      "pointFormat: expected [x, y]"
    );
  }
  if (value.schemaVersion !== 2) {
    throw new CameraDetectionConfigGenerationError("schemaVersion: expected 2");
  }
  stringValue(value.status, "status");
  exactKeys(value.source, ["annotatedAt", "notes", "savedBy"], "source");
  stringValue(value.source.annotatedAt, "source.annotatedAt");
  stringValue(value.source.notes, "source.notes");
  stringValue(value.source.savedBy, "source.savedBy");
  const cameraIds = stringArray(value.cameraIds, "cameraIds");
  const reviewedCameraIds = stringArray(
    value.reviewedCameraIds,
    "reviewedCameraIds"
  );
  uniqueStrings(cameraIds, "cameraIds");
  uniqueStrings(reviewedCameraIds, "reviewedCameraIds");
  const cameras = plainObject(value.cameras, "cameras");
  const cameraKeys = Object.keys(cameras);
  // require exact lookup coverage
  if (
    JSON.stringify([...cameraIds].sort()) !==
    JSON.stringify([...cameraKeys].sort())
  ) {
    throw new CameraDetectionConfigGenerationError(
      "cameras: keys must exactly match cameraIds"
    );
  }
  // validate cameras in canonical roster order
  for (const cameraId of cameraIds) {
    validateCamera(cameras[cameraId], `cameras.${cameraId}`);
  }
  const derivedReviewed = cameraIds.filter(
    (cameraId) => cameras[cameraId].reviewed
  );
  // reject a second inconsistent reviewed roster
  if (JSON.stringify(reviewedCameraIds) !== JSON.stringify(derivedReviewed)) {
    throw new CameraDetectionConfigGenerationError(
      "reviewedCameraIds: expected reviewed cameras in cameraIds order"
    );
  }
  return value;
}

// quote one rust string
function rustString(value) {
  let output = '"';
  // escape each unicode scalar
  for (const character of value) {
    const code = character.codePointAt(0);
    if (character === '"') output += '\\"';
    else if (character === "\\") output += "\\\\";
    else if (character === "\n") output += "\\n";
    else if (character === "\r") output += "\\r";
    else if (character === "\t") output += "\\t";
    else if (code < 0x20 || code === 0x7f)
      output += `\\u{${code.toString(16)}}`;
    else output += character;
  }
  return `${output}"`;
}

// render one rust f64
function rustNumber(value) {
  finiteNumber(value, "generated number");
  if (Object.is(value, -0)) return "-0.0";
  const rendered = value.toString();
  return /[.eE]/u.test(rendered) ? rendered : `${rendered}.0`;
}

// render one rust string vector
function rustStringVec(values) {
  return `vec![${values.map((value) => `${rustString(value)}.to_owned()`).join(", ")}]`;
}

// render one generated area
function renderArea(area) {
  const points = area.polygon
    .map((point) => `[${rustNumber(point[0])}, ${rustNumber(point[1])}]`)
    .join(", ");
  return `CameraDetectionArea {
        id: ${rustString(area.id)}.to_owned(),
        label: ${rustString(area.label)}.to_owned(),
        polygon: vec![${points}],
        r#type: CameraAreaOccupancyType::${AREA_TYPES.get(area.type)},
    }`;
}

// render one area vector
function renderAreas(areas) {
  return `vec![${areas.map(renderArea).join(",\n")}]`;
}

// render one generated camera
function renderCamera(camera) {
  const enabled = Object.hasOwn(camera, "detectionEnabled")
    ? `Some(${camera.detectionEnabled})`
    : "None";
  return `CameraDetectionCameraConfig {
        allowed_areas: ${renderAreas(camera.allowedAreas)},
        detection_enabled: ${enabled},
        display_name: ${rustString(camera.displayName)}.to_owned(),
        excluded_area_notes: ${rustStringVec(camera.excludedAreaNotes)},
        excluded_areas: ${renderAreas(camera.excludedAreas)},
        frame_size: CameraDetectionCameraConfigFrameSize {
            height: ${rustNumber(camera.frameSize.height)},
            width: ${rustNumber(camera.frameSize.width)},
        },
        image_url: ${rustString(camera.imageUrl)}.to_owned(),
        requires_daylight_review: ${camera.requiresDaylightReview},
        reviewed: ${camera.reviewed},
        terminal: ${rustString(camera.terminal)}.to_owned(),
        terminal_id: ${rustString(camera.terminalId)}.to_owned(),
        title: ${rustString(camera.title)}.to_owned(),
    }`;
}

// derive the exact source roster
function eligibleCameraIds(catalog) {
  return catalog.cameraIds.filter((cameraId) => {
    const camera = catalog.cameras[cameraId];
    return (
      camera.detectionEnabled !== false &&
      camera.reviewed &&
      camera.allowedAreas.length > 0
    );
  });
}

// derive exact provider header bytes
function detectorMasks(catalog, eligibleIds) {
  return eligibleIds.map((cameraId) => {
    const camera = catalog.cameras[cameraId];
    return [
      cameraId,
      JSON.stringify({
        allowedAreas: camera.allowedAreas,
        excludedAreas: camera.excludedAreas,
      }),
    ];
  });
}

// normalize generated rust
function formatRust(source) {
  const result = spawnSync(
    "rustfmt",
    ["--edition", "2024", "--emit", "stdout"],
    { encoding: "utf8", input: source, maxBuffer: 8 * 1024 * 1024 }
  );
  if (result.error) {
    throw new CameraDetectionConfigGenerationError(
      `rustfmt failed: ${result.error.message}`
    );
  }
  if (result.status !== 0) {
    throw new CameraDetectionConfigGenerationError(
      `rustfmt rejected generated catalog: ${result.stderr.trim()}`
    );
  }
  return result.stdout;
}

// generate one dependency-free catalog
export function generateCameraDetectionConfigSource({
  sourcePath = DEFAULT_SOURCE,
  typesPath = DEFAULT_TYPES,
} = {}) {
  const sourceBytes = fs.readFileSync(path.resolve(sourcePath));
  const typesBytes = fs.readFileSync(path.resolve(typesPath));
  let sourceText;
  try {
    sourceText = new TextDecoder("utf-8", { fatal: true }).decode(sourceBytes);
  } catch (error) {
    throw new CameraDetectionConfigGenerationError(
      `camera detection catalog is not valid UTF-8: ${error.message}`
    );
  }
  let parsed;
  try {
    parsed = JSON.parse(sourceText);
  } catch (error) {
    throw new CameraDetectionConfigGenerationError(
      `camera detection catalog is invalid JSON: ${error.message}`
    );
  }
  const catalog = validateCatalog(parsed);
  const eligibleIds = eligibleCameraIds(catalog);
  const masks = detectorMasks(catalog, eligibleIds);
  const cameraRows = catalog.cameraIds
    .map(
      (cameraId) =>
        `        (${rustString(cameraId)}.to_owned(), ${renderCamera(catalog.cameras[cameraId])}),`
    )
    .join("\n");
  const eligibleRows = eligibleIds.map(rustString).join(", ");
  const maskRows = masks
    .map(
      ([cameraId, mask]) =>
        `    (${rustString(cameraId)}, ${rustString(mask)}),`
    )
    .join("\n");
  const maskArms = masks
    .map(
      ([cameraId], index) =>
        `        ${rustString(cameraId)} => Some(CAMERA_LINE_DETECTION_MASKS[${index}].1),`
    )
    .join("\n");
  const semanticHash = sha256(JSON.stringify(catalog));
  const masksHash = sha256(JSON.stringify(masks));
  const source = `// @generated by rust/tools/generate-camera-detection-config.mjs; do not edit.

use std::{collections::BTreeMap, sync::LazyLock};

use crate::contract::{
    CameraAreaOccupancyType, CameraDetectionArea, CameraDetectionAreasConfig,
    CameraDetectionAreasConfigCoordinateSpace, CameraDetectionAreasConfigOrigin,
    CameraDetectionAreasConfigPointFormat, CameraDetectionAreasConfigSchemaVersion,
    CameraDetectionCameraConfig, CameraDetectionCameraConfigFrameSize,
};

/// exact raw catalog bytes
pub const CAMERA_DETECTION_CONFIG_SOURCE_SHA256: &str = ${rustString(sha256(sourceBytes))};
/// normalized catalog semantics including audit provenance
pub const CAMERA_DETECTION_CONFIG_SEMANTIC_SHA256: &str = ${rustString(semanticHash)};
/// generated types consumed by this catalog
pub const CAMERA_DETECTION_TYPES_SHA256: &str = ${rustString(sha256(typesBytes))};
/// exact eligible detector-mask byte table
pub const CAMERA_DETECTION_MASKS_SHA256: &str = ${rustString(masksHash)};

/// source annotation timestamp retained outside the wire contract
pub const CAMERA_DETECTION_SOURCE_ANNOTATED_AT: &str = ${rustString(catalog.source.annotatedAt)};
/// source annotation notes retained outside the wire contract
pub const CAMERA_DETECTION_SOURCE_NOTES: &str = ${rustString(catalog.source.notes)};
/// source annotation author retained outside the wire contract
pub const CAMERA_DETECTION_SOURCE_SAVED_BY: &str = ${rustString(catalog.source.savedBy)};

/// active reviewed cameras in canonical source order
pub const CAMERA_LINE_DETECTION_CAMERA_IDS: &[&str] = &[${eligibleRows}];

/// exact pre-serialized detector mask header bytes
pub const CAMERA_LINE_DETECTION_MASKS: &[(&str, &str)] = &[
${maskRows}
];

/// construct the complete catalog once without parsing json at runtime
pub static CAMERA_DETECTION_AREAS_CONFIG: LazyLock<CameraDetectionAreasConfig> =
    LazyLock::new(build_camera_detection_areas_config);

/// borrow the one process-wide generated catalog
pub fn camera_detection_areas_config() -> &'static CameraDetectionAreasConfig {
    &CAMERA_DETECTION_AREAS_CONFIG
}

/// return exact pre-serialized provider header bytes
pub fn camera_line_detection_mask(camera_id: &str) -> Option<&'static str> {
    match camera_id {
${maskArms}
        _ => None,
    }
}

/// allocate the catalog only through the lazy process-wide owner
fn build_camera_detection_areas_config() -> CameraDetectionAreasConfig {
    CameraDetectionAreasConfig {
        camera_ids: ${rustStringVec(catalog.cameraIds)},
        cameras: BTreeMap::from([
${cameraRows}
        ]),
        coordinate_space: CameraDetectionAreasConfigCoordinateSpace::NormalizedImage,
        origin: CameraDetectionAreasConfigOrigin::TopLeft,
        point_format: CameraDetectionAreasConfigPointFormat,
        reviewed_camera_ids: ${rustStringVec(catalog.reviewedCameraIds)},
        schema_version: CameraDetectionAreasConfigSchemaVersion,
        status: ${rustString(catalog.status)}.to_owned(),
    }
}
`;
  return formatRust(source);
}

// parse one narrow command
function parseMode(args) {
  if (args.length === 0) return "check";
  if (
    args.length === 1 &&
    ["--check", "--stdout", "--write"].includes(args[0])
  ) {
    return args[0].slice(2);
  }
  throw new CameraDetectionConfigGenerationError(
    "usage: generate-camera-detection-config.mjs [--check|--stdout|--write]"
  );
}

// execute generation explicitly
function main(args) {
  const mode = parseMode(args);
  const generated = generateCameraDetectionConfigSource();
  if (mode === "stdout") {
    process.stdout.write(generated);
    return;
  }
  if (mode === "write") {
    const temporary = `${DEFAULT_OUTPUT}.${process.pid}.tmp`;
    fs.writeFileSync(temporary, generated, { flag: "wx" });
    fs.renameSync(temporary, DEFAULT_OUTPUT);
    process.stdout.write(
      `wrote ${path.relative(REPOSITORY_ROOT, DEFAULT_OUTPUT)}\n`
    );
    return;
  }
  if (
    !fs.existsSync(DEFAULT_OUTPUT) ||
    fs.readFileSync(DEFAULT_OUTPUT, "utf8") !== generated
  ) {
    throw new CameraDetectionConfigGenerationError(
      "generated camera detection config is stale; run with --write"
    );
  }
  process.stdout.write("generated camera detection config is current\n");
}

const isEntrypoint =
  process.argv[1] !== undefined &&
  pathToFileURL(path.resolve(process.argv[1])).href === import.meta.url;

// avoid side effects when imported
if (isEntrypoint) {
  main(process.argv.slice(2));
}
