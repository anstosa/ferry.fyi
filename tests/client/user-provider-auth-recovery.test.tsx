// @vitest-environment jsdom

import React, { act, type ReactElement } from "react";
import { createRoot, type Root } from "react-dom/client";
import { MemoryRouter } from "react-router-dom";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

// create mutable auth state
const auth = vi.hoisted(() => ({
  getAccessTokenSilently: vi.fn(),
  isAuthenticated: true,
  isLoading: false,
  loginWithPopup: vi.fn(),
  loginWithRedirect: vi.fn(),
  user: { sub: "auth0|rider-0" },
}));
// create mutable api state
const api = vi.hoisted(() => ({
  get: vi.fn(),
}));
// create synchronous capacitor state
const capacitor = vi.hoisted(() => ({
  platform: "web",
}));

// provide mutable auth state
vi.mock("@auth0/auth0-react", () => ({ useAuth0: () => auth }));
// isolate native browser loading
vi.mock("@capacitor/browser", () => ({ Browser: { open: vi.fn() } }));
// isolate the native runtime boundary
vi.mock("@capacitor/core", () => ({
  Capacitor: {
    getPlatform: () => capacitor.platform,
    isNativePlatform: () => capacitor.platform !== "web",
  },
}));
// retain api error behavior
vi.mock("~/lib/api", async (importOriginal) => ({
  ...(await importOriginal<typeof import("../../client/lib/api")>()),
  get: api.get,
}));

import { ApiError } from "../../client/lib/api";
import { UserProvider, useUser } from "../../client/lib/user";

globalThis.IS_REACT_ACT_ENVIRONMENT = true;

let root: Root | undefined;
let subjectSequence = 0;
let userActions: ReturnType<typeof useUser>[1] | undefined;

// expose provider state
const UserProbe = (): ReactElement => {
  const [state, actions] = useUser();
  userActions = actions;
  return (
    <output
      data-error={state.userError?.message ?? ""}
      data-tickets={state.tickets?.join(",") ?? ""}
    >
      {state.user?.user_id ?? (state.isUserLoading ? "loading" : "empty")}
    </output>
  );
};

// render one authenticated provider
const renderProvider = async (): Promise<HTMLElement> => {
  const container = document.createElement("div");
  document.body.appendChild(container);
  root = createRoot(container);
  await act(async () => {
    root?.render(
      <MemoryRouter initialEntries={["/account"]}>
        <UserProvider>
          <UserProbe />
        </UserProvider>
      </MemoryRouter>
    );
    await Promise.resolve();
  });
  return container;
};

// reset provider fixtures
beforeEach(() => {
  subjectSequence += 1;
  auth.user = { sub: `auth0|rider-${subjectSequence}` };
  auth.getAccessTokenSilently.mockReset();
  auth.loginWithPopup.mockReset().mockResolvedValue(undefined);
  auth.loginWithRedirect.mockReset().mockResolvedValue(undefined);
  api.get.mockReset();
  capacitor.platform = "web";
  vi.stubEnv("AUTH0_CLIENT_AUDIENCE", "https://ferry.fyi/api");
  vi.stubEnv("AUTH0_CLIENT_REDIRECT", "https://ferry.fyi/callback");
  vi.stubEnv("AUTH0_DOMAIN", "auth.ferry.fyi");
});

// remove provider fixtures
afterEach(() => {
  act(() => root?.unmount());
  root = undefined;
  userActions = undefined;
  document.body.innerHTML = "";
  vi.restoreAllMocks();
  vi.unstubAllEnvs();
  vi.useRealTimers();
});

