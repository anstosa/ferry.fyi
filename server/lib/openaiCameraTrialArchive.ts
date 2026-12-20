import { createHash, randomUUID } from "node:crypto";
import { constants } from "node:fs";
import {
  chown,
  link,
  lstat,
  mkdir,
  open,
  opendir,
  realpath,
  unlink,
} from "node:fs/promises";
import path from "node:path";

import type {
  OpenaiCameraLanePolygon,
  OpenaiCameraSourcePoint,
  OpenaiDiagnosticArtifact,
  OpenaiDiagnosticAttempt,
  OpenaiDiagnosticImage,
  OpenaiDiagnosticRun,
  OpenaiDiagnosticRunSummary,
  OpenaiDiagnosticStatus,
  OpenaiTrialHumanOccupancy,
  OpenaiTrialReviewFrame,
  OpenaiTrialReviewIdentity,
  OpenaiTrialReviewLabel,
  OpenaiTrialReviewRequest,
  OpenaiTrialReviews,
} from "shared/contracts/openaiCameraDiagnostics";
import { isObject } from "shared/lib/objects";

import { DiagnosticStoreError } from "./openaiCameraDiagnosticStore";
import { OpenaiCameraTrialPreparedDisplay } from "./openaiCameraTrialPreparedDisplay";

const INDEX_LIMIT = 16 * 1024 * 1024;
const ANNOTATION_FILE = "camera-detection-areas.json";
const ANNOTATION_LIMIT = 2 * 1024 * 1024;
const MAX_REVIEWS = 1024;
const REVIEW_LIMIT = 16 * 1024;
const REQUEST_LIMIT = 64 * 1024;
const MAX_ARTIFACT_SIZE = 42 * 1024 * 1024;
const TRIAL_SLOT_MS = 5 * 60 * 1000;
const TRIAL_DURATION_MS = 24 * 60 * 60 * 1000;
const TRIAL_BUDGET = 1_000_000_000;
const TRIAL_RESERVATION = 550_000_000;
const TRIAL_TERMINALS = new Set(["5", "14"]);
const TRIAL_TICK_OUTCOMES = new Set([
  "completed",
  "no_eligible_cameras",
  "departure_unavailable",
  "failed",
  "cancelled",
  "budget_halted",
  "skipped_off_tick",
]);
const ID = /^[a-f0-9]{32}$/u;
const HASH = /^[a-f0-9]{64}$/u;
const CAMERA = /^\d{1,16}$/u;
const REVIEW_FILE = /^[a-f0-9]{64}\.json$/u;
const PENDING_FILE = /^\.pending-[a-f0-9]{32}$/u;
const OCCUPANCIES = new Set<OpenaiTrialHumanOccupancy>([
  "empty",
  "low",
  "high",
  "full",
  "unreadable",
]);
const RUN_STATUSES = new Set<OpenaiDiagnosticRunSummary["status"]>([
  "completed",
  "partial",
  "failed",
  "cancelled",
  "interrupted",
  "outcome_unknown",
]);
const REVIEW_RUN_STATUSES = new Set<OpenaiDiagnosticRunSummary["status"]>([
  "completed",
  "partial",
  "failed",
]);
const TRIAL_HALT_REASONS = new Set([
  "operator_stop",
  "deadline",
  "storage_failure",
  "configuration_mismatch",
  "budget_exhausted",
  "usage_invalid",
  "provider_outcome_unknown",
  "runtime_failure",
]);

type NativeImage = Omit<OpenaiDiagnosticImage, "source" | "prepared"> & {
  source: OpenaiDiagnosticArtifact | null;
  prepared: OpenaiDiagnosticArtifact | null;
  dimensions: Pick<
    OpenaiDiagnosticImage,
    | "width"
    | "height"
    | "sourceWidth"
    | "sourceHeight"
    | "rotationDegrees"
    | "laneIds"
    | "sections"
  > | null;
};

type NativeRun = Omit<
  OpenaiDiagnosticRun,
  "generation" | "imageCount" | "attemptCount" | "images"
> & {
  images: NativeImage[];
};

interface Archive {
  generation: string;
  history: string;
  reviewDirectory: string;
  directoryOwner: { uid: number; gid: number };
  model: string;
  detail: string;
  storageLimitBytes: number;
  storageBytes: number;
  runs: OpenaiDiagnosticRun[];
  byId: Map<string, OpenaiDiagnosticRun>;
  frozenCameras?: Record<string, unknown>;
  reviewPairs: ReadonlyMap<string, OpenaiTrialReviewIdentity>;
}

// never disclose a private path or provider cause on archive failure
const unavailable = () =>
  new DiagnosticStoreError(503, "Trial review storage is unavailable");
const invalid = () =>
  new DiagnosticStoreError(
    400,
    "Invalid trial review or retained frame identity"
  );
const conflict = () =>
  new DiagnosticStoreError(
    409,
    "This frame already has a different saved review"
  );
const noLongerCurrent = () =>
  new DiagnosticStoreError(409, "Trial history generation does not match");

// keep system errors distinct from expected absence or a concurrent winner
const errorCode = (error: unknown) =>
  isObject(error) && typeof error.code === "string" ? error.code : undefined;

