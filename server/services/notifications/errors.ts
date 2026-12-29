import type { NotificationRequestError } from "shared/contracts/notifications";

export const notificationErrorStatus: Record<NotificationRequestError, number> =
  {
    conflict: 409,
    device_limit: 409,
    invalid_request: 400,
    not_found: 404,
    paused: 503,
    rate_limited: 429,
    trip_unavailable: 409,
    unauthorized: 401,
    unavailable: 503,
  };

export class NotificationError extends Error {
  // keep private details out of route errors
  constructor(readonly error: NotificationRequestError) {
    super(error);
  }
}

export class NotificationProofFailure extends NotificationError {
  // expose only the original setup cooldown
  constructor(
    error: "paused" | "unavailable",
    readonly retryAtMs: number
  ) {
    super(error);
  }
}
