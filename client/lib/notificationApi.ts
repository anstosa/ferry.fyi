import {
  NOTIFICATION_CAPABILITY_HEADER,
  NOTIFICATION_PATHS,
  NOTIFICATION_PROOF_LIFETIME_MS,
  type NotificationInstallationResponse,
  type NotificationReadyInstallation,
} from "shared/contracts/notifications";

type Route = (typeof NOTIFICATION_PATHS)[keyof typeof NOTIFICATION_PATHS];
type Method = "GET" | "PUT" | "POST" | "DELETE";

type ProofNotSubmitted = {
  status: "paused" | "unavailable";
  retryAtMs: number;
};

export class NotificationApiError extends Error {
  // retain only the bounded error kind for rider-facing feedback
  constructor(
    readonly status: number,
    readonly kind: string,
    readonly proofNotSubmitted?: ProofNotSubmitted
  ) {
    super("Notification request could not be confirmed");
  }
}

export type NotificationRequest = <T>(
  method: Method,
  route: Route,
  capability: string,
  data?: object,
  token?: string
) => Promise<T>;

// separate sensitive device requests from shared account cache and telemetry
export const notificationHeaders = (capability: string, token?: string) => ({
  [NOTIFICATION_CAPABILITY_HEADER]: capability,
  "Content-Type": "application/json",
  "Cache-Control": "no-store",
  ...(token ? { Authorization: `Bearer ${token}` } : {}),
});

// reject invalid responses without returning provider or capability details
export const notificationResponse = <T>(
  status: number,
  payload: unknown
): T => {
  const envelope = payload as { wsfStatus?: unknown; body?: unknown } | null;
  const value =
    envelope &&
    typeof envelope === "object" &&
    "wsfStatus" in envelope &&
    "body" in envelope
      ? envelope.body
      : payload;
  // reconcile a definite HTTP error by its typed code
  if (status < 200 || status >= 300) {
    const failure = value as {
      error?: unknown;
      proofDisposition?: unknown;
      retryAtMs?: unknown;
    } | null;
    const code = failure?.error;
    const retryAtMs = failure?.retryAtMs;
    const proofNotSubmitted: ProofNotSubmitted | undefined =
      status === 503 &&
      failure?.proofDisposition === "not-submitted" &&
      (code === "paused" || code === "unavailable") &&
      typeof retryAtMs === "number" &&
      Number.isSafeInteger(retryAtMs) &&
      retryAtMs > 0
        ? {
            status: code,
            retryAtMs: Math.min(
              retryAtMs,
              Date.now() + NOTIFICATION_PROOF_LIFETIME_MS
            ),
          }
        : undefined;
    throw new NotificationApiError(
      status,
      typeof code === "string" ? code : "unavailable",
      proofNotSubmitted
    );
  }
  return value as T;
};

// use same-origin requests from both an open page and a cold worker
export const requestBrowserNotification: NotificationRequest = async <T>(
  method: Method,
  route: Route,
  capability: string,
  data?: object,
  token?: string
) => {
  const response = await fetch(route, {
    method,
    headers: notificationHeaders(capability, token),
    body: data ? JSON.stringify(data) : undefined,
    cache: "no-store",
    credentials: "omit",
    redirect: "error",
    signal: AbortSignal.timeout(15_000),
  });
  const payload: unknown = await response.json().catch(() => null);
  return notificationResponse<T>(response.status, payload);
};

// recognize a live installation even when its destination needs replacement
export const isCurrentNotification = (
  value: unknown
): value is Exclude<
  NotificationInstallationResponse,
  { status: "unregistered" }
> => {
  const row = value as Partial<
    Exclude<NotificationInstallationResponse, { status: "unregistered" }>
  > | null;
  return (
    (row?.status === "ready" || row?.status === "target-rejected") &&
    typeof row.installationId === "string" &&
    row.installationId.length === 36 &&
    typeof row.accountBound === "boolean" &&
    Number.isSafeInteger(row.tokenRevision) &&
    Number(row.tokenRevision) >= 1 &&
    Number.isSafeInteger(row.bindingRevision) &&
    Number(row.bindingRevision) >= 1 &&
    Number(row.expiresAtMs) > Date.now()
  );
};

// restrict delivery readiness to an accepted destination generation
export const isReadyNotification = (
  value: unknown
): value is NotificationReadyInstallation =>
  isCurrentNotification(value) && value.status === "ready";