// never follow a final symlink or accept a group-readable private directory
const privateDirectory = async (directory: string) => {
  const stat = await lstat(directory);
  // reject before using names inside the directory
  if (!stat.isDirectory() || (stat.mode & 0o077) !== 0) {
    throw unavailable();
  }
  return stat;
};

// make metadata publication durable before acknowledging the browser
const syncDirectory = async (directory: string) => {
  const handle = await open(
    directory,
    constants.O_RDONLY | constants.O_DIRECTORY | constants.O_NOFOLLOW
  );
  try {
    await handle.sync();
  } finally {
    await handle.close();
  }
};

// read at most the admitted bytes even if a local file grows after stat
const privateBytes = async (file: string, cap: number) => {
  const handle = await open(
    file,
    constants.O_RDONLY | constants.O_NOFOLLOW | constants.O_NONBLOCK
  );
  try {
    const stat = await handle.stat();
    // admit only private regular files with bounded allocated reads
    if (!stat.isFile() || (stat.mode & 0o077) !== 0 || stat.size > cap) {
      throw unavailable();
    }
    const bytes = Buffer.alloc(stat.size + 1);
    const { bytesRead } = await handle.read(bytes, 0, bytes.length, 0);
    // reject concurrent size changes instead of returning a partial document
    if (bytesRead !== stat.size) {
      throw unavailable();
    }
    return bytes.subarray(0, bytesRead);
  } finally {
    await handle.close();
  }
};

// parse only an object at a private document boundary
const objectJson = (bytes: Buffer): Record<string, unknown> => {
  const value: unknown = JSON.parse(bytes.toString("utf8"));
  // every archived top-level document has a named schema
  if (!isObject(value)) {
    throw unavailable();
  }
  return value;
};

// require bounded ASCII identifiers before any pathname construction
const matches = (pattern: RegExp, value: unknown): value is string =>
  typeof value === "string" && pattern.test(value);

// derive the same key on native and Node without depending on run order
const reviewKey = ({
  generation,
  cameraId,
  sourceSha256,
  preparedSha256,
}: Pick<
  OpenaiTrialReviewIdentity,
  "generation" | "cameraId" | "sourceSha256" | "preparedSha256"
>) =>
  createHash("sha256")
    .update(
      JSON.stringify([generation, cameraId, sourceSha256, preparedSha256])
    )
    .digest("hex");

// keep unrelated extra keys from becoming part of persistent evidence
const exactKeys = (value: Record<string, unknown>, keys: readonly string[]) =>
  keys.length === Object.keys(value).length &&
  keys.every((key) => Object.prototype.hasOwnProperty.call(value, key));

// check opaque manifest descriptors before using a path or allocating bytes
const isArtifact = (value: unknown): value is OpenaiDiagnosticArtifact =>
  isObject(value) &&
  matches(ID, value.artifactId) &&
  matches(HASH, value.sha256) &&
  typeof value.size === "number" &&
  Number.isSafeInteger(value.size) &&
  value.size > 0 &&
  value.size <= MAX_ARTIFACT_SIZE &&
  typeof value.contentType === "string" &&
  ["source", "prepared", "request", "response"].includes(String(value.kind));

// trust only bounded bytes that match the completed trial's frozen digest
const readFrozenCameras = async (
  root: string,
  manifest: Record<string, unknown>
): Promise<Record<string, unknown> | undefined> => {
  // never use a manifest-supplied path or a live editor fallback
  if (
    manifest.annotationFile !== ANNOTATION_FILE ||
    !matches(HASH, manifest.annotationSha256)
  ) {
    return undefined;
  }
  try {
    const bytes = await privateBytes(
      path.join(root, ANNOTATION_FILE),
      ANNOTATION_LIMIT
    );
    // reject modified snapshots before checking their coordinate system
    if (
      createHash("sha256").update(bytes).digest("hex") !==
      manifest.annotationSha256
    ) {
      return undefined;
    }
    const frozen = objectJson(bytes);
    return frozen.schemaVersion === 2 &&
      frozen.coordinateSpace === "normalized-image" &&
      frozen.origin === "top-left" &&
      Array.isArray(frozen.pointFormat) &&
      frozen.pointFormat.length === 2 &&
      frozen.pointFormat[0] === "x" &&
      frozen.pointFormat[1] === "y" &&
      isObject(frozen.cameras)
      ? frozen.cameras
      : undefined;
  } catch {
    // an unavailable overlay never hides valid retained evidence
    return undefined;
  }
};

// scale exact normalized vertices without snapping the vector to a pixel grid
const sourcePoints = (polygon: unknown, width: number, height: number) => {
  // reject malformed or unbounded contours before projecting them
  if (!Array.isArray(polygon) || polygon.length < 3 || polygon.length > 256) {
    return undefined;
  }
  const points: OpenaiCameraSourcePoint[] = [];
  // preserve the saved vertex order
  for (const point of polygon as unknown[]) {
    // no off-image, nonnumeric or malformed vertices are admitted
    if (
      !Array.isArray(point) ||
      point.length !== 2 ||
      !point.every(
        (coordinate: unknown) =>
          typeof coordinate === "number" && coordinate >= 0 && coordinate <= 1
      )
    ) {
      return undefined;
    }
    points.push([point[0] * width, point[1] * height]);
  }
  return points;
};

