import assert from "node:assert/strict";
import { spawnSync } from "node:child_process";
import fs from "node:fs";
import path from "node:path";
import test from "node:test";
import { fileURLToPath } from "node:url";

import { generateScheduleContractSource } from "./generate-schedule-contract.mjs";

const REPOSITORY_ROOT = path.resolve(
  path.dirname(fileURLToPath(import.meta.url)),
  "../.."
);
const PINNED_RUSTC = "/home/linuxbrew/.linuxbrew/Cellar/rust/1.97.1/bin/rustc";
const CANONICAL_SCHEDULE_SOURCE = fs.readFileSync(
  path.join(REPOSITORY_ROOT, "shared/contracts/schedules.ts"),
  "utf8"
);
const CANONICAL_VESSEL_SOURCE = fs.readFileSync(
  path.join(REPOSITORY_ROOT, "shared/contracts/vessels.ts"),
  "utf8"
);
const CANONICAL_CAMERA_SOURCE = fs.readFileSync(
  path.join(REPOSITORY_ROOT, "shared/contracts/cameras.ts"),
  "utf8"
);
const CANONICAL_CAMERA_FRAME_SOURCE = fs.readFileSync(
  path.join(REPOSITORY_ROOT, "shared/contracts/cameraFrames.ts"),
  "utf8"
);
const CANONICAL_CAMERA_DETECTION_SOURCE = fs.readFileSync(
  path.join(REPOSITORY_ROOT, "shared/contracts/cameraDetection.ts"),
  "utf8"
);
const CANONICAL_TERMINAL_SOURCE = fs.readFileSync(
  path.join(REPOSITORY_ROOT, "shared/contracts/terminals.ts"),
  "utf8"
);
const CANONICAL_ROUTE_SOURCE = fs.readFileSync(
  path.join(REPOSITORY_ROOT, "shared/contracts/routes.ts"),
  "utf8"
);
const CANONICAL_BULLETIN_SOURCE = fs.readFileSync(
  path.join(REPOSITORY_ROOT, "shared/contracts/bulletins.ts"),
  "utf8"
);
const CANONICAL_TERMINAL_LOCATION_SOURCE = fs.readFileSync(
  path.join(REPOSITORY_ROOT, "shared/contracts/terminalLocations.ts"),
  "utf8"
);
const CANONICAL_FARE_SOURCE = fs.readFileSync(
  path.join(REPOSITORY_ROOT, "shared/contracts/fares.ts"),
  "utf8"
);
const CANONICAL_LEADERBOARD_SOURCE = fs.readFileSync(
  path.join(REPOSITORY_ROOT, "shared/contracts/leaderboards.ts"),
  "utf8"
);
const fixtureRoots = [];

// allocate one bounded fixture root in memory
function temporaryRoot() {
  const root = fs.mkdtempSync(
    path.join("/dev/shm", "ferry-schedule-contract-")
  );
  fixtureRoots.push(root);
  return root;
}

// write one compiler-resolvable schedule contract fixture
function writeFixture({
  bulletinSource = CANONICAL_BULLETIN_SOURCE,
  cameraDetectionSource = CANONICAL_CAMERA_DETECTION_SOURCE,
  cameraFrameSource = CANONICAL_CAMERA_FRAME_SOURCE,
  cameraSource = CANONICAL_CAMERA_SOURCE,
  fareSource = CANONICAL_FARE_SOURCE,
  leaderboardSource = CANONICAL_LEADERBOARD_SOURCE,
  routeSource = CANONICAL_ROUTE_SOURCE,
  scheduleSource = CANONICAL_SCHEDULE_SOURCE,
  terminalLocationSource = CANONICAL_TERMINAL_LOCATION_SOURCE,
  terminalSource = CANONICAL_TERMINAL_SOURCE,
  vesselSource = CANONICAL_VESSEL_SOURCE,
} = {}) {
  const root = temporaryRoot();
  const bulletinPath = path.join(root, "bulletins.ts");
  const cameraDetectionPath = path.join(root, "cameraDetection.ts");
  const cameraFramePath = path.join(root, "cameraFrames.ts");
  const cameraPath = path.join(root, "cameras.ts");
  const farePath = path.join(root, "fares.ts");
  const leaderboardPath = path.join(root, "leaderboards.ts");
  const routePath = path.join(root, "routes.ts");
  const schedulePath = path.join(root, "schedules.ts");
  const terminalPath = path.join(root, "terminals.ts");
  const terminalLocationPath = path.join(root, "terminalLocations.ts");
  const vesselPath = path.join(root, "vessels.ts");
  fs.writeFileSync(bulletinPath, bulletinSource);
  fs.writeFileSync(cameraDetectionPath, cameraDetectionSource);
  fs.writeFileSync(cameraFramePath, cameraFrameSource);
  fs.writeFileSync(cameraPath, cameraSource);
  fs.writeFileSync(farePath, fareSource);
  fs.writeFileSync(leaderboardPath, leaderboardSource);
  fs.writeFileSync(routePath, routeSource);
  fs.writeFileSync(schedulePath, scheduleSource);
  fs.writeFileSync(terminalPath, terminalSource);
  fs.writeFileSync(terminalLocationPath, terminalLocationSource);
  fs.writeFileSync(vesselPath, vesselSource);
  return {
    bulletinPath,
    cameraDetectionPath,
    cameraFramePath,
    cameraPath,
    farePath,
    leaderboardPath,
    routePath,
    schedulePath,
    terminalLocationPath,
    terminalPath,
    vesselPath,
  };
}

