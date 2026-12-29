// @vitest-environment jsdom

import React, { act } from "react";
import { createRoot, Root } from "react-dom/client";
import { MemoryRouter, useLocation } from "react-router-dom";
import { afterEach, describe, expect, it, vi } from "vitest";

globalThis.IS_REACT_ACT_ENVIRONMENT = true;
// expose one mutable auth fixture
const auth = vi.hoisted(() => ({
  getAccessTokenSilently: vi.fn(async () => "access-token"),
  // model the sdk cache independently of the react snapshot when overridden
  getIdTokenClaims: vi.fn(() => Promise.resolve(auth.user)),
  logout: vi.fn(),
  user: undefined as Record<string, unknown> | undefined,
}));
// expose one mutable account fixture
const userState = vi.hoisted(() => ({
  alertRules: [],
  isUserLoading: false,
  tickets: [],
  user: null as Record<string, unknown> | null,
  userError: null as Error | null,
}));
const refreshUser = vi.hoisted(() => vi.fn(() => Promise.resolve()));
const deleteAccount = vi.hoisted(() => vi.fn(() => Promise.resolve()));
// expose one automatic cleanup fixture
const automatic = vi.hoisted(() => ({
  disableAutomaticLeaderboardAccount: vi.fn(() => Promise.resolve()),
}));
// expose one native browser fixture
const nativeBrowser = vi.hoisted(() => ({
  open: vi.fn(() => Promise.resolve()),
}));
// expose one mutable device fixture
const device = vi.hoisted(() => ({
  current: null as null | { isNativeMobile: boolean; platform: string },
}));
const notifications = vi.hoisted(() => ({
  detachDeviceNotifications: vi.fn(async () => undefined)
}));
vi.mock("~/lib/push", () => notifications);
vi.mock("@auth0/auth0-react", () => ({
  useAuth0: () => auth,
  withAuthenticationRequired: (component: React.ComponentType) => component,
}));
vi.mock("@capacitor/browser", () => ({ Browser: nativeBrowser }));
vi.mock("~/lib/user", () => ({
  useUser: () => [userState, { deleteAccount, refreshUser }],
}));
vi.mock("~/lib/device", () => ({ useDevice: () => device.current }));
vi.mock("~/lib/leaderboardAutomatic", () => automatic);
vi.mock("~/lib/theme", () => ({
  useThemePreference: () => ["system", vi.fn()],
}));
vi.mock("~/lib/terminals", () => ({
  getSlug: (id: string) => id,
  useTerminals: () => ({ terminals: [] }),
}));
// page shell mock
vi.mock("~/components/Page", () => ({
  Page: ({
    children,
    headerAction,
  }: {
    children: React.ReactNode;
    headerAction?: React.ReactNode;
  }) =>
    React.createElement(
      React.Fragment,
      undefined,
      React.createElement(
        "header",
        { "data-testid": "page-header" },
        headerAction
      ),
      React.createElement("main", undefined, children)
    ),
}));
vi.mock("~/components/PageLoadError", () => ({
  PageLoadError: ({
    onReload,
    title,
  }: {
    onReload: () => void;
    title: string;
  }) =>
    React.createElement(
      "section",
      undefined,
      title,
      React.createElement("button", { onClick: onReload }, "Retry")
    ),
}));
vi.mock("~/components/SeoHelmet", () => ({ SeoHelmet: () => null }));
vi.mock("~/components/NotificationPermissionWarning", () => ({
  NotificationPermissionWarning: () => null,
}));
vi.mock("~/views/Tickets/storage", () => ({
  getReservationAccountCount: () => 0,
  ticketsAtom: {},
}));
vi.mock("jotai", () => ({ useAtomValue: () => [] }));

import { Account } from "../../client/views/Account";

let root: Root | undefined;
afterEach(() => {
  act(() => root?.unmount());
  root = undefined;
  document.body.innerHTML = "";
  auth.user = undefined;
  userState.isUserLoading = false;
  userState.user = null;
  userState.userError = null;
  device.current = null;
  auth.logout.mockClear();
  auth.getIdTokenClaims.mockClear();
  notifications.detachDeviceNotifications.mockReset().mockResolvedValue(undefined);
  nativeBrowser.open.mockClear();
  automatic.disableAutomaticLeaderboardAccount
    .mockReset()
    .mockResolvedValue(undefined);
  deleteAccount.mockReset().mockResolvedValue(undefined);
  refreshUser.mockClear();
  vi.unstubAllEnvs();
});

