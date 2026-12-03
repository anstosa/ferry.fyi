// @vitest-environment jsdom

import { DateTime } from "luxon";
import React from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { MemoryRouter } from "react-router-dom";
import { describe, expect, it } from "vitest";

import { CameraOverview } from "../../client/components/CameraOverview";
import { HomeHero } from "../../client/components/HomeHero";
import { HomeTerminalDirectory } from "../../client/components/HomeTerminalDirectory";
import { ScheduleOverview } from "../../client/components/ScheduleOverview";
import { TerminalOverview } from "../../client/components/TerminalOverview";
import { requireCanonicalRouteCorpus } from "../../scripts/local-seo-corpus-graph";
import ROUTE_TERMINAL_IDS from "../../shared/data/route-terminal-ids.json";
import TERMINALS from "../../shared/data/terminals.json";
import WSF_CORE from "../../shared/data/wsf-core.json";
import {
  auditIndexableSeoDescriptions,
  getRouteSeoMetadata,
  getSeoMetadata,
  getTerminalSeoMetadata,
  SEO_INDEXABLE_PATHS,
  SEO_INDEXABLE_ROUTE_VIEWS,
} from "../../shared/lib/seo";
import {
  getCanonicalRouteBasePath,
  getStaticPublicSsrTerminalSlug,
} from "../../shared/lib/ssrRouteMatch";

// derive fixture identities from the real public route corpus
const terminals = Object.entries(WSF_CORE.terminals).map(([id, data]) => ({
  abbreviation: data.abbreviation,
  id,
  name: data.name.trim(),
}));
const byId = new Map(terminals.map((terminal) => [terminal.id, terminal]));

// require the complete source graph before exercising any page
const directions = requireCanonicalRouteCorpus(
  ROUTE_TERMINAL_IDS,
  TERMINALS,
  getStaticPublicSsrTerminalSlug,
  getCanonicalRouteBasePath
);

// reject missing WSF core rows instead of omitting their routes
const requireTerminal = (id: string) => {
  const terminal = byId.get(id);
  // the source graph owns the expected identity
  if (!terminal) {
    throw new Error(`missing WSF core terminal: ${id}`);
  }
  return terminal;
};
const routeTerminals = [
  ...new Set(directions.map(({ departureId }) => departureId)),
].map(requireTerminal);

// collect every required canonical destination for each departure
const matesFor = (id: string) =>
  directions
    .filter(({ departureId }) => departureId === id)
    .map(({ mateId }) => requireTerminal(mateId));

// render the shared initial HTML just as a public document would
const render = (element: React.ReactElement): HTMLElement => {
  const page = document.createElement("div");
  page.innerHTML = renderToStaticMarkup(<MemoryRouter>{element}</MemoryRouter>);
  return page;
};

// inspect crawlable links without navigating to external services
const links = (page: HTMLElement) =>
  new Set(
    Array.from(page.querySelectorAll("a[href]"), (link) =>
      link.getAttribute("href")
    )
  );

