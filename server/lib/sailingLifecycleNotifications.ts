import { DateTime } from "luxon";
import type { MapPoint } from "shared/contracts/cameras";
import type { Slot } from "shared/contracts/schedules";
import type { Vessel } from "shared/contracts/vessels";
import { values } from "shared/lib/objects";

import { sendPush } from "~/lib/push";
import { getSubscribedTerminalPushMessages } from "~/lib/pushSubscriptions";
import { toWsfDate } from "~/lib/wsf/date";
import { Schedule } from "~/models/Schedule";
import { Terminal } from "~/models/Terminal";
import { Vessel as VesselModel } from "~/models/Vessel";
import type {
  PublicDuePhase,
  TripSourceObservation,
} from "~/services/notifications/phaseObservation";

const ALERT_CHANNEL = "sailing-updates";
const BOARDING_DOCK_GRACE_SECONDS = 10 * 60;
const DEPARTURE_GRACE_SECONDS = 10 * 60;
const ARRIVAL_DOCK_GRACE_SECONDS = 10 * 60;
const MAX_PRE_DEPARTURE_SECONDS = 3 * 60 * 60;
const MAX_POST_ARRIVAL_SECONDS = 30 * 60;
const NOTABLE_DELAY_SECONDS = 3 * 60;
const TERMINAL_DISTANCE_MILES = 0.35;
const EARTH_RADIUS_MILES = 3958.8;

export type SailingLifecycleEventType =
  "arrived" | "departed" | "prepare-board" | "prepare-disembark";

export interface SailingLifecycleNotificationEvent {
  arrivalTime: number | null;
  departedTime: number | null;
  dockedTime: number | null;
  estimatedArrivalTime: number | null;
  key: string;
  mateId: string;
  routeDate: string;
  terminalId: string;
  time: number;
  type: SailingLifecycleEventType;
  vesselName: string;
}

interface SailingLifecycleCandidate {
  arrivalTime: number | null;
  departedTime: number | null;
  dockedTime: number | null;
  estimatedArrivalTime: number | null;
  isAtDepartureDock: boolean;
  key: string;
  mateId: string;
  routeDate: string;
  terminalId: string;
  time: number;
  vesselName: string;
}

interface SailingLifecycleNotificationContent {
  body: string;
  title: string;
  url: string;
}

const sentLifecycleEventsByKey = new Map<
  string,
  Set<SailingLifecycleEventType>
>();

// notification state reset
export const resetSailingLifecycleNotificationState = (): void => {
  sentLifecycleEventsByKey.clear();
  qualifiedUnderway.clear();
  qualifiedPhaseValidity.clear();
};

// timestamp normalizer
const normalizeTimestampSeconds = (time?: number | null): number | null => {
  // missing timestamp guard
  if (!time) {
    return null;
  }
  // millisecond timestamp guard
  if (time > 100_000_000_000) {
    return Math.round(time / 1000);
  }
  return time;
};

// radians conversion
const toRadians = (degrees: number): number => {
  return (degrees * Math.PI) / 180;
};

// terminal distance
const getDistanceMiles = (first: MapPoint, second: MapPoint): number => {
  const latitudeDelta = toRadians(second.latitude - first.latitude);
  const longitudeDelta = toRadians(second.longitude - first.longitude);
  const firstLatitude = toRadians(first.latitude);
  const secondLatitude = toRadians(second.latitude);
  const haversine =
    Math.sin(latitudeDelta / 2) * Math.sin(latitudeDelta / 2) +
    Math.cos(firstLatitude) *
      Math.cos(secondLatitude) *
      Math.sin(longitudeDelta / 2) *
      Math.sin(longitudeDelta / 2);
  return (
    EARTH_RADIUS_MILES *
    2 *
    Math.atan2(Math.sqrt(haversine), Math.sqrt(1 - haversine))
  );
};

