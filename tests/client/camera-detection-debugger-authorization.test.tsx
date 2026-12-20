// @vitest-environment jsdom

import React, { act } from "react";
import { createRoot, type Root } from "react-dom/client";
import { afterEach, describe, expect, it, vi } from "vitest";

// expose nullable SDK token responses
const auth = vi.hoisted(() => ({
  getAccessTokenSilently: vi.fn<() => Promise<string | undefined>>(() =>
    Promise.resolve("fresh-owner-token")
  ),
  isAuthenticated: true,
  isLoading: false,
  loginWithPopup: vi.fn(() => Promise.resolve()),
  loginWithRedirect: vi.fn(() => Promise.resolve()),
}));

vi.mock("@auth0/auth0-react", () => ({ useAuth0: () => auth }));

import { CameraDetectionDebuggerAuthorization } from "../../client/components/CameraDetectionDebuggerAuthorization";
import {
  CAMERA_DETECTION_DEBUGGER_AUTHORIZATION_ATTEMPT_KEY,
  CAMERA_DETECTION_DEBUGGER_AUTHORIZATION_REFRESHED_KEY,
  CAMERA_DETECTION_DEBUGGER_INTERACTIVE_ATTEMPT_KEY,
  CAMERA_DETECTION_DEBUGGER_RECOVERY_KEY,
  CAMERA_DETECTION_DEBUGGER_RECOVERY_TTL_MS,
  CAMERA_DETECTION_DEBUGGER_TOKEN_KEY,
} from "../../client/lib/cameraDetectionDebugger";

globalThis.IS_REACT_ACT_ENVIRONMENT = true;

