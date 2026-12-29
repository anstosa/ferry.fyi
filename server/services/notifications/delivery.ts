import { randomUUID } from "node:crypto";

import { QueryTypes, type Transaction } from "sequelize";

import { db } from "~/lib/db";
import { NotificationDeliveryIntent } from "~/models/Notifications";

import {
  openPushConnection,
  type PushSendResult,
  submitConnectedPush,
} from "../../lib/push";
import { createPushMessage } from "../../lib/pushMessage";
import {
  isCurrentInstallation,
  rejectInstallationTarget,
  withLockedInstallations,
} from "./installations";

export const NOTIFICATION_ADMISSION_RECOVERY_MS = 10_000;
const MAX_ATTEMPTS = 5;
const PRE_TRANSPORT_RETRY_MS = 250;

// scope suppression before physical admission
const unavailable = (): PushSendResult => ({
  providerSubmission: "not-submitted",
  reason: "unavailable",
});

// lock an intent after its installation is locked
const lockIntent = (
  intentId: string,
  installationId: string,
  transaction: Transaction
) =>
  NotificationDeliveryIntent.findOne({
    lock: transaction.LOCK.UPDATE,
    logging: false,
    transaction,
    where: { id: intentId, installationId },
  });

// read pause, priority, exact origins and public fences from one current snapshot
const readPhaseAuthority = async (
  intentId: string,
  transaction: Transaction
): Promise<{ paused: boolean; expiresAt: Date | null }> => {
  const [authority] = await db.query<{
    paused: boolean;
    expiresAt: Date | null;
  }>(
    `
    SELECT COALESCE((SELECT paused FROM "NotificationControls" WHERE key = 'global'), false) AS paused,
      (
        SELECT CASE
          WHEN EXISTS (
            SELECT 1 FROM "NotificationDeliveryOrigins" o
            JOIN "NotificationFollowRuleRevisions" r ON r.id = o."ruleRevisionId"
            WHERE o."intentId" = i.id AND o."bindingRevision" = d."bindingRevision"
              AND r.subject = d.subject
          ) THEN LEAST(p."expiresAt", i."expiresAt", d."expiresAt")
          WHEN t.id IS NOT NULL THEN LEAST(p."expiresAt", i."expiresAt", d."expiresAt", t."expiresAt")
        END
        FROM "NotificationDeliveryIntents" i
        JOIN "NotificationInstallations" d ON d.id = i."installationId"
        JOIN "NotificationDuePhases" p ON p."crossingKey" = i."crossingKey" AND p.phase = i.phase
        LEFT JOIN "NotificationCurrentTrips" t
          ON t.id = i."tripId" AND t."installationId" = d.id AND t."crossingKey" = i."crossingKey"
          AND t.state = CASE WHEN p.phase = 'arrived' THEN 'arrived' ELSE 'active' END
          AND t."expiresAt" > statement_timestamp()
          AND NOT EXISTS (
            SELECT 1 FROM "NotificationTripSourceEvidence" e
            WHERE e."expiresAt" > statement_timestamp() AND e.kind = 'newer'
              AND e.key = t."vesselId" AND e."sourceAt" > t."departedAt"
              AND (p.phase <> 'arrived' OR p."sourceObservedAt" IS NULL OR e."sourceAt" <= p."sourceObservedAt")
          )
        WHERE i.id = $intentId AND d."tokenRevision" = i."expectedTokenRevision"
          AND LEAST(p."expiresAt", i."expiresAt", d."expiresAt") > statement_timestamp()
          AND NOT EXISTS (
            SELECT 1 FROM "NotificationTripSourceEvidence" e
            WHERE e.kind = 'cancelled' AND e.key = i."crossingKey"
              AND e."expiresAt" > statement_timestamp()
          )
          AND (p.phase = 'arrived' OR NOT EXISTS (
            SELECT 1 FROM "NotificationDuePhases" arrived
            WHERE arrived."crossingKey" = i."crossingKey" AND arrived.phase = 'arrived'
              AND arrived."expiresAt" > statement_timestamp()
          ))
      ) AS "expiresAt"
    `,
    { bind: { intentId }, logging: false, transaction, type: QueryTypes.SELECT }
  );
  return authority;
};

// compose the same fixed visible phase payload for every authorized origin
const phaseData = (
  phase: NotificationDeliveryIntent
): Record<string, string> => {
  const arrived = phase.phase === "arrived";
  return {
    type: "sailing-lifecycle",
    phase: phase.phase,
    crossingKey: phase.crossingKey,
    title: arrived ? "Your ferry has arrived" : "Prepare to disembark",
    body: arrived
      ? "Your ferry has arrived. Follow crew instructions to disembark."
      : "Your ferry is approaching its destination. Follow crew instructions.",
    url: "/",
  };
};