describe("generalized public-page discovery", () => {
  // homepage metadata and visible heading both answer broad schedule intent
  it("leads with WSF schedule intent while retaining visible branding", () => {
    const page = render(<HomeHero leaderboardsEnabled={false} />);
    expect(page.querySelectorAll("h1")).toHaveLength(1);
    expect(page.querySelector("h1")?.textContent).toMatch(
      /Washington State Ferries schedules/i
    );
    expect(page.textContent).toContain("Ferry FYI");
    // emphasize the brand visually while keeping the schedule heading semantic
    expect(page.querySelector("p")?.classList).toContain("text-4xl");
    expect(page.querySelector("h1")?.classList).toContain("text-lg");
    expect(page.firstElementChild?.classList).toContain("pb-8");
    expect(getSeoMetadata("/").title).toMatch(
      /^Washington State Ferries Schedules/
    );
    expect(getSeoMetadata("/").description).toContain("WSF wait reports");
  });

  // validate the complete directional, terminal and fixed-page metadata corpus
  it("keeps every public page's metadata unique, indexable and directional", () => {
    const entries = SEO_INDEXABLE_PATHS.map((path) => getSeoMetadata(path));
    for (const terminal of routeTerminals) {
      const mates = matesFor(terminal.id);
      const slug = getStaticPublicSsrTerminalSlug(terminal.id);
      // every source-derived terminal is required to have a canonical slug and mate
      expect(slug).toBeTruthy();
      expect(mates.length).toBeGreaterThan(0);
      const departure = { ...terminal, mates, slug: slug! };
      entries.push(getTerminalSeoMetadata(departure));
      for (const mate of mates) {
        const mateSlug = getStaticPublicSsrTerminalSlug(mate.id);
        const canonical = getCanonicalRouteBasePath(terminal.id, mate.id);
        expect(mateSlug).toBeTruthy();
        expect(canonical).toBeTruthy();
        const arrival = { ...mate, slug: mateSlug! };
        const schedule = getRouteSeoMetadata(departure, arrival);
        expect(schedule.canonicalPath).toBe(canonical);
        expect(schedule.description).toContain(
          `${terminal.name} to ${mate.name} ferry schedule`
        );
        entries.push(schedule);
        // dated and navigation variants remain deliberately excluded
        expect(
          getRouteSeoMetadata(departure, arrival, "schedule", true).robots
        ).toBe("noindex,follow");
        expect(
          getRouteSeoMetadata(departure, arrival, "navigation").robots
        ).toBe("noindex,follow");
        for (const view of SEO_INDEXABLE_ROUTE_VIEWS) {
          const tab = getRouteSeoMetadata(departure, arrival, view);
          expect(tab.canonicalPath).toBe(`${canonical}/${view}`);
          expect(tab.title).toContain(`${terminal.name} to ${mate.name}`);
          entries.push(tab);
        }
      }
    }
    expect(
      new Set(entries.map(({ canonicalPath }) => canonicalPath)).size
    ).toBe(entries.length);
    expect(
      new Set(
        entries.map(({ title }) =>
          title.trim().replace(/\s+/g, " ").toLowerCase()
        )
      ).size
    ).toBe(entries.length);
    expect(entries.every(({ robots }) => robots === "index,follow")).toBe(true);
    expect(auditIndexableSeoDescriptions(entries).targetUrls).toHaveLength(
      entries.length
    );
  });

  // every direction is crawlable even where a departure offers several destinations
  it("links every canonical directional schedule from the home directory", () => {
    const page = render(<HomeTerminalDirectory terminals={terminals} />);
    const pageLinks = links(page);
    for (const terminal of routeTerminals) {
      for (const mate of matesFor(terminal.id)) {
        expect(
          pageLinks.has(getCanonicalRouteBasePath(terminal.id, mate.id)),
          `${terminal.id}→${mate.id}`
        ).toBe(true);
      }
    }
    // every multi-destination group has one connector and unprefixed link names
    const groups = page.querySelectorAll('ul[aria-label^="Schedules from "]');
    expect(groups.length).toBeGreaterThan(0);
    for (const group of groups) {
      const picker = group.previousElementSibling;
      expect(picker?.tagName).toBe("A");
      expect(
        picker?.querySelector('span[aria-hidden="true"]')?.textContent?.trim()
      ).toBe("to");
      const departureName = group
        .getAttribute("aria-label")
        ?.slice("Schedules from ".length);
      const departure = terminals.find(
        (terminal) => terminal.name === departureName
      )!;
      const expected = new Map(
        matesFor(departure.id).map((mate) => [
          getCanonicalRouteBasePath(departure.id, mate.id),
          mate.name,
        ])
      );
      for (const destination of group.querySelectorAll("a")) {
        expect(destination.textContent?.trim()).toBe(
          expected.get(destination.getAttribute("href"))
        );
      }
      // four destinations wrap in pairs while retaining all individual links
      if (group.querySelectorAll("a").length === 4) {
        expect(group.children).toHaveLength(2);
        for (const row of group.children) {
          expect(row.querySelectorAll("a")).toHaveLength(2);
          expect(row.classList).toContain("flex-nowrap");
        }
      }
    }
  });

  // terminal pages expose all source-derived directions rather than only the first
  it("links every available destination from each terminal overview", () => {
    for (const terminal of routeTerminals) {
      const mates = matesFor(terminal.id);
      expect(mates.length).toBeGreaterThan(0);
      const page = render(
        <TerminalOverview terminal={{ ...terminal, mates }} />
      );
      const destinationLinks = page.querySelector(
        'nav[aria-label="Schedules from this terminal"]'
      );
      expect(destinationLinks, terminal.name).not.toBeNull();
      const hrefs = links(destinationLinks as HTMLElement);
      for (const mate of mates) {
        expect(
          hrefs.has(getCanonicalRouteBasePath(terminal.id, mate.id)),
          `${terminal.id}→${mate.id}`
        ).toBe(true);
      }
    }
  });

  // every route direction shares honest wait states and links to its reverse
  it("offers reverse schedules and camera discovery across the full route corpus", () => {
    const time = DateTime.fromISO("2026-12-03T12:00:00", {
      zone: "America/Los_Angeles",
    });
    for (const terminal of routeTerminals) {
      for (const mate of matesFor(terminal.id)) {
        const route = getCanonicalRouteBasePath(terminal.id, mate.id);
        const reverse = getCanonicalRouteBasePath(mate.id, terminal.id);
        // neither direction may silently disappear from discovery assertions
        expect(route).toBeTruthy();
        expect(reverse).toBeTruthy();
        const schedulePage = render(
          <ScheduleOverview
            terminal={{ ...terminal, bulletins: [], waitTimes: [] }}
            mate={{ ...mate, bulletins: [], waitTimes: [] }}
            schedule={null}
            selectedDate="2026-12-03"
            time={time}
          />
        );
        expect(schedulePage.textContent).toContain(
          "No WSF wait report available"
        );
        expect(
          links(schedulePage).has(reverse),
          `${terminal.id}→${mate.id}`
        ).toBe(true);
        // every reverse schedule participates in the same wrapping navigation
        expect(schedulePage.querySelectorAll("nav")).toHaveLength(1);
        expect(
          links(
            schedulePage.querySelector(
              'nav[aria-label="Route quick links"]'
            ) as HTMLElement
          ).has(reverse)
        ).toBe(true);
        expect(links(schedulePage).has(`${route}/cameras`)).toBe(true);
        // preserve a selected non-current date for every opposite direction
        const datedPage = render(
          <ScheduleOverview
            terminal={{ ...terminal, bulletins: [], waitTimes: [] }}
            mate={{ ...mate, bulletins: [], waitTimes: [] }}
            schedule={null}
            selectedDate="2026-12-04"
            time={time}
          />
        );
        expect(links(datedPage).has(`${reverse}?date=2026-12-04`)).toBe(true);
        expect(datedPage.textContent).not.toContain(
          "No WSF wait report available"
        );
        const cameraPage = render(
          <CameraOverview terminal={{ ...terminal, cameras: [] }} mate={mate} />
        );
        // the preceding release's opposite-camera fix must work for every direction
        expect(links(cameraPage).has(`${reverse}/cameras`)).toBe(true);
        expect(cameraPage.textContent).toContain("No camera views are listed");
      }
    }
  });
});
