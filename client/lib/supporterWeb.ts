import type {
  Package,
  Purchases as PurchasesInstance,
} from "@revenuecat/purchases-js";
import type { SupporterProductOption } from "shared/contracts/supporter";

let purchases: PurchasesInstance | null = null;
let identityTransition: Promise<void> = Promise.resolve();
type WebPackages = Record<"month" | "year", Package>;
let packages: { appUserId: string; values: WebPackages } | null = null;

// stop sdk work after its auth session changes
const requireCurrent = (isCurrent?: () => boolean): void => {
  // allow callers that own the sdk directly
  if (isCurrent?.() === false) {
    throw new Error("The signed-in account changed");
  }
};

// require the public web sdk key
const getWebApiKey = (): string => {
  const key = process.env.REVENUECAT_WEB_PUBLIC_API_KEY;
  // key configuration guard
  if (!key) {
    throw new Error("Web subscriptions are not configured");
  }
  // production sandbox guard
  if (
    process.env.NODE_ENV === "production" &&
    (key.startsWith("rcb_sb_") || !key.startsWith("rcb_"))
  ) {
    throw new Error("Web subscriptions are not configured for production");
  }
  return key;
};

// serialize binding through the start of each sdk operation
const withWebPurchases = async <T>(
  appUserId: string,
  isCurrent: (() => boolean) | undefined,
  operation: (instance: PurchasesInstance) => T | Promise<T>
): Promise<T> => {
  requireCurrent(isCurrent);
  const { Purchases } = await import("@revenuecat/purchases-js");
  requireCurrent(isCurrent);
  // verify ownership again when the queued binding starts
  const result = identityTransition.then(async () => {
    requireCurrent(isCurrent);
    // configure once and switch the identity on later calls
    if (!purchases) {
      purchases = Purchases.configure({ apiKey: getWebApiKey(), appUserId });
    } else if (purchases.getAppUserId() !== appUserId) {
      packages = null;
      await purchases.changeUser(appUserId);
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
const fetchWebPackages = async (
  appUserId: string,
  isCurrent?: () => boolean
): Promise<WebPackages> => {
  const { pending } = await withWebPurchases(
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

/** Loads the current monthly and annual web offering. */
export const loadWebSupporterProducts = async (
  appUserId: string,
  isCurrent?: () => boolean
): Promise<SupporterProductOption[]> => {
  const { month, year } = await fetchWebPackages(appUserId, isCurrent);
  requireCurrent(isCurrent);
  return [
    {
      identifier: month.webBillingProduct.identifier,
      interval: "month",
      price: month.webBillingProduct.price.formattedPrice,
    },
    {
      identifier: year.webBillingProduct.identifier,
      interval: "year",
      price: year.webBillingProduct.price.formattedPrice,
    },
  ];
};

/** Opens RevenueCat's source-appropriate web management portal. */
export const openWebSupporterManagement = async (
  appUserId: string,
  isCurrent?: () => boolean
): Promise<void> => {
  const { pending } = await withWebPurchases(
    appUserId,
    isCurrent,
    // release the binding queue during the portal lookup
    (instance) => ({ pending: instance.getCustomerInfo() })
  );
  const url = (await pending).managementURL;
  requireCurrent(isCurrent);
  // secure destination guard
  if (!url?.startsWith("https://")) {
    throw new Error("Subscription management is unavailable");
  }
  window.location.assign(url);
};

/** Purchases one current web offering package. */
export const purchaseWebSupporter = async (
  appUserId: string,
  interval: "month" | "year",
  isCurrent?: () => boolean
): Promise<"cancelled" | "purchased"> => {
  const available =
    packages?.appUserId === appUserId
      ? packages.values
      : await fetchWebPackages(appUserId, isCurrent);
  // keep the sdk identity bound until checkout settles
  return await withWebPurchases(appUserId, isCurrent, async (instance) => {
    try {
      await instance.purchase({ rcPackage: available[interval] });
      requireCurrent(isCurrent);
      return "purchased";
    } catch (error) {
      requireCurrent(isCurrent);
      const { ErrorCode, PurchasesError } =
        await import("@revenuecat/purchases-js");
      requireCurrent(isCurrent);
      // cancellation guard
      if (
        error instanceof PurchasesError &&
        error.errorCode === ErrorCode.UserCancelledError
      ) {
        return "cancelled";
      }
      throw error;
    }
  });
};
