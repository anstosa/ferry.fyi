// @vitest-environment jsdom
import React from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { HelmetProvider } from "react-helmet-async";
import { MemoryRouter } from "react-router-dom";
import { afterEach, describe, expect, it } from "vitest";

import {
  getPublicSsrSource,
  getPublicSsrSourceOutcome,
  PublicSsrSeedProvider,
  readPublicSsrSeed,
} from "../../client/lib/ssrSeed";
import {
  PublicAlertGuidance,
  PublicBulletins,
  PublicCameras,
  PublicFares,
  PublicHome,
  PublicLeaderboards,
  PublicRouteMap,
  PublicSchedule,
  PublicTerminalDetails,
} from "../../client/views/PublicSsrPages";
import { PUBLIC_SSR_SNAPSHOT_VERSION } from "../../shared/contracts/ssr";
import { PUBLIC_SSR_SNAPSHOT_SCRIPT_ID } from "../../shared/contracts/ssrDocument";

const source = (value: unknown) => ({
  observedAt: "2026-07-28T12:00:00.000Z",
  outcome: "value",
  sourceUpdatedAt: "2026-07-28T12:00:00.000Z",
  value,
});

const snapshot = {
  canonicalHost: "ferry.fyi",
  canonicalPath: "/about",
  hostProfile: "ferry.fyi",
  indexability: "indexable",
  metadata: {
    canonicalPath: "/about",
    description: "About",
    robots: "index,follow",
    title: "About - Ferry FYI",
  },
  normalizedUrl: { path: "/about", query: {} },
  renderedAt: "2026-07-28T12:00:00.000Z",
  routeId: "about",
  routeParams: {},
  sources: {
    editorial: source({
      contentRevision: "test",
      release: { publishedAt: null, version: "test" },
    }),
  },
  version: PUBLIC_SSR_SNAPSHOT_VERSION,
} as import("../../shared/contracts/ssr").PublicSsrSnapshot;

// render one snapshot-backed public component
const renderSeeded = (element: React.ReactElement, seed = snapshot): string =>
  renderToStaticMarkup(
    React.createElement(
      MemoryRouter,
      null,
      React.createElement(
        HelmetProvider,
        null,
        React.createElement(PublicSsrSeedProvider, { snapshot: seed }, element)
      )
    )
  );

