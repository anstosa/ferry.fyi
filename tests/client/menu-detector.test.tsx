// @vitest-environment jsdom

import React, { act } from "react";
import { createRoot, type Root } from "react-dom/client";
import { renderToStaticMarkup } from "react-dom/server";
import { MemoryRouter } from "react-router-dom";
import { afterEach, describe, expect, it, vi } from "vitest";

const auth = vi.hoisted(() => ({
  getAccessTokenSilently: vi.fn(() => Promise.resolve("access-token")),
  isAuthenticated: true,
  loginWithPopup: vi.fn(),
  loginWithRedirect: vi.fn(),
  user: { email: "anstosa@gmail.com" } as { email: string } | undefined,
}));
const appAuth = vi.hoisted(() => ({ loginWithAppFlow: vi.fn() }));

vi.mock("@auth0/auth0-react", () => ({ useAuth0: () => auth }));
vi.mock("@capacitor/browser", () => ({ Browser: { open: vi.fn() } }));
vi.mock("@capacitor/share", () => ({
  Share: { canShare: vi.fn(() => Promise.resolve({ value: false })) },
}));
vi.mock("~/lib/appInstall", () => ({
  getBrowserInstallPlatform: vi.fn(() => null),
  requestInstallPrompt: vi.fn(),
}));
vi.mock("~/lib/auth", () => ({
  getConfiguredAuth0RedirectUri: vi.fn(() => "http://localhost/callback"),
  loginWithAppFlow: appAuth.loginWithAppFlow,
}));
vi.mock("~/lib/device", () => ({
  isInstalledApp: vi.fn(() => true),
  useDevice: vi.fn(() => ({ isNativeMobile: false })),
}));
vi.mock("~/lib/featureFlags", () => ({
  useFeatureFlags: vi.fn(() => ({ leaderboardsEnabled: false })),
}));

import {
  CAMERA_DETECTION_DEBUGGER_AUTHORIZATION_ATTEMPT_KEY,
  CAMERA_DETECTION_DEBUGGER_AUTHORIZATION_REFRESHED_KEY,
  CAMERA_DETECTION_DEBUGGER_INTERACTIVE_ATTEMPT_KEY,
  CAMERA_DETECTION_DEBUGGER_PATH,
  CAMERA_DETECTION_DEBUGGER_RECOVERY_KEY,
  CAMERA_DETECTION_DEBUGGER_TOKEN_KEY,
  clearCameraDetectionDebuggerAuthorization,
  getCameraDetectionDebuggerAuthorizationReturnPath,
  openCameraDetectionDebugger,
} from "../../client/lib/cameraDetectionDebugger";
import { Menu } from "../../client/views/Menu";

globalThis.IS_REACT_ACT_ENVIRONMENT = true;

let root: Root | undefined;

// render one menu environment
const renderMenu = (environment: string, email: string): string => {
  auth.user = { email };
  return renderToStaticMarkup(
    <MemoryRouter>
      <Menu
        environment={environment}
        hasTopBanner={false}
        isOpen
        onClose={vi.fn()}
        onOpen={vi.fn()}
      />
    </MemoryRouter>
  );
};

afterEach(() => {
  act(() => root?.unmount());
  root = undefined;
  document.body.innerHTML = "";
  auth.isAuthenticated = true;
  auth.user = { email: "anstosa@gmail.com" };
  sessionStorage.clear();
  vi.clearAllMocks();
});

