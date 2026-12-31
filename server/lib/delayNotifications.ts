import { values } from "shared/lib/objects";
import { getProjectedTiming } from "shared/lib/projectedTiming";

import { sendPush } from "~/lib/push";
import { getSubscribedTerminalPushMessages } from "~/lib/pushSubscriptions";
import { toWsfDate } from "~/lib/wsf/date";
import { Schedule } from "~/models/Schedule";
import { Terminal } from "~/models/Terminal";
import { Vessel } from "~/models/Vessel";

const DELAY_THRESHOLDS = [15, 30, 45, 60];
const ON_SCHEDULE_THRESHOLD = 15;
const VESSEL_FRESHNESS_MS = 180_000;

interface DelayCandidate {
  delayMins: number;
  departureTime: number;
  hasTimingEvidence: boolean;
  mateId: string;
  terminalId: string;
  vesselName: string;
}

interface RouteDelayVessel {
  delayMins: number;
  departureTime: number;
  vesselName: string;
}

interface RouteDelayState {
  delayMins: number;
  departureTimes: number[];
  key: string;
  mateId: string;
  terminalId: string;
  vessels: RouteDelayVessel[];
}

type DelayNotificationBehindEvent = RouteDelayState & {
  threshold: number;
  type: "behind";
};

type DelayNotificationRecoveryEvent = RouteDelayState & {
  threshold?: never;
  type: "on-schedule";
};

export type DelayNotificationEvent =
  DelayNotificationBehindEvent | DelayNotificationRecoveryEvent;

interface DelayNotificationContent {
  body: string;
  title: string;
  url: string;
}

const notifiedThresholdByRouteKey = new Map<string, number>();

// notification state reset
export const resetDelayNotificationState = (): void => {
  notifiedThresholdByRouteKey.clear();
};

// qualify both the upstream observation and its local receipt
const hasFreshVesselStatus = (
  vessel: Vessel | null,
  nowMs: number
): vessel is Vessel => {
  return (
    vessel !== null &&
    vessel.inService === true &&
    vessel.statusInService === true &&
    [vessel.statusSourceObservedAtMs, vessel.statusUpdatedAt].every((at) => {
      // a new receipt cannot refresh an old or future upstream row
      return (
        typeof at === "number" &&
        Number.isFinite(at) &&
        at <= nowMs &&
        nowMs - at <= VESSEL_FRESHNESS_MS
      );
    })
  );
};

// match gps only after the current vessel and directed leg are qualified
const hasMatchingGpsDelay = (slot: Schedule["slots"][number]): boolean => {
  return slot.vessel?.gpsDelay?.signals.scheduledDepartureTime === slot.time;
};

// notification candidates
const getScheduleDelayCandidates = (schedule: Schedule): DelayCandidate[] => {
  const nowMs = Date.now();
  const now = nowMs / 1000;
  const activeSlots = schedule.slots
    .map((slot) => {
      // retained schedule copies cannot authorize a live gps exception
      const observed = Vessel.getByIndex(slot.vessel.id);
      const current = hasFreshVesselStatus(observed, nowMs) ? observed : null;
      const matchesRoute =
        current &&
        String(current.departingTerminalId) === schedule.terminalId &&
        String(current.arrivingTerminalId) === schedule.mateId;
      const gpsDelay =
        matchesRoute &&
        Number.isFinite(current.gpsDelay?.delaySeconds) &&
        current.scheduledDepartureTime ===
          current.gpsDelay?.signals.scheduledDepartureTime
          ? current.gpsDelay
          : undefined;
      return {
        ...slot,
        hasTimingEvidence:
          Number.isFinite(slot.crossing?.departureDelta) ||
          Boolean(
            gpsDelay?.signals.scheduledDepartureTime === slot.time ||
            (current &&
              Number.isFinite(current.departureDelta) &&
              toWsfDate(slot.time) === toWsfDate(now))
          ),
        vessel: {
          ...slot.vessel,
          ...current,
          departedTime: current?.departedTime,
          departureDelta: current?.departureDelta,
          scheduledDepartureTime: current?.scheduledDepartureTime,
          gpsDelay,
        },
      };
    })
    .filter((slot) => {
      // exclude elapsed anchors from both recipient matching and delay projection
      return (!slot.hasPassed && slot.time >= now) || hasMatchingGpsDelay(slot);
    });
  const candidateSlotsByVesselId = new Map<
    string,
    (typeof activeSlots)[number]
  >();
  activeSlots.forEach((slot) => {
    // cancelled slot guard
    if (slot.crossing?.isCancelled) {
      return;
    }
    const vesselId = slot.vessel?.id;
    // missing vessel guard
    if (!vesselId) {
      return;
    }
    // first candidate guard
    if (candidateSlotsByVesselId.has(vesselId)) {
      return;
    }
    candidateSlotsByVesselId.set(vesselId, slot);
  });
  return Array.from(candidateSlotsByVesselId.values()).map((candidateSlot) => {
    // candidate projection
    const timing = getProjectedTiming({
      schedule: activeSlots,
      slot: candidateSlot,
    });
    return {
      delayMins: Math.max(0, timing.delayMins),
      departureTime: candidateSlot.time,
      hasTimingEvidence: candidateSlot.hasTimingEvidence,
      mateId: schedule.mateId,
      terminalId: schedule.terminalId,
      vesselName: candidateSlot.vessel.name,
    };
  });
};

