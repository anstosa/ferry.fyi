import { createHash, randomUUID } from "node:crypto";
import { constants } from "node:fs";
import {
  chmod,
  lstat,
  mkdir,
  open,
  readdir,
  realpath,
  rename,
  rm,
  unlink,
} from "node:fs/promises";
import { hostname } from "node:os";
import { basename, dirname, join, resolve, sep } from "node:path";

import type {
  OpenaiCameraPreparedSection,
  OpenaiDiagnosticArtifact,
  OpenaiDiagnosticAttempt,
  OpenaiDiagnosticImage,
  OpenaiDiagnosticRun,
  OpenaiDiagnosticRunSummary,
} from "shared/contracts/openaiCameraDiagnostics";

import type { OpenaiCameraPipelineState } from "./openaiCameraTypes";

const OWNER_SCHEMA = 1;
const STORE_SCHEMA = 1;
const DEFAULT_RUN_LIMIT_BYTES = 512 * 1024 * 1024;
const DEFAULT_STORE_LIMIT_BYTES = 2 * 1024 * 1024 * 1024;
const RESPONSE_RESERVATION_BYTES = 4 * 1024 * 1024;
const FINALIZATION_RESERVATION_BYTES = 256 * 1024;
const IDENTIFIER_PATTERN = /^[0-9a-f-]{16,64}$/i;

type RunStatus = OpenaiDiagnosticRunSummary["status"];
type AttemptPhase =
  | "preparing"
  | "request_reserved"
  | "dispatching"
  | "response_recorded"
  | "finalized";

interface OwnerRecord {
  schema: 1;
  ownerId: string;
  pid: number;
  hostname: string;
  startedAt: number;
}

interface GateRecord {
  schema: 1;
  gateId: string;
  pid: number;
  hostname: string;
  startedAt: number;
}

interface ResetIntent {
  intentId: string;
  oldGeneration: string;
  newGeneration: string;
  phase: "committed";
}

interface ControlDocument {
  schema: 1;
  activeGeneration: string;
  pendingReset: ResetIntent | null;
}

interface SnapshotPointer {
  snapshotId: string;
  size: number;
  sha256: string;
}

interface RunIndexEntry extends SnapshotPointer {
  runId: string;
  startedAt: number;
  committedBytes: number;
  responseReservedBytes: number;
  finalizationReservedBytes: number;
}

interface IndexDocument {
  schema: 1;
  generation: string;
  state: SnapshotPointer;
  runs: RunIndexEntry[];
  activeRunId: string | null;
  storageBytes: number;
  reservedBytes: number;
}

interface InternalAttempt extends OpenaiDiagnosticAttempt {
  phase: AttemptPhase;
}

interface RunManifest {
  schema: 1;
  ownerId: string;
  generation: string;
  sequence: number;
  runId: string;
  startedAt: number;
  completedAt: number | null;
  status: RunStatus;
  error: string | null;
  images: OpenaiDiagnosticImage[];
  attempts: InternalAttempt[];
  stateJson: string | null;
}

interface PendingArtifact {
  artifact: OpenaiDiagnosticArtifact;
  bytes: Buffer;
}

export interface OpenaiCameraDiagnosticRunHandle {
  runId: string;
  generation: string;
  state: OpenaiCameraPipelineState;
}

export interface OpenaiCameraDiagnosticStoreStatus {
  storageBytes: number;
  storageLimitBytes: number;
  activeRunId: string | null;
  generation: string;
}

export interface OpenaiCameraDiagnosticRunPage {
  runs: OpenaiDiagnosticRunSummary[];
  nextCursor: string | null;
}

export interface OpenaiCameraDiagnosticStoreSnapshot
  extends OpenaiCameraDiagnosticStoreStatus, OpenaiCameraDiagnosticRunPage {}

export interface OpenaiCameraDiagnosticImageInput {
  cameraId: string;
  source?: { bytes: Buffer; contentType: string };
  prepared?: {
    bytes: Buffer;
    width: number;
    height: number;
    sourceWidth: number;
    sourceHeight: number;
    rotationDegrees: number;
    laneIds: string[];
    sections?: OpenaiCameraPreparedSection[];
  };
  error?: string;
}

export interface OpenaiCameraDiagnosticRunResult {
  state?: OpenaiCameraPipelineState;
  error?: string;
  cancelled?: boolean;
}

export class DiagnosticStoreError extends Error {
  // retain the intended bounded http status
  constructor(
    readonly status: number,
    message: string
  ) {
    super(message);
    this.name = "DiagnosticStoreError";
  }
}

// create one detached diagnostic scheduler baseline
const emptyState = (): OpenaiCameraPipelineState => ({
  version: 1,
  lastStartedSlot: null,
  lastCompletedAt: null,
  cameras: {},
  terminals: {},
});

// hash exact persisted bytes
const digest = (bytes: Buffer): string =>
  createHash("sha256").update(bytes).digest("hex");

// serialize bounded inert json bytes
const jsonBytes = (value: unknown): Buffer =>
  Buffer.from(`${JSON.stringify(value)}\n`, "utf8");

// detach caller-owned json values
const cloneJson = <T>(value: T): T => JSON.parse(JSON.stringify(value)) as T;

// recognize plain json objects
const isRecord = (value: unknown): value is Record<string, unknown> =>
  value !== null && typeof value === "object" && !Array.isArray(value);

// require opaque store-generated identifiers
const assertIdentifier = (value: string, label: string): void => {
  // reject path syntax and arbitrary caller values
  if (!IDENTIFIER_PATTERN.test(value)) {
    throw new DiagnosticStoreError(404, `${label} was not found`);
  }
};

// expose only bounded failure text
const boundedError = (value: string | undefined): string | null => {
  // preserve a short inert diagnostic message
  if (value) {
    return value.slice(0, 4_096);
  }
  return null;
};

// remove recovery-only attempt phase metadata
const publicAttempt = (attempt: InternalAttempt): OpenaiDiagnosticAttempt => {
  const detached: Partial<InternalAttempt> = cloneJson(attempt);
  delete detached.phase;
  return detached as OpenaiDiagnosticAttempt;
};

// choose an initial camera evidence disposition
const initialDisposition = (
  input: OpenaiCameraDiagnosticImageInput
): OpenaiDiagnosticImage["disposition"] => {
  // surface acquisition or preprocessing failures
  if (input.error) {
    return "failed";
  }
  // distinguish prepared evidence from skipped work
  if (input.prepared) {
    return "prepared";
  }
  return "skipped";
};

// map an internal manifest to its public dto
const publicRun = (manifest: RunManifest): OpenaiDiagnosticRun => ({
  runId: manifest.runId,
  generation: manifest.generation,
  startedAt: manifest.startedAt,
  completedAt: manifest.completedAt,
  status: manifest.status,
  imageCount: manifest.images.length,
  attemptCount: manifest.attempts.length,
  error: manifest.error,
  images: cloneJson(manifest.images),
  attempts: manifest.attempts.map(publicAttempt),
  stateJson: manifest.stateJson,
});

// summarize one manifest without artifact bytes
const summarizeRun = (manifest: RunManifest): OpenaiDiagnosticRunSummary => {
  const run = publicRun(manifest);
  return {
    runId: run.runId,
    generation: run.generation,
    startedAt: run.startedAt,
    completedAt: run.completedAt,
    status: run.status,
    imageCount: run.imageCount,
    attemptCount: run.attemptCount,
    error: run.error,
  };
};

// retain one bounded local writer and immutable evidence history
export class OpenaiCameraDiagnosticStore {
  private readonly root: string;
  private readonly maxRunBytes: number;
  private readonly maxBytes: number;
  private readonly getNow: () => number;
  private mutationTail: Promise<void> = Promise.resolve();
  private owner: OwnerRecord | null = null;
  private initialized = false;
  private closed = false;

  // bind storage limits without touching the filesystem
  constructor({
    root,
    maxRunBytes = DEFAULT_RUN_LIMIT_BYTES,
    maxBytes = DEFAULT_STORE_LIMIT_BYTES,
    getNow = Date.now,
  }: {
    root: string;
    maxRunBytes?: number;
    maxBytes?: number;
    getNow?: () => number;
  }) {
    this.root = resolve(root);
    this.maxRunBytes = maxRunBytes;
    this.maxBytes = maxBytes;
    this.getNow = getNow;
    // reject unusable accounting limits
    if (
      !Number.isSafeInteger(maxRunBytes) ||
      maxRunBytes <= 0 ||
      !Number.isSafeInteger(maxBytes) ||
      maxBytes <= 0 ||
      maxRunBytes > maxBytes
    ) {
      throw new DiagnosticStoreError(503, "Diagnostic storage is unavailable");
    }
  }

  // acquire the local root and recover committed state
  initialize(): Promise<void> {
    return this.withMutation(async () => {
      // make initialization idempotent for one instance
      if (this.initialized) {
        return;
      }
      // reject reopening a closed instance
      if (this.closed) {
        throw new DiagnosticStoreError(503, "Diagnostic storage is closed");
      }
      try {
        await this.prepareRoot();
        await this.acquireOwnership();
        await this.ensureStoreDocuments();
        await this.resumePendingReset();
        await this.quarantineOrphans();
        await this.recoverActiveRun();
        this.initialized = true;
      } catch (error) {
        // keep ambiguous ownership durable for operator recovery
        throw this.storageFailure(error);
      }
    });
  }

