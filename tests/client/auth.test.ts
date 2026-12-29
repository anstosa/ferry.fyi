import { afterEach, describe, expect, it, vi } from "vitest";

import {
  getAuth0RedirectUri,
  getAuth0ReturnPath,
  getLogoutMode,
  isAuth0CallbackUrl,
  isStaleAuth0CallbackError,
  loginWithAppFlow,
  logoutWithAppFlow,
} from "../../client/lib/auth";

afterEach(() => vi.unstubAllEnvs());

describe("getAuth0ReturnPath", () => {
  it("restores the local redirect intent used by Ferry FYI login", () => {
    expect(
      getAuth0ReturnPath({
        redirectPath: "/admin?placement=schedule--5--14&tab=ads#placement",
      })
    ).toBe("/admin?placement=schedule--5--14&tab=ads#placement");
    expect(getAuth0ReturnPath({ returnTo: "/account" })).toBe("/account");
  });

  it("rejects external callback state", () => {
    expect(
      getAuth0ReturnPath({ redirectPath: "https://attacker.example" })
    ).toBe("/");
    expect(getAuth0ReturnPath({ returnTo: "//attacker.example" })).toBe("/");
    expect(getAuth0ReturnPath({ returnTo: "/\\attacker.example" })).toBe("/");
  });
});

describe("getLogoutMode", () => {
  // iframe precedence contract
  it("uses the popup even when device emulation reports native", () => {
    expect(getLogoutMode(true, true)).toBe("iframe");
  });

  // standard route contracts
  it.each([
    [true, false, "native"],
    [false, false, "web"],
  ] as const)(
    "selects native=%s framed=%s as %s",
    (isNativeMobile, framed, expected) => {
      expect(getLogoutMode(isNativeMobile, framed)).toBe(expected);
    }
  );
});

describe("getAuth0RedirectUri", () => {
  it("uses Capacitor's Android callback URI on Android", () => {
    expect(
      getAuth0RedirectUri({
        domain: "auth.ferry.fyi",
        platform: "android",
        redirectUri: "fyi.ferry://callback",
      })
    ).toBe("fyi.ferry://auth.ferry.fyi/capacitor/fyi.ferry/callback");
  });

  it("keeps the configured callback URI on other platforms", () => {
    expect(
      getAuth0RedirectUri({
        domain: "auth.ferry.fyi",
        platform: "ios",
        redirectUri: "fyi.ferry://callback",
      })
    ).toBe("fyi.ferry://callback");
  });
});

describe("isStaleAuth0CallbackError", () => {
  it("recognizes only Auth0's consumed-state replay error", () => {
    expect(isStaleAuth0CallbackError(new Error("Invalid state"))).toBe(true);
    expect(isStaleAuth0CallbackError(new Error("Login failed"))).toBe(false);
    expect(isStaleAuth0CallbackError("Invalid state")).toBe(false);
  });
});

describe("isAuth0CallbackUrl", () => {
  const nativeRedirectUri =
    "fyi.ferry://auth.ferry.fyi/capacitor/fyi.ferry/callback";

  it("recognizes the full Capacitor Android callback path", () => {
    expect(
      isAuth0CallbackUrl(
        `${nativeRedirectUri}?code=code&state=state`,
        nativeRedirectUri
      )
    ).toBe(true);
  });

  it("does not treat another app deep link as an Auth0 callback", () => {
    expect(
      isAuth0CallbackUrl(
        "fyi.ferry://auth.ferry.fyi/tickets?code=code&state=state",
        nativeRedirectUri
      )
    ).toBe(false);
  });

  it("recognizes the configured web callback", () => {
    expect(
      isAuth0CallbackUrl(
        "https://ferry.fyi/callback?code=code&state=state",
        "https://ferry.fyi/callback"
      )
    ).toBe(true);
  });

  it("recognizes the iOS callback whose callback name is the URL host", () => {
    expect(
      isAuth0CallbackUrl(
        "fyi.ferry://callback?code=code&state=state",
        "fyi.ferry://callback"
      )
    ).toBe(true);
  });

  it("recognizes an iOS callback normalized with a root path", () => {
    expect(
      isAuth0CallbackUrl(
        "fyi.ferry://callback/?code=code&state=state",
        "fyi.ferry://callback"
      )
    ).toBe(true);
  });
});

