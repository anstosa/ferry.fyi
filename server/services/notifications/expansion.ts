import { DateTime } from "luxon";
import { Op, QueryTypes, type Transaction } from "sequelize";
import {
  getRouteSubscriptionKey,
  hasAlertRuleSubscription,
  isOneTimeSailingAlertRuleForSailing,
} from "shared/lib/alertSubscriptions";

import { lockSubjectAuthorization } from "~/lib/admin/sessionRevocation";
import { db } from "~/lib/db";
import {
  NotificationCurrentTrip,
  NotificationDeliveryIntent,
  NotificationDeliveryOrigin,
  NotificationDuePhase,
  NotificationFollowRuleRevision,
  NotificationInstallation,
  NotificationPhaseExpansion,
} from "~/models/Notifications";
import { UserSettings } from "~/models/UserSettings";

import {
  exactLifecycleFollow,
  updateNotificationFollowRuleRevisions,
} from "./followRules";
import {
  isCurrentInstallation,
  notificationDigest,
  notificationProject,
  withLockedInstallations,
} from "./installations";
import { notificationRules, resolveFollowRuleRevision } from "./recipients";
import { isTripSourceCurrent } from "./tripSourceEvidence";

const PAGE = 16;
const PHASE_PAGE = 4;
const DEVICE_PAGE = 8;
const PACIFIC = "America/Los_Angeles";

// distinguish expected contention from unexpected storage failures
const contend = (error: unknown): boolean =>
  (error as { original?: { code?: string } } | null)?.original?.code ===
  "55P03";

// take the same authorization lock with a short contention budget
const withExpansionSubject = <T>(
  subject: string,
  action: (transaction: Transaction) => Promise<T>
) =>
  db.transaction(async (transaction) => {
    await db.query("SET LOCAL lock_timeout = '50ms'", {
      logging: false,
      transaction,
    });
    await lockSubjectAuthorization(subject, transaction);
    return action(transaction);
  });

// keep exact sailing matching shared with boarding and departure
const followMatch = (phase: NotificationDuePhase) => ({
  terminalIds: [phase.departureTerminalId, phase.arrivalTerminalId],
  departureTerminalId: phase.departureTerminalId,
  departureTimes: [phase.scheduledDepartureAt.getTime() / 1000],
  channel: "sailing-updates" as const,
  oneTimeOnly: true,
});

// materialize one logical device phase and attach independent origins
const phaseIntent = async (
  phase: NotificationDuePhase,
  device: NotificationInstallation,
  transaction: Transaction,
  tripId?: string
) => {
  const where = {
    installationId: device.id,
    crossingKey: phase.crossingKey,
    phase: phase.phase,
  };
  const intent = await NotificationDeliveryIntent.findOne({
    logging: false,
    transaction,
    lock: transaction.LOCK.UPDATE,
    where,
  });
  // a first origin inserts the shared dedupe key
  if (!intent) {
    return NotificationDeliveryIntent.create(
      {
        ...where,
        tripId: tripId ?? null,
        expectedTokenRevision: device.tokenRevision,
        expiresAt: phase.expiresAt,
      },
      { logging: false, transaction }
    );
  }
  // attach a genuine automatic origin to an existing explicit phase
  const newAutomaticOrigin = tripId && intent.tripId !== tripId;
  if (newAutomaticOrigin) {
    await intent.update({ tripId }, { logging: false, transaction });
  }
  // only definitive pre-transport cancellation can regain a new origin
  if (
    (!tripId || newAutomaticOrigin) &&
    intent.expiresAt > new Date() &&
    (intent.state === "not_submitted" ||
      (!intent.attemptCount && ["pending", "cancelled"].includes(intent.state)))
  ) {
    await intent.update(
      {
        state: "pending",
        expectedTokenRevision: device.tokenRevision,
        admittedAt: null,
        retryAt: new Date(),
      },
      { logging: false, transaction }
    );
  }
  return intent;
};

