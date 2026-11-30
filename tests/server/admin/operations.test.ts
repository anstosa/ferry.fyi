import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

const operations = vi.hoisted(() => ({
  updateDaily: vi.fn().mockResolvedValue(undefined),
  updateLong: vi.fn().mockResolvedValue(undefined),
  updateScheduleCache: vi.fn().mockResolvedValue(undefined),
  updateShort: vi.fn().mockResolvedValue(undefined),
  updateUserFacingStatus: vi.fn().mockResolvedValue(undefined),
  refreshCameraLineDetectionCache: vi.fn().mockResolvedValue(undefined),
  refreshOpenaiCameraPipeline: vi.fn().mockResolvedValue(undefined),
  updateMajorSportsEvents: vi.fn().mockResolvedValue(undefined),
  updateSchoolBreakEvents: vi.fn().mockResolvedValue(undefined),
  warmDueFareCatalogs: vi.fn().mockResolvedValue(undefined),
  warmTodayFareCatalogs: vi.fn().mockResolvedValue(undefined),
  updateTideForecasts: vi.fn().mockResolvedValue(undefined),
  updateWeatherForecasts: vi.fn().mockResolvedValue(undefined),
  cleanupProviderActionWindows: vi.fn().mockResolvedValue(0),
  processPendingSupporterWork: vi.fn().mockResolvedValue(undefined),
  rebuildLeaderboardAggregates: vi.fn().mockResolvedValue(undefined),
}));
const cacheModels = vi.hoisted(() => ({
  Route: { purge: vi.fn() },
  Schedule: { purge: vi.fn() },
}));
const rows = vi.hoisted(() => new Map<string, any>());
const status = vi.hoisted(() => ({
  findByPk: vi.fn(),
  findOne: vi.fn(),
  findOrCreate: vi.fn(),
  update: vi.fn(),
}));
const db = vi.hoisted(() => ({
  transaction: vi.fn(),
}));

vi.mock("~/lib/cameraLineDetection", () => ({
  refreshCameraLineDetectionCache: operations.refreshCameraLineDetectionCache,
}));
// isolate paid camera work while testing the existing owner lease boundary
vi.mock("~/lib/openaiCameraRuntime", () => ({
  refreshOpenaiCameraPipeline: operations.refreshOpenaiCameraPipeline,
}));
vi.mock("~/lib/demandEvents/updateMajorSportsEvents", () => ({
  updateMajorSportsEvents: operations.updateMajorSportsEvents,
}));
vi.mock("~/lib/demandEvents/updateSchoolBreakEvents", () => ({
  updateSchoolBreakEvents: operations.updateSchoolBreakEvents,
}));
vi.mock("~/lib/fareCache", () => ({
  warmDueFareCatalogs: operations.warmDueFareCatalogs,
  warmTodayFareCatalogs: operations.warmTodayFareCatalogs,
}));
vi.mock("~/lib/supporter", () => ({
  cleanupProviderActionWindows: operations.cleanupProviderActionWindows,
  processPendingSupporterWork: operations.processPendingSupporterWork,
}));
vi.mock("~/lib/admin/leaderboardModeration", () => ({
  rebuildLeaderboardAggregates: operations.rebuildLeaderboardAggregates,
}));
vi.mock("~/lib/tides/updateForecasts", () => ({
  updateTideForecasts: operations.updateTideForecasts,
}));
vi.mock("~/lib/weather/updateForecasts", () => ({
  updateWeatherForecasts: operations.updateWeatherForecasts,
}));
vi.mock("~/lib/wsf", () => ({
  updateDaily: operations.updateDaily,
  updateLong: operations.updateLong,
  updateScheduleCache: operations.updateScheduleCache,
  updateShort: operations.updateShort,
  updateUserFacingStatus: operations.updateUserFacingStatus,
}));
vi.mock("~/models/Route", () => ({ Route: cacheModels.Route }));
vi.mock("~/models/Schedule", () => ({ Schedule: cacheModels.Schedule }));
vi.mock("~/models/AdminOperationStatus", () => ({
  AdminOperationStatus: status,
}));
vi.mock("~/lib/db", () => ({ db }));

