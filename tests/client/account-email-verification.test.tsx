// @vitest-environment jsdom

import React, { act } from "react";
import { createRoot, type Root } from "react-dom/client";
import { HelmetProvider } from "react-helmet-async";
import { MemoryRouter } from "react-router-dom";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

const auth = vi.hoisted(() => ({
  getAccessTokenSilently: vi.fn(),
  getIdTokenClaims: vi.fn(),
  isAuthenticated: true,
  isLoading: false,
  user: { sub: "auth0|first-rider" },
}));
const api = vi.hoisted(() => ({ get: vi.fn(), post: vi.fn() }));
const nativeApp = vi.hoisted(() => ({
  addListener: vi.fn<
    (
      event: "appStateChange",
      listener: (state: { isActive: boolean }) => void
    ) => Promise<{ remove: () => Promise<void> }>
  >(),
  isNativePlatform: vi.fn(),
  remove: vi.fn(),
}));

// isolate the identity and network boundaries from the product UI
vi.mock("@auth0/auth0-react", () => ({ useAuth0: () => auth }));
vi.mock("@capacitor/core", () => ({
  Capacitor: { isNativePlatform: nativeApp.isNativePlatform },
}));
vi.mock("@capacitor/app", () => ({ App: nativeApp }));
vi.mock("@capacitor/share", () => ({
  Share: { canShare: () => Promise.resolve({ value: false }) },
}));
vi.mock("~/components/AdSlot", () => ({ AdSlot: () => null }));
vi.mock("~/components/OnboardSailingBanner", () => ({
  OnboardSailingBanner: () => null,
}));
vi.mock("~/lib/analytics", () => ({ trackEvent: vi.fn() }));
vi.mock("~/lib/appInstall", () => ({
  getBrowserInstallPlatform: () => null,
}));
vi.mock("~/lib/device", () => ({
  isInstalledApp: () => true,
  useDevice: () => ({ isNativeMobile: false }),
}));
vi.mock("~/lib/featureFlags", () => ({
  useFeatureFlags: () => ({ leaderboardsEnabled: false }),
}));
vi.mock("~/lib/terminals", () => ({
  useTerminals: () => ({ terminals: [], closestTerminal: null }),
}));
vi.mock("~/lib/api", async (importOriginal) => ({
  ...(await importOriginal<typeof import("../../client/lib/api")>()),
  ...api,
}));

import { AccountProfileHeader } from "../../client/components/AccountProfileHeader";
import { AccountEmailVerificationProvider } from "../../client/lib/accountEmailVerificationProvider";
import { ApiError } from "../../client/lib/api";
import { Header } from "../../client/views/Header";
import { Home } from "../../client/views/Home";

globalThis.IS_REACT_ACT_ENVIRONMENT = true;

const path = "/user/email-verification";
const unverified = { email: "rider@example.test", verified: false };

// create unsigned fixture tokens used only by the mocked client transport
const tokenFor = (sub: string): string =>
  `e30.${btoa(JSON.stringify({ sub }))}.fixture`;

let root: Root;
let container: HTMLDivElement;

// hold a network response until test actions and ownership transitions are ready
const deferred = <T,>() => {
  let resolve!: (value: T) => void;
  const promise = new Promise<T>((finish) => {
    resolve = finish;
  });
  return { promise, resolve };
};

// exercise the live provider, header menu, and account control together
const render = async (): Promise<void> => {
  await act(() => {
    root.render(
      <MemoryRouter initialEntries={["/account"]}>
        <AccountEmailVerificationProvider>
          <Header />
          <AccountProfileHeader
            accountId="rider@example.test"
            email="rider@example.test"
            locale="en-US"
            name="Rider Example"
            nickname={null}
            provider="Email and password"
            updatedAt={null}
            username={null}
          />
        </AccountEmailVerificationProvider>
      </MemoryRouter>
    );
  });
};

// find controls by their displayed or accessible label
const button = (name: string): HTMLButtonElement | undefined =>
  [...container.querySelectorAll("button")].find(
    (element) =>
      element.getAttribute("aria-label") === name ||
      element.textContent === name
  );

// exercise a control through its actual click handler
const click = async (name: string): Promise<void> => {
  const element = button(name);
  expect(element).toBeDefined();
  await act(() => {
    element?.click();
  });
};

// switch the authenticated subject between renders
const signIn = (sub: string): void => {
  auth.user = { sub };
  auth.getAccessTokenSilently.mockResolvedValue(tokenFor(sub));
};

