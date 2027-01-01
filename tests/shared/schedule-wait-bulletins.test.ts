/* eslint prettier/prettier: ["error", { "trailingComma": "none" }] */
import { describe, expect, it } from "vitest";

import { type Bulletin, Level } from "../../shared/contracts/bulletins";
import routeTerminalIds from "../../shared/data/route-terminal-ids.json";
import terminals from "../../shared/data/terminals.json";
import wsfCore from "../../shared/data/wsf-core.json";
import {
  extractWaitFromDescription,
  extractWaitFromTitle,
  formatScheduleWait,
  getEligibleScheduleWait,
  getScheduleWaitSourceTime,
  projectScheduleServiceNotice
} from "../../shared/lib/scheduleWaitBulletins";

const mukilteo = { id: "14", name: "Mukilteo", abbreviation: "MUK" };
const clinton = { id: "5", name: "Clinton", abbreviation: "CLI" };
const bainbridge = { id: "3", name: "Bainbridge Island", abbreviation: "BBG" };
const seattle = { id: "7", name: "Seattle", abbreviation: "SEA" };
const townsend = { id: "17", name: "Port Townsend", abbreviation: "PT" };
const coupeville = { id: "11", name: "Coupeville", abbreviation: "CPV" };
const fridayHarbor = { id: "10", name: "Friday Harbor", abbreviation: "FRH" };
const anacortes = { id: "1", name: "Anacortes", abbreviation: "ANA" };

const mukilteoTitle = "Mukilteo Terminal Status - One Hour Wait for Drivers";
const mixedTitle = "Mukilteo terminal elevator out of service";
const independentService = "Use the north ramp for accessible boarding.";
const mixedBody = `${
  independentService
} A 60 Minute Wait is reported at Mukilteo for vehicle traffic.`;

// create a bulletin with the same transport fields as the schedule input
const bulletin = (fields: Partial<Bulletin> = {}): Bulletin => ({
  title: mukilteoTitle,
  bodyText: "",
  bodyHTML: "",
  date: 1798768800,
  level: Level.HIGH,
  routePrefix: "All",
  terminalId: mukilteo.id,
  ...fields
});

// pair canonical app identities with their physical WSF names
const terminalsById = new Map(
  Object.entries(terminals).map(([id, { name, abbreviation }]) => [
    id,
    {
      id,
      name,
      abbreviation,
      wsfName: wsfCore.terminals[id as keyof typeof terminals].name.trim()
    }
  ])
);

// enumerate every supported departure and arrival combination once
const scheduleDirections = [
  ...new Set(
    Object.values(routeTerminalIds).flatMap(({ terminalIds }) =>
      terminalIds.flatMap((departure) =>
        terminalIds
          .filter((arrival) => arrival !== departure)
          .map((arrival) => `${departure}/${arrival}`)
      )
    )
  )
].map((pair) => {
  const [from, to] = pair.split("/");
  return {
    departure: terminalsById.get(from)!,
    arrival: terminalsById.get(to)!
  };
});

describe("schedule wait coverage for canonical WSF directions", () => {
  it("includes every catalog terminal as a departure", () => {
    expect(
      new Set(scheduleDirections.map(({ departure }) => departure.id))
    ).toEqual(new Set(terminalsById.keys()));
  });

  describe.each(scheduleDirections)(
    "$departure.wsfName to $arrival.wsfName",
    ({ departure, arrival }) => {
      it("uses a named title wait in either feed only for the named departure", () => {
        const report = bulletin({
          title: `${departure.wsfName} Terminal Status - One Hour Wait for Drivers`,
          routePrefix: `${arrival.abbreviation}/${departure.abbreviation}`,
          terminalId: arrival.id
        });
        const duplicate = { ...report, terminalId: departure.id };
        expect(getEligibleScheduleWait(report, departure, arrival)).toEqual({
          minutes: 60
        });
        expect(getEligibleScheduleWait(duplicate, departure, arrival)).toEqual({
          minutes: 60
        });
        expect(getEligibleScheduleWait(report, arrival, departure)).toBeNull();
        expect(
          getEligibleScheduleWait(duplicate, arrival, departure)
        ).toBeNull();
      });

      it("uses a named body wait without mistaking the destination for the queue", () => {
        const report = bulletin({
          title: "Terminal status update",
          bodyText:
            `A 45 Minute Wait is reported at ${departure.wsfName} ` +
            `for drivers boarding the ferry to ${arrival.wsfName}.`,
          terminalId: arrival.id
        });
        expect(getEligibleScheduleWait(report, departure, arrival)).toEqual({
          minutes: 45
        });
        expect(getEligibleScheduleWait(report, arrival, departure)).toBeNull();
      });
    }
  );
});

