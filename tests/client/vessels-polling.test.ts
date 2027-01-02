// @vitest-environment jsdom

import React, { act, type ReactElement } from "react";
import { createRoot, type Root } from "react-dom/client";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

globalThis.IS_REACT_ACT_ENVIRONMENT = true;

const api = vi.hoisted(() => ({
  get: vi.fn(),
  post: vi.fn(),
}));

vi.mock("~/lib/api", () => api);

let fleet: typeof import("../../client/lib/vessels");

let root: Root | undefined;
let visibilityState: DocumentVisibilityState = "visible";

Object.defineProperty(document, "visibilityState", {
  configurable: true,
  get: () => visibilityState,
});

const vessel = { id: "1", name: "Tacoma" };
const snapshot = {
  sourceUpdatedAt: 2_000_000_000,
  vessels: { "1": vessel },
};

// mount a real polling hook for visibility and interval assertions
const Probe = (): ReactElement => {
  fleet.useLiveVessels(true, 60_000);
  return React.createElement("div");
};

beforeEach(async () => {
  // isolate the singleton cache and request ordering
  vi.resetModules();
  fleet = await import("../../client/lib/vessels");
});

afterEach(() => {
  act(() => root?.unmount());
  root = undefined;
  document.body.innerHTML = "";
  visibilityState = "visible";
  vi.useRealTimers();
  vi.resetAllMocks();
});

