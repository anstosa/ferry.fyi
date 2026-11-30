import assert from "node:assert/strict";
import { Buffer } from "node:buffer";
import crypto from "node:crypto";
import fs from "node:fs";
import path from "node:path";
import { spawnSync } from "node:child_process";
import test from "node:test";
import { fileURLToPath } from "node:url";

import {
  CameraDetectionConfigGenerationError,
  generateCameraDetectionConfigSource,
} from "./generate-camera-detection-config.mjs";

const ROOT = path.resolve(
  path.dirname(fileURLToPath(import.meta.url)),
  "../.."
);
const SOURCE = path.join(ROOT, "shared/data/camera-detection-areas.json");
const TYPES = path.join(ROOT, "rust/src/contract/generated_schedule.rs");
const OUTPUT = path.join(
  ROOT,
  "rust/src/contract/generated_camera_detection_config.rs"
);
const RUSTC = "/home/linuxbrew/.linuxbrew/Cellar/rust/1.97.1/bin/rustc";
const RUSTC_SHA256 =
  "dbe9bd287947d8508b45f39cf826370d3e78151d85df28eefbcad61cb4fb5d23";
const fixtureRoots = [];

// hash one file
function fileHash(file) {
  return crypto
    .createHash("sha256")
    .update(fs.readFileSync(file))
    .digest("hex");
}

// allocate one tmpfs fixture
function temporaryRoot() {
  const root = fs.mkdtempSync(
    path.join("/dev/shm", "ferry-camera-detection-config-")
  );
  fixtureRoots.push(root);
  return root;
}

// clone the canonical json value
function canonicalCatalog() {
  return JSON.parse(fs.readFileSync(SOURCE, "utf8"));
}

// write one mutated catalog
function writeCatalog(mutator = () => {}) {
  const root = temporaryRoot();
  const catalog = canonicalCatalog();
  mutator(catalog);
  const sourcePath = path.join(root, "camera-detection-areas.json");
  fs.writeFileSync(sourcePath, `${JSON.stringify(catalog, null, 2)}\n`);
  return sourcePath;
}

// generate from one catalog fixture
function generate(sourcePath, typesPath = TYPES) {
  return generateCameraDetectionConfigSource({ sourcePath, typesPath });
}

// return the first configured area
function firstArea(catalog) {
  for (const cameraId of catalog.cameraIds) {
    const camera = catalog.cameras[cameraId];
    const area = camera.allowedAreas[0] ?? camera.excludedAreas[0];
    // return the first real polygon
    if (area) return area;
  }
  throw new Error("canonical fixture has no camera area");
}

