/* eslint prettier/prettier: ["error", { "trailingComma": "none" }] */
import { describe, expect, it } from "vitest";

import { type Bulletin, Level } from "../../shared/contracts/bulletins";

import {
  classifyBulletinLevel,
  getWaitTimeBulletinChunks,
  getVisibleBulletins,
  isDelayBulletin,
  isSuppressedBulletin,
  isTidalCancellationBulletin
} from "../../shared/lib/bulletins";

// cover title and body precedence independently of provider wording
describe("bulletin impact", () => {
  // preserve active impacts and current category precedence
  it.each([
    ["Mukilteo terminal closed to vehicles", "", Level.INFO],
    ["Route suspended; dock closed to vehicles", "", Level.HIGH],
    [
      "Full service restored, but Mukilteo terminal is closed and the parking lot is full",
      "",
      Level.HIGH
    ],
    ["Parking lot at Mukilteo terminal is closed", "", Level.INFO],
    [
      "Full service restored, but Mukilteo terminal is closed to vehicles and foot passengers",
      "",
      Level.HIGH
    ],
    [
      "Full service restored, but Mukilteo terminal is closed to vehicles only",
      "",
      Level.INFO
    ],
    [
      "Mukilteo terminal is closed to vehicles and foot passengers can still board",
      "",
      Level.INFO
    ],
    [
      "Mukilteo terminal is closed to vehicles and all pedestrians",
      "",
      Level.HIGH
    ],
    [
      "Mukilteo terminal is closed to vehicles as well as to all remaining walk-on riders",
      "",
      Level.HIGH
    ],
    [
      "Mukilteo terminal is closed to vehicles and all pedestrians can still board",
      "",
      Level.INFO
    ],
    [
      "Mukilteo terminal is closed to vehicles and pedestrians are not permitted to enter",
      "",
      Level.HIGH
    ],
    [
      "Mukilteo terminal is closed to vehicles and there is no pedestrian access",
      "",
      Level.HIGH
    ],
    [
      "Mukilteo terminal is closed to vehicles and pedestrians are temporarily not allowed to enter",
      "",
      Level.HIGH
    ],
    [
      "Mukilteo terminal is closed to vehicles and pedestrian access is under review",
      "",
      Level.HIGH
    ],
    [
      "Mukilteo terminal is closed to vehicles and pedestrians are permitted to board",
      "",
      Level.INFO
    ],
    [
      "Mukilteo terminal is closed to vehicles and pedestrian access remains available",
      "",
      Level.INFO
    ],
    [
      "Mukilteo terminal is closed to vehicles and there is still access for foot passengers",
      "",
      Level.INFO
    ],
    [
      "Mukilteo terminal is closed to vehicles and pedestrians must show their boarding passes",
      "",
      Level.INFO
    ],
    [
      "Mukilteo terminal is closed to vehicles. Pedestrians should refer to the public meeting notice",
      "",
      Level.INFO
    ],
    [
      "Mukilteo terminal is closed to vehicles, there is no pedestrian access",
      "",
      Level.HIGH
    ],
    [
      "Mukilteo terminal is closed to vehicles, there is still pedestrian access",
      "",
      Level.INFO
    ],
    [
      "Mukilteo terminal is closed to vehicles, but there is no pedestrian access",
      "",
      Level.HIGH
    ],
    [
      "Mukilteo terminal is closed to vehicles, but pedestrians may continue to enter",
      "",
      Level.INFO
    ],
    [
      "Mukilteo terminal is closed to all vehicles and foot passengers may not enter",
      "",
      Level.HIGH
    ],
    [
      "Mukilteo terminal is closed to all vehicles and pedestrians are still permitted to board",
      "",
      Level.INFO
    ],
    [
      "Mukilteo terminal is closed to all vehicles and pedestrians are not required to use another terminal",
      "",
      Level.INFO
    ],
    ["Mukilteo terminal is closed to all vehicle traffic", "", Level.INFO],
    ["Mukilteo terminal is closed to commercial vehicles", "", Level.INFO],
    [
      "Service restored; Mukilteo terminal is closed to all oversized commercial vehicles",
      "",
      Level.INFO
    ],
    [
      "Mukilteo terminal is closed to commercial vehicles and pedestrians cannot board",
      "",
      Level.HIGH
    ],
    [
      "Service restored; Mukilteo terminal is closed to all vehicles",
      "",
      Level.INFO
    ],
    ["Information booth inside the Seattle terminal closed", "", Level.INFO],
    ["Vehicle restrictions on festival weekend", "", Level.INFO],
    [
      "ADA alert: vehicle restrictions at the Orcas Island terminal",
      "",
      Level.INFO
    ],
    ["Public meeting about ferry reservations", "", Level.LOW],
    [
      "Overhead passenger loading unavailable during the festival",
      "",
      Level.INFO
    ],
    ["Terminal restrooms closed during the festival", "", Level.INFO],
    ["Terminal restrooms closed during the public meeting", "", Level.INFO],
    ["Roadway closed during the open house", "", Level.INFO],
    [
      "Terminal restrooms closed during the public meeting on Thursday",
      "",
      Level.INFO
    ],
    [
      "Roadway closed during the open house about new schedules",
      "",
      Level.INFO
    ],
    ["Public meeting on terminal restroom closures", "", Level.LOW],
    ["Public meeting on sailing cancellations", "", Level.LOW],
    ["Open house about terminal closures", "", Level.LOW],
    ["Sailing cancellation survey", "", Level.LOW],
    ["Terminal closure feedback", "", Level.LOW],
    [
      "Open house about terminal closures, route closures and sailing cancellations",
      "",
      Level.LOW
    ],
    [
      "Public meeting on sailing cancellations; the 4:10 p.m. sailing is canceled",
      "",
      Level.HIGH
    ],
    [
      "Public meeting on sailing cancellations and the 4:10 p.m. sailing is canceled",
      "",
      Level.HIGH
    ],
    [
      "The Mukilteo terminal is closed; attend our open house about schedules",
      "",
      Level.HIGH
    ],
    ["Open house about roadway closures", "", Level.LOW],
    ["Attend our open house about roadway closures", "", Level.LOW],
    ["Attend our open house about passenger loading", "", Level.LOW],
    ["Take our survey about terminal restrooms", "", Level.LOW],
    ["Ticketing survey and boarding passes", "", Level.LOW],
    ["Join us for the festival", "", Level.LOW],
    ["Terminal elevator unavailable", "", Level.LOW],
    ["Mukilteo terminal closed; ADA riders should use Edmonds", "", Level.HIGH],
    ["ADA alert: Clinton terminal is closed", "", Level.HIGH],
    [
      "Service restored, but tonight’s last sailing is canceled",
      "",
      Level.HIGH
    ],
    [
      "Full service restored",
      "The 2:30 p.m. sailing was cancelled during the outage.",
      Level.LOW
    ],
    [
      "Full service restored; yesterday’s 4:10 p.m. sailing was canceled",
      "",
      Level.LOW
    ],
    [
      "Full service restored; today’s 4:10 p.m. sailing was canceled",
      "",
      Level.HIGH
    ],
    [
      "One-boat service resumes today",
      "This cancels the following sailings: 2:30 p.m. from Mukilteo.",
      Level.INFO
    ],
    ["No extended wait at Clinton; 2-hour wait at Mukilteo", "", Level.HIGH],
    ["Community meeting canceled", "", Level.LOW],
    ["Vessel is not back in service", "", Level.HIGH],
    ["Route will not return to service tonight", "", Level.HIGH],
    ["Vessel cannot resume service tonight", "", Level.HIGH],
    ["Vessel is not returning to service tonight", "", Level.HIGH],
    ["Service has not been restored", "", Level.HIGH],
    ["Vehicle queue has not cleared", "", Level.HIGH],
    [
      "Clinton vehicle queue has cleared, but Kingston has a 2-hour wait",
      "",
      Level.HIGH
    ],
    ["Service returns to normal", "", Level.LOW],
    [
      "Service restored, overhead passenger loading unavailable",
      "",
      Level.INFO
    ],
    ["Regular passenger loading resumes", "", Level.LOW],
    ["Adjusted schedule", "The 4:10 p.m. sailing is canceled.", Level.HIGH],
    ["Modified schedule", "The Mukilteo terminal is closed today.", Level.HIGH],
    ["Modified schedule", "The 4:10 p.m. sailing is canceled.", Level.HIGH],
    ["Modified sailing schedule today", "", Level.INFO],
    [
      "Modified sailing schedule today",
      "The 4:10 p.m. sailing was canceled today.",
      Level.HIGH
    ],
    ["An additional sailing added tonight", "", Level.INFO],
    ["Vessel #3 out of service", "", Level.HIGH],
    [
      "Vessel #3 out of service",
      "The route will operate on the 2-boat sailing schedule.",
      Level.INFO
    ],
    [
      "Vessel #2 out of service",
      "Other vessels will operate. Yesterday we canceled the 4:10 p.m. departure.",
      Level.INFO
    ],
    [
      "Vessel #2 out of service",
      "Other vessels will operate. The 4:10 p.m. departure was canceled today.",
      Level.HIGH
    ],
    [
      "Vessel #2 out of service",
      "Other vessels will operate. Yesterday the 4:10 p.m. departure was canceled.",
      Level.INFO
    ],
    [
      "Vessel #3 out of service",
      "The remaining vessels cannot continue to operate this morning.",
      Level.HIGH
    ],
    [
      "Vessel #3 out of service",
      "The remaining vessels are unable to continue to sail.",
      Level.HIGH
    ],
    [
      "Vessel #3 out of service",
      "The remaining vessels will continue to operate this morning.",
      Level.INFO
    ],
    [
      "Vessel #2 out of service",
      "Other vessels will operate. The 4:10 p.m. sailing is canceled.",
      Level.HIGH
    ],
    [
      "Schedule adjustments",
      "The 4:10 p.m. departure has been cancelled.",
      Level.HIGH
    ],
    [
      "Adjusted schedule",
      "The 4:10 p.m. sailing was canceled during the outage.",
      Level.INFO
    ],
    [
      "Vessel returns to service with reduced passenger capacity",
      "",
      Level.INFO
    ],
    [
      "Boarding passes required after the 8 a.m. sailing is canceled",
      "",
      Level.HIGH
    ],
    ["20 Minute Wait for the accessibility shuttle", "", Level.INFO],
    ["20 Minute Wait to board the shuttle", "", Level.INFO],
    ["No longer a 20 Minute Wait", "", Level.LOW],
    [
      "No longer a 20 Minute Wait for vehicles and a 30 Minute Wait to board the shuttle",
      "",
      Level.INFO
    ],
    [
      "Full service restored, but the restrooms are unavailable",
      "",
      Level.INFO
    ],
    [
      "Vessel #2 out of service",
      "Other vessels will operate. The 4:10 p.m. and 6:15 p.m. sailings were canceled today.",
      Level.HIGH
    ],
    [
      "Vessel #2 out of service",
      "Other vessels will operate. The 4:10 p.m. and 6:15 p.m. sailings are canceled today.",
      Level.HIGH
    ],
    [
      "Vessel #2 out of service",
      "Other vessels will operate. Yesterday’s 4:10 p.m. and 6:15 p.m. sailings were canceled.",
      Level.INFO
    ],
    [
      "Vessel #2 out of service",
      "The ticket office will continue to operate.",
      Level.HIGH
    ],
    [
      "Vessel #2 out of service",
      "The route ticket office will continue to operate.",
      Level.HIGH
    ],
    [
      "Vessel #2 out of service",
      "The route cannot operate its usual two-boat schedule.",
      Level.HIGH
    ],
    [
      "Vessel #2 out of service",
      "The remaining vessels will operate if staffing permits.",
      Level.HIGH
    ],
    [
      "Vessel #2 out of service",
      "The remaining vessels will operate on the two-boat schedule only if staffing permits.",
      Level.HIGH
    ],
    [
      "Vessel #2 out of service",
      "The remaining vessels will operate on the two-boat schedule, if staffing permits.",
      Level.HIGH
    ],
    [
      "Vessel #2 out of service",
      "The remaining vessels will operate on the two-boat schedule. If staffing permits, a third vessel will be added.",
      Level.INFO
    ],
    [
      "Vessel #2 out of service",
      "Other vessels will operate. The 4:10 p.m. and 6:15 p.m. sailings remain canceled today.",
      Level.HIGH
    ],
    [
      "Vessel #2 out of service",
      "Other vessels will operate. We are canceling all remaining departures.",
      Level.HIGH
    ],
    [
      "Vessel #2 out of service",
      "Other vessels will operate. The afternoon sailings stay canceled.",
      Level.HIGH
    ],
    [
      "Two-boat schedule",
      "Other vessels will operate. We are canceling all remaining departures.",
      Level.INFO
    ],
    [
      "Vessel #2 out of service",
      "Other vessels will operate. If staffing worsens, the remaining sailings will be canceled.",
      Level.INFO
    ],
    [
      "Vessel #2 out of service",
      "Other vessels will operate. We are not canceling any departures.",
      Level.INFO
    ],
    [
      "Vessel #2 out of service",
      "Other vessels will operate. All #2 Salish sailings are canceled.",
      Level.INFO
    ],
    [
      "Vessel #2 out of service",
      "Other vessels will operate. Yesterday’s 4:10 p.m. sailing remained canceled.",
      Level.INFO
    ],
    [
      "Vessel #2 out of service",
      "The route will be on the two-boat schedule.",
      Level.INFO
    ],
    ["Unidentified update", "", Level.HIGH]
  ])("classifies %s", (title, bodyText, level) => {
    expect(classifyBulletinLevel({ title, bodyText })).toBe(level);
  });

  // let the first complete restriction establish the purpose of the notice
  it.each([
    [
      "Terminal restrooms closed while the public meeting on Thursday takes place",
      "Public meeting on Thursday about closed terminal restrooms"
    ],
    [
      "Roadway closed for the open house about new schedules",
      "Open house about the roadway that is closed"
    ],
    [
      "Terminal restrooms closed during the public meeting about renovations",
      "Public meeting about renovations during the terminal restroom closure"
    ],
    [
      "Roadway closed; attend our open house about detours",
      "Attend our open house about the roadway closure"
    ],
    [
      "Vehicle restrictions; take our survey about detours",
      "Take our survey about vehicle restrictions"
    ],
    [
      "Overhead passenger loading unavailable; share your feedback",
      "Share your feedback about overhead passenger loading that is unavailable"
    ]
  ])("classifies %s by the leading restriction", (restriction, outreach) => {
    expect(classifyBulletinLevel({ title: restriction })).toBe(Level.INFO);
    expect(classifyBulletinLevel({ title: outreach })).toBe(Level.LOW);
  });

  // a travel subject alone does not make a participation request actionable
  it.each([
    "Terminal restrooms: take our survey about potential closures",
    "Roadway update: attend our open house about road closures",
    "Passenger loading: share your feedback about potential restrictions"
  ])("keeps an outreach title with only travel topics hidden: %s", (title) => {
    expect(classifyBulletinLevel({ title })).toBe(Level.LOW);
  });

  // keep a retrospective cancellation with its own departure statement
  it.each([" and ", " and now ", "; ", " but "])(
    "retains the current cancellation on either side of %s",
    (separator) => {
      const prior =
        "Yesterday’s 4:10 p.m. and 6:15 p.m. sailings were canceled";
      const current = "today’s 5:30 p.m. sailing is canceled";
      expect(
        classifyBulletinLevel({
          title: `Full service restored; ${prior}${separator}${current}`
        })
      ).toBe(Level.HIGH);
      expect(
        classifyBulletinLevel({
          title: `Full service restored; ${current}${separator}${prior}`
        })
      ).toBe(Level.HIGH);
      expect(
        classifyBulletinLevel({
          title: `Full service restored; ${prior}${separator}last night’s 8:30 p.m. and 9:15 p.m. sailings were canceled`
        })
      ).toBe(Level.LOW);
    }
  );

  // keep dated sailing subjects distinct when they share a cancellation
  it.each(["today’s", "tonight’s", "tomorrow’s", "this morning’s"])(
    "retains %s canceled trip on either side of yesterday’s trip",
    (date) => {
      const current = `${date} 5:30 p.m.`;
      const prior = "yesterday’s 4:10 p.m.";
      expect(
        classifyBulletinLevel({
          title: `Full service restored; ${prior} and ${current} sailings were canceled`
        })
      ).toBe(Level.HIGH);
      expect(
        classifyBulletinLevel({
          title: `Full service restored; ${current} and ${prior} sailings were canceled`
        })
      ).toBe(Level.HIGH);
    }
  );

  // repeated trip nouns keep their own dates under a shared cancellation
  it.each([
    [
      "Today’s 5:30 p.m. departure and yesterday’s 4:10 p.m. departure",
      Level.HIGH
    ],
    [
      "Yesterday’s 4:10 p.m. departure and tonight’s 5:30 p.m. departure",
      Level.HIGH
    ],
    ["Tomorrow’s departure and yesterday’s 4:10 p.m. departure", Level.HIGH],
    ["Today’s departures and yesterday’s departure", Level.HIGH],
    [
      "Yesterday’s 4:10 p.m. departure and this evening’s departure",
      Level.HIGH
    ],
    [
      "Yesterday’s 4:10 p.m. departure and last night’s 5:30 p.m. departure",
      Level.LOW
    ],
    [
      "Today’s service update: yesterday’s 4:10 p.m. departure and last night’s 5:30 p.m. departure",
      Level.LOW
    ]
  ])("binds the dates of canceled trips in %s", (trips, expected) => {
    const statement = `${trips} were canceled`;
    expect(
      classifyBulletinLevel({ title: `Full service restored. ${statement}` })
    ).toBe(expected);
    expect(
      classifyBulletinLevel({
        title: "Vessel #2 out of service",
        bodyText: `Other vessels will operate. ${statement}.`
      })
    ).toBe(expected === Level.HIGH ? Level.HIGH : Level.INFO);
  });

  // keep historical trips hidden even when the bulletin was issued today
  it.each([
    "yesterday’s 4:10 p.m. and 6:15 p.m. sailings were canceled",
    "today’s service update: yesterday’s 4:10 p.m. sailing was canceled",
    "yesterday’s 4:10 p.m. and last night’s 6:15 p.m. sailings were canceled"
  ])("keeps a historical shared cancellation hidden: %s", (history) => {
    expect(
      classifyBulletinLevel({ title: `Full service restored; ${history}` })
    ).toBe(Level.LOW);
    expect(
      classifyBulletinLevel({
        title: "Vessel #2 out of service",
        bodyText: `Other vessels will operate. ${history}.`
      })
    ).toBe(Level.INFO);
  });

  // each measured wait keeps its own subject and current status
  it.each([" and ", " and now ", "; ", " but "])(
    "selects only the current vehicle measurement on either side of %s",
    (separator) => {
      const current = "60 Minute Wait for drivers";
      // verify both orders for each kind of excluded measurement
      for (const other of [
        "No longer a 20 Minute Wait",
        "20 Minute Wait to board the shuttle"
      ]) {
        for (const title of [
          `${other}${separator}${current}`,
          `${current}${separator}${other}`
        ]) {
          expect(classifyBulletinLevel({ title })).toBe(Level.HIGH);
          const [vehicle, ...others] = getWaitTimeBulletinChunks({ title });
          expect(vehicle).toContain(current);
          expect(vehicle).not.toContain("20 Minute Wait");
          expect(others).toEqual([]);
        }
      }
    }
  );

  // distinguish an elliptical queue measurement from a duration about something else
  it.each([
    [
      "20 Minute Wait to board the shuttle and 60 minutes for vehicles",
      "60 minutes for vehicles",
      Level.HIGH
    ],
    [
      "60 minutes for vehicles and 20 Minute Wait to board the shuttle",
      "60 minutes for vehicles",
      Level.HIGH
    ],
    [
      "No longer a 20 Minute Wait for vehicles and now 60 minutes",
      "now 60 minutes",
      Level.HIGH
    ],
    [
      "Now 60 minutes and no longer a 20 Minute Wait for vehicles",
      "Now 60 minutes",
      Level.HIGH
    ],
    [
      "20 Minute Wait to board the shuttle and now 60 minutes",
      undefined,
      Level.INFO
    ],
    [
      "20 Minute Wait to board the shuttle and 60 minutes before the next sailing",
      undefined,
      Level.INFO
    ],
    [
      "20 Minute Wait to board the shuttle and check in 60 minutes before departure",
      undefined,
      Level.INFO
    ],
    [
      "No longer a 20 Minute Wait for vehicles and 60 minutes to board the shuttle",
      undefined,
      Level.INFO
    ],
    [
      "No longer a 20 Minute Wait for vehicles and 60 minutes until boarding begins",
      undefined,
      Level.LOW
    ],
    ["Allow 60 minutes for vehicles", undefined, Level.HIGH]
  ])("uses the eligible measured span in %s", (title, span, level) => {
    expect(classifyBulletinLevel({ title })).toBe(level);
    expect(getWaitTimeBulletinChunks({ title })).toEqual(span ? [span] : []);
  });

  // share the same eligible wait clauses with notification and footer formatting
  it.each([
    [
      "No longer a 20 Minute Wait; 60 Minute Wait for vehicles",
      ["60 Minute Wait for vehicles"]
    ],
    [
      "20 Minute Wait to board the shuttle; 60 Minute Wait for drivers",
      ["60 Minute Wait for drivers"]
    ],
    ["20 Minute Wait for ticketing", []],
    ["Seattle: 90 Minute Wait", ["Seattle: 90 Minute Wait"]]
  ])("selects current vehicle wait text for %s", (title, expected) => {
    expect(getWaitTimeBulletinChunks({ title })).toEqual(expected);
  });

  // apply the current policy to older payload levels before display
  it("reclassifies legacy high impact bulletins", () => {
    // give each notice its old stored level
    const saved: Bulletin[] = [
      "Regular service restored",
      "Terminal parking changes",
      "ADA Alert: Overhead passenger loading unavailable",
      "ADA Alert: Terminal Elevator out of service"
    ].map((title) => ({
      bodyHTML: "",
      bodyText: "",
      date: 1,
      level: Level.HIGH,
      routePrefix: "All",
      terminalId: "5",
      title
    }));

    // retain a legacy hidden notice after its source prefix was stripped
    saved.push({
      ...saved[0],
      title: "Tell us what you think",
      level: Level.LOW
    });

    expect(
      getVisibleBulletins(saved).map(({ title, level }) => [title, level])
    ).toEqual([
      ["Terminal parking changes", Level.INFO],
      ["ADA Alert: Overhead passenger loading unavailable", Level.INFO]
    ]);
  });
});

