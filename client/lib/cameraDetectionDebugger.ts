export const CAMERA_DETECTION_DEBUGGER_PATH =
  "/dev/camera-detection/benchmarks";
export const CAMERA_DETECTION_DEBUGGER_TOKEN_KEY =
  "ferry-fyi-dev-camera-detection-access-token";
const CAMERA_DETECTION_DEBUGGER_AUTHORIZATION_PARAM =
  "authorizeCameraDetectionDebugger";
export const CAMERA_DETECTION_DEBUGGER_AUTHORIZATION_REFRESHED_KEY =
  "ferry-fyi-dev-camera-detection-authorization-refreshed";
export const CAMERA_DETECTION_DEBUGGER_AUTHORIZATION_ATTEMPT_KEY =
  "ferry-fyi-dev-camera-detection-authorization-attempted";
export const CAMERA_DETECTION_DEBUGGER_INTERACTIVE_ATTEMPT_KEY =
  "ferry-fyi-dev-camera-detection-interactive-attempt";
export const CAMERA_DETECTION_DEBUGGER_RECOVERY_KEY =
  "ferry-fyi-dev-camera-detection-recovery";
export const CAMERA_DETECTION_DEBUGGER_RECOVERY_TTL_MS = 15 * 60 * 1000;

// bounded debugger mode routes
const cameraDetectionDebuggerPaths = {
  ai: "/dev/camera-detection/ai",
  benchmarks: CAMERA_DETECTION_DEBUGGER_PATH,
  capture: "/dev/camera-detection/capture",
  editor: "/dev/camera-detection/editor",
} as const;

export type CameraDetectionDebuggerMode =
  keyof typeof cameraDetectionDebuggerPaths;

export interface CameraDetectionDebuggerRecovery {
  createdAt: number;
  mode: CameraDetectionDebuggerMode;
  nonce: string;
  pendingSave?: {
    body: string;
    path: string;
  };
  returnPath: string;
  version: 1;
  workspace: Record<string, unknown>;
}

interface CameraDetectionDebuggerAuthorizationTarget {
  authorizationPath: string;
  interactiveAttemptId: string;
  refreshedMarker: string;
  returnPath: string;
}

// debugger authorization contracts
type AccessTokenProvider = () => Promise<string>;
type DebuggerNavigator = (path: string) => void;

const recoveryKeys = [
  "createdAt",
  "mode",
  "nonce",
  "returnPath",
  "version",
  "workspace",
];
const recoveryKeysWithSave = [...recoveryKeys, "pendingSave"];
const pendingSaveKeys = ["body", "path"];

// perform a full-page debugger navigation
const navigateToDebugger: DebuggerNavigator = (path) =>
  window.location.assign(path);

// identify one plain recovery object
const isRecord = (value: unknown): value is Record<string, unknown> =>
  typeof value === "object" && value !== null && !Array.isArray(value);

// identify one supported debugger mode
const isCameraDetectionDebuggerMode = (
  value: unknown
): value is CameraDetectionDebuggerMode =>
  typeof value === "string" &&
  Object.keys(cameraDetectionDebuggerPaths).some(
    (candidate) => candidate === value
  );

// require an exact object key contract
const hasExactKeys = (
  value: Record<string, unknown>,
  expectedKeys: string[]
): boolean => {
  const actualKeys = Object.keys(value);
  return (
    actualKeys.length === expectedKeys.length &&
    actualKeys.every((key) => expectedKeys.includes(key))
  );
};

// validate a pending write without interpreting its payload
const isPendingSave = (
  value: unknown
): value is CameraDetectionDebuggerRecovery["pendingSave"] => {
  // pending write shape guard
  if (!isRecord(value) || !hasExactKeys(value, pendingSaveKeys)) {
    return false;
  }
  return typeof value.body === "string" && typeof value.path === "string";
};

// validate one mode-specific same-origin return path
const isDebuggerReturnPath = (
  returnPath: string,
  mode: CameraDetectionDebuggerMode
): boolean => {
  // path-only boundary
  if (
    !returnPath.startsWith("/") ||
    returnPath.startsWith("//") ||
    returnPath.includes("\\")
  ) {
    return false;
  }
  let parsed: URL;
  try {
    parsed = new URL(returnPath, "https://ferry-fyi.invalid");
  } catch {
    return false;
  }
  const allowedPaths =
    mode === "benchmarks"
      ? [cameraDetectionDebuggerPaths.benchmarks, "/dev/camera-detection"]
      : [cameraDetectionDebuggerPaths[mode]];
  return (
    parsed.origin === "https://ferry-fyi.invalid" &&
    allowedPaths.includes(parsed.pathname)
  );
};

