/* eslint-disable require-await -- fixture services implement async production interfaces. */
import { createHash } from "node:crypto";
import fs from "node:fs";
import https, { type Server } from "node:https";
import path from "node:path";

import {
  json,
  type RequestHandler,
  Router,
  static as serveStatic,
} from "express";
import { type Bulletin, Level } from "shared/contracts/bulletins";
import type { FareDefaultRate, FareFreshness } from "shared/contracts/fares";
import type { Route } from "shared/contracts/routes";
import type { PublicSsrRendererArtifact } from "shared/contracts/ssrRenderer";
import type { Terminal } from "shared/contracts/terminals";
import routeCatalog from "shared/data/route-terminal-ids.json";
import terminalCatalog from "shared/data/terminals.json";
import { getRecommendationServiceDate } from "shared/lib/sailingRecommendationRevision";
import { getCanonicalRouteBasePath } from "shared/lib/ssrRouteMatch";

import { createStaticRouter } from "../../server/controllers/static";
import { createApp } from "../../server/server";
import { SsrArtifacts } from "../../server/ssr/artifacts";
import { createSsrConfig } from "../../server/ssr/config";
import { SsrDocumentCache } from "../../server/ssr/documentCache";
import {
  createSsrDocumentRuntime,
  type SsrRuntimeFill,
  type SsrTelemetryEvent,
} from "../../server/ssr/documentRuntime";
import {
  createPublicSsrCanonicalResolver,
  createPublicSsrSnapshotLoader,
  type PublicSsrSnapshotServices,
} from "../../server/ssr/publicSnapshot";

const port = Number(process.env.PORT ?? "4177");
const distributionDirectory = path.resolve(__dirname, "..");
const certificateDirectory = path.resolve(
  distributionDirectory,
  "..",
  "tests/e2e/certs"
);
const clientDirectory = path.join(distributionDirectory, "client");
const rendererPath = path.join(
  distributionDirectory,
  "ssr",
  "entry-server.mjs"
);
const artifacts = new SsrArtifacts({ clientDirectory, rendererPath });

type ScheduleWaitFixture = {
  departingId: string;
  arrivingId: string;
  reportName: string;
  variant: "one-hour" | "half-hour" | "mixed" | "description";
};

type FixtureState = {
  alertFixture: "mate-only" | "duplicate" | "html-only" | "one-boat" | null;
  adEnabled: boolean;
  adHeadline: string;
  advanceAfterLoadTo: string | null;
  cacheEnabled: boolean;
  clock: Date;
  documentsEnabled: boolean;
  failLoads: number;
  failRenders: number;
  fills: number;
  maintenanceEnabled: boolean;
  pastSailings: boolean;
  refreshVersion: number;
  requests: number;
  scheduleWait: ScheduleWaitFixture | null;
  telemetry: SsrTelemetryEvent[];
};

const initialClock = "2026-07-29T09:59:59.000Z";
const state: FixtureState = {
  alertFixture: null,
  adEnabled: true,
  adHeadline: "Fixture dockside coffee",
  advanceAfterLoadTo: null,
  cacheEnabled: process.env.SSR_DOCUMENT_CACHE_ENABLED !== "false",
  clock: new Date(initialClock),
  documentsEnabled: process.env.SSR_DOCUMENTS_ENABLED !== "false",
  failLoads: 0,
  failRenders: 0,
  fills: 0,
  maintenanceEnabled: false,
  pastSailings: false,
  refreshVersion: 1,
  requests: 0,
  scheduleWait: null,
  telemetry: [],
};

const identity = (id: string, name: string) => ({
  abbreviation: name.slice(0, 3).toUpperCase(),
  id,
  name,
});

// use canonical terminal names for the expanded route fixtures
const fixtureTerminalName = (terminalId: string): string =>
  terminalCatalog[terminalId as keyof typeof terminalCatalog].name;

