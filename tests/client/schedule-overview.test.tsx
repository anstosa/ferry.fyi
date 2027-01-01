// @vitest-environment jsdom
/* eslint prettier/prettier: ["error", { "trailingComma": "none" }] */

import { DateTime } from "luxon";
import React from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { MemoryRouter } from "react-router-dom";
import { describe, expect, it } from "vitest";

import { ScheduleOverview } from "../../client/components/ScheduleOverview";
import { type Bulletin, Level } from "../../shared/contracts/bulletins";
import type { Schedule } from "../../shared/contracts/schedules";
import { createForecastSlot } from "../fixtures/forecastSlot";

type OverviewProps = React.ComponentProps<typeof ScheduleOverview>;
const time = DateTime.fromISO("2026-10-07T12:00:00", {
  zone: "America/Los_Angeles"
});
const terminal: OverviewProps["terminal"] = {
  abbreviation: "SEA",
  bulletins: [],
  id: "7",
  mates: [{ id: "3" }, { id: "4" }],
  name: "Seattle",
  waitTimes: [
    {
      description: "Arrive 30–60 minutes before sailing.",
      time: 0,
      title: "Seattle / Bainbridge"
    }
  ]
};
const mate: OverviewProps["mate"] = {
  ...terminal,
  abbreviation: "BBG",
  id: "3",
  mates: [{ id: "7" }],
  name: "Bainbridge"
};
const mukilteo: OverviewProps["terminal"] = {
  abbreviation: "MUK",
  bulletins: [],
  id: "14",
  name: "Mukilteo",
  waitTimes: []
};
const clinton: OverviewProps["mate"] = {
  ...mukilteo,
  abbreviation: "CLI",
  id: "5",
  name: "Clinton"
};

// construct a real typed sailing with only scenario timing changed
const getSchedule = (date = "2026-10-07"): Schedule => ({
  date,
  key: `7-3-${date}`,
  mateId: "3",
  slots: [
    {
      ...createForecastSlot({ fullRisk: "low", spacesLeft: 50 }),
      time: time.plus({ minutes: 30 }).toSeconds()
    }
  ],
  sourceUpdatedAt: time.minus({ minutes: 5 }).toSeconds(),
  terminalId: "7",
  validRange: null
});

// attach a gps delay to this sailing rather than an unrelated vessel leg
const getDelayedSchedule = (delayMins = 15): Schedule => {
  const schedule = getSchedule();
  const slot = schedule.slots[0];
  slot.vessel.gpsDelay = {
    confidence: "high",
    delaySeconds: delayMins * 60,
    explanation: "GPS fixture",
    signals: {
      dockDelaySeconds: delayMins * 60,
      etaDelaySeconds: null,
      progress: 0,
      scheduledArrivalTime: slot.time + 1800,
      scheduledDepartureTime: slot.time
    },
    source: "gps"
  };
  return schedule;
};

// supply a vehicle report explicitly located at the departure terminal
const getAlert = (overrides: Partial<Bulletin> = {}): Bulletin => ({
  bodyHTML: "",
  bodyText: "A 60 Minute Wait is reported at Seattle for vehicle traffic.",
  date: time.minus({ minutes: 20 }).toSeconds(),
  level: Level.HIGH,
  routePrefix: "SEA/BBG",
  terminalId: "7",
  title: "Vehicle wait report",
  ...overrides
});

// pair the headline duration with a different duration in the body
const getMukilteoAlert = (overrides: Partial<Bulletin> = {}): Bulletin =>
  getAlert({
    bodyText: "A Two Hour Wait is reported at Mukilteo for vehicle traffic.",
    routePrefix: "All",
    terminalId: "14",
    title: "Mukilteo Terminal Status - One Hour Wait for Drivers",
    ...overrides
  });