describe("loginWithAppFlow", () => {
  it("uses popup login whenever the browser is framed", async () => {
    const loginWithPopup = vi.fn().mockResolvedValue(undefined);
    const loginWithRedirect = vi.fn().mockResolvedValue(undefined);
    const authorizationParams = {
      audience: "https://api.ferry.fyi",
      redirect_uri: "http://localhost:4040/callback",
    };

    await loginWithAppFlow({
      framed: true,
      loginWithPopup,
      loginWithRedirect,
      options: {
        appState: { redirectPath: "/account" },
        authorizationParams,
      },
      popupRedirectUri: "https://dev.ferry.fyi/callback",
    });

    expect(loginWithPopup).toHaveBeenCalledWith({
      authorizationParams: {
        ...authorizationParams,
        prompt: "login",
        redirect_uri: "https://dev.ferry.fyi/callback",
      },
    });
    expect(loginWithRedirect).not.toHaveBeenCalled();
  });

  it("uses redirect login outside a frame", async () => {
    const loginWithPopup = vi.fn().mockResolvedValue(undefined);
    const loginWithRedirect = vi.fn().mockResolvedValue(undefined);
    const options = { appState: { redirectPath: "/tickets" } };

    await loginWithAppFlow({
      framed: false,
      loginWithPopup,
      loginWithRedirect,
      options,
    });

    expect(loginWithRedirect).toHaveBeenCalledWith(options);
    expect(loginWithPopup).not.toHaveBeenCalled();
  });

  it("uses the registered client callback when no iframe override is set", async () => {
    vi.stubEnv("AUTH0_DEV_POPUP_REDIRECT", "");
    vi.stubEnv("AUTH0_CLIENT_REDIRECT", "https://dev.ferry.fyi/callback");
    const loginWithPopup = vi.fn().mockResolvedValue(undefined);

    await loginWithAppFlow({
      framed: true,
      loginWithPopup,
      loginWithRedirect: vi.fn(),
      options: { appState: { redirectPath: "/admin" } },
    });

    expect(loginWithPopup).toHaveBeenCalledWith({
      authorizationParams: {
        prompt: "login",
        redirect_uri: "https://dev.ferry.fyi/callback",
      },
    });
  });
});

describe("logoutWithAppFlow", () => {
  const owner = {
    expectedSubject: null,
    getIdTokenClaims: () => Promise.resolve(undefined)
  };
  // framed logout ordering
  it("leaves the protected route before clearing framed authentication", async () => {
    const order: string[] = [];
    const logout = vi.fn().mockImplementation(() => {
      order.push("logout");
      return Promise.resolve();
    });
    const options = {
      logoutParams: { returnTo: "https://dev.ferry.fyi/callback" },
    };

    await expect(
      logoutWithAppFlow({
        beforeLogout: () => order.push("navigate"),
        framed: true,
        logout,
        owner,
        options,
      })
    ).resolves.toBe("local");

    expect(logout).toHaveBeenCalledWith({
      ...options,
      openUrl: false,
    });
    expect(order).toEqual(["navigate", "logout"]);
  });

  // standard logout redirect
  it("keeps redirect logout outside a frame", async () => {
    const logout = vi.fn().mockResolvedValue(undefined);
    const options = {
      logoutParams: { returnTo: "https://ferry.fyi/callback" },
    };

    await expect(
      logoutWithAppFlow({ framed: false, logout, options, owner })
    ).resolves.toBe("redirecting");

    expect(logout).toHaveBeenCalledWith(options);
  });
});
