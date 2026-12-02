// @vitest-environment jsdom

import React, { act } from "react";
import { createRoot, type Root } from "react-dom/client";
import { afterEach, describe, expect, it, vi } from "vitest";

import { CameraFrameFreshness } from "../../client/components/CameraFrameFreshness";

const roots: Root[] = [];

interface RenderResult {
  container: HTMLDivElement;
  root: Root;
}

const renderFreshness = (element: React.ReactElement): RenderResult => {
  const container = document.createElement("div");
  document.body.appendChild(container);
  const root = createRoot(container);

  act(() => {
    root.render(element);
  });
  roots.push(root);

  return { container, root };
};

describe("CameraFrameFreshness", () => {
  afterEach(() => {
    act(() => {
      roots.forEach((root) => root.unmount());
    });
    roots.length = 0;
    document.body.innerHTML = "";
    vi.useRealTimers();
  });

  // distinguish failed checks from fresh images without revealing server details
  it.each([
    { error: "private transport diagnostic" },
    { status: "unavailable" as const },
  ])(
    "reports unavailable checks without a fresh-image claim: %j",
    (failure) => {
      const { container } = renderFreshness(
        React.createElement(CameraFrameFreshness, {
          frameStatus: { frameUpdatedAt: null, ...failure },
          now: 1_000,
          passive: true,
        })
      );
      expect(container.textContent).toBe("Image check failed");
      expect(container.textContent).not.toContain(
        "private transport diagnostic"
      );
      expect(container.querySelector("[role=status]")).toBeNull();
    }
  );

  // a recent check must not hide the age of a stale image
  it("uses the source image timestamp even when the camera is stale", () => {
    const { container } = renderFreshness(
      React.createElement(CameraFrameFreshness, {
        frameStatus: {
          cameraId: "9035",
          checkedAt: 1_000,
          error: null,
          frameToken: '"stale"',
          frameUpdatedAt: 400,
          imageUrl: "https://example.com/stale-camera.jpg",
          isStale: true,
        },
        now: 1_000,
      })
    );

    expect(container.textContent).toBe("Image updated 10 mins ago");
  });

  // a successful check cannot establish when an untracked image was taken
  it("reports unknown image age without falling back to check time", () => {
    const { container } = renderFreshness(
      React.createElement(CameraFrameFreshness, {
        frameStatus: {
          cameraId: "9048",
          checkedAt: 940,
          error: null,
          frameToken: null,
          frameUpdatedAt: null,
          imageUrl: "https://example.com/camera.jpg",
          isStale: false,
        },
        now: 1_000,
      })
    );

    expect(container.textContent).toBe("Image time unknown");
  });

  it("shows a loading status before camera metadata arrives", () => {
    const { container } = renderFreshness(
      React.createElement(CameraFrameFreshness)
    );

    expect(container.textContent).toBe("Checking image…");
  });

  it("does not announce freshness that is updated by camera polling", () => {
    const { container } = renderFreshness(
      React.createElement(CameraFrameFreshness, {
        frameStatus: {
          cameraId: "9048",
          checkedAt: 1_000,
          error: null,
          frameToken: '"image"',
          frameUpdatedAt: 880,
          imageUrl: "https://example.com/camera.jpg",
          isStale: false,
        },
        now: 1_000,
        passive: true,
      })
    );

    expect(container.textContent).toBe("Image updated 2 mins ago");
    expect(container.querySelector("[role=status]")).toBeNull();
    expect(container.querySelector("[aria-live]")).toBeNull();
  });

  // keep aging the same frame and reset only when its update timestamp changes
  it("advances the image timestamp while the camera remains on screen", () => {
    vi.useFakeTimers();
    vi.setSystemTime(1_037_000);
    const frame = {
      checkedAt: 1_037,
      frameUpdatedAt: 917,
    };
    const { container, root } = renderFreshness(
      React.createElement(CameraFrameFreshness, { frameStatus: frame })
    );
    expect(container.textContent).toBe("Image updated 2 mins ago");

    act(() => {
      vi.advanceTimersByTime(59_999);
    });
    expect(container.textContent).toBe("Image updated 2 mins ago");
    act(() => {
      vi.advanceTimersByTime(1);
    });
    expect(container.textContent).toBe("Image updated 3 mins ago");

    // checking the same frame again must not reset its age
    act(() => {
      const checkedFrame = { ...frame, checkedAt: 1_097 };
      root.render(
        React.createElement(CameraFrameFreshness, { frameStatus: checkedFrame })
      );
    });
    expect(container.textContent).toBe("Image updated 3 mins ago");

    // a poll between age boundaries must use the current clock immediately
    act(() => {
      vi.advanceTimersByTime(30_000);
    });
    act(() => {
      const newerFrame = { checkedAt: 1_127, frameUpdatedAt: 1_062 };
      root.render(
        React.createElement(CameraFrameFreshness, { frameStatus: newerFrame })
      );
    });
    expect(container.textContent).toBe("Image updated 1 min ago");

    // a newly updated frame starts at zero age
    act(() => {
      const latestFrame = { checkedAt: 1_127, frameUpdatedAt: 1_127 };
      root.render(
        React.createElement(CameraFrameFreshness, { frameStatus: latestFrame })
      );
    });
    expect(container.textContent).toBe("Image updated just now");
  });
});
