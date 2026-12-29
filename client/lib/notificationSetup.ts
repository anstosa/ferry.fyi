import {
  NOTIFICATION_PATHS,
  NOTIFICATION_REGISTRATION_PROOF_TYPE,
  type NotificationInstallationResponse,
  type NotificationReadyInstallation,
} from "shared/contracts/notifications";
import { parseNotificationConfirmRequest } from "shared/lib/notificationContracts";

import type {
  NotificationDeviceState,
  NotificationStorage,
} from "./notificationAdapter";
import {
  isReadyNotification,
  type NotificationRequest,
  requestBrowserNotification,
} from "./notificationApi";

// recognize only the fixed provider proof envelope
export const notificationProof = (data: unknown) => {
  const payload = data as {
    type?: unknown;
    attemptId?: unknown;
    nonce?: unknown;
  } | null;
  // ordinary deliveries cannot become setup confirmations
  if (payload?.type !== NOTIFICATION_REGISTRATION_PROOF_TYPE) {
    return null;
  }
  return parseNotificationConfirmRequest({
    attemptId: payload.attemptId,
    nonce: payload.nonce,
  });
};

// discard receipts that could only belong to the replaced installation
export const recordNotificationInstallation = (
  state: NotificationDeviceState,
  ready: NonNullable<NotificationDeviceState["ready"]>
): NotificationDeviceState => {
  // older receipts were implicitly scoped to the stored ready row
  if (state.ready && state.ready.installationId !== ready.installationId) {
    return {
      ...state,
      ready,
      binding: undefined,
      bindingAttempt: undefined,
      pendingDetach: undefined,
      trip: undefined,
    };
  }
  return { ...state, ready };
};

// accept a rotation only on its original generation after the revision advances
const matchesProof = (
  state: NotificationDeviceState,
  ready: unknown
): ready is NotificationReadyInstallation => {
  const { attempt } = state;
  return Boolean(
    attempt &&
    !attempt.unsent &&
    isReadyNotification(ready) &&
    ready.tokenRevision === (attempt.expectedTokenRevision ?? 0) + 1 &&
    (attempt.expectedTokenRevision === undefined ||
      (attempt.expectedInstallationId ?? state.ready?.installationId) ===
        ready.installationId)
  );
};

// commit a verified receipt only for the still-current local attempt
export const commitNotificationProof = (
  storage: NotificationStorage,
  capability: string,
  attemptId: string,
  ready: NotificationReadyInstallation
) =>
  storage.update((current) => {
    // late responses cannot replace a newer registration or local scope
    if (
      !current ||
      current.capability !== capability ||
      current.attempt?.attemptId !== attemptId ||
      !matchesProof(current, ready)
    ) {
      return current;
    }
    return {
      ...recordNotificationInstallation(current, ready),
      target: current.attempt.target,
      attempt: undefined,
    };
  });

// recover a confirmed receipt only by rechecking the candidate target on its row
export const reconcileNotificationProof = async (
  storage: NotificationStorage,
  state: NotificationDeviceState,
  observed: NotificationInstallationResponse,
  api: NotificationRequest
): Promise<NotificationDeviceState> => {
  const { attempt } = state;
  // a revision alone does not establish which target was verified
  if (!attempt || !matchesProof(state, observed)) {
    return state;
  }
  const checked = await api<NotificationReadyInstallation>(
    "PUT",
    NOTIFICATION_PATHS.installation,
    state.capability,
    {
      expectedInstallationId: observed.installationId,
      expectedTokenRevision: observed.tokenRevision,
      target: attempt.target,
    }
  ).catch(() => null);
  // avoid assigning a replacement row to an older setup attempt
  if (
    !matchesProof(state, checked) ||
    checked.installationId !== observed.installationId
  ) {
    return state;
  }
  return (
    (await commitNotificationProof(
      storage,
      state.capability,
      attempt.attemptId,
      checked
    )) ?? state
  );
};

// confirm a worker or native receipt without exposing or retaining the nonce
export const acceptNotificationSetupReceipt = async (
  storage: NotificationStorage,
  data: unknown,
  api: NotificationRequest = requestBrowserNotification
): Promise<boolean> => {
  const receipt = notificationProof(data);
  // do not read device identifiers for ordinary notifications
  if (!receipt) {
    return false;
  }
  const state = await storage.read();
  // only the initiator can acknowledge this short-lived nonce
  if (
    !state ||
    state.attempt?.attemptId !== receipt.attemptId ||
    state.attempt.unsent ||
    state.attempt.expiresAtMs <= Date.now()
  ) {
    return false;
  }
  const ready = await api<NotificationReadyInstallation>(
    "POST",
    NOTIFICATION_PATHS.confirm,
    state.capability,
    receipt
  ).catch(() => null);
  // keep the proof nonce in this handler while checking a lost response
  if (!matchesProof(state, ready)) {
    const observed = await api<NotificationInstallationResponse>(
      "GET",
      NOTIFICATION_PATHS.installation,
      state.capability
    ).catch(() => null);
    const recovered =
      observed &&
      (await reconcileNotificationProof(storage, state, observed, api));
    return Boolean(
      recovered && !recovered.attempt && isReadyNotification(recovered.ready)
    );
  }
  const committed = await commitNotificationProof(
    storage,
    state.capability,
    receipt.attemptId,
    ready
  );
  return Boolean(
    committed?.ready?.installationId === ready.installationId &&
    committed.ready.tokenRevision === ready.tokenRevision &&
    !committed.attempt
  );
};
