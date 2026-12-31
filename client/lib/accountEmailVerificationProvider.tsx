import { Capacitor } from "@capacitor/core";
import React, {
  type PropsWithChildren,
  type ReactElement,
  useCallback,
  useEffect,
  useLayoutEffect,
  useMemo,
  useRef,
  useState,
} from "react";
import type {
  AccountEmailVerification,
  AccountEmailVerificationResult,
} from "shared/contracts/accountEmailVerification";

import {
  AccountEmailVerificationContext,
  type AccountEmailVerificationState,
  hasUnverifiedEmail,
  initialEmailVerification,
  type ResendVerificationState,
} from "~/lib/accountEmailVerification";
import { ApiError, get, post } from "~/lib/api";
import { useRequiredAuth0 } from "~/lib/auth0";

const PATH = "/user/email-verification";
const FOREGROUND_REFRESH_INTERVAL_MS = 1_000;
const RESEND_ERRORS: Partial<Record<number, ResendVerificationState>> = {
  429: "rate-limited",
  503: "unavailable",
};

// bind ui requests to their token subject while the server verifies authorization
const tokenSubject = (token: string): string | null => {
  try {
    const encoded = token.split(".")[1];
    const bytes = Uint8Array.from(
      atob(encoded.replaceAll("-", "+").replaceAll("_", "/")),
      (character) => character.charCodeAt(0)
    );
    const claims = JSON.parse(new TextDecoder().decode(bytes)) as {
      sub?: unknown;
    };
    return typeof claims.sub === "string" ? claims.sub : null;
  } catch {
    return null;
  }
};

interface Owner {
  foregroundRequested: boolean;
  drainForeground?: () => void;
  reading: boolean;
  sending: boolean;
  lastCheckStarted: number;
}