// inspect semantic initial html without browser or network collaborators
const render = (overrides: Partial<OverviewProps> = {}): HTMLElement => {
  const container = document.createElement("div");
  container.innerHTML = renderToStaticMarkup(
    <MemoryRouter>
      <ScheduleOverview
        mate={mate}
        schedule={getSchedule()}
        selectedDate="2026-10-07"
        terminal={terminal}
        time={time}
        {...overrides}
      />
    </MemoryRouter>
  );
  return container;
};

// inspect the wait card separately from sailing and page timestamps
const getWaitCard = (page: HTMLElement): HTMLElement =>
  page.querySelector<HTMLElement>('[aria-labelledby="schedule-wait-heading"]')!;

describe("wait-first schedule overview", () => {
  // every positive projected delay updates both the clock and its status color
  it.each([1, 3, 15])(
    "reflects a %i minute delay in the next sailing card",
    (delayMins) => {
      const page = render({ schedule: getDelayedSchedule(delayMins) });
      const next = page.querySelector(
        '[aria-labelledby="schedule-next-heading"]'
      )!;
      const departure = next.querySelector("time")!;
      const expected = time.plus({ minutes: 30 + delayMins });

      expect(departure.textContent).toBe(expected.toFormat("h:mm a"));
      expect(departure.getAttribute("datetime")).toBe(expected.toISO());
      expect(departure.classList).toContain("text-late-light");
      expect(departure.classList).toContain("dark:text-late-dark");
      expect(next.textContent).not.toContain("min late");
      expect(next.textContent).toContain("Scheduled 12:30 PM");
    }
  );

  // an overdue scheduled time remains next while its projected departure is ahead
  it("keeps a delayed sailing next after its published departure time", () => {
    const page = render({
      schedule: getDelayedSchedule(),
      time: time.plus({ minutes: 40 })
    });
    const next = page.querySelector(
      '[aria-labelledby="schedule-next-heading"]'
    )!;
    expect(next.querySelector("time")?.textContent).toBe("12:45 PM");
    expect(next.textContent).not.toContain("No remaining sailings listed");
  });

  // on-time departures keep their scheduled time without a delay claim
  it("keeps an on-time next departure uncolored", () => {
    const page = render({ schedule: getDelayedSchedule(0) });
    const next = page.querySelector(
      '[aria-labelledby="schedule-next-heading"]'
    )!;
    expect(next.querySelector("time")?.textContent).toBe("12:30 PM");
    expect(next.querySelector("time")?.classList).not.toContain(
      "text-late-light"
    );
    expect(next.textContent).not.toContain("min late");
    expect(next.textContent).not.toContain("Scheduled 12:30 PM");
  });

  // another sailing's gps leg cannot shift this departure
  it("ignores gps delay belonging to another sailing", () => {
    const schedule = getDelayedSchedule();
    schedule.slots[0].vessel.gpsDelay!.signals.scheduledDepartureTime -= 3600;
    const page = render({ schedule });
    const next = page.querySelector(
      '[aria-labelledby="schedule-next-heading"]'
    )!;
    expect(next.querySelector("time")?.textContent).toBe("12:30 PM");
    expect(next.textContent).not.toContain("min late");
  });

  // live delay must not leak into another selected service date
  it("keeps a dated first sailing on its published time", () => {
    const schedule = getDelayedSchedule();
    schedule.date = "2026-10-08";
    const page = render({ schedule, selectedDate: schedule.date });
    const next = page.querySelector(
      '[aria-labelledby="schedule-next-heading"]'
    )!;
    expect(next.textContent).toContain("First listed sailing");
    expect(next.querySelector("time")?.textContent).toBe("12:30 PM");
    expect(next.querySelector("time")?.classList).not.toContain(
      "text-late-light"
    );
    expect(next.textContent).not.toContain("min late");
  });

  // cancellation takes priority over any carried delay
  it.each(["tidal", "crossing"])(
    "keeps a %s cancellation on its scheduled time",
    (reason) => {
      const schedule = getDelayedSchedule();
      // exercise both cancellation sources exposed by the schedule contract
      if (reason === "tidal") {
        schedule.slots[0].cancellationReason = "tidal";
      } else {
        schedule.slots[0].crossing = {
          ...createForecastSlot({
            fullRisk: "low",
            spacesLeft: 50,
            withLiveCapacity: true
          }).crossing!,
          isCancelled: true
        };
      }
      const page = render({ schedule });
      const next = page.querySelector(
        '[aria-labelledby="schedule-next-heading"]'
      )!;
      expect(next.textContent).toContain("Cancelled");
      expect(next.querySelector("time")?.textContent).toBe("12:30 PM");
      expect(next.querySelector("time")?.classList).not.toContain(
        "text-late-light"
      );
      expect(next.textContent).not.toContain("min late");
    }
  );

  // retain known route answers while reports and departures remain unresolved
  it("skeletonizes only the loading wait report and departure values", () => {
    const page = render({
      reportsLoading: true,
      schedule: null,
      scheduleLoading: true
    });
    const busyRegions = Array.from(
      page.querySelectorAll<HTMLElement>('[role="status"][aria-busy="true"]')
    );

    expect(page.querySelector("h1")?.textContent).toContain(
      "Seattle to Bainbridge ferry wait times & schedule"
    );
    expect(page.textContent).toContain("October 7, 2026");
    expect(page.querySelector("#schedule-wait-heading")?.textContent).toBe(
      "Vehicle wait"
    );
    expect(page.querySelector("#schedule-next-heading")?.textContent).toBe(
      "Next sailing"
    );
    expect(
      busyRegions.map((region) => region.getAttribute("aria-label"))
    ).toEqual(["Loading WSF wait reports", "Loading next sailing"]);
    expect(page.querySelectorAll(".skeleton")).toHaveLength(2);
    expect(
      page.querySelector('nav[aria-label="Route quick links"]')
    ).not.toBeNull();
    page
      .querySelectorAll("h1, h2, nav a")
      .forEach((element) =>
        expect(element.closest('[role="status"]')).toBeNull()
      );
    expect(page.textContent).not.toContain("No WSF wait report available");
    expect(page.textContent).not.toContain("Departure data unavailable");
    expect(page.textContent).not.toContain("No remaining sailings listed");
  });

  // unavailable remains unknown inside the compact answer cards
  it("renders a directional heading and unknown wait in a two-card mobile grid", () => {
    const page = render();
    expect(page.querySelectorAll("h1")).toHaveLength(1);
    expect(page.querySelector("h1")?.textContent).toContain(
      "Seattle to Bainbridge"
    );
    const wait = page.querySelector(
      '[aria-labelledby="schedule-wait-heading"]'
    );
    const next = page.querySelector(
      '[aria-labelledby="schedule-next-heading"]'
    );
    expect(wait?.textContent).toContain("No WSF wait report available");
    expect(wait?.textContent).not.toContain("30–60");
    expect(wait?.parentElement?.classList).toContain("grid");
    expect(wait?.parentElement?.classList).toContain("grid-cols-2");
    // verify both compact answer cards
    for (const card of [wait, next]) {
      expect(
        card?.classList.contains("bg-black") ||
          card?.classList.contains("bg-blue-dark") ||
          card?.classList.contains("bg-blue-darkest")
      ).toBe(true);
      expect(card?.classList).toContain("text-white");
    }
    expect(page.textContent).not.toContain("Plan your crossing");
    expect(page.textContent).not.toContain(
      "How to read wait times and vehicle space"
    );
    expect(page.textContent).not.toContain("This does not mean");
    expect(page.textContent).not.toContain("boarding guarantee");
  });

  // keep the date and departure answer without duplicate time-zone or source copy
  it("uses a concise next sailing card while preserving the selected date", () => {
    const page = render();
    const next = page.querySelector(
      '[aria-labelledby="schedule-next-heading"]'
    );

    expect(page.querySelector('time[datetime="2026-10-07"]')?.textContent).toBe(
      "October 7, 2026"
    );
    expect(page.textContent).not.toContain("Pacific time");
    expect(next?.querySelector("h2")?.textContent).toBe("Next sailing");
    expect(next?.querySelectorAll("time")).toHaveLength(1);
    expect(next?.textContent).toContain("12:30 PM");
    expect(next?.textContent).not.toContain("Test Vessel");
    expect(next?.textContent).not.toContain("Source:");
  });

  // mirror the route footer destinations without dating today's canonical links
  it("renders icon quick links for every secondary route view", () => {
    const page = render();
    const quickLinks = page.querySelector(
      'nav[aria-label="Route quick links"]'
    );
    const links = Array.from(quickLinks?.querySelectorAll("a") ?? []);
    expect(links.map((link) => link.textContent?.trim())).toEqual([
      "What boat will I make?",
      "Ferry line cameras",
      "Terminal info",
      "Schedule from Bainbridge",
      "Route Map",
      "How much does it cost?",
      "Tickets",
      "WSF Alerts"
    ]);
    expect(links.map((link) => link.getAttribute("href"))).toEqual([
      "/seattle/bainbridge/navigation",
      "/seattle/bainbridge/cameras",
      "/seattle/terminal",
      "/bainbridge",
      "/seattle/bainbridge/map",
      "/seattle/bainbridge/fare",
      "/tickets",
      "/seattle/bainbridge/alerts"
    ]);
    // all planning buttons participate in the same flex wrapping container
    expect(page.querySelectorAll("nav")).toHaveLength(1);
    expect(quickLinks?.classList).toContain("flex");
    expect(quickLinks?.classList).toContain("flex-wrap");
    expect(quickLinks?.classList).not.toContain("grid");
    // keep icons and left-aligned one-line labels at natural widths
    for (const link of links) {
      expect(link.querySelector("svg")).not.toBeNull();
      expect(link.classList).toContain("w-fit");
      expect(link.classList).toContain("whitespace-nowrap");
      expect(link.classList).toContain("text-left");
      expect(link.classList).toContain("justify-start");
    }
  });

  // show the headline duration only on the named departure
  it("keeps repeated Mukilteo reports off Clinton departures", () => {
    const report = getMukilteoAlert();
    const mukilteoFeed = { ...mukilteo, bulletins: [report] };
    const clintonFeed = {
      ...clinton,
      bulletins: [{ ...report, terminalId: clinton.id }]
    };
    const wait = getWaitCard(
      render({ terminal: mukilteoFeed, mate: clintonFeed })
    );
    const reverse = getWaitCard(
      render({ terminal: clintonFeed, mate: mukilteoFeed })
    );

    expect(wait.querySelector("p")?.textContent).toBe("One Hour Wait");
    expect(wait.textContent).toContain("WSF wait report");
    expect(wait.textContent).not.toContain(report.title);
    expect(wait.textContent).not.toContain(report.bodyText);
    expect(wait.querySelector("time")?.getAttribute("datetime")).toBe(
      DateTime.fromSeconds(report.date, { zone: "America/Los_Angeles" }).toISO()
    );
    expect(reverse.textContent).toContain("No WSF wait report available");
    expect(reverse.querySelector("time")).toBeNull();
  });

  // recognize explicitly located reports in the other feed
  it("finds a Mukilteo wait in the Clinton feed ahead of a newer unnamed report", () => {
    const report = getMukilteoAlert({ terminalId: clinton.id });
    const unnamed = getMukilteoAlert({
      bodyText: "",
      date: report.date + 60,
      title: "A 30 Minute Wait for Drivers boarding the ferry to Clinton."
    });
    const wait = getWaitCard(
      render({
        terminal: { ...mukilteo, bulletins: [unnamed] },
        mate: { ...clinton, bulletins: [report] }
      })
    );

    expect(wait.querySelector("p")?.textContent).toBe("One Hour Wait");
    expect(wait.querySelector("time")?.getAttribute("datetime")).toBe(
      DateTime.fromSeconds(report.date, { zone: "America/Los_Angeles" }).toISO()
    );
  });

  // use the queue clause from the body when the title supplies no duration
  it("shows a body-only Bainbridge wait despite its Seattle feed ID", () => {
    const alert = getAlert({
      bodyText:
        "A 60 Minute Wait is reported at Bainbridge for vehicle traffic.",
      title: "Terminal advisory"
    });
    const seattleFeed = { ...terminal, bulletins: [alert] };
    const wait = getWaitCard(render({ terminal: mate, mate: seattleFeed }));
    const reverse = getWaitCard(render({ terminal: seattleFeed }));

    expect(wait.querySelector("p")?.textContent).toBe("One Hour Wait");
    expect(wait.textContent).not.toContain(alert.bodyText);
    expect(wait.textContent).not.toContain(alert.title);
    expect(reverse.textContent).toContain("No WSF wait report available");
    expect(reverse.querySelector("time")).toBeNull();
  });

  // resolve the location independently from the duration
  it("uses description location evidence with a headline duration", () => {
    const report = getMukilteoAlert({
      bodyText: "This report applies at Mukilteo.",
      title: "45 Minute Wait for Drivers"
    });
    const wait = getWaitCard(
      render({
        terminal: mukilteo,
        mate: { ...clinton, bulletins: [report] }
      })
    );

    expect(wait.querySelector("p")?.textContent).toBe("45 Minute Wait");
  });

  // sort only supported source dates and keep the chosen report intact
  it("shows the newest eligible wait and its own valid update time", () => {
    const latest = getAlert();
    const wait = getWaitCard(
      render({
        terminal: {
          ...terminal,
          bulletins: [
            getAlert({
              date: Number.MAX_SAFE_INTEGER,
              bodyText: latest.bodyText.replace("60", "15")
            }),
            getAlert({
              date: latest.date - 60,
              bodyText: latest.bodyText.replace("60", "45")
            }),
            getAlert({ date: latest.date + 60, routePrefix: "SEA/BMT" })
          ]
        },
        mate: { ...mate, bulletins: [latest] }
      })
    );

    expect(wait.querySelector("p")?.textContent).toBe("One Hour Wait");
    expect(wait.querySelectorAll("time")).toHaveLength(1);
    expect(wait.querySelector("time")?.getAttribute("datetime")).toBe(
      DateTime.fromSeconds(latest.date, { zone: "America/Los_Angeles" }).toISO()
    );
  });

  // preserve feed order even when both dates are unusable
  it.each([
    [getAlert().date, getAlert().date],
    [0, Number.MAX_SAFE_INTEGER]
  ])(
    "keeps the first eligible wait on source time ties %#",
    (firstDate, secondDate) => {
      const first = getAlert({ date: firstDate });
      const second = getAlert({
        date: secondDate,
        bodyText: first.bodyText.replace("60", "45")
      });
      const wait = getWaitCard(
        render({
          terminal: { ...terminal, bulletins: [first] },
          mate: { ...mate, bulletins: [second] }
        })
      );

      expect(wait.querySelector("p")?.textContent).toBe("One Hour Wait");
    }
  );

  // unrelated destinations and inactive reports must not become this route's wait
  it.each([
    getAlert({ routePrefix: "SEA/BMT" }),
    getAlert({ level: Level.LOW }),
    getAlert({ bodyText: "A ferry delay causes a 60 Minute Wait." }),
    getAlert({
      bodyText: "A 60 Minute Wait for Drivers boarding the ferry to Bainbridge."
    }),
    getAlert({
      bodyText: "A vehicle wait of several minutes is reported at Seattle."
    }),
    getAlert({
      title: "Seattle Terminal Status - One Hour Wait for Drivers",
      bodyText: "A One Hour Wait is reported at Bainbridge for vehicle traffic."
    }),
    getAlert({
      title: "Seattle terminal elevator maintenance",
      bodyText:
        "Expect a 20 Minute Wait for the accessibility shuttle at Seattle Terminal."
    }),
    getAlert({ title: "Join the Ferry Riders Opinion Group" })
  ])("excludes an unrelated or inactive wait alert %#", (alert) => {
    const wait = getWaitCard(
      render({ terminal: { ...terminal, bulletins: [alert] } })
    );
    expect(wait.textContent).toContain("No WSF wait report available");
    expect(wait.textContent).not.toContain("WSF wait report ·");
    expect(wait.querySelector("time")).toBeNull();
  });

  // show an eligible report even when its source date is unusable
  it.each([0, Number.MAX_SAFE_INTEGER])(
    "shows the missing timestamp fallback for %i",
    (date) => {
      const wait = getWaitCard(
        render({
          terminal: {
            ...terminal,
            bulletins: [getAlert({ date, routePrefix: "All" })]
          }
        })
      );

      expect(wait.querySelector("p")?.textContent).toBe("One Hour Wait");
      expect(wait.textContent).toContain("WSF wait report");
      expect(wait.textContent).toContain("Source update time unavailable");
      expect(wait.querySelector("time")).toBeNull();
      expect(wait.textContent).not.toContain("1970");
    }
  );

  // service-day rollover follows the ferry's pacific 03:00 boundary
  it("retains current reports before 03:00 on the previous service date", () => {
    const earlyTime = time.set({ hour: 2 });
    const schedule = getSchedule("2026-10-06");
    schedule.slots[0].time = earlyTime.plus({ minutes: 30 }).toSeconds();
    const page = render({
      schedule,
      selectedDate: "2026-10-06",
      terminal: {
        ...terminal,
        bulletins: [
          getAlert({ date: earlyTime.minus({ minutes: 10 }).toSeconds() })
        ]
      },
      time: earlyTime
    });
    const wait = getWaitCard(page);
    expect(wait.querySelector("p")?.textContent).toBe("One Hour Wait");
    expect(wait.querySelector("time")).not.toBeNull();
  });

  // dated views cannot borrow today's queue report and retain secondary-link dates
  it("withholds current alerts on another service date", () => {
    const page = render({
      selectedDate: "2026-10-08",
      schedule: getSchedule("2026-10-08"),
      terminal: { ...terminal, bulletins: [getAlert()] }
    });
    const wait = getWaitCard(page);
    expect(wait.textContent).toContain("Wait time not forecast");
    expect(wait.textContent).not.toContain("One Hour Wait");
    expect(wait.querySelector("time")).toBeNull();
    const quickLinks = page.querySelector(
      'nav[aria-label="Route quick links"]'
    );
    expect(quickLinks).not.toBeNull();
    expect(quickLinks?.textContent ?? "").not.toContain(
      "What boat will I make?"
    );
    expect(
      Array.from(quickLinks?.querySelectorAll("a") ?? []).map((link) =>
        link.getAttribute("href")
      )
    ).toEqual([
      "/seattle/bainbridge/cameras?date=2026-10-08",
      "/seattle/terminal?date=2026-10-08",
      "/bainbridge?date=2026-10-08",
      "/seattle/bainbridge/map?date=2026-10-08",
      "/seattle/bainbridge/fare?date=2026-10-08",
      "/tickets",
      "/seattle/bainbridge/alerts?date=2026-10-08"
    ]);
  });

  // a cancelled next-listed departure is not an operating or catchable ferry
  it("marks cancellation and never equates departure time with queue wait", () => {
    const schedule = getSchedule();
    schedule.slots[0].cancellationReason = "tidal";
    const page = render({ schedule });
    const next = page.querySelector(
      '[aria-labelledby="schedule-next-heading"]'
    );
    expect(next?.textContent).toContain("Cancelled");
    expect(next?.querySelector("time")).not.toBeNull();
    expect(page.textContent).not.toContain("boarding guarantee");
  });
});
