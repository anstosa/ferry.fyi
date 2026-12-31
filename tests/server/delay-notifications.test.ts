import type { Slot } from "shared/contracts/schedules";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

vi.mock("~/lib/push", () => ({
  sendPush: vi.fn(),
}));

import {
  formatDelayNotification,
  getDelayNotificationEvents,
  resetDelayNotificationState,
} from "~/lib/delayNotifications";
import { Schedule } from "~/models/Schedule";
import { Terminal } from "~/models/Terminal";
import { Vessel } from "~/models/Vessel";

const baseVessel = {
  horsepower: 2400,
  id: "tokitae",
  name: "Tokitae",
  tallVehicleCapacity: 0,
  vehicleCapacity: 100,
  weight: 1000,
};

// give each live gps fixture its own vessel observation
const makeGpsVessel = (delayMins: number, time = 1000): Vessel => {
  const vessel = new Vessel({
    ...baseVessel,
    arrivingTerminalId: 5,
    departingTerminalId: 14,
    inService: true,
    isAtDock: true,
    scheduledDepartureTime: time,
    statusInService: true,
    statusSourceObservedAtMs: Date.now(),
    statusUpdatedAt: Date.now(),
    gpsDelay: {
      confidence: "high" as const,
      delaySeconds: delayMins * 60,
      explanation: "fixture",
      signals: {
        scheduledArrivalTime: time + 1200,
        scheduledDepartureTime: time,
      },
      source: "gps" as const,
    },
  });
  vessel.save();
  return vessel;
};

// slot fixture
const makeSlot = (
  delayMins: number,
  vessel: typeof baseVessel = baseVessel,
  time: number = 1000
): Slot =>
  ({
    allowsPassengers: true,
    allowsVehicles: true,
    crossing: {
      arrivalId: "5",
      departureDelta: delayMins * 60,
      departureId: "14",
      departureTime: time,
      driveUpCapacity: 50,
      hasDriveUp: true,
      hasReservations: false,
      isCancelled: false,
      reservableCapacity: 0,
      totalCapacity: 100,
    },
    hasPassed: false,
    mateId: "5",
    time,
    vessel,
    wuid: "Mon-10-00",
  }) as Slot;

// schedule fixture
const makeSchedule = (delayMins: number): Schedule =>
  ({
    date: "2026-06-27",
    key: "14-5-2026-06-27",
    mateId: "5",
    slots: [makeSlot(delayMins)],
    terminalId: "14",
    validRange: null,
  }) as Schedule;