// share one directional report across both enclosing feeds
// prettier-ignore
const scheduleWaitBulletins = (terminalId: string): Bulletin[] | undefined => {
  const fixture = state.scheduleWait;
  // publish the report in the two selected feeds
  if (
    !fixture ||
    (terminalId !== fixture.departingId && terminalId !== fixture.arrivingId)
  ) {
    return undefined;
  }
  const { reportName, variant } = fixture;
  const sourceTime = Date.parse("2026-07-29T18:30:00.000Z") / 1000;
  const statusAmount = variant === "half-hour" ? "One 1/2 Hour" : "One Hour";
  const description = `A 60 Minute Wait is reported at ${reportName} for vehicle traffic.`;
  // include service instructions alongside the original mukilteo report
  const rampInstructions =
    fixture.departingId === "14" && variant === "one-hour"
      ? " Wait for the attendant’s signal before using the north ramp. " +
        "Please wait for vehicles to clear the north ramp before boarding."
      : "";
  const statusReport = {
    title: `${reportName} Terminal Status - ${statusAmount} Wait for Drivers`,
    bodyText: `A vehicle wait of several minutes is reported at ${reportName} near the fixture tollbooth.${rampInstructions}`
  };
  const descriptionReports = {
    mixed: {
      title: `${reportName} overhead passenger loading unavailable`,
      bodyText: `Use the north ramp for accessible boarding. ${description}`
    },
    description: {
      title: "Vehicle wait report",
      bodyText: description
    }
  };
  const report =
    variant === "mixed" || variant === "description"
      ? descriptionReports[variant]
      : statusReport;
  // order source reports newest first with each copy's enclosing terminal id
  return [
    report,
    {
      title: "Accessibility shuttle advisory",
      bodyText: `Expect a 20 Minute Wait for the accessibility shuttle at ${reportName} Terminal.`
    },
    {
      title: "Dock lighting work",
      bodyText: "Follow the marked pedestrian walkway."
    },
    {
      title: `60 Minute Wait for Drivers boarding the ferry to ${fixtureTerminalName(fixture.arrivingId)}`,
      bodyText: ""
    },
    {
      title: "Vehicle wait of several minutes",
      bodyText: ""
    }
  ].map(({ title, bodyText }, index) => ({
    title,
    bodyText,
    bodyHTML: bodyText ? `<p>${bodyText}</p>` : "",
    date: sourceTime - index * 60,
    level: index === 0 ? Level.HIGH : Level.INFO,
    routePrefix: "All",
    terminalId
  }));
};

// share synthetic schedule attributes across default and catalog routes
// prettier-ignore
const fixtureRoute = (
  id: string,
  name: string,
  terminalIds: string[]
): Route => ({
  abbreviation: "FIX",
  averageVehicleCapacity: 100,
  crossingTime: 35,
  date: "2026-07-29",
  description: `${name} fixture route`,
  id,
  terminalIds
});

// publish selected route edge cases through both real snapshot and browser services
const routeAlertBulletins = (terminalId: string): Bulletin[] | undefined => {
  // leave all other fixture routes and scenarios unchanged
  if (!state.alertFixture || !["7", "3"].includes(terminalId)) {
    return undefined;
  }
  const notice = {
    bodyHTML: "",
    bodyText: "Use another route.",
    date: Date.parse("2026-07-29T18:30:00.000Z") / 1000,
    level: Level.HIGH,
    routePrefix: "All",
    terminalId,
    title: "Bainbridge terminal closed"
  };
  // recover an old serialized bulletin with html as its only body
  if (state.alertFixture === "html-only") {
    return terminalId === "7"
      ? [
          {
            ...notice,
            level: Level.INFO,
            title: "Adjusted schedule",
            bodyText: "",
            bodyHTML:
              "<p>The 4:10 p.m. sai<strong>ling</strong>&#10is canceled.</p>"
          }
        ]
      : [];
  }
  // retain enough body context to recover an old stripped boat count
  if (state.alertFixture === "one-boat") {
    return terminalId === "7"
      ? [
          {
            ...notice,
            title: "boat service today",
            bodyText:
              "The route will operate on a one-boat sailing schedule. The #2 vessel sailings are canceled."
          }
        ]
      : [];
  }
  // keep departure empty unless duplicate copies are requested
  if (terminalId === "7") {
    return state.alertFixture === "duplicate"
      ? [{ ...notice, date: notice.date - 60 }]
      : [];
  }
  return [notice];
};