// bind only the retained image's lane IDs to the matching source-size snapshot
const withSourcePolygons = (
  image: OpenaiDiagnosticImage,
  camera: unknown
): OpenaiDiagnosticImage => {
  const { sourceWidth, sourceHeight, laneIds } = image;
  // no pair, incomplete geometry or mismatched capture dimensions means no overlay
  if (
    !image.source ||
    !image.prepared ||
    !laneIds?.length ||
    typeof sourceWidth !== "number" ||
    !Number.isSafeInteger(sourceWidth) ||
    sourceWidth <= 0 ||
    typeof sourceHeight !== "number" ||
    !Number.isSafeInteger(sourceHeight) ||
    sourceHeight <= 0 ||
    !isObject(camera) ||
    !isObject(camera.frameSize) ||
    camera.frameSize.width !== sourceWidth ||
    camera.frameSize.height !== sourceHeight ||
    !Array.isArray(camera.allowedAreas) ||
    camera.allowedAreas.length > 64 ||
    !Array.isArray(camera.excludedAreas) ||
    camera.excludedAreas.length > 64
  ) {
    return image;
  }
  const sourceLanePolygons: OpenaiCameraLanePolygon[] = [];
  // match each displayed marker in the exact retained lane order
  for (const laneId of laneIds) {
    const matches = camera.allowedAreas.filter(
      (area: unknown) => isObject(area) && area.id === laneId
    );
    const points =
      matches.length === 1
        ? sourcePoints(matches[0].polygon, sourceWidth, sourceHeight)
        : undefined;
    // don't silently substitute or omit a retained lane
    if (!points) {
      return image;
    }
    sourceLanePolygons.push({ laneId, points });
  }
  const sourceExcludedPolygons: OpenaiCameraSourcePoint[][] = [];
  // show only the exclusions actually present in that frozen camera
  for (const area of camera.excludedAreas as unknown[]) {
    const points = isObject(area)
      ? sourcePoints(area.polygon, sourceWidth, sourceHeight)
      : undefined;
    // a broken exclusion must not suggest the associated region participates
    if (!points) {
      return image;
    }
    sourceExcludedPolygons.push(points);
  }
  return { ...image, sourceLanePolygons, sourceExcludedPolygons };
};

// recognize exact paired images that support independent lane review
const hasReviewPair = (
  image: OpenaiDiagnosticImage
): image is OpenaiDiagnosticImage & {
  source: OpenaiDiagnosticArtifact;
  prepared: OpenaiDiagnosticArtifact;
  laneIds: string[];
} =>
  image.source?.kind === "source" &&
  image.prepared?.kind === "prepared" &&
  [image.source, image.prepared].every((artifact) =>
    ["image/jpeg", "image/png"].includes(artifact.contentType)
  ) &&
  [image.width, image.height, image.sourceWidth, image.sourceHeight].every(
    (dimension) =>
      typeof dimension === "number" &&
      Number.isFinite(dimension) &&
      dimension > 0
  ) &&
  Boolean(image.laneIds?.length);

// project native nulls and nested dimensions into the existing browser contract
const projectRun = (
  run: NativeRun,
  generation: string
): OpenaiDiagnosticRun => {
  const images = run.images.map(
    ({ dimensions, source, prepared, cameraId, disposition, error }) => ({
      cameraId,
      disposition,
      error,
      ...(source && { source }),
      ...(prepared && { prepared }),
      ...(dimensions && {
        width: dimensions.width,
        height: dimensions.height,
        sourceWidth: dimensions.sourceWidth,
        sourceHeight: dimensions.sourceHeight,
        rotationDegrees: dimensions.rotationDegrees,
        laneIds: dimensions.laneIds,
        sections: dimensions.sections ?? undefined,
      }),
    })
  );
  const attempts = run.attempts.map(
    ({ request, response, httpStatus, resultsJson, ...attempt }) => ({
      ...attempt,
      request: request ?? undefined,
      response: response ?? undefined,
      httpStatus: httpStatus ?? undefined,
      resultsJson: resultsJson ?? undefined,
    })
  );
  return {
    ...run,
    generation,
    images,
    attempts,
    imageCount: images.filter(hasReviewPair).length,
    attemptCount: attempts.length,
  };
};

