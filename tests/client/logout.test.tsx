// @vitest-environment jsdom

import React, { act } from "react";
import { createRoot, Root } from "react-dom/client";
import { MemoryRouter, Route, Routes } from "react-router-dom";
import { afterEach, describe, expect, it, vi } from "vitest";

globalThis.IS_REACT_ACT_ENVIRONMENT = true;
// expose one mutable auth fixture
const auth = vi.hoisted(() => ({
  getAccessTokenSilently: vi.fn(async () => "access-token"),
  getIdTokenClaims: vi.fn<() => Promise<{ sub: string } | undefined>>(
    () => Promise.resolve({ sub: "auth0|rider" })
  ),
  logout: vi.fn(),
  user: { sub: "auth0|rider" },
  isAuthenticated: true,
  isLoading: false
}));
// expose one automatic cleanup fixture
const automatic = vi.hoisted(() => ({
  disableAutomaticLeaderboardAccount: vi.fn(() => Promise.resolve()),
}));
const notifications = vi.hoisted(() => ({
  detachDeviceNotifications: vi.fn(async () => undefined)
}));
vi.mock("~/lib/push", () => notifications);
vi.mock("@auth0/auth0-react", () => ({ useAuth0: () => auth }));
vi.mock("~/lib/leaderboardAutomatic", () => automatic);
vi.mock("~/components/Splash", () => ({
  // splash fixture
  Splash: ({ children }: { children: React.ReactNode }) => (
    <div>{children}</div>
  ),
}));

import { CAMERA_DETECTION_DEBUGGER_TOKEN_KEY } from "../../client/lib/cameraDetectionDebugger";
import { Logout } from "../../client/views/Logout";

let root: Root | undefined;

// logout route render
const renderLogout = (): HTMLDivElement => {
  const container = document.createElement("div");
  document.body.appendChild(container);
  root = createRoot(container);
  act(() => {
    root?.render(
      <MemoryRouter initialEntries={["/logout"]}>
        <Routes>
          <Route element={<Logout />} path="/logout" />
          <Route element={<p>Home page</p>} path="/" />
        </Routes>
      </MemoryRouter>
    );
  });
  return container;
};