// build a deterministic terminal for the selected fixture route
const makeTerminal = (
  id: string,
  name: string,
  mateIds: readonly string[],
  options: { camera?: boolean; routeId?: string } = {}
): Terminal =>
  ({
    abbreviation: name.slice(0, 3).toUpperCase(),
    bulletins: routeAlertBulletins(id) ?? scheduleWaitBulletins(id) ?? [
      {
        bodyHTML: "<p>Fixture terminal notice</p>",
        bodyText: "Fixture terminal notice",
        date: 1_775_000_000,
        level: "info",
        routePrefix: "fixture",
        terminalId: id,
        title: "Fixture service alert",
      },
    ],
    cameras: options.camera
      ? [
          {
            carCapacity: 20,
            carsToBoat: 5,
            id: `camera-${id}`,
            image: {
              height: 360,
              url: "/static/images/social.png",
              width: 640,
            },
            isActive: true,
            location: { latitude: 47.6, longitude: -122.3 },
            orderFromTerminal: 1,
            owner: null,
            terminalId: id,
            title: `${name} holding area`,
          },
        ]
      : [],
    hasElevator: true,
    hasFood: true,
    hasOverheadLoading: false,
    hasRestroom: true,
    hasWaitingRoom: true,
    id,
    info: {
      parking: "<p>Fixture parking &amp; connections</p>",
      ada: "Accessible boarding assistance",
      security: "<p>Fixture terminal security guidance</p>",
    },
    location: {
      address: {
        city: name,
        line1: "1 Ferry Dock",
        state: "WA",
        zip: "98101",
      },
      latitude: 47.6,
      longitude: -122.3,
      // exercise malformed upstream map destinations
      link: id === "7" ? "https://maps.example/terminal</p>" : undefined,
    },
    mates: mateIds.map((mateId) =>
      identity(mateId, fixtureTerminalName(mateId))
    ),
    name,
    popularity: 1,
    routes: {
      [options.routeId ?? (id === "3" || id === "7" ? "5" : "7")]: fixtureRoute(
        options.routeId ?? (id === "3" || id === "7" ? "5" : "7"),
        name,
        [id, ...mateIds]
      ),
    },
    terminalUrl: "https://wsdot.wa.gov/ferries",
    vesselWatchUrl: "https://wsdot.wa.gov/ferries/vesselwatch",
    waitTimes: [
      {
        title: "Vehicle wait",
        description: "<p>One sailing wait</p>",
        time: 1785315600,
      },
    ],
  }) as Terminal;

// include the reported search and startup paths in the local corpus
const defaultTerminals = (): Record<string, Terminal> => ({
  "1": makeTerminal("1", "Anacortes", ["10"], { routeId: "9" }),
  "3": makeTerminal("3", "Bainbridge", ["7"]),
  "4": makeTerminal("4", "Bremerton", ["7"], { routeId: "3" }),
  "5": makeTerminal("5", "Clinton", ["14"], { camera: true }),
  "7": makeTerminal(
    "7",
    state.refreshVersion > 1 ? "Seattle refreshed" : "Seattle",
    ["3"],
    { camera: true }
  ),
  "8": makeTerminal("8", "Edmonds", ["12"], { routeId: "6" }),
  "9": makeTerminal("9", "Fauntleroy", ["20", "22"], { routeId: "13" }),
  "10": makeTerminal("10", "San Juan", ["1", "15"], { routeId: "9" }),
  "11": makeTerminal("11", "Coupeville", ["17"], { routeId: "8" }),
  "12": makeTerminal("12", "Kingston", ["8"], { routeId: "6" }),
  "14": makeTerminal("14", "Mukilteo", ["5"], { camera: true }),
  "15": makeTerminal("15", "Orcas", ["1", "10"], { routeId: "9" }),
  "17": makeTerminal("17", "Port Townsend", ["11"], { routeId: "8" }),
  "20": makeTerminal("20", "Southworth", ["9"], { routeId: "13" }),
  "22": makeTerminal("22", "Vashon", ["9"], { routeId: "14" }),
});

// expand only the selected route family to its canonical topology
// prettier-ignore
const terminals = (): Record<string, Terminal> => {
  const result = defaultTerminals();
  const fixture = state.scheduleWait;
  // keep the smaller corpus for unrelated artifact tests
  if (!fixture) {
    return result;
  }
  const { departingId, arrivingId } = fixture;
  const routes = Object.entries(routeCatalog);
  const relatedIds = new Set(
    routes
      .filter(([, { terminalIds }]) =>
        terminalIds.includes(departingId) || terminalIds.includes(arrivingId)
      )
      .flatMap(([, { terminalIds }]) => terminalIds)
  );
  // add each nearby terminal with the catalog's routes and mate choices
  for (const id of relatedIds) {
    const servingRoutes = routes.filter(([, { terminalIds }]) =>
      terminalIds.includes(id)
    );
    const distinctIds = new Set(
      servingRoutes.flatMap(([, { terminalIds }]) => terminalIds)
    );
    distinctIds.delete(id);
    const mateIds = [...distinctIds];
    const terminal =
      result[id] ?? makeTerminal(id, fixtureTerminalName(id), mateIds);
    result[id] = {
      ...terminal,
      mates: mateIds.map((mateId) =>
        identity(mateId, fixtureTerminalName(mateId))
      ),
      routes: Object.fromEntries(
        servingRoutes.map(([routeId, { terminalIds }]) => [
          routeId,
          fixtureRoute(routeId, terminal.name, terminalIds)
        ])
      )
    } as Terminal;
  }
  return result;
};

