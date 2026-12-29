// @vitest-environment jsdom

import React, { act } from "react";
import { createRoot, type Root } from "react-dom/client";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

const { hint, readiness, stopTrip, visibility } = vi.hoisted(() => ({
  hint: vi.fn(),
  readiness: vi.fn(),
  stopTrip: vi.fn(),
  visibility: vi.fn()
}));

vi.mock("~/lib/push", () => ({
  stopCurrentSailingNotifications: stopTrip,
  useNotificationReadiness: readiness
}));
vi.mock("~/lib/generated/vesselAssets", () => ({ vesselAssets: {} }));
vi.mock("~/lib/geo", () => ({
  useGeo: () => [null],
  hasFreshForegroundLocation: () => false
}));
vi.mock("~/lib/onboardSailing", () => ({
  getArrivedSailing: () => null,
  getEstimatedDepartureMinutes: () => 12,
  getNotificationTripHint: hint,
  getOnboardSailing: () => ({
    departureTerminal: {
      abbreviation: "CLI",
      hasOverheadLoading: false,
      id: "5",
      name: "Clinton",
    },
    destinationTerminal: {
      abbreviation: "MUK",
      hasOverheadLoading: true,
      id: "14",
      name: "Mukilteo",
    },
    etaMinutes: 12,
    progress: 0.5,
    vessel: {
      id: "vessel",
      isAtDock: false,
      name: "Tokitae",
    },
  }),
  getProjectedSailingProgress: () => 0.5,
  getTrackedSailing: () => null,
}));
vi.mock("~/lib/onboardSimulation", () => ({
  useSimulatedVesselId: () => "vessel",
}));
vi.mock("~/lib/onboardTracking", () => ({
  useTrackedVessel: () => [null],
}));
vi.mock("~/lib/renderContext", () => ({
  useAppRenderContext: () => ({ clock: () => 1_700_000_000_000 }),
}));
vi.mock("~/lib/terminals", () => ({
  getSlug: (id: string) => id,
  useTerminals: () => ({ terminals: [{ id: "5" }] }),
}));
vi.mock("~/lib/vessels", () => ({ useLiveVessels: () => [] }));
vi.mock("~/static/images/icons/solid/map-marker.svg", () => ({
  default: () => React.createElement("svg"),
}));

import { OnboardSailingBanner } from "../../client/components/OnboardSailingBanner";
import { notificationTripKey } from "../../client/lib/notificationRuntime";

globalThis.IS_REACT_ACT_ENVIRONMENT = true;

let root: Root | undefined;

beforeEach(() => {
  readiness.mockReset().mockReturnValue({ status: "prompt", accountReady: false });
  hint.mockReset().mockReturnValue(null);
  stopTrip.mockReset().mockResolvedValue(undefined);
  vi.stubGlobal(
    "ResizeObserver",
    class {
      disconnect = vi.fn();
      observe = vi.fn();
    }
  );
});

afterEach(() => {
  act(() => root?.unmount());
  root = undefined;
  document.body.innerHTML = "";
  visibility.mockReset();
  vi.unstubAllGlobals();
});

describe("OnboardSailingBanner", () => {
  it("does not intercept navigation input while visible", async () => {
    const container = document.createElement("div");
    document.body.appendChild(container);
    root = createRoot(container);

    await act(async () => {
      root?.render(<OnboardSailingBanner onVisibilityChange={visibility} />);
      await Promise.resolve();
    });

    const banner = container.querySelector("aside");
    expect(banner?.className).toContain("pointer-events-none");
    expect(visibility).toHaveBeenCalledWith(true);
  });

  // keep the exact trip stoppable while its replacement proof is pending
  it("shows paused alerts and keeps Stop available while setup is verified", async () => {
    const crossing = {
      vesselId: "7",
      departureTerminalId: "5",
      arrivalTerminalId: "14",
      departedAt: 1_700_000_000
    };
    hint.mockReturnValue(crossing);
    readiness.mockReturnValue({
      status: "pending",
      accountReady: false,
      trip: { key: notificationTripKey(crossing), tripId: "fixture-trip" }
    });
    const container = document.createElement("div");
    document.body.appendChild(container);
    root = createRoot(container);
    await act(async () => {
      root?.render(<OnboardSailingBanner onVisibilityChange={visibility} />);
    });
    expect(container.textContent).toContain("Alerts are paused while setup is verified");
    const stop = [...container.querySelectorAll("button")].find(
      (button) => button.textContent === "Stop"
    );
    expect(stop).toBeDefined();
    await act(async () => stop?.click());
    expect(stopTrip).toHaveBeenCalledWith("fixture-trip");
  });
});
