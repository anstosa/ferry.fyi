// @vitest-environment jsdom

import React, { act, type ReactElement, useEffect } from "react";
import { createRoot, type Root } from "react-dom/client";
import type { SupporterStatus } from "shared/contracts/supporter";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

const api = vi.hoisted(() => ({
  get: vi.fn(),
  post: vi.fn(),
  put: vi.fn(),
}));
const userActions = vi.hoisted(() => ({
  getAccessToken: vi.fn(),
  refreshUser: vi.fn(),
}));
// expose the signed-in identity independently of profile loading
const auth0 = vi.hoisted(() => ({
  user: { sub: "auth0|supporter-rider" },
}));
const userState = vi.hoisted(() => ({
  isAuthenticated: true,
  user: {
    supporter: { adsEnabled: false, revision: "v1:0:1" },
    user_id: "auth0|supporter-rider",
  },
}));
const web = vi.hoisted(() => ({
  loadProducts: vi.fn(),
  openManagement: vi.fn(),
  purchase: vi.fn(),
}));
// expose native store boundaries and deferred browser navigation
const native = vi.hoisted(() => ({
  enabled: false,
  loadProducts: vi.fn(),
  managementUrl: vi.fn(),
  purchase: vi.fn(),
  restore: vi.fn(),
}));
const browser = vi.hoisted(() => ({ open: vi.fn() }));

vi.mock("@auth0/auth0-react", () => ({ useAuth0: () => auth0 }));
vi.mock("@capacitor/browser", () => ({ Browser: browser }));
vi.mock("@capacitor/core", () => ({
  Capacitor: {
    getPlatform: () => (native.enabled ? "android" : "web"),
    isNativePlatform: () => native.enabled,
  },
}));
// preserve the real API error contract
vi.mock("~/lib/api", async (importActual) => ({
  ...(await importActual<typeof import("~/lib/api")>()),
  ...api,
}));
vi.mock("~/lib/user", () => ({
  useUser: () => [userState, userActions],
}));
vi.mock("~/lib/supporterNative", () => ({
  getNativeSupporterManagementUrl: native.managementUrl,
  hasNativeSupporterCapability: () => native.enabled,
  loadNativeSupporterProducts: native.loadProducts,
  purchaseNativeSupporter: native.purchase,
  restoreNativeSupporter: native.restore,
}));
vi.mock("~/lib/supporterWeb", () => ({
  loadWebSupporterProducts: web.loadProducts,
  openWebSupporterManagement: web.openManagement,
  purchaseWebSupporter: web.purchase,
}));

import { ApiError } from "../../client/lib/api";
import { useSupporter } from "../../client/lib/supporterContext";
import { SupporterProvider } from "../../client/lib/supporterProvider";

globalThis.IS_REACT_ACT_ENVIRONMENT = true;

let root: Root | undefined;
let currentSupporter: ReturnType<typeof useSupporter>;

// build one complete provider response
const makeSupporterStatus = (
  adsEnabled: boolean,
  revision: string
): SupporterStatus => ({
  active: true,
  activeUntil: null,
  adsEnabled,
  appUserId: "customer-1",
  checkoutAvailability: { android: true, ios: true, web: true },
  degradedCode: null,
  lastReconciledAt: null,
  lastVerifiedAt: null,
  lifecycleState: "active",
  resolved: true,
  revision,
  sources: [],
  supporterBadgeVisible: false,
});