// vessel terminal proximity
const isVesselNearTerminal = (vessel: Vessel, terminal: Terminal): boolean => {
  // location guard
  if (!vessel.location) {
    return false;
  }
  return (
    getDistanceMiles(vessel.location, terminal.location) <=
    TERMINAL_DISTANCE_MILES
  );
};

// docked at departure
const isAtDepartureDock = ({
  now,
  slot,
  terminal,
  vessel,
}: {
  now: number;
  slot: Slot;
  terminal: Terminal;
  vessel: Vessel;
}): boolean => {
  // dock status guard
  if (!vessel.isAtDock) {
    return false;
  }
  // sailing time guard
  if (now > slot.time + BOARDING_DOCK_GRACE_SECONDS) {
    return false;
  }
  const vesselTerminalIds = [
    vessel.departingTerminalId,
    vessel.arrivingTerminalId,
  ].map((terminalId) => String(terminalId ?? ""));
  return (
    vesselTerminalIds.includes(terminal.id) ||
    isVesselNearTerminal(vessel, terminal)
  );
};

// projected arrival time
const getEstimatedArrivalTime = (slot: Slot, vessel: Vessel): number | null => {
  const vesselEta = normalizeTimestampSeconds(vessel.estimatedArrivalTime);
  // vessel eta guard
  if (vesselEta) {
    return vesselEta;
  }
  const { gpsDelay } = vessel;
  // GPS arrival guard
  if (gpsDelay) {
    return gpsDelay.signals.scheduledArrivalTime + gpsDelay.delaySeconds;
  }
  return normalizeTimestampSeconds(slot.arrivalTime);
};

// active route window
const isInActiveSailingWindow = ({
  arrivalTime,
  now,
  slot,
}: {
  arrivalTime: number | null;
  now: number;
  slot: Slot;
}): boolean => {
  const windowStart = slot.time - MAX_PRE_DEPARTURE_SECONDS;
  const windowEnd = (arrivalTime ?? slot.time) + MAX_POST_ARRIVAL_SECONDS;
  return now >= windowStart && now <= windowEnd;
};

// candidate key
const getSailingLifecycleKey = (schedule: Schedule, slot: Slot): string => {
  return [schedule.terminalId, schedule.mateId, slot.time, slot.vessel.id].join(
    ":"
  );
};

// build candidate
const getSailingLifecycleCandidate = ({
  now,
  schedule,
  slot,
}: {
  now: number;
  schedule: Schedule;
  slot: Slot;
}): SailingLifecycleCandidate | null => {
  // cancelled sailing guard
  if (slot.crossing?.isCancelled || slot.cancellationReason) {
    return null;
  }
  const terminal = Terminal.getByIndex(schedule.terminalId);
  const mate = Terminal.getByIndex(schedule.mateId);
  const vessel = VesselModel.getByIndex(slot.vessel.id) ?? slot.vessel;
  // route data guard
  if (!terminal || !mate || !vessel?.id) {
    return null;
  }
  const estimatedArrivalTime = getEstimatedArrivalTime(slot, vessel);
  // active window guard
  if (
    !isInActiveSailingWindow({ arrivalTime: estimatedArrivalTime, now, slot })
  ) {
    return null;
  }
  const departedTime = normalizeTimestampSeconds(vessel.departedTime);
  const dockedTime = normalizeTimestampSeconds(vessel.dockedTime);
  return {
    arrivalTime: normalizeTimestampSeconds(slot.arrivalTime),
    departedTime,
    dockedTime,
    estimatedArrivalTime,
    isAtDepartureDock: isAtDepartureDock({ now, slot, terminal, vessel }),
    key: getSailingLifecycleKey(schedule, slot),
    mateId: schedule.mateId,
    routeDate: schedule.date,
    terminalId: schedule.terminalId,
    time: slot.time,
    vesselName: vessel.name,
  };
};

// sent event guard
const hasSentEvent = (
  candidate: SailingLifecycleCandidate,
  type: SailingLifecycleEventType,
  state: typeof sentLifecycleEventsByKey
): boolean => {
  return state.get(candidate.key)?.has(type) ?? false;
};

