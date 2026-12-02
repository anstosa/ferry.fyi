import { DateTime } from "luxon";
import { describe, expect, it } from "vitest";
import type { Route } from "../../shared/contracts/routes";
import type { Slot } from "../../shared/contracts/schedules";

import { getGalleyStatus } from "../../client/views/Schedule/galleyHours";

const route = {
  abbreviation: "test",
  crossingTime: 30,
  date: "",
  description: "Test",
  galleyHours: [
    { days: [3], endTime: "10:00", startTime: "08:00", vesselPosition: 1 },
  ],
  id: "route",
  terminalIds: ["a", "b"],
} satisfies Route;

// anchor test times to a wednesday in pacific time
const at = (time: string): DateTime =>
  DateTime.fromISO(time.includes("T") ? time : `2026-06-24T${time}`, {
    zone: "America/Los_Angeles",
  });

// compare a voyage with overridable timing and hours
const statusFor = (
  now: string,
  departure: string,
  overrides: Partial<Parameters<typeof getGalleyStatus>[0]> = {}
) => {
  const currentTime = at(now);
  const departureTime = at(departure);
  const slot = {
    time: departureTime.toSeconds(),
    vessel: { hasGalley: true },
    vesselPosition: 1,
  } as Slot;
  return getGalleyStatus({
    currentTime,
    departureTime,
    hasDeparted: currentTime.toMillis() > departureTime.toMillis(),
    isCancelled: false,
    route,
    slot,
    ...overrides,
  });
};