  // report bounded committed storage state
  status(): Promise<OpenaiCameraDiagnosticStoreStatus> {
    return this.withMutation(async () => {
      await this.assertReady();
      const { control, index } = await this.readCurrent();
      return {
        storageBytes: index.storageBytes,
        storageLimitBytes: this.maxBytes,
        activeRunId: index.activeRunId,
        generation: control.activeGeneration,
      };
    });
  }

  // read status and history from one committed index
  snapshot(
    cursor?: string,
    limit = 20
  ): Promise<OpenaiCameraDiagnosticStoreSnapshot> {
    return this.withMutation(async () => {
      await this.assertReady();
      const { control, index } = await this.readCurrent();
      const page = await this.runPage(control, index, cursor, limit);
      return {
        storageBytes: index.storageBytes,
        storageLimitBytes: this.maxBytes,
        activeRunId: index.activeRunId,
        generation: control.activeGeneration,
        ...page,
      };
    });
  }

  // list one stable newest-first page
  listRuns(
    cursor?: string,
    limit = 20
  ): Promise<OpenaiCameraDiagnosticRunPage> {
    return this.withMutation(async () => {
      await this.assertReady();
      const { control, index } = await this.readCurrent();
      return this.runPage(control, index, cursor, limit);
    });
  }

  // return one committed run manifest
  getRun(runId: string): Promise<OpenaiDiagnosticRun> {
    return this.withMutation(async () => {
      await this.assertReady();
      assertIdentifier(runId, "Diagnostic run");
      const { index } = await this.readCurrent();
      const entry = index.runs.find((candidate) => candidate.runId === runId);
      // prevent directory lookup outside the committed index
      if (!entry) {
        throw new DiagnosticStoreError(404, "Diagnostic run was not found");
      }
      return publicRun(await this.readManifest(index, entry));
    });
  }

  // return one exact manifest-listed artifact
  readArtifact(
    runId: string,
    artifactId: string
  ): Promise<{ bytes: Buffer; artifact: OpenaiDiagnosticArtifact }> {
    return this.withMutation(async () => {
      await this.assertReady();
      assertIdentifier(runId, "Diagnostic run");
      assertIdentifier(artifactId, "Diagnostic artifact");
      const { index } = await this.readCurrent();
      const entry = index.runs.find((candidate) => candidate.runId === runId);
      // hide unindexed run directories
      if (!entry) {
        throw new DiagnosticStoreError(
          404,
          "Diagnostic artifact was not found"
        );
      }
      const manifest = await this.readManifest(index, entry);
      const artifacts = this.manifestArtifacts(manifest);
      const artifact = artifacts.find(
        (candidate) => candidate.artifactId === artifactId
      );
      // allow only the current manifest's opaque artifacts
      if (!artifact) {
        throw new DiagnosticStoreError(
          404,
          "Diagnostic artifact was not found"
        );
      }
      const file = this.artifactFile(manifest.generation, runId, artifactId);
      const bytes = await this.readCommittedFile(
        file,
        artifact.size,
        artifact.sha256
      );
      return { bytes, artifact: cloneJson(artifact) };
    });
  }

  // durably claim one isolated diagnostic run
  beginRun(): Promise<OpenaiCameraDiagnosticRunHandle> {
    return this.withMutation(async () => {
      await this.assertReady();
      const { control, index } = await this.readCurrent();
      // serialize one paid diagnostic at a time
      if (index.activeRunId) {
        throw new DiagnosticStoreError(
          409,
          "A diagnostic run is already active"
        );
      }
      const runId = randomUUID();
      const startedAt = this.getNow();
      const manifest: RunManifest = {
        schema: STORE_SCHEMA,
        ownerId: this.owner!.ownerId,
        generation: control.activeGeneration,
        sequence: 0,
        runId,
        startedAt,
        completedAt: null,
        status: "running",
        error: null,
        images: [],
        attempts: [],
        stateJson: null,
      };
      const state = await this.readState(index, control.activeGeneration);
      await this.assertOwnerRecord();
      await this.ensurePrivateDirectory(
        this.runDirectory(control.activeGeneration, runId)
      );
      await this.ensurePrivateDirectory(
        this.manifestDirectory(control.activeGeneration, runId)
      );
      await this.ensurePrivateDirectory(
        this.artifactDirectory(control.activeGeneration, runId)
      );
      const snapshotId = randomUUID();
      const bytes = jsonBytes(manifest);
      // reserve terminal metadata before any fallible run work
      this.assertCapacity(
        index,
        null,
        bytes.length,
        FINALIZATION_RESERVATION_BYTES
      );
      await this.writeImmutable(
        this.manifestFile(control.activeGeneration, runId, snapshotId),
        bytes
      );
      const pointer: RunIndexEntry = {
        runId,
        startedAt,
        snapshotId,
        size: bytes.length,
        sha256: digest(bytes),
        committedBytes: bytes.length,
        responseReservedBytes: 0,
        finalizationReservedBytes: FINALIZATION_RESERVATION_BYTES,
      };
      const next: IndexDocument = {
        ...index,
        activeRunId: runId,
        runs: [...index.runs, pointer],
        storageBytes: index.storageBytes + bytes.length,
        reservedBytes: index.reservedBytes + FINALIZATION_RESERVATION_BYTES,
      };
      await this.commitIndex(next);
      await this.verifyRunEntry(next, pointer);
      this.cachedCurrentHandle = {
        generation: control.activeGeneration,
        runId,
      };
      return {
        runId,
        generation: control.activeGeneration,
        state: cloneJson(state),
      };
    });
  }

  // persist reusable state and derived image dispositions
  saveState(
    handle: OpenaiCameraDiagnosticRunHandle,
    state: OpenaiCameraPipelineState
  ): Promise<void> {
    return this.withMutation(async () => {
      const { index, entry, manifest } = await this.currentRun(handle);
      const detached = cloneJson(state);
      const stateBytes = jsonBytes(detached);
      const stateSnapshotId = randomUUID();
      const nextManifest = cloneJson(manifest);
      nextManifest.sequence += 1;
      nextManifest.stateJson = stateBytes.toString("utf8").trimEnd();
      this.applyStateDispositions(nextManifest, detached);
      const manifestSnapshotId = randomUUID();
      const manifestBytes = jsonBytes(nextManifest);
      const addedBytes = stateBytes.length + manifestBytes.length;
      this.assertCapacity(index, entry, addedBytes, 0);
      await this.writeImmutable(
        this.stateFile(handle.generation, stateSnapshotId),
        stateBytes
      );
      await this.writeImmutable(
        this.manifestFile(handle.generation, handle.runId, manifestSnapshotId),
        manifestBytes
      );
      const nextEntry: RunIndexEntry = {
        ...entry,
        snapshotId: manifestSnapshotId,
        size: manifestBytes.length,
        sha256: digest(manifestBytes),
        committedBytes: entry.committedBytes + addedBytes,
      };
      const next = this.replaceRun(index, nextEntry);
      next.state = {
        snapshotId: stateSnapshotId,
        size: stateBytes.length,
        sha256: digest(stateBytes),
      };
      next.storageBytes += addedBytes;
      await this.commitIndex(next);
      await this.verifyRunEntry(next, nextEntry);
      await this.readCommittedFile(
        this.stateFile(handle.generation, stateSnapshotId),
        stateBytes.length,
        digest(stateBytes)
      );
    });
  }

  // persist exact source and preprocessed image bytes
  recordImage(
    handle: OpenaiCameraDiagnosticRunHandle,
    input: OpenaiCameraDiagnosticImageInput
  ): Promise<void> {
    return this.withMutation(async () => {
      const { index, entry, manifest } = await this.currentRun(handle);
      // require a stable engine identity
      if (!input.cameraId || input.cameraId.length > 200) {
        throw new DiagnosticStoreError(
          422,
          "Diagnostic camera identity is invalid"
        );
      }
      const pending: PendingArtifact[] = [];
      const image: OpenaiDiagnosticImage = {
        cameraId: input.cameraId,
        disposition: initialDisposition(input),
        error: boundedError(input.error),
      };
      // retain the exact acquired source
      if (input.source) {
        // accept only browser-safe acquired raster types
        if (
          input.source.contentType !== "image/jpeg" &&
          input.source.contentType !== "image/png"
        ) {
          throw new DiagnosticStoreError(
            422,
            "Diagnostic source image type is invalid"
          );
        }
        const source = this.pendingArtifact(
          "source",
          input.source.contentType,
          input.source.bytes
        );
        pending.push(source);
        image.source = source.artifact;
      }
      // retain the exact native-scale prepared image
      if (input.prepared) {
        const prepared = this.pendingArtifact(
          "prepared",
          "image/png",
          input.prepared.bytes
        );
        pending.push(prepared);
        image.prepared = prepared.artifact;
        image.width = input.prepared.width;
        image.height = input.prepared.height;
        image.sourceWidth = input.prepared.sourceWidth;
        image.sourceHeight = input.prepared.sourceHeight;
        image.rotationDegrees = input.prepared.rotationDegrees;
        image.laneIds = [...input.prepared.laneIds];
        // detach optional packed-region geometry from caller-owned arrays
        if (input.prepared.sections) {
          image.sections = cloneJson(input.prepared.sections);
        }
      }
      const nextManifest = cloneJson(manifest);
      nextManifest.sequence += 1;
      const existing = nextManifest.images.findIndex(
        ({ cameraId }) => cameraId === input.cameraId
      );
      // replace only the same logical camera evidence
      if (existing >= 0) {
        nextManifest.images[existing] = image;
      } else {
        nextManifest.images.push(image);
      }
      await this.commitManifest(index, entry, nextManifest, pending);
    });
  }