// query only unmatched exact candidates and make locked accounts skippable
const candidateFollows = (
  phase: NotificationDuePhase,
  after: string,
  afterRule: string
): Promise<{ subject: string; ruleId: string }[]> => {
  const sailing = DateTime.fromJSDate(phase.scheduledDepartureAt, {
    zone: PACIFIC,
  });
  const route = getRouteSubscriptionKey([
    phase.departureTerminalId,
    phase.arrivalTerminalId,
  ]);
  return db.query(
    `
    SELECT u.subject, rule ->> 'id' AS "ruleId"
    FROM "UserSettings" u
    CROSS JOIN LATERAL jsonb_array_elements(
      CASE WHEN jsonb_typeof(u."appMetadata"->'alertRules') = 'array'
      THEN u."appMetadata"->'alertRules' ELSE '[]'::jsonb END
    ) rule
    LEFT JOIN "NotificationFollowRuleRevisions" r ON r.subject = u.subject
      AND r."ruleIdDigest" = encode(sha256(convert_to(rule->>'id', 'UTF8')), 'hex')
    LEFT JOIN "NotificationPhaseExpansions" e ON e."ruleRevisionId" = r.id
      AND e."crossingKey" = $crossing AND e.phase = $phase
    WHERE (u.subject, rule->>'id') > ($after, $afterRule)
      AND rule->>'date' = $date AND rule->>'routeKey' IN ($route, $reverse)
      AND rule->>'startTime' = $time AND rule->>'endTime' = $time
      AND (rule->'terminalIds') ? $terminal
      AND rule->>'enabled' IS DISTINCT FROM 'false'
      AND (e.state IS DISTINCT FROM 'complete' OR EXISTS (
        SELECT 1 FROM "NotificationInstallations" d
        WHERE d.subject = u.subject AND d."expiresAt" > NOW() AND d."providerProject" = $project
          AND NOT EXISTS (
            SELECT 1 FROM "NotificationDeliveryIntents" i
            JOIN "NotificationDeliveryOrigins" o ON o."intentId" = i.id
            WHERE i."installationId" = d.id AND i."crossingKey" = $crossing AND i.phase = $phase
              AND o."ruleRevisionId" = r.id AND o."bindingRevision" = d."bindingRevision"
          )
      ))
    ORDER BY u.subject, rule->>'id' LIMIT $limit
  `,
    {
      type: QueryTypes.SELECT,
      logging: false,
      bind: {
        after,
        afterRule,
        crossing: phase.crossingKey,
        phase: phase.phase,
        date: sailing.toISODate(),
        route,
        reverse: route.split(":").reverse().join(":"),
        time: sailing.toFormat("HH:mm"),
        terminal: phase.departureTerminalId,
        project: notificationProject() ?? "",
        limit: PAGE,
      },
    }
  );
};

// select a small page by missing origin rather than a permanent device cursor
const missingDevices = (
  phase: NotificationDuePhase,
  subject: string,
  ruleRevisionId: string,
  transaction: Transaction,
  after: string | null = null,
  through: string | null = null
): Promise<{ id: string }[]> =>
  db.query(
    `
  SELECT d.id FROM "NotificationInstallations" d
  WHERE d.subject = $subject AND d."providerProject" = $project AND d."expiresAt" > NOW()
    AND ($after::uuid IS NULL OR d.id > $after::uuid)
    AND ($through::uuid IS NULL OR d.id <= $through::uuid)
    AND NOT EXISTS (
      SELECT 1 FROM "NotificationDeliveryIntents" i
      JOIN "NotificationDeliveryOrigins" o ON o."intentId" = i.id
      WHERE i."installationId" = d.id AND i."crossingKey" = $crossing AND i.phase = $phase
        AND o."ruleRevisionId" = $rule AND o."bindingRevision" = d."bindingRevision"
    )
  ORDER BY d.id LIMIT $limit
`,
    {
      type: QueryTypes.SELECT,
      logging: false,
      transaction,
      bind: {
        subject,
        project: notificationProject() ?? "",
        crossing: phase.crossingKey,
        phase: phase.phase,
        rule: ruleRevisionId,
        after,
        through,
        limit: DEVICE_PAGE + 1,
      },
    }
  );

