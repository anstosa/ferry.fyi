// @vitest-environment jsdom
import { DateTime } from "luxon";
import React, { act } from "react";
import { createRoot, type Root } from "react-dom/client";
import { MemoryRouter, useNavigate } from "react-router-dom";
import { afterEach, describe, expect, it, vi } from "vitest";

import type { ShareOptions } from "../../client/views/Menu";

const mocks = vi.hoisted(() => ({
  maps: [] as Array<{
    bearing: number;
    easeTo: ReturnType<typeof vi.fn>;
    fitBounds: ReturnType<typeof vi.fn>;
    removed: boolean;
    triggerEvent: (event: string) => void;
  }>,
  getVesselSnapshot: vi.fn(),
  refreshVessels: vi.fn(),
  terminals: [] as Terminal[],
  theme: "light",
}));
const observeHeaderProps = vi.hoisted(() => vi.fn());

vi.mock("mapbox-gl", () => {
  class Bounds {}
  class Mapbox {
    bearing = 0;
    container: HTMLElement;

    eventCallbacks = new globalThis.Map<string, Array<() => void>>();
    points = new globalThis.Map<string, { x: number; y: number }>();
    removed = false;
    constructor({ container }: { container: HTMLElement }) {
      this.container = container;
      mocks.maps.push(this);
      this.container.getBoundingClientRect = () =>
        ({
          bottom: 800,
          height: 800,
          left: 0,
          right: 1200,
          top: 0,
          width: 1200,
          x: 0,
          y: 0,
          toJSON: () => undefined,
        }) as DOMRect;
    }

    addControl = vi.fn();
    easeTo = vi.fn();
    fitBounds = vi.fn();
    getBearing = () => this.bearing;
    getContainer = () => {
      if (this.removed) {
        throw new Error("Map has been removed");
      }
      return this.container;
    };

    off = vi.fn();
    on = vi.fn((event: string, callback: () => void) => {
      // record camera callbacks for layout tests
      const callbacks = this.eventCallbacks.get(event) ?? [];
      this.eventCallbacks.set(event, [...callbacks, callback]);
    });

    project = ([longitude, latitude]: [number, number]) => {
      const key = `${longitude}:${latitude}`;
      const point = this.points.get(key) ?? {
        x: 100 + this.points.size * 300,
        y: 200,
      };
      this.points.set(key, point);
      return point;
    };

    remove = vi.fn(() => {
      this.removed = true;
    });

    // dispatch a camera layout event
    triggerEvent = (event: string) =>
      this.eventCallbacks.get(event)?.forEach((callback) => callback());
  }
  class Marker {
    element: HTMLElement;

    constructor({
      element,
      offset = [0, 0],
    }: {
      element: HTMLElement;
      offset?: [number, number];
    }) {
      this.element = element;
      this.setOffset(offset);
    }

    addTo = (map: Mapbox) => {
      map.getContainer().append(this.element);
      return this;
    };

    remove = vi.fn(() => this.element.remove());
    getElement = () => this.element;
    // expose the anchor coordinate and pixel offset to marker placement checks
    setLngLat = (position: { lng?: number; lon?: number; lat: number }) => {
      this.element.dataset.lngLat = JSON.stringify({
        lng: position.lng ?? position.lon,
        lat: position.lat,
      });
      return this;
    };
    setOffset = (offset: [number, number]) => {
      this.element.dataset.offset = JSON.stringify(offset);
      return this;
    };
  }
  return {
    LngLatBounds: Bounds,
    Map: Mapbox,
    Marker,
    NavigationControl: class {},
  };
});
vi.mock("~/lib/vessels", () => ({
  getVesselSnapshot: mocks.getVesselSnapshot,
  refreshVessels: mocks.refreshVessels,
}));
vi.mock("~/lib/geo", () => ({
  useGeo: () => [null],
}));
vi.mock("~/lib/terminals", async (importOriginal) => {
  const original =
    await importOriginal<typeof import("../../client/lib/terminals")>();
  return {
    ...original,
    useTerminalList: () => mocks.terminals,
  };
});
vi.mock("~/lib/theme", () => ({
  useResolvedTheme: () => mocks.theme,
}));
vi.mock("~/lib/window", () => ({
  useWindowSize: () => ({ height: 800, width: 1200 }),
}));
vi.mock("~/components/FreshnessPill", () => ({
  FreshnessPill: ({ sourceUpdatedAt }: { sourceUpdatedAt: number }) =>
    React.createElement("output", {
      "aria-label": "vessel freshness",
      "data-source-updated-at": sourceUpdatedAt,
    }),
}));
vi.mock("~/components/ReloadButton", () => ({
  ReloadButton: () => null,
}));
vi.mock("~/static/images/icons/solid/anchor.svg", () => ({
  default: () => null,
}));
vi.mock("~/static/images/icons/solid/caret-down.svg", () => ({
  default: () => null,
}));
vi.mock("~/static/images/icons/solid/caret-up.svg", () => ({
  default: () => null,
}));
vi.mock("~/static/images/icons/solid/location.svg", () => ({
  default: () => null,
}));
vi.mock("~/static/images/icons/solid/map-marker.svg", () => ({
  default: () => React.createElement("svg", null, React.createElement("path")),
}));
vi.mock("~/static/images/icons/wsdot.svg", () => ({
  default: () => null,
}));
vi.mock("../../client/views/Header", () => ({
  // capture the map share contract
  Header: ({
    children,
    share,
  }: React.PropsWithChildren<{ share?: ShareOptions }>) => {
    observeHeaderProps({ share });
    return React.createElement("header", null, children);
  },
}));

import { PublicSsrSeedProvider } from "../../client/lib/ssrSeed";
import {
  getVesselAssignmentSet,
  getVesselRouteMatch,
} from "../../client/lib/vesselAssignments";
import { Map } from "../../client/views/Map";
import type { Schedule, Slot } from "../../shared/contracts/schedules";
import {
  PUBLIC_SSR_SNAPSHOT_VERSION,
  type PublicSsrSnapshot,
} from "../../shared/contracts/ssr";
import type { Terminal } from "../../shared/contracts/terminals";
import type { Vessel } from "../../shared/contracts/vessels";

const terminal = {
  id: "5",
  location: { latitude: 47.98, longitude: -122.35 },
  mates: [
    {
      id: "14",
      location: { latitude: 47.95, longitude: -122.3 },
      name: "Mukilteo",
    },
  ],
  name: "Clinton",
  routes: {
    route: {
      abbreviation: "CLI-MUK",
      description: "Clinton / Mukilteo",
      id: "route",
      terminalIds: ["5", "14"],
    },
  },
  vesselWatchUrl: null,
} as Terminal;
const mate = {
  id: "14",
  location: { latitude: 47.95, longitude: -122.3 },
  mates: [],
  name: "Mukilteo",
  routes: {},
  vesselWatchUrl: null,
} as Terminal;
const seededVessel = {
  abbreviation: "SEA",
  arrivingTerminalId: 14,
  departingTerminalId: 5,
  estimatedArrivalTime: 1_785_352_980,
  heading: 90,
  id: "1",
  inMaintenance: false,
  inService: true,
  isAtDock: false,
  location: { latitude: 47.96, longitude: -122.33 },
  name: "Sealth",
  speed: 10,
  vesselWatchUrl: "https://wsdot.example/vessels/sealth",
} as Vessel;
const vesselWithoutEta = {
  ...seededVessel,
  arrivingTerminalId: undefined,
  departingTerminalId: 14,
  estimatedArrivalTime: 0,
  id: "15",
  name: "Issaquah",
} as Vessel;
const freshVessel = {
  ...seededVessel,
  abbreviation: "CHE",
  id: "2",
  name: "Chetzemoka",
} as Vessel;
const offRouteVessel = {
  ...seededVessel,
  abbreviation: "OFF",
  departingTerminalId: 7,
  arrivingTerminalId: 3,
  id: "off-route",
  name: "Off Route Fleet Vessel",
} as Vessel;
const replacementVessel = {
  ...seededVessel,
  abbreviation: "TOK",
  id: "3",
  name: "Tokitae",
} as Vessel;
const nextTerminal = {
  ...terminal,
  id: "1",
  mates: [
    {
      id: "10",
      location: { latitude: 48.53, longitude: -123.01 },
      name: "Friday Harbor",
    },
  ],
  name: "Anacortes",
  routes: {
    route: {
      abbreviation: "ANA-SJ",
      description: "Anacortes / San Juan Islands",
      id: "next-route",
      terminalIds: ["1", "10", "13", "15", "18"],
    },
  },
} as Terminal;
const nextMate = {
  ...mate,
  id: "10",
  location: nextTerminal.mates[0].location,
  name: "Friday Harbor",
} as Terminal;
const islandTerminals = [
  {
    ...mate,
    id: "13",
    name: "Lopez",
    location: { latitude: 48.57, longitude: -122.88 },
  },
  {
    ...mate,
    id: "15",
    name: "Orcas",
    location: { latitude: 48.6, longitude: -122.94 },
  },
  {
    ...mate,
    id: "18",
    name: "Shaw",
    location: { latitude: 48.59, longitude: -122.93 },
  },
];
const compactTerminal = {
  ...nextTerminal,
  mates: [nextMate, ...islandTerminals].map(({ id, name }) => ({ id, name })),
} as Terminal;
const sanJuanFleet: Vessel[] = [
  {
    ...seededVessel,
    id: "38",
    name: "Yakima",
    departingTerminalId: 13,
    arrivingTerminalId: 1,
    location: { latitude: 48.53, longitude: -122.79 },
  },
  {
    ...seededVessel,
    id: "69",
    name: "Samish",
    departingTerminalId: 10,
    arrivingTerminalId: 13,
    location: { latitude: 48.535, longitude: -123.014 },
  },
  {
    ...seededVessel,
    id: "2",
    name: "Chelan",
    departingTerminalId: 15,
    arrivingTerminalId: 1,
    location: { latitude: 48.597, longitude: -122.943 },
  },
  {
    ...seededVessel,
    id: "28",
    name: "Sealth",
    departingTerminalId: 13,
    arrivingTerminalId: undefined,
    location: { latitude: 48.585, longitude: -122.905 },
  },
];
const observedAt = "2026-07-29T12:00:00.000Z";
const sourceUpdatedAt = "2026-07-29T11:00:00.000Z";
const initialIdentity = "clinton-mukilteo-map";
const mapTime = DateTime.fromISO("2026-07-29T12:00:00", {
  zone: "America/Los_Angeles",
});
const nextSailingTime = mapTime.plus({ hours: 1 }).toSeconds();
const mapSchedule = {
  date: mapTime.toISODate(),
  slots: [
    {
      crossing: { isCancelled: false },
      time: nextSailingTime,
      vessel: seededVessel,
    } as Slot,
  ],
} as Schedule;
const seededFreshnessTimestamp = String(Date.parse(sourceUpdatedAt) / 1000);
const snapshot = {
  canonicalHost: "ferry.fyi",
  canonicalPath: "/clinton/mukilteo/map",
  hostProfile: "ferry.fyi",
  indexability: "indexable",
  metadata: {
    canonicalPath: "/clinton/mukilteo/map",
    description: "Map",
    robots: "index,follow",
    title: "Map",
  },
  normalizedUrl: { path: "/clinton/mukilteo/map", query: {} },
  renderedAt: observedAt,
  routeId: "mate-map",
  routeParams: { mateSlug: "mukilteo", terminalSlug: "clinton" },
  sources: {
    vessels: {
      observedAt,
      outcome: "stale-usable",
      sourceUpdatedAt,
      value: [seededVessel],
    },
  },
  version: PUBLIC_SSR_SNAPSHOT_VERSION,
} as PublicSsrSnapshot;
const islandSnapshot = {
  ...snapshot,
  canonicalPath: "/anacortes/friday/map",
  normalizedUrl: { path: "/anacortes/friday/map", query: {} },
  routeParams: { mateSlug: "friday", terminalSlug: "anacortes" },
  sources: {
    vessels: { ...snapshot.sources.vessels, outcome: "empty", value: [] },
  },
} as PublicSsrSnapshot;

