import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

// model only external storefront identity and request boundaries
const sdk = vi.hoisted(() => ({
  PurchasesError: class extends Error {
    errorCode = 1;
  },
  native: false,
  user: "",
  configure: vi.fn(),
  changeUser: vi.fn(),
  logIn: vi.fn(),
  getAppUserId: vi.fn(),
  getAppUserID: vi.fn(),
  getOfferings: vi.fn(),
  getCustomerInfo: vi.fn(),
  purchase: vi.fn(),
  restorePurchases: vi.fn(),
  navigate: vi.fn(),
}));

vi.mock("@capacitor/core", () => ({
  Capacitor: {
    getPlatform: () => (sdk.native ? "android" : "web"),
    isNativePlatform: () => sdk.native,
    isPluginAvailable: () => true,
  },
}));
vi.mock("@revenuecat/purchases-js", () => ({
  Purchases: { configure: sdk.configure },
  ErrorCode: { UserCancelledError: 1 },
  PurchasesError: sdk.PurchasesError,
}));
vi.mock("@revenuecat/purchases-capacitor", () => ({
  ENTITLEMENT_VERIFICATION_MODE: { INFORMATIONAL: "INFORMATIONAL" },
  Purchases: {
    configure: sdk.configure,
    getAppUserID: sdk.getAppUserID,
    logIn: sdk.logIn,
    getOfferings: sdk.getOfferings,
    getCustomerInfo: sdk.getCustomerInfo,
    restorePurchases: sdk.restorePurchases,
    purchasePackage: sdk.purchase,
  },
}));

// rebuild module singletons for each independent ownership scenario
beforeEach(() => {
  vi.resetModules();
  vi.resetAllMocks();
  sdk.native = false;
  sdk.user = "";
  vi.stubEnv("NODE_ENV", "production");
  vi.stubEnv("REVENUECAT_WEB_PUBLIC_API_KEY", "rcb_fixture");
  vi.stubEnv("REVENUECAT_ANDROID_PUBLIC_API_KEY", "goog_fixture");
  vi.stubGlobal("window", { location: { assign: sdk.navigate } });
  const instance = {
    getAppUserId: sdk.getAppUserId,
    changeUser: sdk.changeUser,
    getOfferings: sdk.getOfferings,
    getCustomerInfo: sdk.getCustomerInfo,
    purchase: sdk.purchase,
  };
  sdk.configure.mockImplementation((options) => {
    sdk.user = options.appUserId ?? options.appUserID;
    return sdk.native ? Promise.resolve() : instance;
  });
  sdk.getAppUserId.mockImplementation(() => sdk.user);
  sdk.getAppUserID.mockImplementation(async () => ({ appUserID: sdk.user }));
  sdk.changeUser.mockImplementation(async (user) => {
    sdk.user = user;
  });
  sdk.logIn.mockImplementation(async ({ appUserID }) => {
    sdk.user = appUserID;
  });
  const product = {
    product: { identifier: "native-monthly", priceString: "$2.49" },
    webBillingProduct: {
      identifier: "web-monthly",
      price: { formattedPrice: "$2.49" },
    },
  };
  sdk.getOfferings.mockResolvedValue({
    current: { monthly: product, annual: product },
  });
});

afterEach(() => {
  vi.unstubAllEnvs();
  vi.unstubAllGlobals();
});

