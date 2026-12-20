// describe private evidence without exposing filesystem paths or credentials
export interface OpenaiDiagnosticArtifact {
  artifactId: string;
  kind: "source" | "prepared" | "request" | "response";
  contentType: string;
  size: number;
  sha256: string;
}

// describe half-open pixel edges as left, top, right and bottom
export type OpenaiCameraPixelBounds = [
  left: number,
  top: number,
  right: number,
  bottom: number,
];

// retain fractional source-pixel coordinates from frozen annotations
export type OpenaiCameraSourcePoint = [x: number, y: number];

// tie each original-frame outline to a retained lane identity
export interface OpenaiCameraLanePolygon {
  laneId: string;
  points: OpenaiCameraSourcePoint[];
}

// retain closed pixel-square contours for one prepared-image lane mask
export interface OpenaiCameraLaneContours {
  laneId: string;
  contours: OpenaiCameraSourcePoint[][];
}

// bind the clean review display to the exact archived prepared output and source
export interface OpenaiCameraPreparedDisplay {
  sourceSha256: string;
  preparedSha256: string;
  imageBase64: string;
  width: number;
  height: number;
  laneContours: OpenaiCameraLaneContours[];
}

// describe one independently rotated component in the packed png
export interface OpenaiCameraPreparedSection {
  // bound original source pixels before masking and rotation
  sourceBounds: OpenaiCameraPixelBounds;
  // bound the final png panel including its one-pixel perimeter
  packedBounds: OpenaiCameraPixelBounds;
  // retain total counterclockwise rotation including any quarter turn
  rotationDegrees: number;
  // retain the original ordered lane subset represented by this panel
  laneIds: string[];
}

// keep each acquired image separate from provider request membership
export interface OpenaiDiagnosticImage {
  cameraId: string;
  disposition: "prepared" | "submitted" | "reused" | "skipped" | "failed";
  error: string | null;
  source?: OpenaiDiagnosticArtifact;
  prepared?: OpenaiDiagnosticArtifact;
  width?: number;
  height?: number;
  sourceWidth?: number;
  sourceHeight?: number;
  rotationDegrees?: number;
  laneIds?: string[];
  sections?: OpenaiCameraPreparedSection[];
  sourceLanePolygons?: OpenaiCameraLanePolygon[];
  sourceExcludedPolygons?: OpenaiCameraSourcePoint[][];
  preparedDisplay?: OpenaiCameraPreparedDisplay;
}

// preserve ordered attempts and exact request or sanitized response artifacts
export interface OpenaiDiagnosticAttempt {
  attemptId: string;
  kind: "initial" | "follow-up";
  cameraIds: string[];
  status:
    "preparing" | "dispatching" | "completed" | "failed" | "outcome_unknown";
  request?: OpenaiDiagnosticArtifact;
  response?: OpenaiDiagnosticArtifact;
  httpStatus?: number;
  resultsJson?: string;
  error: string | null;
}

// list small summaries independently from retained image and request bytes
export interface OpenaiDiagnosticRunSummary {
  runId: string;
  generation: string;
  startedAt: number;
  completedAt: number | null;
  status:
    | "running"
    | "completed"
    | "partial"
    | "failed"
    | "cancelled"
    | "interrupted"
    | "outcome_unknown";
  imageCount: number;
  attemptCount: number;
  error: string | null;
}

// transport derived state as inert json rather than an untyped internal object
export interface OpenaiDiagnosticRun extends OpenaiDiagnosticRunSummary {
  images: OpenaiDiagnosticImage[];
  attempts: OpenaiDiagnosticAttempt[];
  stateJson: string | null;
}

// distinguish manual readiness from the automatic scheduler enable switch
export interface OpenaiDiagnosticStatus {
  configured: boolean;
  automaticEnabled: boolean;
  model: string | null;
  detail: string;
  missingConfiguration: string[];
  storageAvailable: boolean;
  storageBytes: number;
  storageLimitBytes: number;
  activeRunId: string | null;
  generation: string | null;
  runs: OpenaiDiagnosticRunSummary[];
  nextCursor: string | null;
  error: string | null;
}

// compare a single acquired source against its saved-polygon preprocessing result
export interface OpenaiCameraCropPreview {
  cameraId: string;
  annotationDigest: string;
  savedConfigJson: string;
  source: { imageBase64: string; contentType: string };
  prepared: {
    imageBase64: string;
    width: number;
    height: number;
    sourceWidth: number;
    sourceHeight: number;
    rotationDegrees: number;
    laneIds: string[];
    sections?: OpenaiCameraPreparedSection[];
  };
}

// request either the full saved inventory or one saved production camera
export interface OpenaiDiagnosticRunRequest {
  cameraId?: string;
}

// describe what the reviewer can establish from the retained frame
export type OpenaiTrialHumanOccupancy =
  "empty" | "low" | "high" | "full" | "unreadable";

// retain human labels without accepting model predictions
export interface OpenaiTrialReviewLabel {
  laneId: string;
  humanOccupancy: OpenaiTrialHumanOccupancy;
}

// identify one exact retained frame pair and its representative run
export interface OpenaiTrialReviewIdentity {
  generation: string;
  runId: string;
  cameraId: string;
  sourceSha256: string;
  preparedSha256: string;
}

// bind one complete review to the exact retained frame pair
export interface OpenaiTrialReviewRequest extends OpenaiTrialReviewIdentity {
  labels: OpenaiTrialReviewLabel[];
}

// attach evidence times at the server boundary
export interface OpenaiTrialReviewFrame extends OpenaiTrialReviewRequest {
  runStartedAt: number;
  reviewedAt: string;
}

// expose human labels and the remaining exact pairs without model predictions
export interface OpenaiTrialReviews {
  generation: string;
  frames: OpenaiTrialReviewFrame[];
  unreviewedFrames: OpenaiTrialReviewIdentity[];
}