describe("UserProvider auth recovery", () => {
  // reject an absent token before making an authenticated profile request
  it("reauthenticates instead of fetching a profile without an access token", async () => {
    auth.getAccessTokenSilently.mockResolvedValueOnce(undefined);

    await renderProvider();

    await vi.waitFor(() =>
      expect(auth.loginWithRedirect).toHaveBeenCalledOnce()
    );
    expect(api.get).not.toHaveBeenCalled();
  });

  // refresh one rejected cached token
  it("retries an API 401 with a token fetched outside the Auth0 cache", async () => {
    const consoleError = vi
      .spyOn(console, "error")
      .mockImplementation(() => undefined);
    auth.getAccessTokenSilently
      .mockResolvedValueOnce("stale-token")
      .mockResolvedValueOnce("fresh-token");
    api.get
      .mockRejectedValueOnce(new ApiError(401, { error: "Unauthorized" }))
      .mockResolvedValueOnce({ user_id: auth.user.sub });

    const container = await renderProvider();

    await vi.waitFor(() => expect(container.textContent).toBe(auth.user.sub));
    expect(auth.getAccessTokenSilently).toHaveBeenNthCalledWith(1, {
      authorizationParams: {
        audience: "https://ferry.fyi/api",
        scope: "openid profile email read:current_user offline_access",
      },
    });
    expect(auth.getAccessTokenSilently).toHaveBeenNthCalledWith(2, {
      authorizationParams: {
        audience: "https://ferry.fyi/api",
        scope: "openid profile email read:current_user offline_access",
      },
      cacheMode: "off",
    });
    expect(api.get).toHaveBeenNthCalledWith(1, "/user", "stale-token");
    expect(api.get).toHaveBeenNthCalledWith(2, "/user", "fresh-token");
    expect(auth.loginWithRedirect).not.toHaveBeenCalled();
    expect(consoleError).toHaveBeenCalledOnce();
  });

  // do not return a rejected token to callers that joined the first read
  it("renews the token for callers sharing a rejected profile read", async () => {
    vi.spyOn(console, "error").mockImplementation(() => undefined);
    const subject = auth.user.sub;
    let rejectProfile: (() => void) | undefined;
    auth.getAccessTokenSilently
      .mockResolvedValueOnce("stale-token")
      .mockResolvedValueOnce("stale-token")
      .mockResolvedValue("fresh-token");
    api.get
      // hold the response while the second caller joins
      .mockImplementationOnce(
        () =>
          new Promise((_resolve, reject) => {
            rejectProfile = () => reject(new ApiError(401, {}));
          })
      )
      .mockResolvedValueOnce({ user_id: subject });
    const container = await renderProvider();
    let waitingForToken: Promise<string | undefined> | undefined;
    await act(async () => {
      waitingForToken = userActions?.getAccessToken();
    });
    expect(api.get).toHaveBeenCalledTimes(1);

    await act(async () => {
      rejectProfile?.();
      await expect(waitingForToken).resolves.toBe("fresh-token");
    });
    expect(container.textContent).toBe(subject);
    expect(api.get).toHaveBeenNthCalledWith(2, "/user", "fresh-token");
  });

  // recover one rejected refreshed token
  it("starts interactive sign-in when a fresh token still receives 401", async () => {
    vi.spyOn(console, "error").mockImplementation(() => undefined);
    auth.getAccessTokenSilently
      .mockResolvedValueOnce("stale-token")
      .mockResolvedValueOnce("rejected-fresh-token");
    api.get.mockRejectedValue(new ApiError(401, { error: "Unauthorized" }));

    const container = await renderProvider();

    await vi.waitFor(() =>
      expect(auth.loginWithRedirect).toHaveBeenCalledOnce()
    );
    expect(auth.getAccessTokenSilently).toHaveBeenCalledTimes(2);
    expect(container.querySelector("output")?.dataset.error).toBe("");
    expect(container.textContent).toBe("loading");
  });

  // preserve the native callback during recovery
  it("opens Android reauthentication with the registered custom callback", async () => {
    capacitor.platform = "android";
    auth.getAccessTokenSilently.mockRejectedValueOnce({
      error: "missing_refresh_token",
      error_description: "Missing Refresh Token",
    });

    await renderProvider();

    await vi.waitFor(() =>
      expect(auth.loginWithRedirect).toHaveBeenCalledOnce()
    );
    expect(auth.loginWithRedirect).toHaveBeenCalledWith({
      appState: { redirectPath: "/account" },
      authorizationParams: {
        audience: "https://ferry.fyi/api",
        prompt: "login",
        redirect_uri: "fyi.ferry://auth.ferry.fyi/capacitor/fyi.ferry/callback",
        scope: "openid profile email read:current_user offline_access",
      },
      openUrl: expect.any(Function),
    });
  });

  // let independent api calls proceed while the shared profile read is stalled
  it("returns a token during a profile stall and lets the account retry", async () => {
    vi.useFakeTimers();
    vi.spyOn(console, "error").mockImplementation(() => undefined);
    const subject = auth.user.sub;
    auth.getAccessTokenSilently.mockResolvedValue("access-token");
    let finishStalledRead: (() => void) | undefined;
    api.get
      // leave the first read open beyond the client deadline
      .mockImplementationOnce(
        () =>
          new Promise((resolve) => {
            // deliver the stale snapshot after the replacement settles
            finishStalledRead = () =>
              resolve({
                user_id: subject,
                app_metadata: { tickets: ["stale-ticket"] },
              });
          })
      )
      .mockResolvedValueOnce({ user_id: subject });
    const container = await renderProvider();
    let token: string | undefined;
    await act(async () => {
      token = await userActions?.getAccessToken({ skipUserRefresh: true });
    });
    expect(token).toBe("access-token");
    expect(container.textContent).toBe("loading");
    let waitingForProfile: Promise<string | undefined> | undefined;
    await act(async () => {
      waitingForProfile = userActions?.getAccessToken();
    });
    expect(api.get).toHaveBeenCalledTimes(1);

    await act(async () => {
      await vi.advanceTimersByTimeAsync(12_000);
      await waitingForProfile;
    });
    expect(container.textContent).toBe("empty");
    expect(container.querySelector("output")?.dataset.error).toBe(
      "Account details took too long to load. Try again."
    );
    expect(api.get).toHaveBeenCalledTimes(1);

    await act(async () => userActions?.refreshUser());
    expect(container.textContent).toBe(subject);
    expect(container.querySelector("output")?.dataset.error).toBe("");
    expect(api.get).toHaveBeenCalledTimes(2);

    await act(async () => finishStalledRead?.());
    expect(container.querySelector("output")?.dataset.tickets).toBe("");
  });
});

