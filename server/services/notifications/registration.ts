import {
  createHmac,
  randomBytes,
  randomUUID,
  timingSafeEqual,
} from "node:crypto";

import {
  Op,
  QueryTypes,
  type Transaction,
  UniqueConstraintError,
} from "sequelize";
import {
  NOTIFICATION_PROOF_LIFETIME_MS,
  type NotificationChallengeRequest,
  type NotificationChallengeResponse,
  type NotificationConfirmRequest,
  type NotificationReadyInstallation,
} from "shared/contracts/notifications";

import { db } from "~/lib/db";
import { sendNotificationRegistrationProof } from "~/lib/push";
import {
  NotificationDeliveryIntent,
  NotificationInstallation,
  NotificationRegistrationChallenge,
} from "~/models/Notifications";

import { NotificationError, NotificationProofFailure } from "./errors";
import {
  installationExpiresAt,
  isCurrentInstallation,
  nextInstallationRevision,
  notificationDigest,
  notificationProject,
  readyInstallation,
  withLockedInstallations,
} from "./installations";

const PROOF_RATE_ACTION = "notification-registration-proof";
const RATE_WINDOW_MS = 60_000;
const TARGET_KIND = "fcm-token";

// spend one fixed window permit inside the challenge transaction
const admitProofPrincipal = async (
  transaction: Transaction,
  windowStart: Date,
  principalKind: "account" | "ip",
  principalKey: string,
  limit: number
): Promise<void> => {
  const admitted = await db.query<{ count: number }>(
    `INSERT INTO "ProviderActionWindows"
       ("action", "principalKind", "principalKey", "fixedWindowStart", "count", "createdAt", "updatedAt")
     VALUES (:action, :principalKind, :principalKey, :windowStart, 1, NOW(), NOW())
     ON CONFLICT ("action", "principalKind", "principalKey", "fixedWindowStart")
     DO UPDATE SET "count" = "ProviderActionWindows"."count" + 1, "updatedAt" = NOW()
     WHERE "ProviderActionWindows"."count" < :limit
     RETURNING "count"`,
    {
      logging: false,
      replacements: {
        action: PROOF_RATE_ACTION,
        windowStart,
        principalKind,
        principalKey,
        limit,
      },
      transaction,
      type: QueryTypes.SELECT,
    }
  );
  // do not issue a proof after exhausting a permit
  if (!admitted.length) {
    throw new NotificationError("rate_limited");
  }
};

// spend the global and trusted address permits in the same order
const admitRegistrationProof = async (
  ip: string,
  now: Date,
  transaction: Transaction
): Promise<void> => {
  const secret = process.env.AUTH0_SERVER_SECRET;
  // fail closed without a privacy preserving address principal
  if (!secret) {
    throw new NotificationError("unavailable");
  }
  const principal = `v1:${createHmac("sha256", secret).update(`notification-registration-ip-v1:${ip}`).digest("hex")}`;
  const windowStart = new Date(
    Math.floor(now.getTime() / RATE_WINDOW_MS) * RATE_WINDOW_MS
  );
  await admitProofPrincipal(transaction, windowStart, "account", "global", 60);
  await admitProofPrincipal(transaction, windowStart, "ip", principal, 5);
};

// verify that a caller is replaying its own unchanged attempt
const isSameChallenge = (
  row: NotificationRegistrationChallenge,
  capabilityDigest: string,
  providerProject: string,
  request: NotificationChallengeRequest
): boolean =>
  row.id === request.attemptId &&
  row.capabilityDigest === capabilityDigest &&
  row.providerProject === providerProject &&
  row.platform === request.platform &&
  row.target === request.target &&
  row.installationId === (request.expectedInstallationId ?? null) &&
  row.expectedTokenRevision === (request.expectedTokenRevision ?? null);

// return the latest ready result if the receipt already committed
const getChallengeDisposition = async (
  request: NotificationChallengeRequest,
  capabilityDigest: string,
  providerProject: string
): Promise<NotificationChallengeResponse> => {
  const challenge = await NotificationRegistrationChallenge.findOne({
    logging: false,
    where: {
      capabilityDigest,
      id: request.attemptId,
      providerProject,
      target: request.target,
    },
  });
  // a replaced or expired reservation cannot report progress
  if (
    !challenge ||
    challenge.expiresAt <= new Date() ||
    !isSameChallenge(challenge, capabilityDigest, providerProject, request)
  ) {
    throw new NotificationError("conflict");
  }
  // reconcile only the exact confirmed installation generation
  if (challenge.consumedAt) {
    // older consumed proofs cannot identify their original generation
    if (!challenge.confirmedInstallationId) {
      throw new NotificationError("conflict");
    }
    const row = await NotificationInstallation.findOne({
      logging: false,
      where: {
        capabilityDigest,
        id: challenge.confirmedInstallationId,
        providerProject,
        target: request.target,
        targetKind: TARGET_KIND,
      },
    });
    // never report readiness for a superseded registration
    if (
      isCurrentInstallation(row, new Date()) &&
      row.targetRejectedAt === null &&
      row.tokenRevision === (request.expectedTokenRevision ?? 0) + 1
    ) {
      return readyInstallation(row);
    }
    throw new NotificationError("conflict");
  }
  // never claim a definitely unsent proof is pending
  if (challenge.failure) {
    throw new NotificationProofFailure(
      challenge.failure,
      challenge.expiresAt.getTime()
    );
  }
  return { attemptId: request.attemptId, status: "pending" };
};