// compile and execute the generated catalog
function compileGenerated(source) {
  assert.equal(fileHash(RUSTC), RUSTC_SHA256);
  const root = temporaryRoot();
  const typesPath = path.join(root, "generated_schedule.rs");
  const configPath = path.join(root, "generated_camera_detection_config.rs");
  const harnessPath = path.join(root, "catalog.rs");
  const binaryPath = path.join(root, "catalog");
  fs.copyFileSync(TYPES, typesPath);
  fs.writeFileSync(configPath, source);
  fs.writeFileSync(
    harnessPath,
    `#![forbid(unsafe_code)]
#[path = ${JSON.stringify(typesPath)}]
pub mod generated_schedule;
pub mod contract { pub use crate::generated_schedule::*; }
#[path = ${JSON.stringify(configPath)}]
pub mod generated_camera_detection_config;
use generated_camera_detection_config::*;
fn main() {
    let first = camera_detection_areas_config() as *const _;
    let second = camera_detection_areas_config() as *const _;
    assert_eq!(first, second);
    let catalog = camera_detection_areas_config();
    assert_eq!(catalog.camera_ids.len(), 61);
    assert_eq!(catalog.cameras.len(), 61);
    assert_eq!(catalog.reviewed_camera_ids.len(), 12);
    assert_eq!(CAMERA_LINE_DETECTION_CAMERA_IDS, ["9174", "9166", "9172", "9175", "9161", "9728", "9394", "9164"]);
    assert_eq!(CAMERA_LINE_DETECTION_MASKS.len(), 8);
    assert_eq!(CAMERA_DETECTION_CONFIG_SOURCE_SHA256, "860a566db5b363a67909fd037cb8965d560296b2588314310d985de3ff5edb68");
    assert_eq!(CAMERA_DETECTION_TYPES_SHA256, "7d77a8a546cb777fd8df3b3bd56990fa82e8dc9d42124134a97c2578eb559c09");
    assert_eq!(CAMERA_DETECTION_MASKS_SHA256, "037703d6028661839d5ea5f6ef0c1facfd1bdf98a6baf933495d3403ce0a39fc");
    assert_eq!(CAMERA_DETECTION_SOURCE_ANNOTATED_AT, "2026-10-27T02:36:34.105Z");
    assert_eq!(CAMERA_DETECTION_SOURCE_SAVED_BY, "ferry-fyi-camera-detection-debugger");
    assert!(!CAMERA_DETECTION_SOURCE_NOTES.is_empty());
    for (camera_id, mask) in CAMERA_LINE_DETECTION_MASKS {
        assert_eq!(camera_line_detection_mask(camera_id), Some(*mask));
        assert!(!mask.is_empty());
    }
    assert_eq!(camera_line_detection_mask("9048"), None);
    assert_eq!(catalog.cameras["9048"].detection_enabled, Some(true));
    assert_eq!(catalog.cameras["9048"].frame_size.width, 400.0);
    assert_eq!(catalog.cameras["9048"].frame_size.height, 245.0);
    let polygon_count: usize = catalog.cameras.values().map(|camera| camera.allowed_areas.len() + camera.excluded_areas.len()).sum();
    let point_count: usize = catalog.cameras.values().flat_map(|camera| camera.allowed_areas.iter().chain(&camera.excluded_areas)).map(|area| area.polygon.len()).sum();
    assert_eq!(polygon_count, 37);
    assert_eq!(point_count, 207);
}
`
  );
  const environment = {
    HOME: "/dev/shm",
    LC_ALL: "C",
    PATH: "/home/linuxbrew/.linuxbrew/Cellar/rust/1.97.1/bin:/usr/bin:/bin",
    TMPDIR: "/dev/shm",
  };
  // compile through the no-network namespace
  for (const optimization of [[], ["-O"]]) {
    const compiled = spawnSync(
      "/usr/bin/unshare",
      [
        "--user",
        "--map-current-user",
        "--net",
        "--pid",
        "--fork",
        RUSTC,
        ...optimization,
        "--edition=2024",
        "-D",
        "warnings",
        harnessPath,
        "-o",
        binaryPath,
      ],
      { encoding: "utf8", env: environment }
    );
    assert.equal(compiled.status, 0, compiled.stderr);
    const executed = spawnSync(
      "/usr/bin/unshare",
      ["--user", "--map-current-user", "--net", "--pid", "--fork", binaryPath],
      { encoding: "utf8", env: environment }
    );
    assert.equal(executed.status, 0, executed.stderr);
  }
}

// remove every bounded fixture
test.after(() => {
  for (const root of fixtureRoots) {
    fs.rmSync(root, { force: true, recursive: true });
  }
});

// prove checked-in generation and compilation
test("canonical catalog is deterministic and compiles against generated types", () => {
  const generated = generate(SOURCE);
  assert.equal(generated, fs.readFileSync(OUTPUT, "utf8"));
  assert.equal(generated, generate(SOURCE));
  compileGenerated(generated);
});

// prove source path does not affect output
test("generation is path independent", () => {
  const root = temporaryRoot();
  const sourcePath = path.join(root, "renamed.json");
  const typesPath = path.join(root, "renamed.rs");
  fs.copyFileSync(SOURCE, sourcePath);
  fs.copyFileSync(TYPES, typesPath);
  assert.equal(generate(sourcePath, typesPath), generate(SOURCE));
});