// accept only a bounded terminal run with validated artifact identities
const isNativeRun = (
  value: unknown,
  cameras: ReadonlySet<string>
): value is NativeRun =>
  isObject(value) &&
  matches(ID, value.runId) &&
  typeof value.startedAt === "number" &&
  Number.isSafeInteger(value.startedAt) &&
  typeof value.completedAt === "number" &&
  Number.isSafeInteger(value.completedAt) &&
  value.completedAt >= value.startedAt &&
  RUN_STATUSES.has(value.status as OpenaiDiagnosticRunSummary["status"]) &&
  (value.error === null || typeof value.error === "string") &&
  (value.stateJson === null || typeof value.stateJson === "string") &&
  Array.isArray(value.images) &&
  value.images.length <= cameras.size &&
  new Set(value.images.map((image: NativeImage) => image?.cameraId)).size ===
    value.images.length &&
  value.images.every(
    (image: unknown) =>
      isObject(image) &&
      typeof image.cameraId === "string" &&
      cameras.has(image.cameraId) &&
      ["prepared", "submitted", "reused", "skipped", "failed"].includes(
        String(image.disposition)
      ) &&
      (image.error === null || typeof image.error === "string") &&
      (image.source === null ||
        (isArtifact(image.source) && image.source.kind === "source")) &&
      (image.prepared === null ||
        (isArtifact(image.prepared) && image.prepared.kind === "prepared")) &&
      (image.dimensions === null ||
        (isObject(image.dimensions) &&
          Array.isArray(image.dimensions.laneIds) &&
          image.dimensions.laneIds.length <= 256 &&
          new Set(image.dimensions.laneIds).size ===
            image.dimensions.laneIds.length &&
          image.dimensions.laneIds.every(
            (lane: unknown) =>
              typeof lane === "string" && lane.length > 0 && lane.length <= 256
          )))
  ) &&
  Array.isArray(value.attempts) &&
  value.attempts.length <= 64 &&
  value.attempts.every(
    (attempt: unknown) =>
      isObject(attempt) &&
      matches(ID, attempt.attemptId) &&
      (attempt.request === null ||
        (isArtifact(attempt.request) && attempt.request.kind === "request")) &&
      (attempt.response === null ||
        (isArtifact(attempt.response) && attempt.response.kind === "response"))
  );

// select only descriptors already committed by the native owner
const artifacts = (run: OpenaiDiagnosticRun) => [
  ...run.images.flatMap((image) => [image.source, image.prepared]),
  ...run.attempts.flatMap((attempt: OpenaiDiagnosticAttempt) => [
    attempt.request,
    attempt.response,
  ]),
];

// distinguish native slot numbers and budget counts from untyped journal input
const safeInteger = (value: unknown): value is number =>
  typeof value === "number" && Number.isSafeInteger(value);

// a journal selection may use only distinct identities from its frozen scope
const validSelection = (value: unknown, allowed: ReadonlySet<string>) =>
  Array.isArray(value) &&
  value.length <= allowed.size &&
  new Set(value).size === value.length &&
  value.every((id: unknown) => typeof id === "string" && allowed.has(id));

// admit only an expired immutable ledger with counters proved by its reservations
const terminalLedger = (
  journal: Record<string, unknown>,
  start: number,
  end: number,
  cameras: ReadonlySet<string>
): boolean => {
  const {
    status,
    haltReason,
    spentNanoUsd,
    reservedNanoUsd,
    ticks,
    reservations,
  } = journal;
  // halted journals may keep an ambiguous provider charge without reopening the trial
  if (
    !exactKeys(journal, [
      "version",
      "status",
      "startAtMs",
      "endAtMs",
      "updatedAtMs",
      "lastSlotMs",
      "spentNanoUsd",
      "reservedNanoUsd",
      "haltReason",
      "ticks",
      "reservations",
    ]) ||
    journal.version !== 1 ||
    journal.startAtMs !== start ||
    journal.endAtMs !== end ||
    !(
      (status === "completed" &&
        haltReason === null &&
        reservedNanoUsd === 0) ||
      (status === "halted" &&
        typeof haltReason === "string" &&
        TRIAL_HALT_REASONS.has(haltReason))
    ) ||
    !safeInteger(journal.updatedAtMs) ||
    !(journal.lastSlotMs === null || safeInteger(journal.lastSlotMs)) ||
    !safeInteger(spentNanoUsd) ||
    !safeInteger(reservedNanoUsd) ||
    spentNanoUsd < 0 ||
    reservedNanoUsd < 0 ||
    spentNanoUsd + reservedNanoUsd > TRIAL_BUDGET ||
    !Array.isArray(ticks) ||
    ticks.length > 1000 ||
    !Array.isArray(reservations) ||
    reservations.length > 1000
  ) {
    return false;
  }
  const claimedSlots = new Set<number>();
  // every billed reservation must belong to a real claimed slot in this window
  for (const tick of ticks) {
    // duplicate claims would make billing provenance ambiguous
    if (
      !isObject(tick) ||
      !exactKeys(tick, [
        "slotMs",
        "observedAtMs",
        "claimed",
        "completedAtMs",
        "outcome",
        "runId",
        "selectedCameraIds",
        "selectedTerminalIds",
      ]) ||
      !safeInteger(tick.slotMs) ||
      tick.slotMs % TRIAL_SLOT_MS !== 0 ||
      tick.slotMs < start ||
      tick.slotMs >= end ||
      typeof tick.claimed !== "boolean" ||
      (tick.claimed && claimedSlots.has(tick.slotMs)) ||
      !safeInteger(tick.observedAtMs) ||
      !(tick.completedAtMs === null || safeInteger(tick.completedAtMs)) ||
      !(
        tick.outcome === null ||
        (typeof tick.outcome === "string" &&
          TRIAL_TICK_OUTCOMES.has(tick.outcome))
      ) ||
      !(tick.runId === null || matches(ID, tick.runId)) ||
      !validSelection(tick.selectedCameraIds, cameras) ||
      !validSelection(tick.selectedTerminalIds, TRIAL_TERMINALS)
    ) {
      return false;
    }
    // skipped and observed slots cannot authorize paid reservations
    if (tick.claimed) {
      claimedSlots.add(tick.slotMs);
    }
  }
  const ids = new Set<string>();
  let spent = 0;
  let reserved = 0;
  // reconstruct spend and outstanding conservative charges without modifying the journal
  for (const row of reservations) {
    // reject invented IDs, duplicate rows and charges outside the admitted slot
    if (
      !isObject(row) ||
      !exactKeys(row, [
        "reservationId",
        "slotMs",
        "runId",
        "reservedAtMs",
        "amountNanoUsd",
        "status",
        "actualNanoUsd",
        "settledAtMs",
      ]) ||
      !matches(ID, row.reservationId) ||
      ids.has(row.reservationId) ||
      !matches(ID, row.runId) ||
      !safeInteger(row.reservedAtMs) ||
      !safeInteger(row.slotMs) ||
      !claimedSlots.has(row.slotMs) ||
      row.amountNanoUsd !== TRIAL_RESERVATION
    ) {
      return false;
    }
    ids.add(row.reservationId);
    // a settled row must have a bounded known cost and server settlement time
    if (row.status === "settled") {
      // no receipt can spend more than the reservation
      if (
        !safeInteger(row.actualNanoUsd) ||
        row.actualNanoUsd < 0 ||
        row.actualNanoUsd > TRIAL_RESERVATION ||
        !safeInteger(row.settledAtMs)
      ) {
        return false;
      }
      spent += row.actualNanoUsd;
    } else {
      // unsettled and ambiguous rows retain their full charge
      if (
        (row.status !== "reserved" && row.status !== "outcome_unknown") ||
        row.actualNanoUsd !== null ||
        row.settledAtMs !== null
      ) {
        return false;
      }
      reserved += TRIAL_RESERVATION;
    }
  }
  return spent === spentNanoUsd && reserved === reservedNanoUsd;
};

