import {
  NOTIFICATION_PATHS,
  NOTIFICATION_PROOF_LIFETIME_MS,
  type NotificationChallengeResponse,
  type NotificationInstallationResponse,
  type NotificationReadyInstallation,
  type NotificationTripHint,
  type NotificationTripResponse,
} from "shared/contracts/notifications";
import {
  isNotificationCapability,
  parseNotificationTripHint,
} from "shared/lib/notificationContracts";

import type {
  NotificationAdapter,
  NotificationDeviceState,
  NotificationStorage,
} from "./notificationAdapter";
import {
  isCurrentNotification,
  isReadyNotification,
  NotificationApiError,
  type NotificationRequest,
} from "./notificationApi";
import {
  acceptNotificationSetupReceipt,
  commitNotificationProof,
  reconcileNotificationProof,
  recordNotificationInstallation,
} from "./notificationSetup";

type PushReadiness =
  | "checking"
  | "prompt"
  | "denied"
  | "unsupported"
  | "pending"
  | "ready"
  | "paused"
  | "unavailable"
  | "device_limit";

export interface NotificationSnapshot {
  status: PushReadiness;
  accountReady: boolean;
  accountStatus?: PushReadiness;
  stoppedTripKey?: string;
  trip?: NotificationDeviceState["trip"];
}

interface NotificationAuth {
  subject: string;
  token(): Promise<string | undefined>;
}

interface AccountScope {
  installationId: string;
  revision: number;
  subject: string;
  expectedUnboundRevision?: number;
}

// pair older local receipts with the installation snapshot stored alongside them
const accountScope = (
  state: NotificationDeviceState
): AccountScope | undefined => {
  const { pendingDetach, binding, bindingAttempt, ready } = state;
  const initialBind =
    bindingAttempt?.wasUnbound === false ? undefined : bindingAttempt;
  const installationId =
    pendingDetach?.installationId ??
    binding?.installationId ??
    initialBind?.installationId ??
    ready?.installationId;
  const subject =
    pendingDetach?.subject ?? binding?.subject ?? initialBind?.subject;
  const revision =
    pendingDetach?.revision ??
    binding?.revision ??
    (initialBind && initialBind.expectedRevision + 1);
  const expectedUnboundRevision =
    pendingDetach?.expectedUnboundRevision ??
    (binding ? undefined : initialBind?.expectedRevision);
  return installationId && subject && revision
    ? { installationId, subject, revision, expectedUnboundRevision }
    : undefined;
};

// compare the immutable row and the particular account attachment
const sameAccountScope = (
  left: AccountScope | undefined,
  right: AccountScope
): boolean =>
  left?.installationId === right.installationId &&
  left.revision === right.revision &&
  left.subject === right.subject &&
  left.expectedUnboundRevision === right.expectedUnboundRevision;

// treat network loss as pending custody for automatic exits
const isOffline = (): boolean =>
  typeof navigator !== "undefined" && navigator.onLine === false;

export const initialNotificationSnapshot: NotificationSnapshot = {
  status: "checking",
  accountReady: false,
};

// create a capability independently from the provider target and proof
const newCapability = (): string =>
  btoa(String.fromCharCode(...crypto.getRandomValues(new Uint8Array(32))))
    .replaceAll("+", "-")
    .replaceAll("/", "_")
    .replaceAll("=", "");

// generate a standard v4 attempt id in native webviews without randomUUID
const newAttemptId = (): string => {
  const bytes = crypto.getRandomValues(new Uint8Array(16));
  bytes[6] = (bytes[6] & 0x0f) | 0x40;
  bytes[8] = (bytes[8] & 0x3f) | 0x80;
  const hex = Array.from(bytes, (byte) =>
    byte.toString(16).padStart(2, "0")
  ).join("");
  return [
    hex.slice(0, 8),
    hex.slice(8, 12),
    hex.slice(12, 16),
    hex.slice(16, 20),
    hex.slice(20),
  ].join("-");
};

// expose only known readiness reasons
const readinessFor = (error: unknown): PushReadiness =>
  error instanceof NotificationApiError &&
  (error.kind === "paused" || error.kind === "device_limit")
    ? error.kind
    : "unavailable";