// build public schedule facts with optional completed history
const schedule = (departingId: string, arrivingId: string, date: string) => {
  const sourceTime = Math.floor(state.clock.getTime() / 1000);
  const departureTime = sourceTime + 3_600 + state.refreshVersion * 60;
  const result = {
    schedule: {
      date,
      key: `${departingId}-${arrivingId}-${date}`,
      mateId: arrivingId,
      slots: [
        {
          arrivalTime: departureTime + 2100,
          weather: {
            temperatureC: 20,
            highTemperatureC: 23,
            windSpeedKmh: 12,
            windGustKmh: 18,
            precipitationMm: 0.5,
            cloudCoverPercent: 30,
          },
          tide: {
            stationId: "9447130",
            waterLevelM: 1.5,
            arrivalWaterLevelM: 1.2,
            lowestWaterLevelM: 1.1,
          },
          allowsPassengers: true,
          allowsVehicles: true,
          crossing: {
            arrivalId: arrivingId,
            departureDelta: 0,
            departureId: departingId,
            departureTime,
            driveUpCapacity: 77 - state.refreshVersion,
            hasDriveUp: true,
            hasReservations: false,
            isCancelled: false,
            reservableCapacity: 0,
            totalCapacity: 100,
            vesselId: "fixture-vessel",
            vesselName: "Fixture Ferry",
          },
          estimate: {
            confidence: "high",
            fullProbability: 0.1,
            fullRisk: "low",
            sampleSize: 42,
            source: "blended",
            factors: [
              {
                label: "Commute",
                detail: "Fixture afternoon demand",
                impact: "higher",
              },
            ],
            driveUpCapacity: 77 - state.refreshVersion,
            reservableCapacity: null,
          },
          hasPassed: false,
          mateId: arrivingId,
          time: departureTime,
          vessel: {
            abbreviation: "FIX",
            beam: "75",
            classId: "fixture",
            hasCarDeckRestroom: true,
            hasElevator: true,
            hasGalley: false,
            hasRestroom: true,
            hasWiFi: true,
            horsepower: 1,
            id: "fixture-vessel",
            inMaintenance: false,
            inService: true,
            info: {},
            isAdaAccessible: true,
            maxClearance: 15,
            name: "Fixture Ferry",
            passengerCapacity: 1_000,
            speed: 12,
            tallVehicleCapacity: 10,
            vehicleCapacity: 100,
            vesselWatchUrl: "",
            weight: 1,
            yearBuilt: 2000,
            yearRebuilt: 2000,
          },
          wuid: `fixture-${state.refreshVersion}`,
        },
      ],
      sourceUpdatedAt: sourceTime,
      terminalId: departingId,
      validRange: null,
    },
    status: "available" as const,
    timestamp: sourceTime,
  };
  // add history only to the selected current service date
  if (state.pastSailings && date === getRecommendationServiceDate(sourceTime)) {
    const template = result.schedule.slots[0];
    result.schedule.slots.unshift(
      ...[12_600, 10_800, 9_000, 7_200, 5_400, 3_600].map((offset, index) => {
        // retain complete source facts for each completed sailing
        const time = sourceTime - offset;
        const departureDelta = index === 2 ? 7 * 60 : 0;
        return {
          ...template,
          arrivalTime: time + departureDelta + 2_100,
          crossing: {
            ...template.crossing,
            departureDelta,
            departureTime: time + departureDelta,
            driveUpCapacity: index === 3 ? 0 : 50,
          },
          hasPassed: true,
          time,
          wuid: `fixture-past-${offset}`,
        };
      })
    );
  }
  return result;
};