  // start one ordered initial or follow-up attempt
  createAttempt(
    handle: OpenaiCameraDiagnosticRunHandle,
    cameraIds: string[]
  ): Promise<string> {
    return this.withMutation(async () => {
      const { index, entry, manifest } = await this.currentRun(handle);
      // reject empty or duplicate request membership
      if (
        cameraIds.length === 0 ||
        new Set(cameraIds).size !== cameraIds.length ||
        cameraIds.some((cameraId) => !cameraId || cameraId.length > 200)
      ) {
        throw new DiagnosticStoreError(
          422,
          "Diagnostic attempt cameras are invalid"
        );
      }
      const attemptId = randomUUID();
      const next = cloneJson(manifest);
      next.sequence += 1;
      next.attempts.push({
        attemptId,
        kind: next.attempts.length === 0 ? "initial" : "follow-up",
        cameraIds: [...cameraIds],
        status: "preparing",
        error: null,
        phase: "preparing",
      });
      // expose which prepared frames belong to provider work
      for (const image of next.images) {
        if (
          cameraIds.includes(image.cameraId) &&
          image.disposition === "prepared"
        ) {
          image.disposition = "submitted";
        }
      }
      await this.commitManifest(index, entry, next);
      return attemptId;
    });
  }

  // reserve bounded response space and publish dispatch intent
  beforeRequest(
    handle: OpenaiCameraDiagnosticRunHandle,
    attemptId: string,
    body: Buffer
  ): Promise<void> {
    return this.withMutation(async () => {
      const current = await this.currentRun(handle);
      let { index, entry, manifest } = current;
      const attempt = this.findAttempt(manifest, attemptId);
      // permit exactly one dispatch transition
      if (attempt.phase !== "preparing") {
        throw new DiagnosticStoreError(
          409,
          "Diagnostic attempt is not preparing"
        );
      }
      const request = this.pendingArtifact(
        "request",
        "application/json; charset=utf-8",
        body
      );
      const reservedFinalization =
        entry.finalizationReservedBytes > 0
          ? 0
          : FINALIZATION_RESERVATION_BYTES;
      const reserved = cloneJson(manifest);
      reserved.sequence += 1;
      const reservedAttempt = this.findAttempt(reserved, attemptId);
      reservedAttempt.request = request.artifact;
      reservedAttempt.phase = "request_reserved";
      await this.commitManifest(
        index,
        entry,
        reserved,
        [request],
        RESPONSE_RESERVATION_BYTES,
        reservedFinalization
      );

      ({ index, entry, manifest } = await this.currentRun(handle));
      const dispatching = cloneJson(manifest);
      dispatching.sequence += 1;
      const dispatchAttempt = this.findAttempt(dispatching, attemptId);
      dispatchAttempt.phase = "dispatching";
      dispatchAttempt.status = "dispatching";
      await this.commitManifest(index, entry, dispatching, [], 0, 0, true);

      const committed = await this.currentRun(handle);
      const committedAttempt = this.findAttempt(committed.manifest, attemptId);
      // prove exact persisted bytes and phase before fetch
      if (
        committedAttempt.phase !== "dispatching" ||
        !committedAttempt.request
      ) {
        throw new DiagnosticStoreError(
          503,
          "Diagnostic dispatch could not be committed"
        );
      }
      await this.readCommittedFile(
        this.artifactFile(
          handle.generation,
          handle.runId,
          request.artifact.artifactId
        ),
        body.length,
        request.artifact.sha256
      );
    });
  }

  // persist one bounded sanitized provider response
  recordResponse(
    handle: OpenaiCameraDiagnosticRunHandle,
    attemptId: string,
    evidence: string,
    httpStatus: number,
    complete = true
  ): Promise<void> {
    return this.withMutation(async () => {
      const { index, entry, manifest } = await this.currentRun(handle);
      const attempt = this.findAttempt(manifest, attemptId);
      // require durable dispatch before response evidence
      if (attempt.phase !== "dispatching") {
        throw new DiagnosticStoreError(
          409,
          "Diagnostic attempt was not dispatched"
        );
      }
      const bytes = Buffer.from(evidence, "utf8");
      // enforce the pre-reserved response ceiling
      if (bytes.length > RESPONSE_RESERVATION_BYTES) {
        throw new DiagnosticStoreError(
          507,
          "Diagnostic response exceeds its storage limit"
        );
      }
      const response = this.pendingArtifact(
        "response",
        "text/plain; charset=utf-8",
        bytes
      );
      const next = cloneJson(manifest);
      next.sequence += 1;
      const nextAttempt = this.findAttempt(next, attemptId);
      nextAttempt.response = response.artifact;
      nextAttempt.httpStatus = httpStatus;
      // retain incomplete evidence without claiming a known provider outcome
      if (complete) {
        nextAttempt.phase = "response_recorded";
      }
      await this.commitManifest(
        index,
        entry,
        next,
        [response],
        -bytes.length,
        0,
        true
      );
    });
  }

  // finalize one attempt without replaying uncertain dispatches
  finishAttempt(
    handle: OpenaiCameraDiagnosticRunHandle,
    attemptId: string,
    resultsJson?: string,
    error?: string
  ): Promise<void> {
    return this.withMutation(async () => {
      const { index, entry, manifest } = await this.currentRun(handle);
      const attempt = this.findAttempt(manifest, attemptId);
      // make finalization idempotent
      if (attempt.phase === "finalized") {
        return;
      }
      const next = cloneJson(manifest);
      next.sequence += 1;
      const nextAttempt = this.findAttempt(next, attemptId);
      nextAttempt.resultsJson = resultsJson?.slice(
        0,
        FINALIZATION_RESERVATION_BYTES
      );
      nextAttempt.error = boundedError(error);
      nextAttempt.phase = "finalized";
      // preserve remote ambiguity after dispatch without response evidence
      if (attempt.phase === "dispatching") {
        nextAttempt.status = "outcome_unknown";
        nextAttempt.error = nextAttempt.error ?? "Provider outcome is unknown";
      } else {
        nextAttempt.status = error ? "failed" : "completed";
      }
      await this.commitManifest(
        index,
        entry,
        next,
        [],
        -entry.responseReservedBytes,
        0,
        entry.finalizationReservedBytes > 0
      );
    });
  }

  // publish one terminal run and release remaining reservation
  finishRun(
    handle: OpenaiCameraDiagnosticRunHandle,
    result: OpenaiCameraDiagnosticRunResult = {}
  ): Promise<void> {
    return this.withMutation(async () => {
      let { index, entry, manifest } = await this.currentRun(handle);
      // preserve a supplied final reusable state first
      if (result.state) {
        const detached = cloneJson(result.state);
        const stateBytes = jsonBytes(detached);
        const stateSnapshotId = randomUUID();
        const staged = cloneJson(manifest);
        staged.sequence += 1;
        staged.stateJson = stateBytes.toString("utf8").trimEnd();
        this.applyStateDispositions(staged, detached);
        const snapshotId = randomUUID();
        const manifestBytes = jsonBytes(staged);
        const addedBytes = stateBytes.length + manifestBytes.length;
        this.assertCapacity(index, entry, addedBytes, 0);
        await this.writeImmutable(
          this.stateFile(handle.generation, stateSnapshotId),
          stateBytes
        );
        await this.writeImmutable(
          this.manifestFile(handle.generation, handle.runId, snapshotId),
          manifestBytes
        );
        const stagedEntry: RunIndexEntry = {
          ...entry,
          snapshotId,
          size: manifestBytes.length,
          sha256: digest(manifestBytes),
          committedBytes: entry.committedBytes + addedBytes,
        };
        const stagedIndex = this.replaceRun(index, stagedEntry);
        stagedIndex.state = {
          snapshotId: stateSnapshotId,
          size: stateBytes.length,
          sha256: digest(stateBytes),
        };
        stagedIndex.storageBytes += addedBytes;
        await this.commitIndex(stagedIndex);
        ({ index, entry, manifest } = await this.currentRun(handle));
      }

      const next = cloneJson(manifest);
      next.sequence += 1;
      next.completedAt = this.getNow();
      next.error = boundedError(result.error);
      const unknown = next.attempts.some(
        ({ status }) => status === "outcome_unknown"
      );
      const failed = next.attempts.some(({ status }) => status === "failed");
      const completed = next.attempts.some(
        ({ status }) => status === "completed"
      );
      const imageFailed = next.images.some(
        ({ disposition }) => disposition === "failed"
      );
      // select one explicit terminal status
      if (unknown) {
        next.status = "outcome_unknown";
      } else if (result.cancelled) {
        next.status = "cancelled";
      } else if ((result.error || failed || imageFailed) && completed) {
        next.status = "partial";
      } else if (result.error || failed || imageFailed) {
        next.status = "failed";
      } else {
        next.status = "completed";
      }
      await this.commitManifest(
        index,
        entry,
        next,
        [],
        -entry.responseReservedBytes,
        0,
        entry.finalizationReservedBytes > 0,
        true
      );
    });
  }

