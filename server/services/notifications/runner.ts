import { literal, Op } from "sequelize";

import logger from "~/lib/logger";
import type { PublicVesselStatus } from "~/lib/sailingLifecycleNotifications";
import type { BackgroundRegistry } from "~/lib/serverLifecycle";
import { delay } from "~/lib/time";

import type { NotificationExpansionProgress } from "./expansion";
import type { PublicDuePhase, TripSourceObservation } from "./phaseObservation";
import type { NotificationOwnership } from "./recipients";

type StillOwned = NotificationOwnership;
export type CompatibilityNotificationBatch = (
  until: Date,
  stillOwned: StillOwned
) => Promise<void>;

export interface NotificationRefreshCapture {
  batchAllowed: boolean;
  deliveries: CompatibilityNotificationBatch[];
  markers: (() => void)[];
  phases: PublicDuePhase[];
  trips: TripSourceObservation[];
  vessels: PublicVesselStatus[];
}

const BATCH_LIMIT = 4;
const PAGE_LIMIT = 32;
const EXPANSION_INTERVAL_MS = 1000;
const MAINTENANCE_INTERVAL_MS = 5000;
let registry: BackgroundRegistry | undefined;
let used = 0;
let expanding = false;
let maintaining = false;
let drainingPhases = false;
let phaseWakeRequested = false;
let drainingLegacy = false;
let nextMaintenanceAt = 0;
let expansionProgress: NotificationExpansionProgress = { follows: new Map() };
const batches: {
  deliveries: CompatibilityNotificationBatch[];
  expiresAt: Date;
}[] = [];

// attach only to the existing notifying application's lifecycle owner
export const configureCompatibilityNotificationRunner = (
  background: BackgroundRegistry
): void => {
  // only the existing notifying owner may start the independent poll
  if (registry === background) {
    return;
  }
  registry = background;
  nextMaintenanceAt = 0;
  expansionProgress = { follows: new Map() };
  background.trackTimer(
    setInterval(wakeCompatibilityRunner, EXPANSION_INTERVAL_MS).unref()
  );
  wakeCompatibilityRunner();
};

// reserve before accumulating candidates or consuming any admission markers
export const reserveNotificationRefresh = ():
  NotificationRefreshCapture | undefined => {
  // non-notifying processes have no delivery owner
  if (!registry?.canStart()) {
    return undefined;
  }
  const batchAllowed = used < BATCH_LIMIT;
  // migrated phase staging remains independent of legacy batch capacity
  if (batchAllowed) {
    used += 1;
  }
  return {
    batchAllowed,
    deliveries: [],
    markers: [],
    phases: [],
    trips: [],
    vessels: [],
  };
};

// release an untransferred reservation after failed or lost settlement
export const discardNotificationRefresh = (
  capture: NotificationRefreshCapture
): void => {
  // due-only captures never reserve a legacy slot
  if (capture.batchAllowed) {
    used -= 1;
  }
};