// reserve one bounded challenge before any external submission
const reserveRegistrationChallenge = (
  capabilityDigest: string,
  providerProject: string,
  request: NotificationChallengeRequest,
  ip: string,
  nonceDigest: string
): Promise<Date | null> => {
  const targetWhere = {
    providerProject,
    target: request.target,
    targetKind: TARGET_KIND,
  };
  return withLockedInstallations(
    { [Op.or]: [{ capabilityDigest }, targetWhere] },
    async (rows, transaction) => {
      const now = new Date();
      const installation = rows.find(
        (row) => row.capabilityDigest === capabilityDigest
      );
      // suppress setup traffic to a quarantined destination
      if (
        rows.some(
          (row) =>
            row.target === request.target &&
            isCurrentInstallation(row, now) &&
            row.targetRejectedAt !== null
        )
      ) {
        throw new NotificationError("conflict");
      }
      const relevant = {
        [Op.or]: [{ capabilityDigest }, targetWhere],
      };
      await NotificationRegistrationChallenge.destroy({
        logging: false,
        transaction,
        where: { ...relevant, expiresAt: { [Op.lte]: now } },
      });
      const existing = await NotificationRegistrationChallenge.findAll({
        logging: false,
        transaction,
        where: relevant,
      });
      // reuse only the same attempt without sending another setup message
      if (
        existing.some((row) =>
          isSameChallenge(row, capabilityDigest, providerProject, request)
        )
      ) {
        return null;
      }
      // apply the active target and installation cooldown
      if (existing.length) {
        throw new NotificationError("rate_limited");
      }
      const rotating = isCurrentInstallation(installation, now);
      // protect an active installation from an out of date or cross-platform rotation
      if (
        rotating
          ? installation.platform !== request.platform ||
            installation.id !== request.expectedInstallationId ||
            installation.tokenRevision !== request.expectedTokenRevision
          : request.expectedInstallationId !== undefined ||
            request.expectedTokenRevision !== undefined
      ) {
        throw new NotificationError("conflict");
      }
      await admitRegistrationProof(ip, now, transaction);
      const expiresAt = new Date(
        now.getTime() + NOTIFICATION_PROOF_LIFETIME_MS
      );
      await NotificationRegistrationChallenge.create(
        {
          capabilityDigest,
          consumedAt: null,
          createdAt: now,
          expectedTokenRevision: rotating ? installation.tokenRevision : null,
          expiresAt,
          id: request.attemptId,
          installationId: rotating ? installation.id : null,
          nonceDigest,
          platform: request.platform,
          providerProject,
          target: request.target,
          targetKind: TARGET_KIND,
          updatedAt: now,
        },
        { logging: false, transaction }
      );
      return expiresAt;
    }
  );
};

// issue one fixed proof for a newly committed challenge
export const startNotificationRegistration = async (
  capabilityDigest: string,
  request: NotificationChallengeRequest,
  ip: string
): Promise<NotificationChallengeResponse> => {
  const providerProject = notificationProject();
  // do not create a challenge for an unavailable provider project
  if (!providerProject) {
    throw new NotificationError("unavailable");
  }
  const nonce = randomBytes(32).toString("base64url");
  let expiresAt: Date | null;
  // classify conflicting attempt IDs and concurrent reservations
  try {
    expiresAt = await reserveRegistrationChallenge(
      capabilityDigest,
      providerProject,
      request,
      ip,
      notificationDigest(nonce)
    );
  } catch (error) {
    // prevent a uniqueness race from starting a second provider request
    if (error instanceof UniqueConstraintError) {
      throw new NotificationError("conflict");
    }
    throw error;
  }
  // repeated requests do not redisclose or resend the nonce
  if (!expiresAt) {
    return getChallengeDisposition(request, capabilityDigest, providerProject);
  }
  const result = await sendNotificationRegistrationProof({
    attemptId: request.attemptId,
    capabilityDigest,
    expiresAt,
    nonce,
    providerProject,
    target: request.target,
  });
  // keep the original cooldown and let a committed receipt win
  if (result.providerSubmission === "not-submitted") {
    await NotificationRegistrationChallenge.update(
      { failure: result.reason === "paused" ? "paused" : "unavailable" },
      {
        logging: false,
        where: {
          capabilityDigest,
          consumedAt: null,
          id: request.attemptId,
          nonceDigest: notificationDigest(nonce),
          providerProject,
        },
      }
    );
  }
  return getChallengeDisposition(request, capabilityDigest, providerProject);
};