  // atomically expose a fresh empty generation then remove authorized history
  reset(): Promise<{ generation: string }> {
    return this.withMutation(async () => {
      await this.assertReady();
      const { control } = await this.readCurrent();
      const oldGeneration = control.activeGeneration;
      const newGeneration = randomUUID();
      const intentId = randomUUID();
      await this.createGeneration(newGeneration);
      const committed: ControlDocument = {
        schema: STORE_SCHEMA,
        activeGeneration: newGeneration,
        pendingReset: {
          intentId,
          oldGeneration,
          newGeneration,
          phase: "committed",
        },
      };
      await this.atomicJsonReplace(this.controlFile(), committed);
      await this.completeReset(committed);
      return { generation: newGeneration };
    });
  }

  // test whether late work still owns the active generation and run
  isCurrent(handle: OpenaiCameraDiagnosticRunHandle): boolean {
    return (
      this.initialized &&
      !this.closed &&
      this.owner !== null &&
      this.cachedCurrentHandle?.generation === handle.generation &&
      this.cachedCurrentHandle.runId === handle.runId
    );
  }

  // release only a settled matching owner
  close(): Promise<void> {
    return this.withMutation(async () => {
      // make close idempotent before acquisition
      if (this.closed) {
        return;
      }
      // release nothing for an instance that never owned the root
      if (!this.owner) {
        this.closed = true;
        return;
      }
      await this.assertOwnerRecord();
      // require the service to settle tracked work first
      if (this.initialized) {
        const { index } = await this.readCurrent();
        if (index.activeRunId) {
          throw new DiagnosticStoreError(409, "Diagnostic run is still active");
        }
      }
      await this.releaseOwnership();
      this.initialized = false;
      this.closed = true;
      this.cachedCurrentHandle = null;
    });
  }

  private cachedCurrentHandle: { generation: string; runId: string } | null =
    null;

  // serialize every check and filesystem mutation in this instance
  private withMutation<T>(operation: () => Promise<T>): Promise<T> {
    const result = this.mutationTail.then(operation, operation);
    this.mutationTail = result.then(
      () => undefined,
      () => undefined
    );
    return result;
  }

  // convert filesystem failures to a bounded unavailable response
  private storageFailure(error: unknown): DiagnosticStoreError {
    // preserve intentional status mappings
    if (error instanceof DiagnosticStoreError) {
      return error;
    }
    return new DiagnosticStoreError(503, "Diagnostic storage is unavailable");
  }

  // require initialized exclusive ownership
  private async assertReady(): Promise<void> {
    // reject uninitialized or closed access
    if (!this.initialized || this.closed || !this.owner) {
      throw new DiagnosticStoreError(503, "Diagnostic storage is unavailable");
    }
    await this.assertOwnerRecord();
  }

  // create and validate the private local root
  private async prepareRoot(): Promise<void> {
    await mkdir(this.root, { recursive: true, mode: 0o700 });
    const metadata = await lstat(this.root);
    const canonical = await realpath(this.root);
    // reject symlinked or non-directory roots
    if (
      !metadata.isDirectory() ||
      metadata.isSymbolicLink() ||
      canonical !== this.root
    ) {
      throw new DiagnosticStoreError(
        503,
        "Diagnostic storage root is unsupported"
      );
    }
    await chmod(this.root, 0o700);
  }

  // acquire ownership through the exclusive short-lived gate
  private async acquireOwnership(): Promise<void> {
    const gate = await this.acquireGate();
    let completed = false;
    let ownershipMutationStarted = false;
    try {
      const existing = await this.readOptionalJson(this.ownerFile());
      // create the first owner while holding the gate
      if (existing === null) {
        const owner = this.newOwner();
        ownershipMutationStarted = true;
        await this.writeExclusiveRaw(this.ownerFile(), jsonBytes(owner));
        await this.syncDirectory(this.root);
        this.owner = owner;
        completed = true;
        return;
      }
      const current = this.parseOwner(existing);
      // never steal ownership across hosts
      if (current.hostname !== hostname()) {
        throw new DiagnosticStoreError(
          503,
          "Diagnostic storage is owned elsewhere"
        );
      }
      let absent = false;
      try {
        process.kill(current.pid, 0);
      } catch (error) {
        // reclaim only a positively absent same-host process
        if (isRecord(error) && "code" in error && error.code === "ESRCH") {
          absent = true;
        } else {
          throw new DiagnosticStoreError(
            503,
            "Diagnostic ownership is ambiguous"
          );
        }
      }
      // fail closed for live or pid-reused owners
      if (!absent) {
        throw new DiagnosticStoreError(
          503,
          "Diagnostic storage is already owned"
        );
      }
      await this.ensurePrivateDirectoryWithoutOwner(this.quarantineDirectory());
      const quarantined = join(
        this.quarantineDirectory(),
        `stale-owner-${current.ownerId}-${randomUUID()}.json`
      );
      ownershipMutationStarted = true;
      await rename(this.ownerFile(), quarantined);
      await chmod(quarantined, 0o600);
      await this.syncDirectory(this.root);
      const owner = this.newOwner();
      await this.writeExclusiveRaw(this.ownerFile(), jsonBytes(owner));
      await this.syncDirectory(this.root);
      this.owner = owner;
      completed = true;
    } finally {
      // retain the gate after any ambiguous partial owner mutation
      if (completed || !ownershipMutationStarted) {
        await this.releaseGate(gate);
      }
    }
  }

  // create one process owner record
  private newOwner(): OwnerRecord {
    return {
      schema: OWNER_SCHEMA,
      ownerId: randomUUID(),
      pid: process.pid,
      hostname: hostname(),
      startedAt: this.getNow(),
    };
  }

  // acquire the only ownership serialization gate
  private async acquireGate(): Promise<GateRecord> {
    const gate: GateRecord = {
      schema: OWNER_SCHEMA,
      gateId: randomUUID(),
      pid: process.pid,
      hostname: hostname(),
      startedAt: this.getNow(),
    };
    try {
      await this.writeExclusiveRaw(this.gateFile(), jsonBytes(gate));
      await this.syncDirectory(this.root);
      return gate;
    } catch (error) {
      throw this.storageFailure(error);
    }
  }

  // release only this operation's matching gate
  private async releaseGate(gate: GateRecord): Promise<void> {
    const current = this.parseGate(await this.readJson(this.gateFile()));
    // preserve replaced or malformed gates
    if (current.gateId !== gate.gateId) {
      throw new DiagnosticStoreError(503, "Diagnostic ownership gate changed");
    }
    await unlink(this.gateFile());
    await this.syncDirectory(this.root);
  }

  // release one matching owner through the same gate
  private async releaseOwnership(): Promise<void> {
    const gate = await this.acquireGate();
    let completed = false;
    try {
      const current = this.parseOwner(await this.readJson(this.ownerFile()));
      // never unlink another instance's record
      if (!this.owner || current.ownerId !== this.owner.ownerId) {
        throw new DiagnosticStoreError(503, "Diagnostic ownership changed");
      }
      await unlink(this.ownerFile());
      await this.syncDirectory(this.root);
      this.owner = null;
      completed = true;
    } finally {
      // preserve ambiguous gate state after failed release
      if (completed) {
        await this.releaseGate(gate);
      }
    }
  }

  // verify the current on-disk owner before every mutation boundary
  private async assertOwnerRecord(): Promise<void> {
    // reject operations before ownership
    if (!this.owner) {
      throw new DiagnosticStoreError(503, "Diagnostic storage is unavailable");
    }
    const current = this.parseOwner(await this.readJson(this.ownerFile()));
    // fence replaced or removed owners
    if (
      current.ownerId !== this.owner.ownerId ||
      current.pid !== process.pid ||
      current.hostname !== hostname()
    ) {
      throw new DiagnosticStoreError(503, "Diagnostic ownership changed");
    }
  }

  // validate a persisted owner record
  private parseOwner(value: unknown): OwnerRecord {
    // reject partial, extended, or malformed records
    if (
      !isRecord(value) ||
      Object.keys(value).sort().join(",") !==
        "hostname,ownerId,pid,schema,startedAt" ||
      value.schema !== OWNER_SCHEMA ||
      typeof value.ownerId !== "string" ||
      !IDENTIFIER_PATTERN.test(value.ownerId) ||
      !Number.isSafeInteger(value.pid) ||
      (value.pid as number) <= 0 ||
      typeof value.hostname !== "string" ||
      !Number.isSafeInteger(value.startedAt)
    ) {
      throw new DiagnosticStoreError(503, "Diagnostic owner record is invalid");
    }
    return value as unknown as OwnerRecord;
  }

