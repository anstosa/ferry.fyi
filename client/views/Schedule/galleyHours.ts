import { DateTime } from "luxon";
import type { GalleyHoursRule, Route } from "shared/contracts/routes";
import type { Slot } from "shared/contracts/schedules";
import { isValidDepartureObservation } from "shared/lib/projectedTiming";
import { pluralize } from "shared/lib/strings";

interface GalleyStatusOptions {
  currentTime: DateTime;
  departureTime: DateTime;
  hasDeparted: boolean;
  isCancelled: boolean;
  route?: Route;
  slot: Slot;
}

interface GalleyWindow {
  closes: number;
  opens: number;
}

export interface GalleyPill {
  label: string;
  status: "closed" | "neutral" | "open" | "soon";
}

const WSF_ZONE = "America/Los_Angeles";
const MINUTE = 60_000;
const UNKNOWN_HOURS: GalleyPill = {
  label: "Galley hours unavailable",
  status: "neutral",
};

// apply a published clock time to a pacific date
const getTimeOnDate = (date: DateTime, time: string): number =>
  DateTime.fromISO(`${date.toISODate()}T${time}`, {
    zone: WSF_ZONE,
  }).toMillis();

// build and merge the hours around the comparison dates
const getGalleyWindows = (
  rules: GalleyHoursRule[],
  times: number[]
): GalleyWindow[] => {
  const dates = new Set<number>();
  // include the previous evening for overnight service
  for (const time of times) {
    const day = DateTime.fromMillis(time, { zone: WSF_ZONE }).startOf("day");
    dates.add(day.toMillis());
    dates.add(day.minus({ days: 1 }).toMillis());
  }
  const windows: GalleyWindow[] = [];
  // anchor each rule to the day the galley opens
  for (const timestamp of dates) {
    const date = DateTime.fromMillis(timestamp, { zone: WSF_ZONE });
    // collect valid hours for this day
    for (const { days, startTime, endTime } of rules) {
      // skip dates without service for this rule
      if (!days.includes(date.weekday)) {
        continue;
      }
      const endDate = endTime < startTime ? date.plus({ days: 1 }) : date;
      const opens = getTimeOnDate(date, startTime);
      const closes = getTimeOnDate(endDate, endTime);
      // omit invalid and empty ranges
      if (opens < closes) {
        windows.push({ closes, opens });
      }
    }
  }
  windows.sort((left, right) => {
    // merge windows in opening order
    return left.opens - right.opens;
  });
  const merged: GalleyWindow[] = [];
  // treat adjacent and overlapping hours as one interval
  for (const window of windows) {
    const previous = merged.at(-1);
    // preserve a real gap in service
    if (previous && window.opens <= previous.closes) {
      previous.closes = Math.max(previous.closes, window.closes);
    } else {
      merged.push(window);
    }
  }
  return merged;
};

// prefer the exact live leg's eta then shift the scheduled crossing by its delay
const getArrival = (
  { currentTime, route, slot }: GalleyStatusOptions,
  departure: number,
  isUnderway: boolean
): number => {
  const { estimatedArrivalTime } = slot.vessel;
  // ignore stale estimates or estimates for a different sailing
  if (
    isUnderway &&
    typeof estimatedArrivalTime === "number" &&
    Number.isFinite(estimatedArrivalTime) &&
    estimatedArrivalTime * 1000 > Math.max(departure, currentTime.toMillis())
  ) {
    return estimatedArrivalTime * 1000;
  }
  const scheduledDuration = (Number(slot.arrivalTime) - slot.time) * 1000;
  const duration =
    scheduledDuration > 0
      ? scheduledDuration
      : (route?.crossingTime ?? 0) * MINUTE;
  return departure + duration;
};

// distinguish an observed arrival from boarding at the departure dock
const hasReturnedToDock = (slot: Slot, now: number): boolean => {
  const { departedTime, dockedTime, isAtDock, scheduledDepartureTime } =
    slot.vessel;
  return (
    isAtDock === true &&
    scheduledDepartureTime === slot.time &&
    isValidDepartureObservation(departedTime, slot.time, now / 1000) &&
    typeof dockedTime === "number" &&
    dockedTime > departedTime &&
    dockedTime * 1000 <= now
  );
};