// event mark
const markEventSent = (
  candidate: SailingLifecycleCandidate,
  type: SailingLifecycleEventType,
  state: typeof sentLifecycleEventsByKey
): void => {
  const sentEvents = state.get(candidate.key) ?? new Set();
  sentEvents.add(type);
  state.set(candidate.key, sentEvents);
};

// build event
const createEvent = (
  candidate: SailingLifecycleCandidate,
  type: SailingLifecycleEventType
): SailingLifecycleNotificationEvent => {
  return { ...candidate, type };
};

// event conditions
const getCandidateEvents = ({
  candidate,
  now,
  includeLegacy,
  state,
}: {
  candidate: SailingLifecycleCandidate;
  now: number;
  includeLegacy: boolean;
  state: typeof sentLifecycleEventsByKey;
}): SailingLifecycleNotificationEvent[] => {
  const events: SailingLifecycleNotificationEvent[] = [];
  const recentDocking =
    candidate.dockedTime !== null &&
    now >= candidate.dockedTime &&
    now - candidate.dockedTime <= ARRIVAL_DOCK_GRACE_SECONDS;
  const recentDeparture =
    candidate.departedTime !== null &&
    now >= candidate.departedTime &&
    now - candidate.departedTime <= DEPARTURE_GRACE_SECONDS;
  // boarding event guard
  if (
    includeLegacy &&
    candidate.isAtDepartureDock &&
    recentDocking &&
    !hasSentEvent(candidate, "prepare-board", state)
  ) {
    events.push(createEvent(candidate, "prepare-board"));
    markEventSent(candidate, "prepare-board", state);
  }
  // departure event guard
  if (
    includeLegacy &&
    recentDeparture &&
    !hasSentEvent(candidate, "departed", state)
  ) {
    events.push(createEvent(candidate, "departed"));
    markEventSent(candidate, "departed", state);
  }
  return events;
};

// lifecycle events
export const getSailingLifecycleNotificationEvents = (
  schedules: Schedule[] = values(Schedule.getAll()),
  now: number = DateTime.local().toSeconds(),
  includeLegacy = true,
  state = sentLifecycleEventsByKey
): SailingLifecycleNotificationEvent[] => {
  const activeKeys = new Set<string>();
  const events: SailingLifecycleNotificationEvent[] = [];
  // schedule scan
  schedules.forEach((schedule) => {
    // service day guard
    if (schedule.date !== toWsfDate()) {
      return;
    }
    // slot scan
    schedule.slots.forEach((slot) => {
      const candidate = getSailingLifecycleCandidate({ now, schedule, slot });
      // candidate guard
      if (!candidate) {
        return;
      }
      activeKeys.add(candidate.key);
      events.push(
        ...getCandidateEvents({ candidate, now, includeLegacy, state })
      );
    });
  });
  state.forEach((_, key) => {
    // stale event state guard
    if (includeLegacy && !activeKeys.has(key)) {
      state.delete(key);
    }
  });
  return events;
};

// route path
const getSailingUrl = (
  terminal: Terminal,
  mate: Terminal,
  event: SailingLifecycleNotificationEvent
): string => {
  const url = new URL(`${process.env.BASE_URL}/${terminal.slug}/${mate.slug}`);
  url.searchParams.set("date", event.routeDate);
  url.searchParams.set("sailing", String(event.time));
  url.searchParams.set("tab", "sailing");
  return url.toString();
};

// delay copy
const getDelayDescription = (delaySeconds: number | null): string => {
  // delay threshold guard
  if (delaySeconds !== null && delaySeconds > NOTABLE_DELAY_SECONDS) {
    return `${Math.round(delaySeconds / 60)} mins late`;
  }
  return "on time";
};

