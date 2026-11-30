import { beforeEach, describe, expect, it, vi } from "vitest";

const cancellationModel = vi.hoisted(() => ({
  sendCancellationNotifications: vi.fn(),
}));

const delayNotificationModel = vi.hoisted(() => ({
  sendDelayNotifications: vi.fn(),
}));

const forecastModel = vi.hoisted(() => ({
  updateEstimates: vi.fn(),
}));

const lifecycleModel = vi.hoisted(() => ({
  sendSailingLifecycleNotifications: vi.fn(),
}));

const tideRefreshModel = vi.hoisted(() => ({
  updateTideForecasts: vi.fn(),
}));

const weatherRefreshModel = vi.hoisted(() => ({
  updateWeatherForecasts: vi.fn(),
}));

const wsfApiModel = vi.hoisted(() => ({
  setWsfCoreReady: vi.fn(),
  setWsfWarming: vi.fn(),
}));

const seedModel = vi.hoisted(() => ({
  hydrateWsfSeed: vi.fn(),
}));

const cameraModel = vi.hoisted(() => ({
  updateCameras: vi.fn(),
}));

const capacityModel = vi.hoisted(() => ({
  updateCapacity: vi.fn(),
}));

const normalRouteVesselModel = vi.hoisted(() => ({
  updateNormalRouteVessels: vi.fn(),
}));

const scheduleRefreshModel = vi.hoisted(() => ({
  updateSchedules: vi.fn(),
}));

const routeModel = vi.hoisted(() => ({
  updateRoutes: vi.fn(),
}));

const terminalModel = vi.hoisted(() => ({
  updateTerminals: vi.fn(),
}));

const vesselModel = vi.hoisted(() => ({
  updateVessels: vi.fn(),
  updateVesselStatus: vi.fn(),
}));

const loggerModel = vi.hoisted(() => ({
  error: vi.fn(),
  info: vi.fn(),
}));

vi.mock("~/lib/logger", () => ({
  default: loggerModel,
}));

vi.mock("~/lib/cancellationNotifications", () => cancellationModel);

vi.mock("~/lib/delayNotifications", () => delayNotificationModel);

vi.mock("../../server/lib/forecastIsolation", () => ({
  updateEstimatesIsolated: forecastModel.updateEstimates,
}));

vi.mock("~/lib/sailingLifecycleNotifications", () => lifecycleModel);

vi.mock("~/lib/tides/updateForecasts", () => tideRefreshModel);

vi.mock("~/lib/weather/updateForecasts", () => weatherRefreshModel);

vi.mock("~/lib/wsf/api", () => wsfApiModel);

vi.mock("~/lib/wsf/seed", () => seedModel);

vi.mock("~/lib/wsf/updateCameras", () => cameraModel);

vi.mock("~/lib/wsf/updateCapacity", () => capacityModel);

vi.mock("~/lib/wsf/updateNormalRouteVessels", () => normalRouteVesselModel);

vi.mock("~/lib/wsf/updateRoutes", () => routeModel);

vi.mock("~/lib/wsf/updateSchedules", () => scheduleRefreshModel);

vi.mock("~/lib/wsf/updateTerminals", () => terminalModel);

vi.mock("~/lib/wsf/updateVessels", () => vesselModel);

const {
  initializeWsfSeed,
  updateDaily,
  updateLong,
  updateScheduleCache,
  updateShort,
  updateUserFacingStatus,
} = await import("../../server/lib/wsf");