// compare current published hours with the rider's planned or remaining crossing
export const getGalleyStatus = (
  options: GalleyStatusOptions
): GalleyPill | null => {
  const { currentTime, departureTime, hasDeparted, isCancelled, route, slot } =
    options;
  // equipment is independent of scheduled hours
  if (slot.vessel.hasGalley === false) {
    return { label: "No galley", status: "neutral" };
  }
  // do not present an operational status for a canceled trip
  if (isCancelled) {
    return null;
  }
  const now = currentTime.toMillis();
  const departure = hasDeparted
    ? departureTime.toMillis()
    : Math.max(now, departureTime.toMillis());
  const { gpsDelay, isAtDock, scheduledDepartureTime } = slot.vessel;
  const liveDepartureTime =
    scheduledDepartureTime ?? gpsDelay?.signals.scheduledDepartureTime;
  const isUnderway =
    hasDeparted && isAtDock === false && liveDepartureTime === slot.time;
  const arrival = getArrival(options, departure, isUnderway);
  // only infer completion from the clock without matching underway evidence
  if (
    hasReturnedToDock(slot, now) ||
    (!isUnderway && arrival > departure && arrival <= now)
  ) {
    return null;
  }
  const rules = route?.galleyHours?.filter(({ vesselPosition }) => {
    // match the scheduled vessel position even when sent as a string
    return Number(vesselPosition) === Number(slot.vesselPosition);
  });
  // unknown equipment, hours or crossing interval
  if (
    !slot.vessel.hasGalley ||
    !rules?.length ||
    (!isUnderway && !(arrival > departure))
  ) {
    return UNKNOWN_HOURS;
  }

  const start = Math.max(now, departure);
  const hasArrival = arrival > start;
  const windows = getGalleyWindows(
    rules,
    hasArrival ? [now, start, arrival] : [now]
  );
  const openNow = windows.some(({ opens, closes }) => {
    // treat the moment of closing as closed
    return opens <= now && now < closes;
  });
  const currentLabel = openNow ? "Galley OPEN" : "Galley CLOSED";
  // keep the published current status without predicting an unknown crossing end
  if (!hasArrival) {
    return {
      label: `${currentLabel} now · arrival time unavailable`,
      status: "neutral",
    };
  }
  const sailingWindows = windows.filter(({ opens, closes }) => {
    // a transition at arrival cannot affect this crossing
    return opens < arrival && start < closes;
  });
  const [first] = sailingWindows;
  // compare crossings with no food service
  if (!first) {
    return openNow
      ? {
          label: `${currentLabel} now · closed for this sailing`,
          status: "soon",
        }
      : { label: currentLabel, status: "closed" };
  }
  // compare crossings with uninterrupted food service
  if (first.opens <= start && first.closes >= arrival) {
    return openNow
      ? { label: currentLabel, status: "open" }
      : {
          label: `${currentLabel} now · open for this sailing`,
          status: "soon",
        };
  }
  // express more than one change without implying service lasts the full crossing
  if (
    sailingWindows.length > 1 ||
    (first.opens > start && first.closes < arrival)
  ) {
    return {
      label: `${currentLabel} now · limited hours during this sailing`,
      status: "soon",
    };
  }

  const opensDuringSailing = first.opens > start;
  const transition = opensDuringSailing ? first.opens : first.closes;
  const untilTransition = transition - now;
  const nextOpening = windows.find(({ opens }) => {
    // do not count down past an earlier opening
    return opens > now;
  });
  const showCountdown = opensDuringSailing
    ? !openNow && nextOpening === first
    : hasDeparted && openNow;
  // give a short countdown only when it describes a relevant upcoming change
  if (showCountdown && untilTransition > 0 && untilTransition < 60 * MINUTE) {
    const action = opensDuringSailing ? "opening" : "closing";
    const minutes = pluralize(Math.ceil(untilTransition / MINUTE), "minute");
    return {
      label: `${currentLabel} · ${action} in ${minutes}`,
      status: "soon",
    };
  }
  const action = opensDuringSailing ? "opens" : "closes";
  return {
    label: `${currentLabel} now · ${action} during this sailing`,
    status: "soon",
  };
};
