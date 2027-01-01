import { convert } from "html-to-text";
import { describe, expect, it } from "vitest";

import { Bulletin } from "../../server/models/Bulletin";
import { Terminal } from "../../server/models/Terminal";
import { Level } from "../../shared/contracts/bulletins";
import { getVisibleBulletins } from "../../shared/lib/bulletins";

describe("Bulletin seed serialization", () => {
  // classify restroom advisories regardless of capitalization
  it.each([
    ["Coupeville restrooms unavailable", "info"],
    ["Clinton Restrooms Unavailable", "info"],
    ["Coupeville restooms unavailable", "high"]
  ])("assigns %s impact %s", (title, expected) => {
    expect(
      Bulletin.serializeInput({
        bodyHTML: "<p>Portable restrooms are available.</p>",
        date: 1,
        terminalId: "11",
        title
      }).level
    ).toBe(expected);
  });

  it("normalizes raw bundled WSF bulletins before the Alerts view receives them", () => {
    expect(
      Bulletin.serializeInput({
        bodyHTML: "<p>Slip closed</p>",
        date: 1_784_475_000,
        terminalId: "5",
        title: "Muk/Clin - Terminal construction",
        url: "/5/alerts"
      })
    ).toMatchObject({
      bodyText: "Slip closed",
      level: "high",
      title: "Terminal construction"
    });
  });

  // preserve boat counts in fresh payloads and recover older clipped titles
  it.each(["One-boat service today", "Two-boat schedule today"])(
    "round-trips %s as advisory",
    (title) => {
      const bulletin = Bulletin.serializeInput({
        bodyHTML: "<p>The 4:10 p.m. sailing is canceled.</p>",
        date: 1,
        terminalId: "9",
        title: `Faunt/Va/SW - ${title}`
      });

      expect(bulletin.title).toBe(title);
      expect(bulletin.level).toBe(Level.INFO);
      expect(getVisibleBulletins([bulletin])).toEqual([bulletin]);
      const clipped = { ...bulletin, title: title.split("-")[1] };
      expect(getVisibleBulletins([{ ...clipped, level: Level.HIGH }])).toEqual([
        clipped
      ]);
      expect(getVisibleBulletins([{ ...clipped, level: Level.LOW }])).toEqual(
        []
      );
    }
  );

  // strip only real compact route labels and preserve semantic compounds
  it("keeps unprefixed hyphenated advisory titles and resolves provider labels", () => {
    const [mukilteo] = Terminal.getOrCreate("14", { id: "14" });
    const [clinton] = Terminal.getOrCreate("5", { id: "5" });
    try {
      const source = {
        bodyHTML: "<p>Check the operating schedule.</p>",
        date: 1,
        terminalId: "5",
        title: "Reduced-service schedule today"
      };
      const plain = Bulletin.serializeInput(source);
      const labeled = Bulletin.serializeInput({
        ...source,
        title: `MUK/CLI-Alert-${source.title}`
      });
      const global = Bulletin.serializeInput({
        ...source,
        title: `All-Alert-${source.title}`
      });
      expect(plain).toMatchObject({
        title: source.title,
        level: Level.INFO,
        routePrefix: "All"
      });
      expect(labeled).toEqual({ ...plain, routePrefix: "MUK/CLI" });
      expect(global).toEqual(plain);
      expect(getVisibleBulletins([plain, labeled, global])).toEqual([
        plain,
        labeled,
        global
      ]);
    } finally {
      mukilteo.purge();
      clinton.purge();
    }
  });

  // assert the notification candidate without touching any delivery path
  it.each([
    ["20 Minute Wait for the accessibility shuttle", "", undefined],
    ["20 Minute Wait to board the shuttle", "", undefined],
    ["No longer a 20 Minute Wait", "", undefined],
    [
      "No longer a 20 Minute Wait and now a 60 Minute Wait for vehicles",
      "",
      "wait-times"
    ],
    [
      "20 Minute Wait to board the shuttle and a 60 Minute Wait for drivers",
      "",
      "wait-times"
    ],
    [
      "20 Minute Wait to board the shuttle and 60 minutes for vehicles",
      "",
      "wait-times"
    ],
    [
      "No longer a 20 Minute Wait for vehicles and now 60 minutes",
      "",
      "wait-times"
    ],
    [
      "Route suspended",
      "60 minutes for vehicles and 20 Minute Wait to board the shuttle",
      "wait-times"
    ],
    [
      "20 Minute Wait to board the shuttle and 60 minutes before the next sailing",
      "",
      undefined
    ],
    [
      "No longer a 20 Minute Wait for drivers and a 30 Minute Wait to board the shuttle",
      "",
      undefined
    ],
    ["Ticketing wait of 20 minutes", "", undefined],
    ["Seattle Terminal Status: 20 Minute Wait", "", "wait-times"],
    ["20 Minute Wait for drivers. Boarding pass required", "", "wait-times"],
    ["Vehicle queue has cleared", "", undefined],
    ["Modified schedule", "", undefined],
    ["Modified sailing schedule today", "", undefined],
    ["An additional sailing added tonight", "", undefined],
    ["Terminal restrooms closed during the festival", "", undefined],
    [
      "Overhead passenger loading unavailable during the festival",
      "",
      undefined
    ],
    ["Extra sailings added this weekend", "", undefined],
    ["Upper deck elevator temporarily out of service", "", undefined],
    [
      "Vessel #2 out of service",
      "Other vessels will operate. We canceled the 4:10 p.m. departure.",
      "service-alerts"
    ],
    [
      "Full service restored, but Mukilteo terminal closed. Parking is available at Clinton",
      "",
      "service-alerts"
    ],
    [
      "Full service restored, but Mukilteo terminal is closed and the parking lot is full",
      "",
      "service-alerts"
    ],
    [
      "Full service restored; yesterday’s 4:10 p.m. sailing was canceled",
      "",
      undefined
    ],
    [
      "Full service restored; yesterday’s 4:10 p.m. sailing was canceled and today’s 5:30 p.m. sailing is canceled",
      "",
      "service-alerts"
    ],
    [
      "Full service restored; yesterday’s 4:10 p.m. and today’s 5:30 p.m. sailings were canceled",
      "",
      "service-alerts"
    ],
    [
      "Vessel #2 out of service",
      "Other vessels will operate. Tomorrow’s 5:30 p.m. and yesterday’s 4:10 p.m. sailings were canceled.",
      "service-alerts"
    ],
    [
      "Vessel #2 out of service",
      "Other vessels will operate. Today’s service update: yesterday’s 4:10 p.m. and 6:15 p.m. sailings were canceled.",
      undefined
    ],
    [
      "Full service restored, but Mukilteo terminal is closed to vehicles and foot passengers",
      "",
      "service-alerts"
    ],
    [
      "Mukilteo terminal is closed to vehicles and all pedestrians",
      "",
      "service-alerts"
    ],
    [
      "Mukilteo terminal is closed to vehicles and all pedestrians can still board",
      "",
      undefined
    ],
    [
      "Mukilteo terminal is closed to vehicles and pedestrians are not permitted to enter",
      "",
      "service-alerts"
    ],
    [
      "Mukilteo terminal is closed to vehicles and there is no pedestrian access",
      "",
      "service-alerts"
    ],
    [
      "Mukilteo terminal is closed to vehicles and pedestrians are temporarily not allowed to enter",
      "",
      "service-alerts"
    ],
    [
      "Mukilteo terminal is closed to vehicles and pedestrian access is under review",
      "",
      "service-alerts"
    ],
    [
      "Mukilteo terminal is closed to vehicles and pedestrians are permitted to board",
      "",
      undefined
    ],
    [
      "Service restored; Mukilteo terminal is closed to all vehicles",
      "",
      undefined
    ],
    ["Public meeting on sailing cancellations", "", undefined],
    ["Open house about terminal closures", "", undefined],
    [
      "Public meeting on sailing cancellations; the 4:10 p.m. sailing is canceled",
      "",
      "service-alerts"
    ],
    [
      "Full service restored. Today’s 5:30 p.m. departure and yesterday’s 4:10 p.m. departure were canceled",
      "",
      "service-alerts"
    ],
    [
      "Vessel #2 out of service",
      "Other vessels will operate. Yesterday’s 4:10 p.m. departure and tonight’s 5:30 p.m. departure were canceled.",
      "service-alerts"
    ],
    [
      "Vessel #2 out of service",
      "Other vessels will operate. The 4:10 p.m. and 6:15 p.m. sailings remain canceled today.",
      "service-alerts"
    ],
    [
      "Vessel #2 out of service",
      "The remaining vessels will operate on the two-boat schedule only if staffing permits.",
      "service-alerts"
    ],
    [
      "Full service restored, but Mukilteo terminal is closed to vehicles only",
      "",
      undefined
    ],
    [
      "Vessel #2 out of service",
      "Other vessels will operate. The 4:10 p.m. departure was canceled today.",
      "service-alerts"
    ],
    [
      "Vessel #2 out of service",
      "Other vessels will operate. The 4:10 p.m. and 6:15 p.m. sailings were canceled today.",
      "service-alerts"
    ],
    [
      "Vessel #2 out of service",
      "The ticket office will continue to operate.",
      "service-alerts"
    ],
    [
      "Vessel #3 out of service",
      "The remaining vessels cannot continue to operate this morning.",
      "service-alerts"
    ],
    [
      "Full service restored",
      "Last night's 4:10 p.m. departure was canceled.",
      undefined
    ],
    [
      "The vessel is not expected to return to service tonight",
      "",
      "service-alerts"
    ],
    [
      "Route suspended",
      "20 Minute Wait for the accessibility shuttle",
      "service-alerts"
    ],
    ["Ferry running late", "The vessel is delayed by 15 minutes.", undefined]
  ])(
    "uses the right notification eligibility and channel for %s",
    (title, bodyText, channel) => {
      const bulletin = new Bulletin({
        bodyHTML: "",
        bodyText,
        date: Math.floor(Date.now() / 1000) + 60,
        terminalId: "5",
        title
      });
      expect(bulletin.notificationCandidate()?.channel).toBe(channel);
    }
  );

  // compare legacy recovery to the installed formatter at real and encoded line breaks
  it.each([
    [
      "<p>The sailing&NewLine;is canceled.</p>",
      "The sailing is canceled.",
      Level.HIGH
    ],
    [
      "<p>The sailing&#10;is canceled.</p>",
      "The sailing is canceled.",
      Level.HIGH
    ],
    [
      "<p>The sailing&#10is canceled.</p>",
      "The sailing is canceled.",
      Level.HIGH
    ],
    [
      "<p>The sailing&#xA;is canceled.</p>",
      "The sailing is canceled.",
      Level.HIGH
    ],
    [
      "<p>The sailing&#xAis canceled.</p>",
      "The sailing is canceled.",
      Level.HIGH
    ],
    [
      "<p>The sailing&#9is canceled.</p>",
      "The sailing is canceled.",
      Level.HIGH
    ],
    [
      "<p>The sailing&#0106is canceled.</p>",
      "The sailingjis canceled.",
      Level.INFO
    ],
    [
      "<p>The sailing&#xACis canceled.</p>",
      "The sailing¬is canceled.",
      Level.HIGH
    ],
    [
      "<p>The sailing&Tab;is canceled.</p>",
      "The sailing is canceled.",
      Level.HIGH
    ],
    [
      "<p>The sailing<br>is canceled.</p>",
      "The sailing\nis canceled.",
      Level.INFO
    ],
    [
      "<p>The sailing</p><p>is canceled.</p>",
      "The sailing\nis canceled.",
      Level.INFO
    ]
  ])(
    "preserves the formatter's classification boundary for %s",
    (bodyHTML, expectedText, level) => {
      const canonical = convert(bodyHTML, { wordwrap: false });
      const bulletin = Bulletin.serializeInput({
        bodyHTML,
        date: 1,
        terminalId: "5",
        title: "Adjusted schedule"
      });
      const [legacy] = getVisibleBulletins([{ ...bulletin, bodyText: "" }]);
      expect(bulletin.bodyText).toBe(canonical);
      expect(canonical.replace(/\n+/g, "\n")).toBe(expectedText);
      expect(legacy.bodyText).toBe(expectedText);
      expect([bulletin.level, legacy.level]).toEqual([level, level]);
    }
  );

  // recover the same visible text and level from legacy HTML-only payloads
  it.each([
    "&nbsp;",
    "&NonBreakingSpace;",
    "&#xA0;",
    "&emsp13;",
    "&ThickSpace;"
  ])("matches serialized impact for a legacy body with %s", (space) => {
    const bulletin = Bulletin.serializeInput({
      bodyHTML: `<p>The 4&colon;10 p.m. sail<strong>ing</strong>${space}is canceled&period;</p>`,
      date: 1,
      terminalId: "5",
      title: "Muk/Clin - Adjusted schedule"
    });
    const [legacy] = getVisibleBulletins([
      { ...bulletin, bodyText: "", level: Level.INFO }
    ]);

    expect(legacy.level).toBe(Level.HIGH);
    expect(legacy.level).toBe(bulletin.level);
    expect(legacy.bodyText.replace(/\s+/g, " ")).toBe(
      "The 4:10 p.m. sailing is canceled."
    );
  });

  // preserve link shape while removing known numeric landing paths
  it.each([
    ["/3/alerts", "/bainbridge/alerts"],
    ["/3/alerts?source=test#details", "/bainbridge/alerts?source=test#details"],
    ["https://ferry.fyi/3/alerts", "https://ferry.fyi/bainbridge/alerts"],
    [
      "https://dev.ferry.fyi/3/alerts",
      "https://dev.ferry.fyi/bainbridge/alerts"
    ],
    ["https://wsdot.wa.gov/3/alerts", "https://wsdot.wa.gov/3/alerts"],
    ["/5/alerts", "/5/alerts"],
    ["/bainbridge/alerts", "/bainbridge/alerts"],
    ["not a URL", "not a URL"]
  ])("normalizes seeded link %s to %s", (url, expected) => {
    expect(
      Bulletin.serializeInput({
        bodyHTML: "<p>Dock work</p>",
        date: 1,
        terminalId: "3",
        title: "Dock work",
        url
      }).url
    ).toBe(expected);
  });
});