// expand one rule instance and commit its progress with the corresponding intents
const expandFollow = (
  phase: NotificationDuePhase,
  subject: string,
  ruleId: string
) =>
  withExpansionSubject(subject, async (transaction) => {
    const settings = await UserSettings.findByPk(subject, {
      logging: false,
      transaction,
    });
    const rule = notificationRules(settings?.appMetadata).find(
      (candidate) => candidate.id === ruleId
    );
    // never replace eligibility from a stale account or rule scan
    if (
      !rule ||
      !exactLifecycleFollow(rule) ||
      !hasAlertRuleSubscription([rule], followMatch(phase))
    ) {
      return;
    }
    const revision = await resolveFollowRuleRevision(
      subject,
      rule.id,
      transaction
    );
    const where = {
      crossingKey: phase.crossingKey,
      phase: phase.phase,
      ruleRevisionId: revision.id,
    };
    const [expansion] = await NotificationPhaseExpansion.findOrCreate({
      where,
      logging: false,
      transaction,
    });
    // mark expired work explicitly without creating past-due intents
    if (phase.expiresAt <= new Date()) {
      await expansion.update(
        { state: "expired" },
        { logging: false, transaction }
      );
      return;
    }
    const missing = await missingDevices(
      phase,
      subject,
      revision.id,
      transaction,
      expansion.deviceCursor
    );
    // wrap within this page when a new device registered before the cursor
    if (expansion.deviceCursor && missing.length <= DEVICE_PAGE) {
      const wrapped = await missingDevices(
        phase,
        subject,
        revision.id,
        transaction,
        null,
        expansion.deviceCursor
      );
      missing.push(...wrapped.slice(0, DEVICE_PAGE + 1 - missing.length));
    }
    // retain an incomplete expansion when the next device page is still outstanding
    for (const { id } of missing.slice(0, DEVICE_PAGE)) {
      const device = await NotificationInstallation.findByPk(id, {
        lock: transaction.LOCK.UPDATE,
        skipLocked: true,
        logging: false,
        transaction,
      });
      // skip devices whose eligibility expired while loading the page
      if (!isCurrentInstallation(device, new Date())) {
        continue;
      }
      const intent = await phaseIntent(phase, device, transaction);
      const originKey = { intentId: intent.id, ruleRevisionId: revision.id };
      const [origin] = await NotificationDeliveryOrigin.findOrCreate({
        defaults: { ...originKey, bindingRevision: device.bindingRevision },
        logging: false,
        transaction,
        where: originKey,
      });
      // revalidate a completely new binding of this same device to the account
      if (origin.bindingRevision !== device.bindingRevision) {
        await origin.update(
          { bindingRevision: device.bindingRevision },
          { logging: false, transaction }
        );
      }
    }
    await expansion.update(
      {
        state: missing.length > DEVICE_PAGE ? "pending" : "complete",
        deviceCursor:
          missing.length > DEVICE_PAGE ? missing[DEVICE_PAGE - 1].id : null,
      },
      { logging: false, transaction }
    );
  });