// persist definitive expiry and crash uncertainty with bounded row batches
export const sweepNotificationDeliveries = async (): Promise<void> => {
  const { db } = await import("~/lib/db");
  const { NOTIFICATION_ADMISSION_RECOVERY_MS } = await import("./delivery");
  const { sweepExpiredNotificationInstallations } =
    await import("./installations");
  await sweepExpiredNotificationInstallations();
  // remove abandoned or consumed proof targets even if never presented again
  await db.query(
    `
    WITH outdated AS (
      SELECT id FROM "NotificationRegistrationChallenges"
      WHERE "expiresAt" <= NOW() ORDER BY "expiresAt", id LIMIT 64
      FOR UPDATE SKIP LOCKED
    )
    DELETE FROM "NotificationRegistrationChallenges" c
    USING outdated x WHERE c.id = x.id
  `,
    { logging: false }
  );
  await db.query(
    `WITH expired AS (
       SELECT kind, key FROM "NotificationTripSourceEvidence"
       WHERE "expiresAt" <= NOW()
       ORDER BY "expiresAt", kind, key LIMIT 64 FOR UPDATE SKIP LOCKED
     )
     DELETE FROM "NotificationTripSourceEvidence" e USING expired x
     WHERE e.kind = x.kind AND e.key = x.key`,
    { logging: false }
  );
  await db.query(
    `
    WITH due AS (
      SELECT id FROM "NotificationDeliveryIntents"
      WHERE ((state IN ('pending', 'claimed') AND "expiresAt" <= NOW())
        OR (state = 'admitted' AND "admittedAt" <= NOW() - ($recover * INTERVAL '1 millisecond')))
      ORDER BY "expiresAt", id LIMIT 64 FOR UPDATE SKIP LOCKED
    )
    UPDATE "NotificationDeliveryIntents" i
    SET state = CASE WHEN i.state = 'admitted' THEN 'unknown' ELSE 'expired' END,
      "claimId" = NULL, "claimExpiresAt" = NULL, "updatedAt" = NOW()
    FROM due WHERE i.id = due.id
  `,
    { bind: { recover: NOTIFICATION_ADMISSION_RECOVERY_MS }, logging: false }
  );
  // retain the original phase and terminal keys through crossing eligibility
  await db.query(
    `
    WITH outdated AS (
      SELECT "crossingKey", phase FROM "NotificationDuePhases"
      WHERE "expiresAt" <= NOW() - INTERVAL '4 hours'
      ORDER BY "expiresAt", "crossingKey", phase LIMIT 64 FOR UPDATE SKIP LOCKED
    )
    DELETE FROM "NotificationDuePhases" p USING outdated x
    WHERE p."crossingKey" = x."crossingKey" AND p.phase = x.phase
  `,
    { logging: false }
  );
  // privacy cleanup is bounded and never waits on a held device row
  await db.query(
    `
    WITH outdated AS (
      SELECT t.id FROM "NotificationCurrentTrips" t
      WHERE t."expiresAt" <= NOW() OR EXISTS (
        SELECT 1 FROM "NotificationTripSourceEvidence" e
        WHERE e."expiresAt" > NOW() AND (
          (e.kind = 'cancelled' AND e.key = t."crossingKey") OR
          (e.kind = 'newer' AND e.key = t."vesselId" AND e."sourceAt" > t."departedAt"
            AND NOT EXISTS (
              SELECT 1 FROM "NotificationDuePhases" p
              WHERE p."crossingKey" = t."crossingKey" AND p.phase = 'arrived'
                AND p."vesselId" = t."vesselId" AND p."departedAt" = t."departedAt"
                AND p."automaticEligible" AND p."expiresAt" > NOW() AND p."sourceObservedAt" < e."sourceAt"
            )
          )
        )
      ) OR (
        t.state = 'arrived' AND NOT EXISTS (
          SELECT 1 FROM "NotificationDeliveryIntents" i
          WHERE i."tripId" = t.id AND i."expiresAt" > NOW()
            AND i.state IN ('pending', 'claimed', 'admitted')
        )
      )
      ORDER BY t."expiresAt", t.id LIMIT 64 FOR UPDATE OF t SKIP LOCKED
    )
    DELETE FROM "NotificationCurrentTrips" t USING outdated x WHERE t.id = x.id
  `,
    { logging: false }
  );
};

// drain a finite page of actionable persisted intent references
const sendIntentPage = async (
  stillOwned: StillOwned,
  limit: number
): Promise<void> => {
  const { NotificationDeliveryIntent } = await import("~/models/Notifications");
  const { sendStagedNotificationIntent } = await import("~/lib/push");
  const seen = new Set<string>();
  // renew the query after each outcome to give newly arrived phases precedence
  for (let index = 0; index < limit && stillOwned(); index += 1) {
    const now = new Date();
    const intent = await NotificationDeliveryIntent.findOne({
      attributes: ["id"],
      logging: false,
      order: [
        ["phase", "ASC"],
        ["retryAt", "ASC"],
        ["id", "ASC"],
      ],
      where: {
        id: { [Op.notIn]: [...seen] },
        expiresAt: { [Op.gt]: now },
        [Op.and]: literal(`EXISTS (
          SELECT 1 FROM "NotificationInstallations" d
          WHERE d.id = "NotificationDeliveryIntent"."installationId"
            AND d."targetRejectedAt" IS NULL
        )`),
        [Op.or]: [
          { state: "pending", retryAt: { [Op.lte]: now } },
          { state: "claimed", claimExpiresAt: { [Op.lte]: now } },
        ],
      },
    });
    // a retry can become ready on the next pass after the short backoff
    if (!intent) {
      return;
    }
    seen.add(intent.id);
    await sendStagedNotificationIntent(intent.id, stillOwned);
  }
};

// keep the phase producer independent of complete logical legacy deliveries
const drainPhases = async (signal: AbortSignal): Promise<void> => {
  const stillOwned = () => !signal.aborted;
  // poll briefly for newly materialized phases or physical retry clocks
  for (let poll = 0; poll < 10 && stillOwned(); poll += 1) {
    await sendIntentPage(stillOwned, PAGE_LIMIT);
    await delay(250);
  }
};