// prove exact source roster and mask bytes
test("generation preserves active order and exact detector mask bytes", () => {
  const catalog = canonicalCatalog();
  const eligible = catalog.cameraIds.filter((cameraId) => {
    const camera = catalog.cameras[cameraId];
    return (
      camera.detectionEnabled !== false &&
      camera.reviewed &&
      camera.allowedAreas.length > 0
    );
  });
  assert.deepEqual(eligible, [
    "9174",
    "9166",
    "9172",
    "9175",
    "9161",
    "9728",
    "9394",
    "9164",
  ]);
  const masks = eligible.map((cameraId) => {
    const camera = catalog.cameras[cameraId];
    return [
      cameraId,
      JSON.stringify({
        allowedAreas: camera.allowedAreas,
        excludedAreas: camera.excludedAreas,
      }),
    ];
  });
  assert.equal(
    crypto.createHash("sha256").update(JSON.stringify(masks)).digest("hex"),
    "037703d6028661839d5ea5f6ef0c1facfd1bdf98a6baf933495d3403ce0a39fc"
  );
  const generated = generate(SOURCE);
  // require every exact raw mask in emitted rust
  for (const [, mask] of masks) {
    assert.ok(generated.includes(JSON.stringify(mask)));
  }
});

// prove valid data mutations affect generated bytes
test("valid catalog changes affect generated output", () => {
  const changed = writeCatalog((catalog) => {
    catalog.cameras["9048"].displayName = "Changed fixture camera";
  });
  assert.notEqual(generate(changed), generate(SOURCE));
});