// materialize one automatic origin under existing installation and trip custody
const materializeAutomaticTrip = async (
  phase: NotificationDuePhase,
  device: NotificationInstallation,
  trip: NotificationCurrentTrip,
  transaction: Transaction
): Promise<boolean> => {
  const now = new Date();
  const seen = phase.sourceObservedAt;
  // require a live automatic phase and the exact public crossing
  if (
    !isCurrentInstallation(device, now) ||
    !phase.automaticEligible ||
    phase.expiresAt <= now ||
    !seen ||
    trip.installationId !== device.id ||
    trip.state !== "active" ||
    trip.expiresAt <= now ||
    trip.crossingKey !== phase.crossingKey ||
    trip.vesselId !== phase.vesselId ||
    trip.departedAt.getTime() !== phase.departedAt?.getTime() ||
    !(await isTripSourceCurrent(
      trip,
      transaction,
      phase.phase === "arrived" ? seen : null
    ))
  ) {
    return false;
  }
  const underwayAt =
    phase.publicUnderwayAt &&
    phase.publicUnderwayAt < seen &&
    phase.publicUnderwayAt > trip.lastUnderwaySourceAt
      ? phase.publicUnderwayAt
      : trip.lastUnderwaySourceAt;
  // require a subsequent dock sample within the captured underway window
  if (
    phase.phase === "arrived" &&
    (seen <= underwayAt || seen.getTime() - underwayAt.getTime() > 600_000)
  ) {
    return false;
  }
  const intent = await phaseIntent(phase, device, transaction, trip.id);
  // an expired dedupe key cannot complete or extend the arrival
  if (intent.state === "expired" || intent.expiresAt <= new Date()) {
    return false;
  }
  // preserve arrival-only authorization until the trip or arrival expires
  if (phase.phase === "arrived") {
    await trip.update({ state: "arrived" }, { logging: false, transaction });
  } else if (seen > trip.lastUnderwaySourceAt && seen < trip.expiresAt) {
    await trip.update(
      { lastUnderwaySourceAt: seen },
      { logging: false, transaction }
    );
  }
  return true;
};

// retain one live arrival when enrollment wins custody before the expansion poll
export const preserveStagedArrival = async (
  device: NotificationInstallation,
  trip: NotificationCurrentTrip,
  transaction: Transaction
): Promise<boolean> => {
  const phase = await NotificationDuePhase.findOne({
    logging: false,
    transaction,
    where: {
      crossingKey: trip.crossingKey,
      phase: "arrived",
      automaticEligible: true,
      expiresAt: { [Op.gt]: new Date() },
    },
  });
  return phase
    ? materializeAutomaticTrip(phase, device, trip, transaction)
    : false;
};

// expand valid automatic crossings on the detecting installation only
const materializeAutomatic = (
  phase: NotificationDuePhase,
  candidate: NotificationCurrentTrip
) =>
  withLockedInstallations(
    { id: candidate.installationId },
    async ([device], transaction) => {
      // skip devices that disappeared before taking custody
      if (!device) {
        return;
      }
      const trip = await NotificationCurrentTrip.findByPk(candidate.id, {
        lock: transaction.LOCK.UPDATE,
        logging: false,
        transaction,
      });
      // stop may have removed the exact trip since candidate selection
      if (trip) {
        await materializeAutomaticTrip(phase, device, trip, transaction);
      }
    },
    undefined,
    true
  );

// walk automatic origins with a revisitable cursor when remaining trip work is locked
const expandAutomatic = async (phase: NotificationDuePhase): Promise<void> => {
  const candidates = await NotificationCurrentTrip.findAll({
    limit: PAGE,
    order: [["id", "ASC"]],
    logging: false,
    where: {
      crossingKey: phase.crossingKey,
      vesselId: phase.vesselId,
      departedAt: phase.departedAt,
      state: "active",
      expiresAt: { [Op.gt]: new Date() },
      ...(phase.tripCursor ? { id: { [Op.gt]: phase.tripCursor } } : {}),
    },
  });
  // let unrelated devices progress if one sender holds a subject lock
  for (const trip of candidates) {
    await materializeAutomatic(phase, trip).catch((error: unknown) => {
      // a complete scan cycles back to any contended or newly enrolled trip
      if (!contend(error)) {
        throw error;
      }
    });
  }
  await NotificationDuePhase.update(
    {
      tripCursor:
        candidates.length === PAGE
          ? candidates[candidates.length - 1]?.id
          : null,
    },
    {
      logging: false,
      where: { crossingKey: phase.crossingKey, phase: phase.phase },
    }
  );
};

interface PhaseCursor {
  crossingKey: string;
  phase: NotificationDuePhase["phase"];
}

interface FollowCursor {
  subject: string;
  ruleId: string;
  expiresAt: Date;
}

