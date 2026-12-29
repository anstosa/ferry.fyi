import { setTimeout as wait } from "node:timers/promises";

import { Op } from "sequelize";
import { NOTIFICATION_REGISTRATION_PROOF_TYPE } from "shared/contracts/notifications";

import { getNotificationAuthorization } from "~/services/notifications/providerAuthorization";
import type { AccountPush } from "~/services/notifications/recipients";

import { type FirebaseRequest, openFirebaseRequest } from "./firebaseTransport";
import { createPushMessage } from "./pushMessage";

const MAX_ATTEMPTS = 5;
const MAX_QUEUE_SIZE = 128;
const MAX_PRIORITY_BURST = 4;

export type PushSendResult =
  | { providerSubmission: "accepted" }
  | { providerSubmission: "unknown"; reason: "unavailable" }
  | {
      providerSubmission: "not-submitted";
      reason: "failed" | "paused" | "unavailable";
    };

export type PhysicalPushResult =
  | PushSendResult
  | {
      providerSubmission: "not-submitted";
      reason: "paused" | "unavailable";
      beforeTransport: "deferred" | "ineligible";
    }
  | { providerSubmission: "retry"; refreshAuthorization: boolean }
  | { providerSubmission: "rejected-target" };

interface RegistrationProof {
  attemptId: string;
  capabilityDigest: string;
  expiresAt: Date;
  nonce: string;
  providerProject: string;
  target: string;
}

type PushWork =
  | AccountPush
  | { kind: "proof"; proof: RegistrationProof }
  | { kind: "intent"; intentId: string; stillOwned: () => boolean };

type PushTurn = <T>(attempt: () => Promise<T>) => Promise<T>;

interface QueuedTurn {
  run: () => Promise<void>;
  urgent: boolean;
}

const pushQueue: QueuedTurn[] = [];
let draining = false;
let reservedPushes = 0;

// represent an attempt that could not reach provider acceptance
const resultFor = (
  reason: "failed" | "paused" | "unavailable"
): PushSendResult => ({ providerSubmission: "not-submitted", reason });

// an interrupted physical request may have reached the provider
const unknownResult = (): PushSendResult => ({
  providerSubmission: "unknown",
  reason: "unavailable",
});

// preserve work when a local or pre-wire refusal has not sent a request
const beforeTransport = (
  reason: "paused" | "unavailable" = "unavailable",
  disposition: "deferred" | "ineligible" = "deferred"
): PhysicalPushResult => ({
  providerSubmission: "not-submitted",
  reason,
  beforeTransport: disposition,
});

// recognize only an explicit fcm target-specific permanent rejection
const rejectsTarget = (error: unknown): boolean => {
  const details = (error as { error?: { details?: unknown[] } } | null)?.error
    ?.details;
  return (
    Array.isArray(details) &&
    details.some((item) => {
      const detail = item as { "@type"?: unknown; errorCode?: unknown } | null;
      return (
        detail?.["@type"] ===
          "type.googleapis.com/google.firebase.fcm.v1.FcmError" &&
        (detail.errorCode === "UNREGISTERED" ||
          detail.errorCode === "SENDER_ID_MISMATCH")
      );
    })
  );
};

// prepare tls without acquiring application custody or writing a request
export const openPushConnection = (
  providerProject: string,
  expiresAt: Date,
  authorization: string
): FirebaseRequest | undefined => {
  // invalid request construction cannot submit anything
  try {
    return openFirebaseRequest(
      new URL(
        `https://fcm.googleapis.com/v1/projects/${providerProject}/messages:send`
      ),
      authorization,
      expiresAt
    );
  } catch {
    return undefined;
  }
};

// take account or proof custody after tls is ready
const withPushConnection = async (
  providerProject: string,
  expiresAt: Date,
  authorization: string,
  use: (connection: FirebaseRequest) => Promise<PhysicalPushResult>
): Promise<PhysicalPushResult> => {
  const connection = openPushConnection(
    providerProject,
    expiresAt,
    authorization
  );
  // keep connection and custody errors distinct from ambiguous submissions
  try {
    // never run admission for a failed or unverified connection
    if (!connection || !(await connection.ready)) {
      return beforeTransport();
    }
    return await use(connection);
  } catch {
    return connection?.started() ? unknownResult() : beforeTransport();
  } finally {
    connection?.close();
  }
};