describe("public SSR seeds", () => {
  afterEach(() => {
    document.body.innerHTML = "";
  });

  // unknown route sources retain the same page typography as known overviews
  it.each([
    ["schedule", PublicSchedule],
    ["cameras", PublicCameras],
    ["terminal", PublicTerminalDetails],
    ["fares", PublicFares],
    ["alerts", PublicBulletins],
  ])("normalizes the public %s fallback title", (_name, Page) => {
    const page = document.createElement("div");
    page.innerHTML = renderSeeded(React.createElement(Page));
    const heading = page.querySelector("h1");

    expect(heading?.className).toBe(
      "text-xl font-bold leading-tight sm:text-2xl text-black dark:text-white"
    );
    expect(heading?.closest('[role="status"]')).toBeNull();
  });

  // show a mate-only notice in initial html and collapse copies from both feeds
  it.each([false, true])(
    "merges route alert feeds when departure duplicates are %s",
    (duplicate) => {
      const notice = {
        bodyHTML: "",
        bodyText: "Use another route.",
        date: 1_785_240_000,
        level: "high",
        routePrefix: "All",
        terminalId: "14",
        title: "Mukilteo terminal closed"
      };
      const departure = duplicate
        ? [{ ...notice, terminalId: "5", date: notice.date - 60 }]
        : [];
      const publicSnapshot = {
        ...snapshot,
        sources: {
          bulletins: {
            ...source(departure),
            outcome: duplicate ? "value" : "empty"
          },
          route: source({
            terminal: {
              id: "5",
              name: "Clinton",
              bulletins: departure,
              mates: [{ id: "14" }]
            },
            mate: {
              id: "14",
              name: "Mukilteo",
              bulletins: [notice],
              mates: [{ id: "5" }]
            }
          })
        }
      } as typeof snapshot;
      const page = document.createElement("div");
      page.innerHTML = renderSeeded(
        React.createElement(PublicBulletins),
        publicSnapshot
      );
      const list = page.querySelector('ul[aria-label="Route alerts"]');
      expect(list?.querySelectorAll("li")).toHaveLength(1);
      expect(list?.textContent).toContain(notice.title);
      expect(list?.textContent).toContain("High impact");
      expect(list?.querySelector("time")?.getAttribute("datetime")).toBe(
        "2026-07-28T12:00:00.000Z"
      );
      expect(page.textContent).not.toContain("No active alerts are listed");
      expect(
        page.querySelector('[data-public-ssr-source="bulletins"]')?.textContent
      ).toContain("Departure terminal alerts");
    }
  );

  // recover one body and severity before and after browser hydration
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
    "renders an html-only cancellation with %s and inline tags as high impact",
    (space) => {
      const publicSnapshot = {
        ...snapshot,
        sources: {
          bulletins: source([
            {
              bodyHTML: `<p>The 4:10 p.m. sai<strong>ling</strong>${space}is canceled.</p>`,
              bodyText: "",
              date: 1_785_240_000,
              level: "info",
              routePrefix: "All",
              terminalId: "5",
              title: "Adjusted schedule"
            }
          ])
        }
      } as typeof snapshot;
      const page = document.createElement("div");
      page.innerHTML = renderSeeded(
        React.createElement(PublicBulletins),
        publicSnapshot
      );
      const list = page.querySelector('ul[aria-label="Route alerts"]');
      expect(list?.textContent).toContain("High impact");
      expect(list?.textContent?.replace(/\s+/g, " ")).toContain(
        "The 4:10 p.m. sailing is canceled."
      );
    }
  );

  // old snapshots must not reintroduce opinion-group promotions
  it.each([
    ["alerts", PublicBulletins],
    ["schedule", PublicSchedule],
    ["terminal", PublicTerminalDetails],
  ])("filters opinion-group alerts from public %s snapshots", (_name, Page) => {
    const promotion = {
      bodyHTML: "<p>Join the Ferry Riders Opinion Group.</p>",
      bodyText: "Join the Ferry Riders Opinion Group.",
      date: 1_785_240_000,
      level: "high",
      routePrefix: "All",
      terminalId: "5",
      title: "Have your say",
    };
    const serviceAlert = {
      ...promotion,
      bodyHTML: "<p>Use the alternate loading area.</p>",
      bodyText: "Use the alternate loading area.",
      title: "Terminal construction",
    };
    const publicSnapshot = {
      ...snapshot,
      sources: {
        bulletins: source([promotion, serviceAlert]),
        notices: source({
          announcements: [
            {
              id: "fixture",
              title: "App service notice",
              body: "Check the updated route guidance.",
            },
          ],
          maintenance: { enabled: false, message: "" },
        }),
        route: source({
          mate: {
            abbreviation: "MUK",
            bulletins: [],
            id: "14",
            name: "Mukilteo",
            mates: [{ id: "5" }],
          },
          terminal: {
            abbreviation: "CLI",
            bulletins: [promotion, serviceAlert],
            id: "5",
            info: {},
            location: { latitude: 47.9, longitude: -122.4 },
            mates: [{ id: "14" }],
            name: "Clinton",
            routes: {},
            waitTimes: [],
          },
        }),
      },
    } as import("../../shared/contracts/ssr").PublicSsrSnapshot;
    const markup = renderToStaticMarkup(
      React.createElement(
        MemoryRouter,
        null,
        React.createElement(
          PublicSsrSeedProvider,
          { snapshot: publicSnapshot },
          React.createElement(Page)
        )
      )
    );

    expect(markup).toContain("Terminal construction");
    expect(markup).not.toContain("Ferry Riders Opinion Group");
    expect(markup).not.toContain("Have your say");
    // keep app notices and provider bulletins in the same initial alert list
    if (Page === PublicBulletins) {
      const page = document.createElement("div");
      page.innerHTML = markup;
      const list = page.querySelector('ul[aria-label="Route alerts"]');
      expect(list?.textContent).toContain("Ferry FYI");
      expect(list?.textContent).toContain("App service notice");
      expect(list?.textContent).toContain("WSF");
      expect(list?.textContent).toContain("Terminal construction");
      expect(page.querySelector('[aria-label="Service notices"]')).toBeNull();
      expect(
        [...page.querySelectorAll("h2")].map((heading) => heading.textContent)
      ).not.toContain("Weather advisories");
    }
    // reserve neutral weather availability only for alerts
    expect(markup.includes("Checking NWS weather advisories")).toBe(
      Page === PublicBulletins
    );
  });

  // keep the source alert and display its service text on schedules
  it.each([
    {
      title: "Mukilteo overhead passenger loading unavailable",
      heading: "Mukilteo overhead passenger loading unavailable",
      instruction: "Use the north ramp for accessible boarding.",
      impact: "info",
    },
    {
      title: "Mukilteo Terminal Status - One Hour Wait for Drivers",
      heading: "WSF service notice",
      instruction:
        "Wait for the attendant’s signal before using the north ramp. " +
        "Please wait for vehicles to clear the north ramp before boarding.",
      impact: "high",
    },
  ])(
    "preserves independent service text and its source time under $title",
    ({ title, heading, instruction, impact }) => {
      const sourceTime = "2026-07-28T12:00:00.000Z";
      const queueSentence =
        "A 60 Minute Wait is reported at Mukilteo for vehicle traffic.";
      const mixed = {
        bodyHTML: "",
        bodyText: `${instruction} ${queueSentence}`,
        date: Date.parse(sourceTime) / 1000,
        level: "high",
        routePrefix: "All",
        terminalId: "14",
        title,
      };
      const queueOnly = {
        ...mixed,
        bodyText: "",
        title: "Vehicle wait of several minutes",
      };
      const publicSnapshot = {
        ...snapshot,
        sources: {
          bulletins: source([mixed, queueOnly]),
          notices: source({
            announcements: [],
            maintenance: { enabled: true, message: "Scheduled maintenance" },
          }),
        },
      } as typeof snapshot;

      const page = document.createElement("div");
      page.innerHTML = renderSeeded(
        React.createElement(PublicSchedule),
        publicSnapshot
      );
      const notices = page.querySelector('[aria-label="Service notices"]');
      const service = notices?.querySelector("section");
      expect(notices?.textContent).toContain("Scheduled maintenance");
      expect(notices?.querySelectorAll("section")).toHaveLength(1);
      expect(service?.querySelector("h2")?.textContent).toBe(heading);
      expect(service?.querySelector("p")?.textContent).toBe(instruction);
      expect(service?.textContent).toContain(impact);
      expect(service?.querySelector("time")?.getAttribute("datetime")).toBe(
        sourceTime
      );
      expect(notices?.textContent).not.toContain(queueOnly.title);
      expect(notices?.textContent).not.toContain(queueSentence);

      page.innerHTML = renderSeeded(
        React.createElement(PublicBulletins),
        publicSnapshot
      );
      const list = page.querySelector('ul[aria-label="Route alerts"]');
      expect(list?.textContent).toContain(mixed.title);
      expect(list?.textContent).toContain(mixed.bodyText);
      expect(list?.textContent).toContain(queueOnly.title);
    }
  );

  // retain bullet boundaries on either side of a hidden schedule queue report
  it.each(["before", "after"])(
    "keeps an alert bullet %s a filtered queue line on the public schedule",
    (position) => {
      const title = "Terminal construction";
      const prose = "Use the north ramp.";
      const queue = "Vehicle wait of 30 minutes.";
      const bullet = "* Keep right.";
      const lines =
        position === "before" ? [bullet, queue, prose] : [prose, queue, bullet];
      const publicSnapshot = {
        ...snapshot,
        sources: {
          bulletins: source([
            {
              title,
              bodyHTML: "",
              bodyText: lines.join("\n"),
              date: 1_785_240_000,
              level: "high",
              routePrefix: "All",
              terminalId: "5"
            }
          ])
        }
      } as typeof snapshot;
      const page = document.createElement("div");
      page.innerHTML = renderSeeded(
        React.createElement(PublicSchedule),
        publicSnapshot
      );
      const notice = page.querySelector('[aria-label="Service notices"] section');
      expect(notice?.querySelector("h2")?.textContent).toBe(title);
      expect(notice?.textContent).not.toContain(queue);
      expect(notice?.querySelector("ul > li")?.textContent).toBe("Keep right.");
      expect(notice?.querySelector("p")?.textContent?.trim()).toBe(prose);

      page.innerHTML = renderSeeded(
        React.createElement(PublicBulletins),
        publicSnapshot
      );
      const full = page.querySelector('ul[aria-label="Route alerts"] section');
      expect(full?.querySelector("h2")?.textContent).toBe(title);
      expect(full?.textContent).toContain(queue);
      expect(full?.textContent).toContain(prose);
      expect(full?.querySelector("ul > li")?.textContent).toBe("Keep right.");
    }
  );

  // apply the category policy before cached high impact rows reach initial html
  it("hides resolved and accessibility alerts while rendering passenger loading as advisory", () => {
    const titles = [
      "Full service restored",
      "ADA Alert - Elevator out of service",
      "Join our community meeting",
      "Public meeting on sailing cancellations",
      "Open house about terminal closures",
      "ADA Alert - Overhead passenger loading unavailable",
      "Winter vehicle reservations now open",
      "The 7:05am sailing is canceled"
    ];
    const publicSnapshot = {
      ...snapshot,
      sources: {
        bulletins: source(titles.map(
          // simulate saved api severity from before the policy change
          (title) => ({
            bodyHTML: "",
            bodyText: "Current WSF notice.",
            date: 1_785_240_000,
            level: "high",
            routePrefix: "All",
            terminalId: "5",
            title
          })
        ))
      }
    } as typeof snapshot;
    const page = document.createElement("div");
    page.innerHTML = renderSeeded(
      React.createElement(PublicBulletins),
      publicSnapshot
    );
    const list = page.querySelector('ul[aria-label="Route alerts"]');
    expect(list?.querySelectorAll("li")).toHaveLength(3);
    expect(list?.textContent).not.toContain("Full service restored");
    expect(list?.textContent).not.toContain("Elevator out of service");
    expect(list?.textContent).not.toContain("community meeting");
    expect(list?.textContent).not.toContain("Public meeting on sailing cancellations");
    expect(list?.textContent).not.toContain("Open house about terminal closures");
    const rows = [...(list?.querySelectorAll("li") ?? [])];
    expect(rows[0].textContent).toContain("Advisory");
    expect(rows[1].textContent).toContain("Advisory");
    expect(rows[2].textContent).toContain("High impact");
  });

  // format provider text in initial html while keeping other text literal
  it("renders alert bullets and safe links in public bulletin rows", () => {
    const title = "Terminal construction";
    const scheduleUrl = "https://wsdot.wa.gov/schedule?route=cli&day=1";
    const mapUrl = "http://wsdot.wa.gov/map";
    const ipv6Url = "https://[2001:db8::1]/";
    const singleLabelUrl = "https://foobar";
    const nestedToken = "[https://nested.example/]";
    const invalidTokens = [
      "[mailto:help@example.com]",
      "[https://?]",
      "[https:///wsdot.wa.gov]",
      "[https://wsdot.wa.gov\\map]",
      "[https://source.example@@other.example/]",
      "[https://example.com/\u001f]",
      "[https://example.com/[https://other.example]]"
    ].join(" ");
    const publicSnapshot = {
      ...snapshot,
      sources: {
        bulletins: source([
          {
            bodyText:
              "Use the alternate loading area.\r\n" +
              "Watch for <strong>signs</strong>.\r\n\r\n" +
              ` * Schedule [${scheduleUrl}]\r\n` +
              " * Allow 2 * 3 minutes\r\n\r\n" +
              `See [${mapUrl}] and [${ipv6Url}].\r\n` +
              `${invalidTokens}\r\n[https://example.com/\r\n * ${nestedToken}\r\n` +
              `] Continue at [${singleLabelUrl}].`,
            date: 1_785_240_000,
            level: "high",
            routePrefix: "All",
            terminalId: "5",
            title,
            url: "https://ferry.fyi/clinton/alerts"
          }
        ])
      }
    } as import("../../shared/contracts/ssr").PublicSsrSnapshot;
    const markup = renderSeeded(
      React.createElement(PublicBulletins),
      publicSnapshot
    );

    expect(markup).not.toContain('href="https://ferry.fyi/clinton/alerts"');
    expect(markup).not.toContain("Related alert page");
    const page = document.createElement("div");
    page.innerHTML = markup;
    const list = page.querySelector('ul[aria-label="Route alerts"]');
    const row = [...(list?.querySelectorAll("h2") ?? [])]
      // find the fixture bulletin without depending on its body wrapper
      .find((heading) => heading.textContent === title)
      ?.closest("section");
    expect(row?.textContent).toContain("All terminals");
    expect(row?.textContent).toContain(
      "Use the alternate loading area.\nWatch for <strong>signs</strong>."
    );
    expect(row?.querySelector("strong")).toBeNull();
    expect(row?.querySelector("ul")?.children).toHaveLength(2);
    expect(row?.querySelector("ul li:last-child")?.textContent).toBe(
      "Allow 2 * 3 minutes"
    );
    expect(row?.querySelector("li a")?.getAttribute("href")).toBe(scheduleUrl);
    expect(row?.textContent).toContain(
      `See ${mapUrl} and ${ipv6Url}.\n${invalidTokens}\n[https://example.com/`
    );
    expect(row?.querySelectorAll("ul > li")[2]?.textContent).toBe(nestedToken);
    expect(row?.textContent).toContain(
      `] Continue at ${singleLabelUrl}.`
    );
    expect(
      Array.from(
        row?.querySelectorAll("a") ?? [],
        // verify that every link has its exact url label and destination
        (link) => [link.textContent, link.getAttribute("href")]
      )
    ).toEqual([
      [scheduleUrl, scheduleUrl],
      [mapUrl, mapUrl],
      [ipv6Url, ipv6Url],
      [singleLabelUrl, singleLabelUrl]
    ]);
    expect(row?.querySelector("time")?.getAttribute("datetime")).toBe(
      "2026-07-28T12:00:00.000Z"
    );
  });

  it("reads only versioned, anonymous snapshot data from the document", () => {
    document.body.innerHTML = `<script id="${PUBLIC_SSR_SNAPSHOT_SCRIPT_ID}" type="application/json">${JSON.stringify(snapshot)}</script>`;

    expect(readPublicSsrSeed(document)).toEqual(snapshot);

    document.querySelector("script")!.textContent = JSON.stringify({
      ...snapshot,
      accessToken: "must-not-render",
    });
    expect(readPublicSsrSeed(document)).toBeUndefined();
  });

  // previous ticket snapshots must not hydrate the signed-in wallet route
  it("rejects an obsolete public ticket snapshot", () => {
    document.body.innerHTML = `<script id="${PUBLIC_SSR_SNAPSHOT_SCRIPT_ID}" type="application/json">${JSON.stringify(
      {
        ...snapshot,
        routeId: "tickets",
        canonicalPath: "/tickets",
        normalizedUrl: { path: "/tickets", query: {} },
        metadata: { ...snapshot.metadata, canonicalPath: "/tickets" },
      }
    )}</script>`;
    expect(readPublicSsrSeed(document)).toBeUndefined();
  });

  it("presents seeded public leaderboard ranks, alert guidance, and vessel context", () => {
    const publicSnapshot = {
      ...snapshot,
      sources: {
        alertGuidance: source({
          body: "Choose a route after sign-in.",
          title: "Ferry alerts",
        }),
        leaderboard: source({
          entity: { id: "5", kind: "terminal", label: "Clinton" },
          entityId: "5",
          period: "week",
          ranks: [{ label: "Rider", rank: 1, score: 7 }],
        }),
        leaderboardIndex: source({ defaultPeriod: "week", entities: [] }),
        route: source({
          mate: {
            id: "14",
            name: "Mukilteo",
            location: { latitude: 47.95, longitude: -122.3 },
            mates: [{ id: "5", name: "Clinton" }],
          },
          terminal: {
            id: "5",
            name: "Clinton",
            location: { latitude: 47.9, longitude: -122.3 },
            mates: [{ id: "14", name: "Mukilteo" }],
          },
        }),
        vessels: source([
          {
            id: "vessel-1",
            location: { latitude: 47.9, longitude: -122.3 },
            name: "Kitsap",
          },
        ]),
      },
    };
    const render = (element: React.ReactElement) =>
      renderToStaticMarkup(
        React.createElement(
          MemoryRouter,
          null,
          React.createElement(
            PublicSsrSeedProvider,
            {
              snapshot:
                publicSnapshot as import("../../shared/contracts/ssr").PublicSsrSnapshot,
            },
            element
          )
        )
      );

    expect(render(React.createElement(PublicLeaderboards))).toContain(
      "1. Rider — 7"
    );
    expect(render(React.createElement(PublicAlertGuidance))).toContain(
      "Choose a route after sign-in."
    );
    expect(render(React.createElement(PublicRouteMap))).toContain(
      "Kitsap — 47.900, -122.300"
    );
  });

  it.each([
    [
      "value",
      {
        observedAt: "2026-07-28T12:00:00.000Z",
        outcome: "value",
        sourceUpdatedAt: "2026-07-28T11:00:00.000Z",
        value: [],
      },
      [],
    ],
    [
      "empty",
      {
        observedAt: "2026-07-28T12:00:00.000Z",
        outcome: "empty",
        sourceUpdatedAt: null,
        value: [],
      },
      undefined,
    ],
    [
      "stale-usable",
      {
        observedAt: "2026-07-28T12:00:00.000Z",
        outcome: "stale-usable",
        sourceUpdatedAt: "2026-07-27T12:00:00.000Z",
        value: [],
      },
      [],
    ],
    [
      "authoritatively-unavailable",
      {
        observedAt: "2026-07-28T12:00:00.000Z",
        outcome: "authoritatively-unavailable",
        reason: "source-unavailable",
        sourceUpdatedAt: null,
      },
      undefined,
    ],
  ] as const)(
    "preserves the raw %s source outcome without masquerading it as value data",
    (_name, outcome, expectedValue) => {
      const outcomeSnapshot = {
        ...snapshot,
        sources: { bulletins: outcome },
      } as import("../../shared/contracts/ssr").PublicSsrSnapshot;

      expect(getPublicSsrSourceOutcome(outcomeSnapshot, "bulletins")).toEqual(
        outcome
      );
      expect(getPublicSsrSource(outcomeSnapshot, "bulletins")).toEqual(
        expectedValue
      );
    }
  );

  it("renders authoritative-unavailable outcomes truthfully across dynamic public categories", () => {
    const unavailable = {
      observedAt: "2026-07-28T12:00:00.000Z",
      outcome: "authoritatively-unavailable" as const,
      reason: "source-unavailable" as const,
      sourceUpdatedAt: null,
    };
    const publicSnapshot = {
      ...snapshot,
      sources: {
        alertGuidance: unavailable,
        bulletins: unavailable,
        fares: unavailable,
        features: unavailable,
        leaderboardIndex: unavailable,
        notices: unavailable,
        route: unavailable,
        terminals: unavailable,
        vessels: unavailable,
      },
    } as import("../../shared/contracts/ssr").PublicSsrSnapshot;
    const render = (element: React.ReactElement) =>
      renderToStaticMarkup(
        React.createElement(
          MemoryRouter,
          null,
          React.createElement(
            PublicSsrSeedProvider,
            { snapshot: publicSnapshot },
            element
          )
        )
      );

    const categories = [
      React.createElement(PublicHome),
      React.createElement(PublicRouteMap),
      React.createElement(PublicBulletins),
      React.createElement(PublicAlertGuidance),
      React.createElement(PublicLeaderboards),
    ];
    categories.forEach((category) => {
      const markup = render(category);
      expect(markup).toContain("source unavailable");
      expect(markup).toContain("Page generated");
    });
    expect(render(React.createElement(PublicBulletins))).not.toContain(
      "No active alerts"
    );
    // fares intentionally omit provenance blocks but retain unavailable prices
    const fareMarkup = render(React.createElement(PublicFares));
    expect(fareMarkup).toContain("Official fare data is not available");
    expect(fareMarkup).not.toContain('data-public-ssr-freshness="fares"');
  });

  it("renders the public home terminal directory in route groups", () => {
    const homeSnapshot = {
      ...snapshot,
      canonicalPath: "/",
      normalizedUrl: { path: "/", query: {} },
      routeId: "home",
      sources: {
        features: source({ leaderboardsEnabled: false }),
        terminals: source([
          {
            id: "3",
            name: "Bainbridge Island",
            location: { address: null, latitude: 47.6, longitude: -122.5 },
          },
          {
            id: "7",
            name: "Seattle",
            location: { address: null, latitude: 47.6, longitude: -122.3 },
          },
        ]),
      },
    } as import("../../shared/contracts/ssr").PublicSsrSnapshot;
    const markup = renderToStaticMarkup(
      React.createElement(
        MemoryRouter,
        null,
        React.createElement(
          PublicSsrSeedProvider,
          { snapshot: homeSnapshot },
          React.createElement(PublicHome)
        )
      )
    );

    expect(markup).toContain('aria-label="Ferry terminals"');
    expect(markup).toContain(
      "Choose a departure terminal to find sailing times, WSF wait reports, terminal cameras, capacity forecasts, service alerts and fares."
    );
    expect(markup).toContain("Bainbridge Island");
  });
});
