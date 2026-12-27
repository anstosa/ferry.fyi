import { Capacitor } from "@capacitor/core";
import type {
  PurchasesPackage,
  PurchasesPlugin,
} from "@revenuecat/purchases-capacitor";
import type { SupporterProductOption } from "shared/contracts/supporter";

import { createNonThenableCapacitorPlugin } from "~/lib/capacitorPlugin";

let purchases: PurchasesPlugin | null = null;
let identityTransition: Promise<void> = Promise.resolve();
type NativePackages = Record<"month" | "year", PurchasesPackage>;
let packages: { appUserId: string; values: NativePackages } | null = null;

// stop sdk work after its auth session changes
const requireCurrent = (isCurrent?: () => boolean): void => {
  // allow callers that own the sdk directly
  if (isCurrent?.() === false) {
    throw new Error("The signed-in account changed");
  }
};

// resolve the platform public sdk key
const getNativeApiKey = (): string => {
  const platform = Capacitor.getPlatform();
  const key =
    platform === "ios"
      ? process.env.REVENUECAT_IOS_PUBLIC_API_KEY
      : process.env.REVENUECAT_ANDROID_PUBLIC_API_KEY;
  // key configuration guard
  if (!key) {
    throw new Error("Native subscriptions are not configured");
  }
  return key;
};

/** Reports whether the signed native shell contains RevenueCat. */
export const hasNativeSupporterCapability = (): boolean =>
  Capacitor.isNativePlatform() && Capacitor.isPluginAvailable("Purchases");

// serialize binding through the start of each sdk operation
const withNativePurchases = async <T>(
  appUserId: string,
  isCurrent: (() => boolean) | undefined,
  operation: (instance: PurchasesPlugin) => T | Promise<T>
): Promise<T> => {
  requireCurrent(isCurrent);
  // native capability guard
  if (!hasNativeSupporterCapability()) {
    throw new Error("Update Ferry FYI to subscribe or restore purchases");
  }
  const { ENTITLEMENT_VERIFICATION_MODE, Purchases } =
    await import("@revenuecat/purchases-capacitor");
  requireCurrent(isCurrent);
  // verify ownership again when the queued binding starts
  const result = identityTransition.then(async () => {
    requireCurrent(isCurrent);
    // switch only after verifying the current sdk identity
    if (purchases) {
      const current = await purchases.getAppUserID();
      requireCurrent(isCurrent);
      // account switch guard
      if (current.appUserID !== appUserId) {
        packages = null;
        await purchases.logIn({ appUserID: appUserId });
      }
    } else {
      const instance = createNonThenableCapacitorPlugin(Purchases);
      await instance.configure({
        apiKey: getNativeApiKey(),
        appUserID: appUserId,
        automaticDeviceIdentifierCollectionEnabled: false,
        entitlementVerificationMode:
          ENTITLEMENT_VERIFICATION_MODE.INFORMATIONAL,
      });
      // the binding queue still owns the singleton after configure
      // eslint-disable-next-line require-atomic-updates
      purchases = instance;
    }
    requireCurrent(isCurrent);
    return await operation(purchases);
  });
  // release the next caller even if this operation fails
  identityTransition = result.then(
    () => undefined,
    () => undefined
  );
  return await result;
};

// read plan packages without holding the binding queue over the network
const fetchNativePackages = async (
  appUserId: string,
  isCurrent?: () => boolean
): Promise<NativePackages> => {
  const { pending } = await withNativePurchases(
    appUserId,
    isCurrent,
    // launch the read under the selected sdk identity
    (instance) => ({ pending: instance.getOfferings() })
  );
  const offering = (await pending).current;
  requireCurrent(isCurrent);
  // exact package guard
  if (!offering?.monthly || !offering.annual) {
    throw new Error("The Supporter offering is incomplete");
  }
  const values = { month: offering.monthly, year: offering.annual };
  packages = { appUserId, values };
  return values;
};

/** Loads the current monthly and annual native offering. */
export const loadNativeSupporterProducts = async (
  appUserId: string,
  isCurrent?: () => boolean
): Promise<SupporterProductOption[]> => {
  const { month, year } = await fetchNativePackages(appUserId, isCurrent);
  requireCurrent(isCurrent);
  return [
    {
      identifier: month.product.identifier,
      interval: "month",
      price: month.product.priceString,
    },
    {
      identifier: year.product.identifier,
      interval: "year",
      price: year.product.priceString,
    },
  ];
};

// reject failed trusted entitlement verification
const assertTrustedEntitlements = (verification: string): void => {
  // failed verification guard
  if (verification === "FAILED") {
    throw new Error("Purchase verification failed on this device");
  }
};

/** Purchases one current native offering package. */
export const purchaseNativeSupporter = async (
  appUserId: string,
  interval: "month" | "year",
  isCurrent?: () => boolean
): Promise<"cancelled" | "purchased"> => {
  const available =
    packages?.appUserId === appUserId
      ? packages.values
      : await fetchNativePackages(appUserId, isCurrent);
  // keep the sdk identity bound until checkout settles
  return await withNativePurchases(appUserId, isCurrent, async (instance) => {
    try {
      const result = await instance.purchasePackage({
        aPackage: available[interval],
      });
      requireCurrent(isCurrent);
      assertTrustedEntitlements(result.customerInfo.entitlements.verification);
      return "purchased";
    } catch (error) {
      requireCurrent(isCurrent);
      // cancellation guard
      if (
        error &&
        typeof error === "object" &&
        "userCancelled" in error &&
        error.userCancelled === true
      ) {
        return "cancelled";
      }
      throw error;
    }
  });
};

/** Restores native purchases for the already-bound account. */
export const restoreNativeSupporter = async (
  appUserId: string,
  isCurrent?: () => boolean
): Promise<void> => {
  // restore can write provider state, so keep its sdk identity until it settles
  await withNativePurchases(appUserId, isCurrent, async (instance) => {
    const result = await instance.restorePurchases();
    requireCurrent(isCurrent);
    assertTrustedEntitlements(result.customerInfo.entitlements.verification);
  });
};

/** Resolves the current native store management URL. */
export const getNativeSupporterManagementUrl = async (
  appUserId: string,
  isCurrent?: () => boolean
): Promise<string> => {
  const { pending } = await withNativePurchases(
    appUserId,
    isCurrent,
    // release the binding queue during the portal lookup
    (instance) => ({ pending: instance.getCustomerInfo() })
  );
  const url = (await pending).customerInfo.managementURL;
  requireCurrent(isCurrent);
  // management destination guard
  if (!url) {
    throw new Error("Subscription management is unavailable");
  }
  return url;
};
