import { randomUUID } from "node:crypto";

import {
  NOTIFICATION_TRIP_MAX_LIFETIME_MS,
  type NotificationTripHint,
  type NotificationTripRequest,
  type NotificationTripResponse,
  type NotificationTripStopRequest,
} from "shared/contracts/notifications";

import { toWsfDate } from "~/lib/wsf/date";
import { NotificationCurrentTrip } from "~/models/Notifications";
import { Schedule } from "~/models/Schedule";
import { Vessel } from "~/models/Vessel";

import { NotificationError } from "./errors";
import { preserveStagedArrival } from "./expansion";
import {
  installationExpiresAt,
  isReadyInstallation,
  withLockedInstallations,
} from "./installations";
import { isTripSourceCurrent } from "./tripSourceEvidence";

const MAX_STATUS_AGE_MS = 3 * 60 * 1000;

// normalize public left dock identity to the same units as wsf date parsing
const departureSeconds = (time: number): number =>
  Math.round(time > 100_000_000_000 ? time / 1000 : time);

// require both source and receipt freshness on this vessel
const isFresh = (time: number | null, nowMs: number): time is number =>
  time !== null &&
  Number.isSafeInteger(time) &&
  time <= nowMs &&
  time >= nowMs - MAX_STATUS_AGE_MS;

// resolve one live underway crossing from public wsf evidence
export const resolveAutomaticNotificationCrossing = (
  request: NotificationTripHint,
  now: Date
) => {
  const vessel = Vessel.getByIndex(request.vesselId);
  const nowMs = now.getTime();
  const departedAtMs = request.departedAt * 1000;
  const expiresAt = new Date(departedAtMs + NOTIFICATION_TRIP_MAX_LIFETIME_MS);
  // reject stale or mismatched current observations
  if (
    !vessel ||
    vessel.statusInService !== true ||
    vessel.inService !== true ||
    vessel.inMaintenance ||
    vessel.isAtDock !== false ||
    !isFresh(vessel.statusSourceObservedAtMs, nowMs) ||
    !isFresh(vessel.statusUpdatedAt, nowMs) ||
    departureSeconds(vessel.statusDepartedAtSeconds) !== request.departedAt ||
    departedAtMs > vessel.statusSourceObservedAtMs ||
    String(vessel.departingTerminalId) !== request.departureTerminalId ||
    String(vessel.arrivingTerminalId) !== request.arrivalTerminalId ||
    expiresAt <= now ||
    !Number.isSafeInteger(vessel.scheduledDepartureTime) ||
    vessel.scheduledDepartureTime <= 0
  ) {
    return null;
  }
  const scheduledDeparture = vessel.scheduledDepartureTime;
  const serviceDate = toWsfDate(scheduledDeparture);
  const schedule = Schedule.getByIndex(
    Schedule.generateKey(
      request.departureTerminalId,
      request.arrivalTerminalId,
      serviceDate
    )
  );
  const matches = schedule?.slots.filter(
    (slot) =>
      slot.time === scheduledDeparture &&
      slot.mateId === request.arrivalTerminalId
  );
  const slot = matches?.[0];
  // require a single uncancelled directed departure assigned to the live vessel
  if (
    matches?.length !== 1 ||
    !slot ||
    slot.crossing?.isCancelled ||
    slot.cancellationReason ||
    slot.vessel?.id !== request.vesselId
  ) {
    return null;
  }
  return {
    arrivalTerminalId: request.arrivalTerminalId,
    crossingKey: `${serviceDate}:${request.departureTerminalId}:${request.arrivalTerminalId}:${scheduledDeparture}`,
    departedAt: new Date(departedAtMs),
    departureTerminalId: request.departureTerminalId,
    expiresAt,
    lastUnderwaySourceAt: new Date(vessel.statusSourceObservedAtMs),
    scheduledDepartureAt: new Date(scheduledDeparture * 1000),
    serviceDate,
    vesselId: request.vesselId,
  };
};

// expose only the temporary trip identity and validity window
const activeTrip = (
  row: NotificationCurrentTrip
): NotificationTripResponse => ({
  expiresAtMs: row.expiresAt.getTime(),
  status: "active",
  tripId: row.id,
});

// enroll the detecting installation without requiring an account
export const enrollNotificationTrip = (
  capabilityDigest: string,
  request: NotificationTripRequest
): Promise<NotificationTripResponse> =>
  withLockedInstallations(
    { capabilityDigest },
    async ([installation], transaction) => {
      const now = new Date();
      // require a verified and currently valid destination
      if (!isReadyInstallation(installation, now)) {
        throw new NotificationError("not_found");
      }
      // reject enrollment against a replaced installation
      if (installation.id !== request.expectedInstallationId) {
        throw new NotificationError("conflict");
      }
      const crossing = resolveAutomaticNotificationCrossing(request, now);
      // fail closed while wsf evidence is stale or ambiguous
      if (!crossing || !(await isTripSourceCurrent(crossing, transaction))) {
        throw new NotificationError("trip_unavailable");
      }
      const installationId = installation.id;
      const existing = await NotificationCurrentTrip.findOne({
        lock: transaction.LOCK.UPDATE,
        logging: false,
        transaction,
        where: { installationId, state: "active" },
      });
      // renew the idle registration from this authorized foreground request
      await installation.update(
        {
          expiresAt: installationExpiresAt(now, installation.subject),
          lastSeenAt: now,
        },
        { logging: false, transaction }
      );
      // keep a repeated observation tied to the original trip and expiry
      if (
        existing &&
        existing.expiresAt > now &&
        existing.crossingKey === crossing.crossingKey &&
        existing.vesselId === crossing.vesselId &&
        existing.departedAt.getTime() === crossing.departedAt.getTime()
      ) {
        // preserve the newest confirmed source observation
        if (existing.lastUnderwaySourceAt < crossing.lastUnderwaySourceAt) {
          await existing.update(
            { lastUnderwaySourceAt: crossing.lastUnderwaySourceAt },
            { logging: false, transaction }
          );
        }
        return activeTrip(existing);
      }
      // keep a delayed request from replacing a newer active crossing
      if (
        existing &&
        existing.expiresAt > now &&
        existing.departedAt >= crossing.departedAt
      ) {
        throw new NotificationError("trip_unavailable");
      }
      const completed = await NotificationCurrentTrip.count({
        logging: false,
        transaction,
        where: {
          crossingKey: crossing.crossingKey,
          departedAt: crossing.departedAt,
          installationId,
          state: "arrived",
        },
      });
      // never reopen an arrival using obsolete underway evidence
      if (completed) {
        throw new NotificationError("trip_unavailable");
      }
      // keep a qualified old arrival when the enrollment wins the device lock
      if (
        existing &&
        !(await preserveStagedArrival(installation, existing, transaction))
      ) {
        await existing.destroy({ logging: false, transaction });
      }
      const trip = await NotificationCurrentTrip.create(
        { ...crossing, id: randomUUID(), installationId, state: "active" },
        { logging: false, transaction }
      );
      return activeTrip(trip);
    }
  );

// stop only the named trip on the capability's installation
export const stopNotificationTrip = (
  capabilityDigest: string,
  request: NotificationTripStopRequest
): Promise<void> =>
  withLockedInstallations(
    { capabilityDigest },
    async ([installation], transaction) => {
      // repeat a stop safely after installation revocation
      if (!installation) {
        return;
      }
      await NotificationCurrentTrip.destroy({
        logging: false,
        transaction,
        where: { id: request.tripId, installationId: installation.id },
      });
    }
  );