// load expired terminal trial evidence without opening the scheduled or manual store
const readArchive = async (root: string): Promise<Archive> => {
  // reject mutable path aliases and unrelated directories
  if (!path.isAbsolute(root) || (await realpath(root)) !== root) {
    throw unavailable();
  }
  const directoryOwner = await privateDirectory(root);
  const history = path.join(root, "history");
  await privateDirectory(history);
  const [marker, manifestBytes, journalBytes, indexBytes] = await Promise.all([
    privateBytes(path.join(history, "ferry-camera-diagnostic-format"), 64),
    privateBytes(path.join(root, "trial-manifest.json"), 64 * 1024),
    privateBytes(path.join(root, "trial-journal.json"), 2 * 1024 * 1024),
    privateBytes(path.join(history, "index.json"), INDEX_LIMIT),
  ]);
  const manifest = objectJson(manifestBytes);
  const journal = objectJson(journalBytes);
  const end = manifest.endAtMs;
  const start = manifest.startAtMs;
  const storageLimitBytes = manifest.historyLimitBytes;
  // a stale or unfinished trial never becomes a writable archive
  if (
    marker.toString("utf8") !== "ferry-rust-camera-diagnostics-v1\n" ||
    manifest.version !== 1 ||
    !safeInteger(start) ||
    start <= 0 ||
    start % TRIAL_SLOT_MS !== 0 ||
    !safeInteger(end) ||
    end - start !== TRIAL_DURATION_MS ||
    Date.now() < end ||
    manifest.model !== "gpt-6-luna" ||
    manifest.detail !== "auto" ||
    !Array.isArray(manifest.cameraIds) ||
    !manifest.cameraIds.length ||
    manifest.cameraIds.length > 8 ||
    !manifest.cameraIds.every((camera: unknown) => matches(CAMERA, camera)) ||
    typeof storageLimitBytes !== "number" ||
    !Number.isSafeInteger(storageLimitBytes) ||
    storageLimitBytes <= 0 ||
    storageLimitBytes > 512 * 1024 * 1024
  ) {
    throw unavailable();
  }
  const cameras = new Set<string>(manifest.cameraIds);
  const index = objectJson(indexBytes);
  const { generation, runs: rawRuns } = index;
  // restrict the archive to its immutable 24-hour native history generation
  if (
    index.version !== 1 ||
    !matches(ID, generation) ||
    !Array.isArray(rawRuns) ||
    rawRuns.length > 288 ||
    cameras.size !== manifest.cameraIds.length ||
    !terminalLedger(journal, start, end, cameras) ||
    !rawRuns.every(
      (value: unknown) =>
        isNativeRun(value, cameras) &&
        value.startedAt >= start &&
        value.startedAt < end
    )
  ) {
    throw unavailable();
  }
  const runs = rawRuns
    .map((run: NativeRun) => projectRun(run, generation))
    .sort(
      (a, b) => b.startedAt - a.startedAt || b.runId.localeCompare(a.runId)
    );
  const byId = new Map(runs.map((run) => [run.runId, run]));
  const reviewPairs = new Map<string, OpenaiTrialReviewIdentity>();
  let storageBytes = indexBytes.length;
  // account for retained metadata and all committed evidence without duplicating it
  for (const run of runs) {
    storageBytes += artifacts(run).reduce(
      (total, artifact) => total + (artifact?.size ?? 0),
      0
    );
    // exclude interrupted sessions from the admissible saved-label key space
    if (!REVIEW_RUN_STATUSES.has(run.status)) {
      continue;
    }
    // assign one slot per exact pair using the newest run as its representative
    for (const image of run.images
      .filter(hasReviewPair)
      .sort((a, b) => a.cameraId.localeCompare(b.cameraId))) {
      const pair = {
        generation,
        runId: run.runId,
        cameraId: image.cameraId,
        sourceSha256: image.source.sha256,
        preparedSha256: image.prepared.sha256,
      };
      const key = reviewKey(pair);
      // older aliases must not add more random-selection tickets
      if (!reviewPairs.has(key)) {
        reviewPairs.set(key, pair);
      }
    }
  }
  // excess review metadata never hides otherwise valid immutable run evidence
  if (byId.size !== runs.length || storageBytes > storageLimitBytes) {
    throw unavailable();
  }
  return {
    generation,
    history,
    directoryOwner,
    model: manifest.model,
    detail: manifest.detail,
    storageLimitBytes,
    storageBytes,
    runs,
    byId,
    frozenCameras: await readFrozenCameras(root, manifest),
    reviewPairs,
    reviewDirectory: path.join(root, "human-reviews"),
  };
};