// board instruction
const getBoardingInstruction = (terminal: Terminal): string => {
  const walkOnTarget = terminal.hasOverheadLoading
    ? "the overhead passenger loading area"
    : "the dock";
  return `Return to your vehicle. Walk-on passengers should report to ${walkOnTarget}.`;
};

// disembark instruction
const getDisembarkInstruction = (mate: Terminal): string => {
  const walkOnTarget = mate.hasOverheadLoading
    ? "the front of the passenger cabin"
    : "the front of the car deck";
  return `Return to your vehicle. Walk-on passengers should report to ${walkOnTarget}.`;
};

// message content
export const formatSailingLifecycleNotification = (
  event: SailingLifecycleNotificationEvent
): SailingLifecycleNotificationContent | null => {
  const terminal = Terminal.getByIndex(event.terminalId);
  const mate = Terminal.getByIndex(event.mateId);
  // route data guard
  if (!terminal || !mate) {
    return null;
  }
  const url = getSailingUrl(terminal, mate, event);
  // boarding notification
  if (event.type === "prepare-board") {
    return {
      body: `${event.vesselName} has docked. ${getBoardingInstruction(terminal)}`,
      title: "Prepare to board",
      url,
    };
  }
  // departure notification
  if (event.type === "departed") {
    const delaySeconds = event.departedTime
      ? event.departedTime - event.time
      : null;
    return {
      body: `${event.vesselName} departed ${getDelayDescription(delaySeconds)}.`,
      title: "Vessel has departed",
      url,
    };
  }
  // disembark notification
  if (event.type === "prepare-disembark") {
    return {
      body: `${event.vesselName} is about 5 mins from ${mate.name}. ${getDisembarkInstruction(mate)}`,
      title: "Prepare to disembark",
      url,
    };
  }
  const delaySeconds =
    event.dockedTime && event.arrivalTime
      ? event.dockedTime - event.arrivalTime
      : null;
  return {
    body: `${event.vesselName} arrived ${getDelayDescription(delaySeconds)}.`,
    title: "Vessel has arrived",
    url,
  };
};

// subscribed one-time messages
const getSubscribedSailingMessages = (
  event: SailingLifecycleNotificationEvent,
  content: SailingLifecycleNotificationContent,
  expiresAt: Date
) => {
  return getSubscribedTerminalPushMessages({
    channel: ALERT_CHANNEL,
    expiresAt,
    data: {
      body: content.body,
      date: String(Math.floor(Date.now() / 1000)),
      terminalId: event.terminalId,
      title: content.title,
      url: content.url,
    },
    departureTerminalId: event.terminalId,
    departureTimes: [event.time],
    oneTimeOnly: true,
    terminalIds: [event.terminalId, event.mateId],
  });
};

const PHASE_FRESH_MS = 180_000;
const DOCK_AFTER_UNDERWAY_MS = 600_000;
const PHASE_LIFETIME_MS = 300_000;
const CROSSING_LIFETIME_MS = 4 * 60 * 60 * 1000;

const qualifiedUnderway = new Map<
  string,
  {
    crossingKey: string;
    departedAtMs: number;
    sourceAtMs: number;
  }
>();

const qualifiedPhaseValidity = new Map<
  string,
  {
    observedAt: Date;
    expiresAt: Date;
    retainUntilMs: number;
    estimatedArrivalAt: Date | null;
  }
>();

// retain the qualified phase deadline through failed staging and repeated polls
export const anchorQualifiedPhase = (
  phase: PublicDuePhase,
  now: Date
): PublicDuePhase | null => {
  const key = `${phase.crossingKey}:${phase.phase}`;
  const anchor = qualifiedPhaseValidity.get(key) ?? {
    observedAt: phase.observedAt,
    expiresAt: phase.expiresAt,
    estimatedArrivalAt: phase.estimatedArrivalAt,
    retainUntilMs:
      (phase.departedAt ?? phase.observedAt).getTime() + CROSSING_LIFETIME_MS,
  };
  // never create a replacement validity window during the same crossing
  if (anchor.expiresAt <= now) {
    return null;
  }
  qualifiedPhaseValidity.set(key, anchor);
  return {
    ...phase,
    observedAt: anchor.observedAt,
    estimatedArrivalAt: anchor.estimatedArrivalAt,
    expiresAt: anchor.expiresAt,
  };
};