import {
  ADMIN_OPERATION_LEASE_MS,
  ADMIN_OPERATION_LEASE_RENEWAL_MS,
  getAdminOperationLeaseExpiresAt,
  getAdminOperationStates,
  runAdminOperation,
} from "../../../server/lib/admin/operations";

const makeRow = (operation: string, state: Record<string, unknown> = {}) => {
  const row: any = {
    endedAt: null,
    error: null,
    leaseExpiresAt: null,
    leaseToken: null,
    operation,
    result: null,
    startedAt: null,
    status: "idle",
    ...state,
    update: vi.fn(async (next: Record<string, unknown>) => {
      Object.assign(row, next);
      return row;
    }),
  };
  rows.set(operation, row);
  return row;
};

describe("admin operation leases", () => {
  beforeEach(() => {
    rows.clear();
    vi.clearAllMocks();
    db.transaction.mockImplementation(async (callback: any) =>
      callback({ LOCK: { UPDATE: "UPDATE" } })
    );
    status.findOrCreate.mockImplementation(async ({ where, defaults }: any) => {
      const row =
        rows.get(where.operation) ?? makeRow(where.operation, defaults);
      return [row, false];
    });
    status.findOne.mockImplementation(async ({ where }: any) =>
      rows.get(where.operation)
    );
    status.findByPk.mockImplementation(async (operation: string) =>
      rows.get(operation)
    );
    status.update.mockImplementation(
      async (next: Record<string, unknown>, { where }: any) => {
        const row = rows.get(where.operation);
        if (
          row &&
          row.status === where.status &&
          row.leaseToken === where.leaseToken
        ) {
          Object.assign(row, next);
          return [1];
        }
        return [0];
      }
    );
  });

  afterEach(() => {
    vi.useRealTimers();
  });

  // crash leases and off-tick invocations cannot suppress the next required scan
  it("reclaims a crashed camera operation before the next clock boundary", async () => {
    const operation = "openai-camera-line-detection-refresh";
    const start = new Date("2026-10-23T10:00:00Z");
    const expiration = getAdminOperationLeaseExpiresAt(operation, start);
    expect(expiration.toISOString()).toBe("2026-10-23T10:04:50.000Z");
    expect(
      getAdminOperationLeaseExpiresAt(
        operation,
        new Date("2026-10-23T10:04:40Z")
      )
    ).toEqual(expiration);
    makeRow(operation, {
      status: "running",
      startedAt: start,
      leaseToken: "crashed-owner",
      leaseExpiresAt: expiration,
    });
    expect(
      (await runAdminOperation(operation, new Date("2026-10-23T10:04:49Z")))
        .started
    ).toBe(false);
    expect(
      (await runAdminOperation(operation, new Date("2026-10-23T10:05:00Z")))
        .started
    ).toBe(true);
    expect(operations.refreshOpenaiCameraPipeline).toHaveBeenCalledTimes(1);
  });

  // fixed camera leases remain reclaimable even when their former worker hangs
  it("does not heartbeat a pending camera operation beyond its slot", async () => {
    const operation = "openai-camera-line-detection-refresh";
    vi.useFakeTimers({ now: new Date("2026-10-23T10:00:00Z") });
    let completeOperation: (() => void) | undefined;
    operations.refreshOpenaiCameraPipeline.mockImplementationOnce(
      // keep the old worker pending past ordinary heartbeat renewal
      () =>
        new Promise<void>((resolve) => {
          completeOperation = resolve;
        })
    );
    const firstRun = runAdminOperation(operation);
    await vi.advanceTimersByTimeAsync(0);
    expect(operations.refreshOpenaiCameraPipeline).toHaveBeenCalledOnce();
    await vi.advanceTimersByTimeAsync(ADMIN_OPERATION_LEASE_MS + 1);

    const replacement = await runAdminOperation(operation);
    expect(replacement.started).toBe(true);
    expect(operations.refreshOpenaiCameraPipeline).toHaveBeenCalledTimes(2);
    // release the old worker without replacing the newer owner's completion
    if (!completeOperation) {
      throw new Error("pending camera operation was not started");
    }
    completeOperation();
    expect((await firstRun).operation).toEqual(replacement.operation);
  });

  it("renews a pending lease so another process cannot acquire after its initial TTL", async () => {
    const now = new Date("2026-07-25T00:00:00.000Z");
    vi.useFakeTimers({ now });
    let completeOperation: (() => void) | undefined;
    operations.updateUserFacingStatus.mockImplementationOnce(
      () =>
        new Promise<void>((resolve) => {
          completeOperation = resolve;
        })
    );

    const firstRun = runAdminOperation("wsf-short-refresh");
    await vi.advanceTimersByTimeAsync(0);
    expect(operations.updateUserFacingStatus).toHaveBeenCalledOnce();

    await vi.advanceTimersByTimeAsync(ADMIN_OPERATION_LEASE_MS + 1);
    const secondRun = await runAdminOperation("wsf-short-refresh");

    expect(secondRun.started).toBe(false);
    expect(status.update).toHaveBeenCalledWith(
      expect.objectContaining({ leaseExpiresAt: expect.any(Date) }),
      expect.objectContaining({
        where: expect.objectContaining({ status: "running" }),
      })
    );
    expect(operations.updateUserFacingStatus).toHaveBeenCalledOnce();

    completeOperation?.();
    await firstRun;
    expect(ADMIN_OPERATION_LEASE_RENEWAL_MS).toBeLessThan(
      ADMIN_OPERATION_LEASE_MS
    );
  });

  it("serializes an active operation with a database row lease", async () => {
    const now = new Date("2026-07-25T00:00:00.000Z");
    makeRow("wsf-refresh", {
      leaseExpiresAt: new Date(now.getTime() + ADMIN_OPERATION_LEASE_MS),
      leaseToken: "other-process",
      startedAt: now,
      status: "running",
    });

    const result = await runAdminOperation("wsf-short-refresh", now);

    expect(result.started).toBe(false);
    expect(operations.updateUserFacingStatus).not.toHaveBeenCalled();
    expect(status.findOne).toHaveBeenCalledWith(
      expect.objectContaining({ lock: "UPDATE" })
    );
  });

  it("shares the WSF lease between a manual refresh and scheduled notifying work", async () => {
    const now = new Date("2026-07-25T00:00:00.000Z");
    makeRow("wsf-refresh", {
      leaseExpiresAt: new Date(now.getTime() + ADMIN_OPERATION_LEASE_MS),
      leaseToken: "manual-owner",
      startedAt: now,
      status: "running",
    });

    const result = await runAdminOperation("wsf-short-notifying-refresh", now);

    expect(result.started).toBe(false);
    expect(result.operation.operation).toBe("wsf-refresh");
    expect(operations.updateShort).not.toHaveBeenCalled();
  });

  it("recovers a stale lease and executes the named WSF no-notification path", async () => {
    const now = new Date("2026-07-25T00:00:00.000Z");
    const row = makeRow("wsf-refresh", {
      leaseExpiresAt: new Date(now.getTime() - 1),
      leaseToken: "dead-process",
      startedAt: new Date(now.getTime() - ADMIN_OPERATION_LEASE_MS),
      status: "running",
    });

    const result = await runAdminOperation("wsf-refresh", now);

    expect(result.started).toBe(true);
    expect(result.operation.status).toBe("succeeded");
    expect(row.leaseToken).toBeNull();
    expect(operations.updateLong).toHaveBeenCalledTimes(1);
    expect(operations.updateUserFacingStatus).toHaveBeenCalledTimes(1);
    expect(operations.updateScheduleCache).toHaveBeenCalledTimes(1);
  });

  it("preserves the route catalog while clearing the schedule cache", async () => {
    const result = await runAdminOperation("clear-wsf-memory-cache");

    expect(result.operation.status).toBe("succeeded");
    expect(cacheModels.Schedule.purge).toHaveBeenCalledOnce();
    expect(cacheModels.Route.purge).not.toHaveBeenCalled();
    expect(operations.updateLong).not.toHaveBeenCalled();
  });

  it("describes each operation and reports the shared WSF run time", async () => {
    const completedAt = new Date("2026-07-25T00:15:00.000Z");
    makeRow("wsf-refresh", {
      endedAt: completedAt,
      status: "succeeded",
    });

    const states = await getAdminOperationStates();
    const shortRefresh = states.find(
      ({ operation }) => operation === "wsf-short-refresh"
    );
    const fareRefresh = states.find(
      ({ operation }) => operation === "fare-catalog-refresh"
    );

    expect(shortRefresh).toMatchObject({
      canRun: true,
      description: expect.stringContaining("vessel status"),
      lastRunAt: completedAt.toISOString(),
      trigger: expect.stringContaining("Every minute"),
    });
    expect(fareRefresh).toMatchObject({
      canRun: true,
      description: expect.stringContaining("fare"),
      lastRunAt: null,
      trigger: expect.stringContaining("Hourly"),
    });
  });

  // preserve both collectors and the bounded failure result without automatic retry
  it("runs both demand collectors once even when one fails", async () => {
    operations.updateMajorSportsEvents.mockRejectedValueOnce(
      new Error("private upstream detail")
    );
    const result = await runAdminOperation("demand-events-refresh");
    expect(result).toMatchObject({
      started: true,
      operation: { error: "Operation failed", status: "failed" },
    });
    expect(operations.updateMajorSportsEvents).toHaveBeenCalledOnce();
    expect(operations.updateSchoolBreakEvents).toHaveBeenCalledOnce();
  });

  // rebuild work must occur under the registry execution rather than only HTTP dispatch
  it("executes the leaderboard rebuild body once through the registry", async () => {
    await expect(
      runAdminOperation("leaderboard-rebuild")
    ).resolves.toMatchObject({
      started: true,
      operation: { status: "succeeded" },
    });
    expect(
      operations.rebuildLeaderboardAggregates
    ).toHaveBeenCalledExactlyOnceWith();
  });

  // separate pending-work recovery from cleanup of expired action windows
  it("dispatches supporter recovery and expired-window cleanup independently", async () => {
    await expect(
      runAdminOperation("supporter-entitlement-reconcile")
    ).resolves.toMatchObject({
      started: true,
      operation: { status: "succeeded" },
    });
    expect(
      operations.processPendingSupporterWork
    ).toHaveBeenCalledExactlyOnceWith();
    expect(operations.cleanupProviderActionWindows).not.toHaveBeenCalled();
    await expect(
      runAdminOperation("supporter-provider-action-window-cleanup")
    ).resolves.toMatchObject({
      started: true,
      operation: { status: "succeeded" },
    });
    expect(
      operations.cleanupProviderActionWindows
    ).toHaveBeenCalledExactlyOnceWith();
    expect(operations.processPendingSupporterWork).toHaveBeenCalledOnce();
  });

  // notifying startup must not accidentally use the web-only status branch
  it("orders notifying WSF startup through long, short, and schedule work", async () => {
    await expect(
      runAdminOperation("wsf-notifying-refresh")
    ).resolves.toMatchObject({
      started: true,
      operation: { status: "succeeded" },
    });
    expect(operations.updateLong).toHaveBeenCalledOnce();
    expect(operations.updateShort).toHaveBeenCalledOnce();
    expect(operations.updateScheduleCache).toHaveBeenCalledOnce();
    expect(operations.updateUserFacingStatus).not.toHaveBeenCalled();
    const [long] = operations.updateLong.mock.invocationCallOrder;
    const [short] = operations.updateShort.mock.invocationCallOrder;
    const [schedule] = operations.updateScheduleCache.mock.invocationCallOrder;
    expect(long).toBeLessThan(short);
    expect(short).toBeLessThan(schedule);
  });
});
