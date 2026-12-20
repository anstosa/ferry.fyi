import { createHash } from "node:crypto";
import { readFile } from "node:fs/promises";
import path from "node:path";

import type { CameraDetectionAreasConfig } from "shared/contracts/cameraDetection";
import type {
  OpenaiCameraCropPreview,
  OpenaiDiagnosticRunRequest,
  OpenaiDiagnosticStatus,
} from "shared/contracts/openaiCameraDiagnostics";
import { isCameraDetectionAreasConfig } from "shared/lib/cameraDetectionConfig";

import {
  getOpenaiCameraConfiguration,
  getOpenaiCameraDepartures,
  getOpenaiCameraInferenceKey,
} from "./openaiCameraConfiguration";
import {
  DiagnosticStoreError,
  OpenaiCameraDiagnosticStore,
} from "./openaiCameraDiagnosticStore";
import { OpenaiCameraImageClient } from "./openaiCameraImages";
import { buildOpenaiCameraDefinitions } from "./openaiCameraPlanning";
import { OpenaiCameraProvider } from "./openaiCameraProvider";
import { runOpenaiCameraDiagnosticRound } from "./openaiCameraRoundEngine";
import type { OpenaiCameraDefinition } from "./openaiCameraTypes";
import type { BackgroundRegistry } from "./serverLifecycle";

export const OPENAI_CAMERA_ANNOTATION_FILE = path.resolve(
  __dirname,
  "../../shared/data/camera-detection-areas.json"
);

// accept only a bounded saved numeric identity and no browser-owned inputs
export const parseOpenaiDiagnosticRunRequest = (
  payload: unknown
): OpenaiDiagnosticRunRequest => {
  // preserve the existing bodyless full-inventory request
  if (payload === undefined) {
    return {};
  }
  // reject non-record json values before inspecting selector fields
  if (
    typeof payload !== "object" ||
    payload === null ||
    Array.isArray(payload)
  ) {
    throw new DiagnosticStoreError(
      422,
      "Expected an optional saved numeric camera ID only"
    );
  }
  const record = payload as Record<string, unknown>;
  const { cameraId } = record;
  // exclude urls, frames, geometry and any other client-provided fields
  if (
    Object.keys(record).some((key) => key !== "cameraId") ||
    (cameraId !== undefined &&
      (typeof cameraId !== "string" || !/^\d{1,16}$/.test(cameraId)))
  ) {
    throw new DiagnosticStoreError(
      422,
      "Expected an optional saved numeric camera ID only"
    );
  }
  return cameraId === undefined ? {} : { cameraId };
};

// reread saved geometry instead of browser drafts or module-cached json
export const readSavedOpenaiCameraConfig = async (
  file = OPENAI_CAMERA_ANNOTATION_FILE
): Promise<CameraDetectionAreasConfig> => {
  let data: unknown;
  try {
    data = JSON.parse(await readFile(file, "utf8"));
  } catch {
    throw new DiagnosticStoreError(
      422,
      "Saved camera annotations are unavailable"
    );
  }
  // reject malformed or duplicate identities before acquiring images
  if (
    !isCameraDetectionAreasConfig(data) ||
    new Set(data.cameraIds).size !== data.cameraIds.length ||
    data.cameraIds.some((id) => {
      const areas = data.cameras[id].allowedAreas;
      return new Set(areas.map((area) => area.id)).size !== areas.length;
    })
  ) {
    throw new DiagnosticStoreError(422, "Saved camera annotations are invalid");
  }
  return data;
};