// expire notification-only evidence independently of legacy send markers
const pruneQualifiedEvidence = (now: Date): void => {
  const before = now.getTime() - CROSSING_LIFETIME_MS;
  // keep only possible live crossings for each vessel
  for (const [vesselId, evidence] of qualifiedUnderway) {
    if (evidence.departedAtMs <= before) {
      qualifiedUnderway.delete(vesselId);
    }
  }
  // an expired phase stays ineligible until its crossing is outside the cap
  for (const [key, evidence] of qualifiedPhaseValidity) {
    if (evidence.retainUntilMs <= now.getTime()) {
      qualifiedPhaseValidity.delete(key);
    }
  }
};

// capture legacy categories only when a runner batch has room
export const captureSailingLifecycleNotifications = (
  now: Date,
  includeLegacy: boolean
) => {
  const schedules = values(Schedule.getAll());
  const state = new Map(
    [...sentLifecycleEventsByKey].map(([key, markers]) => [
      key,
      new Set(markers),
    ])
  );
  const legacy = includeLegacy
    ? getSailingLifecycleNotificationEvents(
        schedules,
        now.getTime() / 1000,
        true,
        state
      )
    : [];
  pruneQualifiedEvidence(now);
  const nowMs = now.getTime();
  const explicitServiceDate = toWsfDate(nowMs / 1000);
  const due: PublicDuePhase[] = [];
  const trips: TripSourceObservation[] = [];
  // capture current public status before leaving the overlap guard
  for (const schedule of schedules) {
    // process only the live pacific service day
    if (
      Math.abs(now.getTime() / 1000 - (schedule.slots[0]?.time ?? 0)) >
      48 * 60 * 60
    ) {
      continue;
    }
    // project each unique directed crossing
    for (const slot of schedule.slots) {
      const crossingKey = `${schedule.date}:${schedule.terminalId}:${schedule.mateId}:${slot.time}`;
      // affirmative cancellation also closes trips when no vessel is assigned
      if (slot.crossing?.isCancelled || slot.cancellationReason) {
        trips.push({ crossingKey, kind: "cancelled" });
        continue;
      }
      const terminal = Terminal.getByIndex(schedule.terminalId);
      const mate = Terminal.getByIndex(schedule.mateId);
      const vessel = VesselModel.getByIndex(slot.vessel.id);
      // require canonical crossing metadata for durable staging
      if (!terminal || !mate || !vessel) {
        continue;
      }
      const sample = qualifyPublicPhaseStatus(
        getPublicVesselStatus(vessel),
        now
      );
      // shared phase keys require live evidence even without current recipients
      if (!sample) {
        continue;
      }
      const departedAt = new Date(sample.departedAt * 1000);
      const fields = {
        crossingKey,
        serviceDate: schedule.date,
        scheduledDepartureAt: new Date(slot.time * 1000),
        vesselId: vessel.id,
        departureTerminalId: terminal.id,
        arrivalTerminalId: mate.id,
        departedAt,
      };
      const uniqueSlot =
        slot.mateId === mate.id &&
        schedule.slots.filter(
          (candidate) =>
            candidate.time === slot.time && candidate.mateId === mate.id
        ).length === 1;
      const directed =
        sample.origin === terminal.id && sample.destination === mate.id;
      const departureMatches = vessel.scheduledDepartureTime === slot.time;
      const previous = qualifiedUnderway.get(vessel.id);
      const explicitEligible = schedule.date === explicitServiceDate;
      // require an actual underway reading for the same uncancelled sailing
      if (
        sample.isAtDock === false &&
        uniqueSlot &&
        directed &&
        departureMatches
      ) {
        // improve the anchor only for the same crossing or a newer departure
        if (
          !previous ||
          departedAt.getTime() > previous.departedAtMs ||
          (previous.crossingKey === crossingKey &&
            departedAt.getTime() === previous.departedAtMs &&
            sample.sourceAt > previous.sourceAtMs)
        ) {
          qualifiedUnderway.set(vessel.id, {
            crossingKey,
            departedAtMs: departedAt.getTime(),
            sourceAtMs: sample.sourceAt,
          });
        }
        trips.push({
          crossingKey,
          kind: "underway",
          vesselId: vessel.id,
          departedAt,
          sourceAt: new Date(sample.sourceAt),
        });
        const eta = normalizeTimestampSeconds(vessel.estimatedArrivalTime);
        // accept only a live estimate in the inclusive disembark window
        if (
          !eta ||
          eta * 1000 < nowMs ||
          eta * 1000 > nowMs + PHASE_LIFETIME_MS
        ) {
          continue;
        }
        const expiresAtMs = Math.min(
          sample.receiptAt + PHASE_LIFETIME_MS,
          eta * 1000 + 30_000
        );
        // retain the first valid deadline even before durable insertion
        if (expiresAtMs > nowMs) {
          const disembark = anchorQualifiedPhase(
            {
              ...fields,
              phase: "prepare-disembark",
              explicitEligible,
              automaticEligible: true,
              observedAt: new Date(sample.receiptAt),
              sourceObservedAt: new Date(sample.sourceAt),
              expiresAt: new Date(expiresAtMs),
              estimatedArrivalAt: new Date(eta * 1000),
            },
            now
          );
          // do not revive an expired first observation
          if (disembark) {
            due.push(disembark);
          }
        }
        continue;
      }
      // qualify explicit arrival against prior affirmative underway evidence
      if (
        !explicitEligible ||
        !uniqueSlot ||
        !previous ||
        previous.crossingKey !== crossingKey ||
        previous.departedAtMs !== departedAt.getTime() ||
        sample.sourceAt <= previous.sourceAtMs ||
        sample.sourceAt - previous.sourceAtMs > DOCK_AFTER_UNDERWAY_MS
      ) {
        continue;
      }
      const observedDock = projectCapturedArrival(fields, sample, now);
      // projected dock markers may already have advanced on a stale sample
      if (observedDock) {
        const arrival = anchorQualifiedPhase(
          {
            ...observedDock,
            explicitEligible: true,
            automaticEligible: false,
          },
          now
        );
        // keep the qualified dock observation repeatable until expiry
        if (arrival) {
          due.push(arrival);
        }
      }
    }
  }
  // commit legacy markers only after the source batch has transferred
  const commit = () => {
    sentLifecycleEventsByKey.clear();
    state.forEach((markers, key) => sentLifecycleEventsByKey.set(key, markers));
  };
  return { due, legacy, trips, commit };
};