// reject overfull legacy archives for reviews without truncating the random pool
const requireReviewCapacity = (archive: Archive) => {
  // reserve the full bounded sidecar namespace before accepting independent writes
  if (
    archive.reviewPairs.size > MAX_REVIEWS ||
    archive.storageBytes + MAX_REVIEWS * REVIEW_LIMIT >
      archive.storageLimitBytes
  ) {
    throw unavailable();
  }
};

// require a complete single observation and reorder labels to the frozen geometry
const normalizeReview = (archive: Archive, value: unknown) => {
  // reject browser predictions, timestamps, and unknown identity fields
  if (
    !isObject(value) ||
    !exactKeys(value, [
      "generation",
      "runId",
      "cameraId",
      "sourceSha256",
      "preparedSha256",
      "labels",
    ]) ||
    !matches(ID, value.generation) ||
    !matches(ID, value.runId) ||
    !matches(CAMERA, value.cameraId) ||
    !matches(HASH, value.sourceSha256) ||
    !matches(HASH, value.preparedSha256) ||
    !Array.isArray(value.labels) ||
    value.labels.length > 256 ||
    Buffer.byteLength(JSON.stringify(value)) > REQUEST_LIMIT
  ) {
    throw invalid();
  }
  // stale labels can never bind to another storage generation
  if (archive.generation !== value.generation) {
    throw noLongerCurrent();
  }
  const run = archive.byId.get(value.runId);
  const image = run?.images.find((item) => item.cameraId === value.cameraId);
  // bind both provenance hashes to one retained camera and exact lane geometry
  if (
    !run ||
    !REVIEW_RUN_STATUSES.has(run.status) ||
    !image ||
    !hasReviewPair(image) ||
    image.source.sha256 !== value.sourceSha256 ||
    image.prepared.sha256 !== value.preparedSha256 ||
    image.laneIds.length !== value.labels.length
  ) {
    throw invalid();
  }
  const labels = new Map<string, OpenaiTrialHumanOccupancy>();
  // accept one independently chosen occupancy category per frozen lane
  for (const label of value.labels) {
    // duplicates, invented lanes, and model fields are not review evidence
    if (
      !isObject(label) ||
      !exactKeys(label, ["laneId", "humanOccupancy"]) ||
      typeof label.laneId !== "string" ||
      !image.laneIds.includes(label.laneId) ||
      labels.has(label.laneId) ||
      !OCCUPANCIES.has(label.humanOccupancy as OpenaiTrialHumanOccupancy)
    ) {
      throw invalid();
    }
    labels.set(label.laneId, label.humanOccupancy as OpenaiTrialHumanOccupancy);
  }
  const canonical: OpenaiTrialReviewRequest = {
    generation: value.generation,
    runId: run.runId,
    cameraId: image.cameraId,
    sourceSha256: image.source.sha256,
    preparedSha256: image.prepared.sha256,
    labels: image.laneIds.map((laneId): OpenaiTrialReviewLabel => ({
      laneId,
      humanOccupancy: labels.get(laneId)!,
    })),
  };
  return {
    canonical,
    image,
    runStartedAt: run.startedAt,
    key: reviewKey(canonical),
  };
};

// verify one exact artifact before releasing it or using it as review provenance
const readEvidence = async (
  archive: Archive,
  runId: string,
  artifact: OpenaiDiagnosticArtifact
) => {
  const directory = path.join(archive.history, runId);
  await privateDirectory(directory);
  const bytes = await privateBytes(
    path.join(directory, artifact.artifactId),
    artifact.size
  );
  // immutable metadata alone is insufficient if the actual bytes were replaced
  if (
    bytes.length !== artifact.size ||
    createHash("sha256").update(bytes).digest("hex") !== artifact.sha256
  ) {
    throw unavailable();
  }
  return bytes;
};