describe("vessel polling", () => {
  it("returns a forced fleet refresh in one API request", async () => {
    api.post.mockResolvedValue(snapshot);

    await expect(fleet.refreshVessels()).resolves.toEqual({
      sourceUpdatedAt: snapshot.sourceUpdatedAt,
      vessels: [vessel],
    });

    expect(api.post).toHaveBeenCalledOnce();
    expect(api.post).toHaveBeenCalledWith("/vessels/refresh", {});
    expect(api.get).not.toHaveBeenCalled();
  });

  it("removes vessels omitted from a newer full-fleet snapshot", async () => {
    const retiredVessel = { id: "2", name: "Retired" };
    api.get
      .mockResolvedValueOnce({
        ...snapshot,
        vessels: { "1": vessel, "2": retiredVessel },
      })
      .mockResolvedValueOnce(snapshot);

    const first = await fleet.getVesselSnapshot();
    expect(first.vessels).toHaveLength(2);
    expect(first.vessels).toEqual(
      expect.arrayContaining([vessel, retiredVessel])
    );
    await expect(fleet.getVesselSnapshot()).resolves.toMatchObject({
      vessels: [vessel],
    });
  });

  it.each([
    [snapshot.sourceUpdatedAt - 1, snapshot.sourceUpdatedAt],
    [snapshot.sourceUpdatedAt, snapshot.sourceUpdatedAt],
    [null, snapshot.sourceUpdatedAt],
    [snapshot.sourceUpdatedAt, null],
    [null, null],
  ])(
    "keeps the current fleet when an earlier refresh arrives late (%s, %s)",
    async (oldSource, newSource) => {
      vi.useFakeTimers();
      const refresh = Promise.withResolvers<unknown>();
      const retired = { id: "2", name: "Retired" };
      api.post.mockReturnValue(refresh.promise);
      api.get.mockResolvedValue({ ...snapshot, sourceUpdatedAt: newSource });

      const pendingRefresh = fleet.refreshVessels();
      const current = await fleet.getVesselSnapshot();
      expect(current).toEqual({
        sourceUpdatedAt: newSource,
        vessels: [vessel],
      });
      vi.advanceTimersByTime(50_000);
      refresh.resolve({
        sourceUpdatedAt: oldSource,
        vessels: { [retired.id]: retired },
      });

      await expect(pendingRefresh).resolves.toEqual(current);
      await expect(
        fleet.getVesselSnapshot({ maxAgeMs: 55_000 })
      ).resolves.toEqual(current);
      expect(api.get).toHaveBeenCalledOnce();

      // a discarded response cannot extend the accepted fleet's cache age
      vi.advanceTimersByTime(5_000);
      await fleet.getVesselSnapshot({ maxAgeMs: 55_000 });
      expect(api.get).toHaveBeenCalledTimes(2);
    }
  );

  it("accepts a later fleet with a lower aggregate source timestamp", async () => {
    const underway = {
      ...vessel,
      location: { latitude: 47.61, longitude: -122.36 },
    };
    const moved = {
      ...underway,
      location: { latitude: 47.62, longitude: -122.4 },
    };
    const added = { id: "2", name: "Walla Walla" };
    const olderObservation = snapshot.sourceUpdatedAt - 60;
    api.get
      .mockResolvedValueOnce({ ...snapshot, vessels: { "1": underway } })
      .mockResolvedValueOnce({
        sourceUpdatedAt: olderObservation,
        vessels: { "1": moved, "2": added },
      });
    await fleet.getVesselSnapshot();

    // adding a vessel can lower the minimum timestamp while boats move forward
    await expect(fleet.getVesselSnapshot()).resolves.toEqual({
      sourceUpdatedAt: olderObservation,
      vessels: [moved, added],
    });
  });

  it("keeps the last-started fleet across multiple delayed responses", async () => {
    const firstResponse = Promise.withResolvers<unknown>();
    const secondResponse = Promise.withResolvers<unknown>();
    api.post
      .mockReturnValueOnce(firstResponse.promise)
      .mockReturnValueOnce(secondResponse.promise);
    api.get.mockResolvedValue(snapshot);

    const firstRefresh = fleet.refreshVessels();
    const secondRefresh = fleet.refreshVessels();
    const current = await fleet.getVesselSnapshot();

    // neither a greater aggregate timestamp nor a missing one changes the order
    firstResponse.resolve({
      sourceUpdatedAt: snapshot.sourceUpdatedAt + 60,
      vessels: {},
    });
    secondResponse.resolve({ sourceUpdatedAt: null, vessels: {} });

    await expect(Promise.all([firstRefresh, secondRefresh])).resolves.toEqual([
      current,
      current,
    ]);
    await expect(
      fleet.getVesselSnapshot({ maxAgeMs: 55_000 })
    ).resolves.toEqual(current);
  });

  it("shares the original request order when callers join a pending read", async () => {
    const read = Promise.withResolvers<unknown>();
    api.get.mockReturnValue(read.promise);
    api.post.mockResolvedValue(snapshot);

    const firstRead = fleet.getVesselSnapshot();
    const current = await fleet.refreshVessels();
    const joinedRead = fleet.getVesselSnapshot();
    read.resolve({ ...snapshot, vessels: {} });

    await expect(Promise.all([firstRead, joinedRead])).resolves.toEqual([
      current,
      current,
    ]);
    expect(api.get).toHaveBeenCalledOnce();
  });

  it("polls the fleet once per minute and pauses while hidden", async () => {
    vi.useFakeTimers();
    vi.setSystemTime(Date.now() + 60_000);
    api.get.mockResolvedValue(snapshot);
    const container = document.createElement("div");
    document.body.appendChild(container);
    root = createRoot(container);

    await act(async () => {
      root?.render(React.createElement(Probe));
      await Promise.resolve();
    });
    expect(api.get).toHaveBeenCalledOnce();

    await act(async () => {
      vi.advanceTimersByTime(60_000);
      await Promise.resolve();
    });
    expect(api.get).toHaveBeenCalledTimes(2);

    visibilityState = "hidden";
    document.dispatchEvent(new Event("visibilitychange"));
    await act(async () => {
      vi.advanceTimersByTime(5 * 60_000);
      await Promise.resolve();
    });
    expect(api.get).toHaveBeenCalledTimes(2);

    visibilityState = "visible";
    await act(async () => {
      document.dispatchEvent(new Event("visibilitychange"));
      await Promise.resolve();
    });
    expect(api.get).toHaveBeenCalledTimes(3);
    expect(api.get).toHaveBeenLastCalledWith("/vessels/snapshot");
  });
});