// send only captured boarding and departure work outside the overlap guard
export const sendSailingLifecycleNotifications = async (
  events: SailingLifecycleNotificationEvent[],
  expiresAt: Date,
  stillOwned: () => boolean
): Promise<void> => {
  // retain original source order within the admitted batch
  for (const event of events) {
    const content = formatSailingLifecycleNotification(event);
    // skip unavailable public content
    if (!content || !stillOwned()) {
      continue;
    }
    // page devices independently of the source refresh
    for await (const message of getSubscribedSailingMessages(
      event,
      content,
      expiresAt
    )) {
      // shutdown stops additional queue admissions
      if (!stillOwned()) {
        return;
      }
      await sendPush({ ...message, stillOwned });
    }
  }
};

// read only the live vessel's public status fields
const getPublicVesselStatus = (vessel: VesselModel) => ({
  vesselId: vessel.id,
  departedAt: normalizeTimestampSeconds(vessel.statusDepartedAtSeconds),
  sourceAt: vessel.statusSourceObservedAtMs,
  receiptAt: vessel.statusUpdatedAt,
  inService:
    vessel.statusInService === true &&
    vessel.inService === true &&
    !vessel.inMaintenance,
  isAtDock: vessel.isAtDock,
  origin: String(vessel.departingTerminalId),
  destination: String(vessel.arrivingTerminalId),
  location: vessel.location ? { ...vessel.location } : undefined,
});

