import { afterEach, expect, it, vi } from "vitest";

import { getRouteWeatherAdvisories } from "../../client/lib/api";

const bridge = vi.hoisted(() => ({
  isNativePlatform: vi.fn(),
  request: vi.fn(),
}));

// inspect the native bridge request options directly
vi.mock("@capacitor/core", () => ({
  Capacitor: bridge,
  CapacitorHttp: bridge,
}));

// restore the clock and api routing between cases
afterEach(() => {
  vi.useRealTimers();
  vi.unstubAllEnvs();
  bridge.request.mockReset();
});

// bound transport with native timeouts and an independent web deadline
it.each([false, true])(
  "passes weather timeout options with native=%s",
  async (native) => {
    vi.useFakeTimers();
    bridge.isNativePlatform.mockReturnValue(native);
    vi.stubEnv("BASE_URL", "https://ferry.fyi");
    const body = {
      source: "nws",
      status: "unavailable",
      departingId: "7",
      arrivingId: "3",
      reason: "source-unavailable",
      lastCheckedAt: null,
    };
    bridge.request.mockResolvedValueOnce({ status: 200, data: { body } });

    await expect(getRouteWeatherAdvisories("7", "3")).resolves.toEqual(body);
    const base = native ? "https://ferry.fyi" : "";
    expect(bridge.request).toHaveBeenCalledExactlyOnceWith(
      expect.objectContaining({
        connectTimeout: 8000,
        readTimeout: 8000,
        method: "GET",
        url: `${base}/api/weather-advisories/7/3`,
        webFetchExtra: { cache: "no-store", signal: expect.any(AbortSignal) },
      })
    );
    const { signal } = bridge.request.mock.calls[0][0].webFetchExtra;
    await vi.advanceTimersByTimeAsync(8000);
    expect(signal.aborted).toBe(false);
  }
);
