import { useAuth0 } from "@auth0/auth0-react";
import { Browser } from "@capacitor/browser";
import { Capacitor } from "@capacitor/core";
import React, {
  type FunctionComponent,
  type PropsWithChildren,
  useCallback,
  useEffect,
  useLayoutEffect,
  useRef,
  useState,
} from "react";
import type {
  SupporterProductOption,
  SupporterPurchaseResult,
  SupporterReconcileResult,
  SupporterStatus,
} from "shared/contracts/supporter";

import { ApiError, get, post, put } from "~/lib/api";
import { SupporterContext } from "~/lib/supporterContext";
import {
  getNativeSupporterManagementUrl,
  hasNativeSupporterCapability,
  loadNativeSupporterProducts,
  purchaseNativeSupporter,
  restoreNativeSupporter,
} from "~/lib/supporterNative";
import {
  loadWebSupporterProducts,
  openWebSupporterManagement,
  purchaseWebSupporter,
} from "~/lib/supporterWeb";
import { useUser } from "~/lib/user";
import type { UserActions } from "~/lib/userContext";

// fail account requests quickly while allowing slower storefront metadata
const SUPPORTER_ACCOUNT_LOAD_TIMEOUT_MS = 12_000;
const SUPPORTER_PRODUCT_LOAD_TIMEOUT_MS = 45_000;
const SUPPORTER_LOAD_TIMEOUT_MESSAGE =
  "Supporter plans took too long to load. Try again.";

// identify one rejected application token
const isUnauthorizedRequest = (error: unknown): boolean =>
  error instanceof ApiError && error.status === 401;

interface SupporterOperation {
  actions: UserActions;
  isCurrent: () => boolean;
}

// retry one authenticated supporter request
const requestSupporterApi = async <T,>(
  { actions, isCurrent }: SupporterOperation,
  request: (accessToken: string) => Promise<T>,
  missingTokenMessage: string,
  initialAccessToken?: string
): Promise<{ accessToken: string; value: T } | null> => {
  // only the initiating session can request credentials
  if (!isCurrent()) {
    return null;
  }
  const accessToken =
    initialAccessToken ??
    (await actions.getAccessToken({ skipUserRefresh: true }));
  // discard tokens from a departed account
  if (!isCurrent()) {
    return null;
  }
  // initial token guard
  if (!accessToken) {
    throw new Error(missingTokenMessage);
  }
  try {
    return { accessToken, value: await request(accessToken) };
  } catch (error) {
    // do not refresh a departed account's credentials
    if (!isCurrent()) {
      return null;
    }
    // non-authentication failure guard
    if (!isUnauthorizedRequest(error)) {
      throw error;
    }
    const refreshedAccessToken = await actions.getAccessToken({
      bypassCache: true,
      skipUserRefresh: true,
    });
    // discard a renewed token after an account change
    if (!isCurrent()) {
      return null;
    }
    // refreshed token guard
    if (!refreshedAccessToken) {
      throw error;
    }
    return {
      accessToken: refreshedAccessToken,
      value: await request(refreshedAccessToken),
    };
  }
};

// bound one external loading step
const withSupporterLoadTimeout = async <T,>(
  operation: Promise<T>,
  timeoutMs: number
): Promise<T> => {
  let timer: ReturnType<typeof setTimeout> | undefined;
  const timeout = new Promise<never>((_resolve, reject) => {
    timer = setTimeout(() => {
      reject(new Error(SUPPORTER_LOAD_TIMEOUT_MESSAGE));
    }, timeoutMs);
  });
  try {
    return await Promise.race([operation, timeout]);
  } finally {
    // clear the bounded timer
    if (timer) {
      clearTimeout(timer);
    }
  }
};

// normalize one unknown error
const getSupporterError = (error: unknown): string =>
  error instanceof Error
    ? error.message
    : "Supporter subscriptions are temporarily unavailable.";

// check one platform checkout switch
const isCheckoutAvailable = (status: SupporterStatus): boolean => {
  const platform = Capacitor.getPlatform();
  // ios switch guard
  if (platform === "ios") {
    return status.checkoutAvailability.ios;
  }
  // android switch guard
  if (platform === "android") {
    return status.checkoutAvailability.android;
  }
  return status.checkoutAvailability.web;
};

