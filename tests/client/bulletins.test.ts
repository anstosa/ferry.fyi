// @vitest-environment jsdom

import { describe, expect, it } from "vitest";

import { Level, type Bulletin } from "../../shared/contracts/bulletins";
import type { Terminal } from "../../shared/contracts/terminals";
import { getRouteBulletins, getWaitTime } from "../../client/lib/bulletins";

const getTerminal = (id: string, bulletins: Bulletin[] | undefined): Terminal =>
  ({ id, name: id, bulletins }) as Terminal;

describe("bulletin summaries", () => {
  // share queue subject and cleared-state decisions with notification routing
  it.each([
    [
      "20 Minute Wait to board the shuttle and 60 minutes for vehicles",
      "1hr wait"
    ],
    ["No longer a 20 Minute Wait for vehicles and now 60 minutes", "1hr wait"],
    ["One 1/2 Hour Wait for vehicles", "1.5hr wait"],
    ["20 Minute Wait for the accessibility shuttle", null],
    ["20 Minute Wait to board the shuttle", null],
    ["20 Minute Wait to buy tickets", null],
    ["No longer a 20 Minute Wait", null],
    ["No longer a 20 Minute Wait; 60 Minute Wait for vehicles", "1hr wait"],
    [
      "No longer a 20 Minute Wait and now a 60 Minute Wait for vehicles",
      "1hr wait"
    ],
    [
      "20 Minute Wait to board the shuttle and a 60 Minute Wait for vehicles",
      "1hr wait"
    ],
    [
      "20 Minute Wait to board the shuttle; 60 Minute Wait for vehicles",
      "1hr wait"
    ],
    ["20 Minute Wait for vehicles; have your boarding pass ready", "20min wait"]
  ])("summarizes only an active vehicle wait: %s", (title, expected) => {
    expect(getWaitTime({ title } as Bulletin)).toBe(expected);
  });

  it("formats WSF wait-time bulletin titles", () => {
    expect(getWaitTime({ title: "Seattle: 90 Minute Wait" } as Bulletin)).toBe(
      "1.5hr wait"
    );
    expect(getWaitTime({ title: "Service update" } as Bulletin)).toBeNull();
  });
});