describe("schedule wait extraction and formatting", () => {
  // use the same structured output from either source field
  it.each(["1 Hr", "One Hour", "60 Minutes", "60-MINUTE", "60\u00a0Min"])(
    "normalizes %s to the same one-hour label",
    (duration) => {
      const title = extractWaitFromTitle(
        `Mukilteo Terminal Status - ${duration} Wait for Drivers`
      );
      const description = extractWaitFromDescription(
        `A ${duration} Wait is reported at Mukilteo for vehicle traffic.`
      );
      expect(title).toEqual({ minutes: 60 });
      expect(description).toEqual(title);
      expect(formatScheduleWait(title!)).toBe("One Hour Wait");
    }
  );

  // cover precise values and source qualifiers
  it.each([
    ["0 Min Wait", "0 Minute Wait"],
    ["Five Minute Wait", "5 Minute Wait"],
    ["One 1/2 Hour Wait", "90 Minute Wait"],
    ["Two 1/2 Hr Wait", "150 Minute Wait"],
    ["1.5 Hr Wait", "90 Minute Wait"],
    ["Half-Hour Wait", "30 Minute Wait"],
    ["Half an Hour Wait", "30 Minute Wait"],
    ["½ Hour Wait", "30 Minute Wait"],
    ["Six Hours Wait", "Six Hour Wait"],
    ["7 Hours Wait", "7 Hour Wait"],
    ["About 45 Minute Wait", "About 45 Minute Wait"],
    ["Approximately 1 Hour Wait", "About One Hour Wait"],
    ["Up to 45 Min Wait", "Up to 45 Minute Wait"],
    ["At most 45 Min Wait", "Up to 45 Minute Wait"],
    ["At least 45 Min Wait", "At Least 45 Minute Wait"],
    ["45 Min or more Wait", "At Least 45 Minute Wait"],
    ["45 Min Wait or more", "At Least 45 Minute Wait"],
    ["More than 45 Min Wait", "More Than 45 Minute Wait"],
    ["Over 45 Min Wait", "More Than 45 Minute Wait"],
    ["Less than 45 Min Wait", "Less Than 45 Minute Wait"],
    ["Under 45 Min Wait", "Less Than 45 Minute Wait"],
    ["30–45 Min Wait", "30–45 Minute Wait"],
    ["30 - 45 Min Wait", "30–45 Minute Wait"],
    ["30 to 45 Min Wait", "30–45 Minute Wait"],
    ["30 min to 45 minutes Wait", "30–45 Minute Wait"],
    ["1 to 2 Hr Wait", "One–Two Hour Wait"]
  ])("formats %s with its original meaning", (text, expected) => {
    const wait = extractWaitFromTitle(`Mukilteo Terminal Status - ${text}`);
    expect(wait).not.toBeNull();
    expect(formatScheduleWait(wait!)).toBe(expected);
  });

  it("preserves the structure of lower bounds and ranges", () => {
    expect(
      extractWaitFromDescription("Vehicle wait of 45 minutes or more.")
    ).toEqual({ minutes: 45, qualifier: "at least" });
    expect(
      extractWaitFromDescription("Vehicle wait of 30 to 45 minutes.")
    ).toEqual({ minMinutes: 30, maxMinutes: 45 });
  });

  // reject unsupported reports without extracting an inner number
  it.each([
    "Several Minute Wait",
    "Negative 1 Minute Wait",
    "-1 Minute Wait",
    "1.5 Minute Wait",
    "1.25 Hour Wait",
    "1e3 Minute Wait",
    "3,000 Minute Wait",
    "9007199254740992 Minute Wait",
    "No 45 Minute Wait",
    "Not a 45 Minute Wait",
    "Previously a 45 Minute Wait",
    "There would be a 45 Minute Wait if traffic increases",
    "45 to 30 Minute Wait",
    "30–30 Minute Wait",
    "30–45–60 Minute Wait",
    "30—60 Minute Wait",
    "30 — 60 Minute Wait",
    "30 to 45 to 60 Minute Wait",
    "Several - 45 Minute Wait",
    "Between 30 and 45 Minute Wait",
    "30 Min to 1 Hour Wait",
    "Up to 30–45 Min Wait",
    "Greater than 45 Minute Wait",
    "Up to 45 Minute Wait or more",
    "60 Minute Wait or less",
    "60 Minute Wait max",
    "10:30 Minute Wait",
    "60 Minute Wait + 30 Minutes",
    "Less than zero Minute Wait",
    "30 Minute Wait and 45 Minute Wait",
    "45 Minute Wait and About 45 Minute Wait"
  ])("rejects %s", (text) => {
    expect(
      extractWaitFromTitle(`Mukilteo Terminal Status - ${text}`)
    ).toBeNull();
  });

  it("accepts equivalent repeated durations within a field", () => {
    expect(
      extractWaitFromDescription(
        "Vehicle wait of 60 minutes. Vehicle wait of one hour."
      )
    ).toEqual({ minutes: 60 });
  });

  it("allows a terminal status title to govern a description wait", () => {
    expect(
      extractWaitFromDescription(
        "A 45 Minute Wait is reported.",
        "Mukilteo Terminal Status"
      )
    ).toEqual({ minutes: 45 });
    expect(
      extractWaitFromDescription("A 45 Minute Wait is reported.")
    ).toBeNull();
  });
});