describe("Logout", () => {
  // reset logout fixture
  afterEach(() => {
    act(() => root?.unmount());
    root = undefined;
    document.body.innerHTML = "";
    auth.logout.mockReset();
    auth.getIdTokenClaims.mockReset().mockResolvedValue({ sub: "auth0|rider" });
    auth.user = { sub: "auth0|rider" };
    auth.isAuthenticated = true;
    notifications.detachDeviceNotifications
      .mockReset()
      .mockResolvedValue(undefined);
    automatic.disableAutomaticLeaderboardAccount
      .mockReset()
      .mockResolvedValue(undefined);
    sessionStorage.clear();
  });

  it("clears local authentication and returns home", async () => {
    auth.user = { sub: "auth0|bob" };
    auth.getIdTokenClaims.mockResolvedValue({ sub: "auth0|bob" });
    auth.logout.mockResolvedValue(undefined);
    sessionStorage.setItem(
      CAMERA_DETECTION_DEBUGGER_TOKEN_KEY,
      "owner-access-token"
    );
    const container = renderLogout();

    await act(async () => {
      await Promise.resolve();
      await Promise.resolve();
    });

    expect(auth.logout).toHaveBeenCalledOnce();
    expect(automatic.disableAutomaticLeaderboardAccount).toHaveBeenCalledWith(
      "identity_lost",
      "auth0|bob",
      expect.any(Function),
      expect.any(Function)
    );
    // exercise the guarded token provider passed to session cleanup
    const getToken = automatic.disableAutomaticLeaderboardAccount.mock
      .calls[0][3] as () => Promise<string>;
    await expect(getToken()).resolves.toBe("access-token");
    expect(auth.getAccessTokenSilently).toHaveBeenCalledOnce();
    expect(auth.logout).toHaveBeenCalledWith({ openUrl: false });
    expect(
      sessionStorage.getItem(CAMERA_DETECTION_DEBUGGER_TOKEN_KEY)
    ).toBeNull();
    expect(container.textContent).toContain("Home page");
  });

  // retain auth while exact account notification detach is awaiting commit
  it("does not clear auth until the notification detach completes", async () => {
    const detached = Promise.withResolvers<void>();
    notifications.detachDeviceNotifications.mockReturnValueOnce(
      detached.promise
    );
    auth.logout.mockResolvedValue(undefined);
    renderLogout();
    await vi.waitFor(() =>
      expect(notifications.detachDeviceNotifications).toHaveBeenCalledWith(
        "auth0|rider",
        false
      )
    );
    expect(auth.logout).not.toHaveBeenCalled();
    await act(async () => detached.resolve());
    expect(auth.logout).toHaveBeenCalledOnce();
  });

  it.each([true, false])("blocks stale Alice logout when Bob owns the shared SDK session (authenticated %s)", async (isAuthenticated) => {
    auth.user = { sub: "auth0|alice" };
    auth.isAuthenticated = isAuthenticated;
    auth.getIdTokenClaims.mockResolvedValue({ sub: "auth0|bob" });
    const consoleError = vi.spyOn(console, "error").mockImplementation(vi.fn());
    const container = renderLogout();
    await act(async () => undefined);
    expect(auth.logout).not.toHaveBeenCalled();
    expect(notifications.detachDeviceNotifications).not.toHaveBeenCalled();
    expect(automatic.disableAutomaticLeaderboardAccount).not.toHaveBeenCalled();
    expect(container.querySelector('[role="alert"]')).not.toBeNull();
    consoleError.mockRestore();
  });

  it("keeps a current signed-in owner authenticated when voluntary detach is offline", async () => {
    auth.user = { sub: "auth0|bob" };
    auth.getIdTokenClaims.mockResolvedValue({ sub: "auth0|bob" });
    notifications.detachDeviceNotifications.mockRejectedValueOnce(new Error("offline"));
    const consoleError = vi.spyOn(console, "error").mockImplementation(vi.fn());
    const container = renderLogout();
    await act(async () => undefined);
    expect(notifications.detachDeviceNotifications).toHaveBeenCalledWith("auth0|bob", false);
    expect(auth.logout).not.toHaveBeenCalled();
    expect(container.querySelector('[role="alert"]')).not.toBeNull();
    consoleError.mockRestore();
  });

  it("does not clear Bob's session if it replaces Alice while detach is awaiting commit", async () => {
    auth.user = { sub: "auth0|alice" };
    auth.getIdTokenClaims.mockResolvedValue({ sub: "auth0|alice" });
    const detached = Promise.withResolvers<void>();
    notifications.detachDeviceNotifications.mockReturnValueOnce(detached.promise);
    const consoleError = vi.spyOn(console, "error").mockImplementation(vi.fn());
    const container = renderLogout();
    await vi.waitFor(() => expect(notifications.detachDeviceNotifications).toHaveBeenCalledWith("auth0|alice", false));
    auth.getIdTokenClaims.mockResolvedValue({ sub: "auth0|bob" });
    await act(async () => detached.resolve());
    expect(auth.logout).not.toHaveBeenCalled();
    expect(container.querySelector('[role="alert"]')).not.toBeNull();
    consoleError.mockRestore();
  });

  it("passes the previous owner to forced detach when the shared session is already absent offline", async () => {
    auth.isAuthenticated = false;
    auth.getIdTokenClaims.mockResolvedValue(undefined);
    const online = vi.spyOn(navigator, "onLine", "get").mockReturnValue(false);
    const container = renderLogout();
    await act(async () => undefined);
    expect(notifications.detachDeviceNotifications).toHaveBeenCalledWith("auth0|rider", true);
    expect(auth.logout).toHaveBeenCalledWith({ openUrl: false });
    expect(container.textContent).toContain("Home page");
    online.mockRestore();
  });

  // retain authentication after one native cleanup failure
  it("retains authentication until native cleanup succeeds", async () => {
    automatic.disableAutomaticLeaderboardAccount.mockRejectedValueOnce(
      new Error("cleanup pending")
    );
    const consoleError = vi.spyOn(console, "error").mockImplementation(vi.fn());
    const container = renderLogout();

    await act(async () => {
      await Promise.resolve();
      await Promise.resolve();
    });

    expect(auth.logout).not.toHaveBeenCalled();
    expect(container.querySelector('[role="alert"]')).not.toBeNull();
    consoleError.mockRestore();
  });

  // retain authentication when token renewal fails after local purge ownership
  it("blocks logout truthfully when post-purge token renewal fails", async () => {
    auth.getAccessTokenSilently.mockRejectedValueOnce(
      new Error("login required")
    );
    automatic.disableAutomaticLeaderboardAccount.mockImplementationOnce(
      // delegate token acquisition after local cleanup
      async (_reason, _subject, _currentSubject, getAccessToken) => {
        await getAccessToken();
      }
    );
    const consoleError = vi.spyOn(console, "error").mockImplementation(vi.fn());
    const container = renderLogout();

    await act(async () => {
      await Promise.resolve();
      await Promise.resolve();
    });

    expect(auth.getAccessTokenSilently).toHaveBeenCalledOnce();
    expect(auth.logout).not.toHaveBeenCalled();
    expect(container.querySelector('[role="alert"]')?.textContent).toContain(
      "Logout is incomplete"
    );
    consoleError.mockRestore();
  });

  it("keeps a retry action visible until local authentication clears", async () => {
    auth.logout
      .mockRejectedValueOnce(new Error("Local cache unavailable"))
      .mockResolvedValueOnce(undefined);
    const consoleError = vi.spyOn(console, "error").mockImplementation(vi.fn());
    const container = renderLogout();

    await act(async () => {
      await Promise.resolve();
      await Promise.resolve();
    });

    expect(container.textContent).not.toContain("Home page");
    expect(container.querySelector('[role="alert"]')).not.toBeNull();
    const retry = Array.from(container.querySelectorAll("button")).find(
      (button) => button.textContent === "Try logout again"
    );
    expect(retry).toBeDefined();

    await act(async () => {
      retry?.click();
      await Promise.resolve();
      await Promise.resolve();
    });

    expect(auth.logout).toHaveBeenCalledTimes(2);
    expect(container.textContent).toContain("Home page");
    expect(consoleError).toHaveBeenCalledWith(
      "Local logout failed",
      expect.any(Error)
    );
    consoleError.mockRestore();
  });
});