// prepare one saved camera without a provider call or diagnostic history mutation
export const createOpenaiCameraCropPreview = async (
  cameraId: string,
  options: {
    annotationFile?: string;
    endpoint: string;
    fetchImpl?: typeof fetch;
    signal?: AbortSignal;
  }
): Promise<OpenaiCameraCropPreview> => {
  const config = await readSavedOpenaiCameraConfig(options.annotationFile);
  const saved = config.cameras[cameraId];
  // require an explicit saved target while allowing disabled polygons for qa
  if (!config.cameraIds.includes(cameraId) || !saved?.allowedAreas.length) {
    throw new DiagnosticStoreError(
      422,
      "This camera has no saved target polygons"
    );
  }
  const data = structuredClone(config);
  data.cameras[cameraId].reviewed = true;
  data.cameras[cameraId].detectionEnabled = true;
  const definition = buildOpenaiCameraDefinitions(data).find(
    (entry) => entry.cameraId === cameraId
  );
  // preserve a bounded failure instead of processing the full image
  if (!definition) {
    throw new DiagnosticStoreError(422, "Saved camera geometry is unavailable");
  }
  const frame = await new OpenaiCameraImageClient({
    endpoint: options.endpoint,
    fetchImpl: options.fetchImpl,
  }).prepare(definition, options.signal ?? AbortSignal.timeout(15_000));
  // never compare a newly fetched crop with a different browser frame
  if (!frame.source) {
    throw new DiagnosticStoreError(
      503,
      "Source preview evidence is unavailable"
    );
  }
  const savedConfigJson = JSON.stringify(saved);
  return {
    cameraId,
    annotationDigest: createHash("sha256")
      .update(savedConfigJson)
      .digest("hex"),
    savedConfigJson,
    source: {
      imageBase64: frame.source.bytes.toString("base64"),
      contentType: frame.source.contentType,
    },
    prepared: frame.image,
  };
};

type Configuration = ReturnType<typeof getOpenaiCameraConfiguration>;
interface DiagnosticServiceOptions {
  store: OpenaiCameraDiagnosticStore;
  background: BackgroundRegistry;
  annotationFile?: string;
  getConfiguration?: () => Configuration;
  getDepartures?: typeof getOpenaiCameraDepartures;
  createImageClient?: () => Pick<OpenaiCameraImageClient, "prepare">;
  createProvider?: (
    configuration: Configuration
  ) => Pick<OpenaiCameraProvider, "classify">;
}

// keep internal exception details and secret-bearing causes out of api evidence
const safeFailure = (error: unknown): string =>
  error instanceof DiagnosticStoreError
    ? error.message
    : "Diagnostic camera run failed";

// compose explicit manual effects without importing the live database store
export class OpenaiCameraDiagnosticsService {
  private readonly options: DiagnosticServiceOptions;
  private initialization: Promise<void> | undefined;
  private active: Promise<void> | undefined;
  private cancellation: AbortController | undefined;
  private starting = false;

  // keep every paid or filesystem boundary injectable for offline tests
  constructor(options: DiagnosticServiceOptions) {
    this.options = options;
  }

  // acquire storage ownership once for this development process
  initialize(): Promise<void> {
    this.initialization ??= this.options.store.initialize();
    return this.initialization;
  }

  // expose manual readiness independently from scheduled enablement
  async status(
    cursor?: string,
    limit?: number
  ): Promise<OpenaiDiagnosticStatus> {
    const config = (
      this.options.getConfiguration ?? getOpenaiCameraConfiguration
    )();
    const base = {
      configured: config.configured,
      automaticEnabled: config.enabled,
      model: config.model,
      detail: config.detail,
      missingConfiguration: config.missingConfiguration,
    };
    try {
      await this.initialize();
      const snapshot = await this.options.store.snapshot(cursor, limit);
      return {
        ...base,
        ...snapshot,
        storageAvailable: true,
        error: null,
      };
    } catch (error) {
      // keep malformed pagination distinct from an unavailable storage root
      if (error instanceof DiagnosticStoreError && error.status === 400) {
        throw error;
      }
      return {
        ...base,
        storageAvailable: false,
        storageBytes: 0,
        storageLimitBytes: 0,
        activeRunId: null,
        generation: null,
        runs: [],
        nextCursor: null,
        error: "Diagnostic storage is unavailable",
      };
    }
  }