// keep previous authenticated snapshots out of a newly signed-in account
it("hides the prior wallet while a switched account loads", async () => {
  const firstSubject = auth.user.sub;
  auth.getAccessTokenSilently.mockResolvedValueOnce("first-token");
  api.get.mockResolvedValueOnce({ user_id: firstSubject });
  const container = await renderProvider();
  await vi.waitFor(() => expect(container.textContent).toBe(firstSubject));

  const nextSubject = "auth0|switched-fixture";
  auth.user = { sub: nextSubject };
  auth.getAccessTokenSilently.mockResolvedValueOnce("next-token");
  let finishNext: ((value: { user_id: string }) => void) | undefined;
  api.get.mockImplementationOnce(
    () =>
      new Promise<{ user_id: string }>((resolve) => {
        finishNext = resolve;
      })
  );
  await act(async () => {
    root?.render(
      <MemoryRouter initialEntries={["/account"]}>
        <UserProvider>
          <UserProbe />
        </UserProvider>
      </MemoryRouter>
    );
  });
  expect(container.textContent).not.toBe(firstSubject);
  await act(async () => finishNext?.({ user_id: nextSubject }));
  expect(container.textContent).toBe(nextSubject);
});

// an old cached wallet read must not undo a newer profile refresh
it("does not restore a deleted ticket when a superseded cached profile resolves last", async () => {
  const subject = auth.user.sub;
  auth.getAccessTokenSilently.mockResolvedValue("current-token");
  let releaseOld: () => void = () => undefined;
  api.get
    // hold the initial wallet read so a second read can join its cache
    .mockImplementationOnce(
      () =>
        new Promise((resolve) => {
          releaseOld = () =>
            resolve({
              user_id: subject,
              app_metadata: { tickets: ["removed-ticket"] },
            });
        })
    )
    .mockResolvedValueOnce({ user_id: subject, app_metadata: { tickets: [] } });
  const container = await renderProvider();
  let cachedRead: Promise<string | undefined> | undefined;
  await act(async () => {
    cachedRead = userActions?.getAccessToken();
  });
  expect(auth.getAccessTokenSilently).toHaveBeenCalledTimes(2);
  expect(api.get).toHaveBeenCalledTimes(1);

  await act(async () => userActions?.refreshUser("after-deletion-token"));
  expect(api.get).toHaveBeenNthCalledWith(2, "/user", "after-deletion-token");
  expect(container.querySelector("output")?.dataset.tickets).toBe("");

  await act(async () => {
    releaseOld();
    await cachedRead;
  });
  expect(container.querySelector("output")?.dataset.tickets).toBe("");
});
