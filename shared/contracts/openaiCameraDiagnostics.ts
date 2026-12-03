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
