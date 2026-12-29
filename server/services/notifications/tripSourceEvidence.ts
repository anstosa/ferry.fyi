import { QueryTypes, type Transaction } from "sequelize";
import { NOTIFICATION_TRIP_MAX_LIFETIME_MS } from "shared/contracts/notifications";

import { db } from "~/lib/db";

import type { TripSourceObservation } from "./phaseObservation";

interface TripIdentity {
  crossingKey: string;
  vesselId: string;
  departedAt: Date;
}

// tie public underway evidence to one exact vessel departure
const underwayKey = ({
  crossingKey,
  vesselId,
  departedAt,
}: TripIdentity): string =>
  `${crossingKey}:${vesselId}:${departedAt.getTime() / 1000}`;

// preserve only public identity and source time per observation kind
const sourceEvidence = (observation: TripSourceObservation, now: Date) => {
  // a schedule cancellation identifies the directed crossing
  if (observation.kind === "cancelled") {
    return {
      kind: observation.kind,
      key: observation.crossingKey,
      sourceAt: now,
    };
  }
  // a newer underway departure fences earlier trips on the same vessel
  if (observation.kind === "newer") {
    return {
      kind: observation.kind,
      key: observation.vesselId,
      sourceAt: observation.departedAt,
    };
  }
  return {
    kind: observation.kind,
    key: underwayKey(observation),
    sourceAt: observation.sourceAt,
  };
};

// commit public evidence without rules, devices, trips or provider custody
export const stageTripSourceEvidence = async (
  observations: TripSourceObservation[],
  now: Date,
  transaction: Transaction
): Promise<void> => {
  // avoid source writes for empty refreshes
  if (!observations.length) {
    return;
  }
  const expiresAt = new Date(now.getTime() + NOTIFICATION_TRIP_MAX_LIFETIME_MS);
  const evidence = observations.map((observation) =>
    sourceEvidence(observation, now)
  );
  await db.query("SET LOCAL statement_timeout = '1000ms'", {
    logging: false,
    transaction,
  });
  await db.query(
    `
    INSERT INTO "NotificationTripSourceEvidence" AS e (kind, key, "sourceAt", "expiresAt")
    SELECT kind, key, max("sourceAt"), $expiresAt
    FROM jsonb_to_recordset(CAST($evidence AS jsonb)) s(kind varchar, key varchar, "sourceAt" timestamptz)
    GROUP BY kind, key ORDER BY kind, key
    ON CONFLICT (kind, key) DO UPDATE
      SET "sourceAt" = EXCLUDED."sourceAt", "expiresAt" = EXCLUDED."expiresAt"
      WHERE e."sourceAt" < EXCLUDED."sourceAt"
  `,
    {
      bind: { evidence: JSON.stringify(evidence), expiresAt },
      logging: false,
      transaction,
    }
  );
};

// read committed cancellation or replacement without locking the source
export const isTripSourceCurrent = async (
  { crossingKey, vesselId, departedAt }: TripIdentity,
  transaction: Transaction,
  arrivedAt: Date | null = null
): Promise<boolean> => {
  const [fence] = await db.query<{ blocked: boolean }>(
    `
    SELECT EXISTS (
      SELECT 1 FROM "NotificationTripSourceEvidence"
      WHERE "expiresAt" > statement_timestamp() AND (
        (kind = 'cancelled' AND key = $crossingKey) OR
        (kind = 'newer' AND key = $vesselId AND "sourceAt" > $departedAt
          AND ($arrivedAt::timestamptz IS NULL OR "sourceAt" <= $arrivedAt::timestamptz))
      )
    ) AS blocked
  `,
    {
      bind: { crossingKey, vesselId, departedAt, arrivedAt },
      logging: false,
      transaction,
      type: QueryTypes.SELECT,
    }
  );
  return fence?.blocked === false;
};