function freshnessTimestamp(container: HTMLElement): string | null {
  return (
    container
      .querySelector('[aria-label="vessel freshness"]')
      ?.getAttribute("data-source-updated-at") ?? null
  );
}

// render one map route
const view = (
  routeSnapshot = snapshot,
  path = "/clinton/mukilteo/map",
  routeTerminal = terminal,
  routeSchedule: Schedule | null = null,
  routeMate = mate
) =>
  React.createElement(
    PublicSsrSeedProvider,
    { snapshot: routeSnapshot },
    React.createElement(
      MemoryRouter,
      { initialEntries: [path] },
      React.createElement(Map, {
        mate: routeMate,
        requestIdentity: initialIdentity,
        schedule: routeSchedule,
        setRoute: () => undefined,
        terminal: routeTerminal,
        time: mapTime,
        vesselIdentity: "",
        vessels: [],
      })
    )
  );

interface NavigationController {
  navigate: () => void;
}

interface AssignmentController {
  assign: (vessels: Vessel[]) => void;
}

// change schedule assignments without remounting the map
const assignmentView = (
  controller: AssignmentController,
  routeSnapshot?: PublicSsrSnapshot,
  route = { terminal, mate, path: "/clinton/mukilteo/map" }
) => {
  const Harness = () => {
    const [assignment, setAssignment] = React.useState<{
      identity: string;
      vessels: Vessel[];
    }>({ identity: "", vessels: [] });
    controller.assign = (vessels) => {
      setAssignment(getVesselAssignmentSet(vessels));
    };
    return React.createElement(Map, {
      mate: route.mate,
      requestIdentity: initialIdentity,
      schedule: null,
      setRoute: () => undefined,
      terminal: route.terminal,
      time: mapTime,
      vesselIdentity: assignment.identity,
      vessels: assignment.vessels,
    });
  };

  return React.createElement(
    PublicSsrSeedProvider,
    { snapshot: routeSnapshot },
    React.createElement(
      MemoryRouter,
      { initialEntries: [route.path] },
      React.createElement(Harness)
    )
  );
};

const navigableView = (controller: NavigationController) => {
  const Harness = () => {
    const navigate = useNavigate();
    const [route, setRoute] = React.useState({
      mate,
      requestIdentity: initialIdentity,
      terminal,
      vesselIdentity: "",
      vessels: [] as Vessel[],
    });
    controller.navigate = () => {
      const assignment = getVesselAssignmentSet([sanJuanFleet[0]]);
      setRoute({
        mate: nextMate,
        requestIdentity: "anacortes-friday-map",
        terminal: nextTerminal,
        vesselIdentity: assignment.identity,
        vessels: assignment.vessels,
      });
      navigate("/anacortes/friday/map");
    };
    return React.createElement(Map, {
      ...route,
      schedule: null,
      setRoute: () => undefined,
      time: mapTime,
    });
  };

  return React.createElement(
    PublicSsrSeedProvider,
    { snapshot },
    React.createElement(
      MemoryRouter,
      { initialEntries: ["/clinton/mukilteo/map"] },
      React.createElement(Harness)
    )
  );
};

const queryNavigableView = (controller: NavigationController) => {
  const Harness = () => {
    const navigate = useNavigate();
    const location = React.useRef(initialIdentity);
    controller.navigate = () => {
      location.current = "clinton-mukilteo-map-date";
      navigate("/clinton/mukilteo/map?date=2026-08-14");
    };
    return React.createElement(Map, {
      mate,
      requestIdentity: location.current,
      schedule: null,
      setRoute: () => undefined,
      terminal,
      time: mapTime,
      vesselIdentity: "",
      vessels: [seededVessel],
    });
  };

  return React.createElement(
    PublicSsrSeedProvider,
    { snapshot },
    React.createElement(
      MemoryRouter,
      { initialEntries: ["/clinton/mukilteo/map"] },
      React.createElement(Harness)
    )
  );
};

