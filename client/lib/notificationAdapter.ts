import type {
  NotificationInstallationResponse,
  NotificationPlatform,
  NotificationTripResponse,
} from "shared/contracts/notifications";

export type NotificationAccess =
  "granted" | "denied" | "prompt" | "unsupported";

export interface NotificationAdapter {
  platform: NotificationPlatform;
  permission(): Promise<NotificationAccess>;
  requestPermission(): Promise<NotificationAccess>;
  target(): Promise<string | undefined>;
  listen(handlers: {
    receipt(data: unknown): void;
    targetChanged(): void;
    openUrl(value: unknown): void;
    resume(): void;
  }): Promise<() => void>;
}

export interface NotificationDeviceState {
  capability: string;
  attempt?: {
    attemptId: string;
    target: string;
    expiresAtMs: number;
    expectedInstallationId?: string;
    expectedTokenRevision?: number;
    started?: boolean;
    unsent?: { status: "paused" | "unavailable"; retryAtMs: number };
  };
  ready?: Exclude<NotificationInstallationResponse, { status: "unregistered" }>;
  target?: string;
  binding?: { installationId?: string; subject: string; revision: number };
  bindingAttempt?: {
    installationId?: string;
    subject: string;
    expectedRevision: number;
    wasUnbound?: boolean;
  };
  pendingDetach?: {
    installationId?: string;
    subject?: string;
    revision: number;
    expectedUnboundRevision?: number;
  };
  blockedSubject?: string;
  blockedAtMs?: number;
  stoppedTrip?: { key: string; expiresAtMs: number };
  trip?: NotificationTripResponse & { key: string };
}

export interface NotificationStorage {
  read(): Promise<NotificationDeviceState | null>;
  update(
    change: (
      current: NotificationDeviceState | null
    ) => NotificationDeviceState | null
  ): Promise<NotificationDeviceState | null>;
}

// remove the legacy persisted nonce without replacing any installation receipts
export const withoutStoredProofNonce = (
  state: NotificationDeviceState | null
): NotificationDeviceState | null => {
  // only older attempts carry the extra field
  if (!state?.attempt || !("receiptNonce" in state.attempt)) {
    return state;
  }
  const attempt = { ...state.attempt } as typeof state.attempt & {
    receiptNonce?: unknown;
  };
  delete attempt.receiptNonce;
  return { ...state, attempt };
};