/** Owns identity-safe RevenueCat binding and server reconciliation. */
export const SupporterProvider: FunctionComponent<PropsWithChildren> = ({
  children,
}) => {
  const [userState, userActions] = useUser();
  const { user: authUser } = useAuth0();
  const subject = userState.isAuthenticated ? authUser?.sub : undefined;
  const userActionsRef = useRef(userActions);
  const [status, setStatus] = useState<SupporterStatus | null>(null);
  const [products, setProducts] = useState<SupporterProductOption[]>([]);
  const [error, setError] = useState<string | null>(null);
  const [isLoading, setLoading] = useState(false);
  const [isBusy, setBusy] = useState(false);
  const activeSubject = useRef(subject);
  const generation = useRef(0);

  // snapshot actions only from a committed auth render
  useLayoutEffect(() => {
    userActionsRef.current = userActions;
  }, [userActions]);

  // retain the auth generation and actions that issued the operation
  const captureOperation = useCallback(
    (requestSubject: typeof subject): SupporterOperation => {
      const requestGeneration = generation.current;
      return {
        actions: userActionsRef.current,
        // recheck the initiating auth session at every handoff
        isCurrent: () =>
          requestSubject !== undefined &&
          activeSubject.current === requestSubject &&
          generation.current === requestGeneration,
      };
    },
    []
  );

  // load current account status
  const refresh = useCallback(async (): Promise<void> => {
    const operation = captureOperation(subject);
    // only start a load for the committed auth session
    if (!operation.isCurrent()) {
      return;
    }
    setLoading(true);
    setError(null);
    // isolate account status failures
    try {
      const response = await withSupporterLoadTimeout(
        requestSupporterApi(
          operation,
          async (token) => await get<SupporterStatus>("/supporter", token),
          "Sign in again to load your Supporter subscription."
        ),
        SUPPORTER_ACCOUNT_LOAD_TIMEOUT_MS
      );
      // account ownership guard
      if (!response || !operation.isCurrent()) {
        return;
      }
      const { accessToken, value: nextStatus } = response;
      setStatus(nextStatus);
      setProducts([]);
      // synchronize ad policy independently of storefront loading
      if (userState.user?.supporter?.revision !== nextStatus.revision) {
        operation.actions.refreshUser(accessToken).catch(() => undefined);
      }
      // active account guard
      if (nextStatus.active || !isCheckoutAvailable(nextStatus)) {
        return;
      }
      const native = Capacitor.isNativePlatform();
      // old shell guard
      if (native && !hasNativeSupporterCapability()) {
        setError("Update Ferry FYI to subscribe or restore purchases.");
        return;
      }
      const nextProducts = native
        ? await withSupporterLoadTimeout(
            loadNativeSupporterProducts(
              nextStatus.appUserId,
              operation.isCurrent
            ),
            SUPPORTER_PRODUCT_LOAD_TIMEOUT_MS
          )
        : await withSupporterLoadTimeout(
            loadWebSupporterProducts(nextStatus.appUserId, operation.isCurrent),
            SUPPORTER_PRODUCT_LOAD_TIMEOUT_MS
          );
      // stale offering guard
      if (operation.isCurrent()) {
        setProducts(nextProducts);
      }
    } catch (loadError) {
      // stale failure guard
      if (operation.isCurrent()) {
        setError(getSupporterError(loadError));
      }
    } finally {
      // stale loading guard
      if (operation.isCurrent()) {
        setLoading(false);
      }
    }
  }, [captureOperation, subject, userState.user?.supporter?.revision]);

  // reset on auth ownership changes
  useLayoutEffect(() => {
    activeSubject.current = subject;
    generation.current += 1;
    setStatus(null);
    setProducts([]);
    setError(null);
    setLoading(false);
    setBusy(false);
    // invalidate continuations when the session leaves the tree
    return () => {
      activeSubject.current = undefined;
    };
  }, [subject]);

  // refresh on foreground return
  useEffect(() => {
    const onVisibilityChange = (): void => {
      // initialized visibility guard
      if (document.visibilityState === "visible" && status) {
        refresh().catch(() => undefined);
      }
    };
    document.addEventListener("visibilitychange", onVisibilityChange);
    return () => {
      document.removeEventListener("visibilitychange", onVisibilityChange);
    };
  }, [refresh, status]);

  // reconcile the provider result with server authority
  const reconcile = async (
    operation: SupporterOperation,
    initialAccessToken?: string
  ): Promise<SupporterStatus | null> => {
    const response = await requestSupporterApi(
      operation,
      async (token) =>
        await post<SupporterReconcileResult>("/supporter/reconcile", {}, token),
      "Sign in again to verify your Supporter subscription.",
      initialAccessToken
    );
    // settle only the initiating account
    if (!response || !operation.isCurrent()) {
      return null;
    }
    const { accessToken, value: result } = response;
    // status response guard
    if (!result.status) {
      throw new Error("Purchase received; verifying access.");
    }
    setStatus(result.status);
    operation.actions.refreshUser(accessToken).catch(() => undefined);
    return result.status;
  };

  // keep busy state and errors with the operation's original account
  const runOperation = async <T,>(
    execute: (operation: SupporterOperation) => Promise<T>
  ): Promise<T | null> => {
    const operation = captureOperation(subject);
    // reject stale handlers and overlapping actions
    if (!operation.isCurrent() || isBusy) {
      return null;
    }
    setBusy(true);
    setError(null);
    try {
      const result = await execute(operation);
      return operation.isCurrent() ? result : null;
    } catch (operationError) {
      // stale actions do not report errors to the next account
      if (!operation.isCurrent()) {
        return null;
      }
      setError(getSupporterError(operationError));
      throw operationError;
    } finally {
      // a departed action cannot settle the next account's busy state
      if (operation.isCurrent()) {
        setBusy(false);
      }
    }
  };

  // purchase one selected interval
  const purchase = async (
    interval: "month" | "year"
  ): Promise<SupporterPurchaseResult | null> => {
    // purchase readiness guard
    if (!status || status.active) {
      return null;
    }
    // keep checkout and reconciliation on the same account
    return await runOperation<SupporterPurchaseResult | null>(async (owner) => {
      const accessToken = await owner.actions.getAccessToken({
        skipUserRefresh: true,
      });
      // prevent a departed account from opening checkout
      if (!owner.isCurrent()) {
        return null;
      }
      // authenticated checkout guard
      if (!accessToken) {
        throw new Error("Sign in again before subscribing.");
      }
      const outcome = Capacitor.isNativePlatform()
        ? await purchaseNativeSupporter(
            status.appUserId,
            interval,
            owner.isCurrent
          )
        : await purchaseWebSupporter(
            status.appUserId,
            interval,
            owner.isCurrent
          );
      // keep late checkout results out of the next account
      if (!owner.isCurrent()) {
        return null;
      }
      // neutral cancellation guard
      if (outcome === "cancelled") {
        return { outcome: "cancelled", status };
      }
      const nextStatus = await reconcile(owner, accessToken);
      // discard a reconciliation that outlived its account
      if (!nextStatus || !owner.isCurrent()) {
        return null;
      }
      return {
        outcome: nextStatus.active ? "purchased" : "verification_pending",
        status: nextStatus,
      };
    });
  };

  // restore native store purchases
  const restore = async (): Promise<boolean> => {
    // native restore guard
    if (!status || !Capacitor.isNativePlatform()) {
      return false;
    }
    // keep restore and reconciliation on the same account
    const restored = await runOperation(async (owner) => {
      const accessToken = await owner.actions.getAccessToken({
        skipUserRefresh: true,
      });
      // prevent a departed account from starting a restore
      if (!owner.isCurrent()) {
        return false;
      }
      // authenticated restore guard
      if (!accessToken) {
        throw new Error("Sign in again before restoring purchases.");
      }
      await restoreNativeSupporter(status.appUserId, owner.isCurrent);
      // reconcile only if the account still owns the restore
      if (owner.isCurrent()) {
        return (await reconcile(owner, accessToken)) !== null;
      }
      return false;
    });
    return restored === true;
  };

  // update the account-wide supporter ad preference
  const setAdsEnabled = async (enabled: boolean): Promise<void> => {
    // active supporter guard
    if (!status?.active) {
      return;
    }
    // publish the preference only to the initiating account
    await runOperation(async (owner) => {
      const response = await requestSupporterApi(
        owner,
        async (token) =>
          await put<SupporterStatus>(
            "/supporter/preferences",
            { adsEnabled: enabled },
            token
          ),
        "Sign in again before changing your ad preference."
      );
      // leave the next account's settings unchanged
      if (!response || !owner.isCurrent()) {
        return;
      }
      setStatus(response.value);
      owner.actions.refreshUser(response.accessToken).catch(() => undefined);
    });
  };

  // open source-appropriate subscription management
  const manage = async (): Promise<void> => {
    // management readiness guard
    if (!status) {
      return;
    }
    // ensure the portal still belongs to the initiating account
    await runOperation(async (owner) => {
      // native management guard
      if (Capacitor.isNativePlatform()) {
        const url = await getNativeSupporterManagementUrl(
          status.appUserId,
          owner.isCurrent
        );
        // skip navigation after the account changes
        if (owner.isCurrent()) {
          await Browser.open({ url });
        }
        return;
      }
      await openWebSupporterManagement(status.appUserId, owner.isCurrent);
    });
  };

  return (
    <SupporterContext.Provider
      value={{
        error,
        isBusy,
        isLoading,
        manage,
        products,
        purchase,
        refresh,
        restore,
        setAdsEnabled,
        status,
      }}
    >
      {children}
    </SupporterContext.Provider>
  );
};