// remove only bounded fixture storage
test.after(() => {
  // clean every owned test directory
  for (const root of fixtureRoots) {
    fs.rmSync(root, { force: true, recursive: true });
  }
});

// prove source locations never enter generated output
test("generation is path independent", () => {
  assert.equal(
    generateScheduleContractSource(writeFixture()),
    generateScheduleContractSource(writeFixture())
  );
});

// prove the canonical nested schedule graph retains exact rust shapes
test("generation preserves nested, nullable, and optional schedule types", () => {
  const generated = generateScheduleContractSource(writeFixture());
  assert.match(generated, /pub struct Schedule \{/);
  assert.match(generated, /pub slots: Vec<Slot>,/);
  assert.match(generated, /pub vessel: Vessel,/);
  assert.match(generated, /pub location: Option<MapPoint>,/);
  assert.match(generated, /pub valid_range: Option<ValidRange>,/);
  assert.match(
    generated,
    /pub capacity_report_updated_at: Option<Option<TsNumber>>,/
  );
  assert.match(generated, /pub source_updated_at: Option<Option<TsNumber>>,/);
  assert.match(generated, /pub water_level_m: Option<TsNumber>,/);
  assert.match(generated, /pub arriving_terminal_id: Option<TsNumber>,/);
  assert.match(generated, /pub struct VesselInfo \{/);
  assert.match(generated, /pub struct VesselSnapshot \{/);
  assert.match(generated, /pub vessels: BTreeMap<String, Vessel>,/);
});

// prove the canonical terminal graph retains recursion, records, and enum values
test("generation preserves nested terminal types", () => {
  const generated = generateScheduleContractSource(writeFixture());
  assert.match(generated, /pub struct Terminal \{/);
  assert.match(generated, /pub mates: Option<Vec<Terminal>>,/);
  assert.match(generated, /pub routes: Option<BTreeMap<String, Route>>,/);
  assert.match(generated, /pub bulletins: Vec<Bulletin>,/);
  assert.match(generated, /pub owner: Option<CameraOwner>,/);
  assert.match(generated, /pub enum Level \{/);
  assert.match(generated, /Self::High => "high",/);
  assert.match(
    generated,
    /pub const SORTED_LEVELS: &\[Level\] = &\[Level::Low, Level::Info, Level::High\];/
  );
  assert.match(generated, /pub struct Bulletin \{/);
  assert.match(generated, /pub url: Option<String>,/);
  assert.match(generated, /pub const TERMINAL_SOURCE_SHA256: &str/);
  assert.match(generated, /pub struct TerminalPoint \{/);
});

// prove the canonical sorted value and optional-null distinctions stay compiler-derived
test("generation preserves bulletin order and optional-null semantics", () => {
  const reordered = generateScheduleContractSource(
    writeFixture({
      bulletinSource: CANONICAL_BULLETIN_SOURCE.replace(
        "[Level.LOW, Level.INFO, Level.HIGH]",
        "[Level.HIGH, Level.INFO, Level.LOW]"
      ),
    })
  );
  assert.match(
    reordered,
    /pub const SORTED_LEVELS: &\[Level\] = &\[Level::High, Level::Info, Level::Low\];/
  );
  const optionalNullable = generateScheduleContractSource(
    writeFixture({
      bulletinSource: CANONICAL_BULLETIN_SOURCE.replace(
        "url?: string;",
        "url?: string | null;"
      ),
    })
  );
  assert.match(optionalNullable, /pub url: Option<Option<String>>,/);
});

// prove the canonical sorted order cannot silently omit a closed level
test("generation rejects incomplete bulletin level order", () => {
  const fixture = writeFixture({
    bulletinSource: CANONICAL_BULLETIN_SOURCE.replace(
      "[Level.LOW, Level.INFO, Level.HIGH]",
      "[Level.LOW, Level.HIGH]"
    ),
  });
  assert.throws(
    () => generateScheduleContractSource(fixture),
    /SortedLevels must contain every Level member exactly once/
  );
});

// prove the isolated owner terminal-location graph reuses the canonical point
test("generation preserves owner terminal-location response types", () => {
  const generated = generateScheduleContractSource(writeFixture());
  assert.match(generated, /pub struct TerminalLocationPoints \{/);
  assert.match(generated, /pub booth: Option<TerminalPoint>,/);
  assert.match(generated, /pub dock: Option<TerminalPoint>,/);
  assert.match(generated, /pub struct AdminTerminalLocation \{/);
  assert.match(generated, /pub abbreviation: String,/);
  assert.match(generated, /pub default_dock: Option<TerminalPoint>,/);
  assert.match(generated, /pub terminal_id: String,/);
  assert.match(generated, /pub updated_at: Option<String>,/);
  assert.match(generated, /pub struct AdminTerminalLocationsResponse \{/);
  assert.match(generated, /pub terminals: Vec<AdminTerminalLocation>,/);
  assert.equal(generated.match(/pub struct TerminalPoint \{/g)?.length, 1);
});

// prove a supported terminal-location field mutation reaches generated rust
test("terminal-location field mutations change generated output", () => {
  const original = generateScheduleContractSource(writeFixture());
  const mutated = generateScheduleContractSource(
    writeFixture({
      terminalLocationSource: CANONICAL_TERMINAL_LOCATION_SOURCE.replace(
        "terminalId: string;",
        "terminalId: number;"
      ),
    })
  );
  assert.notEqual(mutated, original);
  assert.match(mutated, /pub terminal_id: TsNumber,/);
});

// prove unsupported terminal-location unions fail at their exact field
test("generation rejects unsupported terminal-location field unions", () => {
  const fixture = writeFixture({
    terminalLocationSource: CANONICAL_TERMINAL_LOCATION_SOURCE.replace(
      "defaultDock: TerminalPoint | null;",
      "defaultDock: TerminalPoint | string | null;"
    ),
  });
  assert.throws(
    () => generateScheduleContractSource(fixture),
    /AdminTerminalLocation\.defaultDock: unsupported union/
  );
});

// prove inherited booth and dock cannot be detached from their reviewed base
test("generation rejects changed terminal-location inheritance", () => {
  const fixture = writeFixture({
    terminalLocationSource: CANONICAL_TERMINAL_LOCATION_SOURCE.replace(
      "export interface AdminTerminalLocation extends TerminalLocationPoints {",
      "export interface AdminTerminalLocation {"
    ),
  });
  assert.throws(
    () => generateScheduleContractSource(fixture),
    /AdminTerminalLocation: expected exact inheritance from TerminalLocationPoints/
  );
});

// prove selected terminal-location roots must remain direct exports
test("generation rejects a private terminal-location data root", () => {
  const fixture = writeFixture({
    terminalLocationSource: CANONICAL_TERMINAL_LOCATION_SOURCE.replace(
      "export interface AdminTerminalLocationsResponse {",
      "interface AdminTerminalLocationsResponse {"
    ),
  });
  assert.throws(
    () => generateScheduleContractSource(fixture),
    /terminal locations: missing exact exported interface AdminTerminalLocationsResponse/
  );
});

// prove the public leaderboard graph retains exact ranking wire types
test("generation preserves public leaderboard types", () => {
  const generated = generateScheduleContractSource(writeFixture());
  assert.match(generated, /pub struct Leaderboard \{/);
  assert.match(generated, /pub period: LeaderboardPeriod,/);
  assert.match(generated, /pub ranks: Vec<LeaderboardRank>,/);
  assert.match(generated, /pub struct LeaderboardRank \{/);
  assert.match(generated, /pub supporter_badge: bool,/);
  assert.match(generated, /pub enum LeaderboardPeriod \{/);
  assert.match(generated, /Self::Month => "month",/);
  assert.match(generated, /pub const LEADERBOARD_SOURCE_SHA256: &str/);
});

// prove the leaderboard period cannot widen without changing generated output
test("leaderboard period mutations change generated output", () => {
  const original = generateScheduleContractSource(writeFixture());
  const mutated = generateScheduleContractSource(
    writeFixture({
      leaderboardSource: CANONICAL_LEADERBOARD_SOURCE.replace(
        '"all" | "month" | "week"',
        '"all" | "month" | "week" | "year"'
      ),
    })
  );
  assert.notEqual(mutated, original);
  assert.match(mutated, /Self::Year => "year",/);
});

// prove the public camera-frame envelope retains records and nullable freshness
test("generation preserves camera frame response types", () => {
  const generated = generateScheduleContractSource(writeFixture());
  assert.match(generated, /pub struct CameraFrameStatusEnvelope \{/);
  assert.match(
    generated,
    /pub type CameraFrameStatusResponse = BTreeMap<String, CameraFrameStatus>;/
  );
  assert.match(generated, /pub frames: CameraFrameStatusResponse,/);
  assert.match(generated, /pub source_updated_at: Option<TsNumber>,/);
  assert.match(generated, /pub frame_updated_at: Option<TsNumber>,/);
  assert.match(generated, /pub error: Option<String>,/);
  assert.match(generated, /pub const CAMERA_FRAME_SOURCE_SHA256: &str/);
});

// prove the anonymous SSR frame graph exposes availability without transport errors
test("generation preserves public SSR camera frame types", () => {
  const generated = generateScheduleContractSource(writeFixture());
  const start = generated.indexOf("pub struct PublicSsrCameraFrameStatus {");
  const end = generated.indexOf("\n}", start);
  const frame = generated.slice(start, end);
  assert.notEqual(start, -1);
  assert.notEqual(end, -1);
  assert.match(frame, /pub camera_id: String,/);
  assert.match(frame, /pub frame_token: Option<String>,/);
  assert.match(frame, /pub frame_updated_at: Option<TsNumber>,/);
  assert.match(frame, /pub status: PublicSsrCameraFrameStatusStatus,/);
  assert.doesNotMatch(frame, /error/);
  assert.match(generated, /Self::Available => "available",/);
  assert.match(generated, /Self::Unavailable => "unavailable",/);
  assert.match(generated, /pub struct PublicSsrCameraFrameStatusEnvelope \{/);
  assert.match(
    generated,
    /pub frames: BTreeMap<String, PublicSsrCameraFrameStatus>,/
  );
});

// prove the SSR frame shape cannot begin exposing transport error details
test("generation rejects SSR camera frame error leakage", () => {
  const fixture = writeFixture({
    cameraFrameSource: CANONICAL_CAMERA_FRAME_SOURCE.replace(
      '  status: "available" | "unavailable";',
      '  error: string | null;\n  status: "available" | "unavailable";'
    ),
  });
  assert.throws(
    () => generateScheduleContractSource(fixture),
    /PublicSsrCameraFrameStatus: expected exact fields/
  );
});

// prove SSR availability cannot widen beyond the two reviewed public states
test("generation rejects widened SSR camera availability", () => {
  const fixture = writeFixture({
    cameraFrameSource: CANONICAL_CAMERA_FRAME_SOURCE.replace(
      '"available" | "unavailable"',
      '"available" | "unavailable" | "unknown"'
    ),
  });
  assert.throws(
    () => generateScheduleContractSource(fixture),
    /PublicSsrCameraFrameStatus\.status: expected exact literals available, unavailable/
  );
});

// prove every camera-frame export remains explicitly classified
test("generation rejects unknown camera frame exports", () => {
  const fixture = writeFixture({
    cameraFrameSource: `${CANONICAL_CAMERA_FRAME_SOURCE}\nexport interface UnknownCameraFrame { id: string; }\n`,
  });
  assert.throws(
    () => generateScheduleContractSource(fixture),
    /camera frames: unexpected data exports \[UnknownCameraFrame\]/
  );
});

// prove the admitted camera response alias cannot drift from a string-keyed record
test("generation rejects changed camera frame response alias", () => {
  const fixture = writeFixture({
    cameraFrameSource: CANONICAL_CAMERA_FRAME_SOURCE.replace(
      "Record<string, CameraFrameStatus>",
      "CameraFrameStatus[]"
    ),
  });
  assert.throws(
    () => generateScheduleContractSource(fixture),
    /CameraFrameStatusResponse: expected exact string-keyed record alias/
  );
});

// prove the public line-detection response retains exact inherited wire types
test("generation preserves camera line detection response types", () => {
  const generated = generateScheduleContractSource(writeFixture());
  assert.match(
    generated,
    /pub type CameraLineDetectionResponse = BTreeMap<String, CameraLineDetectionStatus>;/
  );
  assert.match(generated, /pub struct CameraLineDetectionStatus \{/);
  assert.match(generated, /pub r#box: VehicleDetectionBox,/);
  assert.match(generated, /pub area_states: Vec<CameraAreaOccupancy>,/);
  assert.match(
    generated,
    /pub detections: Option<Vec<CameraLineVehicleDetection>>,/
  );
  assert.match(generated, /pub type CameraDetectionPoint = \[TsNumber; 2\];/);
  assert.match(generated, /pub enum CameraAreaOccupancyType \{/);
  assert.match(generated, /Self::QueueLane => "queue_lane",/);
  assert.match(generated, /pub const CAMERA_DETECTION_SOURCE_SHA256: &str/);
});

// prove the complete camera detection metadata and configuration graph is emitted
test("generation preserves complete camera detection data types", () => {
  const generated = generateScheduleContractSource(writeFixture());
  assert.match(generated, /pub enum CameraDetectionAreaType \{/);
  assert.match(generated, /pub enum CameraDetectionExclusionType \{/);
  assert.match(generated, /Self::FerrySlip => "ferry_slip",/);
  assert.match(generated, /Self::OtherExclusion => "other_exclusion",/);
  assert.match(generated, /pub struct CameraDetectionArea \{/);
  assert.match(generated, /pub polygon: Vec<CameraDetectionPoint>,/);
  assert.match(generated, /pub r#type: CameraAreaOccupancyType,/);
  assert.match(generated, /pub struct CameraDetectionCameraConfig \{/);
  assert.match(generated, /pub detection_enabled: Option<bool>,/);
  assert.match(
    generated,
    /pub frame_size: CameraDetectionCameraConfigFrameSize,/
  );
  assert.match(generated, /pub struct CameraDetectionAreasConfig \{/);
  assert.match(
    generated,
    /pub cameras: BTreeMap<String, CameraDetectionCameraConfig>,/
  );
  assert.match(
    generated,
    /pub point_format: CameraDetectionAreasConfigPointFormat,/
  );
  assert.match(
    generated,
    /pub const VALUE: \[&'static str; 2\] = \["x", "y"\];/
  );
  assert.match(
    generated,
    /pub schema_version: CameraDetectionAreasConfigSchemaVersion,/
  );
  assert.match(generated, /pub const VALUE: TsNumber = 2\.0;/);
  assert.match(generated, /pub struct VehicleDetection \{/);
  assert.match(generated, /pub struct VehicleDetectionBox \{/);
  assert.match(generated, /pub confidence: TsNumber,/);
  assert.match(generated, /pub struct CameraLineDetectionResult \{/);
  assert.match(generated, /pub struct CameraLineDetectionStatus \{/);
});

// prove both canonical area DTOs share one assignable Rust literal-union type
test("compiled camera area DTOs share their canonical type", () => {
  const root = temporaryRoot();
  const sourcePath = path.join(root, "camera-area-cross-use.rs");
  const outputPath = path.join(root, "camera-area-cross-use.rlib");
  const source = `${generateScheduleContractSource(writeFixture())}
pub fn move_area_type(
    area: CameraDetectionArea,
    mut occupancy: CameraAreaOccupancy,
) -> CameraAreaOccupancy {
    occupancy.r#type = area.r#type;
    occupancy
}
`;
  fs.writeFileSync(sourcePath, source);
  const compiled = spawnSync(
    PINNED_RUSTC,
    [
      "--edition=2024",
      "--crate-name=camera_area_cross_use",
      "--crate-type=lib",
      "-Dwarnings",
      sourcePath,
      "-o",
      outputPath,
    ],
    { encoding: "utf8" }
  );
  assert.equal(compiled.status, 0, compiled.stderr);
});

// prove both camera area literal families remain closed and separately named
test("generation rejects widened camera detection area literals", () => {
  const fixture = writeFixture({
    cameraDetectionSource: CANONICAL_CAMERA_DETECTION_SOURCE.replace(
      '"queue_lane" | "holding_lane" | "holding_lot" | "ferry_slip"',
      '"queue_lane" | "holding_lane" | "holding_lot" | "ferry_slip" | "road"'
    ),
  });
  assert.throws(
    () => generateScheduleContractSource(fixture),
    /CameraDetectionAreaType: expected exact literals/
  );
});

// prove area fields cannot substitute or reorder their two canonical families
test("generation rejects changed camera detection area family union", () => {
  const fixture = writeFixture({
    cameraDetectionSource: CANONICAL_CAMERA_DETECTION_SOURCE.replace(
      "type: CameraDetectionAreaType | CameraDetectionExclusionType;",
      "type: CameraDetectionExclusionType | CameraDetectionAreaType;"
    ),
  });
  assert.throws(
    () => generateScheduleContractSource(fixture),
    /CameraDetectionArea\.type: expected exact literal alias union/
  );
});

// prove occupancy fields independently retain the same two canonical families
test("generation rejects changed camera occupancy family union", () => {
  const fixture = writeFixture({
    cameraDetectionSource: CANONICAL_CAMERA_DETECTION_SOURCE.replace(
      `export interface CameraAreaOccupancy {
  areaId: string;
  label: string;
  state: CameraAreaOccupancyState;
  type: CameraDetectionAreaType | CameraDetectionExclusionType;
}`,
      `export interface CameraAreaOccupancy {
  areaId: string;
  label: string;
  state: CameraAreaOccupancyState;
  type: CameraDetectionExclusionType | CameraDetectionAreaType;
}`
    ),
  });
  assert.throws(
    () => generateScheduleContractSource(fixture),
    /CameraAreaOccupancy\.type: expected exact literal alias union/
  );
});

// prove point-format positions remain the exact x then y tuple
test("generation rejects changed camera detection point format", () => {
  const fixture = writeFixture({
    cameraDetectionSource: CANONICAL_CAMERA_DETECTION_SOURCE.replace(
      'pointFormat: ["x", "y"];',
      'pointFormat: ["y", "x"];'
    ),
  });
  assert.throws(
    () => generateScheduleContractSource(fixture),
    /CameraDetectionAreasConfig\.pointFormat: expected exact string tuple \[x, y\]/
  );
});

// prove the detection schema marker remains the reviewed numeric literal
test("generation rejects changed camera detection schema version", () => {
  const fixture = writeFixture({
    cameraDetectionSource: CANONICAL_CAMERA_DETECTION_SOURCE.replace(
      "schemaVersion: 2;",
      "schemaVersion: 3;"
    ),
  });
  assert.throws(
    () => generateScheduleContractSource(fixture),
    /CameraDetectionAreasConfig\.schemaVersion: expected exact numeric literal 2/
  );
});

// prove Record resolves to the compiler's standard-library declaration
test("generation rejects shadowed camera detection Record", () => {
  const fixture = writeFixture({
    cameraDetectionSource: `type Record<Key extends PropertyKey, Value> = { [Name in Key]: Value };\n${CANONICAL_CAMERA_DETECTION_SOURCE}`,
  });
  assert.throws(
    () => generateScheduleContractSource(fixture),
    /CameraLineDetectionResponse: Record must be Record<string, Value>/
  );
});

// prove camera detection interfaces cannot hide behavior in method members
test("generation rejects camera detection methods", () => {
  const fixture = writeFixture({
    cameraDetectionSource: CANONICAL_CAMERA_DETECTION_SOURCE.replace(
      "  title: string;",
      "  title(): string;"
    ),
  });
  assert.throws(
    () => generateScheduleContractSource(fixture),
    /CameraDetectionCameraConfig: methods, modifiers, initializers, and untyped members are unsupported/
  );
});

// prove camera detection aliases cannot erase shape behind default generics
test("generation rejects generic camera detection aliases", () => {
  const fixture = writeFixture({
    cameraDetectionSource: CANONICAL_CAMERA_DETECTION_SOURCE.replace(
      "export type CameraDetectionAreaType =",
      "export type CameraDetectionAreaType<Unused = never> ="
    ),
  });
  assert.throws(
    () => generateScheduleContractSource(fixture),
    /CameraDetectionAreaType: generics are unsupported/
  );
});

// prove every camera-detection export remains explicitly classified
test("generation rejects unknown camera detection exports", () => {
  const fixture = writeFixture({
    cameraDetectionSource: `${CANONICAL_CAMERA_DETECTION_SOURCE}\nexport interface UnknownCameraDetection { id: string; }\n`,
  });
  assert.throws(
    () => generateScheduleContractSource(fixture),
    /camera detection: unexpected data exports \[UnknownCameraDetection\]/
  );
});

// prove the reviewed detection response record cannot widen
test("generation rejects changed camera line detection response alias", () => {
  const fixture = writeFixture({
    cameraDetectionSource: CANONICAL_CAMERA_DETECTION_SOURCE.replace(
      "Record<\n  string,\n  CameraLineDetectionStatus\n>",
      "CameraLineDetectionStatus[]"
    ),
  });
  assert.throws(
    () => generateScheduleContractSource(fixture),
    /CameraLineDetectionResponse: expected exact string-keyed record alias/
  );
});

// prove the reviewed detection status inheritance edge cannot disappear
test("generation rejects changed camera line detection inheritance", () => {
  const fixture = writeFixture({
    cameraDetectionSource: CANONICAL_CAMERA_DETECTION_SOURCE.replace(
      "export interface CameraLineDetectionStatus extends CameraLineDetectionResult {",
      "export interface CameraLineDetectionStatus {"
    ),
  });
  assert.throws(
    () => generateScheduleContractSource(fixture),
    /CameraLineDetectionStatus: expected exact inheritance from CameraLineDetectionResult/
  );
});

// prove the canonical image point cannot widen to a variable-length array
test("generation rejects changed camera detection point tuple", () => {
  const fixture = writeFixture({
    cameraDetectionSource: CANONICAL_CAMERA_DETECTION_SOURCE.replace(
      "export type CameraDetectionPoint = [number, number];",
      "export type CameraDetectionPoint = number[];"
    ),
  });
  assert.throws(
    () => generateScheduleContractSource(fixture),
    /CameraDetectionPoint: expected exact two-number tuple alias/
  );
});

// prove catalog response states retain canonical payloads and date aliases
test("generation preserves fare catalog response types", () => {
  const generated = generateScheduleContractSource(writeFixture());
  assert.match(generated, /pub type FareTripDate = String;/);
  assert.match(generated, /pub struct FareCurrentCatalogResponse \{/);
  assert.match(generated, /pub catalog: FareCatalog,/);
  assert.match(generated, /pub default_rates: Option<FareDefaultRates>,/);
  assert.match(generated, /pub collection_description: Option<String>,/);
  assert.match(generated, /pub struct FareNoFareResponse \{/);
  assert.match(generated, /pub struct FareUnavailableResponse \{/);
  assert.match(generated, /pub enum FareUnavailableResponseReason \{/);
  assert.match(generated, /Self::InvalidRequest => "invalid-request",/);
  assert.match(generated, /pub const FARE_SOURCE_SHA256: &str/);
});

// prove quote requests flatten only their canonical trip-request base
test("generation preserves fare quote response types", () => {
  const generated = generateScheduleContractSource(writeFixture());
  assert.match(generated, /pub struct FareQuoteRequest \{/);
  assert.match(generated, /pub arriving_terminal_id: String,/);
  assert.match(generated, /pub line_items: Vec<FareLineItemSelection>,/);
  assert.match(generated, /pub struct FareCurrentQuoteResponse \{/);
  assert.match(generated, /pub struct FareStaleQuoteResponse \{/);
  assert.match(generated, /pub enum FareTotalType \{/);
  assert.match(generated, /pub r#type: FareTotalType,/);
  assert.match(generated, /Self::Return => "return",/);
});

// prove closed typescript literals retain exact wire spellings
test("generation preserves literal unions", () => {
  const generated = generateScheduleContractSource(writeFixture());
  assert.match(generated, /pub enum ForecastRouteClass \{/);
  assert.match(generated, /Self::HighVariance => "high-variance",/);
  assert.match(generated, /"gps" => Some\(Self::Gps\),/);
  assert.match(generated, /_ => None,/);
});

// prove absence and explicit null do not collapse during generation
test("generation distinguishes optional nullable fields", () => {
  const fixture = writeFixture({
    scheduleSource: CANONICAL_SCHEDULE_SOURCE.replace(
      "capacityReportUpdatedAt?: number | null;",
      "capacityReportUpdatedAt: number | null;"
    ),
  });
  const generated = generateScheduleContractSource(fixture);
  assert.match(generated, /pub capacity_report_updated_at: Option<TsNumber>,/);
  assert.doesNotMatch(
    generated,
    /pub capacity_report_updated_at: Option<Option<TsNumber>>,/
  );
});

// prove newly admitted literals change both schema and generated enum
test("literal mutations change generated output", () => {
  const original = generateScheduleContractSource(writeFixture());
  const mutated = generateScheduleContractSource(
    writeFixture({
      scheduleSource: CANONICAL_SCHEDULE_SOURCE.replace(
        '"low" | "medium" | "high"',
        '"low" | "medium" | "high" | "very-high"'
      ),
    })
  );
  assert.notEqual(mutated, original);
  assert.match(mutated, /VeryHigh,/);
  assert.match(mutated, /Self::VeryHigh => "very-high",/);
});

// prove a source-only mutation changes explicit provenance
test("source provenance changes independently of schema", () => {
  const original = generateScheduleContractSource(writeFixture());
  const mutated = generateScheduleContractSource(
    writeFixture({
      cameraSource: `${CANONICAL_CAMERA_SOURCE}\n// provenance mutation\n`,
    })
  );
  assert.notEqual(mutated, original);
  assert.match(mutated, /pub const CAMERA_SOURCE_SHA256: &str/);
});

// prove unsupported reachable unions fail closed with their owner path
test("generation rejects unsupported reachable unions", () => {
  const fixture = writeFixture({
    scheduleSource: CANONICAL_SCHEDULE_SOURCE.replace(
      "arrivalId: string;",
      "arrivalId: string | boolean;"
    ),
  });
  assert.throws(
    () => generateScheduleContractSource(fixture),
    /Crossing\.arrivalId: unsupported union string \| boolean/
  );
});

// prove compiler errors stop generation before schema traversal
test("generation rejects compiler-invalid canonical roots", () => {
  const fixture = writeFixture({
    vesselSource: CANONICAL_VESSEL_SOURCE.replace(
      'import { MapPoint } from "./cameras";',
      'import { MissingPoint as MapPoint } from "./cameras";'
    ),
  });
  assert.throws(
    () => generateScheduleContractSource(fixture),
    /typescript compiler rejected schedule contracts/
  );
});

// prove compiler-resolved references cannot escape the admitted source roots
test("generation rejects references outside admitted roots", () => {
  const fixture = writeFixture({
    vesselSource: CANONICAL_VESSEL_SOURCE.replace(
      'from "./cameras"',
      'from "./alternate-cameras"'
    ),
  });
  fs.writeFileSync(
    path.join(path.dirname(fixture.cameraPath), "alternate-cameras.ts"),
    CANONICAL_CAMERA_SOURCE
  );
  assert.throws(
    () => generateScheduleContractSource(fixture),
    /Vessel\.location: type MapPoint resolves outside admitted schedule roots/
  );
});

// prove the canonical record cannot widen beyond string object keys
test("generation rejects non-string record keys", () => {
  const fixture = writeFixture({
    vesselSource: CANONICAL_VESSEL_SOURCE.replace(
      "Record<string, Vessel>",
      "Record<number, Vessel>"
    ),
  });
  assert.throws(
    () => generateScheduleContractSource(fixture),
    /VesselSnapshot\.vessels: Record must be Record<string, Value>/
  );
});

// prove recursive objects require an allocating canonical container
test("generation rejects direct terminal recursion", () => {
  const fixture = writeFixture({
    terminalSource: CANONICAL_TERMINAL_SOURCE.replace(
      "mates?: Terminal[];",
      "mates?: Terminal;"
    ),
  });
  assert.throws(
    () => generateScheduleContractSource(fixture),
    /Terminal\.mates: recursive type Terminal requires an array or record/
  );
});

// prove typescript enums cannot drift to implicit numeric wire values
test("generation rejects numeric enum members", () => {
  const fixture = writeFixture({
    bulletinSource: CANONICAL_BULLETIN_SOURCE.replace(
      'HIGH = "high"',
      "HIGH = 1"
    ),
  });
  assert.throws(
    () => generateScheduleContractSource(fixture),
    /Level: enum members must have string literal values/
  );
});

// prove inherited reachable fields cannot be silently erased
test("generation rejects interface inheritance", () => {
  const fixture = writeFixture({
    terminalSource: CANONICAL_TERMINAL_SOURCE.replace(
      "export interface Terminal {",
      "export interface Terminal extends Address {"
    ),
  });
  assert.throws(
    () => generateScheduleContractSource(fixture),
    /Terminal: interface inheritance and generics are unsupported/
  );
});

// prove the one admitted inheritance edge cannot drift or widen
test("generation rejects changed fare quote inheritance", () => {
  const fixture = writeFixture({
    fareSource: CANONICAL_FARE_SOURCE.replace(
      "export interface FareQuoteRequest extends FareTripRequest {",
      "export interface FareQuoteRequest {"
    ),
  });
  assert.throws(
    () => generateScheduleContractSource(fixture),
    /FareQuoteRequest: expected exact inheritance from FareTripRequest/
  );
});

// canonical fare unions retain exact target identity and discriminants
test("generates the exact canonical fare reference unions", () => {
  const generated = generateScheduleContractSource(writeFixture());
  assert.match(
    generated,
    /pub enum FareCatalogResult \{\s+Catalog\(Box<FareCatalog>\),\s+NoFare\(Box<FareNoFare>\),/u
  );
  assert.match(
    generated,
    /pub enum FareQuoteResult \{\s+Quote\(Box<FareQuote>\),/u
  );
  assert.match(
    generated,
    /pub enum FareCatalogApiResponse \{\s+Current\(Box<FareCurrentCatalogResponse>\),/u
  );
  assert.match(generated, /Stale\(Box<FareStaleQuoteResponse>\)/u);
  assert.throws(
    () =>
      generateScheduleContractSource(
        writeFixture({
          fareSource: CANONICAL_FARE_SOURCE.replace(
            "FareCatalog | FareNoFare",
            "FareCatalog | FareQuote"
          ),
        })
      ),
    /changed union member FareCatalogResult/u
  );
  assert.throws(
    () =>
      generateScheduleContractSource(
        writeFixture({
          fareSource: CANONICAL_FARE_SOURCE.replace(
            'kind: "catalog";',
            'kind: "alternate";'
          ),
        })
      ),
    /changed discriminant FareCatalog.kind/u
  );
});