describe("WSF refresh", () => {
  // reset mocks
  beforeEach(() => {
    vi.clearAllMocks();
    cancellationModel.sendCancellationNotifications.mockResolvedValue(
      undefined
    );
    delayNotificationModel.sendDelayNotifications.mockResolvedValue(undefined);
    lifecycleModel.sendSailingLifecycleNotifications.mockResolvedValue(
      undefined
    );
    scheduleRefreshModel.updateSchedules.mockResolvedValue(undefined);
    tideRefreshModel.updateTideForecasts.mockResolvedValue({
      recordsWritten: 0,
      skipped: false,
    });
  });

  // failure isolation
  it("starts best-effort weather refresh when estimates are skipped", async () => {
    vesselModel.updateVesselStatus.mockResolvedValue(undefined);
    capacityModel.updateCapacity.mockResolvedValue([]);
    weatherRefreshModel.updateWeatherForecasts.mockResolvedValue({
      recordsWritten: 0,
      skipped: false,
    });

    await updateShort();

    expect(weatherRefreshModel.updateWeatherForecasts).toHaveBeenCalled();
    expect(forecastModel.updateEstimates).not.toHaveBeenCalled();
  });

  // verify the independent forecast overlap and start-rate guards
  it("starts estimates without blocking short refresh and admits the next run at five minutes", async () => {
    const schedules = [{ id: "fixture-sailing" }];
    const estimate = Promise.withResolvers<void>();
    const startedAt = Date.now();
    const clock = vi.spyOn(Date, "now").mockReturnValue(startedAt);
    vesselModel.updateVesselStatus.mockResolvedValue(undefined);
    capacityModel.updateCapacity.mockResolvedValue(schedules);
    forecastModel.updateEstimates
      .mockReturnValueOnce(estimate.promise)
      .mockResolvedValueOnce(undefined);

    try {
      await updateShort();
      expect(forecastModel.updateEstimates).toHaveBeenCalledExactlyOnceWith(
        schedules
      );

      await updateShort();
      expect(forecastModel.updateEstimates).toHaveBeenCalledOnce();
      expect(loggerModel.info).toHaveBeenCalledWith(
        "Skipped estimate refresh; previous refresh is still running"
      );

      estimate.resolve();
      clock.mockReturnValue(startedAt + 299_999);
      await updateShort();
      expect(forecastModel.updateEstimates).toHaveBeenCalledOnce();
      expect(loggerModel.info).toHaveBeenCalledWith(
        "Skipped estimate refresh; recent refresh already ran"
      );

      clock.mockReturnValue(startedAt + 300_000);
      await updateShort();
      expect(forecastModel.updateEstimates).toHaveBeenCalledTimes(2);
      expect(forecastModel.updateEstimates).toHaveBeenLastCalledWith(schedules);
    } finally {
      estimate.resolve();
      clock.mockRestore();
    }
  });

  // make readiness depend on synchronous hydration
  it("marks WSF ready after seed hydration and never on hydrate failure", () => {
    const failure = new Error("fixture seed failure");
    // assert readiness is unpublished when hydration starts
    seedModel.hydrateWsfSeed.mockImplementationOnce(() => {
      expect(wsfApiModel.setWsfCoreReady).not.toHaveBeenCalled();
    });

    initializeWsfSeed();
    expect(seedModel.hydrateWsfSeed).toHaveBeenCalledOnce();
    expect(wsfApiModel.setWsfCoreReady).toHaveBeenCalledExactlyOnceWith(true);

    // fail a separate invocation before readiness publication
    seedModel.hydrateWsfSeed.mockImplementationOnce(() => {
      throw failure;
    });
    expect(initializeWsfSeed).toThrow(failure);
    expect(seedModel.hydrateWsfSeed).toHaveBeenCalledTimes(2);
    expect(wsfApiModel.setWsfCoreReady).toHaveBeenCalledOnce();
  });

  // overlap guard
  it("skips overlapping short refreshes", async () => {
    let resolveCapacity: ((schedules: []) => void) | undefined;
    vesselModel.updateVesselStatus.mockResolvedValue(undefined);
    capacityModel.updateCapacity.mockReturnValue(
      new Promise<[]>((resolve) => {
        // resolve handle
        resolveCapacity = resolve;
      })
    );
    weatherRefreshModel.updateWeatherForecasts.mockResolvedValue({
      recordsWritten: 0,
      skipped: false,
    });

    const firstRefresh = updateShort();
    await Promise.resolve();
    await updateShort();
    resolveCapacity?.([]);
    await firstRefresh;

    expect(vesselModel.updateVesselStatus).toHaveBeenCalledOnce();
    expect(capacityModel.updateCapacity).toHaveBeenCalledOnce();
    expect(loggerModel.info).toHaveBeenCalledWith(
      "Skipped short WSF refresh; previous refresh is still running"
    );
  });

  // web cache refresh
  it("refreshes user-facing status without sending notifications", async () => {
    vesselModel.updateVesselStatus.mockResolvedValue(undefined);
    capacityModel.updateCapacity.mockResolvedValue([]);

    await updateUserFacingStatus();

    expect(vesselModel.updateVesselStatus).toHaveBeenCalledOnce();
    expect(capacityModel.updateCapacity).toHaveBeenCalledOnce();
    expect(
      cancellationModel.sendCancellationNotifications
    ).not.toHaveBeenCalled();
    expect(
      delayNotificationModel.sendDelayNotifications
    ).not.toHaveBeenCalled();
    expect(
      lifecycleModel.sendSailingLifecycleNotifications
    ).not.toHaveBeenCalled();
  });

  // schedule cache warmup
  it("refreshes schedules as a background cache warmup", async () => {
    await updateScheduleCache();

    expect(scheduleRefreshModel.updateSchedules).toHaveBeenCalledOnce();
  });

  // daily inference
  it("updates normal route vessel assignments during daily refresh", async () => {
    normalRouteVesselModel.updateNormalRouteVessels.mockResolvedValue(
      undefined
    );

    await updateDaily();

    expect(
      normalRouteVesselModel.updateNormalRouteVessels
    ).toHaveBeenCalledOnce();
  });

  // warming cleanup
  it("clears warming state when long refresh fails", async () => {
    cameraModel.updateCameras.mockRejectedValue(new Error("db disconnected"));
    vesselModel.updateVessels.mockResolvedValue(undefined);

    await expect(updateLong()).rejects.toThrow(Error);

    expect(wsfApiModel.setWsfWarming).toHaveBeenNthCalledWith(1, true);
    expect(wsfApiModel.setWsfWarming).toHaveBeenLastCalledWith(false);
  });
});