describe("schedule wait report eligibility", () => {
  it("attributes the original title only to Mukilteo in either feed", () => {
    const report = bulletin({ terminalId: clinton.id });
    expect(getEligibleScheduleWait(report, mukilteo, clinton)).toEqual({
      minutes: 60
    });
    expect(getEligibleScheduleWait(report, clinton, mukilteo)).toBeNull();
  });

  it("uses Friday Harbor when the app terminal name is San Juan", () => {
    const sanJuan = terminalsById.get(fridayHarbor.id)!;
    expect(sanJuan.name).toBe("San Juan");
    const report = bulletin({
      title: "Friday Harbor — One Hour Wait for Drivers",
      terminalId: anacortes.id
    });
    expect(getEligibleScheduleWait(report, sanJuan, anacortes)).toEqual({
      minutes: 60
    });
    expect(getEligibleScheduleWait(report, anacortes, sanJuan)).toBeNull();
    expect(projectScheduleServiceNotice(report)).toBeNull();
  });

  it("recognizes a Friday Harbor conflict outside the two route terminals", () => {
    const report = bulletin({
      bodyText: "A One Hour Wait for Drivers is reported at Friday Harbor."
    });
    expect(getEligibleScheduleWait(report, mukilteo, clinton)).toBeNull();
  });

  it.each([
    ["Pt. Defiance", "16", "21"],
    ["Pt Defiance", "16", "21"],
    ["Pt. Townsend", "17", "11"],
    ["Pt Townsend", "17", "11"]
  ])("uses the full shortened name %s in title and body", (name, from, to) => {
    const departure = terminalsById.get(from)!;
    const arrival = terminalsById.get(to)!;
    const headline = bulletin({
      title: `${name} Terminal Status - One Hour Wait for Drivers`,
      terminalId: arrival.id
    });
    expect(getEligibleScheduleWait(headline, departure, arrival)).toEqual({
      minutes: 60
    });
    expect(getEligibleScheduleWait(headline, arrival, departure)).toBeNull();
    expect(projectScheduleServiceNotice(headline)).toBeNull();
    const description = bulletin({
      title: "Vehicle wait",
      bodyText: `A 45 Minute Wait is reported at ${name} for vehicle traffic.`,
      terminalId: arrival.id
    });
    expect(getEligibleScheduleWait(description, departure, arrival)).toEqual({
      minutes: 45
    });
    expect(getEligibleScheduleWait(description, arrival, departure)).toBeNull();
  });

  it("does not use the Port Townsend code as a Point Defiance name", () => {
    const report = bulletin({
      title: "PT Terminal Status - One Hour Wait for Drivers"
    });
    expect(
      getEligibleScheduleWait(
        report,
        terminalsById.get("16")!,
        terminalsById.get("21")!
      )
    ).toBeNull();
    expect(getEligibleScheduleWait(report, townsend, coupeville)).toEqual({
      minutes: 60
    });
  });

  it("prefers a usable title duration and still reads both fields for location", () => {
    expect(
      getEligibleScheduleWait(
        bulletin({
          bodyText:
            "A Two Hour Wait is reported at Mukilteo for vehicle traffic."
        }),
        mukilteo,
        clinton
      )
    ).toEqual({ minutes: 60 });
    expect(
      getEligibleScheduleWait(
        bulletin({
          title: "45 Minute Wait for Drivers",
          bodyText: "This report applies at Mukilteo."
        }),
        mukilteo,
        clinton
      )
    ).toEqual({ minutes: 45 });
    expect(
      getEligibleScheduleWait(
        bulletin({
          title: "Mukilteo Terminal Status - Vehicle Wait of Several Minutes",
          bodyText:
            "A 45 Minute Wait is reported at Mukilteo for vehicle traffic."
        }),
        mukilteo,
        clinton
      )
    ).toEqual({ minutes: 45 });
  });

  it("falls back to a named description wait independently of the feed", () => {
    const report = bulletin({
      title: "Terminal update",
      bodyText:
        "A 60 Minute Wait is reported at Bainbridge for vehicle traffic.",
      terminalId: seattle.id,
      routePrefix: "SEA/BBG"
    });
    expect(getEligibleScheduleWait(report, bainbridge, seattle)).toEqual({
      minutes: 60
    });
    expect(getEligibleScheduleWait(report, seattle, bainbridge)).toBeNull();
  });

  it("normalizes HTML when plain text is absent and prefers nonblank text", () => {
    const report = bulletin({
      title: "Terminal bulletin",
      bodyText: " \n ",
      bodyHTML:
        "<p>A <b>&#54;0&nbsp;Minute</b> Wait is reported at " +
        '<a href="/Clinton">Muki&#x6c;teo</a> for vehicle traffic.</p>' +
        "<script>Vehicle wait of 45 minutes at Clinton Terminal</script>" +
        "<style>Vehicle wait of 45 minutes at Clinton Terminal</style>"
    });
    expect(getEligibleScheduleWait(report, mukilteo, clinton)).toEqual({
      minutes: 60
    });
    expect(
      getEligibleScheduleWait(
        {
          ...report,
          bodyText: "No new updates."
        },
        mukilteo,
        clinton
      )
    ).toBeNull();
  });

  it("distinguishes queue location from the ferry destination", () => {
    const title = "Terminal update";
    const report = bulletin({
      title,
      bodyText: "A 60 Minute Wait for Drivers boarding the ferry to Clinton."
    });
    expect(getEligibleScheduleWait(report, mukilteo, clinton)).toBeNull();
    expect(getEligibleScheduleWait(report, clinton, mukilteo)).toBeNull();
    expect(projectScheduleServiceNotice(report)).toBeNull();
    const named = {
      ...report,
      bodyText:
        "A 60 Minute Wait at Mukilteo for drivers boarding the ferry to Clinton."
    };
    expect(getEligibleScheduleWait(named, mukilteo, clinton)).toEqual({
      minutes: 60
    });
    expect(getEligibleScheduleWait(named, clinton, mukilteo)).toBeNull();
  });

  // use both catalog names and the actual route terminal display names
  it.each([
    ["Bainbridge Island Terminal Status - 60 Minute Wait", bainbridge, seattle],
    ["Port Townsend Terminal Status - 60 Minute Wait", townsend, coupeville],
    ["Friday Harbor Terminal Status - 60 Minute Wait", fridayHarbor, anacortes],
    ["MUK Terminal Status - 60 Minute Wait", mukilteo, clinton],
    ["Mukilteo — 60 Minute Wait for Drivers", mukilteo, clinton],
    ["Keystone Terminal Status - 60 Minute Wait", coupeville, townsend]
  ])("recognizes %s", (title, departure, arrival) => {
    expect(
      getEligibleScheduleWait(bulletin({ title }), departure, arrival)
    ).toEqual({ minutes: 60 });
  });

  // reject names without positive physical-terminal syntax
  it.each([
    ["45 Minute Wait for Drivers", "", mukilteo, clinton],
    ["Mukilteo/Clinton - 45 Minute Wait for Drivers", "", mukilteo, clinton],
    ["Mukilteo - Clinton - 45 Minute Wait for Drivers", "", clinton, mukilteo],
    ["MUK — 45 Minute Wait for Drivers", "", mukilteo, clinton],
    ["MukilteoCity Terminal Status - 45 Minute Wait", "", mukilteo, clinton],
    ["14 Terminal Status - 45 Minute Wait for Drivers", "", mukilteo, clinton],
    ["Whidbey — 45 Minute Wait for Drivers", "", clinton, mukilteo],
    ["Downtown — 45 Minute Wait for Drivers", "", seattle, bainbridge],
    ["45 Minute Wait for Drivers", "Use the Mukilteo ramp.", mukilteo, clinton],
    [
      "45 Minute Wait for Drivers",
      "This report applies at an unnamed terminal.",
      mukilteo,
      clinton
    ],
    [
      mukilteoTitle,
      "A 60 Minute Wait is reported at Clinton for vehicle traffic.",
      mukilteo,
      clinton
    ],
    [
      "Vehicle wait of 45 minutes",
      "This report applies at Mukilteo and Clinton.",
      mukilteo,
      clinton
    ],
    [
      mukilteoTitle,
      "A 60 Minute Wait at Mukilteo or Clinton for drivers.",
      mukilteo,
      clinton
    ],
    [mukilteoTitle, "One Hour Wait for Drivers at Clinton.", mukilteo, clinton],
    [
      "45 Minute Wait for Drivers",
      "There is a wait for drivers because vessel problems were reported at Mukilteo.",
      mukilteo,
      clinton
    ]
  ])(
    "rejects uncertain or conflicting locations in %s",
    (title, bodyText, departure, arrival) => {
      expect(
        getEligibleScheduleWait(
          bulletin({ title, bodyText }),
          departure,
          arrival
        )
      ).toBeNull();
    }
  );

  // unresolved queue scope contradicts a known title location
  it.each([
    "This report applies at an unnamed terminal.",
    "This report applies at Mukilteo and an unnamed terminal.",
    "This report applies at an unnamed terminal and Mukilteo.",
    "This report applies at Mukilteo, or at an unnamed terminal.",
    "This report applies at Mukilteo Annex.",
    "This report applies at Mukilteo-East Terminal.",
    "This report applies at the Mukilteo Ferry Terminal Annex.",
    "This report applies at MukilteoCity Terminal.",
    "This report applies at MUK.",
    "An Unnamed Terminal Status - One Hour Wait for Drivers.",
    "A 45 Minute Wait is reported at an unnamed terminal for vehicle traffic.",
    "A 45 Minute Wait is reported at Mukilteo and an unnamed terminal for vehicle traffic."
  ])("rejects an explicit unresolved queue location in %s", (bodyText) => {
    const report = bulletin({ bodyText });
    expect(getEligibleScheduleWait(report, mukilteo, clinton)).toBeNull();
    expect(getEligibleScheduleWait(report, clinton, mukilteo)).toBeNull();
  });

  it("keeps complete queue names with service or location details after them", () => {
    const report = bulletin({
      bodyText:
        "This report applies at Mukilteo Ferry Terminal, please follow the marked walkway. " +
        "A vehicle wait of several minutes is reported at Mukilteo near the tollbooth. " +
        "An Unnamed Terminal Status: The ramp is closed."
    });
    expect(getEligibleScheduleWait(report, mukilteo, clinton)).toEqual({
      minutes: 60
    });
  });

  it("suppresses a shared alias when two route terminals claim it", () => {
    const report = bulletin({ title: "MUK Terminal Status - 45 Minute Wait" });
    expect(
      getEligibleScheduleWait(report, mukilteo, {
        ...clinton,
        abbreviation: "MUK"
      })
    ).toBeNull();
  });

  // preserve the existing bulletin eligibility filters
  it.each([
    { level: Level.LOW },
    { routePrefix: "SEA/BBG" },
    { bodyText: "The 8:30 sailing is delayed." },
    { bodyText: "The sailing is cancelled due to extreme low tide." },
    { bodyText: "Join the Ferry Riders Opinion Group." },
    { bodyText: "This report has been withdrawn." },
    { bodyText: "The vehicle wait report at Mukilteo has been withdrawn." },
    { bodyText: "The vehicle wait at Mukilteo has cleared." },
    { bodyText: "There is no longer a vehicle wait at Mukilteo." }
  ])("excludes restricted reports with %o", (fields) => {
    expect(
      getEligibleScheduleWait(bulletin(fields), mukilteo, clinton)
    ).toBeNull();
  });

  it("requires a vehicle queue in the same clause or governing heading", () => {
    const reports = [
      bulletin({ title: "Mukilteo — 60 Minute Wait" }),
      bulletin({
        title: mixedTitle,
        bodyText:
          "Expect a 20 Minute Wait for the accessibility shuttle at Mukilteo Terminal."
      }),
      bulletin({
        title: "Mukilteo Terminal Status - 30 Minute Wait for tickets"
      }),
      bulletin({ title: "Allow a 30 Minute Wait at Mukilteo for ticketing" })
    ];
    // unrelated waits never establish vehicle queue measurements
    for (const report of reports) {
      expect(getEligibleScheduleWait(report, mukilteo, clinton)).toBeNull();
    }
  });

  it("uses a description queue wait when the title amount is for a shuttle", () => {
    expect(
      getEligibleScheduleWait(
        bulletin({
          title: "30 Minute Wait for the shuttle at Mukilteo Terminal",
          bodyText:
            "A 45 Minute Wait is reported at Mukilteo for vehicle traffic."
        }),
        mukilteo,
        clinton
      )
    ).toEqual({ minutes: 45 });
  });

  it("uses a terminal status heading without a title amount for attribution", () => {
    expect(
      getEligibleScheduleWait(
        bulletin({
          title: "Mukilteo Terminal Status",
          bodyText: "One Hour Wait for Drivers."
        }),
        mukilteo,
        clinton
      )
    ).toEqual({ minutes: 60 });
  });

  it("keeps the queue report when separate service equipment is unavailable", () => {
    expect(
      getEligibleScheduleWait(
        bulletin({
          bodyText: "The elevator is no longer operating."
        }),
        mukilteo,
        clinton
      )
    ).toEqual({ minutes: 60 });
  });
});