  // track the entire iteration before acknowledging its durable start
  async start(
    request: OpenaiDiagnosticRunRequest = {}
  ): Promise<{ runId: string }> {
    const runRequest = parseOpenaiDiagnosticRunRequest(request);
    const config = (
      this.options.getConfiguration ?? getOpenaiCameraConfiguration
    )();
    // manual inference needs explicit configuration but not automatic enablement
    if (!config.configured) {
      throw new DiagnosticStoreError(
        412,
        "Configure the dedicated camera key, model and preprocessor first"
      );
    }
    // reject competing clicks before any asynchronous initialization
    if (this.starting) {
      throw new DiagnosticStoreError(409, "A diagnostic run is already active");
    }
    // never create an untracked promise after shutdown begins
    if (!this.options.background.canStart()) {
      throw new DiagnosticStoreError(503, "The development server is draining");
    }
    this.starting = true;
    const cancellation = new AbortController();
    this.cancellation = cancellation;
    let acknowledge!: (value: { runId: string }) => void;
    let rejectStart!: (error: Error) => void;
    const started = new Promise<{ runId: string }>((resolve, reject) => {
      acknowledge = resolve;
      rejectStart = reject;
    });
    const task = this.options.background.runAbortableTask(async (draining) => {
      try {
        const signal = AbortSignal.any([draining, cancellation.signal]);
        await this.initialize();
        signal.throwIfAborted();
        const data = await readSavedOpenaiCameraConfig(
          this.options.annotationFile
        );
        const allDefinitions = buildOpenaiCameraDefinitions(data);
        const inferenceKey = getOpenaiCameraInferenceKey(
          config.model ?? "",
          config.detail,
          allDefinitions
        );
        let definitions = allDefinitions;
        // narrow only after the production inventory digest has been computed
        if (runRequest.cameraId !== undefined) {
          const { cameraId } = runRequest;
          const saved = data.cameraIds.includes(cameraId)
            ? data.cameras[cameraId]
            : undefined;
          // reject unknown identities before image, provider or run effects
          if (!saved) {
            throw new DiagnosticStoreError(422, "Saved camera was not found");
          }
          // never override the saved production review decision
          if (saved.reviewed !== true) {
            throw new DiagnosticStoreError(422, "Saved camera is not reviewed");
          }
          // never infer against a full frame without saved target geometry
          if (!saved.allowedAreas.length) {
            throw new DiagnosticStoreError(
              422,
              "This camera has no saved target polygons"
            );
          }
          const selected = allDefinitions.find(
            (definition) => definition.cameraId === cameraId
          );
          // preserve the production enablement boundary for manual runs
          if (!selected) {
            throw new DiagnosticStoreError(
              422,
              "Saved camera is not enabled for production detection"
            );
          }
          definitions = [selected];
        }
        // make invalid configuration a pre-spend readiness failure
        if (!definitions.length) {
          throw new DiagnosticStoreError(
            422,
            "There are no enabled reviewed camera polygons"
          );
        }
        const client =
          this.options.createImageClient?.() ??
          new OpenaiCameraImageClient({
            endpoint: process.env.OPENAI_CAMERA_PREPROCESSOR_ENDPOINT ?? "",
          });
        const provider =
          this.options.createProvider?.(config) ??
          new OpenaiCameraProvider({
            apiKey: process.env.OPENAI_CAMERA_API_KEY?.trim() ?? "",
            model: config.model ?? "",
            detail: config.detail as "auto" | "low" | "high" | "original",
          });
        signal.throwIfAborted();
        const handle = await this.options.store.beginRun();
        // publish only after the background task and durable claim both exist
        acknowledge({ runId: handle.runId });
        await this.execute(
          handle,
          definitions,
          inferenceKey,
          client,
          provider,
          signal
        );
      } catch (error) {
        rejectStart(
          error instanceof DiagnosticStoreError
            ? error
            : new DiagnosticStoreError(503, "Diagnostic initialization failed")
        );
      }
    });
    this.active = task;
    // consume tracked failures without logging private provider or artifact data
    task
      .catch((error: unknown) =>
        rejectStart(new DiagnosticStoreError(503, safeFailure(error)))
      )
      .finally(() => this.clearActive());
    return await started;
  }

  // release local click ownership only after every tracked effect settles
  private clearActive(): void {
    this.active = undefined;
    this.cancellation = undefined;
    this.starting = false;
  }