describe("Detector menu shortcut", () => {
  // bounded authorization routes
  it("maps only supported debugger authorization returns", () => {
    expect(
      getCameraDetectionDebuggerAuthorizationReturnPath(
        "?authorizeCameraDetectionDebugger=editor"
      )
    ).toBe("/dev/camera-detection/editor");
    expect(
      getCameraDetectionDebuggerAuthorizationReturnPath(
        "?authorizeCameraDetectionDebugger=https://example.com"
      )
    ).toBeNull();
    expect(
      getCameraDetectionDebuggerAuthorizationReturnPath(
        "?authorizeCameraDetectionDebugger=toString"
      )
    ).toBeNull();
  });

  // bounded recovery route validation
  it.each([
    "https://attacker.example/dev/camera-detection/editor",
    "//attacker.example/dev/camera-detection/editor",
    "/dev/camera-detection/editor/%2e%2e/ai",
    "/dev/camera-detection/ai?camera=9172",
  ])("rejects a forged editor recovery path %s", (returnPath) => {
    const recovery = JSON.stringify({
      createdAt: Date.now(),
      mode: "editor",
      nonce: "forged-editor-recovery",
      returnPath,
      version: 1,
      workspace: {},
    });

    expect(
      getCameraDetectionDebuggerAuthorizationReturnPath(
        "?authorizeCameraDetectionDebugger=editor",
        recovery
      )
    ).toBe("/dev/camera-detection/editor");
  });

  // exact recovery envelope contract
  it("rejects mismatched and malformed recovery envelopes", () => {
    const mismatched = JSON.stringify({
      createdAt: Date.now(),
      mode: "ai",
      nonce: "mismatched-recovery",
      returnPath: "/dev/camera-detection/ai?runId=17",
      version: 1,
      workspace: {},
    });
    const extraField = JSON.stringify({
      createdAt: Date.now(),
      extra: true,
      mode: "editor",
      nonce: "extra-field-recovery",
      returnPath: "/dev/camera-detection/editor?camera=9172",
      version: 1,
      workspace: {},
    });
    const missingTimestamp = JSON.stringify({
      mode: "editor",
      nonce: "missing-timestamp-recovery",
      returnPath: "/dev/camera-detection/editor?camera=9172",
      version: 1,
      workspace: {},
    });

    expect(
      getCameraDetectionDebuggerAuthorizationReturnPath(
        "?authorizeCameraDetectionDebugger=editor",
        mismatched
      )
    ).toBe("/dev/camera-detection/editor");
    expect(
      getCameraDetectionDebuggerAuthorizationReturnPath(
        "?authorizeCameraDetectionDebugger=editor",
        extraField
      )
    ).toBe("/dev/camera-detection/editor");
    expect(
      getCameraDetectionDebuggerAuthorizationReturnPath(
        "?authorizeCameraDetectionDebugger=editor",
        missingTimestamp
      )
    ).toBe("/dev/camera-detection/editor");
  });

  // visibility boundary
  it("shows only for the owner in development", () => {
    expect(renderMenu("development", "anstosa@gmail.com")).toContain(
      ">Detector<"
    );
    expect(renderMenu("production", "anstosa@gmail.com")).not.toContain(
      ">Detector<"
    );
    expect(renderMenu("development", "passenger@example.com")).not.toContain(
      ">Detector<"
    );
  });

  // retain deep links through interactive login
  it.each([
    [
      "/admin?placement=schedule--5--14&tab=ads#admin-ad-placement",
      "/admin?placement=schedule--5--14&tab=ads#admin-ad-placement",
    ],
    [
      "/clinton/mukilteo/navigation?tripMode=walk#anchor&tripAddress=Private+House",
      "/clinton/mukilteo/navigation?tripMode=walk#anchor",
    ],
    [
      "/clinton/mukilteo/navigation?tripMode=drive&tripBuffer=5#anchor",
      "/clinton/mukilteo/navigation?tripMode=walk&tripBuffer=12#anchor",
      "/clinton/mukilteo/navigation?tripMode=walk&tripBuffer=12#anchor&tripAddress=Private+House",
    ],
  ])(
    "preserves non-private login return fields in %s",
    async (inputPath, expectedPath, updatedPath?: string) => {
      auth.isAuthenticated = false;
      auth.user = undefined;
      const container = document.createElement("div");
      document.body.appendChild(container);
      root = createRoot(container);
      window.history.replaceState(null, "", inputPath);

      await act(async () => {
        root?.render(
          <MemoryRouter initialEntries={[inputPath]}>
            <Menu
              hasTopBanner={false}
              isOpen
              onClose={vi.fn()}
              onOpen={vi.fn()}
            />
          </MemoryRouter>
        );
        await Promise.resolve();
      });

      // emulate control edits without rerendering the sibling menu or its router
      if (updatedPath) {
        window.history.replaceState(window.history.state, "", updatedPath);
      }

      const login = [...container.querySelectorAll("span")]
        .find((label) => label.textContent === "Log In")
        ?.closest("div");
      await act(async () => {
        login?.click();
        await Promise.resolve();
      });

      expect(appAuth.loginWithAppFlow).toHaveBeenCalledWith(
        expect.objectContaining({
          options: expect.objectContaining({
            appState: {
              redirectPath: expectedPath,
            },
          }),
        })
      );
    }
  );

  // authorization bridge
  it("stores owner authorization before opening benchmark labels", async () => {
    const navigate = vi.fn();
    const getAccessToken = vi.fn(() => Promise.resolve("owner-token"));
    sessionStorage.setItem(
      CAMERA_DETECTION_DEBUGGER_AUTHORIZATION_ATTEMPT_KEY,
      "true"
    );
    sessionStorage.setItem(
      CAMERA_DETECTION_DEBUGGER_AUTHORIZATION_REFRESHED_KEY,
      "true"
    );
    sessionStorage.setItem(
      CAMERA_DETECTION_DEBUGGER_RECOVERY_KEY,
      '{"stale":true}'
    );
    sessionStorage.setItem(
      CAMERA_DETECTION_DEBUGGER_INTERACTIVE_ATTEMPT_KEY,
      "legacy:benchmarks"
    );

    await openCameraDetectionDebugger(getAccessToken, navigate);

    expect(sessionStorage.getItem(CAMERA_DETECTION_DEBUGGER_TOKEN_KEY)).toBe(
      "owner-token"
    );
    expect(CAMERA_DETECTION_DEBUGGER_PATH).toBe(
      "/dev/camera-detection/benchmarks"
    );
    expect(
      sessionStorage.getItem(
        CAMERA_DETECTION_DEBUGGER_AUTHORIZATION_ATTEMPT_KEY
      )
    ).toBeNull();
    expect(
      sessionStorage.getItem(
        CAMERA_DETECTION_DEBUGGER_AUTHORIZATION_REFRESHED_KEY
      )
    ).toBeNull();
    expect(
      sessionStorage.getItem(CAMERA_DETECTION_DEBUGGER_RECOVERY_KEY)
    ).toBeNull();
    expect(
      sessionStorage.getItem(CAMERA_DETECTION_DEBUGGER_INTERACTIVE_ATTEMPT_KEY)
    ).toBeNull();
    expect(navigate).toHaveBeenCalledWith(CAMERA_DETECTION_DEBUGGER_PATH);
  });

  // account boundary cleanup
  it("clears all detector authorization recovery state", () => {
    sessionStorage.setItem(CAMERA_DETECTION_DEBUGGER_TOKEN_KEY, "owner-token");
    sessionStorage.setItem(
      CAMERA_DETECTION_DEBUGGER_AUTHORIZATION_ATTEMPT_KEY,
      "true"
    );
    sessionStorage.setItem(
      CAMERA_DETECTION_DEBUGGER_AUTHORIZATION_REFRESHED_KEY,
      "recovery-nonce"
    );
    sessionStorage.setItem(
      CAMERA_DETECTION_DEBUGGER_RECOVERY_KEY,
      '{"workspace":{}}'
    );
    sessionStorage.setItem(
      CAMERA_DETECTION_DEBUGGER_INTERACTIVE_ATTEMPT_KEY,
      "legacy:benchmarks"
    );

    clearCameraDetectionDebuggerAuthorization();

    expect(sessionStorage.length).toBe(0);
  });

  // explicit launch token guard
  it("does not navigate or store an empty launch token", async () => {
    const navigate = vi.fn();
    sessionStorage.setItem(
      CAMERA_DETECTION_DEBUGGER_RECOVERY_KEY,
      '{"stale":true}'
    );

    await expect(
      openCameraDetectionDebugger(() => Promise.resolve(""), navigate)
    ).rejects.toThrow("returned no access token");

    expect(navigate).not.toHaveBeenCalled();
    expect(
      sessionStorage.getItem(CAMERA_DETECTION_DEBUGGER_TOKEN_KEY)
    ).toBeNull();
    expect(
      sessionStorage.getItem(CAMERA_DETECTION_DEBUGGER_RECOVERY_KEY)
    ).toBeNull();
  });
});
