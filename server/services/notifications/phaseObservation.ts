import type { Transaction } from "sequelize";
import type { NotificationCrossingPhase } from "shared/contracts/notifications";

import { db } from "~/lib/db";

export interface PublicDuePhase {
  crossingKey: string;
  phase: NotificationCrossingPhase;
  serviceDate: string;
  scheduledDepartureAt: Date;
  vesselId: string;
  departureTerminalId: string;
  arrivalTerminalId: string;
  departedAt: Date | null;
  estimatedArrivalAt: Date | null;
  observedAt: Date;
  sourceObservedAt: Date | null;
  publicUnderwayAt?: Date;
  explicitEligible: boolean;
  automaticEligible: boolean;
  expiresAt: Date;
}

export type TripSourceObservation =
  | { kind: "cancelled"; crossingKey: string }
  | { kind: "newer"; vesselId: string; departedAt: Date }
  | {
      kind: "underway";
      crossingKey: string;
      vesselId: string;
      departedAt: Date;
      sourceAt: Date;
    };

// stage only compact public fields with a bounded sql lifetime
export const stageNotificationPhases = async (
  phases: PublicDuePhase[],
  transaction: Transaction
): Promise<void> => {
  // no recipient locks or provider work in the observation transaction
  if (!phases.length) {
    return;
  }
  const unique = new Map<string, PublicDuePhase>();
  // avoid conflicting updates from duplicate public schedule views
  for (const phase of phases) {
    const key = `${phase.crossingKey}:${phase.phase}`;
    const previous = unique.get(key);
    // keep the first source evidence and record any additional origin
    unique.set(
      key,
      previous && (previous.automaticEligible || !phase.automaticEligible)
        ? {
            ...previous,
            explicitEligible:
              phase.explicitEligible || previous.explicitEligible,
          }
        : {
            ...phase,
            explicitEligible:
              phase.explicitEligible || Boolean(previous?.explicitEligible),
          }
    );
  }
  await db.query("SET LOCAL statement_timeout = '1000ms'", {
    logging: false,
    transaction,
  });
  await db.query(
    `
    INSERT INTO "NotificationDuePhases" AS staged (
      "crossingKey", phase, "serviceDate", "scheduledDepartureAt", "vesselId",
      "departureTerminalId", "arrivalTerminalId", "departedAt", "estimatedArrivalAt",
      "observedAt", "sourceObservedAt", "publicUnderwayAt", "explicitEligible", "automaticEligible", "expiresAt"
    )
    SELECT p."crossingKey", p.phase, p."serviceDate", p."scheduledDepartureAt", p."vesselId",
      p."departureTerminalId", p."arrivalTerminalId", p."departedAt", p."estimatedArrivalAt",
      p."observedAt", p."sourceObservedAt", p."publicUnderwayAt", p."explicitEligible", p."automaticEligible", p."expiresAt"
    FROM jsonb_to_recordset(CAST($phases AS jsonb)) AS p(
      "crossingKey" varchar, phase varchar, "serviceDate" date, "scheduledDepartureAt" timestamptz,
      "vesselId" varchar, "departureTerminalId" varchar, "arrivalTerminalId" varchar,
      "departedAt" timestamptz, "estimatedArrivalAt" timestamptz, "observedAt" timestamptz,
      "sourceObservedAt" timestamptz, "publicUnderwayAt" timestamptz,
      "explicitEligible" boolean, "automaticEligible" boolean, "expiresAt" timestamptz
    )
    WHERE p."expiresAt" > CURRENT_TIMESTAMP
    ORDER BY p."crossingKey", p.phase
    ON CONFLICT ("crossingKey", phase) DO UPDATE
      SET "explicitEligible" = staged."explicitEligible" OR EXCLUDED."explicitEligible",
        "vesselId" = CASE WHEN EXCLUDED."automaticEligible" THEN EXCLUDED."vesselId" ELSE staged."vesselId" END,
        "departedAt" = CASE WHEN EXCLUDED."automaticEligible" THEN EXCLUDED."departedAt" ELSE staged."departedAt" END,
        "sourceObservedAt" = CASE WHEN EXCLUDED."automaticEligible" THEN EXCLUDED."sourceObservedAt" ELSE staged."sourceObservedAt" END,
        "publicUnderwayAt" = COALESCE(staged."publicUnderwayAt", EXCLUDED."publicUnderwayAt"),
        "automaticEligible" = staged."automaticEligible" OR EXCLUDED."automaticEligible",
        "updatedAt" = NOW()
    WHERE staged."expiresAt" > CURRENT_TIMESTAMP
      AND ((NOT staged."explicitEligible" AND EXCLUDED."explicitEligible")
        OR (NOT staged."automaticEligible" AND EXCLUDED."automaticEligible"))
  `,
    {
      bind: { phases: JSON.stringify([...unique.values()]) },
      logging: false,
      transaction,
    }
  );
};

