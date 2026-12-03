import express from "express";
import request from "supertest";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

import type { Terminal } from "../../shared/contracts/terminals";
import type { Vessel } from "../../shared/contracts/vessels";

// replace only the data and upstream work behind the actual routers
const ports = vi.hoisted(() => ({
  getCachedPublicSchedule: vi.fn(),
  getPublicBulletinFreshness: vi.fn(),
  getPublicCameraFrames: vi.fn(),
  getPublicSchedule: vi.fn(),
  getPublicTerminal: vi.fn(),
  getPublicTerminals: vi.fn(),
  getPublicVessel: vi.fn(),
  getPublicVesselSnapshot: vi.fn(),
  getPublicVessels: vi.fn(),
  refreshPublicBulletins: vi.fn(),
  updateVesselStatus: vi.fn(),
}));

// keep fixtures detached from models and provider transport
vi.mock("~/services/public/bulletins", () => ports);
vi.mock("~/services/public/cameras", () => ports);
vi.mock("~/services/public/schedules", () => ports);
vi.mock("~/services/public/terminals", () => ports);
vi.mock("~/services/public/vessels", () => ports);
vi.mock("~/lib/wsf/updateVessels", () => ports);
vi.mock("~/lib/wsf/date", () => ({ toWsfDate: () => "2026-07-15" }));
vi.mock("~/lib/wsf/api", () => ({
  getWsfStatus: () => ({ coreReady: true, offline: false, warming: false }),
}));

import { cameraRouter } from "../../server/controllers/api/cameras";
import { scheduleRouter } from "../../server/controllers/api/schedule";
import { terminalRouter } from "../../server/controllers/api/terminals";
import { vesselRouter } from "../../server/controllers/api/vessels";
import { wrapApiResponse } from "../../server/lib/httpApiPolicy";
import { httpCachePolicy } from "../../server/lib/httpCachePolicy";

const terminal = {
  abbreviation: "TT",
  bulletins: [],
  cameras: [],
  hasElevator: false,
  hasFood: false,
  hasOverheadLoading: false,
  hasRestroom: true,
  hasWaitingRoom: true,
  id: "7",
  info: {},
  location: { address: {}, latitude: 47, longitude: -122 },
  name: "Test Terminal",
  popularity: 0,
  waitTimes: [],
} satisfies Terminal;

const vessel = {
  abbreviation: "FV",
  beam: "80 ft",
  classId: "fixture",
  hasCarDeckRestroom: false,
  hasElevator: false,
  hasGalley: false,
  hasRestroom: true,
  hasWiFi: false,
  horsepower: 8_000,
  id: "8",
  inMaintenance: false,
  info: {},
  inService: true,
  isAdaAccessible: true,
  maxClearance: 12,
  name: "Fixture Vessel",
  passengerCapacity: 500,
  speed: 15,
  tallVehicleCapacity: 15,
  vehicleCapacity: 80,
  vesselWatchUrl: "https://example.invalid/vessel",
  weight: 500,
  yearBuilt: 2010,
} satisfies Vessel;

const snapshot = { sourceUpdatedAt: 1_800_000_000, vessels: { "8": vessel } };
const wsfStatus = { coreReady: true, offline: false, warming: false };

// mount real route handlers and the shared ordinary API response boundaries
function appFor(onDispatched?: () => void): express.Express {
  const app = express();
  app.use(httpCachePolicy);
  app.use("/api", wrapApiResponse);
  app.use((_request, _response, next) => {
    next();
    // the router has run to its first await before observing admission
    onDispatched?.();
  });
  app.use("/api/cameras", cameraRouter);
  app.use("/api/schedule", scheduleRouter);
  app.use("/api/terminals", terminalRouter);
  app.use("/api/vessels", vesselRouter);
  return app;
}