// observe one public fixture creative without issuing measurement tokens
const fixtureAdState = (placementKey: string) => {
  const creative = state.adEnabled
    ? {
        campaignId: "5ed338e9-acbb-4cca-9380-1a923bfca5c8",
        advertiserName: "Fixture Coffee",
        headline: state.adHeadline,
        body: "Coffee by the dock.",
        placementKey,
        targetUrl: "https://example.com/coffee",
      }
    : null;
  return {
    placementKey,
    creative,
    fingerprint: createHash("sha256")
      .update(
        JSON.stringify([
          placementKey,
          creative?.campaignId ?? null,
          creative?.advertiserName ?? null,
          creative?.headline ?? null,
          creative?.body ?? null,
          creative?.placementKey ?? null,
          creative?.targetUrl ?? null,
        ])
      )
      .digest("hex"),
  };
};

// attach the fixed source clock to each anonymous fare fixture
const fixtureFareFreshness = (): FareFreshness => ({
  fetchedAt: Math.floor(state.clock.getTime() / 1000),
  policyVersion: "fixture",
  sourceCacheFlushDate: "fixture",
  validFrom: "2026-01-01",
  validThrough: "2026-12-31",
});

// publish explicit fixture amounts rather than infer totals from catalog rows
const fixtureFareRate = (amount: number): FareDefaultRate => ({
  amount,
  freshness: fixtureFareFreshness(),
  state: "current",
});

const services: PublicSsrSnapshotServices = {
  getAdCreative: async (placementKey) => fixtureAdState(placementKey).creative,
  getCameraFrames: async (cameraIds) => ({
    frames: Object.fromEntries(
      cameraIds.map((cameraId) => [
        cameraId,
        {
          cameraId,
          checkedAt: Math.floor(state.clock.getTime() / 1000),
          error: null,
          frameToken: `fixture-${state.refreshVersion}`,
          frameUpdatedAt: Math.floor(state.clock.getTime() / 1000) - 120,
          imageUrl: "/static/images/social.png",
          isStale: false,
        },
      ])
    ),
    sourceUpdatedAt: Math.floor(state.clock.getTime() / 1000) - 120,
  }),
  getContent: async () => ({
    announcements: [
      {
        body: `Fixture public update ${state.refreshVersion}`,
        id: "fixture-notice",
        title: "Fixture service update",
      },
    ],
    // prettier-ignore
    maintenance: {
      enabled: state.maintenanceEnabled,
      message: state.maintenanceEnabled ? "Fixture maintenance notice" : ""
    },
    crawlerPolicy: { aiCrawlers: "allow", disallowPaths: [] },
    leaderboardIndexingEnabled: true,
    leaderboardSharingEnabled: true,
  }),
  getFareCatalog: async (request) => ({
    defaultRates: {
      passenger: {
        oneWay: fixtureFareRate(
          request.departingTerminalId === "3"
            ? 0
            : request.tripDate === "2026-08-01"
              ? 10.35
              : 9.85
        ),
        roundTrip: fixtureFareRate(
          request.tripDate === "2026-08-01" ? 10.35 : 9.85
        ),
      },
      standardVehicle: {
        oneWay: fixtureFareRate(request.tripDate === "2026-08-01" ? 24 : 22.25),
        roundTrip: fixtureFareRate(
          request.tripDate === "2026-08-01" ? 48 : 44.5
        ),
      },
    },
    catalog: {
      collectionDescription: "Fixture fare collection",
      fares: [
        {
          amount: 9.85,
          category: "Passenger",
          directionIndependent: false,
          id: 1,
          label: "Adult passenger",
        },
        {
          amount: 22.25,
          category: "Vehicle",
          directionIndependent: true,
          id: 2,
          label: "Standard vehicle and driver",
        },
      ],
      freshness: fixtureFareFreshness(),
      kind: "catalog",
      request: { ...request, roundTrip: true },
    },
    kind: "catalog",
  }),
  getLeaderboard: async ({ entityId, period }) => ({
    entityId,
    period,
    ranks: [
      { label: "Fixture rider", rank: 1, score: 42, supporterBadge: true },
    ],
  }),
  getPublicLeaderboardsEnabled: async () => true,
  getSchedule: async ({ arrivingId, date, departingId }) =>
    schedule(departingId, arrivingId, date),
  getTerminals: async () => terminals(),
  getVessels: async () => ({
    "fixture-vessel": {
      abbreviation: "FIX",
      heading: 90,
      id: "fixture-vessel",
      inMaintenance: false,
      inService: true,
      isAtDock: false,
      location: { latitude: 47.61, longitude: -122.31 },
      name: "Fixture Ferry",
      speed: 12,
    },
  }),
  getWsfStatus: async () => ({ coreReady: true, offline: false }),
};