// compare the independent delivered nonce with the stored digest
const isCurrentProof = (
  row: NotificationRegistrationChallenge | null,
  nonceDigest: string,
  now: Date
): row is NotificationRegistrationChallenge =>
  Boolean(
    row &&
    !row.consumedAt &&
    !row.failure &&
    row.expiresAt > now &&
    timingSafeEqual(
      Buffer.from(row.nonceDigest, "hex"),
      Buffer.from(nonceDigest, "hex")
    )
  );

// confirm possession and install or rotate exactly one destination
export const confirmNotificationRegistration = async (
  capabilityDigest: string,
  request: NotificationConfirmRequest
): Promise<NotificationReadyInstallation> => {
  const providerProject = notificationProject();
  // reject confirmation without an available project
  if (!providerProject) {
    throw new NotificationError("unavailable");
  }
  const nonceDigest = notificationDigest(request.nonce);
  const challengeWhere = {
    capabilityDigest,
    id: request.attemptId,
    providerProject,
  };
  const observed = await NotificationRegistrationChallenge.findOne({
    logging: false,
    where: challengeWhere,
  });
  // do not expose challenge existence on failed proof
  if (!isCurrentProof(observed, nonceDigest, new Date())) {
    throw new NotificationError("not_found");
  }
  const targetWhere = {
    providerProject,
    target: observed.target,
    targetKind: TARGET_KIND,
  };
  // retry only the installation scope read before consuming the proof
  try {
    return await withLockedInstallations(
      { [Op.or]: [{ capabilityDigest }, targetWhere] },
      async (rows, transaction) => {
        const challenge = await NotificationRegistrationChallenge.findOne({
          lock: transaction.LOCK.UPDATE,
          logging: false,
          transaction,
          where: challengeWhere,
        });
        const now = new Date();
        // repeat the proof check after competing confirmations settle
        if (
          !isCurrentProof(challenge, nonceDigest, now) ||
          challenge.target !== observed.target
        ) {
          throw new NotificationError("not_found");
        }
        const prior = rows.find(
          (row) => row.capabilityDigest === capabilityDigest
        );
        const targetOwner = rows.find(
          (row) =>
            row.providerProject === providerProject &&
            row.target === challenge.target
        );
        const rotating = challenge.installationId !== null;
        // prevent a stale rotation from overwriting changed installation state
        if (
          rotating
            ? !isCurrentInstallation(prior, now) ||
              prior.id !== challenge.installationId ||
              prior.tokenRevision !== challenge.expectedTokenRevision
            : isCurrentInstallation(prior, now)
        ) {
          throw new NotificationError("conflict");
        }
        // an earlier receipt cannot restore a subsequently rejected target
        if (
          isCurrentInstallation(targetOwner, now) &&
          targetOwner.targetRejectedAt !== null
        ) {
          throw new NotificationError("conflict");
        }
        // retire transferred targets only after a valid receipt
        if (targetOwner && targetOwner.id !== prior?.id) {
          await targetOwner.destroy({ logging: false, transaction });
        }
        let installation: NotificationInstallation;
        // update the exact existing installation for a valid rotation
        if (rotating && prior) {
          const previousRevision = prior.tokenRevision;
          installation = await prior.update(
            {
              expiresAt: installationExpiresAt(now, prior.subject),
              lastSeenAt: now,
              target: challenge.target,
              targetRejectedAt: null,
              tokenRevision: nextInstallationRevision(previousRevision),
            },
            { logging: false, transaction }
          );
          // move only work whose previous attempt definitively did not submit
          await NotificationDeliveryIntent.update(
            { expectedTokenRevision: installation.tokenRevision },
            {
              logging: false,
              transaction,
              where: {
                installationId: installation.id,
                expectedTokenRevision: previousRevision,
                expiresAt: { [Op.gt]: now },
                state: { [Op.in]: ["pending", "claimed"] },
              },
            }
          );
        } else {
          // discard an expired or other project registration and its old ownership
          if (prior) {
            await prior.destroy({ logging: false, transaction });
          }
          installation = await NotificationInstallation.create(
            {
              bindingRevision: 1,
              capabilityDigest,
              expiresAt: installationExpiresAt(now, null),
              id: randomUUID(),
              lastSeenAt: now,
              platform: challenge.platform,
              providerProject,
              subject: null,
              target: challenge.target,
              targetKind: TARGET_KIND,
              tokenRevision: 1,
            },
            { logging: false, transaction }
          );
        }
        await challenge.update(
          { confirmedInstallationId: installation.id, consumedAt: now },
          { logging: false, transaction }
        );
        return readyInstallation(installation);
      }
    );
  } catch (error) {
    // preserve the original installation on a concurrent target change
    if (error instanceof UniqueConstraintError) {
      throw new NotificationError("conflict");
    }
    throw error;
  }
};