  // validate a persisted gate record
  private parseGate(value: unknown): GateRecord {
    // reject partial, extended, or malformed gates
    if (
      !isRecord(value) ||
      Object.keys(value).sort().join(",") !==
        "gateId,hostname,pid,schema,startedAt" ||
      value.schema !== OWNER_SCHEMA ||
      typeof value.gateId !== "string" ||
      !IDENTIFIER_PATTERN.test(value.gateId) ||
      !Number.isSafeInteger(value.pid) ||
      (value.pid as number) <= 0 ||
      typeof value.hostname !== "string" ||
      !Number.isSafeInteger(value.startedAt)
    ) {
      throw new DiagnosticStoreError(
        503,
        "Diagnostic ownership gate is invalid"
      );
    }
    return value as unknown as GateRecord;
  }

  // create or validate the committed control tree
  private async ensureStoreDocuments(): Promise<void> {
    await this.assertOwnerRecord();
    await this.ensurePrivateDirectory(this.generationsDirectory());
    await this.ensurePrivateDirectory(this.resetTrashDirectory());
    await this.ensurePrivateDirectory(this.quarantineDirectory());
    const existing = await this.readOptionalJson(this.controlFile());
    // publish the first empty generation before control
    if (existing === null) {
      const generation = randomUUID();
      await this.createGeneration(generation);
      await this.atomicJsonReplace(this.controlFile(), {
        schema: STORE_SCHEMA,
        activeGeneration: generation,
        pendingReset: null,
      } satisfies ControlDocument);
      return;
    }
    const control = this.parseControl(existing);
    await this.readIndex(control.activeGeneration);
  }

  // build one flushed empty generation and state snapshot
  private async createGeneration(generation: string): Promise<void> {
    assertIdentifier(generation, "Diagnostic generation");
    await this.assertOwnerRecord();
    await this.ensurePrivateDirectory(this.generationDirectory(generation));
    await this.ensurePrivateDirectory(this.statesDirectory(generation));
    await this.ensurePrivateDirectory(this.runsDirectory(generation));
    const state = jsonBytes(emptyState());
    // reject roots too small for their mandatory reusable state
    if (state.length > this.maxBytes) {
      throw new DiagnosticStoreError(
        507,
        "Diagnostic storage is full; reset history to continue"
      );
    }
    const snapshotId = randomUUID();
    await this.writeImmutable(this.stateFile(generation, snapshotId), state);
    const index: IndexDocument = {
      schema: STORE_SCHEMA,
      generation,
      state: {
        snapshotId,
        size: state.length,
        sha256: digest(state),
      },
      runs: [],
      activeRunId: null,
      storageBytes: state.length,
      reservedBytes: 0,
    };
    await this.atomicJsonReplace(this.indexFile(generation), index);
    await this.readCommittedFile(
      this.stateFile(generation, snapshotId),
      state.length,
      digest(state)
    );
  }

  // resume only the exact user-authorized reset intent
  private async resumePendingReset(): Promise<void> {
    const control = this.parseControl(await this.readJson(this.controlFile()));
    // leave settled generations untouched
    if (!control.pendingReset) {
      return;
    }
    await this.completeReset(control);
  }

  // finish one persisted reset cleanup without scanning for history
  private async completeReset(control: ControlDocument): Promise<void> {
    const intent = control.pendingReset;
    // require one explicit persisted cleanup authority
    if (!intent || control.activeGeneration !== intent.newGeneration) {
      throw new DiagnosticStoreError(503, "Diagnostic reset state is invalid");
    }
    await this.assertOwnerRecord();
    const oldDirectory = this.generationDirectory(intent.oldGeneration);
    const trashDirectory = this.resetIntentDirectory(intent.intentId);
    const oldExists = await this.pathExists(oldDirectory);
    const trashExists = await this.pathExists(trashDirectory);
    // refuse ambiguous duplicate reset sources
    if (oldExists && trashExists) {
      throw new DiagnosticStoreError(
        503,
        "Diagnostic reset cleanup is ambiguous"
      );
    }
    // move only the named old generation into its intent directory
    if (oldExists) {
      await this.assertPrivateDirectory(oldDirectory);
      await this.assertOwnerRecord();
      await rename(oldDirectory, trashDirectory);
      await this.syncDirectory(this.generationsDirectory());
      await this.syncDirectory(this.resetTrashDirectory());
    }
    // remove only the path authorized by this intent
    if (oldExists || trashExists) {
      await this.assertPrivateDirectory(trashDirectory);
      await this.assertOwnerRecord();
      await rm(trashDirectory, { recursive: true, force: false });
      await this.syncDirectory(this.resetTrashDirectory());
    }
    const settled: ControlDocument = {
      schema: STORE_SCHEMA,
      activeGeneration: intent.newGeneration,
      pendingReset: null,
    };
    await this.atomicJsonReplace(this.controlFile(), settled);
    this.cachedCurrentHandle = null;
  }

  // conservatively terminalize an unfinished committed run on startup
  private async recoverActiveRun(): Promise<void> {
    const { control, index } = await this.readCurrentUnchecked();
    // skip settled history
    if (!index.activeRunId) {
      return;
    }
    const entry = index.runs.find(({ runId }) => runId === index.activeRunId);
    // reject corrupt active pointers
    if (!entry) {
      throw new DiagnosticStoreError(503, "Diagnostic active run is invalid");
    }
    const manifest = await this.readManifest(index, entry);
    const next = cloneJson(manifest);
    next.sequence += 1;
    next.completedAt = this.getNow();
    const uncertain = next.attempts.some(
      ({ phase }) => phase === "dispatching" || phase === "response_recorded"
    );
    // never replay work after a durable dispatch marker
    for (const attempt of next.attempts) {
      if (
        attempt.phase === "dispatching" ||
        attempt.phase === "response_recorded"
      ) {
        attempt.phase = "finalized";
        attempt.status = "outcome_unknown";
        attempt.error = "Provider outcome is unknown after restart";
      } else if (attempt.phase !== "finalized") {
        attempt.phase = "finalized";
        attempt.status = "failed";
        attempt.error = "Diagnostic attempt was interrupted before dispatch";
      }
    }
    next.status = uncertain ? "outcome_unknown" : "interrupted";
    next.error = uncertain
      ? "Provider outcome is unknown after restart"
      : "Diagnostic run was interrupted before dispatch";
    await this.commitManifest(
      index,
      entry,
      next,
      [],
      -entry.responseReservedBytes,
      0,
      entry.finalizationReservedBytes > 0,
      true
    );
    // retain the active generation established by control
    if (control.activeGeneration !== next.generation) {
      throw new DiagnosticStoreError(503, "Diagnostic generation changed");
    }
  }

  // quarantine unindexed paths without making them visible or deleting evidence
  private async quarantineOrphans(): Promise<void> {
    const { control, index } = await this.readCurrentUnchecked();
    const generations = await readdir(this.generationsDirectory());
    // quarantine generations never selected by committed control
    for (const generation of generations) {
      if (generation !== control.activeGeneration) {
        await this.quarantinePath(this.generationDirectory(generation));
      }
    }
    const keepState = `${index.state.snapshotId}.json`;
    const states = await readdir(
      this.statesDirectory(control.activeGeneration)
    );
    // quarantine state snapshots outside the committed pointer
    for (const name of states) {
      if (name !== keepState) {
        await this.quarantinePath(
          join(this.statesDirectory(control.activeGeneration), name)
        );
      }
    }
    const committedRuns = new Map(
      index.runs.map((entry) => [entry.runId, entry] as const)
    );
    const runNames = await readdir(
      this.runsDirectory(control.activeGeneration)
    );
    // quarantine run directories absent from the committed index
    for (const runId of runNames) {
      const entry = committedRuns.get(runId);
      if (!entry) {
        await this.quarantinePath(
          this.runDirectory(control.activeGeneration, runId)
        );
        continue;
      }
      const manifest = await this.readManifest(index, entry);
      const keepManifest = `${entry.snapshotId}.json`;
      const manifests = await readdir(
        this.manifestDirectory(control.activeGeneration, runId)
      );
      // quarantine immutable snapshots superseded before this index
      for (const name of manifests) {
        if (name !== keepManifest) {
          await this.quarantinePath(
            join(this.manifestDirectory(control.activeGeneration, runId), name)
          );
        }
      }
      const keepArtifacts = new Set(
        this.manifestArtifacts(manifest).map(({ artifactId }) => artifactId)
      );
      const artifacts = await readdir(
        this.artifactDirectory(control.activeGeneration, runId)
      );
      // quarantine evidence never committed into the current manifest
      for (const artifactId of artifacts) {
        if (!keepArtifacts.has(artifactId)) {
          await this.quarantinePath(
            this.artifactFile(control.activeGeneration, runId, artifactId)
          );
        }
      }
    }
  }

  // move one untrusted orphan under the private quarantine directory
  private async quarantinePath(path: string): Promise<void> {
    this.assertContained(path);
    await this.assertOwnerRecord();
    const target = join(this.quarantineDirectory(), `orphan-${randomUUID()}`);
    await rename(path, target);
    await this.syncDirectory(dirname(path));
    await this.syncDirectory(this.quarantineDirectory());
  }