// use issuance only to suppress a previously logged-out local session
const freshAfterExit = (token: string, cutoff: number): boolean => {
  try {
    const claims = JSON.parse(
      atob(token.split(".")[1].replaceAll("-", "+").replaceAll("_", "/"))
    ) as { iat?: number };
    return Number(claims.iat) * 1000 > cutoff;
  } catch {
    return false;
  }
};

// serialize browser account mutations across open application windows
const browserExclusive = <T>(action: () => Promise<T>): Promise<T> =>
  typeof navigator !== "undefined" && navigator.locks
    ? navigator.locks.request("ferry-notification-mutations", action)
    : action();

// retain no user coordinates in subscription state or requests
export const notificationTripKey = (hint: NotificationTripHint): string =>
  [
    hint.vesselId,
    hint.departureTerminalId,
    hint.arrivalTerminalId,
    hint.departedAt,
  ].join(":");

// own setup, account revisions and one temporary trip for this installation
export const createNotificationRuntime = ({
  adapter,
  storage,
  api,
  publish,
  openUrl,
  currentSubject,
}: {
  adapter: NotificationAdapter;
  storage: NotificationStorage;
  api: NotificationRequest;
  publish(snapshot: NotificationSnapshot): void;
  openUrl(value: unknown): void;
  currentSubject?(): Promise<string | null | undefined>;
}) => {
  let serial: Promise<unknown> = Promise.resolve();
  let auth: NotificationAuth | null | undefined;
  let exitingSubject: string | undefined;
  let receiver: Promise<() => void> | undefined;
  let refreshPending: Promise<void> | undefined;
  let snapshot = initialNotificationSnapshot;
  let accountFailure: PushReadiness | undefined;
  let refreshAgain = false;

  // share one ordered mutation queue; proof receipt commits independently
  const run = <T>(action: () => Promise<T>): Promise<T> => {
    const next = serial.then(() =>
      adapter.platform === "web" ? browserExclusive(action) : action()
    );
    serial = next.catch(() => undefined);
    return next;
  };

  // publish committed readiness and suppress expired local trip state
  const report = (
    status: PushReadiness,
    state?: NotificationDeviceState | null
  ): void => {
    const trip = state?.trip;
    snapshot = {
      status,
      accountStatus: accountFailure,
      stoppedTripKey:
        state?.stoppedTrip && state.stoppedTrip.expiresAtMs > Date.now()
          ? state.stoppedTrip.key
          : undefined,
      accountReady:
        status === "ready" &&
        Boolean(
          state?.ready?.accountBound &&
          state.binding &&
          state.binding.subject === auth?.subject &&
          (state.binding.installationId ?? state.ready.installationId) ===
            state.ready.installationId &&
          state.binding.revision === state.ready.bindingRevision &&
          !state.pendingDetach
        ),
      ...((status === "ready" ||
        (state?.ready?.status === "target-rejected" &&
          isCurrentNotification(state.ready))) &&
      trip &&
      trip.expiresAtMs > Date.now()
        ? { trip }
        : {}),
    };
    publish(snapshot);
  };

  // reconcile only exact server-observed generations after an ambiguous mutation
  const installation = async (
    state: NotificationDeviceState
  ): Promise<NotificationInstallationResponse> => {
    const result = await api<NotificationInstallationResponse>(
      "GET",
      NOTIFICATION_PATHS.installation,
      state.capability
    );
    if (result?.status === "unregistered" || isCurrentNotification(result)) {
      return result;
    }
    throw new NotificationApiError(503, "unavailable");
  };

  // persist custody before requesting any automatic or voluntary detach
  const stageDetach = async (
    state: NotificationDeviceState,
    scope: AccountScope,
    stillCurrent: () => boolean
  ): Promise<NotificationDeviceState | null> => {
    const updated = await storage.update((value) =>
      value?.capability === state.capability &&
      sameAccountScope(accountScope(value), scope) &&
      stillCurrent()
        ? {
            ...value,
            blockedSubject: scope.subject,
            blockedAtMs: value.pendingDetach ? value.blockedAtMs : Date.now(),
            pendingDetach: scope,
          }
        : value
    );
    return updated?.capability === state.capability &&
      updated.pendingDetach &&
      sameAccountScope(accountScope(updated), scope)
      ? updated
      : null;
  };

  // reconcile a subject mismatch only after checking the shared auth session
  const stageAuthMismatch = async (state: NotificationDeviceState) => {
    const desired = auth;
    const scope = accountScope(state);
    // leave unresolved auth and an existing exit to the current owner
    if (
      !scope ||
      state.pendingDetach ||
      desired === undefined ||
      scope.subject === desired?.subject
    ) {
      return state;
    }
    const subject = await currentSubject?.().catch(() => undefined);
    // stale windows may still report their prior react auth state
    if (
      subject === undefined ||
      subject !== (desired?.subject ?? null) ||
      auth !== desired
    ) {
      return state;
    }
    return (await stageDetach(state, scope, () => auth === desired)) ?? state;
  };

  // clear only the local receipt for the exact removal that settled
  const settleDetach = async (
    state: NotificationDeviceState,
    ready?: NotificationInstallationResponse
  ): Promise<void> => {
    const scope = accountScope(state);
    // custody without an exact receipt cannot authorize removal
    if (!scope || !state.pendingDetach) {
      throw new NotificationApiError(409, "conflict");
    }
    // choose only the staged binding or its original empty revision
    const detachRevision = (
      observed: NotificationInstallationResponse
    ): number | undefined => {
      // a replacement or superseding binding is outside this exit
      if (
        !isCurrentNotification(observed) ||
        observed.installationId !== scope.installationId
      ) {
        return undefined;
      }
      const expected = observed.accountBound
        ? scope.revision
        : scope.expectedUnboundRevision;
      return observed.bindingRevision === expected ? expected : undefined;
    };
    let revision = detachRevision(ready ?? (await installation(state)));
    // the old bind may win the empty revision fence once
    for (let attempt = 0; revision !== undefined; attempt++) {
      // retry only a proven transition from empty to the originally staged binding
      try {
        await api<void>(
          "DELETE",
          NOTIFICATION_PATHS.account,
          state.capability,
          {
            expectedInstallationId: scope.installationId,
            expectedBindingRevision: revision,
          }
        );
        break;
      } catch (error) {
        const observed = await installation(state).catch(() => null);
        const next = observed ? detachRevision(observed) : undefined;
        // a lost response needs definitive settlement or the exact raced binding
        if (
          !observed ||
          (next !== undefined &&
            (attempt ||
              revision !== scope.expectedUnboundRevision ||
              next !== scope.revision))
        ) {
          throw error;
        }
        revision = next;
      }
    }
    await storage.update((value) =>
      value?.capability === state.capability &&
      value.pendingDetach &&
      sameAccountScope(accountScope(value), scope)
        ? {
            ...value,
            binding: undefined,
            bindingAttempt: undefined,
            pendingDetach: undefined,
            ready:
              value.ready?.installationId === scope.installationId
                ? { ...value.ready, accountBound: false }
                : value.ready,
          }
        : value
    );
  };

  // avoid stale account transfer and capture the exact receipt before continuing
  const syncAccount = async (
    state: NotificationDeviceState,
    ready: NotificationReadyInstallation
  ): Promise<void> => {
    const desired = auth;
    // auth is still loading on first launch
    if (desired === undefined) {
      return;
    }
    const scope = accountScope(state);
    const prior =
      scope?.installationId === ready.installationId
        ? scope.subject
        : undefined;
    // a stale tab cannot transfer another account's observed association
    if (
      state.pendingDetach ||
      (prior &&
        prior !== desired?.subject &&
        (ready.accountBound || state.bindingAttempt))
    ) {
      return;
    }
    // retain exact version after a successful bind whose response was lost
    if (
      ready.accountBound &&
      state.bindingAttempt &&
      prior &&
      prior === desired?.subject &&
      scope?.revision === ready.bindingRevision
    ) {
      await storage.update((value) =>
        value?.capability === state.capability &&
        !value.pendingDetach &&
        sameAccountScope(accountScope(value), scope)
          ? {
              ...value,
              binding: {
                installationId: ready.installationId,
                subject: prior,
                revision: ready.bindingRevision,
              },
              bindingAttempt: undefined,
            }
          : value
      );
      return;
    }
    // a verified account link is independent of whether rules are saved
    if (
      !desired ||
      exitingSubject ||
      (ready.accountBound &&
        state.binding &&
        scope?.revision === ready.bindingRevision)
    ) {
      return;
    }
    // validate the local session before any silent token refresh can change it
    if (
      currentSubject &&
      (await currentSubject().catch(() => undefined)) !== desired.subject
    ) {
      return;
    }
    const token = await desired.token().catch(() => undefined);
    // do not start a new bind after sign-out during token refresh
    if (
      !token ||
      auth !== desired ||
      exitingSubject ||
      (currentSubject &&
        (await currentSubject().catch(() => undefined)) !== desired.subject)
    ) {
      return;
    }
    // a new session must have newer credentials than the recorded logout
    if (
      state.blockedSubject === desired.subject &&
      !freshAfterExit(token, state.blockedAtMs ?? Infinity)
    ) {
      return;
    }
    const bindingAttempt = {
      installationId: ready.installationId,
      subject: desired.subject,
      expectedRevision: ready.bindingRevision,
      wasUnbound: !ready.accountBound,
    };
    const starting = await storage.update((value) =>
      value?.capability === state.capability &&
      value.ready?.installationId === ready.installationId &&
      value.ready.bindingRevision === ready.bindingRevision &&
      !value.pendingDetach &&
      auth === desired &&
      !exitingSubject
        ? {
            ...value,
            bindingAttempt,
          }
        : value
    );
    // keep a racing detach or replacement from admitting a stale bind
    if (
      starting?.bindingAttempt !== bindingAttempt ||
      auth !== desired ||
      exitingSubject
    ) {
      return;
    }
    const result = await api<NotificationReadyInstallation>(
      "PUT",
      NOTIFICATION_PATHS.account,
      state.capability,
      {
        expectedInstallationId: ready.installationId,
        expectedBindingRevision: ready.bindingRevision,
      },
      token
    );
    // persist the committed version even if auth changed during the request
    if (
      !isReadyNotification(result) ||
      !result.accountBound ||
      result.installationId !== ready.installationId
    ) {
      throw new NotificationApiError(503, "unavailable");
    }
    await storage.update((value) =>
      value?.capability === state.capability &&
      value.ready?.installationId === ready.installationId &&
      value.bindingAttempt?.installationId === bindingAttempt.installationId &&
      value.bindingAttempt.expectedRevision ===
        bindingAttempt.expectedRevision &&
      value.bindingAttempt.subject === bindingAttempt.subject
        ? {
            ...value,
            ready: result,
            binding: {
              installationId: result.installationId,
              subject: desired.subject,
              revision: result.bindingRevision,
            },
            bindingAttempt: undefined,
          }
        : value
    );
  };

  // refresh verified devices or persist the next proof before asking the server
  const synchronize = async (): Promise<void> => {
    const permission = await adapter.permission();
    if (permission !== "granted") {
      report(permission);
      // clear a previously enabled remote target after local permission is withdrawn
      if (permission !== "unsupported") {
        let state = await storage.read();
        if (state?.ready || state?.attempt) {
          const current = await installation(state);
          state = await reconcileNotificationProof(
            storage,
            state,
            current,
            api
          );
          // permission revocation cannot borrow a newer installation generation
          if (
            isCurrentNotification(current) &&
            (current.installationId !== state.ready?.installationId ||
              current.tokenRevision !== state.ready.tokenRevision)
          ) {
            return;
          }
          // revoke only the exact locally confirmed destination
          if (isCurrentNotification(current)) {
            await api<void>(
              "DELETE",
              NOTIFICATION_PATHS.installation,
              state.capability,
              {
                expectedInstallationId: current.installationId,
                expectedTokenRevision: current.tokenRevision,
              }
            );
          }
          const { capability, ready, attempt } = state;
          await storage.update((value) =>
            value?.capability === capability &&
            value.ready?.installationId === ready?.installationId &&
            value.ready?.tokenRevision === ready?.tokenRevision &&
            value.attempt?.attemptId === attempt?.attemptId
              ? null
              : value
          );
        }
      }
      return;
    }
    // attach the receiver before any proof can be delivered
    receiver ??= adapter
      .listen({
        receipt: (data) => {
          acceptNotificationSetupReceipt(storage, data, api)
            .then((committed) => {
              if (committed) {
                refresh();
              }
            })
            .catch(() => undefined);
        },
        targetChanged: () => {
          refresh();
        },
        openUrl,
        resume: () => {
          refresh();
        },
      })
      .catch((error) => {
        receiver = undefined;
        throw error;
      });
    await receiver;
    let state = await storage.update((value) =>
      value && isNotificationCapability(value.capability)
        ? value
        : { capability: newCapability() }
    );
    if (!state) {
      throw new NotificationApiError(503, "unavailable");
    }
    state = await stageAuthMismatch(state);
    // leave offline account detachment pending without calling the server
    if (state.pendingDetach && isOffline()) {
      accountFailure = "unavailable";
      report(isReadyNotification(state.ready) ? "ready" : "unavailable", state);
      return;
    }
    const now = Date.now();
    // expired local trip identity has no use on later launches
    if (
      (state.trip && state.trip.expiresAtMs <= now) ||
      (state.stoppedTrip && state.stoppedTrip.expiresAtMs <= now)
    ) {
      state =
        (await storage.update((value) =>
          value
            ? {
                ...value,
                trip:
                  value.trip && value.trip.expiresAtMs > now
                    ? value.trip
                    : undefined,
                stoppedTrip:
                  value.stoppedTrip && value.stoppedTrip.expiresAtMs > now
                    ? value.stoppedTrip
                    : undefined,
              }
            : value
        )) ?? state;
    }
    let ready = await installation(state);
    state = await reconcileNotificationProof(storage, state, ready, api);
    // retain a rejected generation and its local receipts for a proved rotation
    if (ready.status === "target-rejected") {
      const rejected = ready;
      const { capability, ready: previous } = state;
      state =
        (await storage.update((value) =>
          value?.capability === capability &&
          value.ready?.installationId === previous?.installationId &&
          value.ready?.tokenRevision === previous?.tokenRevision &&
          (!value.ready ||
            (value.ready.installationId === rejected.installationId &&
              value.ready.tokenRevision <= rejected.tokenRevision))
            ? recordNotificationInstallation(value, rejected)
            : value
        )) ?? state;
    }
    if (state.pendingDetach) {
      // a pending account detach is independent of anonymous trip eligibility
      try {
        await settleDetach(state, ready);
      } catch (error) {
        accountFailure = readinessFor(error);
        report(
          isReadyNotification(state.ready) ? "ready" : "unavailable",
          state
        );
        return;
      }
      state = (await storage.read()) ?? state;
      ready = await installation(state);
    }
    const reportedTarget = await adapter.target();
    const priorAttempt = state.attempt;
    // finish the live replacement proof before replacing its local custody
    const recovery =
      ready.status === "target-rejected" &&
      priorAttempt &&
      priorAttempt.target !== state.target &&
      priorAttempt.expectedTokenRevision === ready.tokenRevision &&
      (priorAttempt.expectedInstallationId ?? state.ready?.installationId) ===
        ready.installationId &&
      (priorAttempt.unsent?.retryAtMs ?? priorAttempt.expiresAtMs) > Date.now()
        ? priorAttempt
        : undefined;
    const target = recovery?.target ?? reportedTarget;
    if (!target) {
      report("pending", state);
      return;
    }
    // retain any pending replacement proof while the sdk still reports the rejected target
    if (ready.status === "target-rejected" && state.target === target) {
      report("unavailable", state);
      return;
    }
    if (
      isReadyNotification(ready) &&
      state.target === target &&
      !state.attempt &&
      state.ready?.installationId === ready.installationId
    ) {
      const renewInMs = ready.accountBound
        ? 89 * 24 * 60 * 60_000
        : 23 * 60 * 60_000;
      if (ready.expiresAtMs - Date.now() < renewInMs) {
        ready = await api<NotificationReadyInstallation>(
          "PUT",
          NOTIFICATION_PATHS.installation,
          state.capability,
          {
            expectedInstallationId: ready.installationId,
            expectedTokenRevision: ready.tokenRevision,
            target,
          }
        );
      }
      if (
        !isReadyNotification(ready) ||
        ready.installationId !== state.ready.installationId
      ) {
        throw new NotificationApiError(503, "unavailable");
      }
      const committed = ready;
      const { capability } = state;
      state =
        (await storage.update((value) =>
          value?.capability === capability &&
          value.ready?.installationId === committed.installationId &&
          !value.attempt
            ? recordNotificationInstallation(value, committed)
            : value
        )) ?? state;
      if (!state.pendingDetach) {
        accountFailure = undefined;
      }
      await syncAccount(state, committed).catch((error) => {
        accountFailure = readinessFor(error);
      });
      report("ready", await storage.read());
      return;
    }
    const { capability } = state;
    const current = isCurrentNotification(ready) ? ready : undefined;
    const expectedInstallationId = current?.installationId;
    const expectedTokenRevision = current?.tokenRevision;
    const updated = await storage.update((value) => {
      if (!value || value.capability !== capability) {
        return value;
      }
      if (
        value.attempt &&
        value.attempt.target === target &&
        (value.attempt.expectedInstallationId ??
          (value.attempt.expectedTokenRevision
            ? value.ready?.installationId
            : undefined)) === expectedInstallationId &&
        value.attempt.expectedTokenRevision === expectedTokenRevision &&
        (value.attempt.unsent?.retryAtMs ?? value.attempt.expiresAtMs) >
          Date.now()
      ) {
        return value;
      }
      return {
        ...value,
        attempt: {
          attemptId: newAttemptId(),
          target,
          expiresAtMs: Date.now() + NOTIFICATION_PROOF_LIFETIME_MS,
          expectedInstallationId,
          expectedTokenRevision,
        },
      };
    });
    const attempt = updated?.attempt;
    if (!attempt) {
      return;
    }
    // retain a definite unsent disposition through the original cooldown
    if (attempt.unsent) {
      report(attempt.unsent.status, updated);
      return;
    }
    report("pending", updated);
    if (!attempt.started) {
      // retry ambiguous requests only with their original attempt id
      const response = await api<NotificationChallengeResponse>(
        "POST",
        NOTIFICATION_PATHS.registrationChallenge,
        capability,
        {
          attemptId: attempt.attemptId,
          target,
          platform: adapter.platform,
          ...(expectedInstallationId && expectedTokenRevision
            ? { expectedInstallationId, expectedTokenRevision }
            : {}),
        }
      ).catch(async (error: unknown) => {
        const unsent =
          error instanceof NotificationApiError && error.proofNotSubmitted;
        // ambiguous failures cannot mark an attempt definitively unsent
        if (!unsent) {
          throw error;
        }
        const saved = await storage.update((value) =>
          value?.capability === capability &&
          value.attempt?.attemptId === attempt.attemptId
            ? { ...value, attempt: { ...value.attempt, unsent } }
            : value
        );
        // a concurrently confirmed proof takes precedence
        if (saved?.attempt?.attemptId === attempt.attemptId) {
          report(unsent.status, saved);
        }
        return null;
      });
      if (isReadyNotification(response)) {
        await commitNotificationProof(
          storage,
          capability,
          attempt.attemptId,
          response
        );
      } else if (
        response?.status === "pending" &&
        response.attemptId === attempt.attemptId
      ) {
        await storage.update((value) =>
          value?.capability === capability &&
          value.attempt?.attemptId === attempt.attemptId
            ? { ...value, attempt: { ...value.attempt, started: true } }
            : value
        );
      } else if (response !== null) {
        // only an exact accepted or ambiguous challenge can stay pending
        throw new NotificationApiError(503, "unavailable");
      }
    }
    const final = await storage.read();
    if (
      final?.target === target &&
      isReadyNotification(final.ready) &&
      !final.attempt
    ) {
      accountFailure = undefined;
      await syncAccount(final, final.ready).catch((error) => {
        accountFailure = readinessFor(error);
      });
      report("ready", await storage.read());
    }
  };

  // coalesce wake events without rolling back newer committed readiness
  const refresh = (): Promise<void> => {
    if (refreshPending) {
      refreshAgain = true;
      return refreshPending;
    }
    refreshPending = run(synchronize)
      .catch((error) => {
        report(readinessFor(error));
      })
      .finally(() => {
        refreshPending = undefined;
        if (refreshAgain) {
          refreshAgain = false;
          refresh();
        }
      });
    return refreshPending;
  };

  // wait through any already-sent bind before voluntary local auth clear
  const detach = (subject?: string, forced = false): Promise<void> => {
    const requestedOwner = subject ?? (forced ? undefined : auth?.subject);
    exitingSubject = requestedOwner;
    return run(async () => {
      const state = await storage.read();
      const scope = state && accountScope(state);
      // only a local receipt for this owner can be detached
      if (
        !state ||
        !scope ||
        (requestedOwner && scope.subject !== requestedOwner) ||
        (!requestedOwner && auth !== null)
      ) {
        return;
      }
      const staged = requestedOwner
        ? await stageDetach(state, scope, () => true)
        : await stageAuthMismatch(state);
      // a subjectless callback needs a definite shared sign-out or existing custody
      if (!staged?.pendingDetach || (forced && isOffline())) {
        return;
      }
      try {
        await settleDetach(staged);
      } catch (error) {
        // forced auth loss retries when the device is reachable
        if (!forced) {
          throw error;
        }
      }
    });
  };

  return {
    // accept only current auth context for future binding decisions
    setAuth: (next: NotificationAuth | null | undefined) => {
      // preserve the distinction between loading and a definite sign-out
      if (auth === next || (auth && next && auth.subject === next.subject)) {
        return;
      }
      const previous = auth;
      auth = next;
      // a new known login after same-window sign-out is an explicit new session
      if (previous === null && next) {
        run(async () => {
          const confirmed =
            !currentSubject ||
            (await currentSubject().catch(() => undefined)) === next.subject;
          // a stale tab cannot reset another window's logout guard
          if (!confirmed) {
            return;
          }
          await storage.update((value) =>
            auth === next &&
            value?.blockedSubject === next.subject &&
            !value.pendingDetach
              ? { ...value, blockedSubject: undefined, blockedAtMs: undefined }
              : value
          );
        }).catch(() => undefined);
      }
      if (next?.subject !== exitingSubject) {
        exitingSubject = undefined;
      }
      refresh();
    },
    refresh,
    detach,
    requestPermission: async (): Promise<boolean> => {
      const granted = (await adapter.requestPermission()) === "granted";
      refresh();
      return granted;
    },
    // only publish continued notifications after the server accepts the trip
    enrollTrip: (
      input: NotificationTripHint
    ): Promise<NotificationTripResponse | undefined> =>
      run(async () => {
        const request = parseNotificationTripHint(input);
        const state = await storage.read();
        if (
          !request ||
          !state ||
          !isReadyNotification(state.ready) ||
          state.attempt ||
          (await adapter.permission()) !== "granted"
        ) {
          return undefined;
        }
        const key = notificationTripKey(request);
        if (
          state.stoppedTrip?.key === key &&
          state.stoppedTrip.expiresAtMs > Date.now()
        ) {
          return undefined;
        }
        if (state.trip?.key === key && state.trip.expiresAtMs > Date.now()) {
          return state.trip;
        }
        const trip = await api<NotificationTripResponse>(
          "PUT",
          NOTIFICATION_PATHS.currentTrip,
          state.capability,
          { ...request, expectedInstallationId: state.ready.installationId }
        );
        if (
          trip?.status !== "active" ||
          typeof trip.tripId !== "string" ||
          trip.expiresAtMs <= Date.now()
        ) {
          return undefined;
        }
        const saved = await storage.update((value) =>
          value?.capability === state.capability &&
          value.ready?.installationId === state.ready?.installationId
            ? { ...value, trip: { ...trip, key } }
            : value
        );
        if (saved?.trip?.tripId !== trip.tripId) {
          return undefined;
        }
        report("ready", saved);
        return trip;
      }),
    // stop only the matching trip and preserve account notification rules
    stopTrip: (id: string): Promise<void> =>
      run(async () => {
        const state = await storage.read();
        if (!state || state.trip?.tripId !== id) {
          return;
        }
        const { key, expiresAtMs } = state.trip;
        await api<void>(
          "DELETE",
          NOTIFICATION_PATHS.currentTrip,
          state.capability,
          { tripId: id }
        );
        const saved = await storage.update((value) =>
          value?.capability === state.capability &&
          value.trip?.tripId === id &&
          value.ready?.installationId === state.ready?.installationId
            ? { ...value, trip: undefined, stoppedTrip: { key, expiresAtMs } }
            : value
        );
        report(snapshot.status, saved);
      }),
  };
};