describe("delay notifications", () => {
  // keep the fixture departure upcoming until a test advances time
  beforeEach(() => {
    vi.useFakeTimers();
    vi.setSystemTime(1_000_000);
    resetDelayNotificationState();
    Terminal.purge();
    Vessel.purge();
    process.env.BASE_URL = "https://ferry.fyi";
  });

  // restore the real clock for other notification suites
  afterEach(() => {
    Vessel.purge();
    vi.useRealTimers();
  });

  // reproduce a morning slot retaining its cached upcoming flag
  it("excludes elapsed sailings even when cached as upcoming", () => {
    getDelayNotificationEvents([makeSchedule(14)]);
    vi.setSystemTime(4_600_000);
    expect(getDelayNotificationEvents([makeSchedule(60)])).toEqual([]);
  });

  // retain the next sailing for the same vessel without matching the old watch
  it("selects the next departure after an elapsed cached slot", () => {
    vi.setSystemTime(1_100_000);
    const schedule = {
      ...makeSchedule(0),
      slots: [makeSlot(60), makeSlot(14, baseVessel, 2000)],
    } as Schedule;
    getDelayNotificationEvents([schedule]);
    schedule.slots[1].crossing.departureDelta = 31 * 60;
    expect(getDelayNotificationEvents([schedule])).toMatchObject([
      { departureTimes: [2000], threshold: 30 },
    ]);
  });

  // keep a genuinely overdue sailing eligible through its exact live gps leg
  it.each([true, false])(
    "retains fresh exact gps when docked=%s",
    (isAtDock) => {
      vi.setSystemTime(1_100_000);
      const schedule = makeSchedule(14);
      const current = makeGpsVessel(14);
      current.isAtDock = isAtDock;
      schedule.slots[0].vessel = current;
      getDelayNotificationEvents([schedule]);
      schedule.slots[0].vessel.gpsDelay.delaySeconds = 31 * 60;
      expect(getDelayNotificationEvents([schedule])).toMatchObject([
        { departureTimes: [1000], threshold: 30 },
      ]);
    }
  );

  // a later vessel's escalation cannot revive an unqualified morning watch
  it.each([
    { name: "missing current vessel", patch: {} },
    {
      name: "stale upstream with fresh receipt",
      patch: { statusSourceObservedAtMs: 919_999 },
    },
    { name: "stale receipt", patch: { statusUpdatedAt: 919_999 } },
    { name: "future upstream", patch: { statusSourceObservedAtMs: 1_100_001 } },
    { name: "future receipt", patch: { statusUpdatedAt: 1_100_001 } },
    { name: "inactive provider status", patch: { statusInService: false } },
    { name: "inactive metadata", patch: { inService: false } },
    {
      name: "reverse direction",
      patch: { departingTerminalId: 5, arrivingTerminalId: 14 },
    },
    { name: "different live leg", patch: { scheduledDepartureTime: 2000 } },
  ])("excludes cached gps with $name", ({ name, patch }) => {
    vi.setSystemTime(1_100_000);
    const current = makeGpsVessel(14);
    const morning = makeSlot(60, { ...current });
    const other = { ...baseVessel, id: "suquamish", name: "Suquamish" };
    const next = makeSlot(14, other, 2000);
    const schedule = { ...makeSchedule(0), slots: [morning, next] } as Schedule;
    getDelayNotificationEvents([schedule]);
    current.update(patch);
    // an omitted vessel must not fall back to the schedule's copied gps
    if (name === "missing current vessel") {
      Vessel.purge();
    }
    next.crossing.departureDelta = 31 * 60;
    expect(getDelayNotificationEvents([schedule])).toMatchObject([
      { departureTimes: [2000], threshold: 30 },
    ]);
    expect(morning.vessel.gpsDelay?.signals.scheduledDepartureTime).toBe(1000);
    expect(morning.hasPassed).toBe(false);
  });

  // expired telemetry cannot announce recovery or rearm the same delay
  it.each(["gps", "vessel delay"])(
    "preserves a future watch watermark with %s",
    (evidence) => {
      const current = makeGpsVessel(14, 4600);
      // a fresh vessel delay can predict another slot on the same service day
      if (evidence === "vessel delay") {
        current.gpsDelay = undefined;
        current.scheduledDepartureTime = 1000;
        current.departureDelta = 14 * 60;
      }
      const slot = { ...makeSlot(0, current, 4600), crossing: undefined };
      const schedule = { ...makeSchedule(0), slots: [slot] } as Schedule;
      getDelayNotificationEvents([schedule]);
      // exercise both timing sources without changing the watched future slot
      if (current.gpsDelay) {
        current.gpsDelay.delaySeconds = 31 * 60;
      } else {
        current.departureDelta = 31 * 60;
      }
      expect(getDelayNotificationEvents([schedule])).toMatchObject([
        { threshold: 30, type: "behind" },
      ]);
      vi.setSystemTime(1_181_000);
      expect(getDelayNotificationEvents([schedule])).toEqual([]);
      current.update({
        statusSourceObservedAtMs: Date.now(),
        statusUpdatedAt: Date.now(),
      });
      expect(getDelayNotificationEvents([schedule])).toEqual([]);
      // only a newly qualified zero can announce recovery
      if (current.gpsDelay) {
        current.gpsDelay.delaySeconds = 0;
      } else {
        current.departureDelta = 0;
      }
      expect(getDelayNotificationEvents([schedule])).toMatchObject([
        { type: "on-schedule" },
      ]);
    }
  );

  // another cached service date must not reset today's threshold
  it("keeps route thresholds separate across service dates", () => {
    const current = makeSchedule(14);
    const future = {
      ...makeSchedule(0),
      date: "2026-06-28",
      slots: [makeSlot(0, baseVessel, 87_400)],
    } as Schedule;
    getDelayNotificationEvents([current, future]);
    current.slots[0].crossing.departureDelta = 17 * 60;
    expect(getDelayNotificationEvents([current, future])).toHaveLength(1);
    expect(getDelayNotificationEvents([current, future])).toEqual([]);
  });

  it("notifies when a vessel crosses a projected delay threshold", () => {
    getDelayNotificationEvents([makeSchedule(14)]);

    const events = getDelayNotificationEvents([makeSchedule(17)]);

    expect(events).toMatchObject([
      {
        delayMins: 17,
        mateId: "5",
        terminalId: "14",
        threshold: 15,
        type: "behind",
        vessels: [{ delayMins: 17, vesselName: "Tokitae" }],
      },
    ]);
  });

  // route threshold regression
  it("does not repeat a route threshold for another delayed vessel", () => {
    const suquamish = { ...baseVessel, id: "suquamish", name: "Suquamish" };
    getDelayNotificationEvents([
      {
        ...makeSchedule(17),
        slots: [makeSlot(17), makeSlot(14, suquamish, 2000)],
      } as Schedule,
    ]);

    const events = getDelayNotificationEvents([
      {
        ...makeSchedule(17),
        slots: [makeSlot(17), makeSlot(16, suquamish, 2000)],
      } as Schedule,
    ]);

    expect(events).toEqual([]);
  });

  // route summary regression
  it("includes every delayed route vessel when a higher threshold is crossed", () => {
    const suquamish = { ...baseVessel, id: "suquamish", name: "Suquamish" };
    getDelayNotificationEvents([
      {
        ...makeSchedule(17),
        slots: [makeSlot(17), makeSlot(29, suquamish, 2000)],
      } as Schedule,
    ]);

    const events = getDelayNotificationEvents([
      {
        ...makeSchedule(17),
        slots: [makeSlot(17), makeSlot(31, suquamish, 2000)],
      } as Schedule,
    ]);

    expect(events).toMatchObject([
      {
        threshold: 30,
        vessels: [
          { delayMins: 31, vesselName: "Suquamish" },
          { delayMins: 17, vesselName: "Tokitae" },
        ],
      },
    ]);
  });

  it("uses the highest newly crossed threshold after a jump", () => {
    getDelayNotificationEvents([makeSchedule(17)]);

    const events = getDelayNotificationEvents([makeSchedule(46)]);

    expect(events).toHaveLength(1);
    expect(events[0]).toMatchObject({ threshold: 45, type: "behind" });
  });

  // route re-cross regression
  it("notifies when a route drops below and crosses a threshold again", () => {
    getDelayNotificationEvents([makeSchedule(14)]);
    getDelayNotificationEvents([makeSchedule(17)]);
    getDelayNotificationEvents([makeSchedule(14)]);

    const events = getDelayNotificationEvents([makeSchedule(17)]);

    expect(events).toMatchObject([{ threshold: 15, type: "behind" }]);
  });

  it("notifies when a delayed vessel returns to schedule", () => {
    getDelayNotificationEvents([makeSchedule(17)]);

    const events = getDelayNotificationEvents([makeSchedule(0)]);

    expect(events).toMatchObject([
      {
        delayMins: 0,
        type: "on-schedule",
        vessels: [],
      },
    ]);
  });

  it("formats notifications for the schedule page", () => {
    new Terminal({
      abbreviation: "MUK",
      aliases: ["muk"],
      bulletins: [],
      cameras: [],
      hasElevator: false,
      hasFood: false,
      hasOverheadLoading: false,
      hasRestroom: false,
      hasWaitingRoom: false,
      id: "14",
      info: {},
      location: { address: {}, latitude: 0, longitude: 0 },
      mates: [],
      name: "Mukilteo",
      popularity: 0,
      routes: {},
      slug: "mukilteo",
      terminalUrl: "",
      vesselWatchUrl: "",
      waitTimes: [],
    }).save();
    new Terminal({
      abbreviation: "CLI",
      aliases: ["cli"],
      bulletins: [],
      cameras: [],
      hasElevator: false,
      hasFood: false,
      hasOverheadLoading: false,
      hasRestroom: false,
      hasWaitingRoom: false,
      id: "5",
      info: {},
      location: { address: {}, latitude: 0, longitude: 0 },
      mates: [],
      name: "Clinton",
      popularity: 0,
      routes: {},
      slug: "clinton",
      terminalUrl: "",
      vesselWatchUrl: "",
      waitTimes: [],
    }).save();

    const content = formatDelayNotification({
      delayMins: 17,
      key: "14:5",
      mateId: "5",
      terminalId: "14",
      threshold: 15,
      type: "behind",
      vessels: [{ delayMins: 17, vesselName: "Tokitae" }],
    });

    expect(content).toEqual({
      body: "Tokitae is 17mins late",
      title: "Mukilteo/Clinton is 15+ mins behind",
      url: "https://ferry.fyi/mukilteo/clinton",
    });
  });
});
