export const NOTIFICATION_CAPABILITY_HEADER = "x-ferry-notification-capability";
export const NOTIFICATION_MAX_BODY_BYTES = 8192;
export const NOTIFICATION_TARGET_MAX_LENGTH = 2048;
export const NOTIFICATION_ACCOUNT_DEVICE_LIMIT = 20;
export const NOTIFICATION_PROOF_LIFETIME_MS = 2 * 60 * 1000;
export const NOTIFICATION_ANONYMOUS_IDLE_MS = 24 * 60 * 60 * 1000;
export const NOTIFICATION_ACCOUNT_IDLE_MS = 90 * NOTIFICATION_ANONYMOUS_IDLE_MS;
export const NOTIFICATION_TRIP_MAX_LIFETIME_MS = 4 * 60 * 60 * 1000;
export const NOTIFICATION_REGISTRATION_PROOF_TYPE =
  "notification-registration-proof";

export const NOTIFICATION_PATHS = {
  account: "/api/notifications/account",
  confirm: "/api/notifications/registration-challenges/confirm",
  currentTrip: "/api/notifications/current-trip",
  installation: "/api/notifications/installation",
  registrationChallenge: "/api/notifications/registration-challenges",
} as const;

export type NotificationPlatform = "web" | "android" | "ios";
export type NotificationTargetKind = "fcm-token";
export type NotificationTripState = "active" | "arrived";
export type NotificationCrossingPhase = "prepare-disembark" | "arrived";

export interface NotificationChallengeRequest {
  attemptId: string;
  expectedInstallationId?: string;
  expectedTokenRevision?: number;
  platform: NotificationPlatform;
  target: string;
}

export type NotificationChallengeResponse =
  { attemptId: string; status: "pending" } | NotificationReadyInstallation;

/** The independently delivered nonce appears in this request and setup push. */
export interface NotificationConfirmRequest {
  attemptId: string;
  nonce: string;
}

export interface NotificationTokenRevisionRequest {
  expectedInstallationId: string;
  expectedTokenRevision: number;
}

export interface NotificationRefreshRequest
  // share the installation revision guard
  extends NotificationTokenRevisionRequest {
  target: string;
}

export interface NotificationBindingRequest {
  expectedInstallationId: string;
  expectedBindingRevision: number;
}

export interface NotificationReadyInstallation {
  accountBound: boolean;
  bindingRevision: number;
  expiresAtMs: number;
  installationId: string;
  status: "ready";
  tokenRevision: number;
}

export type NotificationInstallationResponse =
  | NotificationReadyInstallation
  | {
      accountBound: boolean;
      bindingRevision: number;
      expiresAtMs: number;
      installationId: string;
      status: "target-rejected";
      tokenRevision: number;
    }
  | { status: "unregistered" };

/** Public vessel identity hints only. The server resolves the crossing. */
export interface NotificationTripHint {
  arrivalTerminalId: string;
  departedAt: number;
  departureTerminalId: string;
  vesselId: string;
}

export interface NotificationTripRequest extends NotificationTripHint {
  expectedInstallationId: string;
}

export interface NotificationTripStopRequest {
  tripId: string;
}

export interface NotificationTripResponse {
  expiresAtMs: number;
  status: "active";
  tripId: string;
}

export type NotificationRequestError =
  | "conflict"
  | "device_limit"
  | "invalid_request"
  | "not_found"
  | "paused"
  | "rate_limited"
  | "trip_unavailable"
  | "unauthorized"
  | "unavailable";

export interface NotificationErrorResponse {
  error: NotificationRequestError;
}

export interface NotificationProofFailureResponse
  // preserve the shared error response
  extends NotificationErrorResponse {
  error: "paused" | "unavailable";
  proofDisposition: "not-submitted";
  retryAtMs: number;
}