// clear authentication before a status response can finish
const signOut = (): void => {
  auth.isAuthenticated = false;
};

beforeEach(() => {
  auth.user = { sub: "auth0|first-rider" };
  auth.isAuthenticated = true;
  auth.getAccessTokenSilently
    .mockReset()
    .mockResolvedValue(tokenFor(auth.user.sub));
  // read the synthetic sdk cache independently of access token acquisition
  auth.getIdTokenClaims
    .mockReset()
    .mockImplementation(() => Promise.resolve(auth.user));
  api.get.mockReset().mockResolvedValue(unverified);
  api.post.mockReset();
  nativeApp.remove.mockReset().mockResolvedValue(undefined);
  nativeApp.isNativePlatform.mockReset().mockReturnValue(false);
  nativeApp.addListener.mockReset().mockResolvedValue({
    remove: nativeApp.remove,
  });
  container = document.createElement("div");
  document.body.append(container);
  root = createRoot(container);
});

afterEach(() => {
  act(() => root.unmount());
  container.remove();
  vi.restoreAllMocks();
  vi.useRealTimers();
});

describe("account email verification", () => {
  // verification belongs to the account id rather than a separate status card
  it("shows only a green check beside a verified account id", async () => {
    api.get.mockResolvedValue({ ...unverified, verified: true });
    await render();
    const detail = [...container.querySelectorAll("dt")].find(
      (element) => element.textContent === "Account ID"
    )?.parentElement;
    expect(
      detail?.querySelector('[aria-label="Email verified"]')
    ).not.toBeNull();
    expect(detail?.querySelector("dd")?.textContent).toBe("rider@example.test");
    expect(detail?.querySelector("dd")?.getAttribute("aria-live")).toBe(
      "polite"
    );
    expect(container.textContent).not.toContain("Email verification");
    expect(button("Resend verification email")).toBeUndefined();
  });

  // background events must not delay verification checks when the user returns
  it("preserves the refresh budget while hidden and coalesces a visible return", async () => {
    let now = 10_000;
    let visibility: DocumentVisibilityState = "visible";
    vi.spyOn(Date, "now").mockImplementation(() => now);
    vi.spyOn(document, "visibilityState", "get").mockImplementation(
      () => visibility
    );
    await render();
    api.get.mockResolvedValueOnce({ ...unverified, verified: true });

    now += 2_000;
    visibility = "hidden";
    await act(() => {
      window.dispatchEvent(new Event("focus"));
      document.dispatchEvent(new Event("visibilitychange"));
    });
    expect(api.get).toHaveBeenCalledTimes(1);
    expect(button("Open Menu, Email needs verification")).toBeDefined();

    visibility = "visible";
    await act(() => document.dispatchEvent(new Event("visibilitychange")));
    expect(api.get).toHaveBeenCalledTimes(2);
    expect(button("Open Menu")).toBeDefined();
    await act(() => window.dispatchEvent(new Event("focus")));
    expect(api.get).toHaveBeenCalledTimes(2);
  });

  // an early return must get a fresh result after a stale read and the interval
  it("queues one trailing check for a visible return during an active read", async () => {
    vi.useFakeTimers();
    const stale = deferred<typeof unverified>();
    api.get.mockReturnValueOnce(stale.promise);
    api.get.mockResolvedValue({ ...unverified, verified: true });
    let visibility: DocumentVisibilityState = "visible";
    vi.spyOn(document, "visibilityState", "get").mockImplementation(
      () => visibility
    );
    await render();

    await act(async () => {
      visibility = "hidden";
      document.dispatchEvent(new Event("visibilitychange"));
      await vi.advanceTimersByTimeAsync(200);
      visibility = "visible";
      document.dispatchEvent(new Event("visibilitychange"));
      window.dispatchEvent(new Event("focus"));
      stale.resolve(unverified);
    });
    expect(api.get).toHaveBeenCalledTimes(1);
    expect(button("Open Menu, Email needs verification")).toBeDefined();

    await act(() => vi.advanceTimersByTimeAsync(799));
    expect(api.get).toHaveBeenCalledTimes(1);
    await act(() => vi.advanceTimersByTimeAsync(1));
    expect(api.get).toHaveBeenCalledTimes(2);
    expect(button("Open Menu")).toBeDefined();
    expect(
      container.querySelector('[aria-label="Email verified"]')
    ).not.toBeNull();
  });

  // native returns share the same budget even while a resend is pending
  it("refreshes after a pending resend when Capacitor resumes", async () => {
    vi.useFakeTimers();
    nativeApp.isNativePlatform.mockReturnValue(true);
    const sent = deferred<{ status: "sent" }>();
    api.post.mockReturnValueOnce(sent.promise);
    await render();
    await act(() => vi.dynamicImportSettled());
    expect(nativeApp.addListener).toHaveBeenCalledExactlyOnceWith(
      "appStateChange",
      expect.any(Function)
    );
    const resume = nativeApp.addListener.mock.calls[0]![1];

    await click("Resend verification email");
    await act(async () => {
      resume({ isActive: false });
      await vi.advanceTimersByTimeAsync(2_000);
      window.dispatchEvent(new Event("focus"));
      resume({ isActive: true });
      window.dispatchEvent(new Event("focus"));
    });
    expect(api.get).toHaveBeenCalledTimes(1);
    expect(button("Sending verification email…")?.disabled).toBe(true);

    api.get.mockResolvedValueOnce({ ...unverified, verified: true });
    await act(() => sent.resolve({ status: "sent" }));
    expect(api.get).toHaveBeenCalledTimes(2);
    expect(button("Open Menu")).toBeDefined();
    expect(button("Resend verification email")).toBeUndefined();
    signOut();
    await render();
    expect(nativeApp.remove).toHaveBeenCalledTimes(1);
  });

  // a scheduled check belongs only to the session that requested it
  it("cancels a queued foreground check on account switch", async () => {
    vi.useFakeTimers();
    await render();
    await act(() => window.dispatchEvent(new Event("focus")));
    expect(api.get).toHaveBeenCalledTimes(1);
    signIn("auth0|second-rider");
    await render();
    await act(() => vi.advanceTimersByTimeAsync(2_000));
    expect(api.get).toHaveBeenCalledTimes(2);
    expect(api.get).toHaveBeenLastCalledWith(path, tokenFor(auth.user.sub));
  });

  // keep the homepage menu warning in sync with the same account profile
  it("clears the Home menu warning once a return confirms verification", async () => {
    vi.useFakeTimers();
    await act(() => {
      root.render(
        <HelmetProvider>
          <MemoryRouter>
            <AccountEmailVerificationProvider>
              <Home />
            </AccountEmailVerificationProvider>
          </MemoryRouter>
        </HelmetProvider>
      );
    });
    await click("Open Menu, Email needs verification");
    const account = container.querySelector('a[href="/account"]');
    expect(account?.textContent).toContain("Email needs verification");

    api.get.mockResolvedValueOnce({ ...unverified, verified: true });
    await act(async () => {
      window.dispatchEvent(new Event("focus"));
      await vi.advanceTimersByTimeAsync(1_000);
    });
    expect(api.get).toHaveBeenCalledTimes(2);
    expect(button("Open Menu")).toBeDefined();
    expect(account?.textContent).toBe("Account");
  });

  // separate sdk cache writes cannot authorize a request under the wrong token
  it("rejects a different access-token subject while id claims still match", async () => {
    auth.getAccessTokenSilently.mockResolvedValue(
      tokenFor("auth0|other-rider")
    );
    await render();
    expect(api.get).not.toHaveBeenCalled();
    auth.getAccessTokenSilently.mockResolvedValue(tokenFor(auth.user.sub));
    await click("Check verification status");
    auth.getAccessTokenSilently.mockResolvedValue(
      tokenFor("auth0|other-rider")
    );
    await click("Resend verification email");
    expect(api.post).not.toHaveBeenCalled();
  });

  // a changed sdk cache must not start a read for the account still shown by react
  it("rejects a shared-cache account change before reading status", async () => {
    auth.getIdTokenClaims.mockResolvedValue({ sub: "auth0|other-rider" });
    await render();
    expect(api.get).not.toHaveBeenCalled();
    expect(api.post).not.toHaveBeenCalled();
    expect(container.textContent).toContain("couldn’t check");
  });

  // do not send to a new shared-cache account from an old account's resend control
  it("rejects a shared-cache account change before requesting email", async () => {
    await render();
    auth.getAccessTokenSilently.mockResolvedValue(
      tokenFor("auth0|other-rider")
    );
    auth.getIdTokenClaims.mockResolvedValue({ sub: "auth0|other-rider" });
    await click("Resend verification email");
    expect(api.post).not.toHaveBeenCalled();
    expect(container.querySelector('[role="alert"]')?.textContent).toContain(
      "couldn’t send"
    );
    expect(button("Open Menu, Email needs verification")).toBeDefined();
  });

  // a resend confirms delivery was requested, while refresh confirms verification
  it("warns on both menu controls until a return from email confirms verification", async () => {
    const read = deferred<typeof unverified>();
    const sent = deferred<{ status: "sent" }>();
    api.get.mockReturnValueOnce(read.promise);
    api.post.mockReturnValueOnce(sent.promise);
    await render();
    expect(button("Open Menu")).toBeDefined();
    expect(button("Resend verification email")).toBeUndefined();

    await act(() => read.resolve(unverified));
    const detail = [...container.querySelectorAll("dt")].find(
      (element) => element.textContent === "Account ID"
    )?.parentElement;
    expect(detail?.querySelector("p")?.textContent).toBe("Unverified");
    expect(detail?.querySelector('[aria-label="Email verified"]')).toBeNull();
    await click("Open Menu, Email needs verification");
    const account = () => container.querySelector('a[href="/account"]');
    expect(account()?.textContent).toContain("Email needs verification");
    expect(api.get).toHaveBeenCalledExactlyOnceWith(
      path,
      tokenFor(auth.user.sub)
    );
    expect(api.post).not.toHaveBeenCalled();

    await click("Resend verification email");
    expect(api.post).toHaveBeenCalledExactlyOnceWith(
      path,
      {},
      tokenFor(auth.user.sub),
      expect.any(Function)
    );
    expect(button("Sending verification email…")?.disabled).toBe(true);
    await act(() => sent.resolve({ status: "sent" }));
    expect(container.querySelector('[role="status"]')?.textContent).toContain(
      "Check your inbox"
    );
    expect(button("Open Menu, Email needs verification")).toBeDefined();

    api.get.mockResolvedValueOnce({ ...unverified, verified: true });
    const started = Date.now();
    vi.spyOn(Date, "now").mockReturnValue(started + 2_000);
    await act(() => {
      window.dispatchEvent(new Event("focus"));
      document.dispatchEvent(new Event("visibilitychange"));
    });
    expect(api.get).toHaveBeenCalledTimes(2);
    expect(button("Open Menu")).toBeDefined();
    expect(account()?.textContent).toBe("Account");
    expect(button("Resend verification email")).toBeUndefined();
    expect(
      container.querySelector('[aria-label="Email verified"]')
    ).not.toBeNull();
  });

  // failed status checks remain unknown and can be retried
  it("offers an explicit check and shows resend failures without changing status", async () => {
    api.get.mockRejectedValueOnce(new ApiError(503, {}));
    api.post.mockRejectedValueOnce(new ApiError(429, {}));
    await render();
    expect(button("Open Menu")).toBeDefined();
    expect(button("Resend verification email")).toBeUndefined();
    expect(container.textContent).toContain("couldn’t check");

    await click("Check verification status");
    await click("Resend verification email");
    expect(container.querySelector('[role="alert"]')?.textContent).toContain(
      "wait a few minutes"
    );
    expect(button("Open Menu, Email needs verification")).toBeDefined();
    expect(button("Resend verification email")?.disabled).toBe(false);
  });

  // an old account response cannot replace the signed-in account's status
  it("discards pending status and resend completions after switching accounts", async () => {
    const sent = deferred<{ status: "sent" }>();
    api.post.mockReturnValueOnce(sent.promise);
    await render();
    await click("Resend verification email");
    expect(button("Sending verification email…")?.disabled).toBe(true);
    const canDispatch = api.post.mock.calls[0]![3] as () => boolean;
    expect(canDispatch()).toBe(true);

    signIn("auth0|second-rider");
    api.get.mockResolvedValueOnce({
      email: "next@example.test",
      verified: true,
    });
    await render();
    expect(canDispatch()).toBe(false);
    await act(() => sent.resolve({ status: "sent" }));
    expect(button("Open Menu")).toBeDefined();
    expect(
      container.querySelector('[aria-label="Email verified"]')
    ).not.toBeNull();
    expect(container.querySelector('[role="status"]')).toBeNull();
    expect(api.get).toHaveBeenLastCalledWith(path, tokenFor(auth.user.sub));

    const oldRead = deferred<typeof unverified>();
    signIn("auth0|third-rider");
    api.get.mockReturnValueOnce(oldRead.promise);
    await render();
    signOut();
    await render();
    await act(() => oldRead.resolve(unverified));
    expect(button("Open Menu")).toBeDefined();
    expect(button("Resend verification email")).toBeUndefined();
    expect(container.textContent).not.toContain("Unverified");
  });
});