describe("bulletin helpers", () => {
  // suppress opinion-group promotions regardless of their source field
  it.each([
    { title: "All Routes - Join the Ferry Riders Opinion Group" },
    { title: "Join FROG", bodyText: "Join the ferry riders opinion group." },
    {
      title: "Tell us what you think",
      bodyHTML: "<p>Join the Ferry <strong>Riders</strong> Opinion Group.</p>"
    },
    { title: "Ferry Riders\nOpinion\u00a0Group recruitment" }
  ])("suppresses Ferry Riders Opinion Group alerts: $title", (bulletin) => {
    expect(isSuppressedBulletin(bulletin)).toBe(true);
  });

  // keep unrelated rider and group travel advisories
  it.each([
    "Ferry riders - Terminal loading changes",
    "Group travel advisory",
    "Share your opinion about terminal accessibility"
  ])("keeps unrelated advisories visible: %s", (title) => {
    expect(isSuppressedBulletin({ title })).toBe(false);
  });

  it("identifies WSF sailing delay alerts", () => {
    expect(
      isDelayBulletin({
        bodyHTML: "<p>The 9:40 p.m. sailing is delayed 20 minutes.</p>",
        title: "Kingston/Edmonds - Update"
      })
    ).toBe(true);
  });

  it("identifies WSF vessel running-late alerts", () => {
    expect(
      isDelayBulletin({
        bodyHTML: "",
        title: "Mukilteo/Clinton - Tokitae is running 17 minutes late"
      })
    ).toBe(true);
  });

  it("keeps non-sailing delayed-service alerts visible", () => {
    expect(
      isDelayBulletin({
        bodyHTML:
          "<p>The 9:40 p.m. sailing may also affect later sailings.</p>",
        title: "Kingston terminal construction delayed Tues-Thurs"
      })
    ).toBe(false);
  });

  it("keeps non-delay service alerts visible", () => {
    expect(
      isDelayBulletin({
        bodyHTML: "<p>Use caution near construction equipment.</p>",
        title: "Terminal construction update"
      })
    ).toBe(false);
  });

  it("identifies WSF tidal cancellation alerts", () => {
    expect(
      isTidalCancellationBulletin({
        bodyHTML:
          "<p>The 8:30 a.m. sailing is cancelled due to tidal conditions.</p>",
        title: "Port Townsend/Coupeville - Tidal cancellation"
      })
    ).toBe(true);
  });

  it("suppresses app-managed tidal cancellation alerts", () => {
    expect(
      isSuppressedBulletin({
        bodyHTML:
          "<p>Low tide cancellations are expected on this route today.</p>",
        title: "Coupeville - Service Alert"
      })
    ).toBe(true);
  });

  it("keeps low-tide non-cancellation alerts visible", () => {
    expect(
      isSuppressedBulletin({
        bodyHTML:
          "<p>Trucks with low clearance may be restricted during extreme low tides.</p>",
        title: "Terminal travel advisory"
      })
    ).toBe(false);
  });
});