describe("map hydration seed freshness", () => {
  let root: Root | undefined;

  afterEach(() => {
    act(() => root?.unmount());
    root = undefined;
    document.body.innerHTML = "";
    vi.useRealTimers();
    vi.clearAllMocks();
    mocks.maps.length = 0;
    mocks.terminals = [];
    mocks.theme = "light";
  });

  // map owner boundary
  it("provides the map share contract to Header", () => {
    mocks.getVesselSnapshot.mockReturnValue(new Promise(() => undefined));
    const container = document.createElement("div");
    document.body.append(container);
    root = createRoot(container);

    act(() => {
      root?.render(view());
    });

    expect(observeHeaderProps).toHaveBeenLastCalledWith({
      share: {
        shareButtonText: "Share Map",
        sharedText: "Map for Clinton to Mukilteo ferry route",
        shareSurface: "map",
      },
    });
  });

  // marker details interaction
  it("keeps the vessel name visible and opens sailing details from its marker", async () => {
    mocks.getVesselSnapshot.mockReturnValue(new Promise(() => undefined));
    const container = document.createElement("div");
    document.body.append(container);
    root = createRoot(container);

    await act(async () => {
      root?.render(view(snapshot, undefined, terminal, mapSchedule));
    });

    const markerButton = container.querySelector<HTMLButtonElement>(
      '[aria-label="Open Sealth vessel details"]'
    );
    expect(markerButton).not.toBeNull();
    expect(markerButton?.getAttribute("aria-pressed")).toBe("false");
    expect(markerButton?.firstElementChild?.classList).toContain("drop-shadow");
    expect(container.textContent).toContain("Sealth");
    const movingMarker = markerButton?.querySelector<HTMLElement>(
      ".vessel-marker-visual"
    );
    const ferryIcon = movingMarker?.querySelector(".vessel-marker-icon svg");
    expect(ferryIcon?.getAttribute("viewBox")).toBe("0 0 64 256");
    expect(ferryIcon?.getAttribute("aria-hidden")).toBe("true");
    expect(ferryIcon?.getAttribute("focusable")).toBe("false");
    const hull = ferryIcon?.querySelector(".vessel-marker-hull");
    const deck = ferryIcon?.querySelector(".vessel-marker-deck");
    expect(hull?.getAttribute("fill")).toBe("#fff");
    expect(hull?.getAttribute("stroke")).toBe("currentColor");
    expect(hull?.getAttribute("stroke-width")).toBe("1.5");
    expect(hull?.getAttribute("stroke-linejoin")).toBe("round");
    expect(deck?.getAttribute("fill")).toBe("#f1f6f3");
    expect(deck?.getAttribute("stroke")).toBe("currentColor");
    expect(deck?.getAttribute("stroke-width")).toBe("0.7");
    expect(
      ferryIcon?.querySelector(".vessel-marker-bridge")?.getAttribute("fill")
    ).toBe("#016f52");
    expect(
      ferryIcon?.querySelector(".vessel-marker-car-deck")?.getAttribute("fill")
    ).toBe("#62686c");
    expect(
      movingMarker?.querySelector(".vessel-marker-direction")
    ).not.toBeNull();
    expect(markerButton?.parentElement?.style.width).toBe("64px");
    expect(markerButton?.parentElement?.style.height).toBe("64px");
    expect(markerButton?.firstElementChild?.classList).toContain(
      "text-countdown"
    );
    expect(
      movingMarker?.querySelectorAll(".vessel-marker-wind-streak")
    ).toHaveLength(3);
    expect(movingMarker?.querySelector(".vessel-marker-anchor")).toBeNull();

    const labels = [
      ...container.querySelectorAll<HTMLElement>("[data-map-marker-label]"),
    ];
    const vesselLabel = labels.find(
      ({ textContent }) => textContent === "Sealth"
    );
    const terminalLabel = labels.find(
      ({ textContent }) => textContent === "Clinton"
    );
    const vesselLayer = markerButton?.parentElement;
    const labelLayer = vesselLabel?.parentElement;
    const terminalLayer = terminalLabel?.parentElement?.parentElement;
    // mapbox stacking contexts need to be siblings for foreground layering
    expect(labelLayer?.parentElement).toBe(vesselLayer?.parentElement);
    expect(terminalLayer?.parentElement).toBe(vesselLayer?.parentElement);
    expect(Number(labelLayer?.style.zIndex)).toBeGreaterThan(
      Number(vesselLayer?.style.zIndex)
    );
    expect(Number(terminalLayer?.style.zIndex)).toBeGreaterThan(
      Number(vesselLayer?.style.zIndex)
    );
    expect(labelLayer?.style.pointerEvents).toBe("none");

    // the floating label keeps the vessel button's click behavior
    await act(async () => {
      vesselLabel?.click();
    });

    const card = container.querySelector(
      '[role="region"][aria-label="Sealth details"]'
    );
    const selectedMarker = container.querySelector<HTMLButtonElement>(
      '[aria-label="Open Sealth vessel details"]'
    );
    expect(selectedMarker?.getAttribute("aria-pressed")).toBe("true");
    expect(selectedMarker?.firstElementChild?.classList).not.toContain(
      "drop-shadow"
    );
    expect(
      selectedMarker?.querySelector(".vessel-marker-icon--selected")
    ).not.toBeNull();
    // rotating after selection must update the newly mounted marker root
    mocks.maps[0].bearing = 90;
    await act(() => mocks.maps[0].triggerEvent("rotate"));
    expect(
      selectedMarker?.querySelector<HTMLElement>(".vessel-marker-visual")?.style
        .transform
    ).toBe("rotate(-45deg)");
    mocks.maps[0].bearing = 0;
    await act(() => mocks.maps[0].triggerEvent("rotate"));
    expect(card?.textContent).toContain("Clinton → Mukilteo");
    expect(card?.textContent).toContain("12 mph");
    expect(card?.textContent).toContain("23 mins");
    expect(card?.textContent).toContain("Next sailing");
    const externalLink = card?.querySelector<HTMLAnchorElement>(
      'header a[href="https://wsdot.example/vessels/sealth"]'
    );
    expect(externalLink?.textContent).toContain("WSF vessel page");
    const nextSailingLink = card?.querySelector<HTMLAnchorElement>(
      'a[href*="sailing="]'
    );
    expect(nextSailingLink?.pathname).toBe("/clinton/mukilteo");
    expect(nextSailingLink?.search).toBe(
      `?date=${mapSchedule.date}&sailing=${mapSchedule.slots[0].time}&tab=vessel`
    );

    await act(async () => {
      container
        .querySelector<HTMLButtonElement>('[aria-label="Close Sealth details"]')
        ?.click();
    });

    expect(
      container.querySelector('[role="region"][aria-label="Sealth details"]')
    ).toBeNull();

    await act(async () => {
      container
        .querySelector<HTMLButtonElement>(
          '[aria-label="Open Sealth vessel details"]'
        )
        ?.click();
    });

    expect(mocks.maps[0]?.easeTo).toHaveBeenCalledTimes(2);
  });

  // the overhead hull and interior arrow follow the full compass heading
  it.each([
    { east: false, heading: -45, rotation: 315 },
    { east: true, heading: 0, rotation: 0 },
    { east: true, heading: 45, rotation: 45 },
    { east: true, heading: 89, rotation: 89 },
    { east: true, heading: 90, rotation: 90 },
    { east: true, heading: 135, rotation: 135 },
    { east: true, heading: 179, rotation: 179 },
    { east: true, heading: 180, rotation: 180 },
    { east: false, heading: 181, rotation: 181 },
    { east: false, heading: 225, rotation: 225 },
    { east: false, heading: 270, rotation: 270 },
    { east: false, heading: 315, rotation: 315 },
    { east: false, heading: 359, rotation: 359 },
    { east: true, heading: 360, rotation: 0 },
    { east: true, heading: 405, rotation: 45 },
  ])(
    "points the hull and direction arrow along heading $heading",
    // render cardinal, diagonal, and boundary headings
    async ({ east, heading, rotation }) => {
      const headingSnapshot = {
        ...snapshot,
        sources: {
          vessels: {
            ...snapshot.sources.vessels,
            value: [{ ...seededVessel, heading }],
          },
        },
      } as PublicSsrSnapshot;
      mocks.getVesselSnapshot.mockReturnValue(new Promise(() => undefined));
      const container = document.createElement("div");
      document.body.append(container);
      root = createRoot(container);

      // mount the map fixture
      await act(() => {
        root?.render(view(headingSnapshot));
      });

      const marker = container.querySelector<HTMLElement>(
        '[aria-label="Open Sealth vessel details"] .vessel-marker-visual'
      );
      const ferry = marker?.querySelector<HTMLElement>(".vessel-marker-icon");
      // compose parent and ferry rotations
      const windRotation = Number.parseFloat(
        marker?.style.transform.replace("rotate(", "") ?? ""
      );
      const iconRotation = Number.parseFloat(
        ferry?.style.transform.replace("rotate(", "") ?? ""
      );
      expect(windRotation + iconRotation).toBe(rotation);
      const labelLayer =
        container.querySelector(".vessel-map-label")?.parentElement;
      const labelAngle = (rotation % 180) - 90;
      expect(labelLayer?.style.getPropertyValue("--vessel-label-angle")).toBe(
        `${labelAngle}deg`
      );
      const radians = (labelAngle * Math.PI) / 180;
      const labelX = Number.parseFloat(
        labelLayer?.style.getPropertyValue("--vessel-label-x") ?? ""
      );
      const labelY = Number.parseFloat(
        labelLayer?.style.getPropertyValue("--vessel-label-y") ?? ""
      );
      // the label center stays perpendicular to the hull's long axis
      expect(
        labelX * Math.cos(radians) + labelY * Math.sin(radians)
      ).toBeCloseTo(0);
      expect(labelY).toBeGreaterThanOrEqual(0);
      expect(ferry?.querySelector(".vessel-marker-direction")).not.toBeNull();
      expect(ferry?.querySelector(".vessel-marker-anchor")).toBeNull();
      const trail = marker?.querySelector(".vessel-marker-wind");
      expect(trail).not.toBeNull();
      expect(trail?.classList.contains("vessel-marker-wind--east")).toBe(east);

      // rotate the map without replacing the vessel's interactive marker root
      mocks.maps[0].bearing = 90;
      await act(() => mocks.maps[0].triggerEvent("rotate"));
      const screenRotation =
        Number.parseFloat(
          marker?.style.transform.replace("rotate(", "") ?? ""
        ) + iconRotation;
      expect(screenRotation).toBe((rotation + 270) % 360);
      expect(container.querySelector(".vessel-marker-visual")).toBe(marker);
      expect(container.querySelector(".vessel-map-label")?.parentElement).toBe(
        labelLayer
      );
      expect(labelLayer?.style.getPropertyValue("--vessel-label-angle")).toBe(
        `${(screenRotation % 180) - 90}deg`
      );
    }
  );

  // camera reflow preserves marker roots
  it("moves a crowded ferry name above its hull and clears nearby trails", async () => {
    vi.useFakeTimers();
    const crowdedSnapshot = {
      ...snapshot,
      sources: {
        vessels: {
          ...snapshot.sources.vessels,
          value: [seededVessel, freshVessel],
        },
      },
    } as PublicSsrSnapshot;
    mocks.getVesselSnapshot.mockReturnValue(new Promise(() => undefined));
    const container = document.createElement("div");
    document.body.append(container);
    root = createRoot(container);
    // mount and finish initial layout
    await act(() => root?.render(view(crowdedSnapshot)));
    await act(() => vi.advanceTimersByTime(20));

    const markers = [
      ...container.querySelectorAll<HTMLButtonElement>(
        "button[data-map-marker]"
      ),
    ];
    expect(markers).toHaveLength(2);
    const labels = [
      ...container.querySelectorAll<HTMLElement>("[data-map-marker-label]"),
    ];
    const vesselLabels = ["Sealth", "Chetzemoka"].map((name) =>
      labels.find(({ textContent }) => textContent === name)
    );
    // simulate nearby positions after fitting the map
    markers.forEach((marker, index) => {
      const center = 200 + index * 10;
      const path = marker.querySelector<SVGPathElement>(
        "[data-map-marker-icon] svg path"
      );
      const label = vesselLabels[index];
      expect(path).not.toBeNull();
      expect(label).not.toBeNull();
      // install painted bounds for this icon
      path!.getBoundingClientRect = () => new DOMRect(center - 20, 145, 40, 10);
      // measure the painted horizontal labels at their current side and distance
      label!.getBoundingClientRect = () => {
        const x = Number.parseFloat(
          label!.parentElement!.style.getPropertyValue("--vessel-label-x")
        );
        const y = Number.parseFloat(
          label!.parentElement!.style.getPropertyValue("--vessel-label-y")
        );
        return new DOMRect(center - 40 + x, 142 + y, 80, 16);
      };
    });
    // read the label's displacement from the center of its boat
    const labelSide = (index: number): number =>
      Number.parseFloat(
        vesselLabels[index]?.parentElement?.style.getPropertyValue(
          "--vessel-label-y"
        ) ?? ""
      );
    // trigger camera completion and its measured layout
    await act(() => mocks.maps[0]?.triggerEvent("moveend"));
    await act(() => vi.advanceTimersByTime(20));

    expect(labelSide(0)).toBe(21);
    expect(labelSide(1)).toBe(-21);
    expect(container.querySelector("button[data-map-marker]")).toBe(markers[0]);

    expect(container.querySelectorAll("button[data-map-marker]")[1]).toBe(
      markers[1]
    );

    const trail = markers[1].querySelector<HTMLElement>(
      ".vessel-marker-wind-streak"
    );
    expect(trail).not.toBeNull();
    trail!.style.width = "20px";
    // reserve the full animation envelope near the first label
    trail!.getBoundingClientRect = () => new DOMRect(180, 168, 20, 2);
    // reflow labels clear of motion after another camera update
    await act(() => mocks.maps[0]?.triggerEvent("resize"));
    await act(() => vi.advanceTimersByTime(20));
    expect(labelSide(0)).toBe(-21);
    expect(labelSide(1)).toBe(21);
    expect(container.querySelector("button[data-map-marker]")).toBe(markers[0]);

    // return to the preferred lower side once nearby movement clears
    trail!.getBoundingClientRect = () => new DOMRect(0, 0, 0, 0);
    await act(() => mocks.maps[0]?.triggerEvent("resize"));
    await act(() => vi.advanceTimersByTime(20));
    expect(labelSide(0)).toBe(21);
    expect(labelSide(1)).toBe(-21);
    expect(container.querySelector("button[data-map-marker]")).toBe(markers[0]);

    // crowding both sides must not push either name farther from its hull
    trail!.getBoundingClientRect = () => new DOMRect(0, 0, 1200, 800);
    await act(() => mocks.maps[0]?.triggerEvent("resize"));
    await act(() => vi.advanceTimersByTime(20));
    expect(Math.abs(labelSide(0))).toBe(21);
    expect(Math.abs(labelSide(1))).toBe(21);
  });

  // diagonal bounds overlap even when the painted label clears the pin
  it("moves a diagonal vessel label to the clear side at the fixed gap", async () => {
    vi.useFakeTimers();
    mocks.getVesselSnapshot.mockReturnValue(new Promise(() => undefined));
    const diagonalSnapshot = {
      ...snapshot,
      sources: {
        vessels: {
          ...snapshot.sources.vessels,
          value: [{ ...seededVessel, heading: 135 }],
        },
      },
    } as PublicSsrSnapshot;
    const container = document.createElement("div");
    document.body.append(container);
    root = createRoot(container);
    await act(() => root?.render(view(diagonalSnapshot)));

    const label = container.querySelector<HTMLElement>(".vessel-map-label")!;
    const layer = label.parentElement!;
    const pin = container.querySelector("[data-map-marker-icon] svg path")!;
    Object.defineProperties(label, {
      offsetWidth: { value: 80 },
      offsetHeight: { value: 16 },
    });
    // read the label center relative to the hull at 200, 200
    const displacement = () => [
      Number.parseFloat(layer.style.getPropertyValue("--vessel-label-x")),
      Number.parseFloat(layer.style.getPropertyValue("--vessel-label-y")),
    ];
    // mock the painted bounds of the text box at forty-five degrees
    label.getBoundingClientRect = () => {
      const [x, y] = displacement();
      const halfBounds = 48 / Math.SQRT2;
      return new DOMRect(
        200 + x - halfBounds,
        200 + y - halfBounds,
        2 * halfBounds,
        2 * halfBounds
      );
    };
    // reserve a pin inside the lower label and the upper bounds corner
    pin.getBoundingClientRect = () => new DOMRect(183, 213, 4, 4);
    await act(() => mocks.maps[0]?.triggerEvent("moveend"));
    await act(() => vi.advanceTimersByTime(20));

    const [x, y] = displacement();
    expect(layer.style.getPropertyValue("--vessel-label-angle")).toBe("45deg");
    expect(y).toBeLessThan(0);
    expect(x + y).toBeCloseTo(0);
    expect(Math.hypot(x, y)).toBeCloseTo(21);
  });

  // docked marker presentation
  it("shows docked vessels in gray with an anchor and no wind", async () => {
    vi.useFakeTimers();
    const dockedSnapshot = {
      ...snapshot,
      sources: {
        vessels: {
          ...snapshot.sources.vessels,
          value: [
            {
              ...seededVessel,
              isAtDock: true,
              location: { latitude: 47.9798, longitude: -122.3497 },
              speed: 12,
            },
          ],
        },
      },
    } as PublicSsrSnapshot;
    mocks.getVesselSnapshot.mockReturnValue(new Promise(() => undefined));
    const container = document.createElement("div");
    document.body.append(container);
    root = createRoot(container);

    await act(async () => {
      root?.render(view(dockedSnapshot));
    });

    const markerButton = container.querySelector<HTMLButtonElement>(
      '[aria-label="Open Sealth vessel details"]'
    );
    const dockedMarker = markerButton?.querySelector<HTMLElement>(
      ".vessel-marker-visual"
    );
    expect(dockedMarker).not.toBeNull();
    expect(markerButton?.firstElementChild?.classList).toContain(
      "text-gray-dark"
    );
    expect(dockedMarker?.querySelector(".vessel-marker-anchor")).not.toBeNull();
    expect(dockedMarker?.querySelector(".vessel-marker-direction")).toBeNull();
    expect(dockedMarker?.querySelector(".vessel-marker-wind")).toBeNull();
    const markerElement = markerButton?.parentElement;
    const labelElement = [
      ...container.querySelectorAll<HTMLElement>("[data-map-marker-label]"),
    ].find(({ textContent }) => textContent === "Sealth")?.parentElement;
    expect(JSON.parse(markerElement?.dataset.lngLat ?? "null")).toEqual({
      lng: terminal.location.longitude,
      lat: terminal.location.latitude,
    });
    const offset = JSON.parse(markerElement?.dataset.offset ?? "null");
    expect(offset[0]).toBeCloseTo(30);
    expect(offset[1]).toBeCloseTo(0);
    expect(
      dockedMarker?.querySelector<HTMLElement>(".vessel-marker-anchor")?.style
        .transform
    ).toBe("rotate(-270deg)");

    // a stale nonzero speed must not push a docked boat through the pier
    await act(async () => vi.advanceTimersByTime(2000));
    expect(JSON.parse(markerElement?.dataset.offset ?? "null")).toEqual(offset);

    // keep the same hull end on the pier when the map bearing changes
    mocks.maps[0].bearing = 90;
    await act(() => mocks.maps[0].triggerEvent("rotate"));
    const rotatedOffset = JSON.parse(markerElement?.dataset.offset ?? "null");
    expect(rotatedOffset[0]).toBeCloseTo(0);
    expect(rotatedOffset[1]).toBeCloseTo(-30);
    // the foreground label follows the docked hull through rotation
    expect(labelElement?.dataset.offset).toBe(markerElement?.dataset.offset);
    expect(labelElement?.dataset.lngLat).toBe(markerElement?.dataset.lngLat);
    expect(
      dockedMarker?.querySelector<HTMLElement>(".vessel-marker-anchor")?.style
        .transform
    ).toBe("rotate(-180deg)");
  });

  // transfer the anchor without replacing the ferry or jumping at status changes
  it.each([true, false])(
    "eases docking with switched terminal ids=%s while its label tracks the hull",
    async (switchedIds) => {
      vi.useFakeTimers();
      const dockedVessel = {
        ...seededVessel,
        heading: 135,
        isAtDock: true,
        location: { latitude: 47.979, longitude: -122.349 },
        speed: 0,
      };
      const routeSnapshot = {
        ...snapshot,
        sources: {
          vessels: { ...snapshot.sources.vessels, value: [dockedVessel] },
        },
      } as PublicSsrSnapshot;
      mocks.getVesselSnapshot.mockResolvedValue({
        sourceUpdatedAt: 2_000_000_000,
        vessels: [dockedVessel],
      });
      const container = document.createElement("div");
      document.body.append(container);
      root = createRoot(container);
      await act(async () => root?.render(view(routeSnapshot)));
      const originalButton = container.querySelector(
        '[aria-label="Open Sealth vessel details"]'
      );
      // read the current geographic position and check that the label stays attached
      const position = () => {
        const button = container.querySelector(
          '[aria-label="Open Sealth vessel details"]'
        );
        expect(button).toBe(originalButton);
        const marker = button?.parentElement;
        const label = [
          ...container.querySelectorAll<HTMLElement>("[data-map-marker-label]"),
        ].find(({ textContent }) => textContent === "Sealth")?.parentElement;
        expect(label?.dataset.lngLat).toBe(marker?.dataset.lngLat);
        expect(label?.dataset.offset).toBe(marker?.dataset.offset);
        return {
          location: JSON.parse(marker?.dataset.lngLat ?? "null"),
          offset: JSON.parse(marker?.dataset.offset ?? "null"),
        };
      };
      const initial = position();
      const underwayVessel = { ...dockedVessel, isAtDock: false };
      mocks.getVesselSnapshot.mockResolvedValue({
        sourceUpdatedAt: 2_000_000_001,
        vessels: [underwayVessel],
      });
      await act(async () =>
        document.dispatchEvent(new Event("visibilitychange"))
      );
      expect(position()).toEqual(initial);
      await act(async () => vi.advanceTimersByTime(450));
      const halfway = position();
      expect(halfway.location.lat).toBeLessThan(initial.location.lat);
      expect(halfway.location.lat).toBeGreaterThan(
        underwayVessel.location.latitude
      );
      await act(async () => vi.advanceTimersByTime(500));
      expect(position().location).toEqual({
        lng: underwayVessel.location.longitude,
        lat: underwayVessel.location.latitude,
      });

      // sample near the arrival dock before switching its authoritative status
      const arrivingVessel = {
        ...underwayVessel,
        location: { latitude: 47.9503, longitude: -122.3005 },
      };
      mocks.getVesselSnapshot.mockResolvedValue({
        sourceUpdatedAt: 2_000_000_002,
        vessels: [arrivingVessel],
      });
      await act(async () =>
        document.dispatchEvent(new Event("visibilitychange"))
      );
      await act(async () => vi.advanceTimersByTime(950));
      const beforeDock = position();
      const arrivedVessel = {
        ...arrivingVessel,
        heading: 290,
        isAtDock: true,
        departingTerminalId: switchedIds ? 14 : 5,
        arrivingTerminalId: switchedIds ? 5 : 14,
      };
      mocks.getVesselSnapshot.mockResolvedValue({
        sourceUpdatedAt: 2_000_000_003,
        vessels: [arrivedVessel],
      });
      await act(async () =>
        document.dispatchEvent(new Event("visibilitychange"))
      );
      expect(position()).toEqual(beforeDock);
      await act(async () => vi.advanceTimersByTime(450));
      const visual = originalButton?.querySelector<HTMLElement>(
        ".vessel-marker-visual"
      );
      const label = container.querySelector(".vessel-map-label")?.parentElement;
      const hullHeading =
        Number.parseFloat(
          visual?.style.transform.replace("rotate(", "") ?? ""
        ) + 45;
      const labelAngle = Number.parseFloat(
        label?.style.getPropertyValue("--vessel-label-angle") ?? ""
      );
      // follow the intermediate heading while the boat is still turning
      expect(labelAngle).toBeGreaterThan(20);
      expect(labelAngle).toBeLessThan(45);
      expect(labelAngle).toBeCloseTo((hullHeading % 180) - 90);
      await act(async () => vi.advanceTimersByTime(500));
      expect(position().location).toEqual({
        lng: mate.location.longitude,
        lat: mate.location.latitude,
      });
    }
  );

  // speed-scaled wind presentation
  it("grows and quickens vessel wind as travel speed increases", async () => {
    const slowVessel = {
      ...seededVessel,
      id: "slow",
      name: "Slow Vessel",
      speed: 4,
    } as Vessel;
    const fastVessel = {
      ...seededVessel,
      id: "fast",
      location: { latitude: 47.97, longitude: -122.32 },
      name: "Fast Vessel",
      speed: 16,
    } as Vessel;
    const speedSnapshot = {
      ...snapshot,
      sources: {
        vessels: {
          ...snapshot.sources.vessels,
          value: [slowVessel, fastVessel],
        },
      },
    } as PublicSsrSnapshot;
    mocks.getVesselSnapshot.mockReturnValue(new Promise(() => undefined));
    const container = document.createElement("div");
    document.body.append(container);
    root = createRoot(container);

    await act(async () => {
      root?.render(view(speedSnapshot));
    });

    const slowMarker = container.querySelector<HTMLElement>(
      '[aria-label="Open Slow Vessel vessel details"] .vessel-marker-visual'
    );
    const fastMarker = container.querySelector<HTMLElement>(
      '[aria-label="Open Fast Vessel vessel details"] .vessel-marker-visual'
    );
    const slowLength = Number.parseFloat(
      slowMarker?.style.getPropertyValue("--vessel-wind-length") ?? "0"
    );
    const fastLength = Number.parseFloat(
      fastMarker?.style.getPropertyValue("--vessel-wind-length") ?? "0"
    );
    const slowDuration = Number.parseFloat(
      slowMarker?.style.getPropertyValue("--vessel-wind-duration") ?? "0"
    );
    const fastDuration = Number.parseFloat(
      fastMarker?.style.getPropertyValue("--vessel-wind-duration") ?? "0"
    );
    expect(fastLength).toBeGreaterThan(slowLength);
    expect(fastDuration).toBeLessThan(slowDuration);
  });

  // focused map deep link
  it("opens and centers a vessel selected by the map query", async () => {
    mocks.getVesselSnapshot.mockReturnValue(new Promise(() => undefined));
    const cardRect = vi
      .spyOn(HTMLElement.prototype, "getBoundingClientRect")
      .mockReturnValue({
        bottom: 760,
        height: 260,
        left: 0,
        right: 400,
        top: 500,
        width: 400,
        x: 0,
        y: 500,
        toJSON: () => undefined,
      } as DOMRect);
    const container = document.createElement("div");
    document.body.append(container);
    root = createRoot(container);

    await act(async () => {
      root?.render(
        view(snapshot, "/clinton/mukilteo/map?vessel=1", terminal, mapSchedule)
      );
    });
    cardRect.mockRestore();

    expect(
      container.querySelector('[role="region"][aria-label="Sealth details"]')
    ).not.toBeNull();
    expect(mocks.maps[0]?.easeTo).toHaveBeenCalledWith(
      expect.objectContaining({
        center: [-122.33, 47.96],
        offset: [0, -150],
      })
    );
  });

  // the selected boat and camera use the same resolved dock
  it("follows a docked vessel to its resolved terminal without resetting zoom", async () => {
    mocks.getVesselSnapshot.mockReturnValue(new Promise(() => undefined));
    const dockedSnapshot = {
      ...islandSnapshot,
      sources: {
        vessels: {
          ...snapshot.sources.vessels,
          value: [
            {
              ...sanJuanFleet[0],
              isAtDock: true,
              location: { latitude: 48.569, longitude: -122.881 },
            },
          ],
        },
      },
    } as PublicSsrSnapshot;
    const container = document.createElement("div");
    document.body.append(container);
    root = createRoot(container);
    // focus the only resolved dock before the terminal directory arrives
    const renderMap = () =>
      root?.render(
        view(
          dockedSnapshot,
          "/anacortes/friday/map?vessel=38",
          compactTerminal,
          null,
          nextMate
        )
      );
    await act(renderMap);
    expect(mocks.maps[0]?.easeTo).toHaveBeenLastCalledWith(
      expect.objectContaining({
        center: [
          compactTerminal.location.longitude,
          compactTerminal.location.latitude,
        ],
        zoom: 12,
      })
    );

    mocks.terminals = islandTerminals;
    await act(renderMap);
    const focus = mocks.maps[0]?.easeTo.mock.calls.at(-1)?.[0];
    expect(focus).toMatchObject({ center: [-122.88, 48.57] });
    expect(focus).not.toHaveProperty("zoom");
  });

  // stale vessel permalink fallback
  it("fits the route when a vessel permalink cannot be resolved", async () => {
    mocks.getVesselSnapshot.mockReturnValue(new Promise(() => undefined));
    const container = document.createElement("div");
    document.body.append(container);
    root = createRoot(container);

    await act(async () => {
      root?.render(
        view(
          snapshot,
          "/clinton/mukilteo/map?vessel=missing",
          terminal,
          mapSchedule
        )
      );
    });

    expect(mocks.maps[0]?.fitBounds).toHaveBeenCalledTimes(1);
    expect(mocks.maps[0]?.easeTo).not.toHaveBeenCalled();
  });

  // refreshed vessel position
  it("recenters an open vessel whenever its confirmed position updates", async () => {
    let resolveRefresh:
      | ((value: { sourceUpdatedAt: number; vessels: Vessel[] }) => void)
      | undefined;
    mocks.getVesselSnapshot.mockReturnValue(
      new Promise((resolve) => {
        resolveRefresh = resolve;
      })
    );
    const container = document.createElement("div");
    document.body.append(container);
    root = createRoot(container);

    await act(async () => {
      root?.render(
        view(snapshot, "/clinton/mukilteo/map?vessel=1", terminal, mapSchedule)
      );
    });

    await act(async () => {
      resolveRefresh?.({
        sourceUpdatedAt: 2_000_000_000,
        vessels: [
          {
            ...seededVessel,
            location: { latitude: 47.97, longitude: -122.31 },
          },
        ],
      });
      await Promise.resolve();
      await Promise.resolve();
    });

    expect(mocks.maps[0]?.easeTo).toHaveBeenCalledTimes(2);
    const refreshedFocus = mocks.maps[0]?.easeTo.mock.calls[1]?.[0];
    expect(refreshedFocus).toEqual(
      expect.objectContaining({ center: [-122.31, 47.97] })
    );
    expect(refreshedFocus).not.toHaveProperty("zoom");
    expect(mocks.maps[0]?.fitBounds).not.toHaveBeenCalled();
  });

  // predicted movement keeps the marker centered
  it("follows predicted vessel updates without resetting zoom", async () => {
    vi.useFakeTimers();
    mocks.getVesselSnapshot.mockReturnValue(new Promise(() => undefined));
    const container = document.createElement("div");
    document.body.append(container);
    root = createRoot(container);

    await act(async () => {
      root?.render(
        view(snapshot, "/clinton/mukilteo/map?vessel=1", terminal, mapSchedule)
      );
    });

    // advance each rendered prediction
    for (let tick = 0; tick < 3; tick += 1) {
      await act(async () => {
        vi.advanceTimersByTime(1_000);
      });
    }

    expect(mocks.maps[0]?.easeTo).toHaveBeenCalledTimes(4);
    // preserve zoom across follow updates
    mocks.maps[0]?.easeTo.mock.calls.slice(1).forEach(([focus]) => {
      expect(focus).not.toHaveProperty("zoom");
    });
  });

  // unavailable vessel eta
  it("does not format a missing WSF ETA as an epoch time", async () => {
    mocks.getVesselSnapshot.mockReturnValue(new Promise(() => undefined));
    const noEtaSnapshot = {
      ...snapshot,
      sources: {
        ...snapshot.sources,
        vessels: {
          ...snapshot.sources.vessels,
          value: [vesselWithoutEta],
        },
      },
    } as PublicSsrSnapshot;
    const container = document.createElement("div");
    document.body.append(container);
    root = createRoot(container);

    await act(async () => {
      root?.render(
        view(noEtaSnapshot, "/clinton/mukilteo/map?vessel=15", terminal)
      );
    });

    const card = container.querySelector(
      '[role="region"][aria-label="Issaquah details"]'
    );
    expect(card?.textContent).toContain("Destination");
    expect(card?.textContent).not.toContain("ETA");
  });

  // overlapping vessel labels
  it("keeps every vessel name visible when label placements are exhausted", async () => {
    mocks.getVesselSnapshot.mockReturnValue(new Promise(() => undefined));
    const controller = { assign: () => undefined } as AssignmentController;
    const container = document.createElement("div");
    document.body.append(container);
    root = createRoot(container);

    await act(async () => {
      root?.render(assignmentView(controller, snapshot));
    });

    const overlappingVessels = [
      "Alpha",
      "Bravo",
      "Charlie",
      "Delta",
      "Echo",
    ].map((name, index) => {
      // overlapping vessel fixture
      return {
        ...seededVessel,
        id: `overlap-${index}`,
        name,
      };
    });
    await act(async () => {
      controller.assign(overlappingVessels);
    });

    const labels = [
      ...container.querySelectorAll("[data-map-marker-label]"),
    ].map(({ textContent }) => textContent);
    overlappingVessels.forEach(({ name }) => {
      // visible vessel label
      expect(labels).toContain(name);
    });
  });

  // hydrate identity-only mates as their coordinates become available
  it("fits both selected terminals and then the complete compact SSR route", async () => {
    mocks.getVesselSnapshot.mockReturnValue(new Promise(() => undefined));
    const container = document.createElement("div");
    document.body.append(container);
    root = createRoot(container);
    const path = "/anacortes/friday/map";
    // render the actual compact departure and mate identities
    const renderMap = () =>
      root?.render(view(islandSnapshot, path, compactTerminal, null, nextMate));
    // read the visible map pins separately from the route header
    const pinNames = () =>
      [...container.querySelectorAll("[data-map-marker-label]")].map(
        ({ textContent }) => textContent
      );
    await act(renderMap);
    expect(pinNames()).toEqual(["Anacortes", "Friday Harbor"]);
    expect(mocks.maps[0]?.fitBounds).toHaveBeenCalledOnce();

    mocks.terminals = [nextMate, ...islandTerminals];
    await act(renderMap);
    expect(pinNames()).toEqual([
      "Anacortes",
      "Friday Harbor",
      "Lopez",
      "Orcas",
      "Shaw",
    ]);
    expect(mocks.maps[0]?.fitBounds).toHaveBeenCalledTimes(2);
    expect(mocks.getVesselSnapshot).toHaveBeenCalledOnce();
  });

  // html markers do not depend on background tile readiness
  it("renders boat markers before map tiles finish loading", async () => {
    mocks.getVesselSnapshot.mockReturnValue(new Promise(() => undefined));
    const container = document.createElement("div");
    document.body.append(container);
    root = createRoot(container);

    await act(async () => {
      root?.render(view());
      await Promise.resolve();
    });

    expect(
      container.querySelector('[aria-label="Open Sealth vessel details"]')
    ).not.toBeNull();

    mocks.theme = "dark";
    await act(async () => {
      root?.render(view());
      await Promise.resolve();
    });

    expect(mocks.maps[0].removed).toBe(true);
    expect(
      container.querySelector('[aria-label="Open Sealth vessel details"]')
    ).not.toBeNull();
  });

  it("retains the matching snapshot timestamp while vessel refresh is pending and rejected", async () => {
    let rejectRefresh: (error: Error) => void = () => undefined;
    mocks.getVesselSnapshot.mockReturnValue(
      new Promise((_, reject) => {
        rejectRefresh = reject;
      })
    );
    const container = document.createElement("div");
    document.body.append(container);
    root = createRoot(container);

    await act(async () => {
      root?.render(view());
      await Promise.resolve();
    });

    expect(freshnessTimestamp(container)).toBe(seededFreshnessTimestamp);

    await act(async () => {
      rejectRefresh(new Error("offline"));
      await Promise.resolve();
      await Promise.resolve();
    });

    expect(freshnessTimestamp(container)).toBe(seededFreshnessTimestamp);
  });

  it("does not advance freshness when a current-route refresh has no matching vessels", async () => {
    let resolveRefresh:
      | ((value: { sourceUpdatedAt: number; vessels: Vessel[] }) => void)
      | undefined;
    mocks.getVesselSnapshot.mockReturnValue(
      new Promise((resolve) => {
        resolveRefresh = resolve;
      })
    );
    const container = document.createElement("div");
    document.body.append(container);
    root = createRoot(container);

    await act(async () => {
      root?.render(view());
      await Promise.resolve();
    });
    expect(freshnessTimestamp(container)).toBe(seededFreshnessTimestamp);

    await act(async () => {
      resolveRefresh?.({ sourceUpdatedAt: 2_000_000_000, vessels: [] });
      await Promise.resolve();
      await Promise.resolve();
    });
    expect(freshnessTimestamp(container)).toBe(seededFreshnessTimestamp);
  });

  it("keeps a whole-fleet refresh scoped to the active route", async () => {
    mocks.getVesselSnapshot.mockResolvedValue({
      sourceUpdatedAt: 2_000_000_000,
      vessels: [{ ...seededVessel, name: "Sealth refreshed" }, offRouteVessel],
    });
    const container = document.createElement("div");
    document.body.append(container);
    root = createRoot(container);

    await act(async () => {
      root?.render(view());
      await Promise.resolve();
      await Promise.resolve();
    });

    expect(container.textContent).toContain("Sealth refreshed");
    expect(container.textContent).not.toContain(offRouteVessel.name);
    expect(freshnessTimestamp(container)).toBe("2000000000");
  });

  it("retains route seed positions through empty and partial schedules", async () => {
    let resolveRefresh:
      | ((value: { sourceUpdatedAt: number; vessels: Vessel[] }) => void)
      | undefined;
    mocks.getVesselSnapshot.mockReturnValue(
      new Promise((resolve) => {
        resolveRefresh = resolve;
      })
    );
    const container = document.createElement("div");
    document.body.append(container);
    root = createRoot(container);
    const controller: AssignmentController = {
      assign: () => undefined,
    };

    await act(async () => {
      root?.render(assignmentView(controller, snapshot));
      await Promise.resolve();
    });
    expect(container.textContent).toContain(seededVessel.name);
    expect(mocks.getVesselSnapshot).toHaveBeenCalledOnce();
    expect(mocks.refreshVessels).not.toHaveBeenCalled();

    await act(async () => controller.assign([]));
    expect(container.textContent).toContain(seededVessel.name);
    expect(freshnessTimestamp(container)).toBe(seededFreshnessTimestamp);

    await act(async () => {
      controller.assign([freshVessel]);
      await Promise.resolve();
    });
    expect(container.textContent).toContain(freshVessel.name);
    expect(container.textContent).toContain(seededVessel.name);
    expect(freshnessTimestamp(container)).toBeNull();
    expect(mocks.getVesselSnapshot).toHaveBeenCalledOnce();
    expect(mocks.refreshVessels).not.toHaveBeenCalled();

    await act(async () => {
      resolveRefresh?.({
        sourceUpdatedAt: 2_000_000_000,
        vessels: [
          { ...seededVessel, arrivingTerminalId: 7 },
          {
            ...freshVessel,
            inService: false,
            arrivingTerminalId: undefined,
            departingTerminalId: undefined,
            name: "Chetzemoka refreshed",
          },
          offRouteVessel,
        ],
      });
      await Promise.resolve();
      await Promise.resolve();
    });

    expect(container.textContent).toContain("Chetzemoka refreshed");
    expect(container.textContent).not.toContain(seededVessel.name);
    expect(container.textContent).not.toContain(offRouteVessel.name);
    expect(freshnessTimestamp(container)).toBe("2000000000");
  });

  // uncertainty cannot revive a seed whose current route was disproven
  it.each(["ambiguous", "omitted"] as const)(
    "keeps an off-route seed retired through an %s fleet response",
    async (nextResponse) => {
      const initial = Promise.withResolvers<{
        sourceUpdatedAt: number;
        vessels: Vessel[];
      }>();
      mocks.getVesselSnapshot
        .mockReturnValueOnce(initial.promise)
        .mockResolvedValueOnce({
          sourceUpdatedAt: 2_000_000_001,
          vessels:
            nextResponse === "ambiguous"
              ? [
                  {
                    ...seededVessel,
                    arrivingTerminalId: undefined,
                    departingTerminalId: undefined,
                  },
                ]
              : [],
        })
        .mockResolvedValueOnce({
          sourceUpdatedAt: 2_000_000_002,
          vessels: [seededVessel],
        });
      const container = document.createElement("div");
      document.body.append(container);
      root = createRoot(container);
      const controller: AssignmentController = { assign: () => undefined };
      await act(async () => {
        root?.render(assignmentView(controller, snapshot));
      });
      await act(async () => controller.assign([]));
      expect(container.textContent).toContain(seededVessel.name);
      await act(async () => {
        initial.resolve({
          sourceUpdatedAt: 2_000_000_000,
          vessels: [{ ...seededVessel, arrivingTerminalId: 7 }],
        });
      });
      expect(container.textContent).not.toContain(seededVessel.name);
      expect(freshnessTimestamp(container)).toBeNull();
      await act(async () => {
        document.dispatchEvent(new Event("visibilitychange"));
      });
      expect(mocks.getVesselSnapshot).toHaveBeenCalledTimes(2);
      expect(container.textContent).not.toContain(seededVessel.name);
      expect(freshnessTimestamp(container)).toBeNull();
      await act(async () => {
        document.dispatchEvent(new Event("visibilitychange"));
      });
      expect(container.textContent).toContain(seededVessel.name);
      expect(freshnessTimestamp(container)).toBe("2000000002");
    }
  );

  it.each([
    { outcome: "empty", sourceUpdatedAt, value: [] },
    {
      outcome: "transiently-unavailable",
      sourceUpdatedAt: null,
      reason: "warming",
    },
    { outcome: "value", sourceUpdatedAt: null, value: [seededVessel] },
  ] as const)(
    "waits for a source-backed position when the seed is $outcome",
    async (outcome) => {
      let resolveRefresh:
        | ((value: { sourceUpdatedAt: number; vessels: Vessel[] }) => void)
        | undefined;
      mocks.getVesselSnapshot.mockReturnValue(
        new Promise((resolve) => {
          resolveRefresh = resolve;
        })
      );
      const initialSnapshot = {
        ...snapshot,
        sources: { vessels: { observedAt, ...outcome } },
      } as PublicSsrSnapshot;
      const container = document.createElement("div");
      document.body.append(container);
      root = createRoot(container);

      await act(() => root?.render(view(initialSnapshot)));
      expect(freshnessTimestamp(container)).toBeNull();

      await act(async () => {
        resolveRefresh?.({
          sourceUpdatedAt: 2_000_000_000,
          vessels: [seededVessel, freshVessel, offRouteVessel],
        });
      });

      expect(container.textContent).toContain(freshVessel.name);
      expect(container.textContent).toContain(seededVessel.name);
      expect(container.textContent).not.toContain(offRouteVessel.name);
      expect(freshnessTimestamp(container)).toBe("2000000000");
    }
  );

  // display the full san juan route before a directional schedule succeeds
  it("keeps all four San Juan ferries visible with missing, partial, and empty assignments", async () => {
    const outsideRoute = { ...offRouteVessel, departingTerminalId: 1 };
    mocks.getVesselSnapshot.mockResolvedValue({
      sourceUpdatedAt: 2_000_000_000,
      vessels: [
        ...sanJuanFleet,
        outsideRoute,
        {
          ...sanJuanFleet[0],
          id: "out-of-service",
          inService: false,
          name: "Not in service",
        },
        {
          ...sanJuanFleet[0],
          id: "invalid-gps",
          location: { latitude: NaN, longitude: -122.5 },
          name: "Invalid GPS",
        },
      ],
    });
    const container = document.createElement("div");
    document.body.append(container);
    root = createRoot(container);
    const controller: AssignmentController = { assign: () => undefined };

    await act(async () => {
      root?.render(
        assignmentView(controller, undefined, {
          terminal: nextTerminal,
          mate: nextMate,
          path: "/anacortes/friday/map",
        })
      );
    });

    // verify the full live roster independently of assignments
    const expectRouteFleet = () => {
      expect(container.querySelectorAll(".vessel-marker-icon")).toHaveLength(4);
      // include boats on other san juan legs
      for (const { name } of sanJuanFleet) {
        expect(
          container.querySelector(`[aria-label="Open ${name} vessel details"]`)
        ).not.toBeNull();
      }
      expect(freshnessTimestamp(container)).toBe("2000000000");
    };
    expectRouteFleet();
    const fittedCount = mocks.maps[0].fitBounds.mock.calls.length;

    await act(async () => controller.assign([sanJuanFleet[0], outsideRoute]));
    expectRouteFleet();

    await act(async () => controller.assign([]));
    expectRouteFleet();
    expect(mocks.maps[0].fitBounds).toHaveBeenCalledTimes(fittedCount);
    expect(mocks.getVesselSnapshot).toHaveBeenCalledOnce();
  });

  // a shared terminal alone cannot distinguish two routes
  it("requires the second endpoint to identify a crossing from Seattle", () => {
    const seattleBainbridge = new Set(["3", "7"]);
    expect(
      getVesselRouteMatch(
        { ...offRouteVessel, arrivingTerminalId: undefined },
        seattleBainbridge
      )
    ).toBeUndefined();
    expect(
      getVesselRouteMatch(
        { ...offRouteVessel, arrivingTerminalId: 4 },
        seattleBainbridge
      )
    ).toBe(false);
    expect(getVesselRouteMatch(offRouteVessel, seattleBainbridge)).toBe(true);
  });

  it("deduplicates repeated schedule vessel assignments by id", () => {
    const assignments = getVesselAssignmentSet([
      freshVessel,
      replacementVessel,
      { ...freshVessel, name: "Duplicate Chetzemoka slot" },
    ]);

    expect(assignments.vessels).toEqual([freshVessel, replacementVessel]);
    expect(assignments.identity).toBe('assignments:["2","3"]');
    expect(
      getVesselAssignmentSet([replacementVessel, freshVessel]).identity
    ).toBe(assignments.identity);
  });

  // retain positions when the fleet finishes before route assignments
  it("uses an earlier fleet response when delayed assignments have no location", async () => {
    mocks.getVesselSnapshot.mockResolvedValue({
      sourceUpdatedAt: 2_000_000_000,
      vessels: [
        {
          ...freshVessel,
          departingTerminalId: undefined,
          arrivingTerminalId: undefined,
        },
        offRouteVessel,
        {
          ...replacementVessel,
          location: undefined,
          name: "Unlocated fleet Tokitae",
        },
      ],
    });
    const container = document.createElement("div");
    document.body.append(container);
    root = createRoot(container);
    const controller: AssignmentController = {
      assign: () => undefined,
    };
    const emptySnapshot = {
      ...snapshot,
      sources: {
        vessels: {
          ...snapshot.sources.vessels,
          outcome: "empty",
          value: [],
        },
      },
    } as PublicSsrSnapshot;

    await act(async () => {
      root?.render(assignmentView(controller, emptySnapshot));
      await Promise.resolve();
    });
    expect(
      container.querySelector('[aria-label="Open Chetzemoka vessel details"]')
    ).toBeNull();

    await act(async () => {
      controller.assign([
        { ...freshVessel, location: undefined },
        replacementVessel,
        { ...vesselWithoutEta, name: "Located schedule boat" },
      ]);
      await Promise.resolve();
    });

    expect(
      container.querySelector('[aria-label="Open Chetzemoka vessel details"]')
    ).not.toBeNull();
    expect(container.textContent).not.toContain(offRouteVessel.name);
    expect(container.textContent).not.toContain("Unlocated fleet Tokitae");
    expect(
      container.querySelector('[aria-label="Open Tokitae vessel details"]')
    ).not.toBeNull();
    expect(
      container.querySelector(
        '[aria-label="Open Located schedule boat vessel details"]'
      )
    ).not.toBeNull();
    expect(freshnessTimestamp(container)).toBeNull();
    expect(mocks.getVesselSnapshot).toHaveBeenCalledOnce();
    expect(mocks.refreshVessels).not.toHaveBeenCalled();

    // ambiguous fleet records still need an assignment
    await act(async () => {
      controller.assign([]);
      await Promise.resolve();
    });
    expect(
      container.querySelector('[aria-label="Open Chetzemoka vessel details"]')
    ).toBeNull();
    expect(freshnessTimestamp(container)).toBeNull();
  });

  // later schedule coordinates repair the same boat while fleet loading is pending
  it("accepts a newly located schedule vessel without an assignment change", async () => {
    mocks.getVesselSnapshot.mockReturnValue(new Promise(() => undefined));
    const container = document.createElement("div");
    document.body.append(container);
    root = createRoot(container);
    const controller: AssignmentController = {
      assign: () => undefined,
    };

    await act(async () => {
      root?.render(assignmentView(controller, snapshot));
      await Promise.resolve();
    });

    await act(async () => {
      controller.assign([{ ...freshVessel, location: undefined }]);
      await Promise.resolve();
    });
    expect(
      container.querySelector('[aria-label="Open Chetzemoka vessel details"]')
    ).toBeNull();

    await act(async () => {
      controller.assign([freshVessel]);
      await Promise.resolve();
    });

    expect(
      container.querySelector('[aria-label="Open Chetzemoka vessel details"]')
    ).not.toBeNull();
    expect(freshnessTimestamp(container)).toBeNull();
    expect(mocks.getVesselSnapshot).toHaveBeenCalledOnce();
  });

  it("does not stamp older schedule positions with fleet freshness", async () => {
    const refreshResolvers: Array<
      (value: { sourceUpdatedAt: number; vessels: Vessel[] }) => void
    > = [];
    mocks.getVesselSnapshot.mockImplementation(
      () =>
        new Promise((resolve) => {
          refreshResolvers.push(resolve);
        })
    );
    const container = document.createElement("div");
    document.body.append(container);
    root = createRoot(container);
    const controller: AssignmentController = {
      assign: () => undefined,
    };

    await act(async () => {
      root?.render(assignmentView(controller, snapshot));
      await Promise.resolve();
    });
    await act(async () => {
      controller.assign([freshVessel]);
      await Promise.resolve();
    });
    await act(async () => {
      refreshResolvers[0]?.({
        sourceUpdatedAt: 2_000_000_001,
        vessels: [freshVessel],
      });
      await Promise.resolve();
      await Promise.resolve();
    });
    expect(container.textContent).toContain(freshVessel.name);
    expect(freshnessTimestamp(container)).toBe(seededFreshnessTimestamp);

    await act(async () => {
      controller.assign([replacementVessel]);
      await Promise.resolve();
    });

    expect(container.textContent).toContain(replacementVessel.name);
    expect(container.textContent).toContain(freshVessel.name);
    expect(freshnessTimestamp(container)).toBeNull();
  });

  it("preserves refreshed content and freshness when the live assignment set is unchanged", async () => {
    const refreshResolvers: Array<
      (value: { sourceUpdatedAt: number; vessels: Vessel[] }) => void
    > = [];
    mocks.getVesselSnapshot.mockImplementation(
      () =>
        new Promise((resolve) => {
          refreshResolvers.push(resolve);
        })
    );
    const container = document.createElement("div");
    document.body.append(container);
    root = createRoot(container);
    const controller: AssignmentController = {
      assign: () => undefined,
    };

    await act(async () => {
      root?.render(assignmentView(controller, snapshot));
      await Promise.resolve();
    });
    await act(async () => {
      controller.assign([freshVessel]);
      await Promise.resolve();
    });
    await act(async () => {
      refreshResolvers[0]?.({
        sourceUpdatedAt: 2_000_000_001,
        vessels: [seededVessel, { ...freshVessel, name: "Fleet-refreshed B" }],
      });
      await Promise.resolve();
      await Promise.resolve();
    });
    expect(container.textContent).toContain("Fleet-refreshed B");
    expect(freshnessTimestamp(container)).toBe("2000000001");

    const fittedCount = mocks.maps[0].fitBounds.mock.calls.length;

    await act(async () => {
      controller.assign([{ ...freshVessel, name: "Schedule-rerendered B" }]);
      await Promise.resolve();
    });

    expect(container.textContent).toContain("Fleet-refreshed B");
    expect(container.textContent).not.toContain("Schedule-rerendered B");
    expect(freshnessTimestamp(container)).toBe("2000000001");
    expect(mocks.maps[0].fitBounds).toHaveBeenCalledTimes(fittedCount);
  });

  it("removes an assigned boat when its current endpoints leave the route", async () => {
    const refreshResolvers: Array<
      (value: { sourceUpdatedAt: number; vessels: Vessel[] }) => void
    > = [];
    mocks.getVesselSnapshot.mockImplementation(
      () =>
        new Promise((resolve) => {
          refreshResolvers.push(resolve);
        })
    );
    const container = document.createElement("div");
    document.body.append(container);
    root = createRoot(container);
    const controller: AssignmentController = {
      assign: () => undefined,
    };

    await act(async () => {
      root?.render(assignmentView(controller, snapshot));
      await Promise.resolve();
    });
    await act(async () => {
      controller.assign([freshVessel, replacementVessel]);
      await Promise.resolve();
    });
    expect(container.textContent).toContain(freshVessel.name);
    expect(container.textContent).toContain(replacementVessel.name);

    await act(async () => {
      refreshResolvers[0]?.({
        sourceUpdatedAt: 2_000_000_001,
        vessels: [
          { ...freshVessel, arrivingTerminalId: 7 },
          seededVessel,
          replacementVessel,
        ],
      });
      await Promise.resolve();
      await Promise.resolve();
    });

    expect(container.textContent).toContain(replacementVessel.name);
    expect(container.textContent).not.toContain(freshVessel.name);
    expect(freshnessTimestamp(container)).toBe("2000000001");
  });

  it("does not expose a snapshot timestamp on a mismatched route", async () => {
    mocks.getVesselSnapshot.mockReturnValue(new Promise(() => undefined));
    const container = document.createElement("div");
    document.body.append(container);
    root = createRoot(container);

    await act(async () => {
      root?.render(view(snapshot, "/clinton/map"));
      await Promise.resolve();
    });

    expect(freshnessTimestamp(container)).toBeNull();
  });

  it("accepts a terminal map snapshot when the browser supplies its default mate", async () => {
    mocks.getVesselSnapshot.mockReturnValue(new Promise(() => undefined));
    const terminalSnapshot = {
      ...snapshot,
      canonicalPath: "/clinton/map",
      normalizedUrl: { path: "/clinton/map", query: {} },
      routeId: "terminal-map",
      routeParams: { terminalSlug: "clinton" },
    } as PublicSsrSnapshot;
    const container = document.createElement("div");
    document.body.append(container);
    root = createRoot(container);

    await act(async () => {
      root?.render(view(terminalSnapshot, "/clinton/map"));
      await Promise.resolve();
    });

    expect(freshnessTimestamp(container)).toBe(seededFreshnessTimestamp);
  });

  it("polls a new route without waiting for the previous route request", async () => {
    const refreshResolvers: Array<
      (value: { sourceUpdatedAt: number; vessels: Vessel[] }) => void
    > = [];
    mocks.getVesselSnapshot.mockImplementation(
      () =>
        new Promise((resolve) => {
          refreshResolvers.push(resolve);
        })
    );
    const container = document.createElement("div");
    document.body.append(container);
    root = createRoot(container);
    const controller: NavigationController = {
      navigate: () => undefined,
    };

    await act(async () => {
      root?.render(navigableView(controller));
      await Promise.resolve();
      await Promise.resolve();
    });
    expect(container.textContent).toContain(seededVessel.name);
    expect(freshnessTimestamp(container)).toBe(seededFreshnessTimestamp);

    await act(async () => {
      controller.navigate();
      await Promise.resolve();
      await Promise.resolve();
    });

    expect(container.textContent).toContain(sanJuanFleet[0].name);
    expect(container.textContent).not.toContain(seededVessel.name);
    expect(freshnessTimestamp(container)).toBeNull();
    expect(mocks.getVesselSnapshot).toHaveBeenCalledTimes(2);

    await act(async () => {
      refreshResolvers[1]({
        sourceUpdatedAt: 2_000_000_002,
        vessels: [sanJuanFleet[0], sanJuanFleet[1], seededVessel],
      });
    });
    expect(container.textContent).toContain(sanJuanFleet[1].name);
    expect(container.textContent).not.toContain(seededVessel.name);
    expect(freshnessTimestamp(container)).toBe("2000000002");

    // discard the previous visit even if its fleet includes the new route
    await act(async () => {
      refreshResolvers[0]({
        sourceUpdatedAt: 2_000_000_001,
        vessels: [seededVessel, { ...sanJuanFleet[0], name: "Old Yakima" }],
      });
    });
    expect(container.textContent).toContain(sanJuanFleet[1].name);
    expect(container.textContent).not.toContain("Old Yakima");
    expect(freshnessTimestamp(container)).toBe("2000000002");
  });

  it("synchronously discards prior vessel content and freshness on query navigation", async () => {
    mocks.getVesselSnapshot.mockReturnValue(new Promise(() => undefined));
    const container = document.createElement("div");
    document.body.append(container);
    root = createRoot(container);
    const controller: NavigationController = {
      navigate: () => undefined,
    };

    await act(async () => {
      root?.render(queryNavigableView(controller));
      await Promise.resolve();
      await Promise.resolve();
    });
    expect(container.textContent).toContain(seededVessel.name);
    expect(freshnessTimestamp(container)).toBe(seededFreshnessTimestamp);

    await act(async () => {
      controller.navigate();
      await Promise.resolve();
    });

    expect(container.textContent).not.toContain(seededVessel.name);
    expect(freshnessTimestamp(container)).toBeNull();
  });
});
