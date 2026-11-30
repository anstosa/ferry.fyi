import {
  getOpenaiCameraConfiguration,
  getOpenaiCameraDepartures,
  getOpenaiCameraInferenceKey,
} from "./openaiCameraConfiguration";
export {
  getOpenaiCameraConfiguration,
  getOpenaiCameraDepartures,
  getOpenaiCameraInferenceKey,
} from "./openaiCameraConfiguration";
import { OpenaiCameraImageClient } from "./openaiCameraImages";
import { OpenaiCameraPipeline } from "./openaiCameraPipeline";
import { getOpenaiCameraDefinitions } from "./openaiCameraPlanning";
import {
  OPENAI_CAMERA_PROMPT,
  OPENAI_CAMERA_PROMPT_VERSION,
} from "./openaiCameraPrompt";
import { OpenaiCameraProvider } from "./openaiCameraProvider";
import { databaseOpenaiCameraStore } from "./openaiCameraStore";
import type { OpenaiCameraPipelineState } from "./openaiCameraTypes";

// return private cached evidence without triggering source or provider requests
export const getOpenaiCameraStatus = async () => {
  let state: OpenaiCameraPipelineState | null = null;
  let storageAvailable = true;
  try {
    state = await databaseOpenaiCameraStore.read();
  } catch {
    // deployments without the new migration remain inspectable and disabled by default
    storageAvailable = false;
  }
  return {
    ...getOpenaiCameraConfiguration(),
    prompt: OPENAI_CAMERA_PROMPT,
    promptVersion: OPENAI_CAMERA_PROMPT_VERSION,
    storageAvailable,
    state,
    // publish only reviewed camera and section metadata to the authenticated owner
    cameras: getOpenaiCameraDefinitions().map(
      ({ cameraId, terminalId, order, markerId, physicalLanes }) => ({
        cameraId,
        terminalId,
        order,
        markerId,
        physicalLanes,
      })
    ),
  };
};

// execute only through the named owner-operation lease and explicit dedicated configuration
export const refreshOpenaiCameraPipeline = async (): Promise<void> => {
  const configuration = getOpenaiCameraConfiguration();
  // never borrow another feature's key or choose an unevaluated default model
  if (!configuration.active) {
    return;
  }
  const definitions = getOpenaiCameraDefinitions();
  const client = new OpenaiCameraImageClient({
    endpoint: process.env.OPENAI_CAMERA_PREPROCESSOR_ENDPOINT!.trim(),
  });
  const provider = new OpenaiCameraProvider({
    apiKey: process.env.OPENAI_CAMERA_API_KEY!.trim(),
    model: configuration.model!,
    detail: configuration.detail as "auto" | "low" | "high" | "original",
  });
  const inferenceKey = getOpenaiCameraInferenceKey(
    configuration.model!,
    configuration.detail,
    definitions
  );
  const pipeline = new OpenaiCameraPipeline({
    definitions,
    store: databaseOpenaiCameraStore,
    inferenceKey,
    // keep raw image bytes transient and outside durable state
    prepare: (definition, signal) => client.prepare(definition, signal),
    // submit one shared prompt at a time without inline retries
    classify: (images, signal) => provider.classify(images, signal),
    getDepartures: getOpenaiCameraDepartures,
  });
  await pipeline.run();
};