export interface NotificationExpansionProgress {
  phase?: PhaseCursor;
  follows: Map<string, FollowCursor>;
}

// expand one fair page independently from any in-flight provider call
export const expandNotificationPhases = async (
  stillOwned: () => boolean,
  progress: NotificationExpansionProgress = { follows: new Map() }
): Promise<boolean> => {
  const now = new Date();
  const after = progress.phase;
  const phases = await NotificationDuePhase.findAll({
    limit: PHASE_PAGE,
    logging: false,
    where: {
      expiresAt: { [Op.gt]: now },
      ...(after
        ? {
            [Op.or]: [
              { phase: { [Op.gt]: after.phase } },
              {
                phase: after.phase,
                crossingKey: { [Op.gt]: after.crossingKey },
              },
            ],
          }
        : {}),
    },
    order: [
      ["phase", "ASC"],
      ["crossingKey", "ASC"],
    ],
  });
  // wrap after the last public page so skipped candidates can recover
  if (phases.length < PHASE_PAGE && progress.phase === after) {
    progress.phase = undefined;
  }
  // discard cursors after their original useful window
  for (const [key, cursor] of progress.follows) {
    // closed phases cannot produce new recipients
    if (cursor.expiresAt <= now) {
      progress.follows.delete(key);
    }
  }
  // start with arrivals then continue to disembark even under contention
  for (const phase of phases) {
    // no additional materialization after shutdown
    if (!stillOwned()) {
      return false;
    }
    // advance through every attempted page, including contended work
    if (phases.length === PHASE_PAGE) {
      progress.phase = { crossingKey: phase.crossingKey, phase: phase.phase };
    }
    // device only phases need no account setting scans
    if (phase.automaticEligible) {
      await expandAutomatic(phase);
    }
    // skip preference matching for purely automatic phases
    if (!phase.explicitEligible) {
      continue;
    }
    const key = `${phase.crossingKey}:${phase.phase}`;
    const cursor = progress.follows.get(key);
    const candidates = await candidateFollows(
      phase,
      cursor?.subject ?? "",
      cursor?.ruleId ?? ""
    );
    // move past contended accounts, then wrap on the next exhausted page
    for (const candidate of candidates) {
      await expandFollow(phase, candidate.subject, candidate.ruleId).catch(
        (error: unknown) => {
          // a held subject must not prevent other arrivals
          if (!contend(error)) {
            throw error;
          }
        }
      );
    }
    // keep only useful cursors and bound process-local progress
    if (candidates.length === PAGE) {
      // revisit older candidates after bounding cursor storage
      if (progress.follows.size >= 512) {
        progress.follows.delete(progress.follows.keys().next().value!);
      }
      progress.follows.set(key, {
        ...candidates[PAGE - 1],
        expiresAt: phase.expiresAt,
      });
    } else {
      progress.follows.delete(key);
    }
  }
  return phases.length > 0;
};