  // read current committed control and index after owner validation
  private async readCurrent(): Promise<{
    control: ControlDocument;
    index: IndexDocument;
  }> {
    await this.assertOwnerRecord();
    return this.readCurrentUnchecked();
  }

  // read current committed control and index during owned initialization
  private async readCurrentUnchecked(): Promise<{
    control: ControlDocument;
    index: IndexDocument;
  }> {
    const control = this.parseControl(await this.readJson(this.controlFile()));
    // block work during incomplete authorized cleanup
    if (control.pendingReset) {
      throw new DiagnosticStoreError(
        503,
        "Diagnostic reset cleanup is pending"
      );
    }
    const index = await this.readIndex(control.activeGeneration);
    return { control, index };
  }

  // read and validate one generation index
  private async readIndex(generation: string): Promise<IndexDocument> {
    const value = await this.readJson(this.indexFile(generation));
    // validate bounded top-level index invariants
    if (
      !isRecord(value) ||
      value.schema !== STORE_SCHEMA ||
      value.generation !== generation ||
      !isRecord(value.state) ||
      !Array.isArray(value.runs) ||
      !(value.activeRunId === null || typeof value.activeRunId === "string") ||
      !Number.isSafeInteger(value.storageBytes) ||
      (value.storageBytes as number) < 0 ||
      !Number.isSafeInteger(value.reservedBytes) ||
      (value.reservedBytes as number) < 0
    ) {
      throw new DiagnosticStoreError(503, "Diagnostic index is invalid");
    }
    const index = value as unknown as IndexDocument;
    this.assertPointer(index.state);
    const ids = new Set<string>();
    let reserved = 0;
    // validate each committed run pointer and ledger entry
    for (const entry of index.runs) {
      this.assertRunEntry(entry);
      if (ids.has(entry.runId)) {
        throw new DiagnosticStoreError(503, "Diagnostic index is invalid");
      }
      ids.add(entry.runId);
      reserved += entry.responseReservedBytes + entry.finalizationReservedBytes;
    }
    // require exact reservation reconstruction
    if (reserved !== index.reservedBytes) {
      throw new DiagnosticStoreError(
        503,
        "Diagnostic reservation ledger is invalid"
      );
    }
    return index;
  }

  // validate committed control data
  private parseControl(value: unknown): ControlDocument {
    // require only the current control schema
    if (
      !isRecord(value) ||
      value.schema !== STORE_SCHEMA ||
      typeof value.activeGeneration !== "string" ||
      !IDENTIFIER_PATTERN.test(value.activeGeneration) ||
      !(value.pendingReset === null || isRecord(value.pendingReset))
    ) {
      throw new DiagnosticStoreError(
        503,
        "Diagnostic control state is invalid"
      );
    }
    // validate a present reset intent exactly
    if (isRecord(value.pendingReset)) {
      const intent = value.pendingReset;
      if (
        typeof intent.intentId !== "string" ||
        !IDENTIFIER_PATTERN.test(intent.intentId) ||
        typeof intent.oldGeneration !== "string" ||
        !IDENTIFIER_PATTERN.test(intent.oldGeneration) ||
        typeof intent.newGeneration !== "string" ||
        !IDENTIFIER_PATTERN.test(intent.newGeneration) ||
        intent.phase !== "committed"
      ) {
        throw new DiagnosticStoreError(
          503,
          "Diagnostic reset state is invalid"
        );
      }
    }
    return value as unknown as ControlDocument;
  }

  // validate one immutable snapshot pointer
  private assertPointer(pointer: SnapshotPointer): void {
    // reject paths, negative sizes, and malformed digests
    if (
      !isRecord(pointer) ||
      typeof pointer.snapshotId !== "string" ||
      !IDENTIFIER_PATTERN.test(pointer.snapshotId) ||
      !Number.isSafeInteger(pointer.size) ||
      pointer.size < 0 ||
      typeof pointer.sha256 !== "string" ||
      !/^[0-9a-f]{64}$/.test(pointer.sha256)
    ) {
      throw new DiagnosticStoreError(
        503,
        "Diagnostic snapshot pointer is invalid"
      );
    }
  }

  // validate one committed run ledger entry
  private assertRunEntry(entry: RunIndexEntry): void {
    this.assertPointer(entry);
    // reject malformed capacity and identity fields
    if (
      typeof entry.runId !== "string" ||
      !IDENTIFIER_PATTERN.test(entry.runId) ||
      !Number.isSafeInteger(entry.startedAt) ||
      !Number.isSafeInteger(entry.committedBytes) ||
      entry.committedBytes < 0 ||
      !Number.isSafeInteger(entry.responseReservedBytes) ||
      entry.responseReservedBytes < 0 ||
      !Number.isSafeInteger(entry.finalizationReservedBytes) ||
      entry.finalizationReservedBytes < 0
    ) {
      throw new DiagnosticStoreError(503, "Diagnostic run ledger is invalid");
    }
  }

  // resolve and validate the current mutable run under the store lock
  private async currentRun(handle: OpenaiCameraDiagnosticRunHandle): Promise<{
    index: IndexDocument;
    entry: RunIndexEntry;
    manifest: RunManifest;
  }> {
    await this.assertReady();
    assertIdentifier(handle.generation, "Diagnostic generation");
    assertIdentifier(handle.runId, "Diagnostic run");
    const { control, index } = await this.readCurrent();
    // fence reset generations and prior runs
    if (
      control.activeGeneration !== handle.generation ||
      index.activeRunId !== handle.runId
    ) {
      throw new DiagnosticStoreError(
        409,
        "Diagnostic run is no longer current"
      );
    }
    const entry = index.runs.find(({ runId }) => runId === handle.runId);
    // reject corrupt active pointers
    if (!entry) {
      throw new DiagnosticStoreError(503, "Diagnostic active run is invalid");
    }
    const manifest = await this.readManifest(index, entry);
    this.cachedCurrentHandle = {
      generation: handle.generation,
      runId: handle.runId,
    };
    return { index, entry, manifest };
  }

  // read one exact immutable manifest referenced by the index
  private async readManifest(
    index: IndexDocument,
    entry: RunIndexEntry
  ): Promise<RunManifest> {
    const bytes = await this.readCommittedFile(
      this.manifestFile(index.generation, entry.runId, entry.snapshotId),
      entry.size,
      entry.sha256
    );
    let value: unknown;
    try {
      value = JSON.parse(bytes.toString("utf8"));
    } catch {
      throw new DiagnosticStoreError(503, "Diagnostic manifest is invalid");
    }
    // require committed owner, generation, and run identities
    if (
      !isRecord(value) ||
      value.schema !== STORE_SCHEMA ||
      typeof value.ownerId !== "string" ||
      !IDENTIFIER_PATTERN.test(value.ownerId) ||
      value.generation !== index.generation ||
      value.runId !== entry.runId ||
      !Number.isSafeInteger(value.sequence) ||
      !Array.isArray(value.images) ||
      !Array.isArray(value.attempts)
    ) {
      throw new DiagnosticStoreError(503, "Diagnostic manifest is invalid");
    }
    return value as unknown as RunManifest;
  }

  // read the exact reusable pipeline state pointer
  private async readState(
    index: IndexDocument,
    generation: string
  ): Promise<OpenaiCameraPipelineState> {
    const bytes = await this.readCommittedFile(
      this.stateFile(generation, index.state.snapshotId),
      index.state.size,
      index.state.sha256
    );
    let value: unknown;
    try {
      value = JSON.parse(bytes.toString("utf8"));
    } catch {
      throw new DiagnosticStoreError(
        503,
        "Diagnostic reusable state is invalid"
      );
    }
    // require the bounded scheduler state schema
    if (
      !isRecord(value) ||
      value.version !== 1 ||
      !isRecord(value.cameras) ||
      !isRecord(value.terminals)
    ) {
      throw new DiagnosticStoreError(
        503,
        "Diagnostic reusable state is invalid"
      );
    }
    return value as unknown as OpenaiCameraPipelineState;
  }

