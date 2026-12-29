import { DateTime } from "luxon";
import type { Slot } from "shared/contracts/schedules";
import { beforeEach, describe, expect, it, vi } from "vitest";

vi.mock("~/lib/push", () => ({
  sendPush: vi.fn(),
}));

const pushSubscriptions = vi.hoisted(() => ({
  getSubscribedTerminalPushMessages: vi.fn(),
}));

vi.mock("~/lib/pushSubscriptions", () => pushSubscriptions);

import {
  formatSailingLifecycleNotification,
  getSailingLifecycleNotificationEvents,
  resetSailingLifecycleNotificationState,
  captureSailingLifecycleNotifications,
  projectCapturedArrival
} from "~/lib/sailingLifecycleNotifications";
import { toWsfDate } from "~/lib/wsf/date";
import { Schedule } from "~/models/Schedule";
import { Terminal } from "~/models/Terminal";
import { Vessel } from "~/models/Vessel";

const NOW = DateTime.fromISO("2026-07-05T12:00:00", {
  zone: "America/Los_Angeles",
});
const DEPARTURE_TIME = NOW.plus({ minutes: 5 }).toSeconds();
const ARRIVAL_TIME = NOW.plus({ minutes: 40 }).toSeconds();

// terminal fixture
const saveTerminal = ({
  hasOverheadLoading = false,
  id,
  latitude,
  longitude,
  name,
  slug,
}: {
  hasOverheadLoading?: boolean;
  id: string;
  latitude: number;
  longitude: number;
  name: string;
  slug: string;
}): void => {
  new Terminal({
    abbreviation: name.slice(0, 3).toUpperCase(),
    aliases: [slug],
    bulletins: [],
    cameras: [],
    hasElevator: false,
    hasFood: false,
    hasOverheadLoading,
    hasRestroom: false,
    hasWaitingRoom: false,
    id,
    info: {},
    location: { address: {}, latitude, longitude },
    mates: [],
    name,
    popularity: 0,
    routes: {},
    slug,
    terminalUrl: "",
    vesselWatchUrl: "",
    waitTimes: [],
  }).save();
};

// vessel fixture
const saveVessel = (data: Partial<Vessel> = {}): void => {
  new Vessel({
    abbreviation: "TOK",
    arrivingTerminalId: 5,
    beam: "",
    classId: "",
    departingTerminalId: 14,
    hasCarDeckRestroom: false,
    hasElevator: false,
    hasGalley: false,
    hasRestroom: false,
    hasWiFi: false,
    horsepower: 0,
    id: "68",
    inMaintenance: false,
    inService: true,
    info: {},
    isAdaAccessible: true,
    isAtDock: false,
    maxClearance: 0,
    name: "Tokitae",
    passengerCapacity: 0,
    speed: 0,
    tallVehicleCapacity: 0,
    vehicleCapacity: 100,
    vesselWatchUrl: "",
    weight: 0,
    yearBuilt: 0,
    yearRebuilt: 0,
    ...data,
  }).save();
};

// schedule fixture
const makeSchedule = (): Schedule =>
  ({
    date: toWsfDate(),
    key: `14-5-${toWsfDate()}`,
    mateId: "5",
    slots: [
      {
        allowsPassengers: true,
        allowsVehicles: true,
        arrivalTime: ARRIVAL_TIME,
        crossing: {
          arrivalId: "5",
          departureDelta: 0,
          departureId: "14",
          departureTime: DEPARTURE_TIME,
          driveUpCapacity: 20,
          hasDriveUp: true,
          hasReservations: false,
          isCancelled: false,
          reservableCapacity: 0,
          totalCapacity: 100,
        },
        hasPassed: false,
        mateId: "5",
        time: DEPARTURE_TIME,
        vessel: { id: "68", name: "Tokitae" },
        wuid: "Sun-12-05",
      } as Slot,
    ],
    terminalId: "14",
    validRange: null,
  }) as Schedule;