// drive two actual requests into the same outstanding refresh before rejecting it
async function observeSharedFailure(
  path: string,
  refresh: ReturnType<typeof vi.fn>,
  error: string
): Promise<void> {
  const work = Promise.withResolvers<void>();
  const dispatched = Promise.withResolvers<void>();
  refresh.mockReturnValueOnce(work.promise);
  let admitted = 0;
  const app = appFor(() => {
    // settle only after both requests have joined the controlled work
    if (++admitted === 2) {
      dispatched.resolve();
    }
  });
  const clients = [
    request(app).post(path).timeout(2_000),
    request(app).post(path).timeout(2_000),
  ];
  const responses = Promise.all(clients);
  try {
    await Promise.race([dispatched.promise, responses]);
    expect(admitted).toBe(2);
    expect(refresh).toHaveBeenCalledOnce();
  } finally {
    work.reject(new Error("private provider detail"));
    await responses;
  }
  // every coalesced caller receives the same public failure and no diagnostic detail
  for (const response of await responses) {
    expect(response.status).toBe(502);
    expect(response.body).toEqual({ body: { error }, wsfStatus });
    expect(response.headers["cache-control"]).toBe("no-store");
  }
}

describe("public ferry read routes", () => {
  // each fixture starts with a clean data seam
  beforeEach(() => vi.resetAllMocks());
  // restore the real clock after evaluating the freshness boundary
  afterEach(() => vi.restoreAllMocks());

  // preserve the directory shape and ordinary caching policy
  it("returns the keyed terminal directory in a no-store envelope", async () => {
    ports.getPublicTerminals.mockResolvedValue({ "7": terminal });
    await request(appFor())
      .get("/api/terminals")
      .expect(200, { body: { "7": terminal }, wsfStatus })
      .expect("Cache-Control", "no-store");
    expect(ports.getPublicTerminal).not.toHaveBeenCalled();
  });

  // keep an unavailable warm cache distinct from a missing record
  it("distinguishes available, warming, and missing terminals", async () => {
    ports.getPublicTerminal
      .mockResolvedValueOnce({ status: "available", terminal })
      .mockResolvedValueOnce({ status: "warming" })
      .mockResolvedValueOnce({ status: "not-found" });
    const app = appFor();
    await request(app).get("/api/terminals/7").expect(200, {
      body: terminal,
      wsfStatus,
    });
    await request(app)
      .get("/api/terminals/7")
      .expect(503, {
        body: { status: "warming" },
        wsfStatus,
      });
    await request(app)
      .get("/api/terminals/missing")
      .expect(404, {
        body: { error: "resource_not_found" },
        wsfStatus,
      });
    expect(ports.getPublicTerminal.mock.calls).toEqual([
      ["7"],
      ["7"],
      ["missing"],
    ]);
  });

  // preserve the read endpoint and its inclusive sixty second freshness window
  it("reads bulletin freshness without starting work and skips a still-fresh refresh", async () => {
    vi.spyOn(Date, "now").mockReturnValue(1_800_000_000_000);
    const freshness = { sourceUpdatedAt: 1_799_999_940 };
    ports.getPublicBulletinFreshness.mockReturnValue(freshness);
    const app = appFor();
    await request(app).get("/api/terminals/bulletins/freshness").expect(200, {
      body: freshness,
      wsfStatus,
    });
    await request(app).post("/api/terminals/bulletins/refresh").expect(200, {
      body: freshness,
      wsfStatus,
    });
    expect(ports.refreshPublicBulletins).not.toHaveBeenCalled();
    expect(ports.getPublicTerminal).not.toHaveBeenCalled();
  });

  // an upstream failure must release the in-process slot
  it("shares a stale bulletin refresh and admits fresh work after failure", async () => {
    ports.getPublicBulletinFreshness.mockReturnValue({ sourceUpdatedAt: null });
    const path = "/api/terminals/bulletins/refresh";
    await observeSharedFailure(
      path,
      ports.refreshPublicBulletins,
      "Unable to refresh bulletins"
    );
    const freshness = { sourceUpdatedAt: 1_800_000_000 };
    ports.refreshPublicBulletins.mockImplementationOnce(() => {
      ports.getPublicBulletinFreshness.mockReturnValue(freshness);
      return Promise.resolve(freshness);
    });
    await request(appFor())
      .post(path)
      .expect(200, { body: freshness, wsfStatus });
    expect(ports.refreshPublicBulletins).toHaveBeenCalledTimes(2);
  });

  // preserve the snapshot shape separately from the fleet directory
  it("keeps the fleet directory separate from the coherent snapshot", async () => {
    ports.getPublicVessels.mockResolvedValue(snapshot.vessels);
    ports.getPublicVesselSnapshot.mockResolvedValue(snapshot);
    const app = appFor();
    await request(app).get("/api/vessels").expect(200, {
      body: snapshot.vessels,
      wsfStatus,
    });
    await request(app).get("/api/vessels/snapshot").expect(200, {
      body: snapshot,
      wsfStatus,
    });
    expect(ports.getPublicVessel).not.toHaveBeenCalled();
    expect(ports.updateVesselStatus).not.toHaveBeenCalled();
  });

  // retain the same explicit missing and warming states on vessel detail
  it("distinguishes available, warming, and missing vessels", async () => {
    ports.getPublicVessel
      .mockResolvedValueOnce({ status: "available", vessel })
      .mockResolvedValueOnce({ status: "warming" })
      .mockResolvedValueOnce({ status: "not-found" });
    const app = appFor();
    await request(app)
      .get("/api/vessels/8")
      .expect(200, { body: vessel, wsfStatus });
    await request(app)
      .get("/api/vessels/8")
      .expect(503, {
        body: { status: "warming" },
        wsfStatus,
      });
    await request(app)
      .get("/api/vessels/missing")
      .expect(404, {
        body: { error: "resource_not_found" },
        wsfStatus,
      });
    expect(ports.getPublicVessel.mock.calls).toEqual([
      ["8"],
      ["8"],
      ["missing"],
    ]);
  });

  // return a snapshot only after successful refresh
  it("shares an in-flight vessel refresh and admits a later successful retry", async () => {
    const path = "/api/vessels/refresh";
    await observeSharedFailure(
      path,
      ports.updateVesselStatus,
      "Unable to refresh vessel data"
    );
    expect(ports.getPublicVesselSnapshot).not.toHaveBeenCalled();
    ports.updateVesselStatus.mockResolvedValueOnce(undefined);
    ports.getPublicVesselSnapshot.mockResolvedValue(snapshot);
    await request(appFor())
      .post(path)
      .expect(200, { body: snapshot, wsfStatus });
    expect(ports.updateVesselStatus).toHaveBeenCalledTimes(2);
    expect(ports.getPublicVesselSnapshot).toHaveBeenCalledOnce();
  });

  // verify transport parsing without contacting any camera host
  it("normalizes the frame id list and returns the no-store observation envelope", async () => {
    const frameState = { frames: {}, sourceUpdatedAt: null };
    ports.getPublicCameraFrames.mockResolvedValue(frameState);
    await request(appFor())
      .get("/api/cameras/frames")
      .query({ ids: " 9172, ,9173," })
      .expect(200, { body: frameState, wsfStatus })
      .expect("Cache-Control", "no-store");
    expect(ports.getPublicCameraFrames).toHaveBeenCalledExactlyOnceWith([
      "9172",
      "9173",
    ]);
  });

  // bind the two-segment transport spelling to the service-day default
  it("uses the current ferry service day without requiring a date segment", async () => {
    const schedule = { date: "2026-07-15", slots: [] };
    ports.getPublicSchedule.mockResolvedValue({
      schedule,
      status: "available",
      timestamp: 42,
    });
    await request(appFor())
      .get("/api/schedule/7/8")
      .expect(200, {
        body: { schedule, timestamp: 42 },
        wsfStatus,
      });
    expect(ports.getPublicSchedule).toHaveBeenCalledExactlyOnceWith({
      arrivingId: "8",
      date: "2026-07-15",
      departingId: "7",
    });
  });

  // the legacy refresh spelling may read cache but may not start any work
  it("keeps both manual schedule POST paths cache-only", async () => {
    const schedule = { date: "2026-07-15", slots: [] };
    ports.getCachedPublicSchedule
      .mockReturnValueOnce({ schedule, status: "available", timestamp: 42 })
      .mockReturnValueOnce({ status: "not-found" });
    const app = appFor();
    await request(app)
      .post("/api/schedule/7/8")
      .expect(200, {
        body: { schedule, timestamp: 42 },
        wsfStatus,
      });
    await request(app)
      .post("/api/schedule/7/8/2026-07-14")
      .expect(404, {
        body: { error: "resource_not_found" },
        wsfStatus,
      });
    expect(ports.getCachedPublicSchedule.mock.calls).toEqual([
      [{ arrivingId: "8", date: "2026-07-15", departingId: "7" }],
      [{ arrivingId: "8", date: "2026-07-14", departingId: "7" }],
    ]);
    expect(ports.getPublicSchedule).not.toHaveBeenCalled();
  });
});