  // commit one immutable manifest and its pending artifacts
  private async commitManifest(
    index: IndexDocument,
    entry: RunIndexEntry,
    manifest: RunManifest,
    artifacts: PendingArtifact[] = [],
    responseReservationDelta = 0,
    finalizationReservationDelta = 0,
    consumeFinalization = false,
    terminal = false
  ): Promise<void> {
    manifest.ownerId = this.owner!.ownerId;
    const snapshotId = randomUUID();
    const bytes = jsonBytes(manifest);
    const artifactBytes = artifacts.reduce(
      (total, pending) => total + pending.bytes.length,
      0
    );
    const addedBytes = bytes.length + artifactBytes;
    let responseReserved =
      entry.responseReservedBytes + responseReservationDelta;
    let finalizationReserved =
      entry.finalizationReservedBytes + finalizationReservationDelta;
    // convert bounded finalization reservation to immutable metadata
    if (consumeFinalization) {
      if (bytes.length > finalizationReserved) {
        throw new DiagnosticStoreError(
          507,
          "Diagnostic finalization exceeds its storage limit"
        );
      }
      finalizationReserved -= bytes.length;
    }
    // release all remaining reservation only with terminal metadata
    if (terminal) {
      responseReserved = 0;
      finalizationReserved = 0;
    }
    // reject inconsistent reservation conversion
    if (responseReserved < 0 || finalizationReserved < 0) {
      throw new DiagnosticStoreError(503, "Diagnostic reservation is invalid");
    }
    const oldReserved =
      entry.responseReservedBytes + entry.finalizationReservedBytes;
    const newReserved = responseReserved + finalizationReserved;
    this.assertCapacity(index, entry, addedBytes, newReserved - oldReserved);
    // publish exact artifacts before their manifest reference
    for (const pending of artifacts) {
      await this.writeImmutable(
        this.artifactFile(
          manifest.generation,
          manifest.runId,
          pending.artifact.artifactId
        ),
        pending.bytes
      );
    }
    await this.writeImmutable(
      this.manifestFile(manifest.generation, manifest.runId, snapshotId),
      bytes
    );
    const nextEntry: RunIndexEntry = {
      ...entry,
      snapshotId,
      size: bytes.length,
      sha256: digest(bytes),
      committedBytes: entry.committedBytes + addedBytes,
      responseReservedBytes: responseReserved,
      finalizationReservedBytes: finalizationReserved,
    };
    const next = this.replaceRun(index, nextEntry);
    next.storageBytes += addedBytes;
    next.reservedBytes += newReserved - oldReserved;
    // clear the active pointer only with terminal manifest publication
    if (terminal) {
      next.activeRunId = null;
    }
    await this.commitIndex(next);
    await this.verifyRunEntry(next, nextEntry);
    // verify every exact artifact after the commit point
    for (const pending of artifacts) {
      await this.readCommittedFile(
        this.artifactFile(
          manifest.generation,
          manifest.runId,
          pending.artifact.artifactId
        ),
        pending.artifact.size,
        pending.artifact.sha256
      );
    }
    // update the process-local fast fence only after commit
    if (terminal) {
      this.cachedCurrentHandle = null;
    } else {
      this.cachedCurrentHandle = {
        generation: manifest.generation,
        runId: manifest.runId,
      };
    }
  }

  // commit the generation index as the visibility boundary
  private async commitIndex(index: IndexDocument): Promise<void> {
    await this.assertOwnerRecord();
    await this.atomicJsonReplace(this.indexFile(index.generation), index);
    const committed = await this.readIndex(index.generation);
    // require an exact committed ledger reread
    if (digest(jsonBytes(committed)) !== digest(jsonBytes(index))) {
      throw new DiagnosticStoreError(
        503,
        "Diagnostic index commit could not be verified"
      );
    }
  }

  // verify one index pointer and immutable manifest after commit
  private async verifyRunEntry(
    index: IndexDocument,
    entry: RunIndexEntry
  ): Promise<void> {
    const current = index.runs.find(({ runId }) => runId === entry.runId);
    // require the exact new pointer
    if (
      !current ||
      current.snapshotId !== entry.snapshotId ||
      current.sha256 !== entry.sha256 ||
      current.size !== entry.size
    ) {
      throw new DiagnosticStoreError(
        503,
        "Diagnostic manifest commit could not be verified"
      );
    }
    await this.readManifest(index, entry);
  }

  // replace one run entry without changing order
  private replaceRun(
    index: IndexDocument,
    entry: RunIndexEntry
  ): IndexDocument {
    const found = index.runs.some(({ runId }) => runId === entry.runId);
    // reject a missing committed run
    if (!found) {
      throw new DiagnosticStoreError(503, "Diagnostic active run is invalid");
    }
    return {
      ...index,
      state: { ...index.state },
      runs: index.runs.map((candidate) =>
        candidate.runId === entry.runId ? entry : { ...candidate }
      ),
    };
  }

  // enforce both run and total committed-plus-reserved ceilings
  private assertCapacity(
    index: IndexDocument,
    entry: RunIndexEntry | null,
    addedBytes: number,
    reservationDelta: number
  ): void {
    const runBytes = entry
      ? entry.committedBytes +
        entry.responseReservedBytes +
        entry.finalizationReservedBytes +
        addedBytes +
        reservationDelta
      : addedBytes + reservationDelta;
    const totalBytes =
      index.storageBytes + index.reservedBytes + addedBytes + reservationDelta;
    // fail before any provider-bound evidence mutation
    if (
      addedBytes < 0 ||
      runBytes > this.maxRunBytes ||
      totalBytes > this.maxBytes
    ) {
      throw new DiagnosticStoreError(
        507,
        "Diagnostic storage is full; reset history to continue"
      );
    }
  }

  // create one exact immutable artifact descriptor
  private pendingArtifact(
    kind: OpenaiDiagnosticArtifact["kind"],
    contentType: string,
    bytes: Buffer
  ): PendingArtifact {
    const detached = Buffer.from(bytes);
    return {
      artifact: {
        artifactId: randomUUID(),
        kind,
        contentType,
        size: detached.length,
        sha256: digest(detached),
      },
      bytes: detached,
    };
  }

  // collect every artifact allowlisted by one manifest
  private manifestArtifacts(manifest: RunManifest): OpenaiDiagnosticArtifact[] {
    const artifacts: OpenaiDiagnosticArtifact[] = [];
    // collect source and prepared image evidence
    for (const image of manifest.images) {
      if (image.source) {
        artifacts.push(image.source);
      }
      if (image.prepared) {
        artifacts.push(image.prepared);
      }
    }
    // collect exact requests and sanitized provider evidence
    for (const attempt of manifest.attempts) {
      if (attempt.request) {
        artifacts.push(attempt.request);
      }
      if (attempt.response) {
        artifacts.push(attempt.response);
      }
    }
    return artifacts;
  }

  // locate one attempt by opaque identity
  private findAttempt(
    manifest: RunManifest,
    attemptId: string
  ): InternalAttempt {
    assertIdentifier(attemptId, "Diagnostic attempt");
    const attempt = manifest.attempts.find(
      (candidate) => candidate.attemptId === attemptId
    );
    // reject attempts outside the committed manifest
    if (!attempt) {
      throw new DiagnosticStoreError(404, "Diagnostic attempt was not found");
    }
    return attempt;
  }

  // derive display dispositions from reusable engine state
  private applyStateDispositions(
    manifest: RunManifest,
    state: OpenaiCameraPipelineState
  ): void {
    // add or update every camera known to the engine
    for (const [cameraId, observation] of Object.entries(state.cameras)) {
      let image = manifest.images.find(
        (candidate) => candidate.cameraId === cameraId
      );
      // represent reuse and skipped work without fabricating bytes
      if (!image) {
        image = {
          cameraId,
          disposition: "skipped",
          error: null,
        };
        manifest.images.push(image);
      }
      // ignore retained observations that this run never refreshed
      if (observation.checkedAt < manifest.startedAt) {
        continue;
      }
      // prioritize explicit reuse and engine failures
      if (observation.reused) {
        image.disposition = "reused";
        image.error = null;
      } else if (observation.error) {
        image.disposition = "failed";
        image.error = boundedError(observation.error);
      } else if (observation.result && image.prepared) {
        image.disposition = "submitted";
        image.error = null;
      }
    }
  }

  // build one page from the same committed control and index
  private async runPage(
    control: ControlDocument,
    index: IndexDocument,
    cursor: string | undefined,
    limit: number
  ): Promise<OpenaiCameraDiagnosticRunPage> {
    // cap response cardinality
    if (!Number.isSafeInteger(limit) || limit < 1 || limit > 50) {
      throw new DiagnosticStoreError(
        400,
        "Diagnostic history limit is invalid"
      );
    }
    const ordered = [...index.runs].sort(
      (left, right) =>
        right.startedAt - left.startedAt ||
        right.runId.localeCompare(left.runId)
    );
    let start = 0;
    // resume only after an exact current-generation cursor
    if (cursor) {
      const decoded = this.decodeCursor(cursor);
      if (decoded.generation !== control.activeGeneration) {
        throw new DiagnosticStoreError(
          400,
          "Diagnostic history cursor is invalid"
        );
      }
      const position = ordered.findIndex(
        ({ runId, startedAt }) =>
          runId === decoded.runId && startedAt === decoded.startedAt
      );
      // reject retired or fabricated cursors
      if (position < 0) {
        throw new DiagnosticStoreError(
          400,
          "Diagnostic history cursor is invalid"
        );
      }
      start = position + 1;
    }
    const selected = ordered.slice(start, start + limit);
    const runs: OpenaiDiagnosticRunSummary[] = [];
    // resolve only committed manifest pointers
    for (const entry of selected) {
      runs.push(summarizeRun(await this.readManifest(index, entry)));
    }
    const last = selected[selected.length - 1];
    const nextCursor =
      start + selected.length < ordered.length && last
        ? this.encodeCursor(control.activeGeneration, last)
        : null;
    return { runs, nextCursor };
  }