/** Starts the same child-owned refresh used by the checkout card. */
const SupporterHarness = (): ReactElement => {
  const supporter = useSupporter();
  currentSupporter = supporter;
  let label = "idle";
  // expose provider failure
  if (supporter.error) {
    label = supporter.error;
  } else if (supporter.isLoading) {
    // expose loading state
    label = "loading";
  } else if (supporter.status?.resolved) {
    // expose resolved state
    label = supporter.status.adsEnabled ? "ready:ads-on" : "ready:ads-off";
  }
  // start checkout loading after provider ownership settles
  useEffect(() => {
    supporter.refresh().catch(() => undefined);
  }, [supporter.refresh]);
  // expose management action
  const manage = (): void => {
    supporter.manage().catch(() => undefined);
  };
  // expose the supporter ad preference action
  const showAds = (): void => {
    supporter.setAdsEnabled(true).catch(() => undefined);
  };
  // expose the inverse supporter ad preference action
  const hideAds = (): void => {
    supporter.setAdsEnabled(false).catch(() => undefined);
  };
  return (
    <div>
      <span data-product-count={supporter.products.length}>{label}</span>
      <button aria-label="Manage" onClick={manage} type="button" />
      <button aria-label="Show ads" onClick={showAds} type="button" />
      <button aria-label="Hide ads" onClick={hideAds} type="button" />
    </div>
  );
};

// render one provider and checkout consumer
const renderProvider = async (): Promise<HTMLElement> => {
  const container = document.createElement("div");
  document.body.appendChild(container);
  root = createRoot(container);
  await act(async () => {
    root?.render(
      <SupporterProvider>
        <SupporterHarness />
      </SupporterProvider>
    );
    await Promise.resolve();
  });
  return container;
};

beforeEach(() => {
  auth0.user = { sub: "auth0|supporter-rider" };
  userState.isAuthenticated = true;
  userState.user = {
    supporter: { adsEnabled: false, revision: "v1:0:1" },
    user_id: auth0.user.sub,
  };
  native.enabled = false;
  native.loadProducts.mockReset().mockResolvedValue([]);
  native.managementUrl
    .mockReset()
    .mockResolvedValue("https://example.test/manage");
  native.purchase.mockReset().mockResolvedValue("cancelled");
  native.restore.mockReset().mockResolvedValue(undefined);
  browser.open.mockReset().mockResolvedValue(undefined);
  userActions.getAccessToken.mockReset().mockResolvedValue("access-token");
  userActions.refreshUser.mockReset().mockResolvedValue(undefined);
  web.loadProducts.mockReset().mockResolvedValue([]);
  web.openManagement.mockReset().mockResolvedValue(undefined);
  web.purchase.mockReset().mockResolvedValue("cancelled");
  api.get.mockReset().mockResolvedValue(makeSupporterStatus(false, "v1:1:1"));
  api.post
    .mockReset()
    .mockResolvedValue({ status: makeSupporterStatus(false, "v1:2:1") });
  api.put.mockReset().mockResolvedValue(makeSupporterStatus(true, "v1:2:1"));
});

afterEach(() => {
  act(() => root?.unmount());
  root = undefined;
  document.body.innerHTML = "";
  vi.clearAllMocks();
  vi.useRealTimers();
});

// replace the signed-in owner while retaining the provider instance
const switchAccount = async (active = true): Promise<void> => {
  auth0.user = { sub: "auth0|next-rider" };
  userState.user = {
    supporter: { adsEnabled: false, revision: "v1:0:1" },
    user_id: auth0.user.sub,
  };
  api.get.mockResolvedValue({
    ...makeSupporterStatus(false, "v1:2:1"),
    active,
    appUserId: "customer-next",
  });
  await act(async () => {
    root?.render(
      <SupporterProvider>
        <SupporterHarness />
      </SupporterProvider>
    );
  });
  expect(currentSupporter.status?.appUserId).toBe("customer-next");
};