// clean an exact arrived follow only after its expansion and sends settle
const cleanupArrivedRule = (
  phase: NotificationDuePhase,
  revision: NotificationFollowRuleRevision
): Promise<void> =>
  withExpansionSubject(revision.subject, async (transaction) => {
    const fresh = await NotificationFollowRuleRevision.findByPk(revision.id, {
      logging: false,
      transaction,
    });
    const settings = await UserSettings.findByPk(revision.subject, {
      logging: false,
      transaction,
    });
    // a removed or replaced rule cannot be changed by stale cleanup
    if (!fresh || !settings) {
      return;
    }
    const expansion = await NotificationPhaseExpansion.findOne({
      logging: false,
      transaction,
      where: {
        crossingKey: phase.crossingKey,
        phase: "arrived",
        ruleRevisionId: fresh.id,
      },
    });
    // require an explicit terminal expansion disposition
    if (!expansion) {
      return;
    }
    const now = new Date();
    // expired pages cannot create any remaining unmaterialized intent
    if (expansion.state === "pending" && phase.expiresAt <= now) {
      await expansion.update(
        { state: "expired" },
        { logging: false, transaction }
      );
    }
    // leave the rule active while a valid page remains
    if (expansion.state === "pending") {
      return;
    }
    // defer retirement for devices newly bound before the current page or cursor
    if (
      phase.expiresAt > now &&
      (await missingDevices(phase, fresh.subject, fresh.id, transaction)).length
    ) {
      return;
    }
    const [unsettled] = await db.query<{ pending: boolean }>(
      `
    SELECT EXISTS (
      SELECT 1 FROM "NotificationDeliveryOrigins" o
      JOIN "NotificationDeliveryIntents" i ON i.id = o."intentId"
      WHERE o."ruleRevisionId" = $rule AND i."crossingKey" = $crossing
        AND i.phase = 'arrived' AND i.state IN ('pending', 'claimed', 'admitted', 'unknown') AND i."expiresAt" > NOW()
    ) AS pending
  `,
      {
        type: QueryTypes.SELECT,
        logging: false,
        transaction,
        bind: { rule: fresh.id, crossing: phase.crossingKey },
      }
    );
    // a live arrival intent retains the same explicit rule for retry
    if (unsettled?.pending) {
      return;
    }
    const before = notificationRules(settings.appMetadata);
    const after = before.filter(
      (rule) =>
        !(
          notificationDigest(rule.id) === fresh.ruleIdDigest &&
          isOneTimeSailingAlertRuleForSailing(rule, {
            routeKey: getRouteSubscriptionKey([
              phase.departureTerminalId,
              phase.arrivalTerminalId,
            ]),
            sailingTime: DateTime.fromJSDate(phase.scheduledDepartureAt),
            terminalId: phase.departureTerminalId,
          })
        )
    );
    // mutate just this exact existing instance and separate explicit origins
    if (after.length !== before.length) {
      await updateNotificationFollowRuleRevisions(
        settings.subject,
        before,
        after,
        transaction
      );
      await settings.update(
        { appMetadata: { ...settings.appMetadata, alertRules: after } },
        { logging: false, transaction }
      );
    }
  });

// process bounded arrival cleanup on the existing notifying cadence
export const cleanupArrivedRules = async (): Promise<void> => {
  const candidates = await db.query<{
    crossingKey: string;
    ruleRevisionId: string;
  }>(
    `
    SELECT e."crossingKey", e."ruleRevisionId"
    FROM "NotificationPhaseExpansions" e
    JOIN "NotificationDuePhases" p ON p."crossingKey" = e."crossingKey" AND p.phase = e.phase
    WHERE e.phase = 'arrived' AND (e.state <> 'pending' OR p."expiresAt" <= NOW())
      AND NOT EXISTS (
        SELECT 1 FROM "NotificationDeliveryOrigins" o
        JOIN "NotificationDeliveryIntents" i ON i.id = o."intentId"
        WHERE o."ruleRevisionId" = e."ruleRevisionId" AND i."crossingKey" = e."crossingKey"
          AND i.phase = 'arrived' AND i.state IN ('pending', 'claimed', 'admitted', 'unknown') AND i."expiresAt" > NOW()
      )
    ORDER BY p."expiresAt", e."ruleRevisionId" LIMIT $limit
  `,
    { type: QueryTypes.SELECT, logging: false, bind: { limit: PAGE } }
  );
  // release each subject lock before the next candidate
  for (const candidate of candidates) {
    const [phase, revision] = await Promise.all([
      NotificationDuePhase.findOne({
        logging: false,
        where: { crossingKey: candidate.crossingKey, phase: "arrived" },
      }),
      NotificationFollowRuleRevision.findByPk(candidate.ruleRevisionId, {
        logging: false,
      }),
    ]);
    // a concurrently retired rule has nothing left to clean
    if (!phase || !revision) {
      continue;
    }
    await cleanupArrivedRule(phase, revision).catch((error: unknown) => {
      // held sender custody is retried on the next pass
      if (!contend(error)) {
        throw error;
      }
    });
  }
};