// controlled input fixture
const setInputValue = (input: HTMLInputElement, value: string): void => {
  const setter = Object.getOwnPropertyDescriptor(
    HTMLInputElement.prototype,
    "value"
  )?.set;
  setter?.call(input, value);
  input.dispatchEvent(new Event("input", { bubbles: true }));
};

// route location fixture
const LocationProbe = (): React.ReactElement => {
  const location = useLocation();
  return React.createElement(
    "output",
    { "data-testid": "location" },
    location.pathname
  );
};

// account render fixture
const render = () => {
  const container = document.createElement("div");
  document.body.appendChild(container);
  root = createRoot(container);
  act(() =>
    root?.render(
      React.createElement(
        MemoryRouter,
        { initialEntries: ["/account"] },
        React.createElement(
          React.Fragment,
          undefined,
          React.createElement(Account),
          React.createElement(LocationProbe)
        )
      )
    )
  );
  return container;
};

describe("Account state predicates", () => {
  it("shows a retryable account error when initial metadata loading fails", () => {
    auth.user = {
      email: "rider@example.com",
      name: "Rider",
      sub: "auth0|rider",
    };
    userState.userError = new Error("offline");
    const container = render();
    expect(container.textContent).toContain("Account could not load");
    act(() =>
      [...container.querySelectorAll("button")]
        .find((button) => button.textContent === "Retry")
        ?.click()
    );
    expect(refreshUser).toHaveBeenCalledOnce();
  });

  it("shows the account loading state while initial metadata is loading", () => {
    auth.user = {
      email: "rider@example.com",
      name: "Rider",
      sub: "auth0|rider",
    };
    userState.isUserLoading = true;
    const container = render();
    expect(
      container.querySelector('[role="status"]')?.getAttribute("aria-label")
    ).toBe("Loading account");
  });

  it("keeps account content while a metadata refresh fails", () => {
    auth.user = {
      email: "rider@example.com",
      name: "Rider",
      sub: "auth0|rider",
    };
    userState.isUserLoading = true;
    userState.user = {};
    userState.userError = new Error("offline");
    const container = render();
    expect(container.querySelector('[role="alert"]')?.textContent).toContain(
      "Existing account details are still available"
    );
    expect(container.textContent).toContain("rider@example.com");
    expect(container.textContent).not.toContain("Account could not load");
  });

  it("renders profile details with an outline logout action in the top bar", async () => {
    auth.user = {
      email: "rider@example.com",
      locale: "en-US",
      name: "Rider Example",
      nickname: "ferry-rider",
      sub: "google-oauth2|rider",
    };
    userState.user = {};
    const container = render();
    const profile = container.querySelector(
      'section[aria-labelledby="account-profile-name"]'
    );
    const avatar = profile?.querySelector('[aria-hidden="true"]');
    const logout = [...container.querySelectorAll("button")].find(
      (button) => button.textContent === "Log Out"
    );

    expect(
      container
        .querySelector('[data-testid="page-header"]')
        ?.contains(logout ?? null)
    ).toBe(true);
    expect(profile?.contains(logout ?? null)).toBe(false);
    expect(avatar?.textContent).toBe("RE");
    expect(logout?.classList.contains("button-outline")).toBe(true);
    expect(profile?.textContent).toContain("Rider Example");
    expect(profile?.textContent).toContain("rider@example.com");
    expect(profile?.textContent).toContain("Google");
    expect(profile?.textContent).toContain("en-US");

    await act(async () => {
      logout?.click();
      await Promise.resolve();
    });
    expect(automatic.disableAutomaticLeaderboardAccount).toHaveBeenCalledWith(
      "identity_lost",
      "google-oauth2|rider",
      expect.any(Function),
      expect.any(Function)
    );
    // exercise the guarded token provider passed to account cleanup
    const getToken = automatic.disableAutomaticLeaderboardAccount.mock
      .calls[0][3] as () => Promise<string>;
    await expect(getToken()).resolves.toBe("access-token");
    expect(auth.getAccessTokenSilently).toHaveBeenCalledOnce();
    await vi.waitFor(() => expect(auth.logout).toHaveBeenCalledOnce());
  });

  // account sign-out waits for the device scope to detach
  it("retains the account while notification detach is pending", async () => {
    auth.user = { email: "rider@example.com", name: "Rider", sub: "auth0|rider" };
    userState.user = {};
    const result = Promise.withResolvers<void>();
    notifications.detachDeviceNotifications.mockReturnValueOnce(result.promise);
    const container = render();
    await act(async () => {
      [...container.querySelectorAll("button")].find((button) => button.textContent === "Log Out")?.click();
    });
    await vi.waitFor(() => expect(notifications.detachDeviceNotifications).toHaveBeenCalledWith("auth0|rider", false));
    expect(auth.logout).not.toHaveBeenCalled();
    await act(async () => result.resolve());
    expect(auth.logout).toHaveBeenCalledOnce();
  });

  // native callback contract
  it("returns Android logout through the registered Auth0 app URI", async () => {
    auth.user = {
      email: "rider@example.com",
      name: "Rider",
      sub: "auth0|rider",
    };
    userState.user = {};
    device.current = { isNativeMobile: true, platform: "android" };
    vi.stubEnv("AUTH0_DOMAIN", "auth.ferry.fyi");
    vi.stubEnv("AUTH0_CLIENT_REDIRECT", "fyi.ferry://callback");
    const container = render();

    await act(async () => {
      [...container.querySelectorAll("button")]
        .find((button) => button.textContent === "Log Out")
        ?.click();
      await Promise.resolve();
    });

    await vi.waitFor(() => expect(auth.logout).toHaveBeenCalledWith({
      logoutParams: {
        returnTo: "fyi.ferry://auth.ferry.fyi/capacitor/fyi.ferry/callback",
      },
      openUrl: expect.any(Function),
    }));
    const [[{ openUrl }]] = auth.logout.mock.calls;
    // exercise the native browser handoff
    await openUrl("https://auth.ferry.fyi/v2/logout");
    expect(nativeBrowser.open).toHaveBeenCalledWith({
      url: "https://auth.ferry.fyi/v2/logout",
    });
  });

  it("blocks Account logout when the loaded profile belongs to a stale SDK session", async () => {
    auth.user = { sub: "auth0|alice" };
    auth.getIdTokenClaims.mockResolvedValueOnce({ sub: "auth0|bob" });
    userState.user = {};
    const consoleError = vi.spyOn(console, "error").mockImplementation(vi.fn());
    const container = render();
    await act(async () => {
      [...container.querySelectorAll("button")]
        .find((button) => button.textContent === "Log Out")?.click();
    });
    expect(auth.logout).not.toHaveBeenCalled();
    expect(notifications.detachDeviceNotifications).not.toHaveBeenCalled();
    expect(automatic.disableAutomaticLeaderboardAccount).not.toHaveBeenCalled();
    expect(container.querySelector('[role="alert"]')).not.toBeNull();
    consoleError.mockRestore();
  });

  it("requires typed confirmation and redirects home after deletion", async () => {
    auth.user = {
      email: "rider@example.com",
      name: "Rider",
      sub: "auth0|rider",
    };
    userState.user = {};
    const container = render();
    const deleteButton = [...container.querySelectorAll("button")].find(
      (button) => button.textContent === "Delete account"
    );

    act(() => deleteButton?.click());
    const dialog = container.querySelector<HTMLElement>('[role="dialog"]');
    const confirmation = dialog?.querySelector<HTMLInputElement>("input");
    const permanentlyDelete = [
      ...(dialog?.querySelectorAll("button") ?? []),
    ].find((button) => button.textContent === "Permanently delete");
    expect(dialog?.getAttribute("aria-modal")).toBe("true");
    expect(permanentlyDelete?.disabled).toBe(true);

    await act(async () => {
      setInputValue(confirmation as HTMLInputElement, "DELETE");
      permanentlyDelete?.click();
      await Promise.resolve();
    });

    expect(deleteAccount).toHaveBeenCalledWith("DELETE", false);
    expect(automatic.disableAutomaticLeaderboardAccount).toHaveBeenCalledWith(
      "account_deleted",
      "auth0|rider",
      expect.any(Function),
      expect.any(Function)
    );
    // preserve token acquisition before permanent account cleanup
    const getToken = automatic.disableAutomaticLeaderboardAccount.mock
      .calls[0][3] as () => Promise<string>;
    await expect(getToken()).resolves.toBe("access-token");
    expect(auth.getAccessTokenSilently).toHaveBeenCalledOnce();
    expect(auth.logout).toHaveBeenCalledWith({ openUrl: false });
    expect(
      container.querySelector('[data-testid="location"]')?.textContent
    ).toBe("/");
  });

  it("keeps the account active when permanent deletion fails", async () => {
    auth.user = {
      email: "rider@example.com",
      name: "Rider",
      sub: "auth0|rider",
    };
    userState.user = {};
    deleteAccount.mockRejectedValueOnce(new Error("Auth0 unavailable"));
    const container = render();

    act(() =>
      [...container.querySelectorAll("button")]
        .find((button) => button.textContent === "Delete account")
        ?.click()
    );
    const dialog = container.querySelector<HTMLElement>('[role="dialog"]');
    const confirmation = dialog?.querySelector<HTMLInputElement>("input");
    await act(async () => {
      setInputValue(confirmation as HTMLInputElement, "DELETE");
      [...(dialog?.querySelectorAll("button") ?? [])]
        .find((button) => button.textContent === "Permanently delete")
        ?.click();
      await Promise.resolve();
    });

    expect(dialog?.querySelector('[role="alert"]')?.textContent).toContain(
      "could not confirm account deletion"
    );
    expect(auth.logout).not.toHaveBeenCalled();
  });

  // preserve authentication after one native cleanup failure
  it("blocks auth teardown when native automatic cleanup fails", async () => {
    auth.user = { sub: "auth0|rider" };
    userState.user = {};
    automatic.disableAutomaticLeaderboardAccount.mockRejectedValueOnce(
      new Error("cleanup pending")
    );
    const consoleError = vi
      .spyOn(console, "error")
      // suppress one expected cleanup diagnostic
      .mockImplementation(() => {});
    const container = render();

    await act(async () => {
      [...container.querySelectorAll("button")]
        .find((button) => button.textContent === "Log Out")
        ?.click();
      await Promise.resolve();
    });

    expect(auth.logout).not.toHaveBeenCalled();
    expect(container.querySelector('[role="alert"]')?.textContent).toContain(
      "could not clear automatic check-in data"
    );
    consoleError.mockRestore();
  });

  it("continues completed deletion through the forced logout route", async () => {
    auth.user = {
      email: "rider@example.com",
      name: "Rider",
      sub: "auth0|rider",
    };
    userState.user = {};
    auth.logout.mockRejectedValueOnce(new Error("Local cache unavailable"));
    const consoleError = vi
      .spyOn(console, "error")
      .mockImplementation(() => {});
    const container = render();

    act(() =>
      [...container.querySelectorAll("button")]
        .find((button) => button.textContent === "Delete account")
        ?.click()
    );
    const dialog = container.querySelector<HTMLElement>('[role="dialog"]');
    const confirmation = dialog?.querySelector<HTMLInputElement>("input");
    await act(async () => {
      setInputValue(confirmation as HTMLInputElement, "DELETE");
      [...(dialog?.querySelectorAll("button") ?? [])]
        .find((button) => button.textContent === "Permanently delete")
        ?.click();
      await Promise.resolve();
      await Promise.resolve();
    });

    expect(deleteAccount).toHaveBeenCalledOnce();
    expect(
      container.querySelector('[data-testid="location"]')?.textContent
    ).toBe("/logout");
    expect(container.textContent).not.toContain(
      "could not confirm account deletion"
    );
    expect(consoleError).toHaveBeenCalledWith(
      "Local logout failed after account deletion",
      expect.any(Error)
    );
    consoleError.mockRestore();
  });

  it("leaves Bob's SDK session intact when deletion of Alice completes after account switch", async () => {
    auth.user = { sub: "auth0|alice" };
    userState.user = {};
    const deletion = Promise.withResolvers<void>();
    deleteAccount.mockReturnValueOnce(deletion.promise);
    const container = render();
    act(() => [...container.querySelectorAll("button")]
      .find((button) => button.textContent === "Delete account")?.click());
    const dialog = container.querySelector<HTMLElement>('[role="dialog"]');
    await act(async () => {
      setInputValue(dialog?.querySelector("input") as HTMLInputElement, "DELETE");
      [...(dialog?.querySelectorAll("button") ?? [])]
        .find((button) => button.textContent === "Permanently delete")?.click();
    });
    expect(deleteAccount).toHaveBeenCalledOnce();
    auth.getIdTokenClaims.mockResolvedValueOnce({ sub: "auth0|bob" });
    await act(async () => deletion.resolve());
    expect(auth.logout).not.toHaveBeenCalled();
    expect(container.querySelector('[data-testid="location"]')?.textContent).toBe("/");
  });
});