  // encode one stable opaque pagination cursor
  private encodeCursor(
    generation: string,
    entry: Pick<RunIndexEntry, "runId" | "startedAt">
  ): string {
    return Buffer.from(
      JSON.stringify({
        generation,
        runId: entry.runId,
        startedAt: entry.startedAt,
      }),
      "utf8"
    ).toString("base64url");
  }

  // decode and validate one pagination cursor
  private decodeCursor(cursor: string): {
    generation: string;
    runId: string;
    startedAt: number;
  } {
    let value: unknown;
    try {
      value = JSON.parse(Buffer.from(cursor, "base64url").toString("utf8"));
    } catch {
      throw new DiagnosticStoreError(
        400,
        "Diagnostic history cursor is invalid"
      );
    }
    // reject arbitrary cursor structures
    if (
      !isRecord(value) ||
      typeof value.generation !== "string" ||
      !IDENTIFIER_PATTERN.test(value.generation) ||
      typeof value.runId !== "string" ||
      !IDENTIFIER_PATTERN.test(value.runId) ||
      !Number.isSafeInteger(value.startedAt)
    ) {
      throw new DiagnosticStoreError(
        400,
        "Diagnostic history cursor is invalid"
      );
    }
    return value as {
      generation: string;
      runId: string;
      startedAt: number;
    };
  }

  // create one owner-validated private directory
  private async ensurePrivateDirectory(path: string): Promise<void> {
    await this.assertOwnerRecord();
    await this.ensurePrivateDirectoryWithoutOwner(path);
  }

  // create one private directory while the acquisition gate is held
  private async ensurePrivateDirectoryWithoutOwner(
    path: string
  ): Promise<void> {
    this.assertContained(path);
    await mkdir(path, { recursive: true, mode: 0o700 });
    await chmod(path, 0o700);
    await this.assertPrivateDirectory(path);
    await this.syncDirectory(dirname(path));
  }

  // reject symlinked or escaped directory components
  private async assertPrivateDirectory(path: string): Promise<void> {
    this.assertContained(path);
    const metadata = await lstat(path);
    const canonical = await realpath(path);
    // require the exact non-symlink directory path
    if (
      !metadata.isDirectory() ||
      metadata.isSymbolicLink() ||
      canonical !== resolve(path)
    ) {
      throw new DiagnosticStoreError(
        503,
        "Diagnostic storage path is unsupported"
      );
    }
  }

  // write one new immutable file through a flushed rename
  private async writeImmutable(path: string, bytes: Buffer): Promise<void> {
    this.assertContained(path);
    await this.assertOwnerRecord();
    await this.assertPrivateDirectory(dirname(path));
    // reject accidental replacement of committed evidence
    if (await this.pathExists(path)) {
      throw new DiagnosticStoreError(
        503,
        "Diagnostic immutable evidence already exists"
      );
    }
    const temporary = join(
      dirname(path),
      `.${basename(path)}.${randomUUID()}.tmp`
    );
    await this.writeExclusiveRaw(temporary, bytes);
    await this.assertOwnerRecord();
    await rename(temporary, path);
    await chmod(path, 0o600);
    await this.syncDirectory(dirname(path));
  }

  // atomically replace one committed json document
  private async atomicJsonReplace(path: string, value: unknown): Promise<void> {
    this.assertContained(path);
    await this.assertOwnerRecord();
    await this.assertPrivateDirectory(dirname(path));
    const temporary = join(
      dirname(path),
      `.${basename(path)}.${randomUUID()}.tmp`
    );
    await this.writeExclusiveRaw(temporary, jsonBytes(value));
    await this.assertOwnerRecord();
    await rename(temporary, path);
    await chmod(path, 0o600);
    await this.syncDirectory(dirname(path));
  }

  // write and flush one exclusive private file
  private async writeExclusiveRaw(path: string, bytes: Buffer): Promise<void> {
    this.assertContained(path);
    await this.assertPrivateDirectory(dirname(path));
    let file;
    try {
      file = await open(path, "wx", 0o600);
      await file.writeFile(bytes);
      await file.sync();
    } catch (error) {
      throw this.storageFailure(error);
    } finally {
      // close any successfully opened descriptor
      if (file) {
        await file.close();
      }
    }
  }

  // read one regular unlinked private file
  private async readRegularFile(path: string): Promise<Buffer> {
    this.assertContained(path);
    await this.assertPrivateDirectory(dirname(path));
    let file;
    try {
      file = await open(path, constants.O_RDONLY | constants.O_NOFOLLOW);
      const metadata = await file.stat();
      // reject hardlinks, directories, and devices
      if (!metadata.isFile() || metadata.nlink !== 1) {
        throw new DiagnosticStoreError(
          503,
          "Diagnostic evidence file is unsupported"
        );
      }
      return await file.readFile();
    } catch (error) {
      throw this.storageFailure(error);
    } finally {
      // close any successfully opened evidence descriptor
      if (file) {
        await file.close();
      }
    }
  }

  // read and parse one regular private json file
  private async readJson(path: string): Promise<unknown> {
    const bytes = await this.readRegularFile(path);
    try {
      return JSON.parse(bytes.toString("utf8"));
    } catch {
      throw new DiagnosticStoreError(
        503,
        "Diagnostic storage metadata is invalid"
      );
    }
  }

  // read optional metadata without following links
  private async readOptionalJson(path: string): Promise<unknown | null> {
    // distinguish only a truly absent file
    if (!(await this.pathExists(path))) {
      return null;
    }
    return this.readJson(path);
  }

  // verify exact immutable bytes against the committed pointer
  private async readCommittedFile(
    path: string,
    expectedSize: number,
    expectedDigest: string
  ): Promise<Buffer> {
    const bytes = await this.readRegularFile(path);
    // reject truncation and replacement races
    if (bytes.length !== expectedSize || digest(bytes) !== expectedDigest) {
      throw new DiagnosticStoreError(
        503,
        "Diagnostic evidence checksum is invalid"
      );
    }
    return bytes;
  }

  // durably flush one directory entry set
  private async syncDirectory(path: string): Promise<void> {
    this.assertContained(path);
    let directory;
    try {
      directory = await open(path, "r");
      await directory.sync();
    } catch (error) {
      throw this.storageFailure(error);
    } finally {
      // close any successfully opened directory descriptor
      if (directory) {
        await directory.close();
      }
    }
  }

  // check existence without converting unsupported nodes into absence
  private async pathExists(path: string): Promise<boolean> {
    this.assertContained(path);
    try {
      await lstat(path);
      return true;
    } catch (error) {
      // accept only an absent path
      if (isRecord(error) && "code" in error && error.code === "ENOENT") {
        return false;
      }
      throw this.storageFailure(error);
    }
  }

  // keep every internal path beneath the configured root
  private assertContained(path: string): void {
    const absolute = resolve(path);
    // reject root escape and user path traversal
    if (absolute !== this.root && !absolute.startsWith(`${this.root}${sep}`)) {
      throw new DiagnosticStoreError(503, "Diagnostic storage path is invalid");
    }
  }

  // root ownership gate path
  private gateFile(): string {
    return join(this.root, ".owner-acquire");
  }

  // root owner record path
  private ownerFile(): string {
    return join(this.root, ".owner");
  }

  // generation control path
  private controlFile(): string {
    return join(this.root, "control.json");
  }

  // generation container path
  private generationsDirectory(): string {
    return join(this.root, "generations");
  }

  // one generation path
  private generationDirectory(generation: string): string {
    return join(this.generationsDirectory(), generation);
  }

  // one generation index path
  private indexFile(generation: string): string {
    return join(this.generationDirectory(generation), "index.json");
  }

  // state snapshot directory path
  private statesDirectory(generation: string): string {
    return join(this.generationDirectory(generation), "states");
  }

  // one state snapshot path
  private stateFile(generation: string, snapshotId: string): string {
    return join(this.statesDirectory(generation), `${snapshotId}.json`);
  }

  // run container path
  private runsDirectory(generation: string): string {
    return join(this.generationDirectory(generation), "runs");
  }

  // one run directory path
  private runDirectory(generation: string, runId: string): string {
    return join(this.runsDirectory(generation), runId);
  }

  // manifest directory path
  private manifestDirectory(generation: string, runId: string): string {
    return join(this.runDirectory(generation, runId), "manifests");
  }

  // one immutable manifest path
  private manifestFile(
    generation: string,
    runId: string,
    snapshotId: string
  ): string {
    return join(
      this.manifestDirectory(generation, runId),
      `${snapshotId}.json`
    );
  }

  // artifact directory path
  private artifactDirectory(generation: string, runId: string): string {
    return join(this.runDirectory(generation, runId), "artifacts");
  }

  // one opaque artifact path
  private artifactFile(
    generation: string,
    runId: string,
    artifactId: string
  ): string {
    return join(this.artifactDirectory(generation, runId), artifactId);
  }

  // reset trash container path
  private resetTrashDirectory(): string {
    return join(this.root, "reset-trash");
  }

  // one authorized reset trash path
  private resetIntentDirectory(intentId: string): string {
    return join(this.resetTrashDirectory(), intentId);
  }

  // stale metadata quarantine path
  private quarantineDirectory(): string {
    return join(this.root, "quarantine");
  }
}
