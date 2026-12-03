import { createHash } from "node:crypto";

import { getProjectedTiming } from "shared/lib/projectedTiming";

import { Schedule } from "~/models/Schedule";

import type { OpenaiCameraDeparture } from "./openaiCameraPipeline";
import {
  OPENAI_CAMERA_PROMPT,
  OPENAI_CAMERA_PROMPT_VERSION,
} from "./openaiCameraPrompt";
import type { OpenaiCameraDefinition } from "./openaiCameraTypes";

const REQUIRED_CONFIGURATION = [
  "OPENAI_CAMERA_API_KEY",
  "OPENAI_CAMERA_MODEL",
  "OPENAI_CAMERA_PREPROCESSOR_ENDPOINT",
] as const;

// invalidate stored classifications whenever actual prompt text or geometry changes
export const getOpenaiCameraInferenceKey = (
  model: string,
  detail: string,
  definitions: OpenaiCameraDefinition[],
  prompt = OPENAI_CAMERA_PROMPT
): string =>
  createHash("sha256")
    .update(
      JSON.stringify({
        model,
        detail,
        prompt,
        promptVersion: OPENAI_CAMERA_PROMPT_VERSION,
        definitions,
      })
    )
    .digest("hex");

// expose configuration readiness without returning any credential
export const getOpenaiCameraConfiguration = () => {
  const missingConfiguration: string[] = REQUIRED_CONFIGURATION.filter(
    (name) => !process.env[name]?.trim()
  );
  const enabled = process.env.OPENAI_CAMERA_ENABLED === "true";
  const detail = process.env.OPENAI_CAMERA_IMAGE_DETAIL ?? "auto";
  // fail closed for unsupported detail settings before scheduling work
  if (!["auto", "low", "high", "original"].includes(detail)) {
    missingConfiguration.push("OPENAI_CAMERA_IMAGE_DETAIL");
  }
  return {
    enabled,
    configured: missingConfiguration.length === 0,
    active: enabled && missingConfiguration.length === 0,
    missingConfiguration,
    model: process.env.OPENAI_CAMERA_MODEL?.trim() || null,
    detail,
  };
};

// use the existing server projection including delayed sailings across service-day rollover
export const getOpenaiCameraDepartures = (): OpenaiCameraDeparture[] => {
  const departures: OpenaiCameraDeparture[] = [];
  // cached schedules include any carried-over delayed departure
  for (const schedule of Object.values(Schedule.getAll())) {
    // preserve each vessel's complete schedule when projecting recovery
    for (const slot of schedule.slots) {
      const timing = getProjectedTiming({ schedule: schedule.slots, slot });
      departures.push({
        terminalId: schedule.terminalId,
        predictedDepartureAt: timing.departureTime.toMillis(),
        allowsVehicles: slot.allowsVehicles,
        isCancelled: timing.isCancelled || Boolean(slot.cancellationReason),
      });
    }
  }
  return departures;
};