describe("schedule service notice projection", () => {
  // preserve boarding instructions alongside an actual vehicle wait
  it.each([
    "Wait for the attendant’s signal before using the north ramp.",
    "Please wait for vehicles to clear the north ramp before boarding."
  ])(
    "keeps the boarding imperative %s under a queue heading",
    (instruction) => {
      const queue =
        "A One Hour Wait is reported at Mukilteo for vehicle traffic.";
      const report = bulletin({ bodyText: `${instruction} ${queue}` });
      expect(projectScheduleServiceNotice(report)).toEqual({
        title: "WSF service notice",
        bodyText: instruction
      });
      expect(getEligibleScheduleWait(report, mukilteo, clinton)).toEqual({
        minutes: 60
      });
      expect(report.bodyText).toBe(`${instruction} ${queue}`);
    }
  );

  it.each([
    mukilteoTitle,
    "Mukilteo Terminal Status - Vehicle Wait of Several Minutes",
    "60 Minute Wait for Drivers",
    "Mukilteo/Clinton - 60 Minute Wait for Drivers",
    "Mukilteo — 60 Minute Wait for Drivers"
  ])(
    "omits queue-only headings regardless of usable amount or location",
    (title) => {
      expect(projectScheduleServiceNotice(bulletin({ title }))).toBeNull();
    }
  );

  it("omits a queue-only bulletin when the status frame and amounts are split", () => {
    expect(
      projectScheduleServiceNotice(
        bulletin({
          title: "Mukilteo Terminal Status",
          bodyText: "One Hour Wait for Drivers."
        })
      )
    ).toBeNull();
    expect(
      projectScheduleServiceNotice(
        bulletin({
          title: "45 Minute Wait for Drivers",
          bodyText: "This report applies at Mukilteo."
        })
      )
    ).toBeNull();
  });

  it("keeps independent HTML body lines without displaying markup or hrefs", () => {
    expect(
      projectScheduleServiceNotice(
        bulletin({
          title: mixedTitle,
          bodyHTML:
            '<p><a href="/Clinton">Use the north ramp.</a><br>Vehicle wait of&#32;45 minutes.</p>' +
            "<p>Keep right!</p>"
        })
      )
    ).toEqual({
      title: mixedTitle,
      bodyText: "Use the north ramp. Keep right!"
    });
  });

  it("keeps the frozen source heading and independent instructions intact", () => {
    const source = {
      title: mixedTitle,
      bodyText: mixedBody,
      terminalId: clinton.id,
      level: Level.INFO,
      date: 1
    };
    const report = Object.freeze(bulletin(source));
    expect(projectScheduleServiceNotice(report)).toEqual({
      title: mixedTitle,
      bodyText: independentService
    });
    expect(report).toMatchObject(source);
    expect(getEligibleScheduleWait(report, mukilteo, clinton)).toEqual({
      minutes: 60
    });
    expect(getEligibleScheduleWait(report, clinton, mukilteo)).toBeNull();
  });

  it("uses a neutral heading and preserves independent sentences and punctuation", () => {
    expect(
      projectScheduleServiceNotice(
        bulletin({
          bodyText: "Use ramp 1.5. Vehicle wait of 30 minutes. Keep right!"
        })
      )
    ).toEqual({
      title: "WSF service notice",
      bodyText: "Use ramp 1.5. Keep right!"
    });
  });

  // preserve both edges of a bullet when a vehicle wait line is removed
  it.each([
    ["Use the north ramp.", "* Keep right."],
    ["* Keep right.", "Use the north ramp."],
    ["* Keep right. Follow the signs.", "Use the north ramp."]
  ])("preserves the line break between %s and %s", (before, after) => {
    expect(
      projectScheduleServiceNotice(
        bulletin({
          title: mixedTitle,
          bodyText: `${before}\nVehicle wait of 30 minutes.\n${after}`
        })
      )
    ).toEqual({ title: mixedTitle, bodyText: `${before}\n${after}` });
  });

  it("retains a separable part of a mixed heading", () => {
    expect(
      projectScheduleServiceNotice(
        bulletin({
          title: `${mukilteoTitle} — ${mixedTitle}`,
          bodyText: independentService
        })
      )
    ).toEqual({ title: mixedTitle, bodyText: independentService });
  });

  it("keeps an original service heading when independent service text survives", () => {
    expect(
      projectScheduleServiceNotice(
        bulletin({
          title: "Service update",
          bodyText: mixedBody
        })
      )
    ).toEqual({ title: "Service update", bodyText: independentService });
  });

  it("never retains a partial service instruction from an inseparable queue unit", () => {
    expect(
      projectScheduleServiceNotice(
        bulletin({
          title: mixedTitle,
          bodyText:
            "Keep the north ramp clear while vehicle wait is one hour. " +
            "Call ahead for boarding assistance."
        })
      )
    ).toEqual({
      title: mixedTitle,
      bodyText: "Call ahead for boarding assistance."
    });
  });

  it.each([
    "Expect a 20 Minute Wait for the accessibility shuttle at Mukilteo Terminal.",
    "A 20 Minute Wait for ticketing applies at Mukilteo.",
    "Use ramp 1.5.  Shuttle boards at the west entrance."
  ])("preserves existing notice display text for %s", (bodyText) => {
    expect(
      projectScheduleServiceNotice(
        bulletin({
          title: mixedTitle,
          bodyText
        })
      )
    ).toEqual({ title: mixedTitle, bodyText });
  });
});

describe("schedule wait source timestamp", () => {
  it("keeps valid seconds intact, including valid fractional seconds", () => {
    expect(getScheduleWaitSourceTime(1798768800.5)).toBe(1798768800.5);
  });

  it.each([0, -1, Infinity, NaN, Number.MAX_SAFE_INTEGER])(
    "rejects the invalid source time %s",
    (value) => {
      expect(getScheduleWaitSourceTime(value)).toBeNull();
    }
  );
});