// parse one strict recovery envelope
const parseCameraDetectionDebuggerRecovery = (
  serializedRecovery: string | null | undefined,
  mode: CameraDetectionDebuggerMode,
  now: number
): CameraDetectionDebuggerRecovery | null => {
  // missing recovery guard
  if (!serializedRecovery) {
    return null;
  }
  let value: unknown;
  try {
    value = JSON.parse(serializedRecovery);
  } catch {
    return null;
  }
  // envelope shape guard
  if (!isRecord(value)) {
    return null;
  }
  const hasPendingSave = Object.prototype.hasOwnProperty.call(
    value,
    "pendingSave"
  );
  const expectedKeys = hasPendingSave ? recoveryKeysWithSave : recoveryKeys;
  // exact envelope guard
  if (!hasExactKeys(value, expectedKeys)) {
    return null;
  }
  // fixed header guard
  if (
    value.version !== 1 ||
    typeof value.createdAt !== "number" ||
    !Number.isFinite(value.createdAt) ||
    value.createdAt <= 0 ||
    value.createdAt > now ||
    value.mode !== mode ||
    !isCameraDetectionDebuggerMode(value.mode) ||
    typeof value.nonce !== "string" ||
    value.nonce.length === 0 ||
    typeof value.returnPath !== "string" ||
    !isRecord(value.workspace) ||
    !isDebuggerReturnPath(value.returnPath, mode)
  ) {
    return null;
  }
  // optional pending write guard
  if (hasPendingSave && !isPendingSave(value.pendingSave)) {
    return null;
  }
  return value as unknown as CameraDetectionDebuggerRecovery;
};

// resolve a bounded authorization handoff
export const resolveCameraDetectionDebuggerAuthorization = (
  search: string,
  serializedRecovery?: string | null,
  now = Date.now()
): CameraDetectionDebuggerAuthorizationTarget | null => {
  const mode = new URLSearchParams(search).get(
    CAMERA_DETECTION_DEBUGGER_AUTHORIZATION_PARAM
  );
  // missing debugger mode guard
  if (!isCameraDetectionDebuggerMode(mode)) {
    return null;
  }
  const recovery = parseCameraDetectionDebuggerRecovery(
    serializedRecovery,
    mode,
    now
  );
  const recoveryIsFresh =
    recovery !== null &&
    now - recovery.createdAt <= CAMERA_DETECTION_DEBUGGER_RECOVERY_TTL_MS;
  return {
    authorizationPath: `/?${CAMERA_DETECTION_DEBUGGER_AUTHORIZATION_PARAM}=${mode}`,
    interactiveAttemptId: recovery?.nonce ?? `legacy:${mode}`,
    refreshedMarker: recoveryIsFresh ? recovery.nonce : "true",
    returnPath: recovery?.returnPath ?? cameraDetectionDebuggerPaths[mode],
  };
};

// clear persisted debugger authorization
export const clearCameraDetectionDebuggerAuthorization = (): void => {
  sessionStorage.removeItem(CAMERA_DETECTION_DEBUGGER_TOKEN_KEY);
  sessionStorage.removeItem(
    CAMERA_DETECTION_DEBUGGER_AUTHORIZATION_ATTEMPT_KEY
  );
  sessionStorage.removeItem(
    CAMERA_DETECTION_DEBUGGER_AUTHORIZATION_REFRESHED_KEY
  );
  sessionStorage.removeItem(CAMERA_DETECTION_DEBUGGER_INTERACTIVE_ATTEMPT_KEY);
  sessionStorage.removeItem(CAMERA_DETECTION_DEBUGGER_RECOVERY_KEY);
};

// resolve a bounded authorization return route
export const getCameraDetectionDebuggerAuthorizationReturnPath = (
  search: string,
  serializedRecovery?: string | null
): string | null =>
  resolveCameraDetectionDebuggerAuthorization(search, serializedRecovery)
    ?.returnPath ?? null;

// authorize and open the detector
export const openCameraDetectionDebugger = async (
  getAccessToken: AccessTokenProvider,
  navigate: DebuggerNavigator = navigateToDebugger
): Promise<void> => {
  clearCameraDetectionDebuggerAuthorization();
  const accessToken = await getAccessToken();
  // missing owner token guard
  if (!accessToken.trim()) {
    throw new Error("Camera detector authorization returned no access token");
  }
  sessionStorage.setItem(CAMERA_DETECTION_DEBUGGER_TOKEN_KEY, accessToken);
  navigate(CAMERA_DETECTION_DEBUGGER_PATH);
};