// preserve only public source facts across refresh settlement
export const capturePublicVesselStatuses = () =>
  values(VesselModel.getAll()).map(getPublicVesselStatus);

export type PublicVesselStatus = ReturnType<typeof getPublicVesselStatus>;

// require independent fresh source and receipt times for every staged origin
export const qualifyPublicPhaseStatus = (
  sample: PublicVesselStatus,
  now: Date
) => {
  const { sourceAt, receiptAt } = sample;
  const departedAt = Math.round(sample.departedAt ?? 0);
  const nowMs = now.getTime();
  // a fresh fetch cannot renew stale or mismatched vessel evidence
  if (
    !sample.inService ||
    !Number.isSafeInteger(departedAt) ||
    departedAt <= 0 ||
    !Number.isSafeInteger(sourceAt) ||
    typeof sourceAt !== "number" ||
    !Number.isSafeInteger(receiptAt) ||
    sourceAt > nowMs ||
    receiptAt > nowMs ||
    sourceAt < nowMs - PHASE_FRESH_MS ||
    receiptAt < nowMs - PHASE_FRESH_MS ||
    departedAt * 1000 > sourceAt ||
    departedAt * 1000 + CROSSING_LIFETIME_MS <= nowMs
  ) {
    return null;
  }
  return { ...sample, departedAt, sourceAt, receiptAt };
};

// project late arrival from captured identity even when the schedule has rolled over
export const projectCapturedArrival = (
  crossing: Pick<
    PublicDuePhase,
    | "crossingKey"
    | "serviceDate"
    | "vesselId"
    | "scheduledDepartureAt"
    | "departureTerminalId"
    | "arrivalTerminalId"
    | "departedAt"
  >,
  sample: PublicVesselStatus,
  now: Date
): PublicDuePhase | null => {
  const qualified = qualifyPublicPhaseStatus(sample, now);
  // require unchanged left dock for this exact vessel
  if (
    !qualified ||
    sample.isAtDock !== true ||
    sample.vesselId !== crossing.vesselId ||
    qualified.departedAt * 1000 !== crossing.departedAt?.getTime()
  ) {
    return null;
  }
  const { sourceAt, receiptAt } = qualified;
  const departure = Terminal.getByIndex(crossing.departureTerminalId);
  const arrival = Terminal.getByIndex(crossing.arrivalTerminalId);
  // require actual terminal facts for destination proximity
  if (
    !departure ||
    !arrival ||
    ![sample.origin, sample.destination].includes(arrival.id)
  ) {
    return null;
  }
  const contradictsArrival =
    sample.location &&
    getDistanceMiles(sample.location, departure.location) <=
      TERMINAL_DISTANCE_MILES;
  // a positive origin position contradicts arrival regardless of terminal fields
  if (contradictsArrival) {
    return null;
  }
  const unchangedDirection =
    sample.origin === departure.id && sample.destination === arrival.id;
  const atArrival =
    sample.location &&
    getDistanceMiles(sample.location, arrival.location) <=
      TERMINAL_DISTANCE_MILES;
  // changed terminal fields need affirmative and exclusive arrival proximity
  if (!unchangedDirection && !atArrival) {
    return null;
  }
  return {
    ...crossing,
    phase: "arrived",
    explicitEligible: false,
    automaticEligible: true,
    sourceObservedAt: new Date(sourceAt),
    observedAt: new Date(receiptAt),
    estimatedArrivalAt: null,
    expiresAt: new Date(receiptAt + PHASE_LIFETIME_MS),
  };
};