let runtime: Awaited<ReturnType<typeof makeRuntime>>;
const startupConfig = {
  cacheEnabled: state.cacheEnabled,
  documentsEnabled: state.documentsEnabled,
};

const makeRuntime = async () => {
  const [baseRenderer, template] = await Promise.all([
    artifacts.getRenderer(),
    artifacts.getTemplate(),
  ]);
  const renderer: PublicSsrRendererArtifact = {
    ...baseRenderer,
    async renderPublicSsrDocument(input) {
      if (state.failRenders > 0) {
        state.failRenders -= 1;
        throw new Error("fixture-render-failure");
      }
      return baseRenderer.renderPublicSsrDocument(input);
    },
  };
  const snapshotLoader = createPublicSsrSnapshotLoader({ services });
  return createSsrDocumentRuntime({
    cache: new SsrDocumentCache<SsrRuntimeFill>(),
    clock: () => new Date(state.clock),
    config: createSsrConfig({
      SSR_DOCUMENT_CACHE_ENABLED: String(state.cacheEnabled),
      SSR_DOCUMENTS_ENABLED: String(state.documentsEnabled),
    }),
    contentRevision: () => "fixture-content",
    resolveAdServingState: async (placementKey) => fixtureAdState(placementKey),
    load: async (input) => {
      state.fills += 1;
      if (state.failLoads > 0) {
        state.failLoads -= 1;
        throw new Error("fixture-load-failure");
      }
      const result = await snapshotLoader(input);
      if (state.advanceAfterLoadTo) {
        state.clock = new Date(state.advanceAfterLoadTo);
      }
      return result;
    },
    release: () => ({
      publishedAt: "2026-07-29T00:00:00.000Z",
      version: "fixture-release",
    }),
    renderer,
    resolve: createPublicSsrCanonicalResolver({
      getTerminals: services.getTerminals,
    }),
    telemetry: (event) => state.telemetry.push(event),
    template,
  });
};