describe("camera detection debugger authorization", () => {
  let root: Root | undefined;

  // render one authorization recovery request
  const renderAuthorization = async (
    navigate = vi.fn(),
    search = "?authorizeCameraDetectionDebugger=benchmarks",
    recovery?: Record<string, unknown>,
    framed = false,
    environment = "development",
    baseUrl?: string
  ): Promise<ReturnType<typeof vi.fn>> => {
    // seed one full-page recovery envelope
    if (recovery) {
      sessionStorage.setItem(
        CAMERA_DETECTION_DEBUGGER_RECOVERY_KEY,
        JSON.stringify(recovery)
      );
    }
    const container = document.createElement("div");
    document.body.append(container);
    root = createRoot(container);
    const renderRoot = root;

    await act(async () => {
      renderRoot.render(
        <CameraDetectionDebuggerAuthorization
          baseUrl={baseUrl}
          environment={environment}
          framed={framed}
          navigate={navigate}
          search={search}
        />
      );
      // flush authorization effect
      await Promise.resolve();
    });
    return navigate;
  };

  afterEach(() => {
    act(() => root?.unmount());
    root = undefined;
    auth.getAccessTokenSilently.mockReset();
    auth.getAccessTokenSilently.mockResolvedValue("fresh-owner-token");
    auth.isAuthenticated = true;
    auth.isLoading = false;
    auth.loginWithPopup.mockReset();
    auth.loginWithPopup.mockResolvedValue(undefined);
    auth.loginWithRedirect.mockReset();
    auth.loginWithRedirect.mockResolvedValue(undefined);
    sessionStorage.clear();
    document.body.innerHTML = "";
  });

  // recover sessions on the production-built hosted development release
  it("refreshes diagnostic authorization on the hosted development origin", async () => {
    const navigate = vi.fn();
    await renderAuthorization(
      navigate,
      "?authorizeCameraDetectionDebugger=ai",
      undefined,
      false,
      "production",
      "https://dev.ferry.fyi"
    );
    expect(auth.getAccessTokenSilently).toHaveBeenCalledWith({
      cacheMode: "off",
    });
    expect(sessionStorage.getItem(CAMERA_DETECTION_DEBUGGER_TOKEN_KEY)).toBe(
      "fresh-owner-token"
    );
    expect(navigate).toHaveBeenCalledWith("/dev/camera-detection/ai");
  });

  // keep the hosted development exception exact and closed elsewhere
  it.each([
    "https://ferry.fyi",
    "https://dev.ferry.fyi.attacker.example",
    "http://dev.ferry.fyi",
  ])(
    "does not recover debugger authorization for a production build at %s",
    async (baseUrl) => {
      const navigate = vi.fn();
      await renderAuthorization(
        navigate,
        "?authorizeCameraDetectionDebugger=ai",
        undefined,
        false,
        "production",
        baseUrl
      );
      expect(auth.getAccessTokenSilently).not.toHaveBeenCalled();
      expect(navigate).not.toHaveBeenCalled();
    }
  );

  // silent token refresh contract
  it("refreshes the owner token and returns to benchmark labels", async () => {
    const navigate = await renderAuthorization();

    expect(auth.getAccessTokenSilently).toHaveBeenCalledWith({
      cacheMode: "off",
    });
    expect(sessionStorage.getItem(CAMERA_DETECTION_DEBUGGER_TOKEN_KEY)).toBe(
      "fresh-owner-token"
    );
    expect(
      sessionStorage.getItem(
        CAMERA_DETECTION_DEBUGGER_AUTHORIZATION_REFRESHED_KEY
      )
    ).toBe("true");
    expect(navigate).toHaveBeenCalledWith("/dev/camera-detection/benchmarks");
  });

  // ai return route contract
  it("refreshes the owner token and returns to AI diagnostics", async () => {
    const navigate = vi.fn();
    await renderAuthorization(navigate, "?authorizeCameraDetectionDebugger=ai");

    expect(sessionStorage.getItem(CAMERA_DETECTION_DEBUGGER_TOKEN_KEY)).toBe(
      "fresh-owner-token"
    );
    expect(navigate).toHaveBeenCalledWith("/dev/camera-detection/ai");
  });

  // deep recovery route contract
  it.each([
    [
      "editor",
      "/dev/camera-detection/editor?camera=9172&filter=reviewed#workspace",
    ],
    ["benchmarks", "/dev/camera-detection?frame=test-clover-lane-001#labels"],
    ["ai", "/dev/camera-detection/ai?runId=run-17#result"],
    ["capture", "/dev/camera-detection/capture?camera=9048#run"],
  ])("returns %s authorization to its saved workspace", async (mode, path) => {
    const nonce = `recovery-${mode}`;
    const recovery = {
      createdAt: Date.now(),
      mode,
      nonce,
      pendingSave: {
        body: '{"schemaVersion":1}',
        path: "/save-benchmark-labels",
      },
      returnPath: path,
      version: 1,
      workspace: { cameraId: "9172" },
    };
    sessionStorage.setItem(
      CAMERA_DETECTION_DEBUGGER_AUTHORIZATION_ATTEMPT_KEY,
      "true"
    );
    sessionStorage.setItem(
      CAMERA_DETECTION_DEBUGGER_INTERACTIVE_ATTEMPT_KEY,
      nonce
    );

    const navigate = await renderAuthorization(
      vi.fn(),
      `?authorizeCameraDetectionDebugger=${mode}`,
      recovery
    );

    expect(navigate).toHaveBeenCalledWith(path);
    expect(
      sessionStorage.getItem(
        CAMERA_DETECTION_DEBUGGER_AUTHORIZATION_REFRESHED_KEY
      )
    ).toBe(nonce);
    expect(sessionStorage.getItem(CAMERA_DETECTION_DEBUGGER_RECOVERY_KEY)).toBe(
      JSON.stringify(recovery)
    );
    expect(
      sessionStorage.getItem(
        CAMERA_DETECTION_DEBUGGER_AUTHORIZATION_ATTEMPT_KEY
      )
    ).toBe("true");
    expect(
      sessionStorage.getItem(CAMERA_DETECTION_DEBUGGER_INTERACTIVE_ATTEMPT_KEY)
    ).toBeNull();
  });

  // stale intent boundary
  it("returns to a stale deep workspace without acknowledging its save intent", async () => {
    const recovery = {
      createdAt: Date.now() - CAMERA_DETECTION_DEBUGGER_RECOVERY_TTL_MS - 1,
      mode: "benchmarks",
      nonce: "stale-recovery",
      pendingSave: {
        body: '{"schemaVersion":1}',
        path: "/save-benchmark-labels",
      },
      returnPath: "/dev/camera-detection/benchmarks?frame=old#labels",
      version: 1,
      workspace: { frameId: "old" },
    };

    const navigate = await renderAuthorization(
      vi.fn(),
      "?authorizeCameraDetectionDebugger=benchmarks",
      recovery
    );

    expect(navigate).toHaveBeenCalledWith(recovery.returnPath);
    expect(
      sessionStorage.getItem(
        CAMERA_DETECTION_DEBUGGER_AUTHORIZATION_REFRESHED_KEY
      )
    ).toBe("true");
    expect(
      sessionStorage.getItem(
        CAMERA_DETECTION_DEBUGGER_AUTHORIZATION_REFRESHED_KEY
      )
    ).not.toBe(recovery.nonce);
    expect(sessionStorage.getItem(CAMERA_DETECTION_DEBUGGER_RECOVERY_KEY)).toBe(
      JSON.stringify(recovery)
    );
  });

  // future recovery rejection contract
  it("rejects a future recovery timestamp", async () => {
    const recovery = {
      createdAt: Date.now() + 60_000,
      mode: "editor",
      nonce: "future-recovery",
      returnPath: "/dev/camera-detection/editor?camera=9172#workspace",
      version: 1,
      workspace: { cameraId: "9172" },
    };

    const navigate = await renderAuthorization(
      vi.fn(),
      "?authorizeCameraDetectionDebugger=editor",
      recovery
    );

    expect(navigate).toHaveBeenCalledWith("/dev/camera-detection/editor");
    expect(
      sessionStorage.getItem(
        CAMERA_DETECTION_DEBUGGER_AUTHORIZATION_REFRESHED_KEY
      )
    ).toBe("true");
  });

  // forged recovery fallback contract
  it("ignores a mismatched recovery route without discarding it", async () => {
    const recovery = {
      createdAt: Date.now(),
      mode: "ai",
      nonce: "forged-recovery",
      returnPath: "/dev/camera-detection/editor?camera=9172#workspace",
      version: 1,
      workspace: {},
    };

    const navigate = await renderAuthorization(
      vi.fn(),
      "?authorizeCameraDetectionDebugger=ai",
      recovery
    );

    expect(navigate).toHaveBeenCalledWith("/dev/camera-detection/ai");
    expect(
      sessionStorage.getItem(
        CAMERA_DETECTION_DEBUGGER_AUTHORIZATION_REFRESHED_KEY
      )
    ).toBe("true");
    expect(sessionStorage.getItem(CAMERA_DETECTION_DEBUGGER_RECOVERY_KEY)).toBe(
      JSON.stringify(recovery)
    );
  });

  // interactive login fallback contract
  it("starts login when the browser session is no longer authenticated", async () => {
    auth.isAuthenticated = false;
    await renderAuthorization();

    expect(auth.getAccessTokenSilently).not.toHaveBeenCalled();
    expect(auth.loginWithRedirect).toHaveBeenCalledWith({
      appState: {
        redirectPath: "/?authorizeCameraDetectionDebugger=benchmarks",
      },
    });
  });

  // framed popup gesture contract
  it("waits for a click before opening framed owner login", async () => {
    auth.isAuthenticated = false;
    auth.getAccessTokenSilently.mockResolvedValueOnce("popup-owner-token");

    const navigate = await renderAuthorization(
      vi.fn(),
      "?authorizeCameraDetectionDebugger=benchmarks",
      undefined,
      true
    );

    expect(auth.loginWithPopup).not.toHaveBeenCalled();
    expect(auth.loginWithRedirect).not.toHaveBeenCalled();
    expect(
      sessionStorage.getItem(CAMERA_DETECTION_DEBUGGER_INTERACTIVE_ATTEMPT_KEY)
    ).toBeNull();
    const button = document.querySelector("button") as HTMLButtonElement;
    expect(button.textContent).toContain("Continue secure owner login");

    await act(async () => {
      button.click();
      await Promise.resolve();
      await Promise.resolve();
    });

    expect(auth.loginWithPopup).toHaveBeenCalledOnce();
    expect(auth.loginWithRedirect).not.toHaveBeenCalled();
    expect(auth.getAccessTokenSilently).toHaveBeenCalledWith({
      cacheMode: "off",
    });
    expect(sessionStorage.getItem(CAMERA_DETECTION_DEBUGGER_TOKEN_KEY)).toBe(
      "popup-owner-token"
    );
    expect(
      sessionStorage.getItem(CAMERA_DETECTION_DEBUGGER_INTERACTIVE_ATTEMPT_KEY)
    ).toBeNull();
    expect(navigate).toHaveBeenCalledWith("/dev/camera-detection/benchmarks");
  });

  // framed popup retry contract
  it("does not consume the recovery attempt when framed popup login fails", async () => {
    const consoleError = vi.spyOn(console, "error").mockImplementation(vi.fn());
    auth.isAuthenticated = false;
    auth.getAccessTokenSilently.mockRejectedValueOnce({
      error: "login_required",
    });

    await renderAuthorization(
      vi.fn(),
      "?authorizeCameraDetectionDebugger=editor",
      undefined,
      true
    );
    const button = document.querySelector("button") as HTMLButtonElement;

    await act(async () => {
      button.click();
      await Promise.resolve();
      await Promise.resolve();
    });

    expect(
      sessionStorage.getItem(CAMERA_DETECTION_DEBUGGER_INTERACTIVE_ATTEMPT_KEY)
    ).toBeNull();
    expect(auth.loginWithPopup).toHaveBeenCalledOnce();
    expect(document.querySelector("button")?.textContent).toContain(
      "Continue secure owner login"
    );
    expect(document.querySelector('[role="alert"]')?.textContent).toContain(
      "could not be renewed"
    );
    expect(consoleError).toHaveBeenCalledWith(
      "Camera detector interactive authorization failed"
    );
  });

  // fixed bridge url contract
  it("does not copy recovery fields into the interactive login url", async () => {
    auth.isAuthenticated = false;

    await renderAuthorization(
      vi.fn(),
      "?authorizeCameraDetectionDebugger=editor&returnPath=https://attacker.example"
    );

    expect(auth.loginWithRedirect).toHaveBeenCalledWith({
      appState: {
        redirectPath: "/?authorizeCameraDetectionDebugger=editor",
      },
    });
  });

  // interactive remount loop guard
  it("starts interactive login only once for one recovery nonce", async () => {
    const recovery = {
      createdAt: Date.now(),
      mode: "editor",
      nonce: "interactive-recovery",
      returnPath: "/dev/camera-detection/editor?camera=9172#workspace",
      version: 1,
      workspace: { cameraId: "9172" },
    };
    auth.isAuthenticated = false;

    await renderAuthorization(
      vi.fn(),
      "?authorizeCameraDetectionDebugger=editor",
      recovery
    );
    act(() => root?.unmount());
    root = undefined;
    await renderAuthorization(
      vi.fn(),
      "?authorizeCameraDetectionDebugger=editor"
    );

    expect(auth.loginWithRedirect).toHaveBeenCalledOnce();
    expect(
      sessionStorage.getItem(CAMERA_DETECTION_DEBUGGER_INTERACTIVE_ATTEMPT_KEY)
    ).toBe(recovery.nonce);
    expect(document.querySelector('[role="alert"]')?.textContent).toContain(
      "Return to detector and retry"
    );
    expect(
      document.querySelector('[role="alert"] a')?.getAttribute("href")
    ).toBe(recovery.returnPath);
  });

  // forged recovery link boundary
  it("links malformed recovery back to the canonical detector route", async () => {
    const recovery = {
      createdAt: Date.now(),
      mode: "editor",
      nonce: "forged-link-recovery",
      returnPath: "https://attacker.example/dev/camera-detection/editor",
      version: 1,
      workspace: { cameraId: "9172" },
    };
    auth.isAuthenticated = false;

    await renderAuthorization(
      vi.fn(),
      "?authorizeCameraDetectionDebugger=editor",
      recovery
    );
    act(() => root?.unmount());
    root = undefined;
    await renderAuthorization(
      vi.fn(),
      "?authorizeCameraDetectionDebugger=editor"
    );

    const returnLink = document.querySelector('[role="alert"] a');
    expect(auth.loginWithRedirect).toHaveBeenCalledOnce();
    expect(returnLink?.getAttribute("href")).toBe(
      "/dev/camera-detection/editor"
    );
    expect(returnLink?.getAttribute("href")).not.toContain("attacker.example");
  });

  // expired session fallback contract
  it("starts login when silent token refresh fails", async () => {
    auth.getAccessTokenSilently.mockRejectedValueOnce({
      error: "login_required",
    });

    await renderAuthorization();

    expect(auth.loginWithRedirect).toHaveBeenCalledWith({
      appState: {
        redirectPath: "/?authorizeCameraDetectionDebugger=benchmarks",
      },
    });
  });

  // missing session fallback contract
  it("starts login instead of stalling when the SDK returns no token", async () => {
    auth.getAccessTokenSilently.mockResolvedValueOnce(undefined);

    const navigate = await renderAuthorization();

    expect(auth.loginWithRedirect).toHaveBeenCalledWith({
      appState: {
        redirectPath: "/?authorizeCameraDetectionDebugger=benchmarks",
      },
    });
    expect(
      sessionStorage.getItem(CAMERA_DETECTION_DEBUGGER_TOKEN_KEY)
    ).toBeNull();
    expect(navigate).not.toHaveBeenCalled();
  });

  // empty token recovery guard
  it("retains recovery state when the SDK returns an empty token", async () => {
    const recovery = {
      createdAt: Date.now(),
      mode: "editor",
      nonce: "empty-token-recovery",
      returnPath: "/dev/camera-detection/editor?camera=9172#workspace",
      version: 1,
      workspace: { cameraId: "9172" },
    };
    auth.getAccessTokenSilently.mockResolvedValueOnce("");

    const navigate = await renderAuthorization(
      vi.fn(),
      "?authorizeCameraDetectionDebugger=editor",
      recovery
    );

    expect(auth.loginWithRedirect).toHaveBeenCalledWith({
      appState: {
        redirectPath: "/?authorizeCameraDetectionDebugger=editor",
      },
    });
    expect(sessionStorage.getItem(CAMERA_DETECTION_DEBUGGER_RECOVERY_KEY)).toBe(
      JSON.stringify(recovery)
    );
    expect(
      sessionStorage.getItem(CAMERA_DETECTION_DEBUGGER_TOKEN_KEY)
    ).toBeNull();
    expect(navigate).not.toHaveBeenCalled();
  });

  // empty token remount loop guard
  it("does not restart empty-token login after a bridge remount", async () => {
    auth.getAccessTokenSilently.mockResolvedValue("");

    await renderAuthorization(
      vi.fn(),
      "?authorizeCameraDetectionDebugger=capture"
    );
    act(() => root?.unmount());
    root = undefined;
    await renderAuthorization(
      vi.fn(),
      "?authorizeCameraDetectionDebugger=capture"
    );

    expect(auth.getAccessTokenSilently).toHaveBeenCalledTimes(2);
    expect(auth.loginWithRedirect).toHaveBeenCalledOnce();
    expect(
      sessionStorage.getItem(CAMERA_DETECTION_DEBUGGER_INTERACTIVE_ATTEMPT_KEY)
    ).toBe("legacy:capture");
    expect(document.querySelector('[role="alert"]')?.textContent).toContain(
      "Return to detector and retry"
    );
  });

  // transient refresh failure contract
  it("does not force login after a transient silent refresh failure", async () => {
    const consoleError = vi.spyOn(console, "error").mockImplementation(vi.fn());
    auth.getAccessTokenSilently.mockRejectedValueOnce(
      new Error("Auth0 request timed out")
    );

    const navigate = await renderAuthorization();

    expect(auth.loginWithRedirect).not.toHaveBeenCalled();
    expect(navigate).not.toHaveBeenCalled();
    expect(consoleError).toHaveBeenCalledWith(
      "Camera detector silent authorization failed"
    );
    expect(document.querySelector('[role="alert"]')?.textContent).toContain(
      "Return to detector and retry"
    );
    consoleError.mockRestore();
  });

  // transient recovery retention contract
  it("retains a draft envelope after a transient recovery failure", async () => {
    const recovery = {
      createdAt: Date.now(),
      mode: "capture",
      nonce: "transient-recovery",
      returnPath: "/dev/camera-detection/capture?camera=9048#run",
      version: 1,
      workspace: { selectedCameraIds: ["9048"] },
    };
    sessionStorage.setItem(
      CAMERA_DETECTION_DEBUGGER_AUTHORIZATION_ATTEMPT_KEY,
      "true"
    );
    sessionStorage.setItem(
      CAMERA_DETECTION_DEBUGGER_INTERACTIVE_ATTEMPT_KEY,
      recovery.nonce
    );
    const consoleError = vi.spyOn(console, "error").mockImplementation(vi.fn());
    auth.getAccessTokenSilently.mockRejectedValueOnce(
      new Error("Auth0 request timed out")
    );

    const navigate = await renderAuthorization(
      vi.fn(),
      "?authorizeCameraDetectionDebugger=capture",
      recovery
    );

    expect(auth.loginWithRedirect).not.toHaveBeenCalled();
    expect(navigate).not.toHaveBeenCalled();
    expect(sessionStorage.getItem(CAMERA_DETECTION_DEBUGGER_RECOVERY_KEY)).toBe(
      JSON.stringify(recovery)
    );
    expect(
      sessionStorage.getItem(
        CAMERA_DETECTION_DEBUGGER_AUTHORIZATION_ATTEMPT_KEY
      )
    ).toBe("true");
    expect(
      sessionStorage.getItem(CAMERA_DETECTION_DEBUGGER_INTERACTIVE_ATTEMPT_KEY)
    ).toBe(recovery.nonce);
    expect(document.querySelector('[role="alert"]')?.textContent).toContain(
      "Return to detector and retry"
    );
    consoleError.mockRestore();
  });
});