// check every saved sidecar against its filename and the frozen evidence index
const readReview = async (
  archive: Archive,
  key: string
): Promise<OpenaiTrialReviewFrame> => {
  const { runStartedAt, reviewedAt, ...review } = objectJson(
    await privateBytes(
      path.join(archive.reviewDirectory, `${key}.json`),
      REVIEW_LIMIT
    )
  );
  const record = normalizeReview(archive, review);
  // more than one run may retain an identical pair but the committed timestamp never changes
  if (
    key !== record.key ||
    runStartedAt !== record.runStartedAt ||
    typeof reviewedAt !== "string" ||
    !/^\d{4}-\d\d-\d\dT\d\d:\d\d:\d\d(?:\.\d{3})?Z$/u.test(reviewedAt) ||
    !Number.isFinite(Date.parse(reviewedAt))
  ) {
    throw unavailable();
  }
  return { ...record.canonical, runStartedAt: record.runStartedAt, reviewedAt };
};

// encode a cursor from committed values rather than interpreting browser-supplied paths
const historyCursor = (run: OpenaiDiagnosticRun) =>
  Buffer.from(
    JSON.stringify({
      generation: run.generation,
      runId: run.runId,
      startedAt: run.startedAt,
    })
  ).toString("base64url");

// exclude raw evidence from the paginated overview
const summary = (run: OpenaiDiagnosticRun): OpenaiDiagnosticRunSummary => ({
  runId: run.runId,
  generation: run.generation,
  startedAt: run.startedAt,
  completedAt: run.completedAt,
  status: run.status,
  imageCount: REVIEW_RUN_STATUSES.has(run.status) ? run.imageCount : 0,
  attemptCount: run.attemptCount,
  error: run.error,
});

// share a read-only view of an expired trial and publish private immutable human reviews
export class OpenaiCameraTrialArchive {
  private archive?: Promise<Archive>;
  private readonly display: OpenaiCameraTrialPreparedDisplay;

  // the archive processor is local configuration rather than browser input
  constructor(
    private readonly root: string,
    preprocessorEndpoint?: string
  ) {
    this.display = new OpenaiCameraTrialPreparedDisplay(preprocessorEndpoint);
  }

  // cache only successful immutable archive loads and coalesce concurrent startup
  private snapshot() {
    this.archive ??= readArchive(this.root).catch(() => {
      this.archive = undefined;
      throw unavailable();
    });
    return this.archive;
  }

  // page complete native history so the browser can move past idle slots
  async status(cursor?: string, limit = 20): Promise<OpenaiDiagnosticStatus> {
    const archive = await this.snapshot();
    const offset =
      cursor === undefined
        ? 0
        : archive.runs.findIndex((run) => historyCursor(run) === cursor) + 1;
    // reject stale cursors rather than looping through the newest page
    if (cursor !== undefined && !offset) {
      throw new DiagnosticStoreError(
        400,
        "Diagnostic history cursor is invalid"
      );
    }
    const page = archive.runs.slice(offset, offset + limit);
    return {
      configured: false,
      automaticEnabled: false,
      model: archive.model,
      detail: archive.detail,
      missingConfiguration: [],
      storageAvailable: true,
      storageBytes: archive.storageBytes,
      storageLimitBytes: archive.storageLimitBytes,
      activeRunId: null,
      generation: archive.generation,
      runs: page.map(summary),
      nextCursor:
        offset + page.length < archive.runs.length
          ? historyCursor(page[page.length - 1])
          : null,
      error: null,
    };
  }

  // refuse missing opaque run IDs without opening a caller-defined path
  async getRun(runId: string): Promise<OpenaiDiagnosticRun> {
    const archive = await this.snapshot();
    const { byId, frozenCameras } = archive;
    const run = byId.get(runId);
    // only manifest-committed run identities may be viewed
    if (!run) {
      throw new DiagnosticStoreError(404, "Diagnostic run was not found");
    }
    // only the retained-run view can replay a display from verified frozen geometry
    if (!frozenCameras) {
      return run;
    }
    const signal = AbortSignal.timeout(15_000);
    const images = await Promise.all(
      run.images.map(async (image) => {
        const camera = frozenCameras[image.cameraId];
        const original = withSourcePolygons(image, camera);
        // preserve independent access to the original even when a replay is invalid
        if (!hasReviewPair(image)) {
          return original;
        }
        const { source } = image;
        const preparedDisplay = await this.display.get(
          image,
          camera,
          () => readEvidence(archive, runId, source),
          signal
        );
        return preparedDisplay ? { ...original, preparedDisplay } : original;
      })
    );
    return { ...run, images };
  }

