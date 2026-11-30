import type { OpenaiCameraPreparedFrame } from "./openaiCameraImages";
import {
  getOpenaiCameraSlot,
  OPENAI_CAMERA_SLOT_MS,
  OPENAI_CAMERA_VALIDATION_MS,
} from "./openaiCameraPlanning";
import {
  type OpenaiCameraDeparture,
  runOpenaiCameraRound,
  validateOpenaiCameraDefinitions,
} from "./openaiCameraRoundEngine";
import type { OpenaiCameraStore } from "./openaiCameraStore";
import type {
  OpenaiCameraDefinition,
  OpenaiCameraImageResult,
  OpenaiCameraObservation,
  OpenaiCameraPipelineState,
  OpenaiCameraPromptImage,
} from "./openaiCameraTypes";

export type { OpenaiCameraDeparture } from "./openaiCameraRoundEngine";
export { runOpenaiCameraDiagnosticRound } from "./openaiCameraRoundEngine";

export interface OpenaiCameraPipelineOptions {
  definitions: OpenaiCameraDefinition[];
  store: OpenaiCameraStore;
  inferenceKey: string;
  prepare: (
    definition: OpenaiCameraDefinition,
    signal: AbortSignal
  ) => Promise<OpenaiCameraPreparedFrame>;
  classify: (
    images: OpenaiCameraPromptImage[],
    signal: AbortSignal
  ) => Promise<OpenaiCameraImageResult[]>;
  getDepartures: () => OpenaiCameraDeparture[];
  getNow?: () => number;
}

// retain the scheduled facade while sharing the round algorithm
export class OpenaiCameraPipeline {
  private readonly options: OpenaiCameraPipelineOptions;
  private readonly now: () => number;
  private inProgress: Promise<OpenaiCameraPipelineState | null> | null = null;

  // keep every external effect injectable for offline regression tests
  constructor(options: OpenaiCameraPipelineOptions) {
    validateOpenaiCameraDefinitions(options.definitions);
    this.options = options;
    this.now = options.getNow ?? Date.now;
  }

  // collapse concurrent local invocations while the database fences restarts
  run(): Promise<OpenaiCameraPipelineState | null> {
    // share an existing invocation instead of competing prompts
    if (this.inProgress) {
      return this.inProgress;
    }
    this.inProgress = this.runScheduledRound().finally(() => {
      this.inProgress = null;
    });
    return this.inProgress;
  }

  // claim the eligible slot before entering the shared engine
  private async runScheduledRound(): Promise<OpenaiCameraPipelineState | null> {
    const slot = getOpenaiCameraSlot(this.now());
    // scheduled invocations cannot create an off-tick prompt
    if (this.now() - slot > 30_000) {
      return null;
    }
    const state = await this.options.store.beginRound(slot);
    // persistently claimed slots cannot replay after restart
    if (!state) {
      return null;
    }
    const deadline = slot + OPENAI_CAMERA_SLOT_MS - 30_000;
    const signal = AbortSignal.timeout(Math.max(1, deadline - this.now()));
    return runOpenaiCameraRound({
      ...this.options,
      state,
      slot,
      deadline,
      signal,
      save: (current) => this.options.store.save(current),
      capabilities: {
        // retain delayed carry-over and active vehicle service windows
        terminalEligible: (departures, currentSlot) =>
          departures.some(
            (departure) =>
              departure.predictedDepartureAt >=
                currentSlot - OPENAI_CAMERA_VALIDATION_MS &&
              departure.predictedDepartureAt <= currentSlot + 60 * 60_000
          ),
        // required full scans override adaptive backoff
        terminalDue: (previous, full, currentSlot) =>
          full || !previous || previous.nextCheckAt <= currentSlot,
        // retain durable once-per-slot submission fencing
        cameraEligible: (
          observation: OpenaiCameraObservation | undefined,
          currentSlot: number
        ) => observation?.lastSubmittedSlot !== currentSlot,
        // scheduled work cannot cross its claimed clock slot
        isCurrent: (current, currentSlot, currentDeadline, currentSignal) =>
          !currentSignal.aborted &&
          current < currentDeadline &&
          getOpenaiCameraSlot(current) === currentSlot,
      },
    });
  }
}