// galley status uses now and the full useful part of the crossing
describe("getGalleyStatus", () => {
  // cover steady, changed and partial availability
  it.each([
    ["08:30", "09:00", "Galley OPEN", "open"],
    ["08:30", "09:30", "Galley OPEN", "open"],
    ["07:00", "07:15", "Galley CLOSED", "closed"],
    ["07:00", "07:30", "Galley CLOSED", "closed"],
    ["09:00", "10:00", "Galley OPEN now · closed for this sailing", "soon"],
    ["07:45", "08:00", "Galley CLOSED now · open for this sailing", "soon"],
    ["08:30", "09:45", "Galley OPEN now · closes during this sailing", "soon"],
    ["09:45", "09:40", "Galley OPEN · closing in 15 minutes", "soon"],
    ["09:59:59", "09:40", "Galley OPEN · closing in 1 minute", "soon"],
    ["07:55", "07:45", "Galley CLOSED · opening in 5 minutes", "soon"],
    ["07:40", "07:45", "Galley CLOSED · opening in 20 minutes", "soon"],
    ["07:00", "07:45", "Galley CLOSED now · opens during this sailing", "soon"],
    ["08:00", "07:45", "Galley OPEN", "open"],
    ["10:00", "09:40", "Galley CLOSED", "closed"],
  ])("at %s for the %s departure shows %s", (now, departure, label, status) => {
    expect(statusFor(now, departure)).toEqual({ label, status });
  });

  // do not imply a sailing that contains a window has all-trip service
  it("reports limited hours when the galley both opens and closes mid-trip", () => {
    expect(
      statusFor("07:00", "07:45", { route: { ...route, crossingTime: 150 } })
    ).toEqual({
      label: "Galley CLOSED now · limited hours during this sailing",
      status: "soon",
    });
  });

  // use the next actual opening, not a later opening after an earlier service interval
  it("does not count down to a later opening if the galley opens sooner", () => {
    const galleyHours = [
      ...route.galleyHours,
      { days: [3], endTime: "07:35", startTime: "07:25", vesselPosition: 1 },
    ];
    expect(
      statusFor("07:10", "07:45", { route: { ...route, galleyHours } })
    ).toEqual({
      label: "Galley CLOSED now · opens during this sailing",
      status: "soon",
    });
  });

  // carry overnight hours into the correct local day
  it("counts down to a closing that occurs after midnight on the crossing", () => {
    const galleyHours = [
      { days: [3], endTime: "00:15", startTime: "23:00", vesselPosition: 1 },
    ];
    expect(
      statusFor("2026-06-25T00:05", "23:55", {
        route: { ...route, galleyHours },
      })
    ).toEqual({ label: "Galley OPEN · closing in 10 minutes", status: "soon" });
  });

  // adjacent and overlapping hours do not interrupt service
  it.each(["09:45", "10:00"])("merges hours starting at %s", (startTime) => {
    const galleyHours = [
      ...route.galleyHours,
      { days: [3], endTime: "11:00", startTime, vesselPosition: 1 },
    ];
    expect(
      statusFor("09:55", "09:45", { route: { ...route, galleyHours } })
    ).toEqual({
      label: "Galley OPEN",
      status: "open",
    });
  });

  // apply the sailing's own duration to its projected departure
  it("uses the delayed crossing instead of its scheduled times or another leg's ETA", () => {
    const slot = {
      arrivalTime: at("09:50").toSeconds(),
      time: at("09:30").toSeconds(),
      vessel: {
        estimatedArrivalTime: at("09:55").toSeconds(),
        hasGalley: true,
        isAtDock: false,
        scheduledDepartureTime: at("09:00").toSeconds(),
      },
      vesselPosition: "1",
    } as unknown as Slot;
    expect(statusFor("09:56", "09:55", { slot })).toEqual({
      label: "Galley OPEN · closing in 4 minutes",
      status: "soon",
    });
  });

  // use an exact live eta even when the nominal crossing would end before a change
  it("prefers the ETA for the matching underway leg", () => {
    const time = at("09:30").toSeconds();
    const slot = {
      arrivalTime: at("09:50").toSeconds(),
      time,
      vessel: {
        estimatedArrivalTime: at("10:05").toSeconds(),
        hasGalley: true,
        isAtDock: false,
        scheduledDepartureTime: time,
      },
      vesselPosition: 1,
    } as Slot;
    expect(statusFor("09:55", "09:30", { slot })).toEqual({
      label: "Galley OPEN · closing in 5 minutes",
      status: "soon",
    });
  });

  // an expired eta does not prove the vessel arrived
  it("keeps current hours when a matching underway leg is past both arrival estimates", () => {
    const time = at("09:00").toSeconds();
    const slot = {
      arrivalTime: at("09:30").toSeconds(),
      time,
      vessel: {
        estimatedArrivalTime: at("09:35").toSeconds(),
        hasGalley: true,
        isAtDock: false,
        scheduledDepartureTime: time,
      },
      vesselPosition: 1,
    } as Slot;
    expect(statusFor("09:40", "09:00", { slot })).toEqual({
      label: "Galley OPEN now · arrival time unavailable",
      status: "neutral",
    });
  });

  // a docked active vessel is not automatically closed
  it("starts a still-boarding delayed trip at now instead of treating it as completed", () => {
    expect(statusFor("09:00", "08:15", { hasDeparted: false })).toEqual({
      label: "Galley OPEN",
      status: "open",
    });
  });

  // no live claim on a past or canceled sailing
  it("omits the comparison when the crossing ended or was canceled", () => {
    expect(statusFor("09:30", "09:00")).toBeNull();
    expect(statusFor("09:30", "09:45", { isCancelled: true })).toBeNull();
  });

  // exclude a leg that has already arrived at the dock
  it("does not treat a matching observed arrival as boarding", () => {
    const time = at("09:00").toSeconds();
    const slot = {
      time,
      vessel: {
        departedTime: time,
        dockedTime: at("09:25").toSeconds(),
        hasGalley: true,
        isAtDock: true,
        scheduledDepartureTime: time,
      },
      vesselPosition: 1,
    } as Slot;
    expect(
      statusFor("09:26", "09:00", { hasDeparted: false, slot })
    ).toBeNull();
  });

  // distinguish the absence of hardware and of an applicable rule
  it("does not mark unavailable hours or a missing galley as closed", () => {
    const slot = { vessel: { hasGalley: false }, vesselPosition: 1 } as Slot;
    expect(statusFor("09:00", "09:15", { slot })).toEqual({
      label: "No galley",
      status: "neutral",
    });
    expect(statusFor("09:00", "09:15", { route: undefined })).toEqual({
      label: "Galley hours unavailable",
      status: "neutral",
    });
    const galleyHours = [{ ...route.galleyHours[0], vesselPosition: 2 }];
    expect(
      statusFor("09:00", "09:15", { route: { ...route, galleyHours } })
    ).toEqual({
      label: "Galley hours unavailable",
      status: "neutral",
    });
    expect(statusFor("2026-06-25T09:00", "2026-06-25T09:15")).toEqual({
      label: "Galley CLOSED",
      status: "closed",
    });
  });
});