  // expose exact hash-verified retained evidence through the existing private route
  async readArtifact(runId: string, artifactId: string) {
    const archive = await this.snapshot();
    const run = archive.byId.get(runId);
    // artifact requests do not project overlay metadata or open unknown paths
    if (!run) {
      throw new DiagnosticStoreError(404, "Diagnostic run was not found");
    }
    const artifact = artifacts(run).find(
      (item) => item?.artifactId === artifactId
    );
    // nonmanifest artifact identities cannot reach the filesystem
    if (!artifact) {
      throw new DiagnosticStoreError(404, "Diagnostic artifact was not found");
    }
    return {
      artifact,
      bytes: await readEvidence(archive, runId, artifact).catch(() => {
        throw unavailable();
      }),
    };
  }

  // list only committed review sidecars and ignore crash remnants
  async trialReviews(): Promise<OpenaiTrialReviews> {
    const archive = await this.snapshot();
    requireReviewCapacity(archive);
    const frames: OpenaiTrialReviewFrame[] = [];
    const unreviewed = new Map(archive.reviewPairs);
    try {
      await privateDirectory(archive.reviewDirectory);
    } catch (error) {
      // an unreviewed trial initially has no sidecar directory
      if (errorCode(error) === "ENOENT") {
        return {
          generation: archive.generation,
          frames,
          unreviewedFrames: [...unreviewed.values()],
        };
      }
      throw unavailable();
    }
    try {
      const directory = await opendir(archive.reviewDirectory);
      let entries = 0;
      // bound iteration even if the private directory contains unexpected files
      for await (const entry of directory) {
        // prevent an unbounded read on unexpected local directory contents
        if (++entries > MAX_REVIEWS * 2 || !entry.isFile()) {
          throw unavailable();
        }
        // only the final digest name is a committed frame
        if (PENDING_FILE.test(entry.name)) {
          continue;
        }
        const key = entry.name.slice(0, -5);
        // refuse files outside the immutable archive's admissible key space
        if (!REVIEW_FILE.test(entry.name) || !unreviewed.has(key)) {
          throw unavailable();
        }
        frames.push(await readReview(archive, key));
        unreviewed.delete(key);
      }
      // loading a concurrently published answer must not reveal it before durability
      if (frames.length) {
        await syncDirectory(archive.reviewDirectory);
      }
    } catch {
      throw unavailable();
    }
    frames.sort(
      (a, b) =>
        a.runStartedAt - b.runStartedAt || a.cameraId.localeCompare(b.cameraId)
    );
    return {
      generation: archive.generation,
      frames,
      unreviewedFrames: [...unreviewed.values()],
    };
  }

  // preserve the first complete human answer even across concurrent browser sessions
  async saveTrialReview(value: unknown): Promise<OpenaiTrialReviewFrame> {
    const archive = await this.snapshot();
    requireReviewCapacity(archive);
    const { canonical, image, key, runStartedAt } = normalizeReview(
      archive,
      value
    );
    try {
      await Promise.all([
        readEvidence(archive, canonical.runId, image.source),
        readEvidence(archive, canonical.runId, image.prepared),
      ]);
    } catch {
      throw unavailable();
    }
    const saved = {
      ...canonical,
      runStartedAt,
      reviewedAt: new Date().toISOString(),
    };
    const bytes = Buffer.from(JSON.stringify(saved));
    // keep each durable write within its fixed storage budget
    if (bytes.length > REVIEW_LIMIT) {
      throw invalid();
    }
    const { reviewDirectory, directoryOwner } = archive;
    const pending = path.join(
      reviewDirectory,
      `.pending-${randomUUID().replace(/-/gu, "")}`
    );
    try {
      try {
        await mkdir(reviewDirectory, { mode: 0o700 });
        // preserve host review access when the development container runs as root
        if (process.getuid?.() === 0) {
          await chown(reviewDirectory, directoryOwner.uid, directoryOwner.gid);
        }
        await syncDirectory(path.dirname(reviewDirectory));
      } catch (error) {
        // another browser or runtime may already have created the review directory
        if (errorCode(error) !== "EEXIST") {
          throw error;
        }
      }
      await privateDirectory(reviewDirectory);
      const handle = await open(pending, "wx", 0o600);
      try {
        // the retained trial owner can read results outside the development container
        if (process.getuid?.() === 0) {
          await handle.chown(directoryOwner.uid, directoryOwner.gid);
        }
        await handle.writeFile(bytes);
        await handle.sync();
      } finally {
        await handle.close();
      }
      let committed = saved;
      try {
        await link(pending, path.join(reviewDirectory, `${key}.json`));
      } catch (error) {
        // create-only publication never overwrites a concurrent answer
        if (errorCode(error) !== "EEXIST") {
          throw error;
        }
        const previous = await readReview(archive, key);
        // retry the same human answer without changing its timestamp or provenance
        if (
          JSON.stringify(previous.labels) !== JSON.stringify(canonical.labels)
        ) {
          throw conflict();
        }
        committed = previous;
      }
      await syncDirectory(reviewDirectory);
      return committed;
    } catch (error) {
      // filesystem causes stay private and only saved-label conflicts reach the browser
      if (error instanceof DiagnosticStoreError && error.status === 409) {
        throw error;
      }
      throw unavailable();
    } finally {
      // a failed save cannot leave a live process's temporary bytes behind
      await unlink(pending).catch(() => undefined);
    }
  }
}