  // run the same queue algorithm with independently fenced diagnostic effects
  private async execute(
    handle: Awaited<ReturnType<OpenaiCameraDiagnosticStore["beginRun"]>>,
    definitions: OpenaiCameraDefinition[],
    inferenceKey: string,
    client: Pick<OpenaiCameraImageClient, "prepare">,
    provider: Pick<OpenaiCameraProvider, "classify">,
    signal: AbortSignal
  ): Promise<void> {
    const { store } = this.options;
    const deadline = AbortSignal.timeout(270_000);
    const persistenceAbort = new AbortController();
    const effectsSignal = AbortSignal.any([
      signal,
      deadline,
      persistenceAbort.signal,
    ]);
    let persistenceFailure: unknown;
    // stop every remaining camera when private evidence cannot be retained
    const persistenceFailed = (error: unknown): never => {
      persistenceFailure = error;
      persistenceAbort.abort();
      throw error;
    };
    try {
      const state = await runOpenaiCameraDiagnosticRound({
        state: handle.state,
        definitions,
        inferenceKey,
        signal: effectsSignal,
        isCurrent: () => store.isCurrent(handle),
        getDepartures: this.options.getDepartures ?? getOpenaiCameraDepartures,
        // save observations before selecting another serial search prompt
        save: async (value) => {
          try {
            await store.saveState(handle, value);
          } catch (error) {
            persistenceFailed(error);
          }
        },
        // retain the exact acquired and prepared bytes before provider dispatch
        prepare: async (definition, requestSignal) => {
          let frame: Awaited<ReturnType<OpenaiCameraImageClient["prepare"]>>;
          try {
            frame = await client.prepare(definition, requestSignal);
          } catch (error) {
            try {
              await store.recordImage(handle, {
                cameraId: definition.cameraId,
                error: "Camera preprocessing failed",
              });
            } catch (storageError) {
              persistenceFailed(storageError);
            }
            throw error;
          }
          try {
            // incomplete evidence must stop the entire batch before spending
            if (!frame.source) {
              throw new DiagnosticStoreError(
                503,
                "Source evidence is unavailable"
              );
            }
            await store.recordImage(handle, {
              cameraId: definition.cameraId,
              source: frame.source,
              prepared: {
                bytes: Buffer.from(frame.image.imageBase64, "base64"),
                width: frame.image.width,
                height: frame.image.height,
                sourceWidth: frame.image.sourceWidth,
                sourceHeight: frame.image.sourceHeight,
                rotationDegrees: frame.image.rotationDegrees,
                laneIds: frame.image.laneIds,
                sections: frame.image.sections,
              },
            });
            return frame;
          } catch (error) {
            return persistenceFailed(error);
          }
        },
        // one initial batch and serial follow-ups share the provider byte builder
        classify: async (images, requestSignal) => {
          const attemptId = await store
            .createAttempt(
              handle,
              images.map((image) => image.cameraId)
            )
            .catch(persistenceFailed);
          try {
            const results = await provider.classify(images, requestSignal, {
              // atomically reserve response capacity and exact inputs before fetch
              beforeRequest: async (bytes) => {
                try {
                  await store.beforeRequest(handle, attemptId, bytes);
                } catch (error) {
                  persistenceFailed(error);
                }
              },
              // store only bounded credential-sanitized provider evidence
              onResponse: async (evidence, httpStatus, complete) => {
                try {
                  await store.recordResponse(
                    handle,
                    attemptId,
                    evidence,
                    httpStatus,
                    complete
                  );
                } catch (error) {
                  persistenceFailed(error);
                }
              },
            });
            await store
              .finishAttempt(handle, attemptId, JSON.stringify(results))
              .catch(persistenceFailed);
            return results;
          } catch (error) {
            await store
              .finishAttempt(handle, attemptId, undefined, safeFailure(error))
              .catch(persistenceFailed);
            throw error;
          }
        },
      });
      const deadlineError = deadline.aborted
        ? "Diagnostic round deadline exceeded"
        : undefined;
      await store.finishRun(handle, {
        state,
        cancelled: signal.aborted || deadline.aborted,
        error: persistenceFailure
          ? safeFailure(persistenceFailure)
          : deadlineError,
      });
    } catch (error) {
      // reset fences can reject finalization without restoring removed history
      if (store.isCurrent(handle)) {
        await store.finishRun(handle, {
          error: deadline.aborted
            ? "Diagnostic round deadline exceeded"
            : safeFailure(persistenceFailure ?? error),
          cancelled: signal.aborted || deadline.aborted,
        });
      }
    }
  }

  // read private history only after storage ownership has been established
  async getRun(runId: string) {
    await this.initialize();
    return await this.options.store.getRun(runId);
  }

  // resolve only manifest-listed artifacts through the store containment boundary
  async readArtifact(runId: string, artifactId: string) {
    await this.initialize();
    return await this.options.store.readArtifact(runId, artifactId);
  }

  // reset only diagnostic history and fence any abort-ignoring completion
  async reset(): Promise<{ generation: string }> {
    this.cancellation?.abort();
    await this.initialize();
    return await this.options.store.reset();
  }

  // retain root ownership until all tracked work actually settles
  async close(): Promise<void> {
    this.cancellation?.abort();
    await this.active;
    // an unused service must not create a root merely to close it
    if (this.initialization) {
      await this.options.store.close();
    }
  }
}