// apply uncached pause and ownership after tls and immediately before the write
export const submitConnectedPush = async (
  connection: FirebaseRequest,
  expiresAt: Date,
  message: (ttlSeconds: number, expiry: Date) => object,
  stillOwned: () => boolean = () => true,
  readPhaseAuthority?: () => Promise<{
    paused: boolean;
    expiresAt: Date | null;
  }>
): Promise<PhysicalPushResult> => {
  // avoid reading policy for work that already lost ownership
  if (!stillOwned()) {
    return beforeTransport();
  }
  // fail closed if the shared policy cannot be verified
  try {
    const { getNotificationPolicy } =
      await import("~/lib/admin/notificationPolicy");
    // suppress paused attempts and retries
    if ((await getNotificationPolicy()).paused) {
      return beforeTransport("paused");
    }
    // phase authority includes current pause and exact scope in the same read
    if (readPhaseAuthority) {
      const phase = await readPhaseAuthority();
      // a pause committed during the earlier lookup still defers this attempt
      if (phase.paused) {
        return beforeTransport("paused");
      }
      // an invalidated crossing or revoked origin cannot use this turn
      if (!phase.expiresAt) {
        return beforeTransport("unavailable", "ineligible");
      }
      expiresAt = new Date(
        Math.min(expiresAt.getTime(), phase.expiresAt.getTime())
      );
    }
  } catch {
    return beforeTransport();
  }
  // retry serialization once if it crosses a whole ttl second
  let body: string | undefined;
  for (let pass = 0; pass < 2; pass += 1) {
    const ttl = Math.floor((expiresAt.getTime() - Date.now()) / 1000);
    // a phase with no remaining provider lifetime cannot use the turn
    if (ttl < 1) {
      return beforeTransport("unavailable", "ineligible");
    }
    const payload = JSON.stringify({ message: message(ttl, expiresAt) });
    // check owner and expiry in the same synchronous path as the write
    if (!stillOwned()) {
      return beforeTransport();
    }
    // keep the rounded relative ttl inside the effective deadline
    if (Date.now() + ttl * 1000 <= expiresAt.getTime()) {
      body = payload;
      break;
    }
  }
  // leave transport untouched if serialization cannot preserve the deadline
  if (body === undefined) {
    return beforeTransport();
  }
  const response = await connection.send(body, expiresAt);
  // a lost connected socket can fail before or after the write
  if ("failure" in response) {
    return response.failure === "unknown" ? unknownResult() : beforeTransport();
  }
  // inspect only fcm responses able to identify a permanent destination error
  if (response.status === 403 || response.status === 404) {
    return rejectsTarget(response.providerError)
      ? { providerSubmission: "rejected-target" }
      : resultFor("failed");
  }
  // retry only known rejections with no provider acceptance
  if ([401, 429, 503].includes(response.status)) {
    return {
      providerSubmission: "retry",
      refreshAuthorization: response.status === 401,
    };
  }
  // upstream gateway failures may follow a lost accepted submission
  if (response.status >= 500) {
    return unknownResult();
  }
  return response.status >= 200 && response.status < 300
    ? { providerSubmission: "accepted" }
    : resultFor("failed");
};

// compose a fixed setup message with a remaining provider lifetime
const registrationProofMessage = (
  proof: RegistrationProof,
  ttlSeconds: number
) => {
  const title = "Set up Ferry FYI notifications";
  const body =
    "Ferry FYI is verifying that this device can receive notifications.";
  return {
    android: { priority: "high", ttl: `${ttlSeconds}s` },
    apns: {
      headers: {
        "apns-expiration": String(Math.floor(proof.expiresAt.getTime() / 1000)),
      },
    },
    data: {
      attemptId: proof.attemptId,
      body,
      nonce: proof.nonce,
      title,
      type: NOTIFICATION_REGISTRATION_PROOF_TYPE,
      url: "/",
    },
    notification: { body, title },
    token: proof.target,
    webpush: { headers: { TTL: String(ttlSeconds) } },
  };
};