// recover public captured crossings without enumerating rider or device identities
export const projectCapturedTripSources = async (
  vessels: import("~/lib/sailingLifecycleNotifications").PublicVesselStatus[],
  trips: TripSourceObservation[],
  now: Date,
  transaction: Transaction
): Promise<PublicDuePhase[]> => {
  const {
    anchorQualifiedPhase,
    projectCapturedArrival,
    qualifyPublicPhaseStatus,
  } = await import("~/lib/sailingLifecycleNotifications");
  const byVessel = new Map(
    vessels.flatMap((sample) => {
      const qualified = qualifyPublicPhaseStatus(sample, now);
      return qualified ? [[qualified.vesselId, qualified] as const] : [];
    })
  );
  // no storage scan for a non-notifying or stale refresh
  if (!byVessel.size) {
    return [];
  }
  const { QueryTypes } = await import("sequelize");
  await db.query("SET LOCAL statement_timeout = '1000ms'", {
    logging: false,
    transaction,
  });
  const crossings = await db.query<
    Pick<
      PublicDuePhase,
      | "crossingKey"
      | "serviceDate"
      | "scheduledDepartureAt"
      | "vesselId"
      | "departureTerminalId"
      | "arrivalTerminalId"
      | "departedAt"
    > & { hasArrivalAnchor: boolean; publicUnderwayAt: Date | null }
  >(
    `
    SELECT t."crossingKey", t."serviceDate", t."scheduledDepartureAt", t."vesselId",
      t."departureTerminalId", t."arrivalTerminalId", t."departedAt", BOOL_OR(
        t."lastUnderwaySourceAt" < s."sourceAt" AND
        s."sourceAt" <= t."lastUnderwaySourceAt" + INTERVAL '10 minutes'
      ) AS "hasArrivalAnchor", MAX(e."sourceAt") AS "publicUnderwayAt"
    FROM "NotificationCurrentTrips" t
    JOIN jsonb_to_recordset(CAST($samples AS jsonb))
      s("vesselId" varchar, "departedAt" timestamptz, "sourceAt" timestamptz)
      ON t."vesselId" = s."vesselId" AND t."departedAt" = s."departedAt"
    LEFT JOIN "NotificationTripSourceEvidence" e ON e.kind = 'underway'
      AND e.key = concat(t."crossingKey", ':', t."vesselId", ':', EXTRACT(EPOCH FROM t."departedAt")::bigint)
      AND e."sourceAt" < s."sourceAt" AND s."sourceAt" <= e."sourceAt" + INTERVAL '10 minutes'
      AND e."expiresAt" > NOW()
    WHERE t.state = 'active' AND t."expiresAt" > NOW()
    GROUP BY t."crossingKey", t."serviceDate", t."scheduledDepartureAt", t."vesselId",
      t."departureTerminalId", t."arrivalTerminalId", t."departedAt"
    ORDER BY t."crossingKey", t."vesselId" LIMIT 128
  `,
    {
      type: QueryTypes.SELECT,
      logging: false,
      transaction,
      bind: {
        samples: JSON.stringify(
          [...byVessel.values()].map((sample) => ({
            vesselId: sample.vesselId,
            departedAt: new Date(sample.departedAt * 1000),
            sourceAt: new Date(sample.sourceAt),
          }))
        ),
      },
    }
  );
  const cancelled = new Set(
    trips.flatMap((observation) =>
      observation.kind === "cancelled" ? [observation.crossingKey] : []
    )
  );
  const due: PublicDuePhase[] = [];
  // prefer the captured crossing identity over a rolled-over cache slot
  for (const { hasArrivalAnchor, publicUnderwayAt, ...crossing } of crossings) {
    const sample = byVessel.get(crossing.vesselId);
    // positively cancelled crossings cannot generate new arrivals
    if (!sample || cancelled.has(crossing.crossingKey)) {
      continue;
    }
    // an invalid transition must not reserve the shared due key
    const observedDock =
      hasArrivalAnchor || publicUnderwayAt
        ? projectCapturedArrival(crossing, sample, now)
        : null;
    if (observedDock) {
      const arrival = anchorQualifiedPhase(observedDock, now);
      // preserve the first eligible deadline across repeated observation
      if (arrival) {
        due.push({
          ...arrival,
          publicUnderwayAt: publicUnderwayAt ?? undefined,
        });
      }
    }
    // maintain same-crossing underway continuity across service day turnover
    if (
      sample.isAtDock === false &&
      typeof sample.sourceAt === "number" &&
      crossing.departedAt &&
      sample.origin === crossing.departureTerminalId &&
      sample.destination === crossing.arrivalTerminalId
    ) {
      trips.push({
        kind: "underway",
        crossingKey: crossing.crossingKey,
        vesselId: crossing.vesselId,
        departedAt: crossing.departedAt,
        sourceAt: new Date(sample.sourceAt),
      });
    }
  }
  // retire older trips when a fresh underway sample proves newer departure
  for (const sample of byVessel.values()) {
    // old or docked samples cannot prove a new crossing
    if (sample.isAtDock === false && sample.departedAt) {
      trips.push({
        kind: "newer",
        vesselId: sample.vesselId,
        departedAt: new Date(Math.round(sample.departedAt) * 1000),
      });
    }
  }
  return due;
};