// route key
const getRouteKey = (terminalId: string, mateId: string): string => {
  return `${terminalId}:${mateId}`;
};

// highest delay threshold
const getDelayThreshold = (delayMins: number): number => {
  let crossedThreshold = 0;
  // threshold scan
  for (const threshold of DELAY_THRESHOLDS) {
    // threshold reached guard
    if (delayMins >= threshold) {
      crossedThreshold = threshold;
    }
  }
  return crossedThreshold;
};

// route delay state
const getRouteDelayState = (
  schedule: Schedule,
  candidates: DelayCandidate[]
): RouteDelayState => {
  const delayedVessels = candidates
    .filter((candidate) => {
      // delayed vessel guard
      return candidate.delayMins > 0;
    })
    .sort((left, right) => {
      // largest delay first
      return right.delayMins - left.delayMins;
    })
    .map(({ delayMins, departureTime, vesselName }) => {
      return { delayMins, departureTime, vesselName };
    });
  return {
    delayMins: Math.max(0, ...candidates.map(({ delayMins }) => delayMins)),
    departureTimes: candidates.map(({ departureTime }) => {
      // candidate departure time
      return departureTime;
    }),
    key: getRouteKey(schedule.terminalId, schedule.mateId),
    mateId: schedule.mateId,
    terminalId: schedule.terminalId,
    vessels: delayedVessels,
  };
};

// notification event
const getDelayNotificationEvent = (
  routeState: RouteDelayState,
  previousThreshold: number | undefined,
  hasUnknownTiming: boolean
): DelayNotificationEvent | null => {
  // first observation guard
  if (previousThreshold === undefined) {
    return null;
  }
  // back on schedule guard
  if (
    !hasUnknownTiming &&
    previousThreshold >= ON_SCHEDULE_THRESHOLD &&
    routeState.delayMins <= 0
  ) {
    return { ...routeState, type: "on-schedule" };
  }
  const threshold = getDelayThreshold(routeState.delayMins);
  // escalation guard
  if (threshold <= previousThreshold) {
    return null;
  }
  return { ...routeState, threshold, type: "behind" };
};

// next route threshold state
const getNextNotifiedThreshold = (
  event: DelayNotificationEvent | null,
  previousThreshold: number | undefined,
  routeState: RouteDelayState,
  hasUnknownTiming: boolean
): number => {
  // initial state guard
  if (previousThreshold === undefined) {
    return getDelayThreshold(routeState.delayMins);
  }
  // recovery guard
  if (event?.type === "on-schedule") {
    return 0;
  }
  // escalation guard
  if (event?.type === "behind" && event.threshold) {
    return event.threshold;
  }
  // unavailable telemetry cannot rearm a previously notified delay
  if (hasUnknownTiming) {
    return previousThreshold;
  }
  return Math.min(previousThreshold, getDelayThreshold(routeState.delayMins));
};