// hold the pending proof only through one provider attempt
const submitRegistrationProofAttempt = async (
  proof: RegistrationProof,
  authorization: string
): Promise<PhysicalPushResult> => {
  const {
    isCurrentInstallation,
    notificationDigest,
    notificationProject,
    withLockedInstallations,
  } = await import("~/services/notifications/installations");
  const { NotificationRegistrationChallenge } =
    await import("~/models/Notifications");
  // reject unusable provider configuration before locking installation state
  if (proof.providerProject !== notificationProject()) {
    return resultFor("unavailable");
  }
  const targetWhere = {
    providerProject: proof.providerProject,
    target: proof.target,
    targetKind: "fcm-token",
  };
  return withPushConnection(
    proof.providerProject,
    proof.expiresAt,
    authorization,
    // acquire exact proof custody only after the verified connection is ready
    (connection) =>
      withLockedInstallations(
        {
          [Op.or]: [{ capabilityDigest: proof.capabilityDigest }, targetWhere],
        },
        async (rows, transaction) => {
          const now = new Date();
          const installation = rows.find(
            (row) => row.capabilityDigest === proof.capabilityDigest
          );
          // recheck destination quarantine under the same lock as account and phase sends
          if (
            rows.some(
              (row) =>
                row.target === proof.target &&
                isCurrentInstallation(row, now) &&
                row.targetRejectedAt !== null
            )
          ) {
            return resultFor("unavailable");
          }
          const pending = await NotificationRegistrationChallenge.findOne({
            lock: transaction.LOCK.UPDATE,
            logging: false,
            transaction,
            where: {
              capabilityDigest: proof.capabilityDigest,
              consumedAt: null,
              failure: null,
              expiresAt: { [Op.eq]: proof.expiresAt, [Op.gt]: now },
              id: proof.attemptId,
              nonceDigest: notificationDigest(proof.nonce),
              providerProject: proof.providerProject,
              target: proof.target,
            },
          });
          // do not submit expired, replaced or consumed work
          if (!pending) {
            return resultFor("unavailable");
          }
          // exclude work for a changed verification or destination revision
          if (
            pending.installationId
              ? !isCurrentInstallation(installation, now) ||
                installation.id !== pending.installationId ||
                installation.tokenRevision !== pending.expectedTokenRevision
              : isCurrentInstallation(installation, now)
          ) {
            return resultFor("unavailable");
          }
          return submitConnectedPush(connection, proof.expiresAt, (ttl) =>
            registrationProofMessage(proof, ttl)
          );
        }
      )
  );
};

// hold exact current destination and account authorization through one request
const submitAccountAttempt = async (
  work: AccountPush,
  authorization: string
): Promise<PhysicalPushResult> => {
  const {
    isReadyInstallation,
    notificationProject,
    rejectInstallationTarget,
    withLockedInstallations,
  } = await import("~/services/notifications/installations");
  const { isAccountPushAuthorized } =
    await import("~/services/notifications/recipients");
  const project = notificationProject();
  // avoid connecting when the account has no current provider or owner
  if (!project || (work.stillOwned && !work.stillOwned())) {
    return beforeTransport();
  }
  return withPushConnection(
    project,
    work.expiresAt,
    authorization,
    // read the current consent and verified device once tls is ready
    (connection) =>
      withLockedInstallations(
        { id: work.installationId },
        async ([device], transaction) => {
          const now = new Date();
          // require the same verified binding and destination revision
          if (
            !isReadyInstallation(device, now) ||
            device.subject !== work.subject ||
            device.tokenRevision !== work.tokenRevision ||
            device.bindingRevision !== work.bindingRevision ||
            work.expiresAt <= now ||
            !(await isAccountPushAuthorized(
              work.subject,
              work.scope,
              transaction
            ))
          ) {
            return resultFor("unavailable");
          }
          const expiresAt = new Date(
            Math.min(work.expiresAt.getTime(), device.expiresAt.getTime())
          );
          const result = await submitConnectedPush(
            connection,
            expiresAt,
            (ttl, deadline) =>
              createPushMessage(work.data, device.target, ttl, deadline),
            work.stillOwned
          );
          // this locked row is still the exact target just rejected by fcm
          if (result.providerSubmission === "rejected-target") {
            await rejectInstallationTarget(device, transaction);
          }
          return result;
        }
      )
  );
};

// retry definitive rejections through the complete custody gate
const submitPush = async (
  work: PushWork,
  turn: PushTurn
): Promise<PushSendResult> => {
  // durable jobs own their database retry and expiry transitions
  if (work.kind === "intent") {
    const { deliverNotificationIntent } =
      await import("../services/notifications/delivery");
    return turn(() =>
      deliverNotificationIntent(
        work.intentId,
        getNotificationAuthorization,
        work.stillOwned
      )
    );
  }
  const expiresAt =
    work.kind === "proof" ? work.proof.expiresAt : work.expiresAt;
  let refreshed = false;
  let refresh = false;
  // bound the physical attempts and provider backoff
  for (let attempt = 0; attempt < MAX_ATTEMPTS; attempt += 1) {
    // abandon queued scheduler work and retries when its owner leaves
    if (
      expiresAt.getTime() <= Date.now() ||
      (work.kind === "account" && work.stillOwned && !work.stillOwned())
    ) {
      return resultFor("unavailable");
    }
    const authorization = await getNotificationAuthorization(refresh);
    // there is no physical request without oauth
    if (!authorization) {
      return resultFor("unavailable");
    }
    const result = await turn(() =>
      work.kind === "proof"
        ? submitRegistrationProofAttempt(work.proof, authorization)
        : submitAccountAttempt(work, authorization)
    );
    // a known bad destination is definitive failure
    if (result.providerSubmission === "rejected-target") {
      return resultFor("failed");
    }
    // ambiguity and all terminal outcomes stop retries
    if (result.providerSubmission !== "retry") {
      return "beforeTransport" in result ? resultFor(result.reason) : result;
    }
    refresh = result.refreshAuthorization;
    // allow one oauth refresh for this send
    if ((refresh && refreshed) || attempt + 1 === MAX_ATTEMPTS) {
      break;
    }
    refreshed ||= refresh;
    // shutdown aborts retry waits without interrupting admitted transport
    await wait(
      Math.min(250 * 2 ** attempt, expiresAt.getTime() - Date.now()),
      undefined,
      {
        signal: work.kind === "account" ? work.stillOwned?.signal : undefined,
      }
    ).catch(() => undefined);
  }
  return resultFor("failed");
};