const fixtureRouter = Router();
fixtureRouter.use(json());
// serve the dedicated production-component browser fixture
fixtureRouter.use(
  "/__automatic__",
  serveStatic(path.join(distributionDirectory, "e2e/automatic-checkins"))
);
fixtureRouter.get("/__fixture__/health", (_request, response) =>
  response.json({ ok: true })
);
fixtureRouter.get("/__fixture__/state", (_request, response) =>
  response.json({ ...state, clock: state.clock.toISOString() })
);
fixtureRouter.post("/__fixture__/reset", async (_request, response) => {
  Object.assign(state, {
    alertFixture: null,
    adEnabled: true,
    adHeadline: "Fixture dockside coffee",
    advanceAfterLoadTo: null,
    cacheEnabled: startupConfig.cacheEnabled,
    clock: new Date(initialClock),
    documentsEnabled: startupConfig.documentsEnabled,
    failLoads: 0,
    failRenders: 0,
    fills: 0,
    maintenanceEnabled: false,
    pastSailings: false,
    refreshVersion: 1,
    requests: 0,
    scheduleWait: null,
    telemetry: [],
  });
  runtime = await makeRuntime();
  response.json({ ok: true });
});
fixtureRouter.post("/__fixture__/control", async (request, response) => {
  const input = request.body as Partial<{
    alertFixture: FixtureState["alertFixture"];
    adEnabled: boolean;
    adHeadline: string;
    advanceAfterLoadTo: string | null;
    clock: string;
    failLoads: number;
    failRenders: number;
    maintenanceEnabled: boolean;
    pastSailings: boolean;
    refreshVersion: number;
    scheduleWait: ScheduleWaitFixture;
  }>;
  // restrict alert fixtures to named public serving scenarios
  if (["mate-only", "duplicate", "html-only", "one-boat"].includes(input.alertFixture ?? "")) {
    state.alertFixture = input.alertFixture ?? null;
  }
  // mutate only public fixture serving controls
  if (typeof input.adEnabled === "boolean") {
    state.adEnabled = input.adEnabled;
  }
  // opt into maintenance and directional wait notices independently
  if (typeof input.maintenanceEnabled === "boolean") {
    state.maintenanceEnabled = input.maintenanceEnabled;
  }
  const waitFixture = input.scheduleWait;
  // accept wait fixtures for canonical route pairs
  if (
    waitFixture &&
    typeof waitFixture.departingId === "string" &&
    typeof waitFixture.arrivingId === "string" &&
    typeof waitFixture.reportName === "string" &&
    waitFixture.reportName.trim() &&
    ["one-hour", "half-hour", "mixed", "description"].includes(
      waitFixture.variant
    ) &&
    getCanonicalRouteBasePath(waitFixture.departingId, waitFixture.arrivingId)
  ) {
    state.scheduleWait = waitFixture;
  }
  // opt into compact-history browser coverage
  if (typeof input.pastSailings === "boolean") {
    state.pastSailings = input.pastSailings;
  }
  if (typeof input.adHeadline === "string") {
    state.adHeadline = input.adHeadline;
  }
  if (typeof input.clock === "string") {
    state.clock = new Date(input.clock);
  }
  if (input.advanceAfterLoadTo !== undefined) {
    state.advanceAfterLoadTo = input.advanceAfterLoadTo;
  }
  if (input.failLoads !== undefined) {
    state.failLoads = input.failLoads;
  }
  if (input.failRenders !== undefined) {
    state.failRenders = input.failRenders;
  }
  if (input.refreshVersion !== undefined) {
    state.refreshVersion = input.refreshVersion;
  }
  response.json({ ok: true });
});
const apiRouter = Router();
// keep browser hydration aligned with the public leaderboard fixture
apiRouter.get("/features", (_request, response) =>
  response.json({ leaderboardsEnabled: true })
);
// keep polled camera metadata aligned with the initial snapshot
apiRouter.get("/cameras/frames", async (request, response) => {
  const cameraIds = String(request.query.ids ?? "")
    .split(",")
    .filter(Boolean);
  response.json({
    body: await services.getCameraFrames(cameraIds),
    wsfStatus: { coreReady: true, offline: false },
  });
});
apiRouter.all("/schedule/:departing/:arriving/:date", (request, response) => {
  const { arriving, date, departing } = request.params;
  response.json({
    body: schedule(departing, arriving, date),
    wsfStatus: { coreReady: true, offline: false },
  });
});
apiRouter.get("/terminals", (_request, response) =>
  response.json({
    body: terminals(),
    wsfStatus: { coreReady: true, offline: false },
  })
);
apiRouter.get("/terminals/:id", (request, response) =>
  response.json({
    body: terminals()[request.params.id],
    wsfStatus: { coreReady: true, offline: false },
  })
);
apiRouter.use((_request, response) => {
  response.set({
    "Cache-Control": "no-store",
    "X-Robots-Tag": "noindex, noarchive",
  });
  response.status(404).json({
    body: { error: "api_not_found" },
    wsfStatus: { coreReady: true, offline: false },
  });
});
const noRateLimit: RequestHandler = (_request, _response, next) => next();
const fixturePolicyRouter = Router();
fixturePolicyRouter.get("/sitemap.xml", (_request, response) =>
  response
    .type("text/xml")
    .send(
      '<?xml version="1.0" encoding="UTF-8"?><urlset xmlns="http://www.sitemaps.org/schemas/sitemap/0.9"><url><loc>https://ferry.fyi/</loc></url></urlset>'
    )
);
const staticRouter = createStaticRouter(clientDirectory, {
  browserDependencies: {
    documentRuntime: async (url) => {
      state.requests += 1;
      return runtime(url);
    },
  },
  rateLimiter: noRateLimit,
});
const fixtureApp = createApp({
  apiHandler: apiRouter,
  publicMiddleware: fixturePolicyRouter,
  staticHandler: staticRouter,
  webMiddleware: fixtureRouter,
});

let server: Server | undefined;
const start = async () => {
  runtime = await makeRuntime();
  server = https
    .createServer(
      {
        cert: fs.readFileSync(path.join(certificateDirectory, "ferry-fyi.crt")),
        key: fs.readFileSync(path.join(certificateDirectory, "ferry-fyi.key")),
      },
      fixtureApp
    )
    .listen(port, "127.0.0.1");
};

const stop = () => server?.close();
process.once("SIGINT", stop);
process.once("SIGTERM", stop);
start().catch((error: unknown) => {
  console.error(error);
  process.exitCode = 1;
});