describe("sailing lifecycle notifications", () => {
  beforeEach(() => {
    vi.useFakeTimers();
    vi.setSystemTime(NOW.toJSDate());
    resetSailingLifecycleNotificationState();
    pushSubscriptions.getSubscribedTerminalPushMessages.mockReset();
    Schedule.purge();
    Terminal.purge();
    Vessel.purge();
    process.env.BASE_URL = "https://ferry.fyi";
    saveTerminal({
      hasOverheadLoading: true,
      id: "14",
      latitude: 47.95,
      longitude: -122.3,
      name: "Mukilteo",
      slug: "mukilteo",
    });
    saveTerminal({
      id: "5",
      latitude: 47.97,
      longitude: -122.35,
      name: "Clinton",
      slug: "clinton",
    });
  });

  it("notifies one-time subscribers when the incoming vessel docks", () => {
    saveVessel({
      dockedTime: NOW.minus({ minutes: 1 }).toSeconds(),
      isAtDock: true,
      location: { latitude: 47.95, longitude: -122.3 },
    });

    const events = getSailingLifecycleNotificationEvents(
      [makeSchedule()],
      NOW.toSeconds()
    );
    const content = formatSailingLifecycleNotification(events[0]);

    expect(events).toMatchObject([{ type: "prepare-board" }]);
    expect(content).toEqual({
      body: "Tokitae has docked. Return to your vehicle. Walk-on passengers should report to the overhead passenger loading area.",
      title: "Prepare to board",
      url: `https://ferry.fyi/mukilteo/clinton?date=${toWsfDate()}&sailing=${DEPARTURE_TIME}&tab=sailing`,
    });
  });

  it("notifies when the vessel departs with notable delay copy", () => {
    saveVessel({
      departedTime: DEPARTURE_TIME + 5 * 60,
      isAtDock: false,
    });

    const events = getSailingLifecycleNotificationEvents(
      [makeSchedule()],
      DEPARTURE_TIME + 6 * 60
    );
    const content = formatSailingLifecycleNotification(events[0]);

    expect(events).toMatchObject([{ type: "departed" }]);
    expect(content?.body).toBe("Tokitae departed 5 mins late.");
  });

  // only a fresh underway estimate can reserve a migrated phase
  it("requires live source freshness and ETA for the inclusive disembark window", () => {
    const now = ARRIVAL_TIME - 5 * 60;
    new Schedule(makeSchedule()).save();
    saveVessel({
      statusDepartedAtSeconds: DEPARTURE_TIME,
      scheduledDepartureTime: DEPARTURE_TIME,
      statusInService: true,
      statusSourceObservedAtMs: (now - 181) * 1000,
      statusUpdatedAt: (now - 1) * 1000,
      estimatedArrivalTime: ARRIVAL_TIME
    });
    const vessel = Vessel.getByIndex("68")!;
    expect(
      captureSailingLifecycleNotifications(new Date(now * 1000), false).due
    ).toEqual([]);
    vessel.update({
      statusSourceObservedAtMs: (now - 2) * 1000,
      estimatedArrivalTime: undefined
    });
    expect(
      captureSailingLifecycleNotifications(new Date(now * 1000), false).due
    ).toEqual([]);
    vessel.update({ estimatedArrivalTime: ARRIVAL_TIME });
    expect(
      captureSailingLifecycleNotifications(new Date(now * 1000), false).due
    ).toMatchObject([
      {
        phase: "prepare-disembark",
        explicitEligible: true,
        automaticEligible: true
      }
    ]);
  });

  // a stale dock transition cannot consume the later qualified arrival
  it("anchors arrival only after fresh dock evidence with the same underway identity", () => {
    const now = ARRIVAL_TIME - 4 * 60;
    new Schedule(makeSchedule()).save();
    saveVessel({
      statusDepartedAtSeconds: DEPARTURE_TIME,
      scheduledDepartureTime: DEPARTURE_TIME,
      statusInService: true,
      statusSourceObservedAtMs: (now - 2) * 1000,
      statusUpdatedAt: (now - 1) * 1000
    });
    const vessel = Vessel.getByIndex("68")!;
    captureSailingLifecycleNotifications(new Date(now * 1000), false);
    vessel.update({
      isAtDock: true,
      dockedTime: ARRIVAL_TIME * 1000,
      statusUpdatedAt: ARRIVAL_TIME * 1000,
      location: Terminal.getByIndex("5")!.location
    });
    expect(
      captureSailingLifecycleNotifications(new Date(ARRIVAL_TIME * 1000), false)
        .due
    ).toEqual([]);
    vessel.update({
      dockedTime: undefined,
      statusSourceObservedAtMs: (ARRIVAL_TIME + 59) * 1000,
      statusUpdatedAt: (ARRIVAL_TIME + 60) * 1000
    });
    const first = captureSailingLifecycleNotifications(
      new Date((ARRIVAL_TIME + 60) * 1000),
      false
    ).due;
    expect(first).toMatchObject([
      { phase: "arrived", explicitEligible: true, automaticEligible: false }
    ]);
    vessel.update({
      statusSourceObservedAtMs: (ARRIVAL_TIME + 119) * 1000,
      statusUpdatedAt: (ARRIVAL_TIME + 120) * 1000
    });
    const repeated = captureSailingLifecycleNotifications(
      new Date((ARRIVAL_TIME + 120) * 1000),
      false
    ).due;
    expect(repeated).toMatchObject([
      { phase: "arrived", expiresAt: first[0].expiresAt }
    ]);
  });

  // the established boarding and departure markers are only committed on transfer
  it("can retry boarding after a failed source settlement", () => {
    saveVessel({
      dockedTime: NOW.minus({ minutes: 1 }).toSeconds(),
      isAtDock: true
    });
    new Schedule(makeSchedule()).save();
    const missed = captureSailingLifecycleNotifications(NOW.toJSDate(), true);
    expect(missed.legacy).toMatchObject([{ type: "prepare-board" }]);
    const accepted = captureSailingLifecycleNotifications(NOW.toJSDate(), true);
    expect(accepted.legacy).toMatchObject([{ type: "prepare-board" }]);
    accepted.commit();
    expect(
      captureSailingLifecycleNotifications(NOW.toJSDate(), true).legacy
    ).toEqual([]);
  });

  // use captured crossing identity even after the service day and terminal fields change
  it("accepts captured arrival after service day rollover and rejects origin proximity", () => {
    const arrival = DateTime.fromISO("2026-07-06T03:10:00-07:00");
    const departure = arrival.minus({ minutes: 20 });
    const crossing = {
      crossingKey: "2026-07-05:14:5:fixture",
      serviceDate: "2026-07-05",
      vesselId: "68",
      scheduledDepartureAt: departure.toJSDate(),
      departureTerminalId: "14",
      arrivalTerminalId: "5",
      departedAt: departure.toJSDate()
    };
    const sample = {
      vesselId: "68",
      departedAt: departure.toSeconds(),
      inService: true,
      isAtDock: true,
      origin: "5",
      destination: "14",
      receiptAt: arrival.toMillis() - 100,
      sourceAt: arrival.toMillis() - 1000,
      location: { latitude: 47.97, longitude: -122.35 }
    };
    expect(
      projectCapturedArrival(crossing, sample, arrival.toJSDate())
    ).toMatchObject({
      phase: "arrived",
      crossingKey: crossing.crossingKey,
      automaticEligible: true
    });
    expect(
      projectCapturedArrival(
        crossing,
        {
          ...sample,
          origin: "14",
          destination: "5",
          location: { latitude: 47.95, longitude: -122.3 }
        },
        arrival.toJSDate()
      )
    ).toBeNull();
    expect(
      projectCapturedArrival(
        crossing,
        { ...sample, inService: false },
        arrival.toJSDate()
      )
    ).toBeNull();
  });
});