// keep verification requests and feedback scoped to one signed-in session
export const AccountEmailVerificationProvider = ({
  children,
}: PropsWithChildren): ReactElement => {
  const {
    getAccessTokenSilently,
    getIdTokenClaims,
    isAuthenticated,
    isLoading,
    user,
  } = useRequiredAuth0();
  const subject = isAuthenticated && !isLoading ? user?.sub : undefined;
  // create a new owner even when a previously signed-in subject returns
  const owner = useMemo<Owner | null>(
    () =>
      subject
        ? {
            foregroundRequested: false,
            reading: false,
            sending: false,
            lastCheckStarted: 0,
          }
        : null,
    [subject]
  );
  const currentOwner = useRef<Owner | null>(null);
  // tie requests to the committed account before running effects or handling clicks
  useLayoutEffect(() => {
    currentOwner.current = owner;
    // clear ownership when this committed session leaves the tree
    return () => {
      currentOwner.current = null;
    };
  }, [owner]);
  const [snapshot, setSnapshot] = useState<{
    owner: Owner;
    state: AccountEmailVerificationState;
  } | null>(null);
  const state =
    snapshot && snapshot.owner === owner
      ? snapshot.state
      : { ...initialEmailVerification, checking: Boolean(owner) };

  // fetch a token for the same audience and scopes as the account page
  const getToken = useCallback(async (): Promise<string> => {
    const token = await getAccessTokenSilently({
      authorizationParams: {
        audience: process.env.AUTH0_CLIENT_AUDIENCE as string,
        scope: "openid profile email read:current_user offline_access",
      },
    });
    const claims = await getIdTokenClaims();
    // verify the shared sdk cache before sending a token from a stale account view
    if (
      !subject ||
      tokenSubject(token) !== subject ||
      claims?.sub !== subject ||
      currentOwner.current !== owner
    ) {
      throw new Error("The active account changed. Refresh and try again.");
    }
    return token;
  }, [getAccessTokenSilently, getIdTokenClaims, owner, subject]);

  // reject late results after sign-out, account switch, or unmount
  const update = useCallback(
    (target: Owner, patch: Partial<AccountEmailVerificationState>): void => {
      // a departed owner cannot publish a response
      if (currentOwner.current !== target) {
        return;
      }
      // merge only fields belonging to this owner
      setSnapshot((previous) => ({
        owner: target,
        state: {
          ...(previous?.owner === target
            ? previous.state
            : initialEmailVerification),
          ...patch,
        },
      }));
    },
    []
  );

  // coalesce status checks and keep an unavailable profile distinct from unverified
  const refresh = useCallback(async (): Promise<void> => {
    // keep reads within the current owner and out of concurrent operations
    if (
      !owner ||
      currentOwner.current !== owner ||
      owner.reading ||
      owner.sending
    ) {
      return;
    }
    // any fresh check also fulfills a queued foreground check
    owner.foregroundRequested = false;
    owner.reading = true;
    owner.lastCheckStarted = Date.now();
    update(owner, { checking: true, checkFailed: false });
    try {
      const token = await getToken();
      // authenticate only the still-active owner
      if (currentOwner.current !== owner) {
        return;
      }
      const profile = await get<AccountEmailVerification>(PATH, token);
      // do not infer verification from an invalid or missing response
      if (
        !profile ||
        typeof profile.verified !== "boolean" ||
        (profile.email !== null && typeof profile.email !== "string")
      ) {
        throw new Error("Invalid email verification response.");
      }
      update(owner, {
        profile,
        ...(profile.verified ? { resend: "idle" } : {}),
      });
    } catch {
      update(owner, { checkFailed: true, profile: null });
    } finally {
      owner.reading = false;
      update(owner, { checking: false });
      owner.drainForeground?.();
    }
  }, [getToken, owner, update]);

  // submit only a deliberate request for the current account
  const send = async (): Promise<void> => {
    // require an active owner with an unverified profile and no pending action
    if (
      !owner ||
      currentOwner.current !== owner ||
      owner.reading ||
      owner.sending ||
      !hasUnverifiedEmail(state.profile)
    ) {
      return;
    }
    owner.sending = true;
    update(owner, { resend: "sending" });
    let alreadyVerified = false;
    try {
      const token = await getToken();
      // a session change cancels a resend that has not reached the API
      if (currentOwner.current !== owner) {
        return;
      }
      const result = await post<AccountEmailVerificationResult>(
        PATH,
        {},
        token,
        // authorize dispatch after the api transport resolves
        () => currentOwner.current === owner
      );
      // only report success after a recognized provider result
      if (result?.status !== "sent" && result?.status !== "already-verified") {
        throw new Error("Invalid resend verification response.");
      }
      alreadyVerified = result.status === "already-verified";
      // asking Auth0 to send an email does not complete verification
      update(owner, { resend: alreadyVerified ? "idle" : "sent" });
    } catch (error) {
      const status = error instanceof ApiError ? error.status : undefined;
      update(owner, {
        resend: RESEND_ERRORS[status ?? 0] ?? "failed",
      });
    } finally {
      owner.sending = false;
      owner.drainForeground?.();
    }
    // reconcile a profile that was verified before the resend arrived
    if (alreadyVerified && currentOwner.current === owner) {
      await refresh();
    }
  };

  // refresh after returning from a verification link in email
  useEffect(() => {
    // signed-out and server-rendered views have no owner to check
    if (!owner) {
      setSnapshot(null);
      return;
    }
    let listening = true;
    let nativeActive = true;
    let returnHandled = false;
    let timer: ReturnType<typeof setTimeout> | undefined;

    // keep one check queued while a request or the interval blocks it
    const drainForeground = (): void => {
      clearTimeout(timer);
      // tested: resume only for the visible owner once its request settles
      if (
        !listening ||
        currentOwner.current !== owner ||
        !owner.foregroundRequested ||
        owner.reading ||
        owner.sending ||
        !nativeActive ||
        document.visibilityState === "hidden"
      ) {
        return;
      }
      const remaining =
        FOREGROUND_REFRESH_INTERVAL_MS - (Date.now() - owner.lastCheckStarted);
      // preserve the return until the next permitted check
      if (remaining > 0) {
        timer = setTimeout(drainForeground, remaining);
      } else {
        refresh();
      }
    };
    owner.drainForeground = drainForeground;

    // merge focus, visibility and native signals from the same return
    const checkOnReturn = (): void => {
      // tested: hidden signals preserve the next visible return
      if (
        !listening ||
        currentOwner.current !== owner ||
        returnHandled ||
        !nativeActive ||
        document.visibilityState === "hidden"
      ) {
        return;
      }
      returnHandled = true;
      owner.foregroundRequested = true;
      drainForeground();
    };
    // allow the next return after a real departure
    const markDeparture = (): void => {
      returnHandled = false;
    };
    // visible tab changes can occur without a window focus event
    const onVisibilityChange = (): void => {
      // leave a queued check available for the next visible return
      if (document.visibilityState === "hidden") {
        markDeparture();
      } else {
        checkOnReturn();
      }
    };
    window.addEventListener("blur", markDeparture);
    window.addEventListener("focus", checkOnReturn);
    document.addEventListener("visibilitychange", onVisibilityChange);
    const nativeListener = Capacitor.isNativePlatform()
      ? import("@capacitor/app").then(({ App }) =>
          // check when the user returns to the app from their inbox
          App.addListener("appStateChange", ({ isActive }) => {
            nativeActive = isActive;
            // rearm on backgrounding and read on resume
            if (isActive) {
              checkOnReturn();
            } else {
              markDeparture();
            }
          })
        )
      : undefined;
    nativeListener?.catch(() => undefined);
    refresh();

    // remove session listeners
    return () => {
      listening = false;
      owner.drainForeground = undefined;
      clearTimeout(timer);
      window.removeEventListener("blur", markDeparture);
      window.removeEventListener("focus", checkOnReturn);
      document.removeEventListener("visibilitychange", onVisibilityChange);
      nativeListener
        ?.then((listener) => listener.remove())
        .catch(() => undefined);
    };
  }, [owner, refresh]);

  return (
    <AccountEmailVerificationContext.Provider
      value={{ ...state, refresh, send }}
    >
      {children}
    </AccountEmailVerificationContext.Provider>
  );
};