// settle a claim without leaving active lease fields on a terminal row
const settleClaim = (
  intent: NotificationDeliveryIntent,
  state: NotificationDeliveryIntent["state"],
  transaction: Transaction
) =>
  intent.update(
    { state, claimId: null, claimExpiresAt: null },
    { logging: false, transaction }
  );

// retire the recovery marker only when this attempt never reached transport
const settleBeforeTransport = (
  intent: NotificationDeliveryIntent,
  transaction: Transaction,
  stillOwned: () => boolean,
  disposition: "deferred" | "ineligible" = "ineligible"
) => {
  const owned = stillOwned();
  const state =
    owned && disposition === "ineligible" ? "not_submitted" : "pending";
  const now = Date.now();
  const retryAt =
    owned && disposition === "deferred"
      ? new Date(now + PRE_TRANSPORT_RETRY_MS)
      : intent.retryAt;
  return intent.update(
    {
      state: intent.expiresAt.getTime() <= now ? "expired" : state,
      admittedAt: null,
      attemptCount: intent.attemptCount - 1,
      retryAt,
    },
    { logging: false, transaction }
  );
};

// claim and mark possible admission durably before starting physical transport
export const deliverNotificationIntent = async (
  intentId: string,
  getAuthorization: (refresh?: boolean) => Promise<string | undefined>,
  stillOwned: () => boolean
): Promise<PushSendResult> => {
  // leave persisted work ready for the next owner on shutdown
  if (!stillOwned()) {
    return unavailable();
  }
  const reference = await NotificationDeliveryIntent.findByPk(intentId, {
    attributes: ["installationId", "attemptCount"],
    logging: false,
  });
  // authenticate before account and device custody
  if (!reference) {
    return unavailable();
  }
  const authorization = await getAuthorization(reference.attemptCount === 1);
  // keep unclaimed work recoverable when authorization is unavailable
  if (!authorization || !stillOwned()) {
    return unavailable();
  }
  const claimId = randomUUID();
  const { installationId } = reference;
  const claimed = await withLockedInstallations(
    { id: installationId },
    async ([device], transaction) => {
      const intent = await lockIntent(intentId, installationId, transaction);
      const now = new Date();
      // recover abandoned pre-admission claims only
      if (
        !device ||
        !intent ||
        !stillOwned() ||
        !(
          (intent.state === "pending" && intent.retryAt <= now) ||
          (intent.state === "claimed" &&
            intent.claimExpiresAt &&
            intent.claimExpiresAt <= now)
        )
      ) {
        return false;
      }
      // finish irrecoverable work without installing a new claim
      const exhausted = intent.attemptCount >= MAX_ATTEMPTS;
      if (
        exhausted ||
        !isCurrentInstallation(device, now) ||
        !(await readPhaseAuthority(intent.id, transaction)).expiresAt
      ) {
        const state = exhausted ? "failed" : "not_submitted";
        await settleClaim(
          intent,
          intent.expiresAt <= now ? "expired" : state,
          transaction
        );
        return false;
      }
      // wait for a proved replacement without consuming this live intent
      if (device.targetRejectedAt !== null) {
        return false;
      }
      await intent.update(
        {
          state: "claimed",
          claimId,
          claimExpiresAt: new Date(
            now.getTime() + NOTIFICATION_ADMISSION_RECOVERY_MS
          ),
        },
        { logging: false, transaction }
      );
      return true;
    }
  );
  // another worker won the durable claim
  if (!claimed) {
    return unavailable();
  }
  const admission = await withLockedInstallations(
    { id: installationId },
    async ([device], transaction) => {
      const intent = await lockIntent(intentId, installationId, transaction);
      const now = new Date();
      // a stale claim cannot advance a newer owner
      if (
        !device ||
        !intent ||
        intent.state !== "claimed" ||
        intent.claimId !== claimId ||
        !intent.claimExpiresAt ||
        intent.claimExpiresAt <= now
      ) {
        return null;
      }
      // release an unadmitted claim on shutdown for the next owner
      if (!stillOwned()) {
        await settleClaim(intent, "pending", transaction);
        return null;
      }
      // revalidate while committing the admitted recovery marker
      if (
        !isCurrentInstallation(device, now) ||
        !(await readPhaseAuthority(intent.id, transaction)).expiresAt
      ) {
        await settleClaim(
          intent,
          intent.expiresAt <= now ? "expired" : "not_submitted",
          transaction
        );
        return null;
      }
      // rejection between the claim and admission did not send this intent
      if (device.targetRejectedAt !== null) {
        await settleClaim(intent, "pending", transaction);
        return null;
      }
      await intent.update(
        {
          state: "admitted",
          claimId: null,
          claimExpiresAt: null,
          admittedAt: now,
          attemptCount: intent.attemptCount + 1,
        },
        { logging: false, transaction }
      );
      return {
        admittedAt: now,
        attemptCount: intent.attemptCount,
        expiresAt: intent.expiresAt,
        providerProject: device.providerProject,
      };
    }
  );
  // no physical attempt can precede a committed admission marker
  if (!admission) {
    return unavailable();
  }
  const recoverBy =
    admission.admittedAt.getTime() + NOTIFICATION_ADMISSION_RECOVERY_MS;
  // never write or reopen an admission after it can be recovered as unknown
  const liveAdmission = () => Date.now() < recoverBy;
  // wait for tls without preventing a rider's stop or follow mutation
  const connection = stillOwned()
    ? openPushConnection(
        admission.providerProject,
        new Date(Math.min(admission.expiresAt.getTime(), recoverBy)),
        authorization
      )
    : undefined;
  try {
    const ready = await connection?.ready;
    return await withLockedInstallations(
      { id: installationId },
      async ([device], transaction) => {
        const intent = await lockIntent(intentId, installationId, transaction);
        const now = new Date();
        // only the matching admitted owner may submit
        if (
          !device ||
          !intent ||
          intent.state !== "admitted" ||
          intent.attemptCount !== admission.attemptCount ||
          intent.admittedAt?.getTime() !== admission.admittedAt.getTime() ||
          !liveAdmission()
        ) {
          return unavailable();
        }
        // reject a stale provider configuration before reading final phase scope
        if (
          !isCurrentInstallation(device, now) ||
          device.providerProject !== admission.providerProject
        ) {
          await settleBeforeTransport(intent, transaction, stillOwned);
          return unavailable();
        }
        // only this live invocation knows its matching marker has not reached transport
        if (intent.expectedTokenRevision < device.tokenRevision) {
          await intent.update(
            { expectedTokenRevision: device.tokenRevision },
            { logging: false, transaction }
          );
        }
        // keep a recovery marker that expired while binding the live revision
        if (!liveAdmission()) {
          return unavailable();
        }
        // retain the current revision if the owner stops before transport
        if (!stillOwned()) {
          await settleBeforeTransport(intent, transaction, stillOwned);
          return unavailable();
        }
        // only this live invocation can return a definitely unsent admission
        if (!connection || !ready || device.targetRejectedAt !== null) {
          await settleBeforeTransport(
            intent,
            transaction,
            stillOwned,
            "deferred"
          );
          return unavailable();
        }
        const data = phaseData(intent);
        const result = await submitConnectedPush(
          connection,
          intent.expiresAt,
          (ttl, expiresAt) =>
            createPushMessage(data, device.target, ttl, expiresAt),
          () => stillOwned() && liveAdmission(),
          () => readPhaseAuthority(intent.id, transaction)
        );
        // make the definitive local refusal durable without replaying uncertain sends
        if ("beforeTransport" in result) {
          // leave an expired recovery marker to the existing ambiguity sweep
          if (liveAdmission()) {
            await settleBeforeTransport(
              intent,
              transaction,
              stillOwned,
              result.beforeTransport
            );
          }
          return {
            providerSubmission: "not-submitted",
            reason: result.reason,
          } as const;
        }
        // the locked installation is the exact target rejected by the provider
        if (result.providerSubmission === "rejected-target") {
          await rejectInstallationTarget(device, transaction);
          await settleClaim(intent, "failed", transaction);
          return {
            providerSubmission: "not-submitted",
            reason: "failed",
          } as const;
        }
        // definite provider rejection can safely be retried after restart
        if (result.providerSubmission === "retry") {
          const retryAt = new Date(
            Date.now() + Math.min(2000, 250 * 2 ** (intent.attemptCount - 1))
          );
          const retry =
            intent.attemptCount < MAX_ATTEMPTS &&
            retryAt < intent.expiresAt &&
            (!result.refreshAuthorization || intent.attemptCount === 1);
          await intent.update(
            { state: retry ? "pending" : "failed", retryAt },
            { logging: false, transaction }
          );
          return {
            providerSubmission: "not-submitted",
            reason: retry ? "unavailable" : "failed",
          } as const;
        }
        const state =
          result.providerSubmission === "not-submitted"
            ? result.reason
            : result.providerSubmission;
        await settleClaim(intent, state, transaction);
        return result;
      }
    );
  } catch {
    return connection?.started()
      ? { providerSubmission: "unknown", reason: "unavailable" }
      : unavailable();
  } finally {
    connection?.close();
  }
};