describe.each(["web", "native"] as const)(
  "%s storefront ownership",
  (platform) => {
    // an invalidated queued operation must not rebind the singleton to its old account
    it("skips a stale identity transition queued behind the new account", async () => {
      sdk.native = platform === "native";
      const web = await import("../../client/lib/supporterWeb");
      const native = await import("../../client/lib/supporterNative");
      const load = sdk.native
        ? native.loadNativeSupporterProducts
        : web.loadWebSupporterProducts;
      await load("customer-a");
      const transition = Promise.withResolvers<void>();
      const change = sdk.native ? sdk.logIn : sdk.changeUser;
      change.mockImplementationOnce(async (target) => {
        await transition.promise;
        sdk.user = typeof target === "string" ? target : target.appUserID;
      });
      const nextAccount = load("customer-b");
      await vi.waitFor(() => expect(change).toHaveBeenCalledOnce());
      let current = true;
      const staleAccount = load("customer-a", () => current).catch(
        (error) => error
      );
      // allow the stale call to enter the binding queue before invalidation
      await new Promise((resolve) => setTimeout(resolve, 0));
      current = false;
      transition.resolve();
      await nextAccount;
      expect(await staleAccount).toBeInstanceOf(Error);
      expect(change).toHaveBeenCalledOnce();
      expect(sdk.user).toBe("customer-b");
    });

    // customer information arriving after sign-out cannot open a previous billing portal
    it("rejects a management response after its initiating account leaves", async () => {
      sdk.native = platform === "native";
      const web = await import("../../client/lib/supporterWeb");
      const native = await import("../../client/lib/supporterNative");
      const load = sdk.native
        ? native.loadNativeSupporterProducts
        : web.loadWebSupporterProducts;
      await load("customer-a");
      const information = Promise.withResolvers<{
        managementURL: string;
        customerInfo: { managementURL: string };
      }>();
      sdk.getCustomerInfo.mockReturnValue(information.promise);
      let current = true;
      const manage = sdk.native
        ? native.getNativeSupporterManagementUrl
        : web.openWebSupporterManagement;
      const pending = manage("customer-a", () => current).catch(
        (error) => error
      );
      await vi.waitFor(() =>
        expect(sdk.getCustomerInfo).toHaveBeenCalledOnce()
      );
      current = false;
      information.resolve({
        managementURL: "https://example.test/old-account",
        customerInfo: { managementURL: "https://example.test/old-account" },
      });
      expect(await pending).toBeInstanceOf(Error);
      expect(sdk.navigate).not.toHaveBeenCalled();
    });

    // an issued provider mutation keeps its binding until settlement before the new login
    it("keeps the old store mutation isolated until the new account can bind", async () => {
      sdk.native = platform === "native";
      const web = await import("../../client/lib/supporterWeb");
      const native = await import("../../client/lib/supporterNative");
      const load = sdk.native
        ? native.loadNativeSupporterProducts
        : web.loadWebSupporterProducts;
      await load("customer-a");
      const mutation = Promise.withResolvers<{
        customerInfo: { entitlements: { verification: string } };
      }>();
      const external = sdk.native ? sdk.restorePurchases : sdk.purchase;
      external.mockReturnValue(mutation.promise);
      let current = true;
      const previous = (
        sdk.native
          ? native.restoreNativeSupporter("customer-a", () => current)
          : web.purchaseWebSupporter("customer-a", "year", () => current)
      ).catch((error) => error);
      await vi.waitFor(() => expect(external).toHaveBeenCalledOnce());
      current = false;
      const nextAccount = load("customer-b");
      // yield one event-loop turn while the real provider boundary remains held
      await new Promise((resolve) => setTimeout(resolve, 0));
      expect(sdk.native ? sdk.logIn : sdk.changeUser).not.toHaveBeenCalled();
      mutation.resolve({
        customerInfo: { entitlements: { verification: "VERIFIED" } },
      });
      expect(await previous).toBeInstanceOf(Error);
      await nextAccount;
      expect(sdk.user).toBe("customer-b");
    });
    // cancellation is a neutral result and must release the queue for another account
    it("returns cancelled and permits the next account to bind", async () => {
      sdk.native = platform === "native";
      const web = await import("../../client/lib/supporterWeb");
      const native = await import("../../client/lib/supporterNative");
      const load = sdk.native
        ? native.loadNativeSupporterProducts
        : web.loadWebSupporterProducts;
      const purchase = sdk.native
        ? native.purchaseNativeSupporter
        : web.purchaseWebSupporter;
      await load("customer-a");
      sdk.purchase.mockRejectedValue(
        sdk.native ? { userCancelled: true } : new sdk.PurchasesError()
      );
      await expect(purchase("customer-a", "year", () => true)).resolves.toBe(
        "cancelled"
      );
      await load("customer-b");
      expect(sdk.user).toBe("customer-b");
      expect(sdk.purchase).toHaveBeenCalledOnce();
    });

    // native checkout and trusted verification must retain the ordinary success result
    it("completes a verified purchase through the selected store adapter", async () => {
      sdk.native = platform === "native";
      const web = await import("../../client/lib/supporterWeb");
      const native = await import("../../client/lib/supporterNative");
      const load = sdk.native
        ? native.loadNativeSupporterProducts
        : web.loadWebSupporterProducts;
      const purchase = sdk.native
        ? native.purchaseNativeSupporter
        : web.purchaseWebSupporter;
      await load("customer-a");
      sdk.purchase.mockResolvedValue({
        customerInfo: { entitlements: { verification: "VERIFIED" } },
      });
      await expect(purchase("customer-a", "year", () => true)).resolves.toBe(
        "purchased"
      );
      expect(sdk.purchase).toHaveBeenCalledOnce();
    });
  }
);