// coalesce phase wakes while one bounded drain owns the producer
const wakePhaseDrain = (owner: BackgroundRegistry): void => {
  // shutdown closes any later physical admission
  if (!owner.canStart()) {
    return;
  }
  // remember a wake racing the existing drain's last poll
  if (drainingPhases) {
    phaseWakeRequested = true;
    return;
  }
  phaseWakeRequested = false;
  drainingPhases = true;
  owner
    .runAbortableTask(drainPhases)
    .catch(() => logger.warn("Notification phase submission deferred"))
    .finally(() => {
      drainingPhases = false;
      // a phase materialized near task exit may need a new poll
      if (phaseWakeRequested && owner.canStart()) {
        wakePhaseDrain(owner);
      }
    });
};

// keep legacy batches in committed order while the phase lane progresses
const drainLegacyBatches = async (
  owner: BackgroundRegistry,
  signal: AbortSignal
): Promise<void> => {
  const stillOwned: StillOwned = Object.assign(() => !signal.aborted, {
    signal,
  });
  // wake the phase lane without waiting on a second producer
  stillOwned.beforeAccountSend = () => {
    wakePhaseDrain(owner);
    return Promise.resolve();
  };
  // stop taking legacy reservations when the background owner closes
  while (stillOwned()) {
    const batch = batches.shift();
    // a later transfer will wake the same bounded task
    if (!batch) {
      return;
    }
    try {
      // keep cancellation, delay and legacy lifecycle source order
      for (const send of batch.deliveries) {
        // expired or draining batches cannot start another physical request
        if (!stillOwned() || batch.expiresAt <= new Date()) {
          break;
        }
        await send(batch.expiresAt, stillOwned);
      }
    } finally {
      used -= 1;
    }
  }
};

// start at most one ordered legacy drain under the existing owner
const wakeLegacyDrain = (owner: BackgroundRegistry): void => {
  // active work and queued batches already share the original capacity
  if (!owner.canStart() || drainingLegacy || !batches.length) {
    return;
  }
  drainingLegacy = true;
  owner
    .runAbortableTask((signal) => drainLegacyBatches(owner, signal))
    .catch(() => logger.warn("Legacy notification submission deferred"))
    .finally(() => {
      drainingLegacy = false;
      // discard in-memory transfers when their owner closes admission
      if (!owner.canStart() && registry === owner) {
        used -= batches.length;
        batches.length = 0;
      }
      wakeLegacyDrain(owner);
    });
};

// poll committed work independently of the next source refresh
const wakeCompatibilityRunner = (): void => {
  const owner = registry;
  // no local work can be started while shutdown drains the provider
  if (!owner?.canStart()) {
    return;
  }
  // expand while the provider or maintenance lane is busy
  if (!expanding) {
    expanding = true;
    owner
      .runAbortableTask(async (signal) => {
        const { expandNotificationPhases } = await import("./expansion");
        return expandNotificationPhases(
          () => !signal.aborted,
          expansionProgress
        );
      })
      .then((hasPhases) => {
        // start delivery after this cycle has had a chance to materialize work
        if (hasPhases) {
          wakePhaseDrain(owner);
        }
      })
      .catch(() => logger.warn("Notification expansion deferred"))
      .finally(() => {
        expanding = false;
      });
  }
  // maintenance must never delay short-lived phase materialization
  if (!maintaining && Date.now() >= nextMaintenanceAt) {
    maintaining = true;
    nextMaintenanceAt = Date.now() + MAINTENANCE_INTERVAL_MS;
    owner
      .runAbortableTask(async (signal) => {
        const { cleanupArrivedRules } = await import("./expansion");
        await sweepNotificationDeliveries();
        // avoid opening more transactions during owner drain
        if (!signal.aborted) {
          await cleanupArrivedRules();
        }
      })
      .catch(() => logger.warn("Notification maintenance deferred"))
      .finally(() => {
        maintaining = false;
      });
  }
};

// publish markers and transfer reserved work after definitive database settlement
export const commitNotificationRefresh = (
  capture: NotificationRefreshCapture
): void => {
  // loss of the background owner invalidates any in-memory transfer
  if (!registry?.canStart()) {
    discardNotificationRefresh(capture);
    return;
  }
  // consume admission markers only for the actual reserved transfer
  if (capture.batchAllowed) {
    capture.markers.forEach((commit) => commit());
    // empty batches do not occupy a long-running recipient slot
    if (capture.deliveries.length) {
      batches.push({
        deliveries: capture.deliveries,
        expiresAt: new Date(Date.now() + 300_000),
      });
    } else {
      used -= 1;
    }
  }
  wakeCompatibilityRunner();
  wakePhaseDrain(registry);
  wakeLegacyDrain(registry);
};