// delay events
export const getDelayNotificationEvents = (
  schedules: Schedule[] = values(Schedule.getAll()),
  state = notifiedThresholdByRouteKey
): DelayNotificationEvent[] => {
  const activeKeys = new Set<string>();
  const events: DelayNotificationEvent[] = [];
  // schedule scan
  schedules.forEach((schedule) => {
    const candidates = getScheduleDelayCandidates(schedule);
    // empty route guard
    if (candidates.length === 0) {
      return;
    }
    const routeState = getRouteDelayState(schedule, candidates);
    const hasUnknownTiming = candidates.some((candidate) => {
      // unknown timing is not evidence that a vessel has recovered
      return !candidate.hasTimingEvidence;
    });
    // cached dates must not reset each other's notification thresholds
    const stateKey = `${routeState.key}:${schedule.date}`;
    const previousThreshold = state.get(stateKey);
    const event = getDelayNotificationEvent(
      routeState,
      previousThreshold,
      hasUnknownTiming
    );
    activeKeys.add(stateKey);
    // event guard
    if (event) {
      events.push(event);
    }
    state.set(
      stateKey,
      getNextNotifiedThreshold(
        event,
        previousThreshold,
        routeState,
        hasUnknownTiming
      )
    );
  });
  state.forEach((_, key) => {
    // stale state guard
    if (!activeKeys.has(key)) {
      state.delete(key);
    }
  });
  return events;
};

// schedule route url
const getScheduleUrl = (terminal: Terminal, mate: Terminal): string => {
  return `${process.env.BASE_URL}/${terminal.slug}/${mate.slug}`;
};

// message content
export const formatDelayNotification = (
  event: DelayNotificationEvent
): DelayNotificationContent | null => {
  const terminal = Terminal.getByIndex(event.terminalId);
  const mate = Terminal.getByIndex(event.mateId);
  // route data guard
  if (!terminal || !mate) {
    return null;
  }
  const routeName = `${terminal.name}/${mate.name}`;
  const url = getScheduleUrl(terminal, mate);
  // recovery notification
  if (event.type === "on-schedule") {
    return {
      body: "All ferries are back on schedule",
      title: `${routeName} is back on schedule`,
      url,
    };
  }
  const body =
    event.vessels.length > 0
      ? event.vessels
          .map(({ delayMins, vesselName }) => {
            // vessel delay summary
            return `${vesselName} is ${delayMins}mins late`;
          })
          .join("; ")
      : "Ferries are running behind schedule";
  return {
    body,
    title: `${routeName} is ${event.threshold}+ mins behind`,
    url,
  };
};

// subscribed route messages
const getSubscribedRouteMessages = (
  event: DelayNotificationEvent,
  content: DelayNotificationContent,
  expiresAt: Date
) => {
  return getSubscribedTerminalPushMessages({
    channel: "delays",
    expiresAt,
    data: {
      body: content.body,
      date: String(Math.floor(Date.now() / 1000)),
      terminalId: event.terminalId,
      title: content.title,
      url: content.url,
    },
    departureTerminalId: event.terminalId,
    departureTimes: event.departureTimes,
    terminalIds: [event.terminalId, event.mateId],
  });
};

// capture delay events and commit markers only after batch transfer
export const captureDelayNotifications = () => {
  const state = new Map(notifiedThresholdByRouteKey);
  const events = getDelayNotificationEvents(undefined, state);
  // apply the evaluated snapshot after source settlement
  const commit = () => {
    notifiedThresholdByRouteKey.clear();
    state.forEach((value, key) => notifiedThresholdByRouteKey.set(key, value));
  };
  return { events, commit };
};

// send delay work under the existing runner's admission lifetime
export const sendDelayNotifications = async (
  events: DelayNotificationEvent[],
  expiresAt: Date,
  stillOwned: () => boolean
): Promise<void> => {
  // retain source order
  for (const event of events) {
    const content = formatDelayNotification(event);
    // skip missing public content
    if (!content || !stillOwned()) {
      continue;
    }
    // page verified account devices outside the refresh lease
    for await (const message of getSubscribedRouteMessages(
      event,
      content,
      expiresAt
    )) {
      // shutdown suppresses both new queue entries and provider admission
      if (!stillOwned()) {
        return;
      }
      await sendPush({ ...message, stillOwned });
    }
  }
};