describe("route bulletins", () => {
  // recover the same html-only cancellation as the initial server render
  it.each([
    "&#10",
    "&#xA",
    "&#9",
    "&nbsp;",
    "&NonBreakingSpace;",
    "&#160;",
    "&#x2009;",
    "&NewLine;",
    "&#10;",
    "&#xA;"
  ])(
    "uses visible html text for legacy cancellation severity with %s",
    (space) => {
      const legacy = {
        bodyHTML: `<p>The 4:10 p.m. sai<strong>ling</strong>${space}is canceled.</p>`,
        bodyText: "",
        date: 100,
        level: Level.INFO,
        terminalId: "5",
        title: "Adjusted schedule"
      } as Bulletin;
      const visible = getRouteBulletins(getTerminal("5", [legacy]), null);
      expect(visible).toHaveLength(1);
      expect(visible[0].level).toBe(Level.HIGH);
      expect(visible[0].bodyText.replace(/\s+/g, " ")).toBe(
        "The 4:10 p.m. sailing is canceled."
      );
    }
  );

  // retain primary restrictions when a saved title mentions an incidental event
  it.each([
    ["Public meeting on sailing cancellations", Level.LOW],
    ["Open house about terminal closures", Level.LOW],
    [
      "Mukilteo terminal is closed to vehicles and pedestrians are not permitted to enter",
      Level.HIGH
    ],
    ["Mukilteo terminal is closed to all vehicles", Level.INFO],
    [
      "Terminal restrooms closed while the public meeting on Thursday takes place",
      Level.INFO
    ],
    ["Roadway closed for the open house about new schedules", Level.INFO],
    [
      "Terminal restrooms closed during the public meeting on Thursday",
      Level.INFO
    ],
    ["Roadway closed during the open house about new schedules", Level.INFO],
    ["Mukilteo terminal is closed to vehicles and all pedestrians", Level.HIGH],
    ["You are invited to a public meeting about terminal restrooms", Level.LOW]
  ])("applies the primary subject before rendering %s", (title, level) => {
    const notice = {
      bodyHTML: "",
      bodyText: "Current WSF notice.",
      date: 100,
      level: Level.HIGH,
      terminalId: "5",
      title
    } as Bulletin;
    const visible = getRouteBulletins(getTerminal("5", [notice]), null);
    expect(visible.map((bulletin) => bulletin.level)).toEqual(
      level === Level.LOW ? [] : [level]
    );
  });

  // apply current categories to saved api levels before filtering and counting
  it("hides cleared and accessibility notices and downgrades passenger loading", () => {
    const bulletins = [
      "Service restored",
      "ADA Alert - Elevator out of service",
      "Community meeting",
      "ADA Alert - Passenger overhead loading unavailable",
      "Boarding pass required daily",
      "The 7:05am sailing is canceled"
    ].map(
      // retain the old high impact label to exercise reclassification
      (title) => ({
        bodyHTML: "",
        bodyText: "Current WSF notice.",
        date: 100,
        level: Level.HIGH,
        routePrefix: "All",
        terminalId: "5",
        title
      })
    );
    const visible = getRouteBulletins(getTerminal("5", bulletins), null);
    expect(visible.map(
      // compare the actual rows and severity used by the route page
      ({ title, level }) => [title, level]
    )).toEqual([
      ["ADA Alert - Passenger overhead loading unavailable", Level.INFO],
      ["Boarding pass required daily", Level.INFO],
      ["The 7:05am sailing is canceled", Level.HIGH]
    ]);
  });

  // filter cached promotions from both sides while retaining service alerts
  it("excludes opinion-group alerts from the route list and count", () => {
    const promotion = {
      bodyText: "Join the Ferry Riders Opinion Group today.",
      date: 300,
      level: Level.HIGH,
      terminalId: "5",
      title: "All routes - Have your say",
    } as Bulletin;
    const legacyPromotion = {
      bodyHTML:
        "<p>Ferry Riders <strong>Opinion Group</strong> recruitment</p>",
      date: 200,
      terminalId: "14",
      title: "All routes - Join us",
    } as Bulletin;
    const serviceAlert = {
      bodyText: "Use the alternate loading area.",
      date: 100,
      level: Level.HIGH,
      terminalId: "5",
      title: "Terminal construction",
    } as Bulletin;
    const bulletins = getRouteBulletins(
      getTerminal("5", [promotion, serviceAlert]),
      getTerminal("14", [legacyPromotion])
    );

    expect(bulletins).toHaveLength(1);
    expect(bulletins[0].title).toBe("Terminal construction");
  });

  it("normalizes legacy API bulletins", () => {
    const legacyBulletin = {
      bodyHTML: "<p>Service &amp; loading update</p>",
      date: 100,
      terminalId: "5",
      title: "Clinton update",
    } as Bulletin;

    expect(getRouteBulletins(getTerminal("5", [legacyBulletin]), null)).toEqual(
      [
        {
          ...legacyBulletin,
          bodyText: "Service & loading update",
          level: Level.HIGH,
          routePrefix: "All",
        },
      ]
    );
  });

  it("deduplicates legacy route bulletins", () => {
    const bulletin = {
      bodyHTML: "<p>Route update</p>",
      date: 100,
      terminalId: "5",
      title: "Service alert",
    } as Bulletin;
    const mateBulletin = { ...bulletin, terminalId: "14" };

    expect(
      getRouteBulletins(
        getTerminal("5", [bulletin]),
        getTerminal("14", [mateBulletin])
      )
    ).toHaveLength(1);
  });

  it("handles terminals without a bulletin list", () => {
    expect(getRouteBulletins(getTerminal("5", undefined), null)).toEqual([]);
  });
});
