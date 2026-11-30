import type {
  CameraDetectionArea,
  CameraDetectionAreasConfig,
  CameraDetectionCameraConfig,
} from "shared/contracts/cameraDetection";
import { isObject } from "shared/lib/objects";

// validate one normalized point
const isDetectionPoint = (point: unknown): boolean =>
  Array.isArray(point) &&
  point.length === 2 &&
  point.every(
    (coordinate) =>
      typeof coordinate === "number" &&
      Number.isFinite(coordinate) &&
      coordinate >= 0 &&
      coordinate <= 1
  );

// validate one configured polygon
const isDetectionArea = (area: unknown): area is CameraDetectionArea =>
  isObject(area) &&
  typeof area.id === "string" &&
  area.id.trim().length > 0 &&
  typeof area.label === "string" &&
  area.label.trim().length > 0 &&
  typeof area.type === "string" &&
  Array.isArray(area.polygon) &&
  area.polygon.length >= 3 &&
  area.polygon.every(isDetectionPoint);

// validate one camera entry
const isDetectionCamera = (
  camera: unknown
): camera is CameraDetectionCameraConfig =>
  isObject(camera) &&
  typeof camera.terminal === "string" &&
  typeof camera.terminalId === "string" &&
  typeof camera.displayName === "string" &&
  typeof camera.title === "string" &&
  typeof camera.imageUrl === "string" &&
  typeof camera.reviewed === "boolean" &&
  typeof camera.requiresDaylightReview === "boolean" &&
  isObject(camera.frameSize) &&
  typeof camera.frameSize.width === "number" &&
  camera.frameSize.width > 0 &&
  typeof camera.frameSize.height === "number" &&
  camera.frameSize.height > 0 &&
  Array.isArray(camera.allowedAreas) &&
  camera.allowedAreas.every(isDetectionArea) &&
  Array.isArray(camera.excludedAreas) &&
  camera.excludedAreas.every(isDetectionArea) &&
  Array.isArray(camera.excludedAreaNotes) &&
  camera.excludedAreaNotes.every((note) => typeof note === "string") &&
  (typeof camera.detectionEnabled === "undefined" ||
    typeof camera.detectionEnabled === "boolean");

// validate the editable camera document
export const isCameraDetectionAreasConfig = (
  payload: unknown
): payload is CameraDetectionAreasConfig => {
  // document shape guard
  if (
    !isObject(payload) ||
    payload.schemaVersion !== 2 ||
    payload.coordinateSpace !== "normalized-image" ||
    payload.origin !== "top-left" ||
    !Array.isArray(payload.cameraIds) ||
    !payload.cameraIds.every((cameraId) => typeof cameraId === "string") ||
    !Array.isArray(payload.reviewedCameraIds) ||
    !payload.reviewedCameraIds.every(
      (cameraId) => typeof cameraId === "string"
    ) ||
    !isObject(payload.cameras)
  ) {
    return false;
  }
  // camera inventory guard
  return payload.cameraIds.every(
    (cameraId) =>
      cameraId in payload.cameras &&
      isDetectionCamera(payload.cameras[cameraId])
  );
};
