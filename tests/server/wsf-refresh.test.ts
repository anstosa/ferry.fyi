import { beforeEach, describe, expect, it, vi } from "vitest";

import type { NotificationRefreshCapture } from "~/services/notifications/runner";

const cancellationModel = vi.hoisted(() => ({
  captureCancellationNotifications: vi.fn(),
  sendCancellationNotifications: vi.fn(),
}));

const delayNotificationModel = vi.hoisted(() => ({
  captureDelayNotifications: vi.fn(),
  sendDelayNotifications: vi.fn(),
}));

const forecastModel = vi.hoisted(() => ({
  updateEstimates: vi.fn(),
}));

const lifecycleModel = vi.hoisted(() => ({
  captureSailingLifecycleNotifications: vi.fn(),
  capturePublicVesselStatuses: vi.fn(),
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

  // observe module initialization on an independent cold refresh instance
  it("loads notification categories only for an owner-supplied capture", async () => {
    const initialized = vi.fn<(category: string) => void>();
    vi.resetModules();
    // record each factory evaluation while preserving the shared fixture exports
    vi.doMock("~/lib/cancellationNotifications", () => {
      initialized("cancellation");
      return cancellationModel;
    });
    vi.doMock("~/lib/delayNotifications", () => {
      initialized("delay");
      return delayNotificationModel;
    });
    vi.doMock("~/lib/sailingLifecycleNotifications", () => {
      initialized("lifecycle");
      return lifecycleModel;
    });
    const refresh = await import("../../server/lib/wsf");
    cameraModel.updateCameras.mockResolvedValueOnce(undefined);
    vesselModel.updateVessels.mockResolvedValueOnce(undefined);
    vesselModel.updateVesselStatus.mockResolvedValue(undefined);
    capacityModel.updateCapacity.mockResolvedValue([]);
    weatherRefreshModel.updateWeatherForecasts.mockResolvedValueOnce({
      recordsWritten: 0,
      skipped: false
    });

    await refresh.updateUserFacingStatus();
    refresh.refreshWsfInBackground({ sendNotifications: false });
    await vi.waitFor(() => {
      expect(scheduleRefreshModel.updateSchedules).toHaveBeenCalledOnce();
    });
    expect(vesselModel.updateVesselStatus).toHaveBeenCalledTimes(2);
    expect(capacityModel.updateCapacity).toHaveBeenCalledTimes(2);
    expect(initialized).not.toHaveBeenCalled();
    expect(
      cancellationModel.captureCancellationNotifications
    ).not.toHaveBeenCalled();
    expect(
      delayNotificationModel.captureDelayNotifications
    ).not.toHaveBeenCalled();
    expect(
      lifecycleModel.captureSailingLifecycleNotifications
    ).not.toHaveBeenCalled();
    expect(
      lifecycleModel.capturePublicVesselStatuses
    ).not.toHaveBeenCalled();

    const captured = vi.fn<(category: string) => void>();
    const commitCancellation = vi.fn();
    const commitDelay = vi.fn();
    const commitLifecycle = vi.fn();
    // produce one inert candidate for each category
    cancellationModel.captureCancellationNotifications.mockImplementationOnce(
      () => {
        captured("cancellation");
        return { events: ["cancellation"], commit: commitCancellation };
      }
    );
    delayNotificationModel.captureDelayNotifications.mockImplementationOnce(
      () => {
        captured("delay");
        return { events: ["delay"], commit: commitDelay };
      }
    );
    lifecycleModel.captureSailingLifecycleNotifications.mockImplementationOnce(
      () => {
        captured("lifecycle");
        return {
          due: [],
          legacy: ["departure"],
          trips: [],
          commit: commitLifecycle
        };
      }
    );
    lifecycleModel.capturePublicVesselStatuses.mockImplementationOnce(() => {
      captured("vessel status");
      return [];
    });
    const capture: NotificationRefreshCapture = {
      batchAllowed: true,
      deliveries: [],
      markers: [],
      phases: [],
      trips: [],
      vessels: []
    };
    await refresh.updateShort(capture);

    expect(initialized.mock.calls.flat().sort()).toEqual([
      "cancellation",
      "delay",
      "lifecycle"
    ]);
    expect(captured.mock.calls.flat()).toEqual([
      "cancellation",
      "delay",
      "lifecycle",
      "vessel status"
    ]);
    expect(capture.markers).toEqual([
      commitCancellation,
      commitDelay,
      commitLifecycle
    ]);
    expect(capture.deliveries).toHaveLength(3);
    expect(commitCancellation).not.toHaveBeenCalled();
    expect(commitDelay).not.toHaveBeenCalled();
    expect(commitLifecycle).not.toHaveBeenCalled();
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

  // capture periodic work without occupying the short-refresh guard for fanout
  it("reopens the source refresh while an admitted legacy provider delivery is held", async () => {
    const commit = vi.fn();
    const provider = Promise.withResolvers<void>();
    vesselModel.updateVesselStatus.mockResolvedValue(undefined);
    capacityModel.updateCapacity.mockResolvedValue([]);
    cancellationModel.captureCancellationNotifications.mockReturnValue({
      events: ["cancellation"], commit
    });
    delayNotificationModel.captureDelayNotifications.mockReturnValue({ events: [], commit });
    lifecycleModel.captureSailingLifecycleNotifications.mockReturnValue({
      due: [], legacy: [], trips: [], commit
    });
    lifecycleModel.capturePublicVesselStatuses.mockReturnValue([]);
    cancellationModel.sendCancellationNotifications.mockReturnValue(provider.promise);
    const first = {
      batchAllowed: true, deliveries: [] as import("~/services/notifications/runner").CompatibilityNotificationBatch[],
      markers: [], phases: [], trips: [], vessels: []
    };
    await updateShort(first);
    expect(commit).not.toHaveBeenCalled();
    expect(cancellationModel.sendCancellationNotifications).not.toHaveBeenCalled();
    const held = first.deliveries[0](new Date(Date.now() + 10_000), () => true);
    const next = { batchAllowed: false, deliveries: [], markers: [], phases: [], trips: [], vessels: [] };
    try {
      await updateShort(next);
      expect(vesselModel.updateVesselStatus).toHaveBeenCalledTimes(2);
      expect(lifecycleModel.captureSailingLifecycleNotifications).toHaveBeenLastCalledWith(expect.any(Date), false);
      expect(cancellationModel.captureCancellationNotifications).toHaveBeenCalledOnce();
    } finally {
      provider.resolve();
      await held;
    }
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