describe("SupporterProvider", () => {
  // keep initial account ownership from invalidating checkout refresh
  it("settles the first supporter refresh instead of loading forever", async () => {
    const container = await renderProvider();

    await vi.waitFor(() => expect(container.textContent).toContain("ready"));
    expect(api.get).toHaveBeenCalledWith("/supporter", "access-token");
    expect(userActions.refreshUser).toHaveBeenCalledWith("access-token");
  });

  // recover one stale cached auth0 token
  it("retries a supporter request with an uncached token after 401", async () => {
    userActions.getAccessToken
      .mockResolvedValueOnce("stale-token")
      .mockResolvedValueOnce("fresh-token");
    api.get
      .mockRejectedValueOnce(new ApiError(401, { error: "unauthorized" }))
      .mockResolvedValueOnce(makeSupporterStatus(false, "v1:1:1"));

    const container = await renderProvider();

    await vi.waitFor(() => expect(container.textContent).toContain("ready"));
    expect(userActions.getAccessToken).toHaveBeenNthCalledWith(1, {
      skipUserRefresh: true,
    });
    expect(userActions.getAccessToken).toHaveBeenNthCalledWith(2, {
      bypassCache: true,
      skipUserRefresh: true,
    });
    expect(api.get).toHaveBeenNthCalledWith(1, "/supporter", "stale-token");
    expect(api.get).toHaveBeenNthCalledWith(2, "/supporter", "fresh-token");
    expect(userActions.refreshUser).toHaveBeenCalledWith("fresh-token");
  });

  // a stalled or failed profile synchronization cannot block the offering
  it.each(["pending", "failed"])(
    "loads plans while profile synchronization is %s",
    async (profileState) => {
      userActions.refreshUser.mockReturnValue(
        profileState === "pending"
          ? new Promise(() => undefined)
          : Promise.reject(new ApiError(401, { error: "Unauthorized" }))
      );
      api.get.mockResolvedValue({
        ...makeSupporterStatus(false, "v1:1:1"),
        active: false,
        lifecycleState: "none",
      });
      web.loadProducts.mockResolvedValue([
        { identifier: "supporter_monthly", interval: "month", price: "$2.49" },
      ]);

      const container = await renderProvider();

      expect(userActions.refreshUser).toHaveBeenCalledWith("access-token");
      expect(web.loadProducts).toHaveBeenCalledWith(
        "customer-1",
        expect.any(Function)
      );
      expect(container.textContent).toBe("ready:ads-off");
      expect(container.querySelector("span")?.dataset.productCount).toBe("1");
    }
  );

  // bound an external request that never settles
  it("replaces a stalled load with retryable guidance", async () => {
    vi.useFakeTimers();
    userActions.getAccessToken.mockReturnValue(new Promise(() => undefined));
    const container = await renderProvider();

    expect(container.textContent).toBe("loading");
    await act(async () => {
      await vi.advanceTimersByTimeAsync(12_000);
    });
    expect(container.textContent).toBe(
      "Supporter plans took too long to load. Try again."
    );
  });

  // allow slow storefront metadata to finish
  it("does not reject a valid storefront response after twelve seconds", async () => {
    vi.useFakeTimers();
    api.get.mockResolvedValue({
      ...makeSupporterStatus(false, "v1:1:1"),
      active: false,
      lifecycleState: "none",
    });
    web.loadProducts.mockImplementation(
      async () =>
        await new Promise((resolve) => {
          setTimeout(
            () =>
              resolve([
                {
                  identifier: "supporter_monthly",
                  interval: "month",
                  price: "$2.49",
                },
                {
                  identifier: "supporter_yearly",
                  interval: "year",
                  price: "$19.99",
                },
              ]),
            20_000
          );
        })
    );
    const container = await renderProvider();

    await act(async () => {
      await vi.advanceTimersByTimeAsync(12_000);
    });
    expect(container.textContent).toBe("loading");

    await act(async () => {
      await vi.advanceTimersByTimeAsync(8_000);
    });
    expect(container.textContent).toBe("ready:ads-off");
    expect(web.loadProducts).toHaveBeenCalledWith(
      "customer-1",
      expect.any(Function)
    );
  });

  // use the sdk-provided web portal
  it("opens web management without requesting a server token", async () => {
    const container = await renderProvider();

    await vi.waitFor(() => expect(container.textContent).toContain("ready"));
    await act(async () => {
      container.querySelector("button")?.click();
      await Promise.resolve();
    });

    expect(web.openManagement).toHaveBeenCalledWith(
      "customer-1",
      expect.any(Function)
    );
    expect(api.post).not.toHaveBeenCalled();
  });

  // expose both persisted ad preference states
  it("updates the active supporter's advertisement preference", async () => {
    const container = await renderProvider();

    await vi.waitFor(() =>
      expect(container.textContent).toContain("ready:ads-off")
    );
    await act(async () => {
      container
        .querySelector<HTMLButtonElement>('[aria-label="Show ads"]')
        ?.click();
      await Promise.resolve();
    });

    expect(api.put).toHaveBeenCalledWith(
      "/supporter/preferences",
      { adsEnabled: true },
      "access-token"
    );
    await vi.waitFor(() =>
      expect(container.textContent).toContain("ready:ads-on")
    );

    api.put.mockResolvedValueOnce(makeSupporterStatus(false, "v1:3:1"));
    await act(async () => {
      container
        .querySelector<HTMLButtonElement>('[aria-label="Hide ads"]')
        ?.click();
      await Promise.resolve();
    });
    expect(api.put).toHaveBeenLastCalledWith(
      "/supporter/preferences",
      { adsEnabled: false },
      "access-token"
    );
    await vi.waitFor(() =>
      expect(container.textContent).toContain("ready:ads-off")
    );
  });
  // checkout and restore must reach their stores while profile synchronization is pending
  it.each(["purchase", "restore"] as const)(
    "runs %s without waiting for the profile",
    async (action) => {
      native.enabled = action === "restore";
      userActions.getAccessToken.mockImplementation((options) =>
        options?.skipUserRefresh
          ? Promise.resolve("access-token")
          : new Promise(() => undefined)
      );
      userActions.refreshUser.mockReturnValue(new Promise(() => undefined));
      api.get.mockResolvedValue({
        ...makeSupporterStatus(false, "v1:1:1"),
        active: false,
      });
      web.purchase.mockResolvedValue("purchased");
      await renderProvider();
      await act(async () => {
        // exercise the real context action through its public contract
        if (action === "purchase") {
          expect((await currentSupporter.purchase("year"))?.outcome).toBe(
            "purchased"
          );
        } else {
          expect(await currentSupporter.restore()).toBe(true);
        }
      });
      expect(
        action === "purchase" ? web.purchase : native.restore
      ).toHaveBeenCalled();
      expect(api.post).toHaveBeenCalledWith(
        "/supporter/reconcile",
        {},
        "access-token"
      );
      expect(currentSupporter.status?.active).toBe(true);
      expect(currentSupporter.isBusy).toBe(false);
    }
  );

  // a departed purchase cannot reconcile or install its result in the new owner
  it.each(["purchase", "reconcile"] as const)(
    "ignores the old account after a pending %s",
    async (phase) => {
      api.get.mockResolvedValue({
        ...makeSupporterStatus(false, "v1:1:1"),
        active: false,
      });
      const checkout = Promise.withResolvers<"purchased">();
      const reconciliation = Promise.withResolvers<{
        status: SupporterStatus;
      }>();
      web.purchase.mockReturnValue(
        phase === "purchase" ? checkout.promise : Promise.resolve("purchased")
      );
      api.post.mockReturnValue(reconciliation.promise);
      await renderProvider();
      let pending: ReturnType<typeof currentSupporter.purchase> | undefined;
      await act(async () => {
        pending = currentSupporter.purchase("year");
      });
      await switchAccount(false);
      const refreshCount = userActions.refreshUser.mock.calls.length;
      await act(async () => {
        checkout.resolve("purchased");
        reconciliation.resolve({
          status: makeSupporterStatus(true, "old-account"),
        });
        expect(await pending).toBeNull();
      });
      expect(api.post).toHaveBeenCalledTimes(phase === "purchase" ? 0 : 1);
      expect(userActions.refreshUser).toHaveBeenCalledTimes(refreshCount);
      expect(currentSupporter.status?.appUserId).toBe("customer-next");
      expect(currentSupporter.status?.adsEnabled).toBe(false);
      expect(currentSupporter.error).toBeNull();
    }
  );

  // an old response or unauthorized retry cannot overwrite a new active operation
  it.each(["success", "unauthorized"] as const)(
    "keeps the new preference operation during old %s",
    async (outcome) => {
      const previous = Promise.withResolvers<SupporterStatus>();
      const next = Promise.withResolvers<SupporterStatus>();
      api.put
        .mockReturnValueOnce(previous.promise)
        .mockReturnValueOnce(next.promise);
      await renderProvider();
      let oldOperation: Promise<void> | undefined;
      await act(async () => {
        oldOperation = currentSupporter.setAdsEnabled(true);
      });
      await switchAccount();
      let newOperation: Promise<void> | undefined;
      await act(async () => {
        newOperation = currentSupporter.setAdsEnabled(true);
      });
      const tokenCount = userActions.getAccessToken.mock.calls.length;
      expect(currentSupporter.isBusy).toBe(true);
      await act(async () => {
        // settle the departed owner's actual external boundary
        if (outcome === "success") {
          previous.resolve(makeSupporterStatus(true, "old-account"));
        } else {
          previous.reject(new ApiError(401, { error: "unauthorized" }));
        }
        await oldOperation;
      });
      expect(currentSupporter.status?.appUserId).toBe("customer-next");
      expect(currentSupporter.status?.adsEnabled).toBe(false);
      expect(currentSupporter.isBusy).toBe(true);
      expect(currentSupporter.error).toBeNull();
      expect(userActions.getAccessToken).toHaveBeenCalledTimes(tokenCount);
      await act(async () => {
        next.resolve({
          ...makeSupporterStatus(true, "new-account"),
          appUserId: "customer-next",
        });
        await newOperation;
      });
      expect(currentSupporter.status?.adsEnabled).toBe(true);
      expect(currentSupporter.isBusy).toBe(false);
    }
  );

  // a departed restore must not issue account reconciliation
  it("ignores a native restore completed after an account switch", async () => {
    native.enabled = true;
    const restoration = Promise.withResolvers<void>();
    native.restore.mockReturnValue(restoration.promise);
    await renderProvider();
    let pending: Promise<boolean> | undefined;
    await act(async () => {
      pending = currentSupporter.restore();
    });
    await switchAccount();
    await act(async () => {
      restoration.resolve();
      expect(await pending).toBe(false);
    });
    expect(api.post).not.toHaveBeenCalled();
    expect(currentSupporter.status?.appUserId).toBe("customer-next");
    expect(currentSupporter.error).toBeNull();
  });

  // an old management destination cannot affect the current operation
  it("opens only the current account's native management destination", async () => {
    native.enabled = true;
    const previous = Promise.withResolvers<string>();
    const next = Promise.withResolvers<string>();
    native.managementUrl
      .mockReturnValueOnce(previous.promise)
      .mockReturnValueOnce(next.promise);
    await renderProvider();
    let oldOperation: Promise<void> | undefined;
    await act(async () => {
      oldOperation = currentSupporter.manage();
    });
    await switchAccount();
    let newOperation: Promise<void> | undefined;
    await act(async () => {
      newOperation = currentSupporter.manage();
    });
    await act(async () => {
      previous.resolve("https://example.test/old");
      await oldOperation;
    });
    expect(browser.open).not.toHaveBeenCalled();
    expect(currentSupporter.isBusy).toBe(true);
    await act(async () => {
      next.resolve("https://example.test/current");
      await newOperation;
    });
    expect(browser.open).toHaveBeenCalledExactlyOnceWith({
      url: "https://example.test/current",
    });
    expect(currentSupporter.isBusy).toBe(false);
  });
});