// prove optional detection flag semantics
test("missing optional detection flag emits None", () => {
  const changed = writeCatalog((catalog) => {
    delete catalog.cameras["9048"].detectionEnabled;
  });
  const generated = generate(changed);
  assert.match(
    generated,
    /"9048"\.to_owned\(\),\s*CameraDetectionCameraConfig \{[\s\S]*?detection_enabled: None,/
  );
});

// prove unknown top-level behavior cannot disappear
test("unknown top-level fields fail closed", () => {
  const changed = writeCatalog((catalog) => {
    catalog.unreviewedBehavior = true;
  });
  assert.throws(
    () => generate(changed),
    (error) =>
      error instanceof CameraDetectionConfigGenerationError &&
      /unknown \[unreviewedBehavior\]/.test(error.message)
  );
});

// prove audit metadata cannot disappear
test("source audit fields are exact and required", () => {
  const changed = writeCatalog((catalog) => {
    catalog.source.reviewer = "unknown";
  });
  assert.throws(
    () => generate(changed),
    /source: missing \[\], unknown \[reviewer\]/
  );
});

// prove camera shapes stay closed
test("unknown camera fields fail closed", () => {
  const changed = writeCatalog((catalog) => {
    catalog.cameras["9048"].providerMode = "unreviewed";
  });
  assert.throws(() => generate(changed), /unknown \[providerMode\]/);
});

// prove exact keyed coverage
test("camera ids and keyed cameras cannot diverge", () => {
  const changed = writeCatalog((catalog) => {
    catalog.cameraIds.pop();
  });
  assert.throws(() => generate(changed), /keys must exactly match cameraIds/);
});

// prove source roster identities stay unique
test("duplicate camera ids fail closed", () => {
  const changed = writeCatalog((catalog) => {
    catalog.cameraIds[1] = catalog.cameraIds[0];
  });
  assert.throws(() => generate(changed), /duplicate/);
});

// prove reviewed roster consistency
test("reviewed roster cannot diverge from camera flags", () => {
  const changed = writeCatalog((catalog) => {
    catalog.reviewedCameraIds.reverse();
  });
  assert.throws(() => generate(changed), /expected reviewed cameras/);
});

// prove closed root literals
test("root schema literals fail closed", () => {
  for (const mutation of [
    (catalog) => {
      catalog.coordinateSpace = "pixels";
    },
    (catalog) => {
      catalog.origin = "bottom-left";
    },
    (catalog) => {
      catalog.pointFormat = ["y", "x"];
    },
    (catalog) => {
      catalog.schemaVersion = 3;
    },
  ]) {
    assert.throws(() => generate(writeCatalog(mutation)), /expected/);
  }
});

// prove closed area literals
test("area type widening fails closed", () => {
  const changed = writeCatalog((catalog) => {
    firstArea(catalog).type = "future_lane";
  });
  assert.throws(() => generate(changed), /unsupported future_lane/);
});

// prove source object order remains byte-compatible
test("area object order drift fails closed", () => {
  const changed = writeCatalog((catalog) => {
    const area = firstArea(catalog);
    const reordered = {
      id: area.id,
      label: area.label,
      polygon: area.polygon,
      type: area.type,
    };
    const camera = Object.values(catalog.cameras).find((candidate) =>
      candidate.allowedAreas.includes(area)
    );
    camera.allowedAreas[0] = reordered;
  });
  assert.throws(() => generate(changed), /expected raw key order/);
});

// prove point arity and finiteness
test("invalid polygon points fail closed", () => {
  const tooShort = writeCatalog((catalog) => {
    firstArea(catalog).polygon = [];
  });
  assert.throws(() => generate(tooShort), /expected at least three points/);
  const wrongArity = writeCatalog((catalog) => {
    firstArea(catalog).polygon[0] = [0, 1, 2];
  });
  assert.throws(() => generate(wrongArity), /expected \[x, y\]/);
  const nonNumber = writeCatalog((catalog) => {
    firstArea(catalog).polygon[0][0] = null;
  });
  assert.throws(() => generate(nonNumber), /expected finite number/);
});

// prove normalized boundaries match the authoritative validator
test("polygon points preserve inclusive normalized bounds", () => {
  const boundary = writeCatalog((catalog) => {
    const area = firstArea(catalog);
    area.polygon[0] = [0, 1];
    area.polygon[1] = [1, 0];
  });
  assert.doesNotThrow(() => generate(boundary));
  for (const coordinate of [-Number.EPSILON, 1 + Number.EPSILON]) {
    const outside = writeCatalog((catalog) => {
      firstArea(catalog).polygon[0][0] = coordinate;
    });
    assert.throws(() => generate(outside), /between zero and one/);
  }
});

// prove area identity follows the source trim guard
test("blank area identity and labels fail closed", () => {
  const blankId = writeCatalog((catalog) => {
    firstArea(catalog).id = " \t";
  });
  assert.throws(() => generate(blankId), /id and label must be nonblank/);
  const blankLabel = writeCatalog((catalog) => {
    firstArea(catalog).label = "  ";
  });
  assert.throws(() => generate(blankLabel), /id and label must be nonblank/);
});

// prove camera dimensions follow the source positive guard
test("nonpositive frame dimensions fail closed", () => {
  for (const dimension of ["height", "width"]) {
    for (const value of [0, -1]) {
      const changed = writeCatalog((catalog) => {
        catalog.cameras["9048"].frameSize[dimension] = value;
      });
      assert.throws(() => generate(changed), /dimensions must be positive/);
    }
  }
});

// prove source bytes cannot be replaced during utf-8 decoding
test("invalid utf-8 source bytes fail closed", () => {
  const root = temporaryRoot();
  const sourcePath = path.join(root, "invalid.json");
  fs.writeFileSync(sourcePath, Buffer.from([0xff]));
  assert.throws(() => generate(sourcePath), /not valid UTF-8/);
});

// prove rust source cannot receive invalid unicode scalars
test("unpaired unicode strings fail closed", () => {
  const changed = writeCatalog((catalog) => {
    catalog.cameras["9048"].displayName = "broken-\ud800";
  });
  assert.throws(() => generate(changed), /unpaired unicode surrogate/);
});

// prove type authority bytes are pinned in output
test("generated type changes affect catalog provenance", () => {
  const root = temporaryRoot();
  const typesPath = path.join(root, "generated_schedule.rs");
  fs.writeFileSync(
    typesPath,
    `${fs.readFileSync(TYPES, "utf8")}\n// fixture\n`
  );
  assert.notEqual(generate(SOURCE, typesPath), generate(SOURCE));
});