// preserve aggregate dashboard reporting without recipient identifiers
const recordStatus = async (result: PushSendResult): Promise<void> => {
  const { notificationFinished } =
    await import("~/lib/admin/notificationStatus");
  await notificationFinished(
    result.providerSubmission === "not-submitted"
      ? result.reason
      : result.providerSubmission
  );
};

// serialize actual provider requests from every producer
const trySend = async (): Promise<void> => {
  // the current drainer owns pending work
  if (draining) {
    return;
  }
  draining = true;
  try {
    let priorityTurns = 0;
    // consume work added before or during this drain
    while (pushQueue.length > 0) {
      // keep deadlines moving without starving an ordinary turn
      const favorUrgent = priorityTurns < MAX_PRIORITY_BURST;
      const priority = pushQueue.findIndex(
        ({ urgent }) => urgent === favorUrgent
      );
      const [queued] = pushQueue.splice(Math.max(0, priority), 1);
      // the queue may have emptied before the next read
      if (!queued) {
        continue;
      }
      priorityTurns = queued.urgent
        ? Math.min(priorityTurns + 1, MAX_PRIORITY_BURST)
        : 0;
      await queued.run();
    }
  } finally {
    draining = false;
  }
};

// give one attempt a turn and return its result without retaining backoff
const queueTurn = <T>(urgent: boolean, attempt: () => Promise<T>): Promise<T> =>
  new Promise((resolve, reject) => {
    pushQueue.push({
      urgent,
      // settle errors on the caller's promise while keeping the drainer live
      run: async () => {
        try {
          resolve(await attempt());
        } catch (error) {
          reject(error);
        }
      },
    });
    trySend().catch(() => undefined);
  });

// account for one bounded logical send across all of its physical turns
const enqueuePush = async (work: PushWork): Promise<PushSendResult> => {
  // keep sleeping retries within the same global capacity
  if (reservedPushes >= MAX_QUEUE_SIZE) {
    return resultFor("unavailable");
  }
  reservedPushes += 1;
  let started = false;
  // move the aggregate once, even for work refused before a transport turn
  const markStarted = async () => {
    // retries already own the same logical receipt
    if (started) {
      return;
    }
    started = true;
    await import("~/lib/admin/notificationStatus")
      .then(({ notificationDequeued }) => notificationDequeued())
      .catch(() => undefined);
  };
  try {
    await import("~/lib/admin/notificationStatus")
      .then(({ notificationQueued }) => notificationQueued())
      .catch(() => undefined);
    const result = await submitPush(work, (attempt) =>
      queueTurn(work.kind === "intent", async () => {
        await markStarted();
        return attempt();
      })
    ).catch(() => unknownResult());
    await markStarted();
    await recordStatus(result).catch(() => undefined);
    return result;
  } finally {
    reservedPushes -= 1;
  }
};

// submit a typed account delivery to the common final boundary
export const sendPush = async (work: AccountPush): Promise<PushSendResult> => {
  await work.stillOwned?.beforeAccountSend?.();
  return enqueuePush(work);
};

// enqueue only the fixed user visible setup proof
export const sendNotificationRegistrationProof = (
  proof: RegistrationProof
): Promise<PushSendResult> => enqueuePush({ kind: "proof", proof });

// enqueue a reference rather than a resolved destination or a composed intent
export const sendStagedNotificationIntent = (
  intentId: string,
  stillOwned: () => boolean
): Promise<PushSendResult> =>
  enqueuePush({ kind: "intent", intentId, stillOwned });
